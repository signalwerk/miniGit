//! Credential prompts for git and ssh, answered in the MiniGit window.
//!
//! Network commands run with `GIT_ASKPASS` / `SSH_ASKPASS` pointing at the
//! MiniGit executable itself and `MINIGIT_ASKPASS_SOCKET` naming a Unix socket
//! in a private (0700) folder. Started that way, MiniGit does not open a
//! window: it sends the prompt over the socket, waits for the window's answer
//! and prints it for git (see [`client_main`]). The window shows the prompt
//! as a dialog. After a successful login git hands the credentials to its own
//! credential helper (e.g. the macOS keychain), as it would in a terminal.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SOCKET_ENV: &str = "MINIGIT_ASKPASS_SOCKET";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    /// Username and the like.
    Text,
    /// Password, token or passphrase.
    Secret,
    /// ssh asks yes/no, e.g. to trust a new host key.
    Confirm,
}

pub struct Prompt {
    pub text: String,
    reply: Sender<Option<String>>,
}

impl Prompt {
    pub fn kind(&self) -> PromptKind {
        kind_of(&self.text)
    }

    /// `None` cancels: git then fails with an authentication error.
    pub fn answer(self, answer: Option<String>) {
        let _ = self.reply.send(answer);
    }
}

pub fn kind_of(text: &str) -> PromptKind {
    let t = text.to_ascii_lowercase();
    if t.contains("(yes/no") {
        PromptKind::Confirm
    } else if t.contains("password") || t.contains("passphrase") || t.contains("token") || t.contains("pin") {
        PromptKind::Secret
    } else {
        PromptKind::Text
    }
}

/// Listens for prompts while MiniGit runs.
pub struct AskPass {
    pub socket: PathBuf,
    dir: PathBuf,
    pending: Receiver<Prompt>,
    remembered: Arc<Mutex<HashMap<String, String>>>,
    stopped: Arc<AtomicBool>,
}

impl AskPass {
    pub fn start(ctx: egui::Context) -> Option<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            use std::os::unix::net::UnixListener;
            let base = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .unwrap_or_else(std::env::temp_dir);
            // Each window owns its prompt queue and socket, even when the PID is shared.
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            if index == 0 { remove_stale(&base); }
            let dir = base.join(format!("minigit-{}-{index}", std::process::id()));
            let create = || std::fs::DirBuilder::new().mode(0o700).create(&dir);
            if create().is_err() {
                let _ = std::fs::remove_dir_all(&dir);
                create().ok()?;
            }
            let socket = dir.join("askpass.sock");
            let listener = UnixListener::bind(&socket).ok()?;
            let (tx, pending) = channel();
            let remembered: Arc<Mutex<HashMap<String, String>>> = Arc::default();
            let stopped = Arc::new(AtomicBool::new(false));
            let (stop, r) = (stopped.clone(), remembered.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    if stop.load(Ordering::Acquire) { break; }
                    let (tx, ctx, remembered) = (tx.clone(), ctx.clone(), r.clone());
                    std::thread::spawn(move || serve(stream, &tx, &remembered, &ctx));
                }
            });
            Some(Self { socket, dir, pending, remembered, stopped })
        }
        #[cfg(not(unix))]
        {
            let _ = ctx;
            None
        }
    }

    pub fn next_prompt(&self) -> Option<Prompt> {
        self.pending.try_recv().ok()
    }

    /// Answer the same prompt automatically until MiniGit quits.
    pub fn remember(&self, prompt: &str, answer: &str) {
        self.remembered.lock().unwrap().insert(prompt.to_owned(), answer.to_owned());
    }

    /// Drop remembered answers, e.g. after the server refused them.
    pub fn forget(&self) {
        self.remembered.lock().unwrap().clear();
    }
}

/// Remove folders of MiniGit instances that ended without cleaning up
/// (their socket no longer accepts connections).
#[cfg(unix)]
fn remove_stale(base: &Path) {
    use std::os::unix::net::UnixStream;
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix("minigit-")) else { continue };
        let numeric = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let valid = pid.split_once('-').map_or_else(|| numeric(pid), |(pid, index)| numeric(pid) && numeric(index));
        if !valid {
            continue;
        }
        let socket = entry.path().join("askpass.sock");
        if socket.exists() && UnixStream::connect(&socket).is_err() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

impl Drop for AskPass {
    fn drop(&mut self) {
        // Wake the listener so closing a window releases its thread and pending requests.
        self.stopped.store(true, Ordering::Release);
        #[cfg(unix)]
        let _ = std::os::unix::net::UnixStream::connect(&self.socket);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn serve<S: Read + Write>(
    mut stream: S,
    pending: &Sender<Prompt>,
    remembered: &Mutex<HashMap<String, String>>,
    ctx: &egui::Context,
) {
    let mut line = String::new();
    // Another window checking for a stale socket connects and closes without sending data.
    if !matches!(BufReader::new(&mut stream).read_line(&mut line), Ok(n) if n > 0) {
        return;
    }
    let text = line.trim_end_matches(['\r', '\n']).to_owned();
    let known = remembered.lock().unwrap().get(&text).cloned();
    let answer = known.or_else(|| {
        let (tx, rx) = channel();
        pending.send(Prompt { text, reply: tx }).ok()?;
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        rx.recv_timeout(Duration::from_secs(15 * 60)).ok().flatten()
    });
    let reply = match answer {
        Some(a) => format!("OK {a}\n"),
        None => "CANCEL\n".into(),
    };
    let _ = stream.write_all(reply.as_bytes());
}

/// Entry point when git or ssh runs MiniGit as its askpass helper.
/// Prints the answer on stdout; exit code 1 cancels.
pub fn client_main(socket: &Path, prompt: &str) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::net::UnixStream;
        let Ok(mut stream) = UnixStream::connect(socket) else { return 1 };
        let prompt = prompt.replace(['\r', '\n'], " ");
        if stream.write_all(format!("{prompt}\n").as_bytes()).is_err() {
            return 1;
        }
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        match reply.strip_prefix("OK ") {
            Some(answer) => {
                println!("{}", answer.trim_end_matches('\n'));
                0
            }
            None => 1,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (socket, prompt);
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_prompts() {
        assert_eq!(kind_of("Username for 'https://github.com': "), PromptKind::Text);
        assert_eq!(kind_of("Password for 'https://me@github.com': "), PromptKind::Secret);
        assert_eq!(kind_of("Enter passphrase for key '/home/me/.ssh/id_ed25519': "), PromptKind::Secret);
        assert_eq!(
            kind_of("Are you sure you want to continue connecting (yes/no/[fingerprint])? "),
            PromptKind::Confirm
        );
    }

    #[cfg(unix)]
    #[test]
    fn liveness_probe_does_not_enqueue_a_prompt() {
        use std::os::unix::net::UnixStream;

        let (mut probe, connection) = UnixStream::pair().unwrap();
        probe.shutdown(std::net::Shutdown::Write).unwrap();
        probe.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let server = std::thread::spawn(move || {
            let (tx, pending) = channel();
            serve(connection, &tx, &Mutex::default(), &egui::Context::default());
            assert!(pending.try_recv().is_err());
        });

        // The server closes the connection without waiting for input from the UI.
        assert_eq!(probe.read(&mut [0; 1]).unwrap(), 0);
        server.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn round_trip_through_socket() {
        let ctx = egui::Context::default();
        let ask = AskPass::start(ctx).expect("socket");
        // A second window must neither replace the first socket nor receive its prompts.
        let other = AskPass::start(egui::Context::default()).unwrap();
        assert_ne!(ask.socket, other.socket);
        let socket = ask.socket.clone();
        let client = std::thread::spawn(move || {
            use std::os::unix::net::UnixStream;
            let mut s = UnixStream::connect(&socket).unwrap();
            s.write_all(b"Password for 'https://x': \n").unwrap();
            let mut reply = String::new();
            s.read_to_string(&mut reply).unwrap();
            reply
        });
        let prompt = loop {
            if let Some(p) = ask.next_prompt() {
                break p;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(other.next_prompt().is_none());
        drop(other);
        assert_eq!(prompt.kind(), PromptKind::Secret);
        ask.remember(&prompt.text, "s3cret");
        prompt.answer(Some("s3cret".into()));
        assert_eq!(client.join().unwrap(), "OK s3cret\n");

        // A remembered answer is given without asking again.
        use std::os::unix::net::UnixStream;
        let mut s = UnixStream::connect(&ask.socket).unwrap();
        s.write_all(b"Password for 'https://x': \n").unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, "OK s3cret\n");
        assert!(ask.next_prompt().is_none());
        let dir = ask.dir.clone();
        drop(ask);
        assert!(!dir.exists());
    }
}
