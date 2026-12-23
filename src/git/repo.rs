//! Repository queries and operations on top of [`Git`].

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::parse::{self, Branch, ChangedFile, Commit, Direction, FileStatus, Head, Remote, Tag};
use super::{Git, GitError};

/// An operation in progress that needs finishing or aborting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoState {
    Normal,
    Merging,
    Rebasing,
    CherryPicking,
    Reverting,
}

impl RepoState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "",
            Self::Merging => "Merge in progress",
            Self::Rebasing => "Rebase in progress",
            Self::CherryPicking => "Cherry-pick in progress",
            Self::Reverting => "Revert in progress",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Normal | Self::Merging => "merge",
            Self::Rebasing => "rebase",
            Self::CherryPicking => "cherry-pick",
            Self::Reverting => "revert",
        }
    }
}

/// The refs whose reachable commits appear in History.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryScope {
    Head,
    All,
    Reference(String),
}

/// Everything the UI shows about a repository, loaded in one go.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub head: Head,
    pub files: Vec<FileStatus>,
    pub unchanged: Vec<String>,
    pub branches: Vec<Branch>,
    pub tags: Vec<Tag>,
    pub remotes: Vec<Remote>,
    pub state: RepoState,
    pub log: Vec<Commit>,
    pub submodules: Vec<super::submodule::Submodule>,
    pub stashes: Vec<super::stash::Stash>,
    pub history_scope: HistoryScope,
    /// Prepared merge message (`.git/MERGE_MSG`), if any.
    pub merge_msg: Option<String>,
}

impl Snapshot {
    pub fn local_branches(&self) -> impl Iterator<Item = &Branch> {
        self.branches.iter().filter(|b| !b.remote)
    }

    pub fn remote_branches(&self) -> impl Iterator<Item = &Branch> {
        self.branches.iter().filter(|b| b.remote)
    }

    pub fn conflicts(&self) -> impl Iterator<Item = &FileStatus> {
        self.files.iter().filter(|f| f.kind == parse::Kind::Conflict)
    }

    pub fn default_remote(&self) -> Option<&str> {
        self.remotes
            .iter()
            .find(|r| r.name == "origin")
            .or(self.remotes.first())
            .map(|r| r.name.as_str())
    }

    pub fn current_branch(&self) -> Option<&str> {
        self.head.branch.as_deref()
    }
}

/// Top-level folder of the repository containing `path`.
pub fn discover(git: &Git, path: &Path) -> Result<PathBuf, GitError> {
    let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    let out = git.cmd(dir).args(["rev-parse", "--show-toplevel"]).quiet().text()?;
    Ok(PathBuf::from(out.trim()))
}

pub fn snapshot(git: &Git, root: &Path, all_branches: bool, limit: usize) -> Result<Snapshot, GitError> {
    snapshot_history(git, root, &if all_branches { HistoryScope::All } else { HistoryScope::Head }, limit)
}

// Prefer the checked-out branch when several locals track the selected remote.
fn history_pair<'a>(scope: &HistoryScope, branches: &'a [Branch]) -> Option<(&'a str, &'a str)> {
    let branch = branches.iter().filter(|b| !b.remote).filter(|b| match scope {
        HistoryScope::Head | HistoryScope::All => b.head,
        HistoryScope::Reference(r) if r.starts_with("refs/remotes/") => b.upstream_ref.as_ref() == Some(r),
        HistoryScope::Reference(r) => r.strip_prefix("refs/heads/") == Some(b.name.as_str()),
    }).max_by_key(|b| b.head)?;
    let upstream = branch.upstream_ref.as_deref()?;
    (upstream.starts_with("refs/remotes/") && !branch.track.is_empty() && branch.track != "gone")
        .then_some((&branch.name, upstream))
}

fn mark_directions(git: &Git, root: &Path, log: &mut [Commit], local: &str, upstream: &str, scope: &HistoryScope) {
    // Limit the walk to the displayed history. For a single ref, count only its side.
    let mut cmd = git.cmd(root).args(["rev-list", "--left-right", "--date-order"]);
    if let HistoryScope::Reference(r) = scope {
        cmd = cmd.arg(if r == upstream { "--right-only" } else { "--left-only" });
    }
    let range = format!("refs/heads/{local}...{upstream}");
    let Ok(raw) = cmd.args([&format!("-n{}", log.len()), range.as_str(), "--"]).quiet().text() else {
        return;
    };
    let directions: HashMap<_, _> = raw.lines().filter_map(|line| {
        line.strip_prefix('<').map(|hash| (hash, Direction::Push))
            .or_else(|| line.strip_prefix('>').map(|hash| (hash, Direction::Pull)))
    }).collect();
    for commit in log {
        commit.direction = directions.get(commit.hash.as_str()).copied();
    }
}

pub fn snapshot_history(git: &Git, root: &Path, scope: &HistoryScope, limit: usize) -> Result<Snapshot, GitError> {
    let git_dir = PathBuf::from(
        git.cmd(root).args(["rev-parse", "--absolute-git-dir"]).quiet().text()?.trim(),
    );
    let raw = git
        .cmd(root)
        .args(["--no-optional-locks", "status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all", "--ignore-submodules=none"])
        .quiet()
        .run()?;
    let (head, files) = parse::status(&raw);
    let changed: HashSet<&str> = files.iter().flat_map(|f| std::iter::once(f.path.as_str()).chain(f.orig.as_deref())).collect();
    let tracked = git.cmd(root).args(["ls-files", "--stage", "-z"]).quiet().run()?;
    let submodules = super::submodule::list(git, root, &tracked, Some(&files));
    let unchanged = tracked.split(|b| *b == 0).filter_map(|r| r.iter().position(|b| *b == b'\t').map(|tab| &r[tab + 1..]))
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .filter(|p| !changed.contains(p.as_str())).collect::<BTreeSet<_>>().into_iter().collect();
    let branches = parse::branches(
        &git.cmd(root)
            .args(["for-each-ref", parse::REF_FORMAT, "--sort=refname", "refs/heads", "refs/remotes"])
            .quiet()
            .text()?,
    );
    let tags = parse::tags(
        &git.cmd(root)
            .args(["for-each-ref", parse::TAG_FORMAT, "--sort=-creatordate", "refs/tags"])
            .quiet()
            .text()?,
    );
    let remotes = remotes(git, root)?;
    let pair = history_pair(scope, &branches);
    let mut log = if head.unborn() && *scope == HistoryScope::Head {
        Vec::new()
    } else {
        let mut cmd = git.cmd(root).args([
            "log",
            parse::LOG_FORMAT,
            "--date=format-local:%Y-%m-%d %H:%M",
            "--decorate=short",
            "--date-order",
            &format!("-n{limit}"),
        ]);
        cmd = match scope {
            HistoryScope::Head => match pair {
                Some((_, upstream)) if head.behind > 0 => cmd.args(["HEAD", upstream, "--"]),
                _ => cmd.args(["HEAD", "--"]),
            },
            HistoryScope::All => {
                let cmd = cmd.args(["--branches", "--remotes", "--tags"]);
                if head.unborn() { cmd } else { cmd.arg("HEAD") }
            }
            HistoryScope::Reference(reference) => cmd.args([reference.as_str(), "--"]),
        };
        // An empty repository has nothing to log; treat that as no history.
        cmd.quiet().text().map(|s| parse::log(&s)).unwrap_or_default()
    };
    if let Some((local, upstream)) = pair && !log.is_empty() {
        mark_directions(git, root, &mut log, local, upstream, scope);
    }
    let state = if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        RepoState::Rebasing
    } else if git_dir.join("MERGE_HEAD").exists() {
        RepoState::Merging
    } else if git_dir.join("CHERRY_PICK_HEAD").exists() {
        RepoState::CherryPicking
    } else if git_dir.join("REVERT_HEAD").exists() {
        RepoState::Reverting
    } else {
        RepoState::Normal
    };
    let merge_msg = (state != RepoState::Normal)
        .then(|| std::fs::read_to_string(git_dir.join("MERGE_MSG")).ok())
        .flatten()
        .map(|m| {
            m.lines()
                .filter(|l| !l.starts_with('#'))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned()
        });
    Ok(Snapshot {
        head,
        files,
        unchanged,
        branches,
        tags,
        remotes,
        state,
        log,
        submodules,
        stashes: super::stash::list(git, root)?,
        history_scope: scope.clone(),
        merge_msg,
    })
}

/// One side of a diff.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Empty,
    Worktree(String),
    /// Stage 0 (normal) or a conflict stage (1 base, 2 ours, 3 theirs).
    Index(u8, String),
    Rev(String, String),
}

impl Source {
    pub fn read(&self, git: &Git, root: &Path) -> Result<Vec<u8>, GitError> {
        let spec = match self {
            Self::Empty => return Ok(Vec::new()),
            Self::Worktree(path) => {
                let full = root.join(path);
                if full.is_dir() {
                    return Ok(Vec::new());
                }
                return match std::fs::read(&full) {
                    Ok(bytes) => Ok(bytes),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                    Err(e) => Err(GitError::new(format!("{}: {e}", full.display()))),
                };
            }
            Self::Index(0, path) => format!(":{path}"),
            Self::Index(stage, path) => format!(":{stage}:{path}"),
            Self::Rev(rev, path) => format!("{rev}:{path}"),
        };
        // A path that is missing on this side (added or deleted file) reads as empty.
        match git.cmd(root).args(["cat-file", "-e", &spec]).quiet().run() {
            Ok(_) => git.cmd(root).args(["cat-file", "blob", &spec]).quiet().run(),
            Err(_) => Ok(Vec::new()),
        }
    }

    /// Which version this is, e.g. "Staged" or a short commit hash. Names the
    /// path too when it differs from `shown` (renames).
    pub fn label(&self, shown: &str) -> String {
        let (side, path) = match self {
            Self::Empty => return "Did not exist".into(),
            Self::Worktree(p) => ("Working tree".to_owned(), p),
            Self::Index(0, p) => ("Staged".to_owned(), p),
            Self::Index(1, p) => ("Base".to_owned(), p),
            Self::Index(2, p) => ("Ours".to_owned(), p),
            Self::Index(_, p) => ("Theirs".to_owned(), p),
            Self::Rev(rev, p) => (rev[..rev.len().min(8)].to_owned(), p),
        };
        if path == shown { side } else { format!("{side} · {path}") }
    }
}

#[derive(Clone, Debug)]
pub struct CommitDetail {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub committer: String,
    pub date: String,
    pub message: String,
    pub files: Vec<ChangedFile>,
    pub stash_index: Vec<ChangedFile>,
}

pub fn commit_detail(git: &Git, root: &Path, hash: &str) -> Result<CommitDetail, GitError> {
    let meta = git
        .cmd(root)
        .args([
            "show",
            "-s",
            "--date=format-local:%Y-%m-%d %H:%M",
            "--format=%H%x00%P%x00%an <%ae>%x00%cn <%ce>%x00%ad%x00%B",
            hash,
        ])
        .quiet()
        .text()?;
    let f: Vec<&str> = meta.splitn(6, '\0').collect();
    if f.len() != 6 {
        return Err(GitError::new("Unexpected output from git show"));
    }
    let raw = git
        .cmd(root)
        .args(["show", "--format=", "--name-status", "-z", "-M", "--diff-merges=first-parent", hash])
        .quiet()
        .run()?;
    Ok(CommitDetail {
        hash: f[0].to_owned(),
        parents: f[1].split_whitespace().map(str::to_owned).collect(),
        author: f[2].to_owned(),
        committer: f[3].to_owned(),
        date: f[4].to_owned(),
        message: f[5].trim().to_owned(),
        files: parse::name_status(&raw),
        stash_index: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Operations. Each returns a short success message for the status bar.

pub fn stage(git: &Git, root: &Path, paths: &[String]) -> Result<String, GitError> {
    git.cmd(root).args(["--literal-pathspecs", "add", "-A", "--"]).args(paths).run()?;
    Ok(plural(paths.len(), "file", "staged"))
}

pub fn stage_all(git: &Git, root: &Path) -> Result<String, GitError> {
    git.cmd(root).args(["add", "-A"]).run()?;
    Ok("All changes staged".into())
}

pub fn unstage(git: &Git, root: &Path, paths: &[String], unborn: bool) -> Result<String, GitError> {
    if unborn {
        git.cmd(root).args(["--literal-pathspecs", "rm", "--cached", "-r", "-q", "--"]).args(paths).run()?;
    } else {
        git.cmd(root).args(["--literal-pathspecs", "restore", "--staged", "--"]).args(paths).run()?;
    }
    Ok(plural(paths.len(), "file", "unstaged"))
}

pub fn unstage_all(git: &Git, root: &Path, unborn: bool) -> Result<String, GitError> {
    if unborn {
        git.cmd(root).args(["rm", "--cached", "-r", "-q", "."]).run()?;
    } else {
        git.cmd(root).args(["reset", "-q"]).run()?;
    }
    Ok("All changes unstaged".into())
}

/// Throw away unstaged changes of one file (deletes untracked files).
pub fn discard(git: &Git, root: &Path, file: &FileStatus) -> Result<String, GitError> {
    if file.kind == parse::Kind::Untracked {
        git.cmd(root).args(["clean", "-f", "-d", "--"]).arg(&file.path).run()?;
    } else {
        git.cmd(root).args(["restore", "--worktree", "--"]).arg(&file.path).run()?;
    }
    Ok(format!("Discarded changes to {}", file_name(&file.path)))
}

pub fn commit(git: &Git, root: &Path, message: &str, amend: bool) -> Result<String, GitError> {
    let mut cmd = git.cmd(root).args(["commit", "--cleanup=strip", "-F", "-"]);
    if amend {
        cmd = cmd.arg("--amend");
    }
    cmd.stdin(message.as_bytes().to_vec()).run()?;
    let short = git.cmd(root).args(["rev-parse", "--short", "HEAD"]).quiet().text()?;
    Ok(format!("{} {}", if amend { "Amended" } else { "Committed" }, short.trim()))
}

pub fn fetch(git: &Git, root: &Path) -> Result<String, GitError> {
    git.cmd(root).args(["fetch", "--all", "--prune", "--progress"]).network().run()?;
    Ok("Fetched all remotes".into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum PullMode {
    #[default]
    Merge,
    Rebase,
    FastForwardOnly,
    /// Use the repository's `pull.rebase` / `pull.ff` configuration.
    GitConfig,
}

impl PullMode {
    pub const ALL: [PullMode; 4] = [Self::Merge, Self::Rebase, Self::FastForwardOnly, Self::GitConfig];

    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "Merge",
            Self::Rebase => "Rebase",
            Self::FastForwardOnly => "Fast-forward only",
            Self::GitConfig => "Git config",
        }
    }
}

pub fn pull(git: &Git, root: &Path, mode: PullMode) -> Result<String, GitError> {
    let mut cmd = git.cmd(root).args(["pull", "--progress"]);
    cmd = match mode {
        PullMode::Merge => cmd.args(["--no-rebase", "--no-edit"]),
        PullMode::Rebase => cmd.arg("--rebase"),
        PullMode::FastForwardOnly => cmd.arg("--ff-only"),
        PullMode::GitConfig => cmd.arg("--no-edit"),
    };
    let out = cmd.network().text()?;
    Ok(if out.contains("Already up to date") { "Already up to date".into() } else { "Pulled".into() })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PushOptions {
    pub tags: bool,
    pub force_with_lease: bool,
}

/// Push the current branch; sets the upstream on its first push.
pub fn push(git: &Git, root: &Path, snap: &Snapshot, options: PushOptions) -> Result<String, GitError> {
    let branch = snap
        .current_branch()
        .ok_or_else(|| GitError::new("HEAD is detached. Check out a branch to push it."))?
        .to_owned();
    let mut cmd = git.cmd(root).args(["push", "--progress"]);
    if options.force_with_lease {
        cmd = cmd.arg("--force-with-lease");
    }
    if options.tags {
        cmd = cmd.arg("--follow-tags");
    }
    let message;
    match &snap.head.upstream {
        Some(up) => {
            let (remote, remote_branch) = up.split_once('/').unwrap_or(("origin", &branch));
            // The upstream's own remote branch, even when its name differs.
            cmd = cmd.arg(remote).arg(format!("HEAD:refs/heads/{remote_branch}"));
            message = format!("Pushed {branch} to {up}");
        }
        None => {
            let remote = snap
                .default_remote()
                .ok_or_else(|| GitError::new("This repository has no remote. Add one in the sidebar under Remotes."))?;
            cmd = cmd.args(["-u", remote]).arg(&branch);
            message = format!("Pushed {branch} to {remote}/{branch}");
        }
    }
    cmd.network().run()?;
    Ok(message)
}

pub fn push_tag(git: &Git, root: &Path, remote: &str, tag: &str) -> Result<String, GitError> {
    git.cmd(root).args(["push", "--progress", remote]).arg(format!("refs/tags/{tag}")).network().run()?;
    Ok(format!("Pushed tag {tag} to {remote}"))
}

pub fn push_all_tags(git: &Git, root: &Path, remote: &str) -> Result<String, GitError> {
    git.cmd(root).args(["push", "--progress", "--tags", remote]).network().run()?;
    Ok(format!("Pushed all tags to {remote}"))
}

pub fn push_branch(git: &Git, root: &Path, remote: &str, branch: &str) -> Result<String, GitError> {
    git.cmd(root).args(["push", "--progress", "-u", remote, branch]).network().run()?;
    Ok(format!("Pushed {branch} to {remote}"))
}

pub fn checkout(git: &Git, root: &Path, branch: &str) -> Result<String, GitError> {
    git.cmd(root).args(["switch", "--no-guess", branch]).run()?;
    Ok(format!("Switched to {branch}"))
}

/// Check out `origin/x` as a local tracking branch `x` (or switch to an existing `x`).
pub fn checkout_remote(git: &Git, root: &Path, remote_branch: &Branch, local_exists: bool) -> Result<String, GitError> {
    let (_, name) = remote_branch.split_remote().unwrap_or(("", &remote_branch.name));
    if local_exists {
        return checkout(git, root, name);
    }
    git.cmd(root).args(["switch", "--track", &remote_branch.name]).run()?;
    Ok(format!("Switched to new branch {name} tracking {}", remote_branch.name))
}

pub fn checkout_commit(git: &Git, root: &Path, rev: &str) -> Result<String, GitError> {
    git.cmd(root).args(["switch", "--detach", rev]).run()?;
    Ok(format!("Checked out {} (detached HEAD)", &rev[..rev.len().min(8)]))
}

pub fn create_branch(git: &Git, root: &Path, name: &str, start: Option<&str>, switch: bool) -> Result<String, GitError> {
    let mut cmd = if switch { git.cmd(root).args(["switch", "-c", name]) } else { git.cmd(root).args(["branch", name]) };
    if let Some(start) = start.filter(|s| !s.is_empty()) {
        cmd = cmd.arg(start);
    }
    cmd.run()?;
    Ok(if switch { format!("Created and switched to {name}") } else { format!("Created branch {name}") })
}

pub fn delete_branch(git: &Git, root: &Path, name: &str, force: bool) -> Result<String, GitError> {
    git.cmd(root).args(["branch", if force { "-D" } else { "-d" }, name]).run()?;
    Ok(format!("Deleted branch {name}"))
}

pub fn delete_remote_branch(git: &Git, root: &Path, remote: &str, name: &str) -> Result<String, GitError> {
    git.cmd(root).args(["push", "--progress", remote, "--delete", name]).network().run()?;
    Ok(format!("Deleted {remote}/{name}"))
}

pub fn rename_branch(git: &Git, root: &Path, old: &str, new: &str) -> Result<String, GitError> {
    git.cmd(root).args(["branch", "-m", old, new]).run()?;
    Ok(format!("Renamed {old} to {new}"))
}

pub fn merge(git: &Git, root: &Path, rev: &str, no_ff: bool) -> Result<String, GitError> {
    let mut cmd = git.cmd(root).args(["merge", "--no-edit"]);
    if no_ff {
        cmd = cmd.arg("--no-ff");
    }
    let out = cmd.arg(rev).text()?;
    Ok(if out.contains("Already up to date") {
        "Already up to date".into()
    } else if out.contains("Fast-forward") {
        format!("Fast-forwarded to {rev}")
    } else {
        format!("Merged {rev}")
    })
}

pub fn abort(git: &Git, root: &Path, state: RepoState) -> Result<String, GitError> {
    git.cmd(root).args([state.command(), "--abort"]).run()?;
    Ok(format!("{} aborted", capitalize(state.command())))
}

/// Finish a merge, rebase, cherry-pick or revert after resolving conflicts.
pub fn continue_op(git: &Git, root: &Path, state: RepoState, message: &str) -> Result<String, GitError> {
    match state {
        RepoState::Normal | RepoState::Merging => {
            return commit(git, root, message, false);
        }
        _ => {
            git.cmd(root).args([state.command(), "--continue"]).run()?;
        }
    }
    Ok(format!("{} continued", capitalize(state.command())))
}

pub fn create_tag(git: &Git, root: &Path, name: &str, target: Option<&str>, message: &str) -> Result<String, GitError> {
    let mut cmd = git.cmd(root).arg("tag");
    if !message.trim().is_empty() {
        cmd = cmd.args(["-a", "-F", "-"]).stdin(message.as_bytes().to_vec());
    }
    cmd = cmd.arg(name);
    if let Some(target) = target.filter(|t| !t.is_empty()) {
        cmd = cmd.arg(target);
    }
    cmd.run()?;
    Ok(format!("Created tag {name}"))
}

pub fn delete_tag(git: &Git, root: &Path, name: &str) -> Result<String, GitError> {
    git.cmd(root).args(["tag", "-d", name]).run()?;
    Ok(format!("Deleted tag {name}"))
}

pub fn delete_remote_tag(git: &Git, root: &Path, remote: &str, name: &str) -> Result<String, GitError> {
    git.cmd(root).args(["push", "--progress", remote, "--delete"]).arg(format!("refs/tags/{name}")).network().run()?;
    Ok(format!("Deleted tag {name} from {remote}"))
}

fn remotes(git: &Git, root: &Path) -> Result<Vec<Remote>, GitError> {
    Ok(parse::remotes(&git.cmd(root).args(["remote", "-v"]).quiet().text()?))
}

pub fn set_remote_url(git: &Git, root: &Path, remote: &Remote, url: &str) -> Result<String, GitError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(GitError::new("Enter a remote URL."));
    }
    if !remotes(git, root)?.contains(remote) {
        return Err(GitError::new(format!("Remote {} changed or was removed. Review the remotes and try again.", remote.name)));
    }
    git.cmd(root).args(["remote", "set-url", "--", &remote.name, url]).run()?;
    Ok(format!("Updated URL for {}", remote.name))
}

pub fn add_remote(git: &Git, root: &Path, name: &str, url: &str) -> Result<String, GitError> {
    git.cmd(root).args(["remote", "add", name, url.trim()]).run()?;
    Ok(format!("Added remote {name}"))
}

pub fn remove_remote(git: &Git, root: &Path, name: &str) -> Result<String, GitError> {
    git.cmd(root).args(["remote", "remove", name]).run()?;
    Ok(format!("Removed remote {name}"))
}

/// Resolve a conflicted file with one side, or mark the working-tree version resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Ours,
    Theirs,
    AsIs,
}

pub fn resolve(git: &Git, root: &Path, file: &FileStatus, how: Resolution) -> Result<String, GitError> {
    let path = &file.path;
    let side = match how {
        Resolution::Ours => Some(("--ours", 2u8)),
        Resolution::Theirs => Some(("--theirs", 3u8)),
        Resolution::AsIs => None,
    };
    if let Some((flag, stage)) = side {
        // The chosen side deleted the file: resolve by removing it.
        let exists = git.cmd(root).args(["cat-file", "-e", &format!(":{stage}:{path}")]).quiet().run().is_ok();
        if !exists {
            git.cmd(root).args(["rm", "-q", "--"]).arg(path).run()?;
            return Ok(format!("Resolved {} (deleted)", file_name(path)));
        }
        git.cmd(root).args(["checkout", flag, "--"]).arg(path).run()?;
    }
    if root.join(path).exists() {
        git.cmd(root).args(["add", "--"]).arg(path).run()?;
    } else {
        git.cmd(root).args(["rm", "-q", "--"]).arg(path).run()?;
    }
    Ok(format!("Marked {} as resolved", file_name(path)))
}

pub fn clone(git: &Git, url: &str, dest: &Path) -> Result<String, GitError> {
    let parent = dest.parent().ok_or_else(|| GitError::new("Invalid destination folder"))?;
    std::fs::create_dir_all(parent).map_err(|e| GitError::new(format!("{}: {e}", parent.display())))?;
    git.cmd(parent).args(["clone", "--progress", url.trim()]).arg(dest).network().run()?;
    Ok(format!("Cloned into {}", dest.display()))
}

pub fn init(git: &Git, path: &Path) -> Result<String, GitError> {
    std::fs::create_dir_all(path).map_err(|e| GitError::new(format!("{}: {e}", path.display())))?;
    git.cmd(path).arg("init").run()?;
    Ok(format!("Initialized repository in {}", path.display()))
}

/// Global `user.name` / `user.email`.
pub fn identity(git: &Git) -> (String, String) {
    let get = |key: &str| {
        git.global()
            .args(["config", "--global", "--get", key])
            .quiet()
            .text()
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };
    (get("user.name"), get("user.email"))
}

pub fn set_identity(git: &Git, name: &str, email: &str) -> Result<String, GitError> {
    for (key, value) in [("user.name", name), ("user.email", email)] {
        if value.trim().is_empty() {
            git.global().args(["config", "--global", "--unset", key]).run().ok();
        } else {
            git.global().args(["config", "--global", key, value.trim()]).run()?;
        }
    }
    Ok("Saved Git identity".into())
}

pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn plural(n: usize, noun: &str, verb: &str) -> String {
    if n == 1 { format!("1 {noun} {verb}") } else { format!("{n} {noun}s {verb}") }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_multiple_paths_treats_filenames_literally() {
        let git = Git::new("", None, None);
        let root = std::env::temp_dir().join(format!("minigit-selected-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        init(&git, &root).unwrap();
        for path in ["a*.txt", "another.txt", "b.txt"] {
            std::fs::write(root.join(path), "new\n").unwrap();
        }
        let selected = ["a*.txt".to_owned(), "b.txt".to_owned()];
        stage(&git, &root, &selected).unwrap();
        assert_eq!(git.cmd(&root).arg("ls-files").text().unwrap(), "a*.txt\nb.txt\n");
        stage_all(&git, &root).unwrap();
        unstage(&git, &root, &selected, true).unwrap();
        assert_eq!(git.cmd(&root).arg("ls-files").text().unwrap(), "another.txt\n");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn editing_a_remote_preserves_other_remotes_and_explicit_push_urls() {
        let git = Git::new("", None, None);
        let root = std::env::temp_dir().join(format!("minigit-remote-url-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        init(&git, &root).unwrap();
        add_remote(&git, &root, "origin", "../old repo").unwrap();
        add_remote(&git, &root, "upstream", "../other").unwrap();
        git.cmd(&root).args(["remote", "set-url", "--push", "origin", "../publish"]).run().unwrap();
        let origin = Remote { name: "origin".into(), url: "../old repo".into() };
        assert!(set_remote_url(&git, &root, &origin, "  ").is_err());
        set_remote_url(&git, &root, &origin, " ../new repo ").unwrap();
        assert!(set_remote_url(&git, &root, &origin, "../stale").is_err());
        assert_eq!(remotes(&git, &root).unwrap(), [
            Remote { name: "origin".into(), url: "../new repo".into() },
            Remote { name: "upstream".into(), url: "../other".into() },
        ]);
        assert_eq!(git.cmd(&root).args(["remote", "get-url", "--push", "origin"]).text().unwrap().trim(), "../publish");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn branch_tag_and_remote_histories_are_scoped_without_checkout() {
        let git = Git::new("", None, None);
        let root = std::env::temp_dir().join(format!("minigit-ref-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        init(&git, &root).unwrap();
        for (key, value) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false")] {
            git.cmd(&root).args(["config", key, value]).run().unwrap();
        }
        std::fs::write(root.join("notes.txt"), "base\n").unwrap();
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Base", false).unwrap();
        let main = snapshot(&git, &root, false, 100).unwrap().current_branch().unwrap().to_owned();
        git.cmd(&root).args(["tag", "shared"]).run().unwrap();
        create_branch(&git, &root, "shared", None, true).unwrap();
        std::fs::write(root.join("notes.txt"), "feature\n").unwrap();
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Feature only", false).unwrap();
        git.cmd(&root).args(["update-ref", "refs/remotes/origin/shared", "HEAD"]).run().unwrap();
        checkout(&git, &root, &main).unwrap();
        std::fs::write(root.join("notes.txt"), "main\n").unwrap();
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Main only", false).unwrap();
        for (reference, subjects) in [
            ("refs/heads/shared", vec!["Feature only", "Base"]),
            ("refs/remotes/origin/shared", vec!["Feature only", "Base"]),
            ("refs/tags/shared", vec!["Base"]),
        ] {
            let scope = HistoryScope::Reference(reference.into());
            let snap = snapshot_history(&git, &root, &scope, 100).unwrap();
            assert_eq!(snap.history_scope, scope);
            assert!(snap.local_branches().any(|b| b.name == "shared"));
            assert!(snap.tags.iter().any(|t| t.name == "shared"));
            assert_eq!(snap.current_branch(), Some(main.as_str()));
            assert_eq!(snap.log.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), subjects);
            assert_eq!(std::fs::read_to_string(root.join("notes.txt")).unwrap(), "main\n");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unchanged_files_exclude_changes_untracked_and_ignored_paths() {
        let git = Git::new("", None, None);
        let root = std::env::temp_dir().join(format!("minigit-unchanged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        init(&git, &root).unwrap();
        for (key, value) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false")] {
            git.cmd(&root).args(["config", key, value]).run().unwrap();
        }
        std::fs::create_dir(root.join("nested folder")).unwrap();
        let clean = "nested folder/clean\tfile\n.txt";
        for path in [clean, "modified.txt", "staged.txt", "deleted.txt", "rename.txt"] {
            std::fs::write(root.join(path), "original\n").unwrap();
        }
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Initial", false).unwrap();
        assert_eq!(snapshot(&git, &root, false, 10).unwrap().unchanged.len(), 5);
        std::fs::write(root.join("modified.txt"), "modified\n").unwrap();
        std::fs::write(root.join("staged.txt"), "staged\n").unwrap();
        stage(&git, &root, &["staged.txt".into()]).unwrap();
        std::fs::remove_file(root.join("deleted.txt")).unwrap();
        git.cmd(&root).args(["mv", "rename.txt", "renamed.txt"]).run().unwrap();
        std::fs::write(root.join("new.txt"), "untracked\n").unwrap();
        std::fs::write(root.join(".git/info/exclude"), "ignored.txt\n").unwrap();
        std::fs::write(root.join("ignored.txt"), "ignored\n").unwrap();
        let snap = snapshot(&git, &root, false, 10).unwrap();
        assert_eq!(snap.unchanged, [clean]);
        assert!(snap.files.iter().any(|f| f.path == "new.txt"));
        assert!(!snap.files.iter().any(|f| f.path == "ignored.txt"));
        assert_eq!(Source::Worktree(clean.into()).read(&git, &root).unwrap(), b"original\n");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Run a real git workflow in a temporary folder: init, commit, branch,
    /// merge with a conflict, resolve, tag, clone and push to a bare remote.
    #[test]
    fn end_to_end_workflow() {
        let git = Git::new("", None, None);
        if git.version().is_err() {
            eprintln!("git not installed; skipping");
            return;
        }
        let base = std::env::temp_dir().join(format!("minigit-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("work");
        init(&git, &root).unwrap();
        let cfg = |k: &str, v: &str| git.cmd(&root).args(["config", k, v]).run().unwrap();
        cfg("user.name", "Test");
        cfg("user.email", "test@example.com");
        cfg("commit.gpgsign", "false");
        cfg("tag.gpgsign", "false");

        std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        let snap = snapshot(&git, &root, false, 100).unwrap();
        assert!(snap.head.unborn());
        assert_eq!(snap.files.len(), 1);
        stage(&git, &root, &["a.txt".into()]).unwrap();
        unstage(&git, &root, &["a.txt".into()], true).unwrap();
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Initial commit", false).unwrap();
        let snap = snapshot(&git, &root, false, 100).unwrap();
        let main = snap.current_branch().unwrap().to_owned();
        assert_eq!(snap.log.len(), 1);
        assert!(snap.files.is_empty());

        create_branch(&git, &root, "feature", None, true).unwrap();
        std::fs::write(root.join("a.txt"), "one\nTWO feature\nthree\n").unwrap();
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Feature change", false).unwrap();
        checkout(&git, &root, &main).unwrap();
        std::fs::write(root.join("a.txt"), "one\nTWO main\nthree\n").unwrap();
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Main change", false).unwrap();

        let err = merge(&git, &root, "feature", false).unwrap_err();
        assert!(err.hint().unwrap().contains("conflicts"), "{err:?}");
        let snap = snapshot(&git, &root, false, 100).unwrap();
        assert_eq!(snap.state, RepoState::Merging);
        let conflict = snap.conflicts().next().unwrap().clone();
        let ours = Source::Index(2, "a.txt".into()).read(&git, &root).unwrap();
        let theirs = Source::Index(3, "a.txt".into()).read(&git, &root).unwrap();
        assert!(String::from_utf8_lossy(&ours).contains("main"));
        assert!(String::from_utf8_lossy(&theirs).contains("feature"));
        resolve(&git, &root, &conflict, Resolution::Theirs).unwrap();
        let snap = snapshot(&git, &root, false, 100).unwrap();
        continue_op(&git, &root, snap.state, snap.merge_msg.as_deref().unwrap()).unwrap();
        assert_eq!(snapshot(&git, &root, true, 100).unwrap().log.len(), 4);
        let snap = snapshot(&git, &root, false, 100).unwrap();
        assert_eq!(snap.state, RepoState::Normal);
        assert_eq!(snap.log[0].parents.len(), 2);
        assert!(std::fs::read_to_string(root.join("a.txt")).unwrap().contains("feature"));

        let detail = commit_detail(&git, &root, &snap.log[0].hash).unwrap();
        assert_eq!(detail.files.len(), 1);
        let old = Source::Rev(detail.parents[0].clone(), "a.txt".into()).read(&git, &root).unwrap();
        assert!(String::from_utf8_lossy(&old).contains("main"));

        create_tag(&git, &root, "v1.0", None, "Release 1.0").unwrap();
        create_tag(&git, &root, "light", Some("HEAD~1"), "").unwrap();
        let snap = snapshot(&git, &root, false, 100).unwrap();
        assert_eq!(snap.tags.len(), 2);
        assert!(snap.tags.iter().any(|t| t.name == "v1.0" && t.annotated));
        delete_tag(&git, &root, "light").unwrap();

        // Push to a bare remote; the first push sets the upstream.
        let bare = base.join("remote.git");
        git.global().args(["init", "--bare"]).arg(&bare).run().unwrap();
        add_remote(&git, &root, "origin", &bare.to_string_lossy()).unwrap();
        let snap = snapshot(&git, &root, false, 100).unwrap();
        push(&git, &root, &snap, PushOptions { tags: true, ..Default::default() }).unwrap();
        let snap = snapshot(&git, &root, false, 100).unwrap();
        assert_eq!(snap.head.upstream.as_deref(), Some(format!("origin/{main}").as_str()));

        let copy = base.join("copy");
        clone(&git, &bare.to_string_lossy(), &copy).unwrap();
        assert!(copy.join("a.txt").exists());
        std::fs::write(root.join("b.txt"), "b\n").unwrap();
        stage_all(&git, &root).unwrap();
        commit(&git, &root, "Add b", false).unwrap();
        let snap = snapshot(&git, &root, false, 100).unwrap();
        assert_eq!(snap.head.ahead, 1);
        assert_eq!(snap.log[0].direction, Some(Direction::Push));
        assert!(snap.log[1..].iter().all(|c| c.direction.is_none()));
        push(&git, &root, &snap, PushOptions::default()).unwrap();
        let ccfg = |k: &str, v: &str| git.cmd(&copy).args(["config", k, v]).run().unwrap();
        ccfg("user.name", "Test");
        ccfg("user.email", "test@example.com");
        fetch(&git, &copy).unwrap();
        let behind = snapshot(&git, &copy, false, 100).unwrap();
        assert_eq!(behind.head.behind, 1);
        assert_eq!(behind.log[0].direction, Some(Direction::Pull));
        assert_eq!(behind.log[0].subject, "Add b");

        // A differently named local branch diverges from the same upstream.
        create_branch(&git, &copy, "local-work", None, true).unwrap();
        git.cmd(&copy).args(["branch", "--set-upstream-to", &format!("origin/{main}")]).run().unwrap();
        git.cmd(&copy).args(["commit", "--allow-empty", "-m", "Local work"]).run().unwrap();
        for all in [false, true] {
            let snap = snapshot(&git, &copy, all, 100).unwrap();
            assert_eq!(snap.log.iter().filter(|c| c.direction.is_some()).count(), 2);
            assert!(snap.log.iter().any(|c| c.subject == "Local work" && c.direction == Some(Direction::Push)));
            assert!(snap.log.iter().any(|c| c.subject == "Add b" && c.direction == Some(Direction::Pull)));
        }
        for (reference, direction) in [
            ("refs/heads/local-work".to_owned(), Direction::Push),
            (format!("refs/remotes/origin/{main}"), Direction::Pull),
        ] {
            let snap = snapshot_history(&git, &copy, &HistoryScope::Reference(reference), 1).unwrap();
            assert_eq!(snap.log[0].direction, Some(direction));
        }
        checkout(&git, &copy, &main).unwrap();
        pull(&git, &copy, PullMode::Merge).unwrap();
        assert!(snapshot(&git, &copy, false, 100).unwrap().log.iter().all(|c| c.direction.is_none()));
        assert!(copy.join("b.txt").exists());

        std::fs::write(copy.join("b.txt"), "changed\n").unwrap();
        std::fs::write(copy.join("new.txt"), "new\n").unwrap();
        let snap = snapshot(&git, &copy, false, 100).unwrap();
        for file in &snap.files {
            discard(&git, &copy, file).unwrap();
        }
        assert!(snapshot(&git, &copy, false, 100).unwrap().files.is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
