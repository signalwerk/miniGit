pub mod changes;
pub mod code;
pub mod dialogs;
pub mod diff_view;
pub mod history;
pub mod files;
pub mod sidebar;
mod stashes;
mod submodules;
pub mod shortcut_editor;
pub mod welcome;

use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Color32, CornerRadius, Margin, Response, RichText, Stroke, Ui};

use crate::diff::DiffOptions;
use crate::theme::Palette;
use crate::update::{Manifest, State as UpdateState, Updater};

pub fn window_id(ctx: &egui::Context, name: &str) -> egui::Id {
    let viewport = ctx.viewport_id();
    if viewport == egui::ViewportId::ROOT {
        egui::Id::new(name)
    } else {
        viewport.0.with(name)
    }
}

pub fn dialog_modal(ctx: &egui::Context, id: &str) -> egui::Modal {
    let pal = crate::theme::palette(ctx);
    egui::Modal::new(window_id(ctx, id)).frame(
        egui::Frame::popup(&ctx.global_style())
            .fill(pal.panel)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(12)
            .inner_margin(Margin::same(24)),
    )
}

pub fn dialog_title(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).size(20.0).strong());
    ui.add_space(14.0);
}

pub fn dialog_footer<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(16.0);
    ui.separator();
    ui.add_space(8.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), contents).inner
}

/// The prominent button of a dialog.
pub fn primary_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let pal = crate::theme::palette(ui.ctx());
    let text = RichText::new(label).strong().color(Color32::WHITE);
    ui.add_enabled(enabled, egui::Button::new(text).fill(pal.accent).min_size(egui::vec2(84.0, 28.0)))
}

pub fn danger_button(ui: &mut Ui, label: &str) -> Response {
    let pal = crate::theme::palette(ui.ctx());
    let text = RichText::new(label).strong().color(Color32::WHITE);
    ui.add(egui::Button::new(text).fill(pal.del_fg).min_size(egui::vec2(84.0, 28.0)))
}

pub fn secondary_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(egui::Button::new(label).min_size(egui::vec2(76.0, 28.0)))
}

/// A label above a form field.
pub fn field_label(ui: &mut Ui, text: &str) {
    let pal = crate::theme::palette(ui.ctx());
    ui.label(RichText::new(text).size(12.5).color(pal.text_dim));
    ui.add_space(2.0);
}

pub fn section_title(ui: &mut Ui, text: &str) {
    let pal = crate::theme::palette(ui.ctx());
    ui.label(RichText::new(text).size(14.0).strong().color(pal.text));
    ui.add_space(6.0);
}

pub fn hint(ui: &mut Ui, text: &str) {
    let pal = crate::theme::palette(ui.ctx());
    ui.label(RichText::new(text).size(12.0).color(pal.text_dim));
}

pub enum UpdateAction {
    Check,
    Install(Manifest),
    Restart(std::path::PathBuf),
    OpenRelease(String),
}

/// Shared by the repository toolbar and Preferences, including on the overview.
pub fn update_control(ui: &mut Ui, state: &UpdateState) -> Option<UpdateAction> {
    let pal = crate::theme::palette(ui.ctx());
    match state {
        UpdateState::Available(m) => {
            let can_install = Updater::can_self_install(m);
            let tip = if can_install { "Download and install MiniGit" } else { "Open the release page" };
            let button = egui::Button::new(RichText::new(format!("⬆ Update to {}", m.version)).color(Color32::WHITE))
                .fill(pal.accent);
            if ui.add(button).on_hover_text(tip).clicked() {
                return Some(if can_install {
                    UpdateAction::Install(m.clone())
                } else {
                    UpdateAction::OpenRelease(m.notes_url.clone().unwrap_or_else(|| "https://github.com/signalwerk/miniGit/releases/latest".into()))
                });
            }
        }
        UpdateState::Installing(m) => {
            ui.spinner();
            ui.label(RichText::new(format!("Installing {}…", m.version)).color(pal.text_dim));
        }
        UpdateState::Installed(bundle) => {
            let button = egui::Button::new(RichText::new("⟳ Restart to update").color(Color32::WHITE)).fill(pal.add_fg);
            if ui.add(button).clicked() {
                return Some(UpdateAction::Restart(bundle.clone()));
            }
        }
        _ => {}
    }
    None
}

/// Persisted diff view preferences.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DiffSettings {
    pub unified: bool,
    pub collapse: bool,
    pub context: usize,
    pub font_size: f32,
    pub diff: DiffOptions,
}

impl Default for DiffSettings {
    fn default() -> Self {
        Self { unified: true, collapse: true, context: 3, font_size: 12.5, diff: DiffOptions::default() }
    }
}

pub fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The bar at the top of a view.
pub fn toolbar_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::new().fill(pal.toolbar).inner_margin(Margin::symmetric(10, 6)).stroke(Stroke::NONE)
}

/// A two-or-more option segmented control. Returns true if the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str, &str)]) -> bool {
    let mut changed = false;
    let pal = crate::theme::palette(ui.ctx());
    egui::Frame::new()
        .fill(pal.bg)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // Inside a right-to-left toolbar, `horizontal` lays out right to left too.
            let rtl = ui.layout().prefer_right_to_left();
            ui.horizontal(|ui| {
                let ordered: Vec<_> = if rtl { options.iter().rev().collect() } else { options.iter().collect() };
                for (v, label, tip) in ordered {
                    let selected = *value == *v;
                    let text = if selected {
                        RichText::new(*label).color(pal.text).strong()
                    } else {
                        RichText::new(*label).color(pal.text_dim)
                    };
                    let b = egui::Button::new(text)
                        .fill(if selected { pal.toolbar } else { Color32::TRANSPARENT })
                        .stroke(if selected { Stroke::new(1.0, pal.border) } else { Stroke::NONE })
                        .corner_radius(CornerRadius::same(5));
                    let mut r = ui.add(b);
                    if !tip.is_empty() {
                        r = r.on_hover_text(*tip);
                    }
                    if r.clicked() && !selected {
                        *value = *v;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// A small toggle button that looks pressed when on.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str, tip: &str) -> Response {
    let pal = crate::theme::palette(ui.ctx());
    let text = if *on { RichText::new(label).color(pal.accent) } else { RichText::new(label).color(pal.text_dim) };
    let r = ui
        .add(
            egui::Button::new(text)
                .fill(if *on { pal.accent_bg } else { Color32::TRANSPARENT })
                .stroke(Stroke::new(1.0, if *on { pal.accent } else { pal.border })),
        )
        .on_hover_text(tip);
    if r.clicked() {
        *on = !*on;
    }
    r
}

/// Icon-ish button without a frame until hovered.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(icon).size(15.0)).stroke(Stroke::NONE).frame_when_inactive(false),
    )
    .on_hover_text(tip)
}

/// Platform specific name of the command key.
pub fn cmd() -> &'static str {
    if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" }
}

/// Platform specific name of the shift key in shortcut hints.
pub fn shift() -> &'static str {
    if cfg!(target_os = "macos") { "⇧" } else { "Shift+" }
}

/// Should global single-key shortcuts fire (no text field focused)?
pub fn keys_free(ctx: &egui::Context) -> bool {
    !ctx.text_edit_focused() && !egui::Popup::is_any_open(ctx)
}

/// Colour for a git status letter.
pub fn status_color(pal: &Palette, code: char) -> Color32 {
    match code {
        'A' | '?' => pal.add_fg,
        'D' => pal.del_fg,
        'R' | 'C' => pal.accent,
        'U' => pal.conflict,
        ' ' => pal.text_dim,
        _ => pal.mod_fg,
    }
}

/// Fixed-width status letter badge, e.g. `M` or `?`.
pub fn status_badge(ui: &mut Ui, code: char) {
    let pal = crate::theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    let color = status_color(pal, code);
    ui.painter().rect_filled(rect, 3.0, color.gamma_multiply(0.18));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        code,
        egui::FontId::monospace(10.5),
        color,
    );
}

/// Split `dir/sub/file.rs` into (`file.rs`, `dir/sub`).
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (name, dir),
        None => (path, ""),
    }
}

/// A selectable list row with a status badge, file name and dimmed folder.
pub fn file_row(ui: &mut Ui, code: char, path: &str, selected: bool, width: f32) -> Response {
    let pal = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 22.0), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 4.0, pal.accent_bg);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, pal.hover);
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(6.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    status_badge(&mut child, code);
    let (name, dir) = split_path(path);
    child.add(egui::Label::new(RichText::new(name).color(pal.text)).truncate().selectable(false));
    if !dir.is_empty() {
        child.add(egui::Label::new(RichText::new(dir).size(11.5).color(pal.text_dim)).truncate().selectable(false));
    }
    response.on_hover_text(path)
}
