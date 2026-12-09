//! Real git asks the MiniGit binary for credentials (GIT_ASKPASS), which
//! forwards each prompt over the socket that the window normally serves.

#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};

#[test]
fn git_gets_credentials_through_minigit() {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("git not installed; skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("minigit-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("askpass.sock");
    let listener = UnixListener::bind(&socket).unwrap();

    // Stand-in for the window: answer the username and the password prompt.
    let server = std::thread::spawn(move || {
        let mut prompts = Vec::new();
        for stream in listener.incoming().take(2) {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let answer = if line.starts_with("Username") { "ada" } else { "s3cret token" };
            stream.write_all(format!("OK {answer}\n").as_bytes()).unwrap();
            prompts.push(line.trim_end().to_owned());
        }
        prompts
    });

    let mut child = Command::new("git")
        .args(["-c", "credential.helper=", "credential", "fill"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", env!("CARGO_BIN_EXE_minigit"))
        .env("MINIGIT_ASKPASS_SOCKET", &socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"protocol=https\nhost=example.com\n\n").unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.contains("username=ada"), "{stdout}");
    assert!(stdout.contains("password=s3cret token"), "{stdout}");

    let prompts = server.join().unwrap();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[0].contains("example.com") && prompts[1].starts_with("Password"), "{prompts:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cancelled_prompt_fails_the_helper() {
    let dir = std::env::temp_dir().join(format!("minigit-it-cancel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("askpass.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
        let mut stream = listener.incoming().next().unwrap().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        stream.write_all(b"CANCEL\n").unwrap();
    });
    let output = Command::new(env!("CARGO_BIN_EXE_minigit"))
        .arg("Password: ")
        .env("MINIGIT_ASKPASS_SOCKET", &socket)
        .output()
        .unwrap();
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}
