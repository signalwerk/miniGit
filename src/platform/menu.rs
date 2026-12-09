//! The AppKit menu bar. Menu items push [`Action`]s into the app's inbox.
use super::{Action, push_action};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{AnyThread, class, define_class, msg_send, sel};
use std::ffi::CString;

const COMMAND: usize = 1 << 20;
const SHIFT: usize = 1 << 17;
const OPTION: usize = 1 << 19;

/// Menu item tags map to actions by position (tag = index + 1).
const ACTIONS: &[Action] = &[
    Action::About,
    Action::Preferences,
    Action::CheckUpdates,
    Action::Quit,
    Action::NewWindow,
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

unsafe fn item(
    menu: &AnyObject,
    title: &str,
    key: &str,
    action: Option<Sel>,
    target: *const AnyObject,
    tag: isize,
    modifiers: usize,
) -> Retained<AnyObject> {
    unsafe {
        let allocated: *mut AnyObject = msg_send![class!(NSMenuItem), alloc];
        let initialized: *mut AnyObject = msg_send![allocated,
            initWithTitle: string(title), action: action, keyEquivalent: string(key)];
        let item = Retained::from_raw(initialized).expect("NSMenuItem initialization");
        let _: () = msg_send![&*item, setTarget: target];
        let _: () = msg_send![&*item, setTag: tag];
        let _: () = msg_send![&*item, setKeyEquivalentModifierMask: modifiers];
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

/// An entry: title, key equivalent, action, modifiers. `None` is a separator.
type Entry = Option<(&'static str, &'static str, Action, usize)>;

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
                    Some(("About MiniGit", "", Action::About, 0)),
                    None,
                    Some(("Preferences…", ",", Action::Preferences, COMMAND)),
                    Some(("Check for Updates…", "", Action::CheckUpdates, 0)),
                ],
            ),
            (
                "File",
                vec![
                    Some(("New Window", "n", Action::NewWindow, COMMAND)),
                    None,
                    Some(("Open Repository…", "o", Action::OpenRepo, COMMAND)),
                    Some(("Clone Repository…", "o", Action::CloneRepo, COMMAND | SHIFT)),
                    Some(("New Repository…", "n", Action::InitRepo, COMMAND | SHIFT)),
                    None,
                    Some(("Close Repository", "w", Action::CloseRepo, COMMAND)),
                ],
            ),
            (
                "View",
                vec![
                    Some(("Changes", "1", Action::ShowChanges, COMMAND)),
                    Some(("History", "2", Action::ShowHistory, COMMAND)),
                    None,
                    Some(("Show / Hide Log", "l", Action::ToggleLog, COMMAND)),
                    Some(("Refresh", "r", Action::Refresh, COMMAND)),
                ],
            ),
            (
                "Repository",
                vec![
                    Some(("Fetch", "f", Action::Fetch, COMMAND | SHIFT)),
                    Some(("Pull", "l", Action::Pull, COMMAND | SHIFT)),
                    Some(("Push", "p", Action::Push, COMMAND | SHIFT)),
                    None,
                    Some(("New Branch…", "b", Action::NewBranch, COMMAND | SHIFT)),
                    Some(("Merge…", "m", Action::Merge, COMMAND | SHIFT)),
                    Some(("New Tag…", "t", Action::NewTag, COMMAND | SHIFT)),
                    None,
                    Some(("Show in Finder", "r", Action::Reveal, COMMAND | SHIFT)),
                ],
            ),
            ("Window", vec![]),
            (
                "Help",
                vec![
                    Some(("Keyboard Shortcuts", "", Action::Shortcuts, 0)),
                    Some(("MiniGit Website", "", Action::Website, 0)),
                ],
            ),
        ];
        for (title, entries) in menus {
            let submenu = menu(title);
            let parent = item(&main, title, "", None, std::ptr::null(), 0, 0);
            let _: () = msg_send![&*parent, setSubmenu: &*submenu];
            for entry in entries {
                match entry {
                    None => separator(&submenu),
                    Some((label, key, action, modifiers)) => {
                        item(&submenu, label, key, Some(sel!(menuAction:)), target, tag(action), modifiers);
                    }
                }
            }
            if title == "MiniGit" {
                separator(&submenu);
                item(&submenu, "Hide MiniGit", "h", Some(sel!(hide:)), app, 0, COMMAND);
                item(&submenu, "Hide Others", "h", Some(sel!(hideOtherApplications:)), app, 0, COMMAND | OPTION);
                item(&submenu, "Show All", "", Some(sel!(unhideAllApplications:)), app, 0, 0);
                separator(&submenu);
                item(&submenu, "Quit MiniGit", "q", Some(sel!(menuAction:)), target, tag(Action::Quit), COMMAND);
            }
            if title == "Window" {
                item(&submenu, "Minimize", "m", Some(sel!(performMiniaturize:)), std::ptr::null(), 0, COMMAND);
                item(&submenu, "Zoom", "", Some(sel!(performZoom:)), std::ptr::null(), 0, 0);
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
