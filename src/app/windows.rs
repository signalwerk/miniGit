//! One eframe event loop owns all repository windows and the native menu.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Context, Ui, ViewportBuilder, ViewportCommand, ViewportId};

use super::{MiniGitApp, install_fonts};
use crate::platform::{self, Action};
use crate::session::Session;

/// Matches eframe's "window" profile so any surviving window can become the
/// root on the next launch, including windows saved by older releases.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Geometry {
    inner_position_pixels: Option<egui::Pos2>,
    outer_position_pixels: Option<egui::Pos2>,
    inner_size_points: Option<egui::Vec2>,
    fullscreen: bool,
    maximized: bool,
    scale: Option<f32>,
}

impl Geometry {
    fn capture(&mut self, ctx: &Context) {
        let scale = ctx.pixels_per_point();
        let size = ctx.viewport_rect().size();
        ctx.input(|input| {
            let info = input.viewport();
            if info.minimized == Some(true) || size.min_elem() <= 0.0 {
                return;
            }
            self.inner_size_points = Some(size);
            self.inner_position_pixels = info.inner_rect.map(|rect| rect.min * scale);
            self.outer_position_pixels = info.outer_rect.map(|rect| rect.min * scale);
            self.fullscreen = info.fullscreen.unwrap_or(false);
            self.maximized = info.maximized.unwrap_or(false);
            self.scale = Some(scale);
        });
    }

    fn builder(&self, ctx: &Context) -> ViewportBuilder {
        let mut builder = crate::window_builder();
        if let Some(pos) = self.outer_position_pixels {
            builder = builder.with_position(pos / self.scale.unwrap_or_else(|| ctx.pixels_per_point()));
        }
        if let Some(size) = self.inner_size_points {
            builder = builder
                .with_inner_size(size)
                .with_fullscreen(self.fullscreen)
                .with_maximized(self.maximized);
        }
        builder
    }
}

// Panel IDs were unscoped when each window had its own egui context. Keep the
// same on-disk layout for a window that may become the root on the next launch.
const PANELS: &[&str] = &[
    "saved-repositories",
    "sidebar",
    "files",
    "commit-box",
    "log",
    "commits",
    "commit-detail",
    "commit-files",
];

fn restore_layout(ctx: &Context, id: ViewportId, values: &HashMap<String, String>) {
    let Some(mut memory) = values.get("egui").and_then(|s| ron::from_str::<egui::Memory>(s).ok()) else {
        return;
    };
    ctx.data_mut(|data| {
        for &name in PANELS {
            if let Some(panel) = memory.data.get_persisted::<egui::PanelState>(egui::Id::new(name)) {
                data.insert_persisted(id.0.with(name), panel);
            }
        }
    });
}

fn saved_layout(ctx: &Context, id: ViewportId) -> Option<String> {
    let mut memory = egui::Memory::default();
    ctx.data_mut(|data| {
        for &name in PANELS {
            if let Some(panel) = data.get_persisted::<egui::PanelState>(id.0.with(name)) {
                memory.data.insert_persisted(egui::Id::new(name), panel);
            }
        }
    });
    ron::to_string(&memory).ok()
}

struct Window {
    app: MiniGitApp,
    geometry: Geometry,
    closed: bool,
}

impl Window {
    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if ctx.viewport_id() != ViewportId::ROOT && ctx.input(|i| i.viewport().close_requested()) {
            self.closed = true;
            ctx.request_repaint_of(ViewportId::ROOT);
            return;
        }
        self.geometry.capture(ctx);
        self.app.ui(ui);
    }

    fn save_settings(&mut self) {
        self.app.sync_projects();
        self.app.checkpoint_session();
        if let Some(session) = &self.app.session
            && let Err(error) = session.save_settings(&self.app.settings)
        {
            log::warn!("Could not save preferences: {error}");
        }
    }
}

struct View {
    id: ViewportId,
    builder: ViewportBuilder,
    window: Arc<Mutex<Window>>,
}

impl View {
    fn new(ctx: &Context, id: ViewportId, app: MiniGitApp, geometry: Geometry) -> Self {
        Self {
            id,
            builder: geometry.builder(ctx).with_title(app.window_title()),
            window: Arc::new(Mutex::new(Window {
                app,
                geometry,
                closed: false,
            })),
        }
    }
}

pub struct Windows {
    views: Vec<View>,
    active: ViewportId,
    session_poll: Instant,
    quitting: bool,
}

impl Windows {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        open: Option<PathBuf>,
        overview: bool,
        session: Option<Session>,
    ) -> Self {
        let ctx = &cc.egui_ctx;
        platform::set_context(ctx);
        #[cfg(target_os = "macos")]
        platform::menu::install();
        install_fonts(ctx);
        crate::theme::install(ctx);
        let fallback = cc
            .storage
            .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
            .unwrap_or_default();
        let mut app = MiniGitApp::new(
            ctx,
            open,
            overview,
            session,
            fallback,
            crate::projects::Projects::user_preferences(),
            crate::update::Updater::new(),
        );
        if app.settings.auto_update {
            app.updater.check(ctx);
        }
        #[cfg(target_os = "macos")]
        platform::menu::sync(&app.settings.bindings, false);
        app.settings.theme.apply(ctx);
        let children = app.session.as_ref().map(|s| s.children.clone()).unwrap_or_default();
        let mut windows = Self {
            views: vec![View::new(ctx, ViewportId::ROOT, app, Geometry::default())],
            active: ViewportId::ROOT,
            session_poll: Instant::now(),
            quitting: false,
        };
        for id in children {
            windows.add(ctx, Some(&id), None);
        }
        windows
    }

    fn active(&self) -> &View {
        self.views
            .iter()
            .find(|v| v.id == self.active)
            .unwrap_or(&self.views[0])
    }

    fn focus(&mut self, id: ViewportId) {
        if id != self.active {
            let settings = self.active().window.lock().unwrap().app.settings.clone();
            self.active = id;
            self.active().window.lock().unwrap().app.sync_preferences(&settings);
        }
    }

    fn add(&mut self, ctx: &Context, restore: Option<&str>, submodule: Option<PathBuf>) {
        let mut source = self.active().window.lock().unwrap();
        if restore.is_none() {
            source.save_settings();
            // eframe only creates viewports in a UI pass. Wake a minimized app.
            if ctx.input(|i| i.raw.viewports.values().all(|v| v.visible() == Some(false))) {
                ctx.send_viewport_cmd_to(self.active().id, ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd_to(self.active().id, ViewportCommand::Focus);
            }
        }
        let session = match source.app.session.as_ref().map(|s| s.sibling(restore)).transpose() {
            Ok(session) => session,
            Err(error) => {
                source.app.notify_error(&format!("Could not open a window: {error}"));
                ctx.request_repaint_of(self.active().id);
                return;
            }
        };
        let id = session
            .as_ref()
            .map(Session::viewport_id)
            .unwrap_or_else(|| ViewportId::from_hash_of(Instant::now()));
        let geometry = session
            .as_ref()
            .filter(|s| s.restored)
            .and_then(|s| s.native_values().ok())
            .and_then(|values| {
                restore_layout(ctx, id, &values);
                ron::from_str(values.get("window")?).ok()
            })
            .unwrap_or_default();
        let fallback = source.app.settings.clone();
        let projects = source.app.projects.clone();
        let updater = source.app.updater.clone();
        let offset = source
            .geometry
            .outer_position_pixels
            .zip(source.geometry.scale)
            .map(|(position, scale)| position / scale + egui::Vec2::splat(24.0));
        drop(source);
        let mut app = MiniGitApp::new(ctx, None, true, session, fallback, projects, updater);
        if let Some(path) = submodule {
            // Keep the child window's session without adding it to the saved repository list.
            app.repo = Some(super::Repo::new(path));
            app.refresh();
            app.checkpoint_session();
        }
        let mut view = View::new(ctx, id, app, geometry);
        if restore.is_some() {
            view.builder = view.builder.with_active(false);
        } else {
            if let Some(pos) = offset {
                view.builder = view.builder.with_position(pos);
            }
            self.active = id;
        }
        self.views.push(view);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn quit(&mut self, ctx: &Context) {
        let mut window = self.active().window.lock().unwrap();
        if let Some(session) = &window.app.session
            && let Err(e) = session.quit()
        {
            window.app.notify_error(&format!("Could not save session: {e}"));
            ctx.request_repaint_of(self.active().id);
            return;
        }
        drop(window);
        for view in &self.views {
            if let Some(bundle) = view.window.lock().unwrap().app.restart.take() {
                crate::update::relaunch(&bundle);
                break;
            }
        }
        self.quitting = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn actions(&mut self, ctx: &Context, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::NewWindow => self.add(ctx, None, None),
                Action::CloseWindow => ctx.send_viewport_cmd_to(self.active().id, ViewportCommand::Close),
                Action::Quit => return self.quit(ctx),
                Action::Reopen => {
                    ctx.send_viewport_cmd_to(self.active().id, ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd_to(self.active().id, ViewportCommand::Focus);
                }
                _ => {
                    let view = self.active();
                    view.window.lock().unwrap().app.action(action, ctx);
                    ctx.request_repaint_of(view.id);
                }
            }
        }
    }

    fn open_paths(&mut self, ctx: &Context) {
        let children: Vec<_> = self.views.iter().filter_map(|v| v.window.lock().unwrap().app.child_window.take()).collect();
        for path in children {
            if let Some(view) = self.views.iter().find(|v| {
                let w = v.window.lock().unwrap();
                !w.closed && w.app.repo.as_ref().is_some_and(|r| r.root == path)
            }) {
                ctx.send_viewport_cmd_to(view.id, ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd_to(view.id, ViewportCommand::Focus);
                continue;
            }
            self.add(ctx, None, Some(path));
        }
        for path in platform::take_opened() {
            let view = self.active();
            view.window.lock().unwrap().app.open(path);
            ctx.request_repaint_of(view.id);
        }
    }

    fn close_windows(&mut self, ctx: &Context) {
        let root_close = ctx.input(|i| i.viewport().close_requested());
        if root_close && self.views.len() == 1 && self.views[0].id == ViewportId::ROOT {
            return;
        }
        if root_close {
            // eframe exits on a root close. Keep its event loop while other windows live.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        let closing = |view: &View| (root_close && view.id == ViewportId::ROOT) || view.window.lock().unwrap().closed;
        if closing(self.active()) {
            if let Some(next) = self.views.iter().find(|v| !closing(v)) {
                self.focus(next.id);
            } else {
                self.active().window.lock().unwrap().save_settings();
            }
        }
        self.views.retain(|view| {
            if closing(view) {
                view.window.lock().unwrap().app.finish();
                false
            } else {
                true
            }
        });
        if self.views.is_empty() {
            self.quitting = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

impl eframe::App for Windows {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if self.quitting {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        if self.session_poll.elapsed() >= Duration::from_millis(250) {
            self.session_poll = Instant::now();
            let quitting = self
                .active()
                .window
                .lock()
                .unwrap()
                .app
                .session
                .as_ref()
                .is_some_and(|s| s.quitting().unwrap_or(false));
            if quitting {
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
        }
        if let Some(id) = ctx.input(|i| {
            self.views
                .iter()
                .find(|v| {
                    i.raw
                        .viewports
                        .get(&v.id)
                        .is_some_and(|info| info.focused == Some(true))
                })
                .map(|v| v.id)
        }) {
            self.focus(id);
        }
        for view in &self.views {
            let mut window = view.window.lock().unwrap();
            let app = &mut window.app;
            let mut repaint = app.worker.pending() > 0 || app.picker.is_some();
            for done in app.worker.poll() {
                app.handle_done(done);
                repaint = true;
            }
            app.poll_picker();
            if app.prompt.is_none()
                && let Some(prompt) = app.askpass.as_ref().and_then(crate::askpass::AskPass::next_prompt)
            {
                app.prompt = Some(super::PromptState {
                    prompt,
                    input: String::new(),
                    remember: false,
                });
                ctx.send_viewport_cmd_to(view.id, ViewportCommand::Focus);
                repaint = true;
            }
            if repaint {
                app.checkpoint_session();
                if view.id != ViewportId::ROOT {
                    ctx.request_repaint_of(view.id);
                }
            }
        }
        #[cfg(target_os = "macos")]
        self.active().window.lock().unwrap().app.sync_menu();
        self.actions(ctx, platform::take_actions());
        if !self.quitting {
            self.open_paths(ctx);
            self.close_windows(ctx);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        for view in &self.views {
            if view.id == ViewportId::ROOT {
                view.window.lock().unwrap().draw(ui);
            } else {
                // The callback lives in the shared context, which the window itself owns.
                let window = Arc::downgrade(&view.window);
                ctx.show_viewport_deferred(view.id, view.builder.clone(), move |ui, _| {
                    if let Some(window) = window.upgrade() {
                        window.lock().unwrap().draw(ui);
                    }
                });
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.views.is_empty() {
            return;
        }
        let mut active = self.active().window.lock().unwrap();
        active.save_settings();
        eframe::set_value(storage, eframe::APP_KEY, &active.app.settings);
        drop(active);
        for view in &self.views {
            let window = view.window.lock().unwrap();
            if window.geometry.inner_size_points.is_none() {
                continue;
            }
            let Ok(geometry) = ron::to_string(&window.geometry) else {
                continue;
            };
            if view.id == ViewportId::ROOT {
                storage.set_string("window", geometry);
            } else if let Some(session) = &window.app.session {
                let mut values = HashMap::from([("window".into(), geometry)]);
                if let Some(memory) = saved_layout(&window.app.ctx, view.id) {
                    values.insert("egui".into(), memory);
                }
                if let Err(error) = session.save_native_values(&values) {
                    log::warn!("Could not save window geometry: {error}");
                }
            }
        }
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(2)
    }

    fn on_exit(&mut self) {
        for view in &self.views {
            view.window.lock().unwrap().app.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview(ctx: &Context) -> Windows {
        let app = MiniGitApp::new(
            ctx,
            None,
            true,
            None,
            super::super::Settings {
                auto_update: false,
                tools_detected: true,
                ..Default::default()
            },
            None,
            crate::update::Updater::new(),
        );
        Windows {
            views: vec![View::new(ctx, ViewportId::ROOT, app, Geometry::default())],
            active: ViewportId::ROOT,
            session_poll: Instant::now(),
            quitting: false,
        }
    }

    #[test]
    fn opening_a_submodule_preserves_the_parent_and_reuses_the_child_window() {
        let ctx = Context::default();
        let mut windows = overview(&ctx);
        let root = std::env::temp_dir().join(format!("minigit-child-window-{}", std::process::id()));
        let child = root.join("child");
        {
            let mut parent = windows.active().window.lock().unwrap();
            crate::git::repo::init(&parent.app.git, &child).unwrap();
            let mut repo = super::super::Repo::new(root.clone());
            repo.commit_subject = "Parent draft".into();
            parent.app.repo = Some(repo);
            parent.app.child_window = Some(child.clone());
        }
        windows.open_paths(&ctx);
        assert_eq!(windows.views.len(), 2);
        let id = windows.active;
        {
            let mut window = windows.active().window.lock().unwrap();
            assert_eq!(window.app.repo.as_ref().unwrap().root, child);
            window.app.repo.as_mut().unwrap().commit_subject = "Child draft".into();
        }
        windows.focus(ViewportId::ROOT);
        windows.active().window.lock().unwrap().app.child_window = Some(child);
        let out = ctx.run_logic(&egui::RawInput::default(), |ctx| windows.open_paths(ctx));
        assert!(out.viewport_commands[&id].contains(&ViewportCommand::Focus));
        assert_eq!(windows.views.len(), 2);
        for (v, subject) in windows.views.iter().zip(["Parent draft", "Child draft"]) {
            let mut window = v.window.lock().unwrap();
            assert_eq!(window.app.repo.as_ref().unwrap().commit_subject, subject);
            if v.id == id { super::super::tests::finish_commit_jobs(&mut window.app, |_| true); }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn close_window_targets_only_the_focused_overview_or_repository() {
        let ctx = Context::default();
        let mut windows = overview(&ctx);
        windows.actions(&ctx, vec![Action::NewWindow]);
        let child = windows.active;
        let output = ctx.run_logic(&egui::RawInput::default(), |ctx| windows.actions(ctx, vec![Action::CloseWindow]));
        assert_eq!(output.viewport_commands[&child], [ViewportCommand::Close]);
        assert!(!output.viewport_commands.contains_key(&ViewportId::ROOT));

        windows.focus(ViewportId::ROOT);
        windows.active().window.lock().unwrap().app.repo = Some(super::super::Repo::new("/work/notes".into()));
        let output = ctx.run_logic(&egui::RawInput::default(), |ctx| windows.actions(ctx, vec![Action::CloseWindow]));
        assert_eq!(output.viewport_commands[&ViewportId::ROOT], [ViewportCommand::Close]);
        assert!(!output.viewport_commands.contains_key(&child));
        assert!(windows.active().window.lock().unwrap().app.repo.is_some());
        assert!(!windows.quitting);
        windows.actions(&ctx, vec![Action::CloseRepo]);
        assert!(windows.active().window.lock().unwrap().app.repo.is_none());
    }

    #[test]
    fn new_window_routes_actions_and_survives_closing_the_original() {
        let ctx = Context::default();
        let mut windows = overview(&ctx);
        windows.actions(&ctx, vec![Action::NewWindow, Action::ToggleLog]);
        assert_eq!(windows.views.len(), 2);
        let child = windows.active;
        assert_ne!(child, ViewportId::ROOT);
        assert!(!windows.views[0].window.lock().unwrap().app.settings.log_open);
        let active = windows.active().window.lock().unwrap();
        assert!(active.app.repo.is_none());
        assert!(active.app.settings.log_open);
        drop(active);

        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let output = ctx.run_logic(&input, |ctx| windows.close_windows(ctx));
        let commands = &output.viewport_commands[&ViewportId::ROOT];
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert_eq!(windows.views.len(), 1);
        assert_eq!(windows.active().id, child);
        windows.active().window.lock().unwrap().closed = true;
        let output = ctx.run_logic(&egui::RawInput::default(), |ctx| windows.close_windows(ctx));
        assert!(output.viewport_commands[&ViewportId::ROOT].contains(&ViewportCommand::Close));
    }
}
