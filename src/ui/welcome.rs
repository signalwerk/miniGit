//! Start screen: open, clone or create a repository; recent repositories.

use std::path::{Path, PathBuf};

use egui::{Align, Color32, Layout, Painter, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::Intent;

/// Paint the same rendered SVG icon used by the native bundle and website.
pub fn paint_logo(p: &Painter, center: Pos2, size: f32) {
    let id = egui::Id::new("minigit-icon-texture");
    let texture = p.ctx().data_mut(|data| data.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png")).expect("generated icon PNG");
        let image = egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
        let texture = p.ctx().load_texture("minigit-icon", image, egui::TextureOptions::LINEAR);
        p.ctx().data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    p.image(
        texture.id(),
        Rect::from_center_size(center, vec2(size, size)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// A large card button with a title and a description.
fn card(ui: &mut Ui, title: &str, text: &str, width: f32) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, 86.0), Sense::click());
    let hovered = response.hovered();
    ui.painter().rect(
        rect,
        10.0,
        if hovered { pal.accent_bg } else { pal.panel },
        Stroke::new(1.0, if hovered { pal.accent } else { pal.border }),
        egui::StrokeKind::Inside,
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(14.0)).layout(Layout::top_down(Align::Min)));
    child.label(RichText::new(title).size(15.0).strong().color(if hovered { pal.accent } else { pal.text }));
    child.add_space(4.0);
    child.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.text_dim)).wrap().selectable(false));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn ui(ui: &mut Ui, recent: &[String], git_missing: Option<&str>, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    let width = (ui.available_width() - 48.0).min(640.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.08).clamp(24.0, 80.0));
            let (icon, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
            paint_logo(ui.painter(), icon.center(), 72.0);
            ui.add_space(12.0);
            ui.label(RichText::new("MiniGit").size(30.0).strong());
            ui.label(RichText::new("A small, native Git client.").size(15.0).color(pal.text_dim));
            ui.add_space(24.0);

            if let Some(error) = git_missing {
                egui::Frame::new()
                    .fill(pal.del_bg)
                    .stroke(Stroke::new(1.0, pal.del_fg))
                    .corner_radius(8)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_width(width - 24.0);
                        ui.label(RichText::new("Git was not found").strong().color(pal.del_fg));
                        ui.label(RichText::new(if cfg!(target_os = "macos") {
                            "Install Git (for example with “xcode-select --install” or Homebrew), or set its location in Preferences."
                        } else {
                            "Install Git with your package manager, or set its location in Preferences."
                        }));
                        ui.label(RichText::new(error).size(11.5).color(pal.text_dim));
                    });
                ui.add_space(16.0);
            }

            ui.allocate_ui_with_layout(vec2(width, 86.0), Layout::left_to_right(Align::Center), |ui| {
                let w = (width - 2.0 * ui.spacing().item_spacing.x) / 3.0;
                if card(ui, "Open", "A repository on this computer.", w).clicked() {
                    intents.push(Intent::PickOpen);
                }
                if card(ui, "Clone", "Copy a repository from a server, e.g. GitHub.", w).clicked() {
                    intents.push(Intent::CloneDialog);
                }
                if card(ui, "New", "Start a repository in a folder.", w).clicked() {
                    intents.push(Intent::PickInit);
                }
            });
            ui.add_space(8.0);
            ui.label(RichText::new("You can also drop a folder onto this window.").size(12.0).color(pal.text_dim));
            ui.add_space(28.0);

            if !recent.is_empty() {
                ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.label(RichText::new("Recent").strong().color(pal.text_dim));
                    ui.add_space(6.0);
                    for path in recent {
                        recent_row(ui, path, width, intents);
                    }
                });
            }
            ui.add_space(24.0);
        });
    });
}

fn recent_row(ui: &mut Ui, path: &str, width: f32, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    let exists = Path::new(path).is_dir();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect, 6.0, pal.hover);
    }
    let name = Path::new(path).file_name().map_or(path.to_owned(), |n| n.to_string_lossy().into_owned());
    let home = std::env::var("HOME").unwrap_or_default();
    let shown = match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => path.to_owned(),
    };
    let p = ui.painter_at(rect);
    p.text(
        pos2(rect.left() + 12.0, rect.top() + 13.0),
        egui::Align2::LEFT_CENTER,
        &name,
        egui::FontId::proportional(14.0),
        if exists { pal.text } else { pal.text_dim },
    );
    p.text(
        pos2(rect.left() + 12.0, rect.top() + 29.0),
        egui::Align2::LEFT_CENTER,
        if exists { shown } else { format!("{shown} (missing)") },
        egui::FontId::proportional(11.5),
        pal.text_dim,
    );
    let mut removed = false;
    if hovered {
        let x = Rect::from_center_size(rect.right_center() - vec2(18.0, 0.0), vec2(22.0, 22.0));
        if ui.put(x, egui::Button::new("×").frame_when_inactive(false)).on_hover_text("Remove from list").clicked() {
            intents.push(Intent::RemoveRecent(path.to_owned()));
            removed = true;
        }
    }
    if response.clicked() && !removed {
        if exists {
            intents.push(Intent::Open(PathBuf::from(path)));
        } else {
            intents.push(Intent::RemoveRecent(path.to_owned()));
        }
    }
}
