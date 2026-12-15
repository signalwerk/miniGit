//! Shared shortcut definitions. Store only user overrides, including explicit
//! unbindings, so new commands get defaults when an older profile is loaded.
use std::collections::HashMap;
use std::sync::OnceLock;

use egui::{Context, Event, Key, KeyboardShortcut as Shortcut, Modifiers as Mods};
use serde::{Deserialize, Serialize};

use crate::platform::Action;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Command {
    Menu(Action),
    Commit,
    OpenSelected,
    /// The canonical movement and selection gesture, independent of the bound keys.
    Row(Key, Mods),
    Clear,
    StageLines,
    DiscardLines,
    Next,
    NextAlt,
    Previous,
    PreviousAlt,
    Layout,
    Collapse,
    Whitespace,
    Larger,
    LargerAlt,
    Smaller,
}

pub struct Definition {
    pub command: Command,
    pub group: &'static str,
    pub label: String,
    pub default: Option<Shortcut>,
}

pub fn definitions() -> &'static [Definition] {
    use Command::*;
    static DEFINITIONS: OnceLock<Vec<Definition>> = OnceLock::new();
    DEFINITIONS.get_or_init(|| {
        let mut defs = Vec::new();
        let cmd = Mods::COMMAND;
        let shift = Mods::SHIFT;
        let cs = cmd | shift;
        let plain = Mods::NONE;
        let bound = |mods, key| Some(Shortcut::new(mods, key));
        let mut add = |group, command, label: &str, default| {
            defs.push(Definition { group, command, label: label.into(), default });
        };
        for (action, name, mods, key) in [
            (Action::NewWindow, "New window", cmd, Key::N),
            (Action::OpenRepo, "Open repository", cmd, Key::O),
            (Action::CloneRepo, "Clone repository", cs, Key::O),
            (Action::InitRepo, "New repository", cs, Key::N),
            (Action::CloseWindow, "Close window", cmd, Key::W),
            (Action::Preferences, "Preferences", cmd, Key::Comma),
            (Action::Quit, "Quit MiniGit", cmd, Key::Q),
        ] {
            add("Application", Menu(action), name, bound(mods, key));
        }
        if cfg!(target_os = "macos") {
            add("Application", Menu(Action::Hide), "Hide MiniGit", bound(cmd, Key::H));
            add("Application", Menu(Action::HideOthers), "Hide others", bound(cmd | Mods::ALT, Key::H));
            add("Application", Menu(Action::Minimize), "Minimize window", bound(cmd, Key::M));
        }
        add("Repositories", OpenSelected, "Open selected repository", bound(plain, Key::Enter));
        add("Repositories", Menu(Action::CloseRepo), "Close repository", None);
        add("Repositories", Commit, "Commit", bound(cmd, Key::Enter));
        for (action, name, key) in [
            (Action::Fetch, "Fetch", Key::F),
            (Action::Pull, "Pull", Key::L),
            (Action::Push, "Push", Key::P),
            (Action::NewBranch, "New branch", Key::B),
            (Action::Merge, "Merge", Key::M),
            (Action::NewTag, "New tag", Key::T),
            (Action::Reveal, if cfg!(target_os = "macos") { "Show in Finder" } else { "Open folder" }, Key::R),
        ] {
            add("Repositories", Menu(action), name, bound(cs, key));
        }
        for (action, name, key) in [
            (Action::ShowChanges, "Changes", Key::Num1),
            (Action::ShowHistory, "History", Key::Num2),
            (Action::ToggleLog, "Show or hide log", Key::L),
            (Action::Refresh, "Refresh", Key::R),
        ] {
            add("View", Menu(action), name, bound(cmd, key));
        }
        add("Selection", Clear, "Clear file, line or text selection", bound(plain, Key::Escape));
        for (name, mods, key) in [
            ("Stage or unstage selection", plain, Key::Space),
            ("Toggle focused row", cmd, Key::Space),
            ("Select all visible rows", cmd, Key::A),
        ] {
            add("Selection", Row(key, mods), name, bound(mods, key));
        }
        for (group, mode) in [("File navigation", plain), ("Move focus only", cmd), ("Select range", shift), ("Add to selection", cs)]
        {
            for (name, key, option) in [
                ("Previous row", Key::ArrowUp, false),
                ("Next row", Key::ArrowDown, false),
                ("First row", Key::ArrowUp, true),
                ("Last row", Key::ArrowDown, true),
                ("Collapse or go to parent", Key::ArrowLeft, false),
                ("Expand or go to first child", Key::ArrowRight, false),
            ] {
                let mods = if option { mode | Mods::ALT } else { mode };
                add(group, Row(key, mods), name, bound(mods, key));
            }
            if mode == plain {
                for (key, name) in [(Key::ArrowLeft, "Collapse recursively"), (Key::ArrowRight, "Expand recursively")] {
                    add(group, Row(key, Mods::ALT), name, bound(Mods::ALT, key));
                }
            }
        }
        for (command, name, key) in [
            (Next, "Next change", Key::N),
            (NextAlt, "Next change (alternate)", Key::J),
            (Previous, "Previous change", Key::P),
            (PreviousAlt, "Previous change (alternate)", Key::K),
            (Layout, "Switch unified and split views", Key::U),
            (Collapse, "Collapse unchanged lines", Key::C),
            (Whitespace, "Ignore whitespace", Key::W),
            (Larger, "Increase font size", Key::Plus),
            (LargerAlt, "Increase font size (alternate)", Key::Equals),
            (Smaller, "Decrease font size", Key::Minus),
        ] {
            add("Diff", command, name, bound(plain, key));
        }
        for (command, name) in [(StageLines, "Stage selected lines"), (DiscardLines, "Discard selected lines")] {
            add("Diff", command, name, None);
        }
        for (action, name) in [
            (Action::Shortcuts, "Keyboard shortcuts"),
            (Action::About, "About MiniGit"),
            (Action::CheckUpdates, "Check for updates"),
            (Action::Website, "MiniGit website"),
        ] {
            add("Help", Menu(action), name, None);
        }
        defs
    })
}

pub fn chord(key: Key, mut mods: Mods) -> Shortcut {
    // egui sets both command and mac_cmd (or ctrl on Linux) for the platform modifier.
    mods.mac_cmd = false;
    if !cfg!(target_os = "macos") && mods.command {
        mods.ctrl = false;
    }
    if key == Key::Plus {
        mods.shift = false;
    }
    Shortcut::new(mods, key)
}

pub fn label(shortcut: Shortcut) -> String {
    let mods = shortcut.modifiers;
    let mut text = String::new();
    if mods.ctrl {
        text.push_str("Ctrl+");
    }
    if mods.alt {
        text.push_str(if cfg!(target_os = "macos") { "Option+" } else { "Alt+" });
    }
    if mods.command {
        text.push_str(crate::ui::cmd());
    }
    if mods.shift {
        text.push_str(crate::ui::shift());
    }
    text.push_str(match shortcut.logical_key {
        Key::ArrowLeft => "←",
        Key::ArrowRight => "→",
        Key::ArrowUp => "↑",
        Key::ArrowDown => "↓",
        Key::Escape => "Esc",
        Key::Enter => "Enter",
        Key::Minus => "−",
        key => key.symbol_or_name(),
    });
    text
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bindings(HashMap<Command, Option<Shortcut>>);

impl Bindings {
    pub fn get(&self, command: Command) -> Option<Shortcut> {
        if let Some(binding) = self.0.get(&command) {
            return *binding;
        }
        // An older profile may already use a new default (e.g. Cmd+W) for another action.
        let default = definitions().iter().find(|d| d.command == command)?.default?;
        (!self.0.values().any(|s| *s == Some(default))).then_some(default)
    }

    pub fn changed(&self, command: Command) -> bool {
        self.0.contains_key(&command)
    }

    pub fn assign(&mut self, command: Command, shortcut: Option<Shortcut>) -> Result<(), String> {
        if let Some(key) = shortcut
            && let Some(other) = definitions().iter().find(|d| d.command != command && self.get(d.command) == Some(key))
        {
            return Err(format!("{} is already assigned to {} → {}.", label(key), other.group, other.label));
        }
        if definitions().iter().any(|d| d.command == command && d.default == shortcut) {
            self.0.remove(&command);
        } else {
            self.0.insert(command, shortcut);
        }
        Ok(())
    }

    pub fn resolve(&self, key: Key, mods: Mods) -> Option<Command> {
        let shortcut = chord(key, mods);
        self.0.iter().find_map(|(&cmd, &s)| (s == Some(shortcut)).then_some(cmd)).or_else(|| {
            definitions().iter().find(|d| d.default == Some(shortcut) && !self.changed(d.command)).map(|d| d.command)
        })
    }

    // Windows share egui's context. Publish the focused profile per viewport for
    // views and hover hints without threading settings through every widget.
    pub fn publish(&self, ctx: &Context, blocked: bool) {
        let id = crate::ui::window_id(ctx, "bindings");
        ctx.data_mut(|data| data.insert_temp(id, (std::sync::Arc::new(self.clone()), blocked)));
    }

    pub fn tip(&self, command: Command, description: &str) -> String {
        match self.get(command) {
            Some(key) => format!("{description}  ({})", label(key)),
            None => description.to_owned(),
        }
    }
}

pub fn current(ctx: &Context) -> (std::sync::Arc<Bindings>, bool) {
    let id = crate::ui::window_id(ctx, "bindings");
    ctx.data(|data| data.get_temp(id)).unwrap_or_default()
}

pub fn take(ctx: &Context, mut accepts: impl FnMut(Command, Mods) -> bool) -> Vec<(Command, bool)> {
    let (bindings, blocked) = current(ctx);
    if blocked {
        return Vec::new();
    }
    let mut result = Vec::new();
    ctx.input_mut(|i| {
        i.events.retain(|event| {
            if let Event::Key { key, pressed: true, modifiers, repeat, .. } = event
                && let Some(command) = bindings.resolve(*key, *modifiers)
                && accepts(command, *modifiers)
            {
                result.push((command, *repeat));
                false
            } else {
                true
            }
        })
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_unique_and_exact_including_navigation_modifiers() {
        let bindings = Bindings::default();
        let mut commands = std::collections::HashSet::new();
        for def in definitions() {
            assert!(commands.insert(def.command));
            if let Some(s) = def.default {
                assert_eq!(bindings.resolve(s.logical_key, s.modifiers), Some(def.command), "{}", def.label);
            }
        }
        let mut mods = Mods::COMMAND;
        if cfg!(target_os = "macos") {
            mods.mac_cmd = true;
        } else {
            mods.ctrl = true;
        }
        assert_eq!(bindings.resolve(Key::W, mods), Some(Command::Menu(Action::CloseWindow)));
        assert_eq!(bindings.get(Command::Menu(Action::CloseRepo)), None);
        assert_eq!(bindings.resolve(Key::L, mods), Some(Command::Menu(Action::ToggleLog)));
        assert_eq!(bindings.resolve(Key::L, mods | Mods::SHIFT), Some(Command::Menu(Action::Pull)));
        assert_eq!(bindings.resolve(Key::L, mods | Mods::ALT), None);
        assert_eq!(
            bindings.resolve(Key::ArrowDown, mods | Mods::SHIFT | Mods::ALT),
            Some(Command::Row(Key::ArrowDown, Mods::COMMAND | Mods::SHIFT | Mods::ALT))
        );
    }

    #[test]
    fn existing_custom_binding_takes_priority_over_new_close_window_default() {
        let close = Command::Menu(Action::CloseWindow);
        let custom = Command::Menu(Action::Refresh);
        let key = chord(Key::W, Mods::COMMAND);
        let mut bindings = Bindings(HashMap::from([(custom, Some(key)), (Command::Menu(Action::CloseRepo), None)]));
        assert_eq!(bindings.get(close), None);
        assert_eq!(bindings.resolve(Key::W, Mods::COMMAND), Some(custom));
        bindings.assign(custom, None).unwrap();
        assert_eq!(bindings.get(close), Some(key));
        assert_eq!(bindings.resolve(Key::W, Mods::COMMAND), Some(close));
    }

    #[test]
    fn overrides_and_unbindings_round_trip_without_losing_alternates() {
        let mut settings = crate::app::Settings::default();
        let file = Command::Row(Key::ArrowUp, Mods::SHIFT);
        let shift_up = settings.bindings.get(file);
        let conflict = settings.bindings.assign(Command::Next, shift_up).unwrap_err();
        assert!(conflict.contains("Previous row"));
        settings.bindings.assign(file, None).unwrap();
        settings.bindings.assign(Command::Next, shift_up).unwrap();
        assert!(settings.bindings.assign(file, shift_up).is_err());
        let saved = ron::to_string(&settings).unwrap();
        let loaded = ron::from_str::<crate::app::Settings>(&saved).unwrap();
        let mut b = loaded.bindings;
        assert_eq!(b, settings.bindings);
        assert_eq!(b.resolve(Key::N, Mods::NONE), None);
        assert_eq!(b.resolve(Key::J, Mods::NONE), Some(Command::NextAlt));
        assert_eq!(b.resolve(Key::ArrowUp, Mods::SHIFT), Some(Command::Next));
        b.assign(Command::Next, Some(chord(Key::N, Mods::NONE))).unwrap();
        b.assign(file, shift_up).unwrap();
        assert_eq!(b, Bindings::default());
    }
}
