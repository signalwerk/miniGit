//! Parsers for git's machine-readable output formats.

/// `# branch.*` headers of `git status --porcelain=v2 --branch`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    /// `None` when HEAD is detached.
    pub branch: Option<String>,
    /// `None` before the first commit.
    pub oid: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

impl Head {
    pub fn unborn(&self) -> bool {
        self.oid.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tracked,
    Untracked,
    Conflict,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubStatus {
    pub commit_changed: bool,
    pub modified: bool,
    pub untracked: bool,
    pub previous: Option<String>,
}

impl SubStatus {
    fn parse(fields: &[&str]) -> Option<Self> {
        let flags = fields[2].as_bytes();
        if !fields[2].starts_with('S') && fields[3] != "160000" { return None; }
        Some(Self {
            commit_changed: flags.get(1) == Some(&b'C'),
            modified: flags.get(2) == Some(&b'M'),
            untracked: flags.get(3) == Some(&b'U'),
            previous: (fields[3] == "160000" && fields[0] != "u").then(|| fields[6].to_owned()),
        })
    }
}

/// One entry of `git status`.
#[derive(Clone, Debug, PartialEq)]
pub struct FileStatus {
    pub path: String,
    /// Source of a rename or copy.
    pub orig: Option<String>,
    /// Index status (`X`), `.` when unchanged.
    pub x: char,
    /// Work tree status (`Y`), `.` when unchanged.
    pub y: char,
    pub kind: Kind,
    pub sub: Option<SubStatus>,
}

impl FileStatus {
    pub fn staged(&self) -> bool {
        self.kind == Kind::Tracked && self.x != '.'
    }

    pub fn unstaged(&self) -> bool {
        self.kind == Kind::Untracked || (self.kind == Kind::Tracked && self.y != '.')
    }

    pub fn stageable(&self) -> bool {
        self.unstaged() && self.sub.as_ref().is_none_or(|s| s.commit_changed || self.y == 'D')
    }

    /// Status letter for the staged side.
    pub fn staged_code(&self) -> char {
        self.x
    }

    /// Status letter for the unstaged side (`?` = untracked).
    pub fn unstaged_code(&self) -> char {
        match self.kind {
            Kind::Untracked => '?',
            _ => self.y,
        }
    }

    /// Human description of a conflict, e.g. "both modified".
    pub fn conflict_label(&self) -> &'static str {
        match (self.x, self.y) {
            ('D', 'D') => "both deleted",
            ('A', 'U') => "added by us",
            ('U', 'D') => "deleted by them",
            ('U', 'A') => "added by them",
            ('D', 'U') => "deleted by us",
            ('A', 'A') => "both added",
            _ => "both modified",
        }
    }
}

fn fields(s: &str, n: usize) -> Vec<&str> {
    s.splitn(n, ' ').collect()
}

/// Parse `git status --porcelain=v2 --branch -z`.
pub fn status(raw: &[u8]) -> (Head, Vec<FileStatus>) {
    let text = String::from_utf8_lossy(raw);
    let mut head = Head::default();
    let mut files = Vec::new();
    let mut parts = text.split('\0');
    while let Some(entry) = parts.next() {
        if entry.is_empty() {
            continue;
        }
        if let Some(h) = entry.strip_prefix("# ") {
            let (key, value) = h.split_once(' ').unwrap_or((h, ""));
            match key {
                "branch.oid" => head.oid = (value != "(initial)").then(|| value.to_owned()),
                "branch.head" => head.branch = (value != "(detached)").then(|| value.to_owned()),
                "branch.upstream" => head.upstream = Some(value.to_owned()),
                "branch.ab" => {
                    for v in value.split(' ') {
                        if let Some(a) = v.strip_prefix('+') {
                            head.ahead = a.parse().unwrap_or(0);
                        } else if let Some(b) = v.strip_prefix('-') {
                            head.behind = b.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let xy = |s: &str| {
            let mut c = s.chars();
            (c.next().unwrap_or('.'), c.next().unwrap_or('.'))
        };
        match entry.as_bytes()[0] {
            b'1' => {
                let f = fields(entry, 9);
                if f.len() == 9 {
                    let (x, y) = xy(f[1]);
                    files.push(FileStatus { sub: SubStatus::parse(&f), path: f[8].to_owned(), orig: None, x, y, kind: Kind::Tracked });
                }
            }
            b'2' => {
                let f = fields(entry, 10);
                let orig = parts.next().map(str::to_owned);
                if f.len() == 10 {
                    let (x, y) = xy(f[1]);
                    files.push(FileStatus { sub: SubStatus::parse(&f), path: f[9].to_owned(), orig, x, y, kind: Kind::Tracked });
                }
            }
            b'u' => {
                let f = fields(entry, 11);
                if f.len() == 11 {
                    let (x, y) = xy(f[1]);
                    files.push(FileStatus { sub: SubStatus::parse(&f), path: f[10].to_owned(), orig: None, x, y, kind: Kind::Conflict });
                }
            }
            b'?' => files.push(FileStatus {
                path: entry[2..].to_owned(),
                orig: None,
                x: '?',
                y: '?',
                kind: Kind::Untracked,
                sub: None,
            }),
            _ => {}
        }
    }
    (head, files)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Push,
    Pull,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub direction: Option<Direction>,
    pub hash: String,
    pub short: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub relative: String,
    pub refs: Vec<String>,
    pub subject: String,
}

/// `git log` format matching [`log`].
pub const LOG_FORMAT: &str = "--format=%H%x00%h%x00%P%x00%an%x00%ae%x00%ad%x00%ar%x00%D%x00%s%x1e";

pub fn log(raw: &str) -> Vec<Commit> {
    raw.split('\x1e')
        .filter_map(|rec| {
            let rec = rec.trim_start_matches('\n');
            if rec.is_empty() {
                return None;
            }
            let f: Vec<&str> = rec.splitn(9, '\0').collect();
            if f.len() != 9 {
                return None;
            }
            Some(Commit {
                direction: None,
                hash: f[0].to_owned(),
                short: f[1].to_owned(),
                parents: f[2].split_whitespace().map(str::to_owned).collect(),
                author: f[3].to_owned(),
                email: f[4].to_owned(),
                date: f[5].to_owned(),
                relative: f[6].to_owned(),
                refs: f[7].split(", ").filter(|r| !r.is_empty()).map(str::to_owned).collect(),
                subject: f[8].trim_end().to_owned(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    /// Short name, e.g. `main` or `origin/main`.
    pub name: String,
    pub remote: bool,
    pub upstream_ref: Option<String>,
    pub upstream: Option<String>,
    /// e.g. `ahead 1, behind 2` or `gone`.
    pub track: String,
    pub head: bool,
    pub oid: String,
    pub subject: String,
}

impl Branch {
    /// `origin/feature/x` → (`origin`, `feature/x`).
    pub fn split_remote(&self) -> Option<(&str, &str)> {
        if self.remote { self.name.split_once('/') } else { None }
    }
}

pub const REF_FORMAT: &str =
    "--format=%(refname)%00%(upstream)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(HEAD)%00%(objectname:short)%00%(contents:subject)";

/// Parse `git for-each-ref` with [`REF_FORMAT`] over `refs/heads` and `refs/remotes`.
pub fn branches(raw: &str) -> Vec<Branch> {
    raw.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.splitn(7, '\0').collect();
            if f.len() != 7 {
                return None;
            }
            let remote = f[0].starts_with("refs/remotes/");
            // `origin/HEAD` is a pointer, not a branch.
            if remote && f[0].ends_with("/HEAD") {
                return None;
            }
            Some(Branch {
                name: f[0].strip_prefix(if remote { "refs/remotes/" } else { "refs/heads/" }).unwrap_or(f[0]).to_owned(),
                remote,
                upstream_ref: (!f[1].is_empty()).then(|| f[1].to_owned()),
                upstream: (!f[2].is_empty()).then(|| f[2].to_owned()),
                track: f[3].to_owned(),
                head: f[4] == "*",
                oid: f[5].to_owned(),
                subject: f[6].to_owned(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub name: String,
    pub oid: String,
    pub subject: String,
    pub annotated: bool,
}

pub const TAG_FORMAT: &str = "--format=%(refname:strip=2)%00%(objectname:short)%00%(objecttype)%00%(contents:subject)";

pub fn tags(raw: &str) -> Vec<Tag> {
    raw.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.splitn(4, '\0').collect();
            (f.len() == 4).then(|| Tag {
                name: f[0].to_owned(),
                oid: f[1].to_owned(),
                annotated: f[2] == "tag",
                subject: f[3].to_owned(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub name: String,
    pub url: String,
}

/// Parse `git remote -v` (fetch URLs only).
pub fn remotes(raw: &str) -> Vec<Remote> {
    let mut out: Vec<Remote> = Vec::new();
    for line in raw.lines() {
        // Local remote paths can contain spaces, including the literal text "(fetch)".
        let Some((name, value)) = line.split_once('\t') else { continue };
        if value.ends_with(" (push)") { continue; }
        let url = value.rsplit_once(" (fetch)").map_or(value, |(url, _)| url);
        if !out.iter().any(|r| r.name == name) {
            out.push(Remote { name: name.to_owned(), url: url.to_owned() });
        }
    }
    out
}

/// A file changed by a commit.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChangedFile {
    pub status: char,
    pub path: String,
    pub orig: Option<String>,
}

/// Parse `--name-status -z` output.
pub fn name_status(raw: &[u8]) -> Vec<ChangedFile> {
    let text = String::from_utf8_lossy(raw);
    let mut parts = text.split('\0').filter(|s| !s.is_empty());
    let mut out = Vec::new();
    while let Some(code) = parts.next() {
        let status = code.trim().chars().next().unwrap_or('M');
        if matches!(status, 'R' | 'C') {
            let (Some(orig), Some(path)) = (parts.next(), parts.next()) else { break };
            out.push(ChangedFile { status, path: path.to_owned(), orig: Some(orig.to_owned()) });
        } else if let Some(path) = parts.next() {
            out.push(ChangedFile { status, path: path.to_owned(), orig: None });
        }
    }
    out
}

/// Suggested folder name for a clone URL: `https://x/y/repo.git` → `repo`.
pub fn repo_name_from_url(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':', '\\']).next().unwrap_or(trimmed);
    last.strip_suffix(".git").unwrap_or(last).to_owned()
}

/// Whether text still contains git conflict markers.
pub fn has_conflict_markers(text: &str) -> bool {
    let mut open = false;
    for line in text.lines() {
        if line.starts_with("<<<<<<< ") || line == "<<<<<<<" {
            open = true;
        } else if open && (line.starts_with(">>>>>>> ") || line == ">>>>>>>") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_v2() {
        let raw = b"# branch.oid 1234567890\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aaa bbb src/main.rs\0\
1 A. N... 000000 100644 100644 000 ccc new file.txt\0\
2 R. N... 100644 100644 100644 ddd eee R100 b.txt\0a.txt\0\
u UU N... 100644 100644 100644 100644 h1 h2 h3 conflict.rs\0\
? untracked dir/x.md\0";
        let (head, files) = status(raw);
        assert_eq!(head.branch.as_deref(), Some("main"));
        assert_eq!(head.upstream.as_deref(), Some("origin/main"));
        assert_eq!((head.ahead, head.behind), (2, 1));
        assert_eq!(files.len(), 5);
        assert!(files[0].unstaged() && !files[0].staged());
        assert_eq!(files[1].path, "new file.txt");
        assert!(files[1].staged());
        assert_eq!(files[2].path, "b.txt");
        assert_eq!(files[2].orig.as_deref(), Some("a.txt"));
        assert_eq!(files[3].kind, Kind::Conflict);
        assert_eq!(files[3].conflict_label(), "both modified");
        assert_eq!(files[4].path, "untracked dir/x.md");
        assert_eq!(files[4].unstaged_code(), '?');
    }

    #[test]
    fn parses_unborn_and_detached_heads() {
        let (head, _) = status(b"# branch.oid (initial)\0# branch.head main\0");
        assert!(head.unborn());
        let (head, _) = status(b"# branch.oid abc\0# branch.head (detached)\0");
        assert_eq!(head.branch, None);
    }

    #[test]
    fn parses_log_records() {
        let raw = "abc\0ab\0p1 p2\0Ann\0a@x\x002026-01-02 10:00\x002 days ago\0HEAD -> main, tag: v1\0Merge things\x1e\n\
def\0de\0\0Bob\0b@x\x002026-01-01 09:00\x003 days ago\0\0Initial commit\x1e\n";
        let commits = log(raw);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].parents, vec!["p1", "p2"]);
        assert_eq!(commits[0].refs, vec!["HEAD -> main", "tag: v1"]);
        assert!(commits[1].parents.is_empty() && commits[1].refs.is_empty());
        assert_eq!(commits[1].subject, "Initial commit");
    }

    #[test]
    fn parses_refs_and_tags() {
        let raw = "refs/heads/main\0refs/remotes/origin/main\0origin/main\0ahead 1\0*\0abc\0Subject\n\
refs/remotes/origin/HEAD\0\0\0\0 \0abc\0Subject\n\
refs/remotes/origin/feature/x\0\0\0\0 \0def\0Other\n";
        let b = branches(raw);
        assert_eq!(b.len(), 2);
        assert!(b[0].head && !b[0].remote);
        assert_eq!(b[0].name, "main");
        assert_eq!(b[1].split_remote(), Some(("origin", "feature/x")));
        let t = tags("v1.0\0abc\0tag\0Release\nv0.9\0def\0commit\0Old\n");
        assert!(t[0].annotated && !t[1].annotated);
    }

    #[test]
    fn parses_name_status() {
        let files = name_status(b"M\0src/a.rs\0R087\0old.rs\0new.rs\0A\0b c.txt\0");
        assert_eq!(files.len(), 3);
        assert_eq!(files[1].orig.as_deref(), Some("old.rs"));
        assert_eq!(files[1].path, "new.rs");
        assert_eq!(files[2].path, "b c.txt");
    }

    #[test]
    fn names_and_markers() {
        assert_eq!(repo_name_from_url("https://github.com/signalwerk/miniGit.git"), "miniGit");
        assert_eq!(repo_name_from_url("git@github.com:me/tool.git/"), "tool");
        assert_eq!(repo_name_from_url("/local/path/repo"), "repo");
        assert!(has_conflict_markers("a\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> b\n"));
        assert!(!has_conflict_markers("<<<<<<< only an opener\n"));
        let remotes = remotes("origin\thttps://x (fetch)\norigin\thttps://x (push)\nup\t../my (fetch) repo (fetch)\n");
        assert_eq!(remotes.len(), 2);
        assert_eq!(remotes[1].url, "../my (fetch) repo");
    }
}
