//! Shared defaults and session membership; each native window keeps its own eframe profile.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app::{Selection, Settings, View};
use crate::ui::{DiffSettings, files::FileListSettings};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Repository {
    pub root: PathBuf,
    pub subject: String,
    pub description: String,
    pub amend: bool,
    pub view: View,
    pub history_ref: Option<String>,
    pub history_filter: String,
    pub selected_commit: Option<String>,
    pub selection: Option<Selection>,
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Window {
    pub repository: Option<Repository>,
    pub files: FileListSettings,
    pub diff: DiffSettings,
    pub history_all: bool,
    pub log_open: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Entry {
    id: String,
    window: Window,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Data {
    files: Option<FileListSettings>,
    windows: Vec<Entry>,
    quitting: bool,
}

#[derive(Clone)]
struct Store {
    profile: PathBuf,
}

impl Store {
    fn path(&self) -> PathBuf { self.profile.with_extension("session.ron") }
    fn directory(&self) -> PathBuf { self.profile.with_extension("windows") }
    fn lease(&self, id: &str) -> io::Result<File> {
        fs::create_dir_all(self.directory())?;
        OpenOptions::new().create(true).truncate(false).write(true).open(self.directory().join(format!("{id}.lock")))
    }
    fn alive(&self, id: &str) -> io::Result<bool> {
        match self.lease(id)?.try_lock() {
            Ok(()) => Ok(false),
            Err(std::fs::TryLockError::WouldBlock) => Ok(true),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
    fn edit<T>(&self, edit: impl FnOnce(&mut Data) -> io::Result<T>) -> io::Result<T> {
        if let Some(parent) = self.profile.parent() { fs::create_dir_all(parent)?; }
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(self.profile.with_extension("session.lock"))?;
        lock.lock()?;
        let mut data = match fs::read_to_string(self.path()) {
            Ok(text) => ron::from_str(&text).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e),
        };
        let result = edit(&mut data)?;
        write_ron(&self.path(), &data)?;
        Ok(result)
    }
}

fn write_ron(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    let text = ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default()).map_err(io::Error::other)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, text)?;
    fs::rename(temp, path)
}

fn profile_values(path: &Path) -> io::Result<HashMap<String, String>> {
    match fs::read_to_string(path) {
        Ok(text) => ron::from_str(&text).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e),
    }
}

pub struct Session {
    store: Store,
    id: String,
    // Lifetime lock distinguishes running windows from a previous launch without PID reuse races.
    _lease: File,
    pub settings: Settings,
    pub window: Window,
    pub restored: bool,
    pub children: Vec<String>,
}

impl Session {
    pub fn start(restore: Option<&str>, explicit: bool) -> io::Result<Self> {
        let profile = std::env::var_os("MINIGIT_STORAGE_PATH").map(PathBuf::from)
            .or_else(|| eframe::storage_dir("minigit").map(|p| p.join("app.ron")))
            .ok_or_else(|| io::Error::other("No preferences directory"))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match Self::at(profile.clone(), restore, explicit) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => {
                    // Leave the shared lock free while the previous session saves and exits.
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                result => return result,
            }
        }
    }

    fn at(profile: PathBuf, restore: Option<&str>, explicit: bool) -> io::Result<Self> {
        let store = Store { profile };
        let previous_session = store.path().exists();
        let mut settings: Settings = profile_values(&store.profile)?.get(eframe::APP_KEY)
            .and_then(|text| ron::from_str(text).ok()).unwrap_or_default();
        let (id, window, restored, children, lease) = store.edit(|data| {
            let files = data.files.get_or_insert_with(|| settings.files.clone()).clone();
            settings.files = files.clone();
            if let Some(id) = restore {
                let entry = data.windows.iter().find(|e| e.id == id)
                    .ok_or_else(|| io::Error::other("Saved window is no longer in the session"))?;
                let lease = store.lease(id)?;
                lease.try_lock().map_err(io::Error::other)?;
                return Ok((id.to_owned(), entry.window.clone(), true, Vec::new(), lease));
            }
            let alive = data.windows.iter().map(|e| store.alive(&e.id)).collect::<io::Result<Vec<_>>>()?.into_iter().any(|a| a);
            if alive && data.quitting {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "The previous session is still quitting"));
            }
            if !alive {
                data.quitting = false;
                if !explicit && settings.reopen_last && !data.windows.is_empty() {
                    let first = &data.windows[0];
                    let lease = store.lease(&first.id)?;
                    lease.lock()?;
                    return Ok((first.id.clone(), first.window.clone(), true,
                        data.windows.iter().skip(1).map(|e| e.id.clone()).collect(), lease));
                }
                data.windows.clear();
            }
            let id = format!("{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos());
            let window = Window { files, diff: settings.diff.clone(), history_all: settings.history_all, log_open: settings.log_open, ..Default::default() };
            let lease = store.lease(&id)?;
            lease.lock()?;
            data.windows.push(Entry { id: id.clone(), window: window.clone() });
            Ok((id, window, previous_session && !alive && !explicit, Vec::new(), lease))
        })?;
        Ok(Self { store, id, _lease: lease, settings, window, restored, children })
    }

    pub fn sibling(&self, restore: Option<&str>) -> io::Result<Self> {
        Self::at(self.store.profile.clone(), restore, true)
    }

    pub fn viewport_id(&self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(&self.id)
    }

    pub fn native_profile(&self) -> PathBuf { self.store.directory().join(format!("{}.ron", self.id)) }

    pub fn native_values(&self) -> io::Result<HashMap<String, String>> {
        profile_values(&self.native_profile())
    }

    pub fn save_native_values(&self, values: &HashMap<String, String>) -> io::Result<()> {
        write_ron(&self.native_profile(), values)
    }

    /// Merge only checkboxes actually changed here; other windows retain their local values.
    pub fn defaults_changed(&self, before: &FileListSettings, after: &FileListSettings) -> io::Result<()> {
        self.store.edit(|data| {
            let defaults = data.files.get_or_insert_with(|| before.clone());
            if before.tree != after.tree { defaults.tree = after.tree; }
            if before.show_unchanged != after.show_unchanged { defaults.show_unchanged = after.show_unchanged; }
            Ok(())
        })
    }

    pub fn checkpoint(&mut self, window: Window) -> io::Result<()> {
        if self.window == window { return Ok(()); }
        self.store.edit(|data| {
            if let Some(entry) = data.windows.iter_mut().find(|e| e.id == self.id) { entry.window = window.clone(); }
            Ok(())
        })?;
        self.window = window;
        Ok(())
    }

    pub fn quitting(&self) -> io::Result<bool> {
        let text = fs::read_to_string(self.store.path())?;
        Ok(ron::from_str::<Data>(&text).map_err(io::Error::other)?.quitting)
    }

    pub fn quit(&self) -> io::Result<()> {
        self.store.edit(|data| { data.quitting = true; Ok(()) })
    }

    pub fn finish(&self) -> io::Result<()> {
        self.store.edit(|data| {
            if !data.quitting { data.windows.retain(|e| e.id != self.id); }
            Ok(())
        })
    }

    /// Keep the legacy shared preferences file for app-wide settings, never write a stale file-view default.
    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        self.store.edit(|data| {
            let mut settings = settings.clone();
            settings.files = data.files.clone().unwrap_or_default();
            let mut values = profile_values(&self.store.profile)?;
            values.insert(eframe::APP_KEY.into(), ron::to_string(&settings).map_err(io::Error::other)?);
            write_ron(&self.store.profile, &values)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("minigit-session-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("app.ron")
    }

    #[test]
    fn defaults_follow_the_last_changed_checkbox_without_changing_existing_windows() {
        let path = profile("defaults");
        let a = Session::at(path.clone(), None, true).unwrap();
        let b = Session::at(path.clone(), None, true).unwrap();
        let old = a.window.files.clone();
        let tree = FileListSettings { tree: true, ..old.clone() };
        a.defaults_changed(&old, &tree).unwrap();
        let c = Session::at(path.clone(), None, true).unwrap();
        assert_eq!(c.window.files, tree);
        assert_eq!(b.window.files, old);
        // B changes only Show unchanged; its stale Tree value must not become the default.
        b.defaults_changed(&old, &FileListSettings { show_unchanged: true, ..old.clone() }).unwrap();
        // An older window saving later must not reset either checkbox.
        a.save_settings(&a.settings).unwrap();
        let d = Session::at(path.clone(), None, true).unwrap();
        assert_eq!(d.window.files, FileListSettings { tree: true, show_unchanged: true });
        d.defaults_changed(&d.window.files, &FileListSettings { tree: false, show_unchanged: true }).unwrap();
        b.save_settings(&b.settings).unwrap();
        drop((a, b, c, d));
        // Explicit new launch uses defaults even without any previous processes alive.
        let e = Session::at(path.clone(), None, true).unwrap();
        assert_eq!(e.window.files, FileListSettings { tree: false, show_unchanged: true });
        drop(e);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    fn draft(path: &str, subject: &str) -> Repository {
        Repository {
            root: path.into(), subject: subject.into(), description: "Paragraph one.\n\n    Paragraph two.\n".into(),
            amend: true, view: View::History, history_ref: Some("refs/tags/releases/v1".into()),
            history_filter: "filter".into(), selected_commit: Some("abc123".into()),
            selection: Some(Selection::Staged("src/main.rs".into())),
        }
    }

    #[test]
    fn quitting_restores_all_windows_with_independent_drafts_and_native_profiles() {
        let path = profile("restore");
        let mut a = Session::at(path.clone(), None, true).unwrap();
        let mut b = Session::at(path.clone(), None, true).unwrap();
        let c = Session::at(path.clone(), None, true).unwrap(); // Overview window.
        let mut wa = a.window.clone();
        wa.repository = Some(draft("/same/repo", "Draft A"));
        wa.files.tree = true;
        wa.log_open = true;
        wa.diff.font_size = 15.0;
        a.checkpoint(wa.clone()).unwrap();
        let mut wb = b.window.clone();
        wb.repository = Some(draft("/same/repo", "Draft B"));
        wb.files.show_unchanged = true;
        b.checkpoint(wb.clone()).unwrap();
        let profiles = [a.native_profile(), b.native_profile(), c.native_profile()];
        a.quit().unwrap();
        assert!(b.quitting().unwrap());
        // Relaunch waits for the old processes, rather than joining a session that is closing.
        assert_eq!(Session::at(path.clone(), None, false).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        // A late save in another window is included in the final session.
        wb.repository.as_mut().unwrap().description.push_str("Last edit.");
        b.checkpoint(wb.clone()).unwrap();
        for window in [&a, &b, &c] { window.finish().unwrap(); }
        drop((a, b, c));
        let first = Session::at(path.clone(), None, false).unwrap();
        assert!(first.restored);
        assert_eq!(first.window, wa);
        assert_eq!(first.native_profile(), profiles[0]);
        assert_eq!(first.children.len(), 2);
        assert!(!first.quitting().unwrap());
        let second = Session::at(path.clone(), Some(&first.children[0]), false).unwrap();
        let third = Session::at(path.clone(), Some(&first.children[1]), false).unwrap();
        assert_eq!(second.window, wb);
        assert_eq!(second.native_profile(), profiles[1]);
        assert!(third.window.repository.is_none());
        assert_eq!(third.native_profile(), profiles[2]);
        // A second normal launch while windows are alive must not replay the session.
        let extra = Session::at(path.clone(), None, true).unwrap();
        assert!(!extra.restored);
        assert!(extra.children.is_empty());
        assert_ne!(extra.native_profile(), first.native_profile());
        drop((first, second, third, extra));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn closed_windows_are_not_restored_and_restore_can_be_disabled() {
        let path = profile("close");
        let a = Session::at(path.clone(), None, true).unwrap();
        let b = Session::at(path.clone(), None, true).unwrap();
        b.finish().unwrap();
        drop(b);
        a.quit().unwrap();
        a.finish().unwrap();
        drop(a);
        let a = Session::at(path.clone(), None, false).unwrap();
        assert!(a.children.is_empty());
        let settings = Settings { reopen_last: false, ..Settings::default() };
        a.save_settings(&settings).unwrap();
        a.quit().unwrap();
        drop(a);
        let a = Session::at(path.clone(), None, false).unwrap();
        assert!(a.children.is_empty());
        assert!(a.window.repository.is_none());
        a.finish().unwrap();
        drop(a);
        let a = Session::at(path.clone(), None, false).unwrap();
        assert!(a.window.repository.is_none());
        drop(a);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn concurrent_window_edits_keep_both_defaults_and_every_draft() {
        let path = profile("concurrent");
        let anchor = Session::at(path.clone(), None, true).unwrap();
        let threads: Vec<_> = (0..6).map(|i| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut session = Session::at(path, None, true).unwrap();
                let mut window = session.window.clone();
                window.repository = Some(draft(&format!("/repo/{i}"), &format!("Subject {i}")));
                session.checkpoint(window).unwrap();
                // Leave the entry as an unexpected process exit would.
            })
        }).collect();
        for thread in threads { thread.join().unwrap(); }
        anchor.quit().unwrap();
        drop(anchor);
        let restored = Session::at(path.clone(), None, false).unwrap();
        assert_eq!(restored.children.len(), 6);
        drop(restored);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
