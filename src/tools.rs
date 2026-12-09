//! External diff and merge tools.
//!
//! Commands are shell templates using the same variables as git's
//! `difftool.<tool>.cmd` / `mergetool.<tool>.cmd`: `$LOCAL`, `$REMOTE`, `$BASE`
//! and `$MERGED`. MiniGit writes the versions to compare to temporary files,
//! sets the variables and runs the template with `/bin/sh -c`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::git::Git;
use crate::git::parse::has_conflict_markers;
use crate::git::repo::Source;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Tool {
    /// Only the built-in diff view; no external tool.
    #[default]
    None,
    /// `git difftool` / `git mergetool` with the user's git configuration.
    GitConfig,
    MiniDiff,
    FileMerge,
    Kaleidoscope,
    VsCode,
    Meld,
    BeyondCompare,
    KDiff3,
    Custom,
}

impl Tool {
    pub const ALL: [Tool; 10] = [
        Self::None,
        Self::GitConfig,
        Self::MiniDiff,
        Self::FileMerge,
        Self::Kaleidoscope,
        Self::VsCode,
        Self::Meld,
        Self::BeyondCompare,
        Self::KDiff3,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::GitConfig => "Git config (difftool / mergetool)",
            Self::MiniDiff => "MiniDiff",
            Self::FileMerge => "FileMerge (opendiff)",
            Self::Kaleidoscope => "Kaleidoscope",
            Self::VsCode => "Visual Studio Code",
            Self::Meld => "Meld",
            Self::BeyondCompare => "Beyond Compare",
            Self::KDiff3 => "KDiff3",
            Self::Custom => "Custom command",
        }
    }

    /// Template for comparing `$LOCAL` (old) with `$REMOTE` (new).
    pub fn diff_template(self) -> Option<&'static str> {
        Some(match self {
            Self::MiniDiff => r#"minidiff "$LOCAL" "$REMOTE""#,
            Self::FileMerge => r#"opendiff "$LOCAL" "$REMOTE" | cat"#,
            Self::Kaleidoscope => r#"ksdiff --partial-changeset -- "$LOCAL" "$REMOTE""#,
            Self::VsCode => r#"code --wait --diff "$LOCAL" "$REMOTE""#,
            Self::Meld => r#"meld "$LOCAL" "$REMOTE""#,
            Self::BeyondCompare => r#"bcomp "$LOCAL" "$REMOTE""#,
            Self::KDiff3 => r#"kdiff3 "$LOCAL" "$REMOTE""#,
            Self::None | Self::GitConfig | Self::Custom => return None,
        })
    }

    /// Template for a three-way merge that writes `$MERGED`.
    pub fn merge_template(self) -> Option<&'static str> {
        Some(match self {
            Self::MiniDiff => r#"minidiff --merge "$LOCAL" "$REMOTE" "$BASE" "$MERGED""#,
            Self::FileMerge => r#"opendiff "$LOCAL" "$REMOTE" -ancestor "$BASE" -merge "$MERGED" | cat"#,
            Self::Kaleidoscope => r#"ksdiff --merge --output "$MERGED" --base "$BASE" -- "$LOCAL" "$REMOTE""#,
            Self::VsCode => r#"code --wait --merge "$REMOTE" "$LOCAL" "$BASE" "$MERGED""#,
            Self::Meld => r#"meld "$LOCAL" "$BASE" "$REMOTE" --output "$MERGED""#,
            Self::BeyondCompare => r#"bcomp "$LOCAL" "$REMOTE" "$BASE" "$MERGED""#,
            Self::KDiff3 => r#"kdiff3 "$BASE" "$LOCAL" "$REMOTE" -o "$MERGED""#,
            Self::None | Self::GitConfig | Self::Custom => return None,
        })
    }

    /// The executable a preset needs, to tell whether it is installed.
    pub fn program(self) -> Option<&'static str> {
        Some(match self {
            Self::MiniDiff => "minidiff",
            Self::FileMerge => "opendiff",
            Self::Kaleidoscope => "ksdiff",
            Self::VsCode => "code",
            Self::Meld => "meld",
            Self::BeyondCompare => "bcomp",
            Self::KDiff3 => "kdiff3",
            Self::None | Self::GitConfig | Self::Custom => return None,
        })
    }

    pub fn installed(self, git: &Git) -> bool {
        self.program().is_none_or(|p| crate::git::which(p, git.path_env()).is_some())
    }

    /// MiniDiff when it is installed, otherwise nothing.
    pub fn detect_default(git: &Git) -> Tool {
        if Self::MiniDiff.installed(git) { Self::MiniDiff } else { Self::None }
    }
}

/// The resolved command for a configured tool: preset or custom template.
pub fn template(tool: Tool, custom: &str, merge: bool) -> Option<String> {
    match tool {
        Tool::Custom => (!custom.trim().is_empty()).then(|| custom.trim().to_owned()),
        _ if merge => tool.merge_template().map(str::to_owned),
        _ => tool.diff_template().map(str::to_owned),
    }
}

#[derive(Clone, Debug, Default)]
pub struct ToolFiles {
    pub local: PathBuf,
    pub remote: PathBuf,
    pub base: Option<PathBuf>,
    pub merged: Option<PathBuf>,
}

/// Run a template with `$LOCAL` / `$REMOTE` / `$BASE` / `$MERGED` set.
pub fn command(git: &Git, template: &str, files: &ToolFiles, cwd: &Path) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(template).current_dir(cwd);
    git.base_env(&mut cmd);
    cmd.env("LOCAL", &files.local).env("REMOTE", &files.remote);
    if let Some(base) = &files.base {
        cmd.env("BASE", base);
    }
    if let Some(merged) = &files.merged {
        cmd.env("MERGED", merged);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    cmd
}

/// Wait for a tool; `Ok(false)` when it exited with an error status.
pub fn run(git: &Git, template: &str, files: &ToolFiles, cwd: &Path) -> Result<bool, String> {
    let output = command(git, template, files, cwd).output().map_err(|e| format!("Could not start the tool: {e}"))?;
    if output.status.code() == Some(127) {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(format!(
            "The tool command was not found. Check the tool in Preferences, or install it.\n\n{template}\n{stderr}"
        ));
    }
    Ok(output.status.success())
}

/// Resolve one conflicted file with a merge tool. Returns a message and
/// whether the file is resolved (saved, exit 0, no conflict markers left).
pub fn merge_file(git: &Git, root: &Path, template: &str, path: &str) -> Result<(String, bool), String> {
    let temp = |stage: u8, tag: &str| -> Result<PathBuf, String> {
        let bytes = Source::Index(stage, path.to_owned()).read(git, root).map_err(|e| e.message)?;
        temp_file(path, tag, &bytes).map_err(|e| e.to_string())
    };
    let merged = root.join(path);
    let files = ToolFiles {
        base: Some(temp(1, "BASE")?),
        local: temp(2, "LOCAL")?,
        remote: temp(3, "REMOTE")?,
        merged: Some(merged.clone()),
    };
    let ok = run(git, template, &files, root)?;
    for f in [Some(&files.local), Some(&files.remote), files.base.as_ref()].into_iter().flatten() {
        let _ = std::fs::remove_file(f);
    }
    let text = std::fs::read_to_string(&merged).unwrap_or_default();
    let name = crate::git::repo::file_name(path);
    Ok(if !ok {
        (format!("{name} was not resolved (the merge tool was closed without saving)."), false)
    } else if has_conflict_markers(&text) {
        (format!("{name} still contains conflict markers."), false)
    } else {
        (format!("Resolved {name}"), true)
    })
}

/// Folder for the temporary versions handed to external tools.
pub fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("minigit-tools");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Write one version of `path` to a temp file, keeping its extension so the
/// tool can highlight it: `src/main.rs` + `LOCAL` → `main_LOCAL_1234.rs`.
pub fn temp_file(path: &str, tag: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let name = crate::git::repo::file_name(path);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    let unique = crate::ui::next_id();
    let file = temp_dir().join(format!("{stem}_{tag}_{}_{unique}{ext}", std::process::id()));
    std::fs::write(&file, bytes)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_use_git_variables() {
        for tool in Tool::ALL {
            if let Some(t) = tool.diff_template() {
                assert!(t.contains("\"$LOCAL\"") && t.contains("\"$REMOTE\""), "{tool:?}");
            }
            if let Some(t) = tool.merge_template() {
                assert!(t.contains("\"$MERGED\""), "{tool:?}");
            }
        }
        assert_eq!(template(Tool::Custom, "  ", false), None);
        assert_eq!(template(Tool::Custom, "x \"$LOCAL\"", true).as_deref(), Some("x \"$LOCAL\""));
        assert_eq!(template(Tool::None, "ignored", false), None);
    }

    /// A scripted "merge tool" resolves a real conflict by taking theirs.
    #[cfg(unix)]
    #[test]
    fn merge_tool_resolves_conflicts() {
        use crate::git::repo;
        let git = Git::new("", None, None);
        if git.version().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!("minigit-mergetool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        repo::init(&git, &root).unwrap();
        for (k, v) in [("user.name", "T"), ("user.email", "t@x"), ("commit.gpgsign", "false")] {
            git.cmd(&root).args(["config", k, v]).run().unwrap();
        }
        std::fs::write(root.join("f.txt"), "a\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        repo::commit(&git, &root, "base", false).unwrap();
        repo::create_branch(&git, &root, "other", None, true).unwrap();
        std::fs::write(root.join("f.txt"), "theirs\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        repo::commit(&git, &root, "theirs", false).unwrap();
        git.cmd(&root).args(["switch", "-"]).run().unwrap();
        std::fs::write(root.join("f.txt"), "ours\n").unwrap();
        repo::stage_all(&git, &root).unwrap();
        repo::commit(&git, &root, "ours", false).unwrap();
        assert!(repo::merge(&git, &root, "other", false).is_err());

        // A tool that gives up leaves the conflict.
        let (_, resolved) = merge_file(&git, &root, "exit 1", "f.txt").unwrap();
        assert!(!resolved);
        // A tool that saves without markers resolves it.
        let (msg, resolved) = merge_file(&git, &root, r#"cp "$REMOTE" "$MERGED""#, "f.txt").unwrap();
        assert!(resolved, "{msg}");
        assert_eq!(std::fs::read_to_string(root.join("f.txt")).unwrap(), "theirs\n");
        // A missing tool is reported, not silently ignored.
        assert!(merge_file(&git, &root, "no-such-tool-xyz", "f.txt").unwrap_err().contains("not found"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn runs_templates_with_variables() {
        let git = Git::new("", None, None);
        let dir = temp_dir();
        let out = dir.join(format!("out-{}.txt", std::process::id()));
        let a = temp_file("x/name.rs", "LOCAL", b"a").unwrap();
        assert!(a.file_name().unwrap().to_string_lossy().ends_with(".rs"));
        let files = ToolFiles { local: a.clone(), remote: a.clone(), base: None, merged: Some(out.clone()) };
        let status = command(&git, r#"cat "$LOCAL" "$REMOTE" > "$MERGED""#, &files, &dir).status().unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "aa");
        let _ = std::fs::remove_file(out);
        let _ = std::fs::remove_file(a);
    }
}
