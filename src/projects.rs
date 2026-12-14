//! Shared project preferences across windows and independent launches.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::PathBuf;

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

    pub fn load(&self) -> io::Result<Vec<String>> {
        let text = fs::read_to_string(&self.path)?;
        ron::from_str(&text).map_err(io::Error::other)
    }

    /// The lock covers reading and replacing the list, so two windows cannot lose edits.
    fn edit(&self, initial: &[String], edit: impl FnOnce(&mut Vec<String>)) -> io::Result<Vec<String>> {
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

    pub fn migrate(&self, legacy: &[String]) -> io::Result<Vec<String>> {
        self.edit(legacy, |_| {})
    }

    pub fn add(&self, path: String) -> io::Result<Vec<String>> {
        self.edit(&[], |projects| {
            projects.retain(|p| p != &path);
            projects.insert(0, path);
        })
    }

    pub fn remove(&self, path: &str) -> io::Result<Vec<String>> {
        self.edit(&[], |projects| projects.retain(|p| p != path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_window_additions_preserve_every_project() {
        let dir = std::env::temp_dir().join(format!("minigit-projects-concurrent-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("projects.ron");
        let threads: Vec<_> = (0..8).map(|i| {
            let path = path.clone();
            std::thread::spawn(move || Projects { path }.add(format!("/project/{i}")).unwrap())
        }).collect();
        for thread in threads { thread.join().unwrap(); }
        let mut saved = Projects { path }.load().unwrap();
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
        let legacy = vec!["/old".into()];
        assert_eq!(first.migrate(&legacy).unwrap(), legacy);
        first.add("/one".into()).unwrap();
        assert_eq!(second.add("/two".into()).unwrap(), ["/two", "/one", "/old"]);
        assert_eq!(first.add("/one".into()).unwrap(), ["/one", "/two", "/old"]);
        second.remove("/old").unwrap();
        assert_eq!(first.migrate(&legacy).unwrap(), ["/one", "/two"]);
        fs::remove_dir_all(dir).unwrap();
    }
}
