//! The AppKit menu bar. Menu items push [`Action`]s into the app's inbox.
use super::{Action, push_action};
use crate::shortcuts::{Bindings, Command};
use egui::{Key, KeyboardShortcut};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{AnyThread, class, define_class, msg_send, sel};
use std::cell::RefCell;
use std::ffi::CString;

const COMMAND: usize = 1 << 20;
const SHIFT: usize = 1 << 17;
const OPTION: usize = 1 << 19;
const CONTROL: usize = 1 << 18;

struct MenuBinding {
    item: Retained<AnyObject>,
    action: Action,
    current: Option<KeyboardShortcut>,
}

thread_local! {
    static ITEMS: RefCell<Vec<MenuBinding>> = const { RefCell::new(Vec::new()) };
}

// Plain keys stay with egui so they never fire while typing in an editor.
fn equivalent(shortcut: KeyboardShortcut) -> Option<(String, usize)> {
    let mods = shortcut.modifiers;
    if !mods.command && !mods.ctrl {
        return None;
    }
    let mut mask = 0;
    if mods.command {
        mask |= COMMAND;
    }
    if mods.shift {
        mask |= SHIFT;
    }
    if mods.alt {
        mask |= OPTION;
    }
    if mods.ctrl {
        mask |= CONTROL;
    }
    let key = match shortcut.logical_key {
        Key::Enter => "\r",
        Key::Space => " ",
        Key::Escape => "\x1b",
        Key::Tab => "\t",
        Key::Backspace => "\x08",
        Key::Insert => "\u{f727}",
        Key::Delete => "\u{f728}",
        Key::Home => "\u{f729}",
        Key::End => "\u{f72b}",
        Key::PageUp => "\u{f72c}",
        Key::PageDown => "\u{f72d}",
        Key::Minus => "-",
        Key::ArrowUp => "\u{f700}",
        Key::ArrowDown => "\u{f701}",
        Key::ArrowLeft => "\u{f702}",
        Key::ArrowRight => "\u{f703}",
        key if key.name().starts_with('F') && key != Key::F => {
            let n = key.name().strip_prefix('F')?.parse::<u32>().ok()?;
            return Some((char::from_u32(0xf703 + n)?.to_string(), mask));
        }
        key => key.symbol_or_name(),
    };
    (key.chars().count() == 1).then(|| (key.to_lowercase(), mask))
}

#[cfg(test)]
#[test]
fn native_equivalents_follow_custom_modifiers_and_leave_plain_keys_to_egui() {
    use egui::Modifiers;
    let key = |k, m| equivalent(KeyboardShortcut::new(m, k));
    assert_eq!(key(Key::Num1, Modifiers::COMMAND), Some(("1".into(), COMMAND)));
    assert_eq!(key(Key::D, Modifiers::COMMAND | Modifiers::ALT), Some(("d".into(), COMMAND | OPTION)));
    assert_eq!(key(Key::D, Modifiers::NONE), None);
}

/// AppKit handles equivalents before winit sees a key. Temporarily remove
/// them while recording so even shortcuts like Command-Q can be captured.
pub fn sync(bindings: &Bindings, recording: bool) {
    ITEMS.with_borrow_mut(|items| {
        for entry in items {
            let next = if recording { None } else { bindings.get(Command::Menu(entry.action)) };
            if next != entry.current {
                let (key, mask) = next.and_then(equivalent).unwrap_or_default();
                unsafe {
                    let _: () = msg_send![&*entry.item, setKeyEquivalent: string(&key)];
                    let _: () = msg_send![&*entry.item, setKeyEquivalentModifierMask: mask];
                }
                entry.current = next;
            }
        }
    });
}

pub fn window_action(action: Action) {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        match action {
            Action::Hide => {
                let _: () = msg_send![app, hide: app];
            }
            Action::HideOthers => {
                let _: () = msg_send![app, hideOtherApplications: app];
            }
            Action::Minimize => {
                let window: *mut AnyObject = msg_send![app, keyWindow];
                if !window.is_null() {
                    let _: () = msg_send![window, performMiniaturize: app];
                }
            }
            _ => {}
        }
    }
}

/// Menu item tags map to actions by position (tag = index + 1).
const ACTIONS: &[Action] = &[
    Action::Hide,
    Action::HideOthers,
    Action::Minimize,
    Action::About,
    Action::Preferences,
    Action::CheckUpdates,
    Action::Quit,
    Action::NewWindow,
    Action::CloseWindow,
    Action::OpenRepo,
    Action::CloneRepo,
    Action::InitRepo,
    Action::CloseRepo,
    Action::Refresh,
    Action::ShowChanges,
    Action::ShowHistory,
    Action::ToggleLog,
    Action::Fetch,
    Action::Pull,
    Action::Push,
    Action::NewBranch,
    Action::Merge,
    Action::NewTag,
    Action::Reveal,
    Action::Shortcuts,
    Action::Website,
];

fn tag(action: Action) -> isize {
    ACTIONS.iter().position(|a| *a == action).map_or(0, |i| i as isize + 1)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MiniGitMenuHandler"]
    struct MenuHandler;
    impl MenuHandler {
        #[unsafe(method(menuAction:))]
        fn menu_action(&self, item: *mut AnyObject) {
            let tag: isize = unsafe { msg_send![item, tag] };
            if tag >= 1
                && let Some(action) = ACTIONS.get(tag as usize - 1)
            {
                push_action(*action);
            }
        }
    }
);

unsafe fn string(text: &str) -> *mut AnyObject {
    let text = CString::new(text).expect("menu title");
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

unsafe fn menu(title: &str) -> Retained<AnyObject> {
    unsafe {
        let allocated: *mut AnyObject = msg_send![class!(NSMenu), alloc];
        let initialized: *mut AnyObject = msg_send![allocated, initWithTitle: string(title)];
        Retained::from_raw(initialized).expect("NSMenu initialization")
    }
}

unsafe fn item(menu: &AnyObject, title: &str, action: Option<Sel>, target: *const AnyObject, tag: isize) -> Retained<AnyObject> {
    unsafe {
        let allocated: *mut AnyObject = msg_send![class!(NSMenuItem), alloc];
        let initialized: *mut AnyObject = msg_send![allocated,
            initWithTitle: string(title), action: action, keyEquivalent: string("")];
        let item = Retained::from_raw(initialized).expect("NSMenuItem initialization");
        let _: () = msg_send![&*item, setTarget: target];
        let _: () = msg_send![&*item, setTag: tag];
        if tag > 0 {
            ITEMS.with_borrow_mut(|items| {
                items.push(MenuBinding { item: item.clone(), action: ACTIONS[tag as usize - 1], current: None })
            });
        }
        let _: () = msg_send![menu, addItem: &*item];
        item
    }
}

unsafe fn separator(menu: &AnyObject) {
    unsafe {
        let item: *mut AnyObject = msg_send![class!(NSMenuItem), separatorItem];
        let _: () = msg_send![menu, addItem: item];
    }
}

/// Menu title and action. `None` is a separator.
type Entry = Option<(&'static str, Action)>;

/// Call once on the main thread after winit has created its default menu.
pub fn install() {
    unsafe {
        let handler: Retained<MenuHandler> = msg_send![MenuHandler::alloc(), init];
        let target = (&*handler as *const MenuHandler).cast::<AnyObject>();
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let main = menu("MiniGit");
        let menus: [(&str, Vec<Entry>); 6] = [
            (
                "MiniGit",
                vec![
                    Some(("About MiniGit", Action::About)),
                    None,
                    Some(("Preferences…", Action::Preferences)),
                    Some(("Check for Updates…", Action::CheckUpdates)),
                ],
            ),
            (
                "File",
                vec![
                    Some(("New Window", Action::NewWindow)),
                    None,
                    Some(("Open Repository…", Action::OpenRepo)),
                    Some(("Clone Repository…", Action::CloneRepo)),
                    Some(("New Repository…", Action::InitRepo)),
                    None,
                    Some(("Close Repository", Action::CloseRepo)),
                    Some(("Close Window", Action::CloseWindow)),
                ],
            ),
            (
                "View",
                vec![
                    Some(("Changes", Action::ShowChanges)),
                    Some(("History", Action::ShowHistory)),
                    None,
                    Some(("Show / Hide Log", Action::ToggleLog)),
                    Some(("Refresh", Action::Refresh)),
                ],
            ),
            (
                "Repository",
                vec![
                    Some(("Fetch", Action::Fetch)),
                    Some(("Pull", Action::Pull)),
                    Some(("Push", Action::Push)),
                    None,
                    Some(("New Branch…", Action::NewBranch)),
                    Some(("Merge…", Action::Merge)),
                    Some(("New Tag…", Action::NewTag)),
                    None,
                    Some(("Show in Finder", Action::Reveal)),
                ],
            ),
            ("Window", vec![]),
            ("Help", vec![Some(("Keyboard Shortcuts", Action::Shortcuts)), Some(("MiniGit Website", Action::Website))]),
        ];
        for (title, entries) in menus {
            let submenu = menu(title);
            let parent = item(&main, title, None, std::ptr::null(), 0);
            let _: () = msg_send![&*parent, setSubmenu: &*submenu];
            for entry in entries {
                match entry {
                    None => separator(&submenu),
                    Some((label, action)) => {
                        item(&submenu, label, Some(sel!(menuAction:)), target, tag(action));
                    }
                }
            }
            if title == "MiniGit" {
                separator(&submenu);
                item(&submenu, "Hide MiniGit", Some(sel!(hide:)), app, tag(Action::Hide));
                item(&submenu, "Hide Others", Some(sel!(hideOtherApplications:)), app, tag(Action::HideOthers));
                item(&submenu, "Show All", Some(sel!(unhideAllApplications:)), app, 0);
                separator(&submenu);
                item(&submenu, "Quit MiniGit", Some(sel!(menuAction:)), target, tag(Action::Quit));
            }
            if title == "Window" {
                item(&submenu, "Minimize", Some(sel!(performMiniaturize:)), std::ptr::null(), tag(Action::Minimize));
                item(&submenu, "Zoom", Some(sel!(performZoom:)), std::ptr::null(), 0);
                let _: () = msg_send![app, setWindowsMenu: &*submenu];
            }
            if title == "Help" {
                let _: () = msg_send![app, setHelpMenu: &*submenu];
            }
        }
        let _: () = msg_send![app, setMainMenu: &*main];
        // NSMenuItem targets are weak; the process owns this one handler.
        std::mem::forget(handler);
    }
}
