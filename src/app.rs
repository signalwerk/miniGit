//! Application state: the open repository, background jobs, dialogs and routing.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use egui::{Align, Key, Layout, Margin, RichText, Stroke, Ui, ViewportCommand};

use crate::askpass::{AskPass, Prompt, PromptKind};
use crate::git::lines;
use crate::git::submodule::{self, Submodule};
use crate::git::stash::{self, Draft, Stash};
use crate::git::parse::{Branch, ChangedFile, FileStatus, Kind, Remote};
use crate::git::repo::{self, CommitDetail, HistoryScope, PullMode, PushOptions, RepoState, Resolution, Snapshot, Source};
use crate::git::{AskPassEnv, Git, GitError};
use crate::platform::{self, Action};
use crate::text::TextDoc;
use crate::theme::{self, ThemeChoice};
use crate::tools::{self, Tool, ToolFiles};
use crate::projects::{Change as ProjectChange, Project};
use crate::ui::diff_view::DiffView;
use crate::ui::dialogs::{self, Dialog, DialogResult};
use crate::ui::{self as widgets, DiffSettings, UpdateAction};
use crate::shortcuts::{self, Bindings, Command};
use crate::update::{State as UpdateState, Updater};
use crate::worker::{After, DiffData, Done, Worker};

mod windows;
pub use windows::Windows;

pub const WEBSITE: &str = "https://minigit.signalwerk.ch/";
const LOG_LIMIT: usize = 1000;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub bindings: Bindings,
    pub recent: Vec<String>,
    pub projects: Vec<Project>,
    pub last_repo: Option<String>,
    pub reopen_last: bool,
    /// Empty: find git on PATH.
    pub git_path: String,
    pub pull_mode: PullMode,
    pub diff_tool: Tool,
    pub diff_cmd: String,
    pub merge_tool: Tool,
    pub merge_cmd: String,
    /// Tools were detected once on first launch.
    pub tools_detected: bool,
    pub diff: DiffSettings,
    pub files: widgets::files::FileListSettings,
    pub auto_update: bool,
    pub log_open: bool,
    pub history_all: bool,
    pub clone_dir: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            bindings: Bindings::default(),
            recent: Vec::new(),
            projects: Vec::new(),
            last_repo: None,
            reopen_last: true,
            git_path: String::new(),
            pull_mode: PullMode::default(),
            diff_tool: Tool::None,
            diff_cmd: String::new(),
            merge_tool: Tool::None,
            merge_cmd: String::new(),
            tools_detected: false,
            diff: DiffSettings::default(),
            files: widgets::files::FileListSettings::default(),
            auto_update: true,
            log_open: false,
            history_all: false,
            clone_dir: String::new(),
        }
    }
}

impl Settings {
    pub fn add_recent(&mut self, path: &Path) {
        let p = path.to_string_lossy().into_owned();
        self.recent.retain(|r| *r != p);
        self.recent.insert(0, p.clone());
        self.recent.truncate(12);
        self.last_repo = Some(p);
    }

    pub fn default_clone_dir(&self) -> String {
        if !self.clone_dir.is_empty() {
            return self.clone_dir.clone();
        }
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        for candidate in ["Developer", "Projects", "Code", "src"] {
            if home.join(candidate).is_dir() {
                return home.join(candidate).to_string_lossy().into_owned();
            }
        }
        home.to_string_lossy().into_owned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum View {
    Changes,
    History,
    Stashes,
}

/// What the diff view shows.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Selection {
    Unchanged(String),
    Unstaged(String),
    Staged(String),
    Conflict(String),
    CommitFile { hash: String, parent: Option<String>, file: ChangedFile },
}

impl Selection {
    pub fn showing_index(detail: &CommitDetail, selection: Option<&Self>) -> bool {
        !detail.stash_index.is_empty() && (detail.files.is_empty()
            || matches!(selection, Some(Self::CommitFile { hash, .. }) if detail.parents.get(1) == Some(hash)))
    }

    pub fn preview(detail: &CommitDetail, selection: Option<&Self>, staged: bool) -> Option<Self> {
        let files = if staged { &detail.stash_index } else { &detail.files };
        let preferred = selection.and_then(|sel| files.iter().find(|f| f.path == sel.path()));
        preferred.or_else(|| files.first()).map(|file| Self::from_detail(detail, file, staged))
    }

    pub fn from_detail(detail: &CommitDetail, file: &ChangedFile, staged: bool) -> Self {
        let (hash, parent) = if staged {
            (detail.parents[1].clone(), detail.parents.first().cloned())
        } else if file.status == '?' && detail.parents.len() > 2 {
            (detail.parents[2].clone(), None)
        } else {
            (detail.hash.clone(), detail.parents.first().cloned())
        };
        Self::CommitFile { hash, parent, file: file.clone() }
    }

    pub fn for_file(file: &FileStatus) -> Self {
        if file.kind == Kind::Conflict { Self::Conflict(file.path.clone()) }
        else if file.unstaged() { Self::Unstaged(file.path.clone()) }
        else if file.staged() { Self::Staged(file.path.clone()) }
        else { Self::Unchanged(file.path.clone()) }
    }

    pub fn path(&self) -> &str {
        match self {
            Self::Unchanged(p) | Self::Unstaged(p) | Self::Staged(p) | Self::Conflict(p) => p,
            Self::CommitFile { file, .. } => &file.path,
        }
    }
}

/// Everything the user can ask for. Views return these; [`MiniGitApp::apply`] runs them.
#[derive(Clone, Debug)]
pub enum Intent {
    Select(Selection),
    ClearFileSelection,
    Stage(Vec<String>),
    StageAll,
    Unstage(Vec<String>),
    UnstageAll,
    Discard(FileStatus),
    EditLines(Box<lines::Edit>),
    Resolve(FileStatus, Resolution),
    MergeTool(FileStatus),
    ExternalDiff(Selection),
    Commit { stage_all: bool },
    ContinueOp,
    AbortOp,
    LoadAmendMessage,
    Fetch,
    Pull,
    Push(PushOptions),
    Checkout(String),
    CheckoutRemote(Branch),
    CheckoutCommit(String),
    NewBranch { start: Option<String> },
    RenameBranch(String),
    DeleteBranch { name: String, force: bool },
    DeleteRemoteBranch(Branch),
    PushBranch(String),
    Merge(Option<String>),
    NewTag { target: Option<String> },
    DeleteTag(String),
    PushTag(String),
    PushAllTags,
    DeleteRemoteTag(String),
    EditSubmodule(Option<Submodule>),
    OpenSubmodule(String),
    UpdateSubmodule(Submodule, bool),
    RemoveSubmodule(Submodule),
    NewStash(Vec<String>),
    ApplyStash(Stash, bool),
    DeleteStash(Stash),
    CustomIgnore(String),
    AddRemote,
    EditRemote(Remote),
    RemoveRemote(String),
    SelectCommit(String),
    ShowView(View),
    ShowHistoryRef(Option<String>),
    Open(PathBuf),
    InitAt(PathBuf),
    CloneDialog,
    PickOpen,
    PickProject,
    AddProject(PathBuf),
    PickInit,
    RemoveRecent(String),
    Bookmark(String),
    EditRepositoryTitle(String),
    SetRepositoryTitle { path: String, title: String },
    RemoveBookmark(String),
    RemoveRepository { path: String, trash: bool },
    Reveal(Option<String>),
    Copy(String),
    Refresh,
    CloseRepo,
    /// Run an intent after the user confirmed it.
    Confirmed(Box<Intent>),
    /// Run a raw operation built by a dialog.
    Run(Op),
}

/// Operations built by dialogs.
#[derive(Clone, Debug)]
pub enum Op {
    Clone { url: String, dest: PathBuf },
    CreateBranch { name: String, start: Option<String>, checkout: bool },
    RenameBranch { old: String, new: String },
    Merge { rev: String, no_ff: bool },
    CreateTag { name: String, target: Option<String>, message: String, push: bool },
    SaveSubmodule { old: Option<Submodule>, path: String, url: String, branch: String },
    CreateStash(Draft),
    ApplyStash { stash: Stash, restore_index: bool, remove: bool },
    Ignore(String),
    AddRemote { name: String, url: String },
    EditRemote { remote: Remote, url: String },
}

pub struct Repo {
    pub root: PathBuf,
    pub name: String,
    pub snap: Option<Arc<Snapshot>>,
    pub load_error: Option<GitError>,
    pub view: View,
    pub selection: Option<Selection>,
    file_selection_cleared: bool,
    pub diff: Option<DiffView>,
    pub diff_generation: u64,
    pub diff_error: Option<String>,
    pub commit_subject: String,
    pub commit_description: String,
    pub amend: bool,
    pub selected_commit: Option<String>,
    pub detail: Option<CommitDetail>,
    pub history_filter: String,
    pub stash_filter: String,
    pub history_ref: Option<String>,
    refreshing: bool,
    refresh_again: bool,
}

impl Repo {
    fn new(root: PathBuf) -> Self {
        let name = root.file_name().map_or_else(|| root.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
        Self {
            root,
            name,
            snap: None,
            load_error: None,
            view: View::Changes,
            selection: None,
            file_selection_cleared: false,
            diff: None,
            diff_generation: 0,
            diff_error: None,
            commit_subject: String::new(),
            commit_description: String::new(),
            amend: false,
            selected_commit: None,
            detail: None,
            history_filter: String::new(),
            stash_filter: String::new(),
            history_ref: None,
            refreshing: false,
            refresh_again: false,
        }
    }

    fn commit_message(&self) -> String {
        let subject = self.commit_subject.trim();
        let description = self.commit_description.trim_matches(['\r', '\n']);
        if description.trim().is_empty() { subject.to_owned() }
        else { format!("{subject}\n\n{description}") }
    }

    fn set_commit_message(&mut self, message: &str) {
        let normalized = message.replace("\r\n", "\n");
        let message = normalized.trim_matches('\n');
        let (subject, description) = message.split_once('\n').unwrap_or((message, ""));
        self.commit_subject = subject.trim().to_owned();
        self.commit_description = description.trim_matches('\n').to_owned();
    }

    fn commit_draft_is_empty(&self) -> bool {
        self.commit_subject.trim().is_empty() && self.commit_description.trim().is_empty()
    }

    fn clear_commit_message(&mut self) {
        self.commit_subject.clear();
        self.commit_description.clear();
    }

    pub fn history_scope(&self, all: bool) -> HistoryScope {
        match &self.history_ref {
            Some(reference) => HistoryScope::Reference(reference.clone()),
            None if all => HistoryScope::All,
            None => HistoryScope::Head,
        }
    }

    pub fn file(&self, path: &str) -> Option<&FileStatus> {
        self.snap.as_ref()?.files.iter().find(|f| f.path == path)
    }
}

struct PromptState {
    prompt: Prompt,
    input: String,
    remember: bool,
}

#[derive(Clone, Copy)]
enum PickPurpose {
    Open,
    Project,
    Init,
    CloneParent,
}

struct Picker {
    purpose: PickPurpose,
    result: Pin<Box<dyn Future<Output = Option<PathBuf>> + Send>>,
}

struct RepaintWake(egui::Context);

impl Wake for RepaintWake {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

/// Editable copies of values that are only applied on demand.
pub struct PrefsState {
    pub tab: dialogs::Tab,
    pub editor: widgets::shortcut_editor::Editor,
    pub name: String,
    pub email: String,
    pub identity_saved: (String, String),
    pub git_version: Result<String, String>,
}

pub struct MiniGitApp {
    pub settings: Settings,
    projects: Option<crate::projects::Projects>,
    session: Option<crate::session::Session>,
    git: Git,
    worker: Worker,
    askpass: Option<AskPass>,
    pub repo: Option<Repo>,
    dialog: Option<Dialog>,
    prompt: Option<PromptState>,
    prefs: Option<PrefsState>,
    about_open: bool,
    updater: Updater,
    manual_check: bool,
    restart: Option<PathBuf>,
    status: Option<(String, bool)>,
    child_window: Option<PathBuf>,
    picker: Option<Picker>,
    focused: bool,
    git_missing: Option<String>,
    title: String,
    ctx: egui::Context,
}

impl MiniGitApp {
    fn new(
        ctx: &egui::Context,
        open: Option<PathBuf>,
        overview: bool,
        session: Option<crate::session::Session>,
        fallback: Settings,
        projects: Option<crate::projects::Projects>,
        updater: Updater,
    ) -> Self {
        let mut settings = session.as_ref().map(|s| s.settings.clone()).unwrap_or(fallback);
        if let Some(session) = &session {
            settings.files = session.window.files.clone();
            if session.restored {
                settings.diff = session.window.diff.clone();
                settings.history_all = session.window.history_all;
                settings.log_open = session.window.log_open;
            }
        }
        if let Some(store) = &projects {
            match store.migrate(&settings.projects) {
                Ok(saved) => settings.projects = saved,
                Err(e) => log::warn!("Could not load repositories: {e}"),
            }
        }
        let askpass = AskPass::start(ctx.clone());
        let env = askpass.as_ref().and_then(|a| {
            Some(AskPassEnv { exe: std::env::current_exe().ok()?, socket: a.socket.clone() })
        });
        let git = Git::new(&settings.git_path, env, Some(ctx.clone()));
        if !settings.tools_detected {
            settings.diff_tool = Tool::detect_default(&git);
            settings.merge_tool = settings.diff_tool;
            settings.tools_detected = true;
        }
        let git_missing = git.version().err().map(|e| e.message);
        let mut app = Self {
            settings,
            projects,
            session,
            git,
            worker: Worker::new(ctx.clone()),
            askpass,
            repo: None,
            dialog: None,
            prompt: None,
            prefs: None,
            about_open: false,
            updater,
            manual_check: false,
            restart: None,
            status: None,
            child_window: None, picker: None,
            focused: true,
            git_missing,
            title: String::new(),
            ctx: ctx.clone(),
        };
        let restored = app.session.as_ref().filter(|s| s.restored).map(|s| s.window.clone());
        let start = open.or_else(|| {
            if overview || restored.is_some() { return None; }
            app.settings
                .reopen_last
                .then(|| app.settings.last_repo.clone().map(PathBuf::from))
                .flatten()
                .filter(|p| p.is_dir())
        });
        if let Some(saved) = restored.and_then(|w| w.repository) {
            app.restore_repository(saved);
            app.refresh();
        } else if let Some(path) = start {
            app.open(path);
        }
        app.checkpoint_session();
        // Screenshot automation: start in a given view or dialog.
        match std::env::var("MINIGIT_VIEW").as_deref() {
            Ok("history") => {
                if let Some(repo) = &mut app.repo {
                    repo.view = View::History;
                }
            }
            Ok("preferences") => app.open_prefs(),
            Ok("shortcuts") => app.action(Action::Shortcuts, ctx),
            Ok("clone") => app.apply(Intent::CloneDialog),
            _ => {}
        }
        app
    }

    // ------------------------------------------------------------------
    // Repository lifecycle

    fn window_session(&self) -> crate::session::Window {
        crate::session::Window {
            files: self.settings.files.clone(), diff: self.settings.diff.clone(),
            history_all: self.settings.history_all, log_open: self.settings.log_open,
            repository: self.repo.as_ref().map(|r| crate::session::Repository {
                root: r.root.clone(), subject: r.commit_subject.clone(), description: r.commit_description.clone(),
                amend: r.amend, view: r.view, history_ref: r.history_ref.clone(), history_filter: r.history_filter.clone(),
                selected_commit: r.selected_commit.clone(), selection: r.selection.clone(),
            }),
        }
    }

    fn checkpoint_session(&mut self) {
        let window = self.window_session();
        if let Some(session) = &mut self.session && let Err(e) = session.checkpoint(window) {
            log::error!("Could not save window session: {e}");
        }
    }

    fn restore_repository(&mut self, saved: crate::session::Repository) {
        // Restore the draft even if the repository has moved or is temporarily unavailable.
        self.repo = Some(Repo::new(saved.root));
        if let Some(repo) = &mut self.repo {
            repo.commit_subject = saved.subject;
            repo.commit_description = saved.description;
            repo.amend = saved.amend;
            repo.view = saved.view;
            repo.history_ref = saved.history_ref;
            repo.history_filter = saved.history_filter;
            repo.selected_commit = saved.selected_commit;
            repo.selection = saved.selection;
        }
    }

    fn open(&mut self, path: PathBuf) {
        match repo::discover(&self.git, &path) {
            Ok(root) => {
                self.settings.add_recent(&root);
                self.update_projects(ProjectChange::Add(root.to_string_lossy().into_owned()));
                self.repo = Some(Repo::new(root));
                self.refresh();
            }
            Err(e) if e.message.contains("not a git repository") && path.is_dir() => {
                self.dialog = Some(Dialog::Confirm {
                    title: "Not a Git repository".into(),
                    message: format!("{} is not a Git repository. Create a new repository in this folder?", path.display()),
                    confirm: "Create Repository".into(),
                    danger: false,
                    intent: Box::new(Intent::InitAt(path)),
                });
            }
            Err(e) => self.show_error("Could not open repository", e),
        }
    }

    fn sync_projects(&mut self) {
        if let Some(store) = &self.projects {
            match store.load() {
                Ok(saved) => self.settings.projects = saved,
                Err(e) => log::warn!("Could not reload repositories: {e}"),
            }
        }
    }

    fn update_projects(&mut self, change: ProjectChange) {
        if let Some(store) = &self.projects {
            match store.update(change) {
                Ok(saved) => self.settings.projects = saved,
                Err(e) => self.notify_error(&format!("Could not save repositories: {e}")),
            }
        } else {
            change.apply(&mut self.settings.projects);
        }
    }

    fn forget_repository(&mut self, path: &str) {
        self.update_projects(ProjectChange::Remove(path.to_owned()));
        self.settings.recent.retain(|p| p != path);
        if self.settings.last_repo.as_deref() == Some(path) { self.settings.last_repo = None; }
    }

    fn add_project(&mut self, path: PathBuf) {
        match discover_project(&self.git, &path) {
            Ok(root) => {
                self.update_projects(ProjectChange::Add(root.to_string_lossy().into_owned()));
            }
            Err(e) => self.show_error("Could not add repository", e),
        }
    }

    fn open_child(&mut self, path: &str) {
        let Some(repo) = &self.repo else { return };
        match submodule::open_root(&self.git, &repo.root, path) {
            Ok(dir) => {
                self.child_window = Some(dir);
                self.ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            Err(e) => self.show_error("Could not open submodule", e),
        }
    }

    fn close_repo(&mut self) {
        self.repo = None;
        self.settings.last_repo = None;
    }

    fn refresh(&mut self) {
        let Some(repo) = &mut self.repo else { return };
        if repo.refreshing {
            repo.refresh_again = true;
            return;
        }
        repo.refreshing = true;
        let (git, root, scope) = (self.git.clone(), repo.root.clone(), repo.history_scope(self.settings.history_all));
        self.worker.serial("", move || Done::Snapshot {
            result: match &scope {
                HistoryScope::Head => repo::snapshot(&git, &root, false, LOG_LIMIT),
                HistoryScope::All => repo::snapshot(&git, &root, true, LOG_LIMIT),
                HistoryScope::Reference(_) => repo::snapshot_history(&git, &root, &scope, LOG_LIMIT),
            }.map(Box::new),
            root,
        });
    }

    /// Queue a repository operation. `label` is shown while it runs.
    fn run(
        &mut self,
        label: &str,
        after: After,
        op: impl FnOnce(&Git, &Path) -> Result<String, GitError> + Send + 'static,
    ) {
        let Some(repo) = &self.repo else { return };
        let (git, root, label_owned) = (self.git.clone(), repo.root.clone(), label.to_owned());
        self.worker.serial(format!("{label}…"), move || {
            git.progress.reset();
            Done::Op { label: label_owned, result: op(&git, &root), after }
        });
    }

    fn show_error(&mut self, title: &str, error: GitError) {
        if error.is_auth()
            && let Some(ask) = &self.askpass
        {
            ask.forget();
        }
        self.status = Some((format!("{title}."), true));
        self.dialog = Some(Dialog::Error { title: title.to_owned(), error });
    }

    fn notify(&mut self, message: impl Into<String>) {
        self.status = Some((message.into(), false));
    }

    // ------------------------------------------------------------------
    // Results from background jobs

    fn handle_done(&mut self, done: Done) {
        match done {
            Done::Snapshot { root, result } => {
                let Some(repo) = self.repo.as_mut().filter(|r| r.root == root) else { return };
                repo.refreshing = false;
                match result {
                    Ok(snap) if snap.history_scope != repo.history_scope(self.settings.history_all) => {
                        repo.refresh_again = true;
                    }
                    Ok(snap) => {
                        repo.load_error = None;
                        if snap.state != RepoState::Normal && repo.commit_draft_is_empty() {
                            repo.set_commit_message(snap.merge_msg.as_deref().unwrap_or_default());
                        }
                        repo.snap = Some(Arc::from(snap));
                        self.after_snapshot();
                    }
                    Err(e) => repo.load_error = Some(e),
                }
                if self.repo.as_ref().is_some_and(|r| r.refresh_again) {
                    self.repo.as_mut().unwrap().refresh_again = false;
                    self.refresh();
                }
            }
            Done::Op { label, result, after } => {
                match result {
                    Ok(message) => {
                        self.notify(message);
                        match after {
                            After::Refresh => {}
                            After::StashApplied => self.apply(Intent::ShowView(View::Changes)),
                            After::OpenSubmodule { parent, path } => {
                                if self.repo.as_ref().is_some_and(|r| r.root == parent) { self.open_child(&path); }
                            }
                            After::Committed => {
                                if let Some(repo) = &mut self.repo {
                                    repo.clear_commit_message();
                                    repo.amend = false;
                                }
                            }
                            After::Open(path) => {
                                self.open(path);
                                return;
                            }
                            After::RemoveRepository(path) => {
                                self.forget_repository(&path);
                                if self.repo.as_ref().is_some_and(|repo| repo.root == Path::new(&path)) { self.close_repo(); }
                                return;
                            }
                            After::PushTag(remote, tag) => {
                                self.run("Pushing tag", After::Refresh, move |g, r| repo::push_tag(g, r, &remote, &tag));
                            }
                        }
                    }
                    Err(e) if e.cancelled() => self.notify(format!("{label} cancelled")),
                    Err(e) if e.message.contains("is not fully merged") => {
                        let name = e.message.split('\'').nth(1).unwrap_or_default().to_owned();
                        self.apply(Intent::DeleteBranch { name, force: true });
                    }
                    Err(e) => {
                        let conflicts = after == After::StashApplied || e.hint().is_some_and(|h| h.contains("conflicts"));
                        self.show_error(&format!("{label} failed"), e);
                        if conflicts {
                            self.apply(Intent::ShowView(View::Changes));
                        }
                    }
                }
                self.refresh();
            }
            Done::Diff { generation, result } => {
                let opts = self.settings.diff.diff;
                let Some(repo) = self.repo.as_mut().filter(|r| r.diff_generation == generation) else { return };
                match result {
                    Ok(data) => {
                        repo.diff_error = None;
                        // Keep scroll position and folds when a refresh changed nothing.
                        let same = repo.diff.as_ref().is_some_and(|d| d.path == data.path)
                            && repo.diff.as_ref().is_some_and(|d| d.same_content(&data.old, &data.new));
                        if !same {
                            repo.diff = Some(DiffView::new(data.path, data.old, data.new, data.old_label, data.new_label, opts));
                        }
                    }
                    Err(e) => {
                        repo.diff = None;
                        repo.diff_error = Some(e.message);
                    }
                }
            }
            Done::Commit { hash, result, stash } => {
                let Some(repo) = self.repo.as_mut().filter(|r| {
                    r.view != View::Changes && (r.view == View::Stashes) == stash && r.selected_commit.as_deref() == Some(&hash)
                }) else {
                    return;
                };
                match result {
                    Ok(detail) => {
                        let staged = Selection::showing_index(&detail, repo.selection.as_ref());
                        let next = Selection::preview(&detail, repo.selection.as_ref(), staged);
                        repo.detail = Some(detail);
                        if let Some(sel) = next { self.select(sel); }
                    }
                    Err(e) => self.show_error(if stash { "Could not load stash" } else { "Could not load commit" }, e),
                }
            }
            Done::Tool { result, resolve } => match result {
                Ok(message) => {
                    if !message.is_empty() {
                        self.notify(message);
                    }
                    if let Some(path) = resolve
                        && let Some(file) = self.repo.as_ref().and_then(|r| r.file(&path)).cloned()
                    {
                        self.run("Marking resolved", After::Refresh, move |g, r| {
                            repo::resolve(g, r, &file, Resolution::AsIs)
                        });
                    } else {
                        self.refresh();
                    }
                }
                Err(message) => self.show_error("External tool failed", GitError::new(message)),
            },
        }
    }

    /// Keep the selection valid after the file list or history changed.
    fn after_snapshot(&mut self) {
        let Some(repo) = &self.repo else { return };
        let Some(snap) = &repo.snap else { return };
        if repo.view != View::Changes {
            if snap.history_scope != repo.history_scope(self.settings.history_all) { return; }
            let target = if repo.view == View::Stashes {
                repo.selected_commit.clone().filter(|h| snap.stashes.iter().any(|s| &s.hash == h))
                    .or_else(|| snap.stashes.first().map(|s| s.hash.clone()))
            } else {
                repo.selected_commit.clone().filter(|h| snap.log.iter().any(|c| &c.hash == h))
                    .or_else(|| snap.log.first().map(|c| c.hash.clone()))
            };
            match target {
                Some(hash) => self.select_commit(hash),
                None => {
                    let repo = self.repo.as_mut().unwrap();
                    repo.selected_commit = None;
                    repo.detail = None;
                    repo.selection = None;
                    repo.diff = None;
                }
            }
            return;
        }
        let exists = |sel: &Selection| match sel {
            Selection::Unchanged(p) => self.settings.files.show_unchanged && snap.unchanged.contains(p),
            Selection::Unstaged(p) => snap.files.iter().any(|f| f.path == *p && f.unstaged()),
            Selection::Staged(p) => snap.files.iter().any(|f| f.path == *p && f.staged()),
            Selection::Conflict(p) => snap.files.iter().any(|f| f.path == *p && f.kind == Kind::Conflict),
            Selection::CommitFile { .. } => false,
        };
        let next = match &repo.selection {
            Some(sel) if exists(sel) => Some(sel.clone()),
            Some(sel) => snap.files.iter().find(|f| f.path == sel.path()).map(Selection::for_file)
                .or_else(|| (self.settings.files.show_unchanged && snap.unchanged.iter().any(|p| p == sel.path()))
                    .then(|| Selection::Unchanged(sel.path().to_owned())))
                .or_else(|| first_change(snap)),
            None if repo.file_selection_cleared => None,
            None => first_change(snap),
        };
        match next {
            Some(sel) => self.select(sel),
            None => {
                let repo = self.repo.as_mut().unwrap();
                repo.selection = None;
                repo.diff = None;
            }
        }
    }

    fn select(&mut self, sel: Selection) {
        let Some(repo) = &mut self.repo else { return };
        let Some(snap) = &repo.snap else { return };
        if !matches!(sel, Selection::CommitFile { .. })
            && (snap.submodules.iter().any(|m| m.path == sel.path()) || repo.file(sel.path()).is_some_and(|f| f.sub.is_some()))
        {
            repo.selection = Some(sel);
            repo.file_selection_cleared = false;
            repo.diff_generation += 1;
            repo.diff = None;
            repo.diff_error = None;
            return;
        }
        let (old, new) = match &sel {
            Selection::Unchanged(path) => (Source::Worktree(path.clone()), Source::Worktree(path.clone())),
            Selection::Unstaged(path) => {
                let untracked = snap.files.iter().any(|f| f.path == *path && f.kind == Kind::Untracked);
                let old = if untracked { Source::Empty } else { Source::Index(0, path.clone()) };
                (old, Source::Worktree(path.clone()))
            }
            Selection::Staged(path) => {
                let orig = snap.files.iter().find(|f| f.path == *path).and_then(|f| f.orig.clone());
                let old = if snap.head.unborn() {
                    Source::Empty
                } else {
                    Source::Rev("HEAD".into(), orig.unwrap_or_else(|| path.clone()))
                };
                (old, Source::Index(0, path.clone()))
            }
            Selection::Conflict(path) => (Source::Index(2, path.clone()), Source::Index(3, path.clone())),
            Selection::CommitFile { hash, parent, file } => {
                let old = match parent {
                    Some(p) => Source::Rev(p.clone(), file.orig.clone().unwrap_or_else(|| file.path.clone())),
                    None => Source::Empty,
                };
                (old, Source::Rev(hash.clone(), file.path.clone()))
            }
        };
        let same_selection = repo.selection.as_ref() == Some(&sel);
        repo.file_selection_cleared = false;
        if !same_selection {
            repo.diff = None;
        }
        repo.selection = Some(sel.clone());
        repo.diff_generation += 1;
        let generation = repo.diff_generation;
        let (git, root) = (self.git.clone(), repo.root.clone());
        let path = sel.path().to_owned();
        self.worker.background(move || {
            let result = (|| {
                let old_bytes = old.read(&git, &root)?;
                let new_bytes = if old == new { old_bytes.clone() } else { new.read(&git, &root)? };
                Ok(DiffData {
                    old: TextDoc::from_bytes(&old_bytes),
                    new: TextDoc::from_bytes(&new_bytes),
                    old_label: old.label(&path),
                    new_label: new.label(&path),
                    path,
                })
            })();
            Done::Diff { generation, result }
        });
    }

    fn select_commit(&mut self, hash: String) {
        let Some(repo) = &mut self.repo else { return };
        if repo.selected_commit.as_deref() == Some(&hash) && repo.detail.is_some() {
            return;
        }
        let stash = repo.view == View::Stashes;
        let same = repo.selected_commit.as_ref() == Some(&hash);
        repo.diff_generation += 1;
        repo.diff_error = None;
        repo.selected_commit = Some(hash.clone());
        repo.detail = None;
        repo.diff = None;
        if !same {
            repo.selection = None;
        }
        let (git, root) = (self.git.clone(), repo.root.clone());
        self.worker.background(move || Done::Commit {
            result: if stash { stash::detail(&git, &root, &hash) } else { repo::commit_detail(&git, &root, &hash) },
            hash, stash,
        });
    }

    // ------------------------------------------------------------------
    // Intents

    pub fn apply(&mut self, intent: Intent) {
        let ctx = self.ctx.clone();
        let snap = self.repo.as_ref().and_then(|r| r.snap.clone());
        let unborn = snap.as_ref().is_some_and(|s| s.head.unborn());
        match intent {
            Intent::Select(sel) => self.select(sel),
            Intent::ClearFileSelection => {
                if let Some(repo) = &mut self.repo {
                    repo.selection = None;
                    repo.file_selection_cleared = true;
                    repo.diff_generation += 1;
                    repo.diff = None;
                    repo.diff_error = None;
                }
            }
            Intent::EditLines(edit) if edit.action == lines::Action::Stage => {
                self.run("Staging lines", After::Refresh, move |g, r| edit.apply(g, r))
            }
            Intent::EditLines(edit) => {
                let message = if edit.deletes_file() {
                    format!("Discarding all lines will delete the untracked file {}. This cannot be undone.", edit.path)
                } else {
                    let unit = if edit.count == 1 { "line" } else { "lines" };
                    format!("Discard {} selected {unit} in {}? This cannot be undone.", edit.count, edit.path)
                };
                self.confirm(
                    "Discard selected lines?",
                    message,
                    "Discard Lines",
                    true,
                    Intent::Confirmed(Box::new(Intent::EditLines(edit))),
                );
            }
            Intent::Stage(paths) => self.run("Staging", After::Refresh, move |g, r| repo::stage(g, r, &paths)),
            Intent::StageAll => self.run("Staging", After::Refresh, repo::stage_all),
            Intent::Unstage(paths) => {
                self.run("Unstaging", After::Refresh, move |g, r| repo::unstage(g, r, &paths, unborn))
            }
            Intent::UnstageAll => self.run("Unstaging", After::Refresh, move |g, r| repo::unstage_all(g, r, unborn)),
            Intent::Discard(file) => {
                let what = if file.kind == Kind::Untracked { "delete this untracked file" } else { "discard your changes to" };
                self.confirm(
                    "Discard changes?",
                    format!("This will permanently {what} {}. This cannot be undone.", file.path),
                    "Discard",
                    true,
                    Intent::Confirmed(Box::new(Intent::Discard(file))),
                );
            }
            Intent::Resolve(file, how) => {
                self.run("Resolving", After::Refresh, move |g, r| repo::resolve(g, r, &file, how))
            }
            Intent::MergeTool(file) => self.merge_tool(file),
            Intent::ExternalDiff(sel) => self.external_diff(sel),
            Intent::Commit { stage_all } => self.commit(stage_all),
            Intent::ContinueOp => {
                let Some(snap) = snap else { return };
                let message = self.repo.as_ref().map(Repo::commit_message).unwrap_or_default();
                let has_subject = self.repo.as_ref().is_some_and(|r| !r.commit_subject.trim().is_empty());
                if snap.conflicts().next().is_some() {
                    self.notify_error("Resolve all conflicts first.");
                    return;
                }
                if snap.state == RepoState::Merging && !has_subject {
                    self.notify_error("Enter a commit subject.");
                    return;
                }
                let state = snap.state;
                self.run(
                    "Continuing",
                    After::Committed,
                    move |g, r| repo::continue_op(g, r, state, &message),
                );
            }
            Intent::AbortOp => {
                let Some(snap) = snap else { return };
                self.confirm(
                    &format!("Abort {}?", snap.state.label().to_lowercase().replace(" in progress", "")),
                    "This returns the repository to the state before the operation started. Your conflict resolutions are lost."
                        .into(),
                    "Abort",
                    true,
                    Intent::Confirmed(Box::new(Intent::AbortOp)),
                );
            }
            Intent::LoadAmendMessage => {
                let Some(repo) = &mut self.repo else { return };
                if repo.commit_draft_is_empty()
                    && let Ok(msg) = self.git.cmd(&repo.root).args(["log", "-1", "--format=%B"]).quiet().text()
                {
                    repo.set_commit_message(&msg);
                }
            }
            Intent::Fetch => self.run("Fetch", After::Refresh, repo::fetch),
            Intent::Pull => {
                let mode = self.settings.pull_mode;
                self.run("Pull", After::Refresh, move |g, r| repo::pull(g, r, mode));
            }
            Intent::Push(options) => {
                let Some(snap) = snap else { return };
                if options.force_with_lease {
                    self.confirm(
                        "Force push?",
                        "This overwrites the remote branch with your local branch. It fails if someone else pushed in the meantime (--force-with-lease).".into(),
                        "Force Push",
                        true,
                        Intent::Confirmed(Box::new(Intent::Push(options))),
                    );
                    return;
                }
                self.run("Push", After::Refresh, move |g, r| repo::push(g, r, &snap, options));
            }
            Intent::Checkout(branch) => self.run("Checkout", After::Refresh, move |g, r| repo::checkout(g, r, &branch)),
            Intent::CheckoutRemote(branch) => {
                let Some(snap) = snap else { return };
                let local = branch.split_remote().map(|(_, n)| n.to_owned()).unwrap_or_default();
                let exists = snap.local_branches().any(|b| b.name == local);
                self.run("Checkout", After::Refresh, move |g, r| repo::checkout_remote(g, r, &branch, exists));
            }
            Intent::CheckoutCommit(rev) => self.confirm(
                "Check out commit?",
                format!(
                    "This puts the repository in “detached HEAD” state at {}. Create a branch to keep any commits you make there.",
                    &rev[..rev.len().min(8)]
                ),
                "Check Out",
                false,
                Intent::Confirmed(Box::new(Intent::CheckoutCommit(rev))),
            ),
            Intent::NewBranch { start } => {
                self.dialog = Some(Dialog::NewBranch {
                    name: String::new(),
                    start: start.unwrap_or_default(),
                    checkout: true,
                    focus: true,
                })
            }
            Intent::RenameBranch(old) => {
                self.dialog = Some(Dialog::RenameBranch { name: old.clone(), old, focus: true })
            }
            Intent::DeleteBranch { name, force } => self.confirm(
                "Delete branch?",
                if force {
                    format!("{name} has commits that are not merged. Deleting it loses them, unless another branch contains them.")
                } else {
                    format!("Delete the local branch {name}?")
                },
                "Delete",
                true,
                Intent::Confirmed(Box::new(Intent::DeleteBranch { name, force })),
            ),
            Intent::DeleteRemoteBranch(branch) => self.confirm(
                "Delete remote branch?",
                format!("Delete {} on the server? Others will no longer be able to fetch it.", branch.name),
                "Delete",
                true,
                Intent::Confirmed(Box::new(Intent::DeleteRemoteBranch(branch))),
            ),
            Intent::PushBranch(name) => {
                let Some(remote) = snap.as_ref().and_then(|s| s.default_remote()).map(str::to_owned) else {
                    self.notify_error("This repository has no remote.");
                    return;
                };
                self.run("Push", After::Refresh, move |g, r| repo::push_branch(g, r, &remote, &name));
            }
            Intent::Merge(branch) => {
                let Some(snap) = snap else { return };
                let branch = branch.or_else(|| {
                    snap.local_branches().find(|b| !b.head).map(|b| b.name.clone())
                });
                self.dialog = Some(Dialog::Merge { branch: branch.unwrap_or_default(), no_ff: false });
            }
            Intent::NewTag { target } => {
                let remote = snap.as_ref().and_then(|s| s.default_remote()).is_some();
                self.dialog = Some(Dialog::NewTag {
                    name: String::new(),
                    target: target.unwrap_or_default(),
                    message: String::new(),
                    push: false,
                    can_push: remote,
                    focus: true,
                });
            }
            Intent::DeleteTag(name) => self.confirm(
                "Delete tag?",
                format!("Delete the local tag {name}? Tags already pushed stay on the remote."),
                "Delete",
                true,
                Intent::Confirmed(Box::new(Intent::DeleteTag(name))),
            ),
            Intent::DeleteRemoteTag(name) => self.confirm(
                "Delete tag on remote?",
                format!("Delete the tag {name} on the server?"),
                "Delete",
                true,
                Intent::Confirmed(Box::new(Intent::DeleteRemoteTag(name))),
            ),
            Intent::PushTag(tag) => {
                let Some(remote) = snap.as_ref().and_then(|s| s.default_remote()).map(str::to_owned) else {
                    self.notify_error("This repository has no remote.");
                    return;
                };
                self.run("Push tag", After::Refresh, move |g, r| repo::push_tag(g, r, &remote, &tag));
            }
            Intent::PushAllTags => {
                let Some(remote) = snap.as_ref().and_then(|s| s.default_remote()).map(str::to_owned) else {
                    self.notify_error("This repository has no remote.");
                    return;
                };
                self.run("Push tags", After::Refresh, move |g, r| repo::push_all_tags(g, r, &remote));
            }
            Intent::EditSubmodule(old) => {
                let m = old.clone().unwrap_or_default();
                self.dialog = Some(Dialog::Submodule { old, path: m.path, url: m.url, branch: m.branch, focus: true, reveal: false });
            }
            Intent::OpenSubmodule(path) => {
                let Some(module) = snap.as_ref().and_then(|s| s.submodules.iter().find(|m| m.path == path)) else { return };
                if module.checkout.is_none() {
                    self.apply(Intent::UpdateSubmodule(module.clone(), false));
                } else {
                    self.open_child(&path);
                }
            }
            Intent::UpdateSubmodule(module, remote) => {
                let target = if remote { "the latest remote branch commit" } else { "the commit recorded in the parent index" };
                self.confirm("Update submodule?", format!("Check out {target} in {}? Git may fetch from {} and detach HEAD.", module.path, crate::git::redact(&module.url)),
                    if module.checkout.is_some() { "Update" } else { "Initialize" }, false,
                    Intent::Confirmed(Box::new(Intent::UpdateSubmodule(module, remote))));
            }
            Intent::RemoveSubmodule(module) => self.confirm(
                "Remove submodule?",
                format!("Remove {} from disk and stage its removal from this repository and .gitmodules? The remote repository stays intact.", module.path),
                "Remove Submodule", true, Intent::Confirmed(Box::new(Intent::RemoveSubmodule(module))),
            ),
            Intent::NewStash(paths) => {
                let Some(snap) = snap else { return };
                if !snap.can_stash() {
                    self.notify_error("Stashing requires a commit, local changes and no operation or conflict in progress.");
                    return;
                }
                let untracked = snap.files.iter().any(|f| f.kind == Kind::Untracked && (paths.is_empty() || paths.contains(&f.path)));
                self.dialog = Some(Dialog::NewStash { draft: Draft { paths, untracked, ..Default::default() }, focus: true });
            }
            Intent::ApplyStash(stash, remove) => {
                self.dialog = Some(Dialog::ApplyStash { stash, remove, restore_index: false });
            }
            Intent::DeleteStash(stash) => self.confirm(
                "Delete stash?",
                format!("{} · {}\n\nThis removes the saved changes without applying them. This cannot be undone in MiniGit.", stash.key, stash.message),
                "Delete Stash", true, Intent::Confirmed(Box::new(Intent::DeleteStash(stash))),
            ),
            Intent::CustomIgnore(pattern) => {
                self.dialog = Some(Dialog::CustomIgnore { pattern, focus: true });
            }
            Intent::AddRemote => {
                let name = if snap.as_ref().is_some_and(|s| s.remotes.is_empty()) { "origin" } else { "" };
                self.dialog = Some(Dialog::AddRemote { name: name.into(), url: String::new(), focus: true });
            }
            Intent::EditRemote(remote) => {
                self.dialog = Some(Dialog::EditRemote { url: remote.url.clone(), remote, focus: true, reveal: false });
            }
            Intent::RemoveRemote(name) => self.confirm(
                "Remove remote?",
                format!("Remove the remote {name} and its remote-tracking branches from this repository? Nothing on the server changes."),
                "Remove",
                true,
                Intent::Confirmed(Box::new(Intent::RemoveRemote(name))),
            ),
            Intent::SelectCommit(hash) => self.select_commit(hash),
            Intent::ShowHistoryRef(reference) => {
                if reference.is_some() { self.settings.history_all = false; }
                if let Some(repo) = &mut self.repo {
                    repo.history_ref = reference;
                    repo.view = View::History;
                    repo.selected_commit = None;
                    repo.selection = None;
                    repo.diff = None;
                    repo.diff_error = None;
                    repo.detail = None;
                    repo.diff_generation += 1;
                    self.refresh();
                }
            }
            Intent::ShowView(view) => {
                if let Some(repo) = &mut self.repo
                    && repo.view != view
                {
                    repo.view = view;
                    repo.selection = None;
                    repo.diff = None;
                    repo.detail = None;
                    self.after_snapshot();
                }
            }
            Intent::Open(path) => self.open(path),
            Intent::InitAt(path) => {
                let git = self.git.clone();
                let dest = path.clone();
                self.worker.serial("Creating repository…", move || Done::Op {
                    label: "Create repository".into(),
                    result: repo::init(&git, &dest),
                    after: After::Open(dest),
                });
            }
            Intent::CloneDialog => {
                self.dialog = Some(Dialog::Clone {
                    url: String::new(),
                    parent: self.settings.default_clone_dir(),
                    name: String::new(),
                    name_edited: false,
                    focus: true,
                })
            }
            Intent::PickOpen => self.pick(PickPurpose::Open),
            Intent::PickProject => self.pick(PickPurpose::Project),
            Intent::AddProject(path) => self.add_project(path),
            Intent::PickInit => self.pick(PickPurpose::Init),
            Intent::RemoveRecent(path) => self.settings.recent.retain(|r| *r != path),
            Intent::Bookmark(path) => self.update_projects(ProjectChange::Add(path)),
            Intent::EditRepositoryTitle(path) => {
                if let Some(project) = self.settings.projects.iter().find(|p| p.path() == path) {
                    self.dialog = Some(Dialog::RepositoryTitle { path, title: project.title().to_owned(), focus: true });
                }
            }
            Intent::SetRepositoryTitle { path, title } => self.update_projects(ProjectChange::SetTitle { path, title }),
            Intent::RemoveBookmark(path) | Intent::RemoveRepository { path, .. } => {
                self.dialog = Some(Dialog::RemoveRepository { path });
            }
            Intent::Reveal(path) => {
                if let Some(repo) = &self.repo {
                    let target = path.map_or_else(|| repo.root.clone(), |p| repo.root.join(p));
                    reveal(&target);
                } else if let Some(path) = path {
                    reveal(Path::new(&path));
                }
            }
            Intent::Copy(text) => {
                ctx.copy_text(text);
                self.notify("Copied");
            }
            Intent::Refresh => self.refresh(),
            Intent::Confirmed(inner) => self.confirmed(*inner, snap),
            Intent::CloseRepo => self.close_repo(),
            Intent::Run(op) => self.run_op(op),
        }
    }

    fn confirmed(&mut self, intent: Intent, snap: Option<Arc<Snapshot>>) {
        match intent {
            Intent::RemoveRepository { path, trash: false } => self.forget_repository(&path),
            Intent::RemoveRepository { path, trash: true } => {
                let git = self.git.clone();
                self.worker.serial("Moving repository to Trash…", move || Done::Op {
                    label: "Move repository to Trash".into(),
                    result: move_repository_to_trash(&git, Path::new(&path)),
                    after: After::RemoveRepository(path),
                });
            }
            Intent::RemoveSubmodule(module) => self.run("Remove submodule", After::Refresh, move |g, r| submodule::remove(g, r, &module)),
            Intent::UpdateSubmodule(module, remote) => {
                let Some(repo) = &self.repo else { return };
                let after = if module.checkout.is_none() {
                    After::OpenSubmodule { parent: repo.root.clone(), path: module.path.clone() }
                } else { After::Refresh };
                self.run("Update submodule", after, move |g, r| submodule::update(g, r, &module, remote));
            }
            Intent::DeleteStash(stash) => self.run("Delete stash", After::Refresh, move |g, r| stash::delete(g, r, &stash)),
            Intent::Discard(file) => self.run("Discard", After::Refresh, move |g, r| repo::discard(g, r, &file)),
            Intent::EditLines(edit) => self.run("Discarding lines", After::Refresh, move |g, r| edit.apply(g, r)),
            Intent::AbortOp => {
                let Some(state) = snap.map(|s| s.state) else { return };
                self.run("Abort", After::Committed, move |g, r| repo::abort(g, r, state));
            }
            Intent::Push(options) => {
                let Some(snap) = snap else { return };
                self.run("Force push", After::Refresh, move |g, r| repo::push(g, r, &snap, options));
            }
            Intent::CheckoutCommit(rev) => {
                self.run("Checkout", After::Refresh, move |g, r| repo::checkout_commit(g, r, &rev))
            }
            Intent::DeleteBranch { name, force } => {
                self.run("Delete branch", After::Refresh, move |g, r| repo::delete_branch(g, r, &name, force));
            }
            Intent::DeleteRemoteBranch(branch) => {
                let Some((remote, name)) = branch.split_remote().map(|(a, b)| (a.to_owned(), b.to_owned())) else {
                    return;
                };
                self.run("Delete remote branch", After::Refresh, move |g, r| {
                    repo::delete_remote_branch(g, r, &remote, &name)
                });
            }
            Intent::DeleteTag(name) => self.run("Delete tag", After::Refresh, move |g, r| repo::delete_tag(g, r, &name)),
            Intent::DeleteRemoteTag(name) => {
                let Some(remote) = snap.as_ref().and_then(|s| s.default_remote()).map(str::to_owned) else { return };
                self.run("Delete remote tag", After::Refresh, move |g, r| repo::delete_remote_tag(g, r, &remote, &name));
            }
            Intent::RemoveRemote(name) => {
                self.run("Remove remote", After::Refresh, move |g, r| repo::remove_remote(g, r, &name))
            }
            other => self.apply(other),
        }
    }

    fn run_op(&mut self, op: Op) {
        match op {
            Op::Clone { url, dest } => {
                let git = self.git.clone();
                let target = dest.clone();
                if let Some(parent) = dest.parent() {
                    self.settings.clone_dir = parent.to_string_lossy().into_owned();
                }
                self.worker.serial("Cloning…", move || {
                    git.progress.reset();
                    Done::Op { label: "Clone".into(), result: repo::clone(&git, &url, &target), after: After::Open(target) }
                });
            }
            Op::CreateBranch { name, start, checkout } => self.run("Create branch", After::Refresh, move |g, r| {
                repo::create_branch(g, r, &name, start.as_deref(), checkout)
            }),
            Op::RenameBranch { old, new } => {
                self.run("Rename branch", After::Refresh, move |g, r| repo::rename_branch(g, r, &old, &new))
            }
            Op::Merge { rev, no_ff } => self.run("Merge", After::Refresh, move |g, r| repo::merge(g, r, &rev, no_ff)),
            Op::CreateTag { name, target, message, push } => {
                let remote = self.repo.as_ref().and_then(|r| r.snap.as_ref()).and_then(|s| s.default_remote());
                let after = match (push, remote) {
                    (true, Some(remote)) => After::PushTag(remote.to_owned(), name.clone()),
                    _ => After::Refresh,
                };
                self.run("Create tag", after, move |g, r| repo::create_tag(g, r, &name, target.as_deref(), &message));
            }
            Op::SaveSubmodule { old, path, url, branch } => {
                let label = if old.is_some() { "Edit submodule" } else { "Add submodule" };
                self.run(label, After::Refresh, move |g, r| submodule::save(g, r, old.as_ref(), &path, &url, &branch))
            }
            Op::CreateStash(draft) => self.run("Create stash", After::Refresh, move |g, r| stash::create(g, r, &draft)),
            Op::ApplyStash { stash, restore_index, remove } => {
                self.run("Apply stash", After::StashApplied, move |g, r| stash::apply(g, r, &stash, restore_index, remove))
            }
            Op::Ignore(pattern) => {
                self.run("Update .gitignore", After::Refresh, move |_, root| crate::git::ignore::append(root, &pattern))
            }
            Op::AddRemote { name, url } => {
                self.run("Add remote", After::Refresh, move |g, r| repo::add_remote(g, r, &name, &url))
            }
            Op::EditRemote { remote, url } => {
                self.run("Edit remote URL", After::Refresh, move |g, r| repo::set_remote_url(g, r, &remote, &url))
            }
        }
    }

    fn confirm(&mut self, title: &str, message: String, confirm: &str, danger: bool, intent: Intent) {
        self.dialog = Some(Dialog::Confirm {
            title: title.to_owned(),
            message,
            confirm: confirm.to_owned(),
            danger,
            intent: Box::new(intent),
        });
    }

    fn notify_error(&mut self, message: &str) {
        self.status = Some((message.to_owned(), true));
    }

    fn commit(&mut self, stage_all: bool) {
        let Some(repo) = &self.repo else { return };
        let Some(snap) = &repo.snap else { return };
        let message = repo.commit_message();
        if repo.commit_subject.trim().is_empty() {
            self.notify_error("Enter a commit subject.");
            return;
        }
        let amend = repo.amend;
        let nothing_staged = !snap.files.iter().any(FileStatus::staged);
        if nothing_staged && !stage_all && !amend {
            self.notify_error("Nothing is staged. Stage the files to commit first.");
            return;
        }
        self.run("Commit", After::Committed, move |g, r| {
            if stage_all {
                repo::stage_all(g, r)?;
            }
            repo::commit(g, r, &message, amend)
        });
    }

    // ------------------------------------------------------------------
    // External tools

    fn external_diff(&mut self, sel: Selection) {
        let Some(repo) = &self.repo else { return };
        let (git, root) = (self.git.clone(), repo.root.clone());
        if self.settings.diff_tool == Tool::GitConfig {
            let args: Vec<String> = match &sel {
                Selection::Unchanged(p) | Selection::Unstaged(p) | Selection::Conflict(p) => vec!["--".into(), p.clone()],
                Selection::Staged(p) => vec!["--cached".into(), "--".into(), p.clone()],
                Selection::CommitFile { hash, parent, file } => {
                    let mut a = Vec::new();
                    if let Some(parent) = parent {
                        a.push(parent.clone());
                    }
                    a.extend([hash.clone(), "--".into(), file.path.clone()]);
                    a
                }
            };
            self.worker.background(move || Done::Tool {
                result: git.cmd(&root).args(["difftool", "-y"]).args(args).run().map(|_| String::new()).map_err(|e| e.message),
                resolve: None,
            });
            return;
        }
        let Some(template) = tools::template(self.settings.diff_tool, &self.settings.diff_cmd, false) else {
            self.notify_error("Choose an external diff tool in Preferences.");
            return;
        };
        let untracked = matches!(&sel, Selection::Unstaged(p) if repo.file(p).is_some_and(|f| f.kind == Kind::Untracked));
        self.worker.background(move || {
            let result = (|| -> Result<String, String> {
                let path = sel.path().to_owned();
                let write = |src: Source, tag: &str| -> Result<PathBuf, String> {
                    if let Source::Worktree(p) = &src {
                        let full = root.join(p);
                        if full.exists() {
                            return Ok(full);
                        }
                    }
                    let bytes = src.read(&git, &root).map_err(|e| e.message)?;
                    tools::temp_file(&path, tag, &bytes).map_err(|e| e.to_string())
                };
                let (old, new) = match &sel {
                    Selection::Unchanged(p) => (Source::Worktree(p.clone()), Source::Worktree(p.clone())),
                    Selection::Unstaged(p) => (
                        if untracked { Source::Empty } else { Source::Index(0, p.clone()) },
                        Source::Worktree(p.clone()),
                    ),
                    Selection::Staged(p) => (Source::Rev("HEAD".into(), p.clone()), Source::Index(0, p.clone())),
                    Selection::Conflict(p) => (Source::Index(2, p.clone()), Source::Index(3, p.clone())),
                    Selection::CommitFile { hash, parent, file } => (
                        parent.clone().map_or(Source::Empty, |p| {
                            Source::Rev(p, file.orig.clone().unwrap_or_else(|| file.path.clone()))
                        }),
                        Source::Rev(hash.clone(), file.path.clone()),
                    ),
                };
                let files = ToolFiles { local: write(old, "OLD")?, remote: write(new, "NEW")?, base: None, merged: None };
                tools::run(&git, &template, &files, &root).map(|_| String::new())
            })();
            Done::Tool { result, resolve: None }
        });
    }

    fn merge_tool(&mut self, file: FileStatus) {
        let Some(repo) = &self.repo else { return };
        let (git, root) = (self.git.clone(), repo.root.clone());
        let path = file.path.clone();
        if self.settings.merge_tool == Tool::GitConfig {
            self.notify(format!("Waiting for the merge tool to finish {}…", repo::file_name(&path)));
            self.worker.background(move || Done::Tool {
                result: git
                    .cmd(&root)
                    .args(["mergetool", "-y", "--"])
                    .arg(&path)
                    .run()
                    .map(|_| "Merge tool finished".into())
                    .map_err(|e| e.message),
                resolve: None,
            });
            return;
        }
        let Some(template) = tools::template(self.settings.merge_tool, &self.settings.merge_cmd, true) else {
            self.notify_error("Choose a merge tool in Preferences.");
            return;
        };
        self.notify(format!("Waiting for the merge tool to finish {}…", repo::file_name(&path)));
        self.worker.background(move || match tools::merge_file(&git, &root, &template, &path) {
            Ok((message, resolved)) => {
                Done::Tool { result: Ok(if resolved { String::new() } else { message }), resolve: resolved.then_some(path) }
            }
            Err(e) => Done::Tool { result: Err(e), resolve: None },
        });
    }

    // ------------------------------------------------------------------
    // Folder pickers (asynchronous native sheets, polled every frame)

    fn pick(&mut self, purpose: PickPurpose) {
        if self.picker.is_some() {
            return;
        }
        let title = match purpose {
            PickPurpose::Open => "Open Repository",
            PickPurpose::Project => "Add Git Repository",
            PickPurpose::Init => "Choose a Folder for the New Repository",
            PickPurpose::CloneParent => "Choose Where to Clone",
        };
        let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
        if let Some(home) = std::env::var_os("HOME") {
            dialog = dialog.set_directory(home);
        }
        if matches!(purpose, PickPurpose::Init) {
            dialog = dialog.set_can_create_directories(true);
        }
        let result = dialog.pick_folder();
        self.picker = Some(Picker {
            purpose,
            result: Box::pin(async move { result.await.map(|f| f.path().to_owned()) }),
        });
        self.poll_picker();
    }

    fn poll_picker(&mut self) {
        let Some(picker) = &mut self.picker else { return };
        let waker = Waker::from(Arc::new(RepaintWake(self.ctx.clone())));
        let Poll::Ready(path) = picker.result.as_mut().poll(&mut Context::from_waker(&waker)) else { return };
        let purpose = picker.purpose;
        self.picker = None;
        let Some(path) = path else { return };
        match purpose {
            PickPurpose::Open => self.open(path),
            PickPurpose::Project => self.add_project(path),
            PickPurpose::Init => {
                if repo::discover(&self.git, &path).is_ok_and(|root| root == path) {
                    self.open(path);
                } else {
                    self.apply(Intent::InitAt(path));
                }
            }
            PickPurpose::CloneParent => {
                if let Some(Dialog::Clone { parent, .. }) = &mut self.dialog {
                    *parent = path.to_string_lossy().into_owned();
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Menu actions and keyboard shortcuts

    fn action(&mut self, action: Action, ctx: &egui::Context) {
        let has_repo = self.repo.as_ref().is_some_and(|r| r.snap.is_some());
        let intent = match action {
            Action::About => {
                self.about_open = true;
                None
            }
            Action::Preferences => {
                self.open_prefs();
                None
            }
            Action::CheckUpdates => {
                self.update_action(ctx, UpdateAction::Check);
                None
            }
            Action::Quit | Action::NewWindow | Action::CloseWindow | Action::Reopen => {
                platform::push_action(action);
                None
            }
            Action::OpenRepo => Some(Intent::PickOpen),
            Action::CloneRepo => Some(Intent::CloneDialog),
            Action::InitRepo => Some(Intent::PickInit),
            Action::CloseRepo => {
                self.close_repo();
                None
            }
            Action::Refresh => Some(Intent::Refresh),
            Action::ShowChanges => Some(Intent::ShowView(View::Changes)),
            Action::ShowHistory => Some(Intent::ShowView(View::History)),
            Action::ToggleLog => {
                self.settings.log_open = !self.settings.log_open;
                None
            }
            Action::Fetch if has_repo => Some(Intent::Fetch),
            Action::Pull if has_repo => Some(Intent::Pull),
            Action::Push if has_repo => Some(Intent::Push(PushOptions::default())),
            Action::NewBranch if has_repo => Some(Intent::NewBranch { start: None }),
            Action::Merge if has_repo => Some(Intent::Merge(None)),
            Action::NewTag if has_repo => Some(Intent::NewTag { target: None }),
            Action::Reveal if has_repo => Some(Intent::Reveal(None)),
            Action::Shortcuts => {
                self.open_prefs();
                self.prefs.as_mut().unwrap().tab = dialogs::Tab::Shortcuts;
                None
            }
            #[cfg(target_os = "macos")]
            Action::Hide | Action::HideOthers | Action::Minimize => {
                platform::menu::window_action(action);
                None
            }
            Action::Website => {
                ctx.open_url(egui::OpenUrl::new_tab(WEBSITE));
                None
            }
            _ => None,
        };
        if let Some(intent) = intent {
            self.apply(intent);
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let blocked = self.dialog.is_some() || self.prefs.is_some() || self.about_open || self.prompt.is_some()
            || egui::Popup::is_any_open(ctx);
        if let Some(prefs) = &mut self.prefs && self.prompt.is_none() && self.dialog.is_none() {
            prefs.editor.capture(ctx, &mut self.settings.bindings);
        }
        self.settings.bindings.publish(ctx, blocked);
        let mut out = Vec::new();
        let typing = ctx.text_edit_focused();
        let actions = shortcuts::take(ctx, |command, mods| {
            matches!(command, Command::Menu(_) | Command::Commit) && (!typing || mods.command || mods.ctrl)
        });
        for (command, repeat) in actions {
            if repeat { continue; }
            match command {
                Command::Menu(action) => out.push(action),
                Command::Commit if self.repo.as_ref().is_some_and(|r| r.view == View::Changes) => {
                    let stage_all = self.repo.as_ref().and_then(|r| r.snap.as_ref())
                        .is_some_and(|s| !s.files.iter().any(FileStatus::staged) && s.files.iter().any(FileStatus::stageable));
                    self.apply(Intent::Commit { stage_all });
                }
                _ => {}
            }
        }
        out
    }

    #[cfg(target_os = "macos")]
    fn sync_menu(&self) {
        platform::menu::sync(&self.settings.bindings, self.prefs.as_ref().is_some_and(|p| p.editor.recording()));
    }

    fn open_prefs(&mut self) {
        let (name, email) = repo::identity(&self.git);
        self.prefs = Some(PrefsState {
            tab: dialogs::Tab::General,
            editor: Default::default(),
            identity_saved: (name.clone(), email.clone()),
            name,
            email,
            git_version: self.git.version().map_err(|e| e.message),
        });
    }

    // ------------------------------------------------------------------
    // UI

    fn toolbar(&mut self, ui: &mut Ui, intents: &mut Vec<Intent>) {
        let pal = theme::palette(ui.ctx());
        let frame = egui::Frame::new().fill(pal.toolbar).inner_margin(Margin::symmetric(10, 7));
        egui::Panel::top(crate::ui::window_id(ui.ctx(), "toolbar")).frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(snap) = self.repo.as_ref().and_then(|r| r.snap.clone()) {
                    self.repo_buttons(ui, &snap, intents);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.app_menu(ui);
                    self.update_pill(ui);
                });
            });
        });
    }

    fn repo_buttons(&mut self, ui: &mut Ui, snap: &Snapshot, intents: &mut Vec<Intent>) {
        let tip = |action, description: &str| self.settings.bindings.tip(Command::Menu(action), description);
        let busy = self.worker.pending() > 0;
        let has_remote = !snap.remotes.is_empty();
        if ui
            .add_enabled(has_remote && !busy, egui::Button::new("⟳ Fetch"))
            .on_hover_text(tip(Action::Fetch, "Download new commits from all remotes"))
            .clicked()
        {
            intents.push(Intent::Fetch);
        }
        let behind = snap.head.behind;
        let pull = if behind > 0 { format!("↓ Pull {behind}") } else { "↓ Pull".into() };
        if ui
            .add_enabled(snap.head.upstream.is_some() && !busy, egui::Button::new(pull))
            .on_hover_text(tip(Action::Pull, &format!("Get and merge commits from {}", snap.head.upstream.as_deref().unwrap_or("the upstream branch"))))
            .clicked()
        {
            intents.push(Intent::Pull);
        }
        let ahead = snap.head.ahead;
        let push_label = match (&snap.head.upstream, ahead) {
            (None, _) => "↑ Publish".to_owned(),
            (Some(_), 0) => "↑ Push".to_owned(),
            (Some(_), n) => format!("↑ Push {n}"),
        };
        let can_push = has_remote && snap.head.branch.is_some() && !snap.head.unborn() && !busy;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            if ui
                .add_enabled(can_push, egui::Button::new(push_label))
                .on_hover_text(tip(Action::Push, "Upload your commits"))
                .clicked()
            {
                intents.push(Intent::Push(PushOptions::default()));
            }
            ui.add_enabled_ui(can_push, |ui| {
                ui.menu_button("▾", |ui| {
                    if ui.button("Push with tags").clicked() {
                        intents.push(Intent::Push(PushOptions { tags: true, force_with_lease: false }));
                    }
                    if ui.button("Push all tags").clicked() {
                        intents.push(Intent::PushAllTags);
                    }
                    ui.separator();
                    if ui.button("Force push (with lease)…").clicked() {
                        intents.push(Intent::Push(PushOptions { tags: false, force_with_lease: true }));
                    }
                });
            });
        });
        ui.add_space(8.0);
        if ui.button("+ Branch").on_hover_text(tip(Action::NewBranch, "Create a branch")).clicked() {
            intents.push(Intent::NewBranch { start: None });
        }
        if ui
            .add_enabled(!snap.head.unborn(), egui::Button::new("⤵ Merge"))
            .on_hover_text(tip(Action::Merge, &format!("Merge a branch into {}", snap.current_branch().unwrap_or("HEAD"))))
            .clicked()
        {
            intents.push(Intent::Merge(None));
        }
        if ui
            .add_enabled(!snap.head.unborn(), egui::Button::new("🏷 Tag"))
            .on_hover_text(tip(Action::NewTag, "Tag the current commit"))
            .clicked()
        {
            intents.push(Intent::NewTag { target: None });
        }
        let label = if cfg!(target_os = "macos") { "Show in Finder" } else { "Open Folder" };
        if ui.button(format!("🗀 {label}")).on_hover_text(tip(Action::Reveal, label)).clicked() {
            intents.push(Intent::Reveal(None));
        }
    }

    /// Settings, About and update entries; the native menu has them on macOS too.
    fn app_menu(&mut self, ui: &mut Ui) {
        let mut action = None;
        ui.menu_button(RichText::new("☰").size(15.0), |ui| {
            ui.set_min_width(200.0);
            for (label, a) in [
                ("Preferences…", Action::Preferences),
                ("Keyboard Shortcuts", Action::Shortcuts),
                ("Show / Hide Log", Action::ToggleLog),
                ("Check for Updates…", Action::CheckUpdates),
                ("About MiniGit", Action::About),
            ] {
                if ui.button(label).clicked() {
                    action = Some(a);
                }
            }
            if !cfg!(target_os = "macos") {
                ui.separator();
                if ui.button("New Window").clicked() {
                    action = Some(Action::NewWindow);
                }
                for (label, a) in [
                    ("Open Repository…", Action::OpenRepo),
                    ("Clone Repository…", Action::CloneRepo),
                    ("New Repository…", Action::InitRepo),
                    ("Close Repository", Action::CloseRepo),
                    ("Close Window", Action::CloseWindow),
                ] {
                    if ui.button(label).clicked() { action = Some(a); }
                }
                if ui.button("Quit").clicked() {
                    action = Some(Action::Quit);
                }
            }
        });
        if let Some(a) = action {
            self.action(a, &ui.ctx().clone());
        }
    }

    fn update_action(&mut self, ctx: &egui::Context, action: UpdateAction) {
        match action {
            UpdateAction::Check => {
                self.manual_check = true;
                self.updater.check(ctx);
            }
            UpdateAction::Install(manifest) => {
                self.manual_check = true;
                self.updater.install(ctx, manifest);
            }
            UpdateAction::Restart(bundle) => self.restart = Some(bundle),
            UpdateAction::OpenRelease(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
        }
    }

    fn update_pill(&mut self, ui: &mut Ui) {
        let state = self.updater.state();
        if self.manual_check && matches!(state, UpdateState::Checking) {
            ui.spinner();
        } else if let Some(action) = widgets::update_control(ui, &state) {
            self.update_action(ui.ctx(), action);
        }
    }

    // Manual checks and installs can also start on the overview, which has no toolbar.
    fn update_feedback(&mut self) {
        if !self.manual_check {
            return;
        }
        match self.updater.state() {
            UpdateState::Checking | UpdateState::Installing(_) => return,
            UpdateState::UpToDate => self.notify(format!("MiniGit {} is up to date.", crate::update::CURRENT)),
            UpdateState::Failed(e) => self.notify_error(&e),
            _ => {}
        }
        self.manual_check = false;
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let pal = theme::palette(ui.ctx());
        let frame = egui::Frame::new().fill(pal.toolbar).inner_margin(Margin::symmetric(10, 4));
        egui::Panel::bottom(crate::ui::window_id(ui.ctx(), "status")).frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(20.0);
                if let Some(label) = self.worker.busy() {
                    ui.spinner();
                    ui.label(RichText::new(label).strong());
                    let progress = self.git.progress.line.lock().unwrap().clone();
                    if !progress.is_empty() {
                        ui.add(egui::Label::new(RichText::new(progress).color(pal.text_dim).monospace()).truncate());
                    }
                    if ui.small_button("Cancel").on_hover_text("Stop the running network operation").clicked() {
                        self.git.progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                } else if let Some((message, error)) = &self.status {
                    let color = if *error { pal.del_fg } else { pal.text_dim };
                    let icon = if *error { "⚠" } else { "✔" };
                    ui.add(egui::Label::new(RichText::new(format!("{icon} {message}")).color(color)).truncate());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let failures = self.git.log.lock().unwrap().iter().rev().take(20).filter(|e| !e.ok).count();
                    let label = if failures > 0 && !self.settings.log_open { "Log •" } else { "Log" };
                    widgets::toggle(ui, &mut self.settings.log_open, label, &self.settings.bindings.tip(Command::Menu(Action::ToggleLog), "Git commands and their output"));
                });
            });
        });
    }

    fn log_panel(&mut self, ui: &mut Ui) {
        if !self.settings.log_open {
            return;
        }
        let pal = theme::palette(ui.ctx());
        let frame = egui::Frame::new().fill(pal.bg).inner_margin(Margin::symmetric(10, 6)).stroke(Stroke::new(1.0, pal.border));
        egui::Panel::bottom(crate::ui::window_id(ui.ctx(), "log")).resizable(true).default_size(180.0).size_range(80.0..=600.0).frame(frame).show(ui, |ui| {
            let entries = self.git.log.lock().unwrap().clone();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Git log").strong());
                ui.label(RichText::new("Commands MiniGit ran, newest last").color(pal.text_dim).size(12.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Clear").clicked() {
                        self.git.log.lock().unwrap().clear();
                    }
                });
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                if entries.is_empty() {
                    ui.label(RichText::new("No commands yet.").color(pal.text_dim));
                }
                for e in &entries {
                    let color = if e.ok { pal.accent } else { pal.del_fg };
                    ui.add(egui::Label::new(RichText::new(format!("$ {}", e.command)).monospace().color(color)).wrap());
                    if !e.output.is_empty() {
                        ui.add(
                            egui::Label::new(RichText::new(&e.output).monospace().size(11.5).color(if e.ok {
                                pal.text_dim
                            } else {
                                pal.del_fg
                            }))
                            .wrap()
                            .selectable(true),
                        );
                    }
                    ui.add_space(4.0);
                }
            });
        });
    }

    fn repo_ui(&mut self, ui: &mut Ui, intents: &mut Vec<Intent>) {
        let pal = theme::palette(ui.ctx());
        let Some(repo) = &mut self.repo else { return };
        if repo.snap.is_none() {
            egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(pal.bg)).show(ui, |ui| {
                ui.add_space(80.0);
                ui.vertical_centered(|ui| match &repo.load_error {
                    Some(e) => {
                        ui.label(RichText::new("Could not read the repository").size(18.0).strong().color(pal.del_fg));
                        ui.add_space(6.0);
                        ui.label(RichText::new(&e.message).color(pal.text_dim));
                        if let Some(h) = e.hint() {
                            ui.label(h);
                        }
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.add_space((ui.available_width() - 180.0).max(0.0) / 2.0);
                            if ui.button("Try Again").clicked() {
                                intents.push(Intent::Refresh);
                            }
                            if ui.button("Close").clicked() {
                                intents.push(Intent::RemoveRecent(repo.root.to_string_lossy().into_owned()));
                                intents.push(Intent::CloseRepo);
                            }
                        });
                    }
                    None => {
                        ui.spinner();
                        ui.label(RichText::new(format!("Reading {}…", repo.name)).color(pal.text_dim));
                    }
                });
            });
            return;
        }
        let snap = repo.snap.clone().unwrap();
        let history_ref = match repo.history_scope(self.settings.history_all) {
            HistoryScope::Head => snap.current_branch().map(|name| format!("refs/heads/{name}")),
            HistoryScope::All => None,
            HistoryScope::Reference(reference) => Some(reference),
        };
        egui::Panel::left(crate::ui::window_id(ui.ctx(), "sidebar"))
            .resizable(true)
            .default_size(230.0)
            .size_range(170.0..=420.0)
            .frame(egui::Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(8, 8)))
            .show(ui, |ui| crate::ui::sidebar::ui(ui, &snap, repo.view, &repo.root, history_ref.as_deref(), intents));
        let tools = ToolAvailability {
            diff: self.settings.diff_tool != Tool::None,
            merge: self.settings.merge_tool != Tool::None,
        };
        match repo.view {
            View::Changes => crate::ui::changes::ui(ui, repo, &mut self.settings.diff, &mut self.settings.files, tools, intents),
            View::History | View::Stashes => {
                crate::ui::history::ui(ui, repo, &mut self.settings, tools, intents)
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, intents: &mut Vec<Intent>) {
        if let Some(dialog) = &mut self.dialog {
            let snap = self.repo.as_ref().and_then(|r| r.snap.as_deref());
            match dialogs::ui(ctx, dialog, snap, &self.git) {
                DialogResult::None => {}
                DialogResult::Close => self.dialog = None,
                DialogResult::Submit(intent) => {
                    self.dialog = None;
                    intents.push(intent);
                }
                DialogResult::PickCloneParent => self.pick(PickPurpose::CloneParent),
            }
        }
        if self.about_open && dialogs::about(ctx) {
            self.about_open = false;
        }
        if let Some(prefs) = &mut self.prefs {
            let update = self.updater.state();
            let previous_git = self.settings.git_path.clone();
            let out = dialogs::preferences(ctx, &mut self.settings, prefs, &update, &self.git);
            if self.settings.git_path != previous_git {
                self.git = self.git.with_exe(&self.settings.git_path);
                prefs.git_version = self.git.version().map_err(|e| e.message);
                self.git_missing = prefs.git_version.clone().err();
            }
            if out.save_identity {
                let (name, email) = (prefs.name.clone(), prefs.email.clone());
                match repo::set_identity(&self.git, &name, &email) {
                    Ok(m) => {
                        prefs.identity_saved = (name, email);
                        self.notify(m);
                    }
                    Err(e) => self.show_error("Could not save identity", e),
                }
            }
            if let Some(action) = out.update {
                self.update_action(ctx, action);
            }
            if out.close {
                self.prefs = None;
            }
        }
        self.prompt_ui(ctx);
    }

    /// Credential prompts from git / ssh (see `crate::askpass`).
    fn prompt_ui(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.prompt else { return };
        let kind = state.prompt.kind();
        let pal = theme::palette(ctx);
        let mut answer: Option<Option<String>> = None;
        let modal = widgets::dialog_modal(ctx, "askpass").show(ctx, |ui| {
            ui.set_width(420.0);
            widgets::dialog_title(
                ui,
                match kind {
                    PromptKind::Confirm => "Confirm connection",
                    _ => "Authentication required",
                },
            );
            ui.add(egui::Label::new(RichText::new(state.prompt.text.trim()).color(pal.text)).wrap());
            ui.add_space(10.0);
            if kind == PromptKind::Confirm {
                widgets::hint(ui, "Only continue if you trust this server and the fingerprint is the one you expect.");
            } else {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut state.input)
                        .password(kind == PromptKind::Secret)
                        .desired_width(f32::INFINITY)
                        .hint_text(if kind == PromptKind::Secret { "Password or token" } else { "" }),
                );
                if !edit.has_focus() && !edit.lost_focus() {
                    edit.request_focus();
                }
                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    answer = Some(Some(state.input.clone()));
                }
                ui.add_space(8.0);
                ui.checkbox(&mut state.remember, "Remember until MiniGit quits");
                if kind == PromptKind::Secret {
                    widgets::hint(
                        ui,
                        "After a successful login, Git stores the credentials with its credential helper, if one is configured.",
                    );
                }
            }
            widgets::dialog_footer(ui, |ui| {
                let ok = if kind == PromptKind::Confirm { "Connect" } else { "Continue" };
                if widgets::primary_button(ui, ok, true).clicked() {
                    answer = Some(Some(if kind == PromptKind::Confirm { "yes".into() } else { state.input.clone() }));
                }
                if widgets::secondary_button(ui, "Cancel").clicked() {
                    answer = Some(if kind == PromptKind::Confirm { Some("no".into()) } else { None });
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(None);
        }
        if let Some(answer) = answer {
            let state = self.prompt.take().unwrap();
            if let (Some(a), true, Some(ask)) = (&answer, state.remember, &self.askpass)
                && kind != PromptKind::Confirm
            {
                ask.remember(&state.prompt.text, a);
            }
            state.prompt.answer(answer);
        }
    }

    fn window_title(&self) -> String {
        match &self.repo {
            Some(r) => match r.snap.as_ref().and_then(|s| s.head.branch.as_deref()) {
                Some(b) => format!("{} — {b}", r.name),
                None => r.name.clone(),
            },
            None => "Repositories".into(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ToolAvailability {
    pub diff: bool,
    pub merge: bool,
}

fn first_change(snap: &Snapshot) -> Option<Selection> {
    snap.conflicts()
        .next()
        .map(|f| Selection::Conflict(f.path.clone()))
        .or_else(|| snap.files.iter().find(|f| f.unstaged()).map(|f| Selection::Unstaged(f.path.clone())))
        .or_else(|| snap.files.iter().find(|f| f.staged()).map(|f| Selection::Staged(f.path.clone())))
}

fn reveal(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

fn discover_project(git: &Git, path: &Path) -> Result<PathBuf, GitError> {
    if !path.is_dir() { return Err(GitError::new("Drop a Git repository folder to add it to the list.")); }
    repo::discover(git, path)
}

/// Verify the saved entry still names the repository root, never a parent or symlink.
fn repository_trash_path(git: &Git, path: &Path) -> Result<PathBuf, GitError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| GitError::new(format!("{}: {e}", path.display())))?;
    if !metadata.is_dir() { return Err(GitError::new("The repository folder is missing or is a symbolic link.")); }
    let folder = std::fs::canonicalize(path).map_err(|e| GitError::new(e.to_string()))?;
    let root = std::fs::canonicalize(repo::discover(git, path)?).map_err(|e| GitError::new(e.to_string()))?;
    if folder != root { return Err(GitError::new("The saved folder is not the root of a Git repository.")); }
    Ok(folder)
}

fn move_repository_to_trash(git: &Git, path: &Path) -> Result<String, GitError> {
    let folder = repository_trash_path(git, path)?;
    trash::delete(&folder).map_err(|e| GitError::new(format!("Could not move {} to Trash: {e}", folder.display())))?;
    Ok("Repository moved to Trash.".into())
}

impl MiniGitApp {
    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let previous_files = self.settings.files.clone();
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if self.repo.is_none() {
            for path in dropped.into_iter().rev() { self.apply(Intent::AddProject(path)); }
        } else if let Some(path) = dropped.into_iter().next() {
            self.open(path);
        }
        for action in self.shortcuts(&ctx) {
            self.action(action, &ctx);
        }
        self.update_feedback();
        if self.settings.auto_update {
            self.updater.check_automatically(&ctx);
        }

        // Pick up changes made outside MiniGit when the window regains focus.
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focused {
            self.sync_projects();
            if self.worker.pending() == 0 { self.refresh(); }
        }
        self.focused = focused;

        let mut intents = Vec::new();
        if self.repo.is_some() {
            self.toolbar(ui, &mut intents);
        }
        self.status_bar(ui);
        self.log_panel(ui);
        if self.repo.is_some() {
            self.repo_ui(ui, &mut intents);
        } else {
            crate::ui::welcome::ui(ui, &self.settings.recent, &self.settings.projects, self.git_missing.as_deref(), &mut intents);
        }
        self.dialogs(&ctx, &mut intents);
        #[cfg(target_os = "macos")]
        if focused {
            self.sync_menu();
        }
        for intent in intents {
            self.apply(intent);
        }

        if previous_files != self.settings.files
            && let Some(session) = &self.session
            && let Err(e) = session.defaults_changed(&previous_files, &self.settings.files)
        {
            log::error!("Could not save file view defaults: {e}");
        }
        self.checkpoint_session();
        if self.restart.is_some() {
            platform::push_action(Action::Quit);
        }
        let title = self.window_title();
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    // Preferences follow focus, while each window keeps its own repository and view.
    fn sync_preferences(&mut self, settings: &Settings) {
        if self.settings.git_path != settings.git_path {
            self.git = self.git.with_exe(&settings.git_path);
            self.git_missing = self.git.version().err().map(|e| e.message);
        }
        self.settings = Settings {
            last_repo: self.settings.last_repo.clone(),
            files: self.settings.files.clone(),
            diff: self.settings.diff.clone(),
            history_all: self.settings.history_all,
            log_open: self.settings.log_open,
            ..settings.clone()
        };
    }

    fn finish(&mut self) {
        self.checkpoint_session();
        if let Some(session) = &self.session && let Err(e) = session.finish() {
            log::error!("Could not finish window session: {e}");
        }
    }
}

/// Use the macOS system fonts (SF Pro / SF Mono) when available, and let the
/// UI font fall back to Hack, which carries most of the symbols we use.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.entry(egui::FontFamily::Proportional).or_default().push("Hack".to_owned());
    #[cfg(target_os = "macos")]
    {
        let mut add = |name: &str, path: &str, family: egui::FontFamily| {
            if let Ok(bytes) = std::fs::read(path) {
                fonts.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
                fonts.families.entry(family).or_default().insert(0, name.to_owned());
            }
        };
        add("sf-pro", "/System/Library/Fonts/SFNS.ttf", egui::FontFamily::Proportional);
        add("sf-mono", "/System/Library/Fonts/SFNSMono.ttf", egui::FontFamily::Monospace);
    }
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview() -> MiniGitApp {
        let ctx = egui::Context::default();
        MiniGitApp {
            settings: Settings::default(), projects: None, session: None, git: Git::new("", None, None),
            worker: Worker::new(ctx.clone()), askpass: None, repo: None, dialog: None,
            prompt: None, prefs: None, about_open: false,
            updater: Updater::new(), manual_check: false, restart: None, status: None,
            child_window: None, picker: None, focused: true, git_missing: None, title: String::new(), ctx,
        }
    }

    pub(super) fn finish_commit_jobs(app: &mut MiniGitApp, done: impl Fn(&MiniGitApp) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            for result in app.worker.poll() { app.handle_done(result); }
            if done(app) && app.worker.pending() == 0 && app.repo.as_ref().is_none_or(|r| !r.refreshing) { break; }
            assert!(std::time::Instant::now() < deadline, "commit jobs did not finish: {:?}", app.status);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn stash_preview_context_menu_and_apply_preserve_commit_draft() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-stash-ui-{}", std::process::id()));
        repo::init(&app.git, &base).unwrap();
        let root = repo::discover(&app.git, &base).unwrap();
        for (key, value) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false")] {
            app.git.cmd(&root).args(["config", key, value]).run().unwrap();
        }
        app.git.cmd(&root).args(["commit", "--allow-empty", "-m", "Base"]).run().unwrap();
        std::fs::write(root.join("new.txt"), "saved").unwrap();
        app.repo = Some(Repo::new(root.clone()));
        app.repo.as_mut().unwrap().commit_subject = "Draft".into();
        app.apply(Intent::Run(Op::CreateStash(Draft { message: "Saved work".into(), untracked: true, ..Default::default() })));
        finish_commit_jobs(&mut app, |app| app.repo.as_ref().unwrap().snap.is_some());
        app.apply(Intent::ShowView(View::Stashes));
        finish_commit_jobs(&mut app, |app| app.repo.as_ref().unwrap().diff.is_some());
        let repo = app.repo.as_ref().unwrap();
        assert_eq!(repo.diff.as_ref().unwrap().path, "new.txt");
        let entry = repo.snap.as_ref().unwrap().stashes[0].clone();
        let ctx = app.ctx.clone();
        let mut time = 0.0;
        let mut draw = |events| {
            time += 0.2;
            let mut intents = Vec::new();
            let input = egui::RawInput { events, time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1250.0, 720.0))),
                ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| app.repo_ui(ui, &mut intents));
            output.textures_delta.clear();
            let labels = output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5)),
                _ => None,
            }).collect::<Vec<_>>();
            (labels, intents)
        };
        let row = draw(vec![]).0.into_iter().find(|(t, _)| t == "Saved work").unwrap().1;
        let click = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
        for down in [true, false] {
            assert!(draw(vec![egui::Event::PointerMoved(row), click(row, egui::PointerButton::Secondary, down)]).1.is_empty());
        }
        let menu = draw(vec![]).0;
        let delete = menu.iter().rev().find(|(t, _)| t == "Delete Stash…").unwrap().1;
        draw(vec![egui::Event::PointerMoved(delete), click(delete, egui::PointerButton::Primary, true)]);
        let (_, mut intents) = draw(vec![click(delete, egui::PointerButton::Primary, false)]);
        assert!(matches!(intents.as_slice(), [Intent::DeleteStash(s)] if s == &entry));
        app.apply(intents.remove(0));
        assert!(matches!(app.dialog.take(), Some(Dialog::Confirm { danger: true, .. })));
        assert_eq!(stash::list(&app.git, &root).unwrap().len(), 1);
        app.apply(Intent::Run(Op::ApplyStash { stash: entry, restore_index: false, remove: true }));
        finish_commit_jobs(&mut app, |app| app.repo.as_ref().unwrap().view == View::Changes);
        let repo = app.repo.as_ref().unwrap();
        assert!(repo.snap.as_ref().unwrap().stashes.is_empty());
        assert_eq!(repo.commit_subject, "Draft");
        assert_eq!(std::fs::read(root.join("new.txt")).unwrap(), b"saved");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn window_titles_show_only_the_overview_or_repository_and_branch() {
        let mut app = overview();
        assert_eq!(app.window_title(), "Repositories");
        app.repo = Some(Repo::new(PathBuf::from("/work/notes")));
        assert_eq!(app.window_title(), "notes");

        app.repo.as_mut().unwrap().snap = Some(Arc::new(Snapshot {
            head: crate::git::parse::Head { branch: Some("feature/search".into()), ..Default::default() },
            files: vec![], unchanged: vec![], branches: vec![], tags: vec![], remotes: vec![], log: vec![],
            state: RepoState::Normal, submodules: vec![], stashes: vec![], history_scope: HistoryScope::Head, merge_msg: None,
        }));
        assert_eq!(app.window_title(), "notes — feature/search");
    }

    #[test]
    fn custom_shortcuts_follow_window_focus_and_are_blocked_in_dialogs() {
        use egui::Modifiers;
        let mut source = overview();
        let mut window = overview();
        let key = shortcuts::chord(Key::D, Modifiers::COMMAND | Modifiers::SHIFT);
        source.settings.bindings.assign(Command::Menu(Action::Refresh), Some(key)).unwrap();
        window.sync_preferences(&source.settings);
        let ctx = window.ctx.clone();
        let press = |window: &mut MiniGitApp, key: Key, modifiers| {
            let events = [true, false].into_iter().map(|pressed| egui::Event::Key {
                key, pressed, repeat: false, modifiers, physical_key: None,
            }).collect();
            let mut actions = vec![];
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |_| {
                actions.extend(window.shortcuts(&ctx));
            });
            output.textures_delta.clear();
            actions
        };
        assert!(press(&mut window, Key::R, Modifiers::COMMAND).is_empty());
        assert_eq!(press(&mut window, key.logical_key, key.modifiers), [Action::Refresh]);
        window.about_open = true;
        assert!(press(&mut window, key.logical_key, key.modifiers).is_empty());
    }

    #[test]
    fn commit_fields_split_messages_and_preserve_description_paragraphs() {
        let mut repo = Repo::new(PathBuf::from("/unused"));
        repo.set_commit_message("Subject\r\n\r\nFirst paragraph.\r\n\r\n    Indented detail.\r\n");
        assert_eq!(repo.commit_subject, "Subject");
        assert_eq!(repo.commit_description, "First paragraph.\n\n    Indented detail.");
        assert_eq!(repo.commit_message(), "Subject\n\nFirst paragraph.\n\n    Indented detail.");
        repo.set_commit_message("Subject only\n");
        assert!(repo.commit_description.is_empty());
        assert_eq!(repo.commit_message(), "Subject only");
        repo.commit_description = " \n\n".into();
        assert_eq!(repo.commit_message(), "Subject only");
        repo.clear_commit_message();
        assert!(repo.commit_draft_is_empty());
    }

    #[test]
    fn commit_and_amend_use_both_fields_and_preserve_a_failed_draft() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-commit-fields-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        repo::init(&app.git, &base).unwrap();
        let root = repo::discover(&app.git, &base).unwrap();
        for (key, value) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false")] {
            app.git.cmd(&root).args(["config", key, value]).run().unwrap();
        }
        app.git.cmd(&root).args(["config", "core.hooksPath"]).arg(root.join(".git/hooks")).run().unwrap();
        std::fs::write(root.join("notes.txt"), "notes").unwrap();
        repo::stage_all(&app.git, &root).unwrap();
        let mut repository = Repo::new(root.clone());
        repository.snap = Some(Arc::new(repo::snapshot(&app.git, &root, false, 10).unwrap()));
        repository.commit_description = "A description without a subject".into();
        app.repo = Some(repository);
        app.commit(false);
        assert_eq!(app.worker.pending(), 0);
        assert_eq!(app.repo.as_ref().unwrap().commit_description, "A description without a subject");
        {
            let repo = app.repo.as_mut().unwrap();
            repo.commit_subject = "Add notes".into();
            repo.commit_description = "Explain the change.\n\nKeep this second paragraph.".into();
        }
        app.commit(false);
        finish_commit_jobs(&mut app, |app| app.repo.as_ref().unwrap().commit_draft_is_empty());
        let message = app.git.cmd(&root).args(["log", "-1", "--format=%B"]).quiet().text().unwrap();
        assert_eq!(message.trim_end_matches('\n'), "Add notes\n\nExplain the change.\n\nKeep this second paragraph.");
        app.repo.as_mut().unwrap().amend = true;
        app.apply(Intent::LoadAmendMessage);
        assert_eq!(app.repo.as_ref().unwrap().commit_subject, "Add notes");
        assert_eq!(app.repo.as_ref().unwrap().commit_description, "Explain the change.\n\nKeep this second paragraph.");
        app.repo.as_mut().unwrap().commit_subject = "Refine notes".into();
        app.repo.as_mut().unwrap().commit_description = "An amended description.".into();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            let hooks = root.join(".git/hooks-test");
            std::fs::create_dir(&hooks).unwrap();
            let hook = hooks.join("pre-commit");
            std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            app.git.cmd(&root).args(["config", "core.hooksPath"]).arg(&hooks).run().unwrap();
            app.commit(false);
            finish_commit_jobs(&mut app, |app| matches!(app.dialog, Some(Dialog::Error { .. })));
            assert_eq!(app.repo.as_ref().unwrap().commit_subject, "Refine notes");
            assert_eq!(app.repo.as_ref().unwrap().commit_description, "An amended description.");
            app.git.cmd(&root).args(["config", "core.hooksPath"]).arg(root.join(".git/hooks")).run().unwrap();
            app.dialog = None;
        }
        app.commit(false);
        finish_commit_jobs(&mut app, |app| app.repo.as_ref().unwrap().commit_draft_is_empty());
        let message = app.git.cmd(&root).args(["log", "-1", "--format=%B"]).quiet().text().unwrap();
        assert_eq!(message.trim_end_matches('\n'), "Refine notes\n\nAn amended description.");
        assert!(!app.repo.as_ref().unwrap().amend);
        assert_eq!(app.git.cmd(&root).args(["rev-list", "--count", "HEAD"]).quiet().text().unwrap().trim(), "1");
        app.repo.as_mut().unwrap().commit_description = "Keep my partial draft".into();
        app.apply(Intent::LoadAmendMessage);
        assert!(app.repo.as_ref().unwrap().commit_subject.is_empty());
        assert_eq!(app.repo.as_ref().unwrap().commit_description, "Keep my partial draft");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn merge_prefill_splits_both_fields_and_requires_a_subject() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-merge-fields-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        repo::init(&app.git, &base).unwrap();
        let root = repo::discover(&app.git, &base).unwrap();
        let mut snap = repo::snapshot(&app.git, &root, false, 10).unwrap();
        snap.state = RepoState::Merging;
        snap.merge_msg = Some("Merge feature\n\nExplain the merge.\n".into());
        app.repo = Some(Repo::new(root.clone()));
        app.handle_done(Done::Snapshot { root: root.clone(), result: Ok(Box::new(snap.clone())) });
        assert_eq!(app.repo.as_ref().unwrap().commit_subject, "Merge feature");
        assert_eq!(app.repo.as_ref().unwrap().commit_description, "Explain the merge.");
        app.repo.as_mut().unwrap().commit_subject.clear();
        app.repo.as_mut().unwrap().commit_description = "My unfinished description".into();
        app.handle_done(Done::Snapshot { root, result: Ok(Box::new(snap)) });
        assert!(app.repo.as_ref().unwrap().commit_subject.is_empty());
        assert_eq!(app.repo.as_ref().unwrap().commit_description, "My unfinished description");
        app.apply(Intent::ContinueOp);
        assert_eq!(app.worker.pending(), 0);
        assert!(app.status.as_ref().unwrap().0.contains("subject"));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn restored_history_and_commit_drafts_survive_the_first_snapshot() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-restore-draft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        repo::init(&app.git, &base).unwrap();
        app.git.cmd(&base).args(["config", "user.name", "Session Test"]).run().unwrap();
        app.git.cmd(&base).args(["config", "user.email", "session@example.com"]).run().unwrap();
        app.git.cmd(&base).args(["config", "commit.gpgsign", "false"]).run().unwrap();
        app.git.cmd(&base).args(["config", "core.hooksPath"]).arg(base.join(".git/hooks")).run().unwrap();
        for name in ["a.txt", "z.txt"] { std::fs::write(base.join(name), name).unwrap(); }
        repo::stage_all(&app.git, &base).unwrap();
        repo::commit(&app.git, &base, "Initial", false).unwrap();
        let root = repo::discover(&app.git, &base).unwrap();
        let hash = app.git.cmd(&root).args(["rev-parse", "HEAD"]).text().unwrap().trim().to_owned();
        app.restore_repository(crate::session::Repository {
            root: root.clone(), subject: "Unfinished subject".into(), description: "First paragraph.\n\nDetails.".into(),
            amend: true, view: View::History, history_ref: Some("HEAD".into()), history_filter: "Initial".into(),
            selected_commit: Some(hash.clone()), selection: Some(Selection::CommitFile {
                hash: hash.clone(), parent: None, file: ChangedFile { status: 'A', path: "z.txt".into(), orig: None },
            }),
        });
        app.refresh();
        finish_commit_jobs(&mut app, |app| app.repo.as_ref().unwrap().diff.is_some());
        let repo = app.repo.as_ref().unwrap();
        assert_eq!(repo.commit_subject, "Unfinished subject");
        assert_eq!(repo.commit_description, "First paragraph.\n\nDetails.");
        assert!(repo.amend);
        assert_eq!(repo.selected_commit.as_deref(), Some(hash.as_str()));
        assert_eq!(repo.selection.as_ref().unwrap().path(), "z.txt");
        assert_eq!(repo.diff.as_ref().unwrap().path, "z.txt");
        let saved = app.window_session().repository.unwrap();
        // An unavailable folder still opens an error view that retains the complete draft.
        std::fs::remove_dir_all(base).unwrap();
        app.restore_repository(saved.clone());
        app.refresh();
        finish_commit_jobs(&mut app, |app| app.repo.as_ref().unwrap().load_error.is_some());
        assert_eq!(app.window_session().repository.unwrap(), saved);
    }

    #[test]
    fn adding_git_folders_updates_overview_without_opening_or_initializing() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-overview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let git_folder = base.join("project");
        let ordinary_folder = base.join("ordinary");
        repo::init(&app.git, &git_folder).unwrap();
        std::fs::create_dir_all(&ordinary_folder).unwrap();
        app.apply(Intent::Bookmark("/older-project".into()));
        app.apply(Intent::AddProject(git_folder.clone()));
        assert!(app.repo.is_none());
        let discovered = repo::discover(&app.git, &git_folder).unwrap().to_string_lossy().into_owned();
        assert_eq!(app.settings.projects.iter().map(Project::path).collect::<Vec<_>>(), [discovered.as_str(), "/older-project"]);
        app.apply(Intent::AddProject(git_folder));
        assert_eq!(app.settings.projects.len(), 2);
        app.apply(Intent::AddProject(ordinary_folder.clone()));
        assert!(app.repo.is_none());
        assert!(matches!(app.dialog, Some(Dialog::Error { .. })));
        assert!(!ordinary_folder.join(".git").exists());
        assert_eq!(app.settings.projects[0].path(), discovered);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn staging_refresh_keeps_the_selected_path_when_its_diff_side_changes() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-staging-selection-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        repo::init(&app.git, &base).unwrap();
        std::fs::write(base.join("a.txt"), "another file").unwrap();
        std::fs::write(base.join("z.txt"), "selected file").unwrap();
        let root = repo::discover(&app.git, &base).unwrap();
        let mut repository = Repo::new(root.clone());
        repository.selection = Some(Selection::Unstaged("z.txt".into()));
        app.repo = Some(repository);
        for staged in [true, false] {
            if staged { repo::stage(&app.git, &root, &["z.txt".into()]).unwrap(); }
            else { repo::unstage(&app.git, &root, &["z.txt".into()], true).unwrap(); }
            app.repo.as_mut().unwrap().snap = Some(Arc::new(repo::snapshot(&app.git, &root, false, 10).unwrap()));
            app.after_snapshot();
            let expected = if staged { Selection::Staged("z.txt".into()) } else { Selection::Unstaged("z.txt".into()) };
            assert_eq!(app.repo.as_ref().unwrap().selection, Some(expected));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while app.repo.as_ref().unwrap().diff.is_none() {
                for result in app.worker.poll() { app.handle_done(result); }
                assert!(std::time::Instant::now() < deadline, "diff did not load");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        app.apply(Intent::ClearFileSelection);
        app.after_snapshot();
        let repo = app.repo.as_ref().unwrap();
        assert!(repo.selection.is_none() && repo.diff.is_none());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn changing_history_ref_rejects_a_snapshot_for_the_previous_scope() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-history-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        repo::init(&app.git, &base).unwrap();
        let root = repo::discover(&app.git, &base).unwrap();
        let old = repo::snapshot(&app.git, &root, false, 10).unwrap();
        let checked_out = old.head.branch.clone();
        let mut repository = Repo::new(root.clone());
        repository.snap = Some(Arc::new(old.clone()));
        repository.history_ref = Some("refs/tags/release".into());
        repository.view = View::History;
        app.repo = Some(repository);
        app.handle_done(Done::Snapshot { root, result: Ok(Box::new(old)) });
        assert_eq!(app.repo.as_ref().unwrap().snap.as_ref().unwrap().history_scope, HistoryScope::Head);
        let wanted = HistoryScope::Reference("refs/tags/release".into());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            for result in app.worker.poll() { app.handle_done(result); }
            let repository = app.repo.as_ref().unwrap();
            if !repository.refreshing && repository.snap.as_ref().unwrap().history_scope == wanted { break; }
            assert!(std::time::Instant::now() < deadline, "new scope did not load");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(app.repo.as_ref().unwrap().snap.as_ref().unwrap().head.branch, checked_out);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn edit_repository_title_from_overview_context_menu() {
        use egui::{Event, Modifiers, PointerButton};
        let mut app = overview();
        let ctx = app.ctx.clone();
        let path = "/example/original".to_owned();
        app.apply(Intent::Bookmark(path.clone()));
        let mut frame = |events| {
            let mut out = ctx.run_ui(egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
                ..Default::default()
            }, |ui| {
                let mut intents = Vec::new();
                crate::ui::welcome::ui(ui, &[], &app.settings.projects, None, &mut intents);
                app.dialogs(&ctx, &mut intents);
                for intent in intents { app.apply(intent); }
            });
            out.textures_delta.clear();
            out.shapes.into_iter().filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5)),
                _ => None,
            }).collect::<std::collections::HashMap<_, _>>()
        };
        let button = |pos, button, pressed| Event::PointerButton { pos, pressed, button, modifiers: Modifiers::NONE };
        let row = frame(vec![])["original"];
        frame(vec![Event::PointerMoved(row), button(row, PointerButton::Secondary, true)]);
        frame(vec![button(row, PointerButton::Secondary, false)]);
        let edit = frame(vec![])["Edit Title…"];
        frame(vec![Event::PointerMoved(edit), button(edit, PointerButton::Primary, true)]);
        frame(vec![button(edit, PointerButton::Primary, false)]);
        frame(vec![]);
        let save = frame(vec![Event::Text("My project".into())])["Save"];
        frame(vec![Event::PointerMoved(save), button(save, PointerButton::Primary, true)]);
        frame(vec![button(save, PointerButton::Primary, false)]);
        assert!(frame(vec![]).contains_key("My project"));
        assert_eq!(app.settings.projects[0].path(), path);
        assert!(app.repo.is_none());
    }

    #[test]
    fn repository_removal_requires_a_choice_and_list_removal_keeps_files() {
        let mut app = overview();
        let base = std::env::temp_dir().join(format!("minigit-remove-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        repo::init(&app.git, &base).unwrap();
        std::fs::write(base.join("notes.txt"), "uncommitted work").unwrap();
        let path = repo::discover(&app.git, &base).unwrap().to_string_lossy().into_owned();
        app.apply(Intent::Bookmark(path.clone()));
        app.settings.add_recent(Path::new(&path));
        app.apply(Intent::RemoveBookmark(path.clone()));
        assert!(matches!(&app.dialog, Some(Dialog::RemoveRepository { path: shown }) if shown == &path));
        assert!(app.settings.projects.iter().any(|p| p.path() == path));
        assert!(base.join("notes.txt").exists());
        app.dialog = None; // Cancel leaves the list and disk alone.
        app.apply(Intent::RemoveRepository { path: path.clone(), trash: true });
        assert!(matches!(&app.dialog, Some(Dialog::RemoveRepository { .. })));
        assert_eq!(app.worker.pending(), 0); // Even a trash intent needs the dialog choice.
        app.apply(Intent::Confirmed(Box::new(Intent::RemoveRepository { path, trash: false })));
        assert!(app.settings.projects.is_empty());
        assert!(app.settings.recent.is_empty());
        assert!(app.settings.last_repo.is_none());
        assert_eq!(std::fs::read_to_string(base.join("notes.txt")).unwrap(), "uncommitted work");
        assert!(base.join(".git").is_dir());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn repository_trash_failure_preserves_the_saved_entry() {
        let mut app = overview();
        let path = "/repository-to-trash".to_owned();
        app.apply(Intent::Bookmark(path.clone()));
        app.handle_done(Done::Op { label: "Move repository to Trash".into(),
            result: Err(GitError::new("Trash unavailable")), after: After::RemoveRepository(path.clone()) });
        assert!(app.settings.projects.iter().any(|p| p.path() == path));
        assert!(matches!(&app.dialog, Some(Dialog::Error { .. })));
        app.handle_done(Done::Op { label: "Move repository to Trash".into(),
            result: Ok("Moved to Trash".into()), after: After::RemoveRepository(path) });
        assert!(app.settings.projects.is_empty());
    }

    #[test]
    fn trash_validation_accepts_only_the_actual_repository_folder() {
        let git = Git::new("", None, None);
        let base = std::env::temp_dir().join(format!("minigit-trash-validation-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("repository");
        repo::init(&git, &root).unwrap();
        let nested = root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        assert_eq!(repository_trash_path(&git, &root).unwrap(), std::fs::canonicalize(&root).unwrap());
        assert!(repository_trash_path(&git, &nested).is_err());
        assert!(repository_trash_path(&git, &base).is_err());
        assert!(repository_trash_path(&git, &base.join("missing")).is_err());
        #[cfg(unix)] {
            let link = base.join("link");
            std::os::unix::fs::symlink(&root, &link).unwrap();
            assert!(repository_trash_path(&git, &link).is_err());
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[derive(Default)]
    struct MemoryStorage(Option<String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, _: &str) -> Option<String> { self.0.clone() }
        fn set_string(&mut self, _: &str, value: String) { self.0 = Some(value); }
        fn remove_string(&mut self, _: &str) { self.0 = None; }
        fn flush(&mut self) {}
    }

    #[test]
    fn project_bookmarks_survive_preferences_and_recent_eviction() {
        let mut settings = Settings::default();
        settings.files.tree = true;
        settings.files.show_unchanged = true;
        for path in ["/projects/first", "/projects/second", "/projects/first"] {
            ProjectChange::Add(path.into()).apply(&mut settings.projects);
        }
        ProjectChange::SetTitle { path: "/projects/first".into(), title: "Primary".into() }.apply(&mut settings.projects);
        for n in 0..20 {
            settings.add_recent(std::path::Path::new(&format!("/recent/{n}")));
        }
        let mut storage = MemoryStorage::default();
        eframe::set_value(&mut storage, eframe::APP_KEY, &settings);
        let loaded: Settings = eframe::get_value(&storage, eframe::APP_KEY).unwrap();
        assert_eq!(loaded.projects, settings.projects);
        assert_eq!(loaded.projects[0].title(), "Primary");
        assert_eq!(loaded.recent.len(), 12);
        assert_eq!(loaded.files, settings.files);
    }

    #[test]
    fn older_preferences_default_to_no_bookmarks() {
        let storage = MemoryStorage(Some("(recent: [\"/existing/repo\"], reopen_last: false)".into()));
        let loaded: Settings = eframe::get_value(&storage, eframe::APP_KEY).unwrap();
        assert!(loaded.projects.is_empty());
        assert_eq!(loaded.files, crate::ui::files::FileListSettings::default());
        assert_eq!(loaded.recent, ["/existing/repo"]);
        assert!(!loaded.reopen_last);
    }
}
