//! Stash selectors are reflog positions. Use object IDs for reads and apply,
//! and verify the position again immediately before a drop.
use super::parse::{self, ChangedFile, Kind};
use super::repo::{self, CommitDetail, RepoState, Snapshot};
use super::{Git, GitError};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Stash {
    pub key: String,
    pub hash: String,
    pub message: String,
    pub date: String,
}

#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub message: String,
    pub untracked: bool,
    pub keep_index: bool,
    pub paths: Vec<String>,
}

impl Snapshot {
    pub fn can_stash(&self) -> bool {
        !self.head.unborn() && self.state == RepoState::Normal && self.conflicts().next().is_none() && !self.files.is_empty()
    }

    pub fn can_apply_stash(&self) -> bool {
        self.state == RepoState::Normal && self.conflicts().next().is_none()
    }
}

pub fn list(git: &Git, root: &Path) -> Result<Vec<Stash>, GitError> {
    let output = git.cmd(root).args(["stash", "list", "-z", "--format=%H%x00%ci%x00%gs"]).quiet().text()?;
    let mut fields = output.split_terminator('\0');
    let mut entries = Vec::new();
    while let Some(hash) = fields.next() {
        let (Some(date), Some(message)) = (fields.next(), fields.next()) else {
            return Err(GitError::new("Unexpected output from git stash list"));
        };
        entries.push(Stash {
            key: format!("stash@{{{}}}", entries.len()),
            hash: hash.into(),
            message: message.into(),
            date: date.get(..16).unwrap_or(date).into(),
        });
    }
    Ok(entries)
}

pub fn detail(git: &Git, root: &Path, hash: &str) -> Result<CommitDetail, GitError> {
    let mut detail = repo::commit_detail(git, root, hash)?;
    if let [base, index, ..] = detail.parents.as_slice() {
        let raw = git.cmd(root).args(["diff", "--name-status", "-z", "-M", base, index, "--"]).quiet().run()?;
        detail.stash_index = parse::name_status(&raw);
    }
    // Git stores untracked files in a separate root commit.
    if let Some(extra) = detail.parents.get(2) {
        let paths = git.cmd(root).args(["ls-tree", "-rz", "--name-only", extra, "--"]).quiet().text()?;
        detail.files.extend(paths.split_terminator('\0').map(|path| ChangedFile {
            status: '?',
            path: path.into(),
            orig: None,
        }));
    }
    Ok(detail)
}

// Separate windows have separate serial workers. Coordinate the verify/drop
// sequence across MiniGit processes and linked worktrees sharing refs/stash.
fn lock(git: &Git, root: &Path) -> Result<std::fs::File, GitError> {
    use std::os::unix::fs::OpenOptionsExt;
    let common = git.cmd(root).args(["rev-parse", "--git-common-dir"]).quiet().text()?;
    let error = |e| GitError::new(format!("Could not lock stashes: {e}"));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(common.trim_end_matches('\n')).join("minigit-stash.lock"))
        .map_err(error)?;
    file.lock().map_err(error)?;
    Ok(file)
}

pub fn create(git: &Git, root: &Path, draft: &Draft) -> Result<String, GitError> {
    let _lock = lock(git, root)?;
    let mut paths = draft.paths.clone();
    if !paths.is_empty() {
        let raw = git.cmd(root).args(["status", "--porcelain=v2", "-z", "--untracked-files=all"]).quiet().run()?;
        let (_, files) = parse::status(&raw);
        // Path-limited stash push still snapshots the entire index.
        if files.iter().any(|f| f.staged() && !paths.contains(&f.path)) {
            return Err(GitError::new("Other files are staged. Unstage those files first or stash all changes."));
        }
        if !draft.untracked {
            paths.retain(|p| !files.iter().any(|f| f.path == *p && f.kind == Kind::Untracked));
        }
        if paths.is_empty() {
            return Err(GitError::new("No selected files remain to stash."));
        }
    }
    // Global --literal-pathspecs also changes Git's internal cleanup pathspec
    // and can leave untracked files behind on a repository-wide stash.
    let mut cmd = git.cmd(root).args(["stash", "push"]);
    if draft.untracked {
        cmd = cmd.arg("--include-untracked");
    }
    if draft.keep_index {
        cmd = cmd.arg("--keep-index");
    }
    if !draft.message.trim().is_empty() {
        cmd = cmd.args(["-m", draft.message.trim()]);
    }
    let output = cmd.arg("--").args(paths.iter().map(|p| format!(":(literal){p}"))).text()?;
    Ok(output.trim().to_owned())
}

fn verify(git: &Git, root: &Path, stash: &Stash) -> Result<(), GitError> {
    let actual = git.cmd(root).args(["rev-parse", "--verify", &stash.key]).quiet().text();
    if !actual.is_ok_and(|hash| hash.trim() == stash.hash) {
        return Err(GitError::new("The stash list changed. Select the stash again and retry."));
    }
    Ok(())
}

pub fn delete(git: &Git, root: &Path, stash: &Stash) -> Result<String, GitError> {
    let _lock = lock(git, root)?;
    drop_verified(git, root, stash)
}

fn drop_verified(git: &Git, root: &Path, stash: &Stash) -> Result<String, GitError> {
    verify(git, root, stash)?;
    git.cmd(root).args(["stash", "drop", &stash.key]).run()?;
    Ok("Stash deleted".into())
}

pub fn apply(git: &Git, root: &Path, stash: &Stash, restore_index: bool, remove: bool) -> Result<String, GitError> {
    let _lock = lock(git, root)?;
    verify(git, root, stash)?;
    let mut cmd = git.cmd(root).args(["stash", "apply"]);
    if restore_index {
        cmd = cmd.arg("--index");
    }
    cmd.arg(&stash.hash).run().map_err(|mut e| {
        e.message.push_str("\nThe stash was kept. Check Changes for any partially applied files or conflicts.");
        e
    })?;
    if remove {
        drop_verified(git, root, stash).map_err(|e| {
            GitError::new(format!("Changes applied, but deletion failed. Do not apply again. {}", e.message))
        })?;
        Ok("Stash applied and deleted".into())
    } else {
        Ok("Stash applied and kept".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn repository(name: &str) -> (Git, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("minigit-stash-{name}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let git = Git::new("", None, None);
        for args in [
            vec!["init", "-q"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "user.name", "Test"],
            vec!["config", "user.email", "test@example.com"],
        ] {
            git.cmd(&root).args(args).run().unwrap();
        }
        fs::write(root.join("tracked"), "base\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        repo::commit(&git, &root, "Base", false).unwrap();
        (git, root)
    }

    #[test]
    fn previews_and_restores_index_worktree_and_untracked_files() {
        let (git, root) = repository("preview");
        fs::write(root.join("tracked"), "index\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        fs::write(root.join("tracked"), "work\n").unwrap();
        fs::write(root.join("extra file"), "extra\n").unwrap();
        create(&git, &root, &Draft { message: "one: two".into(), untracked: true, ..Default::default() }).unwrap();
        let snap = repo::snapshot(&git, &root, false, 10).unwrap();
        assert!(snap.files.is_empty());
        let entry = &snap.stashes[0];
        assert!(entry.message.ends_with("one: two"));
        let preview = detail(&git, &root, &entry.hash).unwrap();
        assert_eq!(preview.files.len(), 2);
        assert_eq!(preview.stash_index.len(), 1);
        assert_eq!(preview.stash_index[0].path, "tracked");
        let extra = preview.files.iter().find(|f| f.status == '?').unwrap();
        let crate::app::Selection::CommitFile { hash, parent, file } =
            crate::app::Selection::from_detail(&preview, extra, false)
        else {
            panic!()
        };
        assert_eq!(parent, None);
        assert_eq!(repo::Source::Rev(hash, file.path).read(&git, &root).unwrap(), b"extra\n");
        apply(&git, &root, entry, true, true).unwrap();
        assert!(list(&git, &root).unwrap().is_empty());
        assert_eq!(fs::read(root.join("tracked")).unwrap(), b"work\n");
        assert_eq!(repo::Source::Index(0, "tracked".into()).read(&git, &root).unwrap(), b"index\n");
        assert_eq!(fs::read(root.join("extra file")).unwrap(), b"extra\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keep_index_leaves_staged_work_and_excluded_files_in_place() {
        let (git, root) = repository("keep");
        fs::write(root.join("tracked"), "staged\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        fs::write(root.join("tracked"), "unstaged\n").unwrap();
        fs::write(root.join("outside"), "untracked").unwrap();
        create(&git, &root, &Draft { keep_index: true, ..Default::default() }).unwrap();
        assert_eq!(fs::read(root.join("tracked")).unwrap(), b"staged\n");
        assert_eq!(fs::read(root.join("outside")).unwrap(), b"untracked");
        let entry = list(&git, &root).unwrap().remove(0);
        let preview = detail(&git, &root, &entry.hash).unwrap();
        assert_eq!(preview.files.len(), 1);
        assert_eq!(preview.stash_index.len(), 1);
        assert_eq!(repo::Source::Rev(entry.hash, "tracked".into()).read(&git, &root).unwrap(), b"unstaged\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_selectors_and_conflicts_never_drop_an_entry() {
        let (git, root) = repository("conflict");
        let save = |text| {
            fs::write(root.join("tracked"), text).unwrap();
            create(&git, &root, &Draft::default()).unwrap();
            list(&git, &root).unwrap().remove(0)
        };
        let first = save("first\n");
        let latest = save("second\n");
        assert!(delete(&git, &root, &first).is_err());
        assert!(apply(&git, &root, &first, false, true).is_err());
        assert_eq!(list(&git, &root).unwrap().len(), 2);
        delete(&git, &root, &latest).unwrap();
        fs::write(root.join("tracked"), "different\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        repo::commit(&git, &root, "Diverge", false).unwrap();
        assert!(apply(&git, &root, &first, false, true).is_err());
        assert_eq!(list(&git, &root).unwrap(), [first]);
        assert_eq!(repo::snapshot(&git, &root, false, 10).unwrap().conflicts().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scoped_stash_uses_literal_paths_and_apply_keeps_it() {
        let (git, root) = repository("scoped");
        let draft = Draft { paths: vec!["a[*]".into()], untracked: true, ..Default::default() };
        fs::write(root.join("tracked"), "unrelated\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        fs::write(root.join("a[*]"), "selected").unwrap();
        fs::write(root.join("a*"), "other").unwrap();
        assert!(create(&git, &root, &draft).is_err());
        repo::unstage_all(&git, &root, false).unwrap();
        create(&git, &root, &draft).unwrap();
        assert!(!root.join("a[*]").exists());
        assert!(root.join("a*").exists());
        let entry = list(&git, &root).unwrap().remove(0);
        assert_eq!(detail(&git, &root, &entry.hash).unwrap().files.len(), 1);
        apply(&git, &root, &entry, false, false).unwrap();
        assert_eq!(list(&git, &root).unwrap(), [entry]);
        assert_eq!(fs::read(root.join("a[*]")).unwrap(), b"selected");
        fs::remove_dir_all(root).unwrap();
    }
}
