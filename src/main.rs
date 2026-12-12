//! MiniGit – a small, native Git client built with egui.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod askpass;
mod diff;
mod git;
mod highlight;
mod platform;
mod projects;
mod session;
mod text;
mod theme;
mod tools;
mod ui;
mod update;
mod worker;

use std::path::PathBuf;

use clap::Parser;

/// A small, native Git client.
///
/// Examples:
///   minigit                 restore the previous window session
///   minigit path/to/repo    open a repository
///   minigit --repositories  show the repository overview
#[derive(Parser, Debug)]
#[command(name = "minigit", version, verbatim_doc_comment)]
struct Cli {
    /// A folder inside the repository to open.
    path: Option<PathBuf>,
    /// Start at the repository overview instead of restoring the previous session.
    #[arg(long, alias = "projects", conflicts_with = "path")]
    repositories: bool,
    #[arg(long, hide = true, conflicts_with_all = ["path", "repositories"])]
    restore_window: Option<String>,
}

fn main() {
    // Started by git or ssh to ask for credentials: answer through the open
    // MiniGit window and exit without starting the UI.
    if let Some(socket) = std::env::var_os(askpass::SOCKET_ENV) {
        let prompt = std::env::args().nth(1).unwrap_or_default();
        std::process::exit(askpass::client_main(std::path::Path::new(&socket), &prompt));
    }

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // macOS used to pass a `-psn_…` process serial number when launched from Finder.
    let args = std::env::args_os().filter(|a| !a.to_string_lossy().starts_with("-psn_"));
    let cli = Cli::parse_from(args);
    let open = cli.path.map(|p| std::fs::canonicalize(&p).unwrap_or(p));
    if let Some(p) = &open
        && !p.exists()
    {
        eprintln!("minigit: {}: no such file or directory", p.display());
        std::process::exit(2);
    }

    #[cfg(target_os = "macos")]
    platform::macos::install_open_handler();

    let session = match session::Session::start(cli.restore_window.as_deref(), open.is_some() || cli.repositories) {
        Ok(session) => Some(session),
        Err(e) => {
            log::error!("Could not load window session: {e}");
            if cli.restore_window.is_some() { return; }
            None
        }
    };
    if let Some(session) = &session {
        for id in &session.children {
            if let Err(e) = app::spawn_window(Some(id)) { log::error!("Could not restore window: {e}"); }
        }
    }
    // Screenshot captures seed an isolated profile with exact window geometry.
    let persistence_path = if std::env::var_os("MINIGIT_SCREENSHOT_PROFILE").is_some() {
        std::env::var_os("MINIGIT_STORAGE_PATH").map(PathBuf::from)
    } else {
        session.as_ref().map(session::Session::native_profile)
            .or_else(|| std::env::var_os("MINIGIT_STORAGE_PATH").map(PathBuf::from))
    };
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).ok();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("MiniGit")
        .with_app_id("minigit")
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([760.0, 480.0])
        .with_drag_and_drop(true);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        // Screenshot automation uses an isolated profile.
        persistence_path,
        ..Default::default()
    };
    if let Err(e) = eframe::run_native("MiniGit", options, Box::new(|cc| Ok(Box::new(app::MiniGitApp::new(cc, open, cli.repositories, session))))) {
        eprintln!("minigit: {e}");
        std::process::exit(2);
    }
}
