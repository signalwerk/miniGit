//! Partial changes use the same row pairing as the displayed diff. Keep both
//! preimages until the serial worker runs, including across discard confirmation.

use std::fmt::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::parse::{FileStatus, Kind};
use super::{Git, GitError};
use crate::diff::FileDiff;
use crate::text::TextDoc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Stage,
    Discard,
}

#[derive(Clone, Debug)]
pub struct Edit {
    pub path: String,
    pub count: usize,
    pub action: Action,
    index: Option<String>,
    worktree: Option<String>,
    result: Option<String>,
}

fn bom(doc: &TextDoc) -> &'static str {
    if doc.size > doc.text.len() { "\u{feff}" } else { "" }
}

impl Edit {
    /// The two flags for a row select its deletion and insertion independently.
    pub fn new(
        file: &FileStatus,
        old: &TextDoc,
        new: &TextDoc,
        diff: &FileDiff,
        action: Action,
        selected: impl Fn(usize) -> (bool, bool),
    ) -> Self {
        let stage = action == Action::Stage;
        let tracked = file.kind != Kind::Untracked;
        let present = file.y != 'D';
        let base = if (stage && tracked) || !present { old } else { new };
        let other = if stage { new } else { old };
        let newline = if base.text.contains("\r\n") { "\r\n" } else { "\n" };
        let uniform = base.text.contains('\n')
            && base
                .text
                .split_inclusive('\n')
                .filter(|line| line.ends_with('\n'))
                .all(|line| line.ends_with("\r\n") == (newline == "\r\n"));
        let mut result = String::from(bom(base));
        let mut count = 0;
        let mut needs_break = false;
        let mut ends_at_other_eof = false;
        let mut append = |doc: &TextDoc, i: usize, counterpart: Option<usize>| {
            if needs_break {
                result.push_str(newline);
            }
            let end = doc.lines.get(i + 1).map_or(doc.text.len(), |line| line.start);
            let terminator = &doc.text[doc.lines[i].end..end];
            result.push_str(doc.line(i));
            result.push_str(if uniform && !terminator.is_empty() { newline } else { terminator });
            needs_break = terminator.is_empty();
            ends_at_other_eof = i + 1 < doc.len() && counterpart.is_some_and(|j| j + 1 == other.len());
        };
        for (r, row) in diff.rows.iter().enumerate() {
            let (remove, add) = selected(r);
            count += usize::from(remove) + usize::from(add);
            // Stage starts with the index, discard starts with the worktree.
            // Always keep equal rows from the destination (e.g. ignored spaces).
            let equal = row.kind == crate::diff::RowKind::Equal;
            if let Some(i) = row.left
                && remove != stage
            {
                append(old, i, if equal { row.right } else { None });
            }
            if let Some(i) = row.right
                && add == stage
            {
                append(new, i, if equal { row.left } else { None });
            }
        }
        // Removing an appended block can expose a formerly unterminated line.
        if ends_at_other_eof && !other.text.ends_with('\n') {
            result.truncate(result.len() - if result.ends_with("\r\n") { 2 } else { 1 });
        }
        let delete = if stage { !present } else { !tracked };
        Self {
            path: file.path.clone(),
            count,
            action,
            index: tracked.then(|| format!("{}{}", bom(old), old.text)),
            worktree: present.then(|| format!("{}{}", bom(new), new.text)),
            result: (!(delete && result == bom(base))).then_some(result),
        }
    }

    pub fn deletes_file(&self) -> bool {
        self.result.is_none()
    }

    pub fn apply(self, git: &Git, root: &Path) -> Result<String, GitError> {
        let stale = || {
            GitError::new(format!("{} changed since the diff was loaded. Review the refreshed diff and select the lines again.", self.path))
        };
        let entry = git.cmd(root).args(["--literal-pathspecs", "ls-files", "--stage", "-z", "--", &self.path]).quiet().run()?;
        let index_mode = match &self.index {
            None if entry.is_empty() => None,
            Some(expected) => {
                let mut parts = entry.splitn(2, |b| *b == b'\t');
                let meta = parts.next().ok_or_else(stale)?;
                let name = parts.next().ok_or_else(stale)?;
                let mut fields = meta.split(|b| *b == b' ');
                let mode = fields.next().ok_or_else(stale)?;
                let oid = std::str::from_utf8(fields.next().ok_or_else(stale)?).map_err(|_| stale())?;
                if !matches!(mode, b"100644" | b"100755")
                    || fields.next() != Some(b"0".as_slice())
                    || name.strip_suffix(b"\0") != Some(self.path.as_bytes())
                    || git.cmd(root).args(["cat-file", "blob", oid]).quiet().run()? != expected.as_bytes()
                {
                    return Err(stale());
                }
                Some(if mode == b"100755" { "100755" } else { "100644" })
            }
            _ => return Err(stale()),
        };
        let path = root.join(&self.path);
        let worktree_mode = match (path.symlink_metadata(), &self.worktree) {
            (Err(e), None) if e.kind() == std::io::ErrorKind::NotFound => None,
            (Ok(meta), Some(expected)) if meta.is_file() && std::fs::read(&path).map_err(|_| stale())? == expected.as_bytes() => {
                Some(if meta.permissions().mode() & 0o100 != 0 { "100755" } else { "100644" })
            }
            _ => return Err(stale()),
        };
        let mut cmd = git.cmd(root).args(["apply", "--whitespace=nowarn"]);
        let (before, verb) = match self.action {
            Action::Stage => {
                cmd = cmd.arg("--cached");
                (self.index.as_deref(), "Staged")
            }
            Action::Discard => (self.worktree.as_deref(), "Discarded"),
        };
        let mode = index_mode.or(worktree_mode).ok_or_else(stale)?;
        let patch = patch(&self.path, mode, before, self.result.as_deref());
        cmd.arg("-").stdin(patch).run()?;
        Ok(format!("{verb} {} line{} in {}", self.count, if self.count == 1 { "" } else { "s" }, self.path))
    }
}

// A single full-context hunk lets Git check the preimage again under its
// index lock. Quoted paths also work for tabs, quotes and embedded newlines.
fn patch(path: &str, mode: &str, before: Option<&str>, after: Option<&str>) -> String {
    let mut name = String::new();
    for byte in path.bytes() {
        match byte {
            b'"' | b'\\' => write!(name, "\\{}", char::from(byte)).unwrap(),
            32..=126 => name.push(char::from(byte)),
            _ => write!(name, "\\{byte:03o}").unwrap(),
        }
    }
    let a = format!("\"a/{name}\"");
    let b = format!("\"b/{name}\"");
    let mut patch = format!("diff --git {a} {b}\n");
    if before.is_none() {
        writeln!(patch, "new file mode {mode}").unwrap();
    } else if after.is_none() {
        writeln!(patch, "deleted file mode {mode}").unwrap();
    }
    writeln!(patch, "--- {}", if before.is_some() { &a } else { "/dev/null" }).unwrap();
    writeln!(patch, "+++ {}", if after.is_some() { &b } else { "/dev/null" }).unwrap();
    let range = |text: &str| if text.is_empty() { "0,0".to_owned() } else { format!("1,{}", text.lines().count()) };
    let (old, new) = (before.unwrap_or_default(), after.unwrap_or_default());
    writeln!(patch, "@@ -{} +{} @@", range(old), range(new)).unwrap();
    for (prefix, text) in [('-', old), ('+', new)] {
        for line in text.split_inclusive('\n') {
            patch.push(prefix);
            patch.push_str(line);
            if !line.ends_with('\n') {
                patch.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    patch
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{DiffOptions, diff_docs};
    use crate::git::repo::{self, Source};
    use std::fs;

    fn edit(path: &str, old: Option<&str>, new: Option<&str>, action: Action, picks: &[(usize, bool, bool)]) -> Edit {
        let file = FileStatus {
            sub: None,
            path: path.into(),
            orig: None,
            x: '.',
            y: if new.is_none() { 'D' } else { 'M' },
            kind: if old.is_none() { Kind::Untracked } else { Kind::Tracked },
        };
        let old = TextDoc::from_bytes(old.unwrap_or_default().as_bytes());
        let new = TextDoc::from_bytes(new.unwrap_or_default().as_bytes());
        let diff = diff_docs(&old, &new, DiffOptions::default());
        Edit::new(&file, &old, &new, &diff, action, |i| picks.iter().find(|p| p.0 == i).map_or((false, false), |p| (p.1, p.2)))
    }

    #[test]
    fn partial_edits_keep_line_boundaries_and_destination_endings() {
        let tail = |action| edit("a", Some("one"), Some("one\ntwo"), action, &[(1, false, true)]).result.unwrap();
        assert_eq!(tail(Action::Stage), "one\ntwo");
        assert_eq!(tail(Action::Discard), "one");
        let pick = |action, del, add| edit("a", Some("a\nb\n"), Some("a\r\nB\r\n"), action, &[(1, del, add)]).result.unwrap();
        assert_eq!(pick(Action::Stage, true, true), "a\nB\n");
        assert_eq!(pick(Action::Stage, true, false), "a\n");
        assert_eq!(pick(Action::Stage, false, true), "a\nb\nB\n");
        assert_eq!(pick(Action::Discard, true, true), "a\r\nb\r\n");
        assert_eq!(pick(Action::Discard, true, false), "a\r\nb\r\nB\r\n");
        assert_eq!(pick(Action::Discard, false, true), "a\r\n");
    }

    #[test]
    fn selected_changes_preserve_the_other_side_and_reject_stale_edits() {
        let git = Git::new("", None, None);
        let root = std::env::temp_dir().join(format!("minigit-lines-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        repo::init(&git, &root).unwrap();
        git.cmd(&root).args(["config", "core.autocrlf", "false"]).run().unwrap();
        let name = "a \"file\"\tü.txt";
        let path = root.join(name);
        let index = || Source::Index(0, name.into()).read(&git, &root).unwrap();
        let old = "\u{feff}staged\r\nold A\r\nold B\r\nsame\r\nold C";
        let new = "\u{feff}staged\r\nnew A\r\nnew B\r\nsame\r\nnew C";
        fs::write(&path, old).unwrap();
        repo::stage_all(&git, &root).unwrap();
        fs::write(&path, new).unwrap();

        let pick = |action| edit(name, Some(old), Some(new), action, &[(2, true, true), (4, true, true)]);
        let staged = "\u{feff}staged\r\nold A\r\nnew B\r\nsame\r\nnew C";
        let discarded = "\u{feff}staged\r\nnew A\r\nold B\r\nsame\r\nold C";
        pick(Action::Discard).apply(&git, &root).unwrap();
        assert_eq!(index(), old.as_bytes());
        assert_eq!(fs::read_to_string(&path).unwrap(), discarded);
        assert!(pick(Action::Stage).apply(&git, &root).is_err());
        assert_eq!(index(), old.as_bytes());

        fs::write(&path, new).unwrap();
        pick(Action::Stage).apply(&git, &root).unwrap();
        assert_eq!(index(), staged.as_bytes());
        assert!(pick(Action::Discard).apply(&git, &root).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), new);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn new_and_deleted_files_can_be_changed_one_line_at_a_time() {
        let git = Git::new("", None, None);
        let root = std::env::temp_dir().join(format!("minigit-new-lines-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        repo::init(&git, &root).unwrap();
        let name = "script.sh";
        let path = root.join(name);
        let index = || Source::Index(0, name.into()).read(&git, &root).unwrap();
        let new = "one\ntwo\nthree\n";
        fs::write(&path, new).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        edit(name, None, Some(new), Action::Discard, &[(1, false, true)]).apply(&git, &root).unwrap();
        let remaining = "one\nthree\n";
        assert_eq!(fs::read_to_string(&path).unwrap(), remaining);
        edit(name, None, Some(remaining), Action::Stage, &[(0, false, true)]).apply(&git, &root).unwrap();
        assert_eq!(index(), b"one\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), remaining);
        repo::stage_all(&git, &root).unwrap();
        fs::remove_file(&path).unwrap();
        edit(name, Some(remaining), None, Action::Discard, &[(1, true, false)]).apply(&git, &root).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "three\n");
        assert_ne!(fs::metadata(&path).unwrap().permissions().mode() & 0o100, 0);
        fs::remove_file(&path).unwrap();
        edit(name, Some(remaining), None, Action::Stage, &[(1, true, false)]).apply(&git, &root).unwrap();
        assert_eq!(index(), b"one\n");
        assert!(!path.exists());
        edit(name, Some("one\n"), None, Action::Stage, &[(0, true, false)]).apply(&git, &root).unwrap();
        assert!(git.cmd(&root).arg("ls-files").run().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
