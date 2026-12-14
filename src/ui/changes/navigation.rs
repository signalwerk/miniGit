//! Finder-style selection for the visible rows in Changes. File paths survive
//! refreshes and row reordering. The diff previews one selected file at a time.

use std::collections::{BTreeSet, HashSet};

use egui::{Event, Id, Key, Modifiers, Ui, collapsing_header::CollapsingState};

use super::{FileStatus, Intent, Selection, staging_state};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum ListKey {
    File(String),
    Folder(String),
}

impl ListKey {
    fn path(&self) -> &str {
        match self {
            Self::File(path) | Self::Folder(path) => path,
        }
    }

    fn parent(&self) -> Option<Self> {
        self.path().rsplit_once('/').map(|(parent, _)| Self::Folder(parent.to_owned()))
    }
}

pub(super) struct ListRow {
    pub key: ListKey,
    pub rect: egui::Rect,
    pub indices: Vec<usize>,
    pub folder: Option<Id>,
}

#[derive(Clone, Default)]
pub(super) struct FileNavigation {
    pub selected: HashSet<ListKey>,
    pub focus: Option<ListKey>,
    pub anchor: Option<ListKey>,
    // Snapshot before a Command-Shift range. Rebuild from it on every step
    // so reversing the range never drops an unrelated selected row.
    additive_base: Option<HashSet<ListKey>>,
    preview: Option<ListKey>,
    reveal_focus: bool,
}

impl FileNavigation {
    pub fn sync_preview(&mut self, selection: Option<&Selection>) {
        let preview = selection.map(|s| ListKey::File(s.path().to_owned()));
        if preview != self.preview {
            if let Some(key) = &preview
                && !self.selected.contains(key)
            {
                self.select_only(key);
                self.reveal_focus = true;
            }
            self.preview = preview;
        }
    }

    fn select_only(&mut self, key: &ListKey) {
        self.selected.clear();
        self.selected.insert(key.clone());
        self.focus = Some(key.clone());
        self.anchor = Some(key.clone());
        self.additive_base = None;
    }

    fn toggle(&mut self, key: &ListKey) {
        if !self.selected.remove(key) {
            self.selected.insert(key.clone());
        }
        self.focus = Some(key.clone());
        self.anchor = Some(key.clone());
        self.additive_base = None;
    }

    fn target(&mut self, rows: &[ListRow], index: usize, modifiers: Modifiers, clicked: bool) {
        let key = &rows[index].key;
        if modifiers.shift {
            let anchor = self.anchor.get_or_insert_with(|| self.focus.clone().unwrap_or_else(|| key.clone()));
            let start = rows.iter().position(|row| &row.key == anchor).unwrap_or(index);
            if modifiers.command {
                let base = self.additive_base.get_or_insert_with(|| self.selected.clone());
                self.selected.clone_from(base);
            } else {
                self.additive_base = None;
                self.selected.clear();
            }
            self.selected.extend(rows[start.min(index)..=start.max(index)].iter().map(|r| r.key.clone()));
            self.focus = Some(key.clone());
        } else if !modifiers.command {
            self.select_only(key);
        } else if clicked {
            self.toggle(key);
        } else {
            self.additive_base = None;
            self.focus = Some(key.clone());
        }
    }

    fn clear(&mut self) {
        self.selected.clear();
        self.focus = None;
        self.anchor = None;
        self.additive_base = None;
    }

    fn staging_action(&self, rows: &[ListRow], files: &[FileStatus]) -> Option<Intent> {
        // A selected folder and its selected descendants may cover the same files.
        let indices: BTreeSet<_> = rows
            .iter()
            .filter(|row| self.selected.contains(&row.key))
            .flat_map(|row| row.indices.iter().copied())
            .collect();
        let group: Vec<_> = indices.into_iter().map(|i| &files[i]).collect();
        staging_state(&group, false).2
    }

    fn reconcile(&mut self, ui: &Ui, rows: &mut Vec<ListRow>) {
        // A closing animation can still draw children. Exclude them immediately.
        let mut closed = HashSet::new();
        rows.retain(|row| {
            let path = row.key.path();
            if path.match_indices('/').any(|(i, _)| closed.contains(&path[..i])) {
                return false;
            }
            if let Some(id) = row.folder
                && !CollapsingState::load_with_default_open(ui.ctx(), id, true).is_open()
            {
                closed.insert(path.to_owned());
            }
            true
        });
        let visible: HashSet<_> = rows.iter().map(|row| &row.key).collect();
        self.selected.retain(|k| visible.contains(k));
        if let Some(base) = &mut self.additive_base {
            base.retain(|k| visible.contains(k));
        }
        for cursor in [&mut self.focus, &mut self.anchor] {
            while let Some(key) = cursor.as_ref()
                && !visible.contains(key)
            {
                *cursor = key.parent();
            }
        }
    }

    // A Command-only move leaves the preview alone. If a selected file was
    // hidden or toggled off, prefer a remaining selected file over a blank pane.
    fn update_preview(&mut self, rows: &[ListRow], files: &[FileStatus], intents: &mut Vec<Intent>, follow: bool) {
        let selected_file = |key: &&ListKey| matches!(key, ListKey::File(_)) && self.selected.contains(*key);
        let next = self
            .focus
            .as_ref()
            .filter(|_| follow)
            .filter(selected_file)
            .or_else(|| self.preview.as_ref().filter(selected_file))
            .or_else(|| rows.iter().map(|r| &r.key).find(selected_file));
        if self.preview.as_ref() == next {
            return;
        }
        self.preview = next.cloned();
        if intents.iter().any(|i| matches!(i, Intent::Select(_))) {
            return;
        }
        if let Some(key) = &self.preview {
            if let Some(row) = rows.iter().find(|r| r.key == *key) {
                intents.push(Intent::Select(Selection::for_file(&files[row.indices[0]])));
            }
        } else {
            intents.push(Intent::ClearFileSelection);
        }
    }

    pub fn interact(
        &mut self,
        ui: &mut Ui,
        id: Id,
        rows: &mut Vec<ListRow>,
        files: &[FileStatus],
        intents: &mut Vec<Intent>,
        implicit_focus: bool,
    ) {
        let old_focus = self.focus.clone();
        self.reconcile(ui, rows);
        // Releasing Shift ends a range gesture. A later Command-Shift gesture
        // adds to the completed range rather than resizing it.
        if self.additive_base.is_some()
            && ui.input(|i| {
                !i.modifiers.shift
                    && !i.events.iter().any(
                        |e| matches!(e, Event::Key { modifiers, .. } | Event::PointerButton { modifiers, .. } if modifiers.shift),
                    )
            })
        {
            self.additive_base = None;
        }
        let mut follow = false;
        if let Some((pos, modifiers)) = click(ui) {
            focus_list(ui, id);
            if let Some(index) = rows.iter().position(|r| r.rect.contains(pos)) {
                if modifiers.shift || modifiers.command {
                    // A range or toggle gesture on a badge or checkbox only selects.
                    intents.clear();
                }
                self.target(rows, index, modifiers, true);
                follow = true;
            } else if !rows.iter().any(|r| r.folder.is_some() && r.rect.y_range().contains(pos.y)) {
                self.clear();
            }
            ui.request_repaint();
        }

        let active = ui.memory(|m| m.has_focus(id) || (implicit_focus && m.focused().is_none()));
        if active && !ui.ctx().text_edit_focused() {
            for (key, modifiers, repeat) in keys(ui) {
                focus_list(ui, id);
                let current = rows.iter().position(|row| Some(&row.key) == self.focus.as_ref());
                match key {
                    Key::Escape => self.clear(),
                    Key::A => {
                        self.selected = rows.iter().map(|row| row.key.clone()).collect();
                        self.additive_base = None;
                    }
                    Key::Space if modifiers.command && !repeat => {
                        if let Some(index) = current {
                            self.toggle(&rows[index].key);
                            follow = true;
                        }
                    }
                    Key::Space if !repeat => {
                        if let Some(action) = self.staging_action(rows, files) {
                            intents.push(action);
                        }
                    }
                    Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => {
                        if let Some(index) = navigate(ui, rows, files, current, key, modifiers.alt) {
                            self.target(rows, index, modifiers, false);
                            follow = modifiers.shift || !modifiers.command;
                        } else if key == Key::ArrowLeft {
                            self.reconcile(ui, rows);
                        }
                    }
                    _ => {}
                }
                ui.request_repaint();
            }
        }
        if (std::mem::take(&mut self.reveal_focus) || follow || self.focus != old_focus)
            && let Some(row) = rows.iter().find(|r| Some(&r.key) == self.focus.as_ref())
        {
            ui.scroll_to_rect(row.rect, None);
        }
        self.update_preview(rows, files, intents, follow);
    }
}

fn click(ui: &Ui) -> Option<(egui::Pos2, Modifiers)> {
    ui.input(|i| {
        if !i.pointer.primary_clicked() {
            return None;
        }
        i.events.iter().rev().find_map(|event| match event {
            Event::PointerButton { button: egui::PointerButton::Primary, pos, pressed: false, modifiers }
                if ui.clip_rect().contains(*pos) && ui.max_rect().x_range().contains(pos.x) =>
            {
                Some((*pos, *modifiers))
            }
            _ => None,
        })
    })
}

fn keys(ui: &Ui) -> Vec<(Key, Modifiers, bool)> {
    use crate::shortcuts::{self, Command};
    shortcuts::take(ui.ctx(), |cmd, _| matches!(cmd, Command::Row(..) | Command::Clear))
        .into_iter()
        .map(|(cmd, repeat)| match cmd {
            Command::Row(key, mods) => (key, mods, repeat),
            Command::Clear => (Key::Escape, Modifiers::NONE, repeat),
            _ => unreachable!(),
        })
        .collect()
}

pub(super) fn focus_list(ui: &mut Ui, id: Id) {
    ui.memory_mut(|m| {
        if !m.has_focus(id) {
            m.request_focus(id);
        }
        m.move_focus(egui::FocusDirection::None);
        m.set_focus_lock_filter(
            id,
            egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() },
        );
    });
}

fn navigate(ui: &Ui, rows: &[ListRow], files: &[FileStatus], current: Option<usize>, key: Key, option: bool) -> Option<usize> {
    let last = rows.len().checked_sub(1)?;
    match key {
        Key::ArrowUp | Key::ArrowDown => {
            let down = key == Key::ArrowDown;
            let next = match current {
                _ if option => {
                    if down {
                        last
                    } else {
                        0
                    }
                }
                None => {
                    if down {
                        0
                    } else {
                        last
                    }
                }
                Some(i) if down => (i + 1).min(last),
                Some(i) => i.saturating_sub(1),
            };
            (Some(next) != current).then_some(next)
        }
        Key::ArrowLeft | Key::ArrowRight => {
            let i = current?;
            let row = &rows[i];
            let right = key == Key::ArrowRight;
            if let Some(id) = row.folder
                && (option || CollapsingState::load_with_default_open(ui.ctx(), id, true).is_open() != right)
            {
                let set_open = |id| {
                    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, true);
                    state.set_open(right);
                    state.store(ui.ctx());
                };
                set_open(id);
                if option {
                    let root = ui.make_persistent_id("working-files");
                    let mut seen = HashSet::new();
                    for &index in &row.indices {
                        let path = &files[index].path;
                        for (end, _) in path.match_indices('/') {
                            let folder = &path[..end];
                            if end > row.key.path().len() && seen.insert(folder) {
                                set_open(root.with(folder));
                            }
                        }
                    }
                }
                return None;
            }
            if option {
                return None;
            }
            if right {
                rows.get(i + 1).filter(|next| next.key.parent().as_ref() == Some(&row.key)).map(|_| i + 1)
            } else {
                let parent = row.key.parent()?;
                rows.iter().position(|r| r.key == parent)
            }
        }
        _ => None,
    }
}
