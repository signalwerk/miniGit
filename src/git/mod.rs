//! Thin wrapper around the `git` command line.
//!
//! MiniGit drives the user's own `git`, so credential helpers, SSH config,
//! hooks and `difftool` / `mergetool` settings keep working. Every command runs
//! without a terminal: prompts for usernames, passwords and SSH passphrases are
//! answered by MiniGit itself acting as `GIT_ASKPASS` / `SSH_ASKPASS`
//! (see `crate::askpass`).

pub mod ignore;
pub mod lines;
pub mod parse;
pub mod repo;
pub mod stash;
pub mod submodule;

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A failed git invocation (or a failure to start git at all).
#[derive(Clone, Debug)]
pub struct GitError {
    pub command: String,
    pub message: String,
}

impl GitError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { command: String::new(), message: message.into() }
    }

    pub fn cancelled(&self) -> bool {
        self.message == CANCELLED
    }

    /// Credentials were refused or could not be asked for.
    pub fn is_auth(&self) -> bool {
        let m = self.message.to_ascii_lowercase();
        m.contains("authentication failed")
            || m.contains("could not read username")
            || m.contains("could not read password")
            || m.contains("invalid username or password")
            || m.contains("permission denied (publickey")
    }

    /// A plain-language explanation for the most common failures.
    pub fn hint(&self) -> Option<&'static str> {
        let m = self.message.to_ascii_lowercase();
        let has = |s: &str| m.contains(s);
        Some(if self.cancelled() {
            "The operation was cancelled."
        } else if has("unable to find git") {
            "Git could not be started. Install Git, or set its location in Preferences."
        } else if has("authentication failed") || has("invalid username or password") {
            "The server refused the credentials. Check the username, and use a personal access token instead of your account password (GitHub, GitLab and Bitbucket require one)."
        } else if has("could not read username") || has("could not read password") {
            "The server asked for credentials, but none were given."
        } else if has("permission denied (publickey") {
            "The server did not accept your SSH key. Add the key to your ssh-agent (ssh-add) and to your account on the server, or use an HTTPS URL."
        } else if has("host key verification failed") {
            "The server's SSH host key could not be verified. If the server changed its key, update ~/.ssh/known_hosts."
        } else if has("could not resolve host") || has("couldn't resolve host") || has("could not resolve hostname") {
            "The server could not be reached. Check the address and your network connection."
        } else if has("repository not found") || (has("does not appear to be a git repository") && has("remote")) {
            "The repository was not found. Check the URL, or that your account has access to it."
        } else if has("[rejected]") && (has("fetch first") || has("non-fast-forward")) {
            "The remote has commits that you don't have yet. Pull first, then push again."
        } else if has("has no upstream branch") || has("no upstream configured") || has("no tracking information") {
            "This branch is not connected to a remote branch yet. Push it once to set one up."
        } else if has("please tell me who you are") || has("unable to auto-detect email address") || has("empty ident name") {
            "Git needs your name and email for commits. Set them in Preferences → Git → Commit identity."
        } else if has("would be overwritten by") {
            "You have local changes that would be lost. Commit or discard them first."
        } else if has("you have unstaged changes") || has("cannot pull with rebase") {
            "Commit or discard your local changes before pulling with rebase."
        } else if has("need to specify how to reconcile divergent branches") || has("not possible to fast-forward") {
            "Your branch and the remote branch have both changed. Choose how Pull combines them in Preferences → Git."
        } else if has("automatic merge failed") || has("conflict (") || has("could not apply") {
            "There are conflicts. Resolve each conflicted file, then commit (or continue) to finish."
        } else if has("not something we can merge") {
            "That branch or commit does not exist."
        } else if has("is not fully merged") {
            "The branch has commits that are not merged anywhere. Delete it anyway only if you no longer need them."
        } else if has("already exists") {
            "That name is already in use."
        } else if has("nothing to commit") || has("no changes added to commit") {
            "There are no staged changes to commit. Stage files first."
        } else if has("not a git repository") {
            "This folder is not a Git repository."
        } else if has("index.lock") {
            "Another Git process is running in this repository. If none is, delete .git/index.lock."
        } else if has("pre-commit") || has("hook") {
            "A Git hook stopped the operation; see its output above."
        } else {
            return None;
        })
    }
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

const CANCELLED: &str = "Cancelled.";

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub command: String,
    pub output: String,
    pub ok: bool,
}

/// Progress and cancellation of the one long-running (network) command.
#[derive(Default)]
pub struct Progress {
    pub line: Mutex<String>,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn reset(&self) {
        self.line.lock().unwrap().clear();
        self.cancel.store(false, Ordering::Relaxed);
    }
}

/// How network commands reach MiniGit's credential prompt.
#[derive(Clone, Debug)]
pub struct AskPassEnv {
    pub exe: PathBuf,
    pub socket: PathBuf,
}

#[derive(Clone)]
pub struct Git {
    pub exe: PathBuf,
    path_env: OsString,
    askpass: Option<AskPassEnv>,
    pub log: Arc<Mutex<Vec<LogEntry>>>,
    pub progress: Arc<Progress>,
    ctx: Option<egui::Context>,
}

impl Git {
    pub fn new(exe_pref: &str, askpass: Option<AskPassEnv>, ctx: Option<egui::Context>) -> Self {
        let path_env = search_path();
        Self {
            exe: resolve_git(exe_pref, &path_env),
            path_env,
            askpass,
            log: Arc::new(Mutex::new(Vec::new())),
            progress: Arc::new(Progress::default()),
            ctx,
        }
    }

    /// Keep the log and progress while switching executable.
    pub fn with_exe(&self, exe_pref: &str) -> Self {
        Self { exe: resolve_git(exe_pref, &self.path_env), ..self.clone() }
    }

    pub fn path_env(&self) -> &OsStr {
        &self.path_env
    }

    pub fn cmd(&self, dir: &Path) -> Cmd<'_> {
        Cmd { git: self, dir: Some(dir.to_path_buf()), args: Vec::new(), stdin: None, network: false, quiet: false }
    }

    /// A command that runs outside any repository (clone, version, global config).
    pub fn global(&self) -> Cmd<'_> {
        Cmd { git: self, dir: None, args: Vec::new(), stdin: None, network: false, quiet: false }
    }

    pub fn version(&self) -> Result<String, GitError> {
        self.global().arg("--version").quiet().text().map(|s| s.trim().to_owned())
    }

    fn push_log(&self, entry: LogEntry) {
        let mut log = self.log.lock().unwrap();
        log.push(entry);
        let excess = log.len().saturating_sub(500);
        log.drain(..excess);
    }

    /// Environment shared by git and external tools.
    pub fn base_env(&self, command: &mut Command) {
        command
            .env("PATH", &self.path_env)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_SEQUENCE_EDITOR", "true")
            .env("GIT_MERGE_AUTOEDIT", "no")
            .env("GIT_PAGER", "cat")
            // English messages, so error hints can be matched.
            .env("LANGUAGE", "C")
            .env("LC_MESSAGES", "C");
    }
}

pub struct Cmd<'a> {
    git: &'a Git,
    dir: Option<PathBuf>,
    args: Vec<OsString>,
    stdin: Option<Vec<u8>>,
    network: bool,
    quiet: bool,
}

impl Cmd<'_> {
    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args.extend(args.into_iter().map(|a| a.as_ref().to_owned()));
        self
    }

    pub fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    /// Talks to a server: may prompt for credentials, reports progress, can be cancelled.
    pub fn network(mut self) -> Self {
        self.network = true;
        self
    }

    /// Read-only query: not shown in the log.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    pub fn display(&self) -> String {
        let mut s = String::from("git");
        for a in &self.args {
            let a = redact(&a.to_string_lossy());
            if a.is_empty() || a.contains(|c: char| c.is_whitespace() || c == '\'' || c == '"') {
                s.push_str(&format!(" '{}'", a.replace('\'', "'\\''")));
            } else {
                s.push(' ');
                s.push_str(&a);
            }
        }
        s
    }

    pub fn text(self) -> Result<String, GitError> {
        self.run().map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// Run to completion. Returns stdout; a non-zero exit becomes a `GitError`
    /// carrying stderr (or stdout, which some commands use for errors).
    pub fn run(self) -> Result<Vec<u8>, GitError> {
        let display = self.display();
        let mut command = Command::new(&self.git.exe);
        if let Some(dir) = &self.dir {
            command.current_dir(dir);
        }
        command.args(&self.args);
        self.git.base_env(&mut command);
        if self.network
            && let Some(ask) = &self.git.askpass
        {
            command
                .env("GIT_ASKPASS", &ask.exe)
                .env("SSH_ASKPASS", &ask.exe)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env(crate::askpass::SOCKET_ENV, &ask.socket);
            if std::env::var_os("DISPLAY").is_none() {
                // Older OpenSSH only uses SSH_ASKPASS when DISPLAY is set.
                command.env("DISPLAY", ":0");
            }
        }
        command
            .stdin(if self.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let fail = |message: String| GitError { command: display.clone(), message };
        let mut child = command.spawn().map_err(|e| {
            let mut err = fail(format!("Unable to find git ({}): {e}", self.git.exe.display()));
            err.command.clear();
            err
        })?;
        if let (Some(input), Some(mut pipe)) = (self.stdin.as_ref(), child.stdin.take()) {
            let _ = pipe.write_all(input);
        }

        let mut stdout_pipe = child.stdout.take().expect("stdout");
        let stdout_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout_pipe.read_to_end(&mut buf);
            buf
        });
        let mut stderr_pipe = child.stderr.take().expect("stderr");
        let progress = self.network.then(|| (self.git.progress.clone(), self.git.ctx.clone()));
        let stderr_thread = std::thread::spawn(move || read_stderr(&mut stderr_pipe, progress));

        let status = loop {
            if self.network && self.git.progress.cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                if !self.quiet {
                    self.git.push_log(LogEntry { command: display.clone(), output: CANCELLED.into(), ok: false });
                }
                return Err(fail(CANCELLED.into()));
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(15)),
                Err(e) => return Err(fail(e.to_string())),
            }
        };
        let stdout = stdout_thread.join().unwrap_or_default();
        let stderr = stderr_thread.join().unwrap_or_default();

        if !self.quiet {
            let mut output = String::from_utf8_lossy(&stdout).trim_end().to_owned();
            if !stderr.trim().is_empty() {
                if !output.is_empty() {
                    output.push('\n');
                }
                output.push_str(stderr.trim_end());
            }
            if output.len() > 20_000 {
                let mut cut = 20_000;
                while !output.is_char_boundary(cut) {
                    cut -= 1;
                }
                output.truncate(cut);
                output.push_str("\n…");
            }
            self.git.push_log(LogEntry { command: display.clone(), output, ok: status.success() });
        }
        if status.success() {
            Ok(stdout)
        } else {
            let mut message = stderr.trim().to_owned();
            if message.is_empty() {
                message = String::from_utf8_lossy(&stdout).trim().to_owned();
            }
            if message.is_empty() {
                message = format!("git exited with {status}");
            }
            Err(fail(message))
        }
    }
}

/// Collect stderr. With progress, keep the last progress line (git redraws
/// those with `\r`) and drop intermediate redraws from the collected text.
fn read_stderr(pipe: &mut impl Read, progress: Option<(Arc<Progress>, Option<egui::Context>)>) -> String {
    let mut out = String::new();
    let mut current = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                let line = String::from_utf8_lossy(&current).into_owned();
                if let Some((p, ctx)) = &progress
                    && !line.trim().is_empty()
                {
                    *p.line.lock().unwrap() = line.trim().trim_start_matches("remote: ").to_owned();
                    if let Some(ctx) = ctx {
                        ctx.request_repaint();
                    }
                }
                if b == b'\n' {
                    out.push_str(&line);
                    out.push('\n');
                }
                current.clear();
            } else {
                current.push(b);
            }
        }
    }
    if !current.is_empty() {
        out.push_str(&String::from_utf8_lossy(&current));
    }
    out
}

/// Hide passwords embedded in URLs (`https://user:secret@host`).
pub fn redact(s: &str) -> String {
    let Some(scheme) = s.find("://") else { return s.to_owned() };
    let rest = &s[scheme + 3..];
    let end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..end];
    match (authority.rfind('@'), authority.find(':')) {
        (Some(at), Some(colon)) if colon < at => {
            format!("{}://{}:***{}", &s[..scheme], &authority[..colon], &rest[at..])
        }
        _ => s.to_owned(),
    }
}

/// PATH for git and external tools. Apps started from the Finder or a desktop
/// launcher get a minimal PATH, so add the usual install locations.
pub fn search_path() -> OsString {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut extra: Vec<PathBuf> = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = &home {
        extra.push(home.join(".local/bin"));
        extra.push(home.join("bin"));
    }
    if cfg!(target_os = "macos") {
        for app in [
            "/Applications/MiniDiff.app/Contents/MacOS",
            "/Applications/Visual Studio Code.app/Contents/Resources/app/bin",
            "/Applications/Beyond Compare.app/Contents/MacOS",
            "/Applications/Meld.app/Contents/MacOS",
            "/Applications/kdiff3.app/Contents/MacOS",
            "/Applications/Kaleidoscope.app/Contents/Resources/bin",
        ] {
            extra.push(PathBuf::from(app));
        }
    }
    for dir in extra {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Find an executable on the given PATH.
pub fn which(name: &str, path_env: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_env)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

fn resolve_git(pref: &str, path_env: &OsStr) -> PathBuf {
    let pref = pref.trim();
    if !pref.is_empty() {
        return PathBuf::from(pref);
    }
    which("git", path_env).unwrap_or_else(|| PathBuf::from("git"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_url_passwords() {
        assert_eq!(redact("https://me:tok3n@github.com/a/b.git"), "https://me:***@github.com/a/b.git");
        assert_eq!(redact("https://me@github.com/a/b.git"), "https://me@github.com/a/b.git");
        assert_eq!(redact("git@github.com:a/b.git"), "git@github.com:a/b.git");
        assert_eq!(redact("--progress"), "--progress");
    }

    #[test]
    fn progress_lines_are_collapsed() {
        let p = Arc::new(Progress::default());
        let mut input: &[u8] = b"Cloning into 'x'...\nReceiving objects:  10%\rReceiving objects: 100%, done.\nok";
        let out = read_stderr(&mut input, Some((p.clone(), None)));
        assert_eq!(out, "Cloning into 'x'...\nReceiving objects: 100%, done.\nok");
        assert_eq!(&*p.line.lock().unwrap(), "Receiving objects: 100%, done.");
    }

    #[test]
    fn hints_for_common_failures() {
        let e = |m: &str| GitError { command: "git push".into(), message: m.into() };
        assert!(e("! [rejected] main -> main (fetch first)").hint().unwrap().contains("Pull first"));
        assert!(e("remote: Invalid username or password.\nfatal: Authentication failed").is_auth());
        assert!(e("*** Please tell me who you are.").hint().unwrap().contains("Preferences"));
        assert!(e("something unusual").hint().is_none());
    }
}
