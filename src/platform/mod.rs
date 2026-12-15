//! Platform glue: native menus and folders opened by the OS.

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod menu;

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Commands from the native menu bar, keyboard shortcuts and the app menu button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Action {
    About,
    Preferences,
    CheckUpdates,
    Quit,
    NewWindow,
    CloseWindow,
    OpenRepo,
    CloneRepo,
    InitRepo,
    CloseRepo,
    Refresh,
    ShowChanges,
    ShowHistory,
    ToggleLog,
    Fetch,
    Pull,
    Push,
    NewBranch,
    Merge,
    NewTag,
    Reveal,
    Shortcuts,
    Hide,
    HideOthers,
    Minimize,
    /// Only the macOS menu bar sends these two.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Website,
    /// The Dock icon was clicked while the app runs.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Reopen,
}

static ACTIONS: Mutex<Vec<Action>> = Mutex::new(Vec::new());
static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static CTX: OnceLock<egui::Context> = OnceLock::new();

pub fn set_context(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn push_action(action: Action) {
    ACTIONS.lock().unwrap().push(action);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

pub fn take_actions() -> Vec<Action> {
    std::mem::take(&mut *ACTIONS.lock().unwrap())
}

/// Folders dropped on the Dock icon or opened with `open -a MiniGit`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn push_opened(paths: Vec<PathBuf>) {
    OPENED.lock().unwrap().extend(paths);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

pub fn take_opened() -> Vec<PathBuf> {
    std::mem::take(&mut *OPENED.lock().unwrap())
}
