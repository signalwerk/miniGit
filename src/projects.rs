//! Shared project preferences across windows and independent launches.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// Untitled entries keep the original path-only RON representation.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Project {
    Folder(String),
    Titled { path: String, title: String },
}

pub fn folder_name(path: &str) -> &str {
    Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path)
}

impl Project {
    pub fn path(&self) -> &str {
        match self {
            Self::Folder(path) | Self::Titled { path, .. } => path,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Folder(path) => folder_name(path),
            Self::Titled { title, .. } => title,
        }
    }
}

pub enum Change {
    Add(String),
    Remove(String),
    SetTitle { path: String, title: String },
}

impl Change {
    pub fn apply(self, projects: &mut Vec<Project>) {
        match self {
            Self::Add(path) => {
                let project = match projects.iter().position(|p| p.path() == path) {
                    Some(index) => projects.remove(index),
                    None => Project::Folder(path),
                };
                projects.insert(0, project);
            }
            Self::Remove(path) => projects.retain(|p| p.path() != path),
            Self::SetTitle { path, title } => {
                // A stale editor must never re-add a repository removed in another window.
                if let Some(project) = projects.iter_mut().find(|p| p.path() == path) {
                    let title = title.trim();
                    *project = if title.is_empty() || title == folder_name(&path) {
                        Project::Folder(path)
                    } else {
                        Project::Titled { path, title: title.to_owned() }
                    };
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Projects {
    path: PathBuf,
}

impl Projects {
    pub fn user_preferences() -> Option<Self> {
        let path = match std::env::var_os("MINIGIT_STORAGE_PATH") {
            Some(path) => PathBuf::from(path).with_extension("projects.ron"),
            None => eframe::storage_dir("minigit")?.join("projects.ron"),
        };
        Some(Self { path })
    }

    pub fn load(&self) -> io::Result<Vec<Project>> {
        let text = fs::read_to_string(&self.path)?;
        ron::from_str(&text).map_err(io::Error::other)
    }

    /// The lock covers reading and replacing the list, so two windows cannot lose edits.
    fn edit(&self, initial: &[Project], edit: impl FnOnce(&mut Vec<Project>)) -> io::Result<Vec<Project>> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(self.path.with_extension("lock"))?;
        lock.lock()?;
        let mut projects = match self.load() {
            Ok(projects) => projects,
            Err(e) if e.kind() == io::ErrorKind::NotFound => initial.to_vec(),
            Err(e) => return Err(e),
        };
        edit(&mut projects);
        let text = ron::ser::to_string_pretty(&projects, ron::ser::PrettyConfig::default()).map_err(io::Error::other)?;
        let temp = self.path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temp, text)?;
        fs::rename(temp, &self.path)?;
        Ok(projects)
    }

    pub fn migrate(&self, legacy: &[Project]) -> io::Result<Vec<Project>> {
        self.edit(legacy, |_| {})
    }

    pub fn update(&self, change: Change) -> io::Result<Vec<Project>> {
        self.edit(&[], |projects| change.apply(projects))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(projects: &[Project]) -> Vec<&str> {
        projects.iter().map(Project::path).collect()
    }

    #[test]
    fn titles_follow_paths_across_windows_and_reset_to_folder_names() {
        let dir = std::env::temp_dir().join(format!("minigit-project-titles-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let first = Projects { path: dir.join("projects.ron") };
        fs::write(&first.path, r#"["/one/app", "/two/app"]"#).unwrap();
        let second = first.clone();
        let edit = |title: &str| first.update(Change::SetTitle { path: "/two/app".into(), title: title.into() }).unwrap();
        assert_eq!(first.migrate(&[]).unwrap()[1].title(), "app");
        edit("  My app – Zürich  ");
        let loaded = second.load().unwrap();
        assert_eq!(paths(&loaded), ["/one/app", "/two/app"]);
        assert_eq!(loaded[0].title(), "app");
        assert_eq!(loaded[1].title(), "My app – Zürich");
        let reopened = second.update(Change::Add("/two/app".into())).unwrap();
        assert_eq!(reopened[0], loaded[1]);
        assert_eq!(edit("  ")[0], Project::Folder("/two/app".into()));
        second.update(Change::Remove("/two/app".into())).unwrap();
        assert_eq!(paths(&edit("Stale")), ["/one/app"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn simultaneous_window_additions_preserve_every_project() {
        let dir = std::env::temp_dir().join(format!("minigit-projects-concurrent-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("projects.ron");
        let threads: Vec<_> = (0..8).map(|i| {
            let path = path.clone();
            std::thread::spawn(move || Projects { path }.update(Change::Add(format!("/project/{i}"))).unwrap())
        }).collect();
        for thread in threads { thread.join().unwrap(); }
        let saved = Projects { path }.load().unwrap();
        let mut saved = paths(&saved);
        saved.sort();
        assert_eq!(saved, (0..8).map(|i| format!("/project/{i}")).collect::<Vec<_>>());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn windows_share_project_order_and_do_not_restore_removed_projects() {
        let dir = std::env::temp_dir().join(format!("minigit-projects-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let first = Projects { path: dir.join("projects.ron") };
        let second = Projects { path: dir.join("projects.ron") };
        let legacy = vec![Project::Folder("/old".into())];
        assert_eq!(first.migrate(&legacy).unwrap(), legacy);
        first.update(Change::Add("/one".into())).unwrap();
        assert_eq!(paths(&second.update(Change::Add("/two".into())).unwrap()), ["/two", "/one", "/old"]);
        assert_eq!(paths(&first.update(Change::Add("/one".into())).unwrap()), ["/one", "/two", "/old"]);
        second.update(Change::Remove("/old".into())).unwrap();
        assert_eq!(paths(&first.migrate(&legacy).unwrap()), ["/one", "/two"]);
        fs::remove_dir_all(dir).unwrap();
    }
}
