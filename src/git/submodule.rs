//! A submodule is a mode-160000 index entry. Its configured name need not match its path.
use super::{Git, GitError, parse::FileStatus, repo};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Submodule {
    pub path: String,
    pub url: String,
    pub branch: String,
    pub index: String,
    pub checkout: Option<String>,
}

pub fn path_problem(path: &str) -> Option<&'static str> {
    if path.starts_with('-')
        || path.chars().any(char::is_control)
        || path.split('/').any(|p| matches!(p, "" | "." | "..") || p.eq_ignore_ascii_case(".git"))
    {
        Some("Choose a relative folder inside the repository, such as vendor/library.")
    } else {
        None
    }
}

fn location(root: &Path, path: &str) -> Result<PathBuf, GitError> {
    if let Some(problem) = path_problem(path) {
        return Err(GitError::new(problem));
    }
    let mut dir = root.to_owned();
    for part in path.split('/') {
        dir.push(part);
        if dir.is_symlink() {
            return Err(GitError::new("A submodule path cannot go through a symbolic link."));
        }
    }
    Ok(dir)
}

pub fn open_root(git: &Git, root: &Path, path: &str) -> Result<PathBuf, GitError> {
    let dir = location(root, path)?;
    if !dir.join(".git").exists() || repo::discover(git, &dir)? != dir {
        return Err(GitError::new("Initialize this submodule before opening it."));
    }
    Ok(dir)
}

fn settings(git: &Git, root: &Path) -> Result<BTreeMap<String, (String, String)>, GitError> {
    let file = root.join(".gitmodules");
    if file.is_symlink() {
        return Err(GitError::new("Expected a regular .gitmodules file."));
    }
    if !file.is_file() {
        return Ok(BTreeMap::new());
    }
    let raw = git.cmd(root).args(["config", "--no-includes", "--file", ".gitmodules", "-z", "--list"]).quiet().text()?;
    let mut values = BTreeMap::<_, Submodule>::new();
    for record in raw.split_terminator('\0') {
        let Some((key, value)) = record.split_once('\n') else { continue };
        let Some((name, key)) = key.strip_prefix("submodule.").and_then(|k| k.rsplit_once('.')) else { continue };
        let item = values.entry(name).or_default();
        match key {
            "path" => item.path = value.into(),
            "url" => item.url = value.into(),
            "branch" => item.branch = value.into(),
            _ => {}
        }
    }
    Ok(values.into_values().map(|m| (m.path, (m.url, m.branch))).collect())
}

pub fn list(git: &Git, root: &Path, index: &[u8], status: Option<&[FileStatus]>) -> Vec<Submodule> {
    let raw = String::from_utf8_lossy(index);
    let links: BTreeMap<_, _> = raw
        .split_terminator('\0')
        .filter_map(|line| {
            let (meta, path) = line.strip_prefix("160000 ")?.split_once('\t')?;
            let (oid, stage) = meta.split_once(' ')?;
            Some((path, if stage == "0" { oid } else { "" }))
        })
        .collect();
    if links.is_empty() {
        return Vec::new();
    }
    // A broken .gitmodules (e.g. during a merge) must not prevent opening Changes.
    let mut config = settings(git, root).unwrap_or_default();
    links
        .into_iter()
        .map(|(path, oid)| {
            let (url, branch) = config.remove(path).unwrap_or_default();
            let checkout = location(root, path).ok().filter(|dir| dir.join(".git").exists()).and_then(|dir| {
                // With --ignore-submodules=none, a clean checkout matches the index.
                // Avoid spawning a process per clean child during ordinary refreshes.
                if !oid.is_empty() && status.is_some_and(|files| !files.iter().any(|f| f.path == path)) {
                    return Some(oid.to_owned());
                }
                git.cmd(&dir).args(["rev-parse", "--verify", "HEAD"]).quiet().text().ok().map(|s| s.trim().to_owned())
            });
            Submodule { path: path.into(), url, branch, index: oid.into(), checkout }
        })
        .collect()
}

fn verify(git: &Git, root: &Path, module: &Submodule) -> Result<PathBuf, GitError> {
    if module.index.is_empty() {
        return Err(GitError::new("Resolve the submodule conflict before changing its configuration or checkout."));
    }
    let dir = location(root, &module.path)?;
    settings(git, root)?;
    let raw = git.cmd(root).args(["--literal-pathspecs", "ls-files", "--stage", "-z", "--", &module.path]).quiet().run()?;
    if list(git, root, &raw, None).as_slice() != std::slice::from_ref(module) {
        return Err(GitError::new("The submodule changed. Refresh and try again."));
    }
    Ok(dir)
}

pub fn save(
    git: &Git,
    root: &Path,
    old: Option<&Submodule>,
    path: &str,
    url: &str,
    branch: &str,
) -> Result<String, GitError> {
    let dir = location(root, path)?;
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_control) {
        return Err(GitError::new("Enter a repository URL."));
    }
    if !branch.is_empty() && branch != "." {
        git.cmd(root).args(["check-ref-format", "--branch", branch]).quiet().run()?;
    }
    if let Some(old) = old {
        verify(git, root, old)?;
        if path != old.path {
            if dir.exists() || !dir.parent().is_some_and(Path::is_dir) {
                return Err(GitError::new("Choose an unused path inside an existing folder."));
            }
            git.cmd(root).args(["--literal-pathspecs", "mv", "--", &old.path, path]).run()?;
        }
        if url != old.url {
            git.cmd(root).args(["submodule", "set-url", "--", path, url]).run()?;
        }
        if branch != old.branch {
            let cmd = git.cmd(root).args(["submodule", "set-branch"]);
            let cmd = if branch.is_empty() { cmd.arg("--default") } else { cmd.args(["--branch", branch]) };
            cmd.args(["--", path]).run()?;
        }
        Ok(format!("Updated {path}. Review .gitmodules in Changes."))
    } else {
        settings(git, root)?;
        if dir.exists() {
            return Err(GitError::new("Choose a folder that does not already exist."));
        }
        let mut cmd = git.cmd(root).args(["submodule", "add"]);
        if !branch.is_empty() {
            cmd = cmd.args(["-b", branch]);
        }
        cmd.args(["--", url, path]).network().run()?;
        Ok(format!("Added {path}"))
    }
}

pub fn update(git: &Git, root: &Path, module: &Submodule, remote: bool) -> Result<String, GitError> {
    verify(git, root, module)?;
    let mut cmd = git.cmd(root).args(["--literal-pathspecs", "submodule", "update", "--init", "--checkout"]);
    if remote {
        cmd = cmd.arg("--remote");
    }
    cmd.args(["--", &module.path]).network().run()?;
    Ok(format!("Updated {}", module.path))
}

pub fn remove(git: &Git, root: &Path, module: &Submodule) -> Result<String, GitError> {
    let dir = verify(git, root, module)?;
    if module.checkout.is_some() {
        let child = open_root(git, root, &module.path)?;
        let changes = git
            .cmd(&child)
            .args(["status", "--porcelain=v2", "-z", "--ignored", "--ignore-submodules=none"])
            .quiet()
            .run()?;
        if !changes.is_empty() || module.checkout.as_ref() != Some(&module.index) {
            return Err(GitError::new(
                "This submodule has local changes, ignored files or a different checkout. Save your work before removing it.",
            ));
        }
    } else if dir.exists() && !dir.read_dir().is_ok_and(|mut entries| entries.next().is_none()) {
        return Err(GitError::new("The uninitialized submodule folder is not empty."));
    }
    git.cmd(root).args(["--literal-pathspecs", "rm", "--", &module.path]).run()?;
    Ok(format!("Staged removal of {}", module.path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn manage_and_work_inside_a_submodule() {
        let base = std::env::temp_dir().join(format!("minigit-modules-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let base = base.canonicalize().unwrap();
        // Only this disposable fixture allows local clones. Production uses Git's protocol policy.
        let wrapper = base.join("test-git");
        fs::write(&wrapper, "#!/bin/sh\nexec git -c protocol.file.allow=always -c user.name=Tester -c user.email=test@example.com -c commit.gpgsign=false \"$@\"\n").unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let git = Git::new(wrapper.to_str().unwrap(), None, None);
        let source = base.join("library");
        let parent = base.join("parent");
        for root in [&source, &parent] {
            repo::init(&git, root).unwrap();
            fs::write(root.join("file"), "first").unwrap();
            repo::stage_all(&git, root).unwrap();
            repo::commit(&git, root, "Initial", false).unwrap();
        }
        let path = "vendor/our library";
        let url = source.to_str().unwrap();
        let snapshot = || repo::snapshot(&git, &parent, false, 10).unwrap();
        save(&git, &parent, None, path, url, "").unwrap();
        let original = snapshot().submodules.remove(0);
        assert_eq!(original.url, url);
        assert_eq!(original.checkout.as_ref(), Some(&original.index));
        repo::commit(&git, &parent, "Add library", false).unwrap();
        save(&git, &parent, Some(&original), path, "https://github.com/example/library.git", "topic/test").unwrap();
        let edited = snapshot().submodules.remove(0);
        assert_eq!(edited.branch, "topic/test");
        assert_eq!(edited.url, "https://github.com/example/library.git");
        assert!(remove(&git, &parent, &original).is_err());
        save(&git, &parent, Some(&edited), path, url, "").unwrap();
        git.cmd(&parent).args(["submodule", "deinit", "--", path]).run().unwrap();
        let empty = snapshot().submodules.remove(0);
        assert!(empty.checkout.is_none());
        assert!(open_root(&git, &parent, path).is_err());
        update(&git, &parent, &empty, false).unwrap();
        let restored = snapshot().submodules.remove(0);
        let renamed = "vendor/renamed";
        save(&git, &parent, Some(&restored), renamed, url, "").unwrap();
        let moved = snapshot().submodules.remove(0);
        assert_eq!(moved.path, renamed);
        assert_eq!(moved.url, url);
        save(&git, &parent, Some(&moved), path, url, "").unwrap();
        fs::write(source.join("file"), "remote").unwrap();
        repo::stage_all(&git, &source).unwrap();
        repo::commit(&git, &source, "Upstream change", false).unwrap();
        let child = open_root(&git, &parent, path).unwrap();
        update(&git, &parent, &snapshot().submodules[0], true).unwrap();
        assert_eq!(fs::read(child.join("file")).unwrap(), b"remote");
        update(&git, &parent, &snapshot().submodules[0], false).unwrap();
        assert_eq!(fs::read(child.join("file")).unwrap(), b"first");
        fs::write(child.join("file"), "second").unwrap();
        fs::write(child.join("more"), "new").unwrap();
        let dirty = snapshot();
        let file = dirty.files.iter().find(|f| f.path == path).unwrap();
        let sub = file.sub.as_ref().unwrap();
        assert!(sub.modified && sub.untracked && !file.stageable());
        assert!(remove(&git, &parent, &dirty.submodules[0]).is_err());
        assert!(child.join("more").exists());
        repo::stage_all(&git, &child).unwrap();
        repo::commit(&git, &child, "Work in child", false).unwrap();
        assert!(snapshot().files.iter().any(|f| f.path == path && f.stageable()));
        repo::stage(&git, &parent, &[path.into()]).unwrap();
        let staged = snapshot();
        assert!(staged.files.iter().any(|f| f.path == path && f.staged()));
        repo::commit(&git, &parent, "Advance library", false).unwrap();
        remove(&git, &parent, &staged.submodules[0]).unwrap();
        assert!(snapshot().submodules.is_empty());
        assert!(source.join("file").exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn reject_unsafe_paths() {
        for path in ["", "../outside", "lib/../../outside", "/absolute", "a/.git/x", ".gIt", "-f", "lib//x"] {
            assert!(path_problem(path).is_some());
        }
    }
}
