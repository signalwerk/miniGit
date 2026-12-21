//! Repository-wide ignore rules. Only custom patterns may contain user-supplied globs.
use super::GitError;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

fn literal(value: &str) -> String {
    let mut rule = String::new();
    for c in value.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | ']' | ' ') || (rule.is_empty() && matches!(c, '#' | '!')) {
            rule.push('\\');
        }
        rule.push(c);
    }
    rule
}

pub fn exact(path: &str, folder: bool) -> String {
    format!("/{}{}", literal(path), if folder { "/" } else { "" })
}

pub fn anywhere(name: &str, folder: bool) -> String {
    format!("{}{}", literal(name), if folder { "/" } else { "" })
}

pub fn extension(ext: &str) -> String {
    format!("*.{}", literal(ext))
}

pub fn problem(pattern: &str) -> Option<&'static str> {
    if pattern.contains(['\n', '\r', '\0']) {
        Some("Use a single line for the pattern.")
    } else if pattern.trim().is_empty() || pattern.trim() == "/" || pattern.starts_with(['#', '!']) {
        Some("Enter an ignore pattern, such as *.log.")
    } else {
        None
    }
}

pub fn append(root: &Path, pattern: &str) -> Result<String, GitError> {
    if let Some(message) = problem(pattern) {
        return Err(GitError::new(message));
    }
    let error = |e| GitError::new(format!("Could not update .gitignore: {e}"));
    // A checkout can supply a symlink pointing outside the repository.
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(".gitignore"))
        .map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(GitError::new("Expected .gitignore to be a regular, unlinked file."));
    }
    file.lock().map_err(error)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(error)?;
    // A later negation can override an earlier copy of the same rule.
    for line in bytes.split(|&b| b == b'\n').rev() {
        if line.starts_with(b"!") {
            break;
        }
        if line.strip_suffix(b"\r").unwrap_or(line) == pattern.as_bytes() {
            return Ok("Pattern already in .gitignore".into());
        }
    }
    let eol = if bytes.windows(2).any(|w| w == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let separator = if bytes.is_empty() || bytes.ends_with(b"\n") { "" } else { eol };
    file.write_all(format!("{separator}{pattern}{eol}").as_bytes())
        .map_err(error)?;
    Ok(format!("Added {pattern} to .gitignore"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn git_matches_the_selected_scope() {
        let root = std::env::temp_dir().join(format!("minigit-ignore-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .current_dir(&root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args(args)
                .output()
                .unwrap()
                .status
                .code()
                .unwrap()
        };
        assert_eq!(git(&["init", "-q"]), 0);
        fs::write(root.join("tracked.md"), "").unwrap();
        assert_eq!(git(&["add", "tracked.md"]), 0);
        for rule in [
            exact("a/[x]*?.txt", false),
            exact("a/out", true),
            anywhere("!data ", false),
            anywhere("#cache", true),
            extension("md"),
            "temp-*/".into(),
        ] {
            append(&root, &rule).unwrap();
        }
        for path in [
            "a/[x]*?.txt",
            "a/out/file",
            "b/!data ",
            "b/#cache/file",
            "b/new.md",
            "temp-1/file",
        ] {
            assert_eq!(git(&["check-ignore", "-q", "--", path]), 0, "{path}");
        }
        for path in [
            "a/x1.txt",
            "b/[x]*?.txt",
            "b/out/file",
            "a/out",
            "b/!data",
            "b/#cache",
            "tracked.md",
        ] {
            assert_eq!(git(&["check-ignore", "-q", "--", path]), 1, "{path}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preserves_existing_rules_and_rejects_unsafe_writes() {
        let root = std::env::temp_dir().join(format!("minigit-ignore-write-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let file = root.join(".gitignore");
        fs::write(&file, "*.log\r\n!keep.log").unwrap();
        append(&root, "*.log").unwrap();
        append(&root, "*.log").unwrap();
        assert!(append(&root, "one\ntwo").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"*.log\r\n!keep.log\r\n*.log\r\n");
        let target = root.join("other");
        fs::rename(&file, &target).unwrap();
        std::os::unix::fs::symlink(target, file).unwrap();
        assert!(append(&root, "*").is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
