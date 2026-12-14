//! Repository overview: saved repositories on the left, recent/open/clone/create on the right.

use std::path::{Path, PathBuf};

use egui::{Align, Color32, Layout, Painter, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::Intent;
use crate::projects::{Project, folder_name};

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

pub fn ui(ui: &mut Ui, recent: &[String], repositories: &[Project], git_missing: Option<&str>, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    egui::Panel::left(crate::ui::window_id(ui.ctx(), "saved-repositories"))
        .resizable(true)
        .default_size(300.0)
        .size_range(240.0..=480.0)
        .frame(egui::Frame::new().fill(pal.panel).inner_margin(egui::Margin::same(10)))
        .show(ui, |ui| {
            ui.interact(ui.available_rect_before_wrap(), ui.make_persistent_id("repositories-background"), Sense::click())
                .context_menu(|ui| {
                    if ui.button("Add Repository…").clicked() {
                        intents.push(Intent::PickProject);
                    }
                    if ui.button("Clone Repository…").clicked() {
                        intents.push(Intent::CloneDialog);
                    }
                    if ui.button("New Repository…").clicked() {
                        intents.push(Intent::PickInit);
                    }
                });
            ui.add(egui::Label::new(RichText::new("Repositories").size(16.0).strong()).selectable(false));
            ui.add_space(8.0);
            if ui.button("+ Add Repository…").clicked() {
                intents.push(Intent::PickProject);
            }
            ui.add_space(8.0);
            ui.separator();
            egui::ScrollArea::vertical().id_salt("saved-repositories-scroll").auto_shrink([false, false]).show(ui, |ui| {
                if repositories.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new("Add a repository or drop a Git folder into this window.").color(pal.text_dim))
                            .wrap(),
                    );
                }
                for project in repositories {
                    repository_row(ui, project.path(), ui.available_width(), Some(project.title()), intents);
                }
            });
        });
    egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(pal.bg)).show(ui, |ui| {
        let width = (ui.available_width() - 48.0).clamp(1.0, 640.0);
        egui::ScrollArea::vertical().id_salt("repository-overview-content").auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.08).clamp(24.0, 80.0));
                let (icon, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
                paint_logo(ui.painter(), icon.center(), 72.0);
                ui.add_space(12.0);
                ui.label(RichText::new("MiniGit").size(30.0).strong());
                ui.label(RichText::new("A small, native Git client.").size(15.0).color(pal.text_dim));
                ui.add_space(24.0);
                if let Some(error) = git_missing {
                    egui::Frame::new().fill(pal.del_bg).stroke(Stroke::new(1.0, pal.del_fg)).corner_radius(8).inner_margin(12).show(
                        ui,
                        |ui| {
                            ui.set_width(width - 24.0);
                            ui.label(RichText::new("Git was not found").strong().color(pal.del_fg));
                            ui.label(RichText::new(if cfg!(target_os = "macos") {
                                "Install Git (for example with “xcode-select --install” or Homebrew), or set its location in Preferences."
                            } else {
                                "Install Git with your package manager, or set its location in Preferences."
                            }));
                            ui.label(RichText::new(error).size(11.5).color(pal.text_dim));
                        },
                    );
                    ui.add_space(16.0);
                }

                let actions = |ui: &mut Ui, w: f32, intents: &mut Vec<Intent>| {
                    if card(ui, "Open", "Open a repository on this computer.", w).clicked() {
                        intents.push(Intent::PickOpen);
                    }
                    if card(ui, "Clone", "Copy a repository from a server.", w).clicked() {
                        intents.push(Intent::CloneDialog);
                    }
                    if card(ui, "New", "Start a repository in a folder.", w).clicked() {
                        intents.push(Intent::PickInit);
                    }
                };
                if width >= 540.0 {
                    ui.allocate_ui_with_layout(vec2(width, 86.0), Layout::left_to_right(Align::Center), |ui| {
                        actions(ui, (width - 2.0 * ui.spacing().item_spacing.x) / 3.0, intents);
                    });
                } else {
                    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| actions(ui, width, intents));
                }
                ui.add_space(12.0);
                ui.label(RichText::new("Double-click a repository to open it.").size(12.0).color(pal.text_dim));
                ui.label(RichText::new("Drop a Git folder to add it to the list.").size(12.0).color(pal.text_dim));
                ui.add_space(28.0);
                let saved = |path: &str| repositories.iter().any(|p| p.path() == path);
                if recent.iter().any(|p| !saved(p)) {
                    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.label(RichText::new("Recent").strong().color(pal.text_dim));
                        ui.add_space(6.0);
                        for path in recent.iter().filter(|p| !saved(p)) {
                            repository_row(ui, path, width, None, intents);
                        }
                    });
                }
                ui.add_space(24.0);
            });
        });
    });
}

fn repository_row(ui: &mut Ui, path: &str, width: f32, saved_title: Option<&str>, intents: &mut Vec<Intent>) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    let exists = Path::new(path).is_dir();
    let (_, rect) = ui.allocate_space(vec2(width, 40.0));
    let response = ui.interact(rect, ui.make_persistent_id(("repository", path)), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    let selected_id = super::window_id(ui.ctx(), "overview-selected-repository");
    let selected = ui.ctx().data(|data| data.get_temp::<String>(selected_id)).as_deref() == Some(path);
    if selected || hovered || response.context_menu_opened() {
        ui.painter().rect_filled(rect, 6.0, if selected { pal.accent_bg } else { pal.hover });
    }
    let name = saved_title.unwrap_or_else(|| folder_name(path));
    let home = std::env::var("HOME").unwrap_or_default();
    let shown = match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => path.to_owned(),
    };
    let text_rect = Rect::from_min_max(rect.min, pos2(rect.right() - 36.0, rect.bottom()));
    let p = ui.painter_at(text_rect);
    p.text(
        pos2(rect.left() + 12.0, rect.top() + 13.0),
        egui::Align2::LEFT_CENTER,
        name,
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
    response.context_menu(|ui| {
        if ui.add_enabled(exists, egui::Button::new("Open Repository")).clicked() {
            intents.push(Intent::Open(PathBuf::from(path)));
            ui.close();
        }
        let reveal = if cfg!(target_os = "macos") { "Show in Finder" } else { "Open Folder" };
        if ui.add_enabled(exists, egui::Button::new(reveal)).clicked() {
            intents.push(Intent::Reveal(Some(path.to_owned())));
        }
        if ui.button("Copy Path").clicked() {
            intents.push(Intent::Copy(path.to_owned()));
        }
        if saved_title.is_some() && ui.button("Edit Title…").clicked() {
            intents.push(Intent::EditRepositoryTitle(path.to_owned()));
            ui.close();
        }
        ui.separator();
        if ui.button(if saved_title.is_some() { "Remove Repository…" } else { "Add to Repositories" }).clicked() {
            intents.push(if saved_title.is_some() { Intent::RemoveBookmark(path.to_owned()) } else { Intent::Bookmark(path.to_owned()) });
            ui.close();
        }
    });
    let mut removed = false;
    if hovered {
        let x = Rect::from_center_size(rect.right_center() - vec2(18.0, 0.0), vec2(22.0, 22.0));
        if ui.place(x, egui::Button::new("×").frame_when_inactive(false)).on_hover_text("Remove Repository…").clicked() {
            intents.push(Intent::RemoveBookmark(path.to_owned()));
            removed = true;
        }
    }
    if response.clicked() && !removed {
        ui.ctx().data_mut(|data| data.insert_temp(selected_id, path.to_owned()));
    }
    if !removed && (response.double_clicked() || (selected && !ui.ctx().text_edit_focused() && !crate::shortcuts::take(ui.ctx(), |cmd, _| cmd == crate::shortcuts::Command::OpenSelected).is_empty())) {
        intents.push(Intent::Open(PathBuf::from(path)));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_controls_do_not_move_project_or_recent_rows() {
        for project in [false, true] {
            let ctx = egui::Context::default();
            let draw = |events| {
                let mut rects = Vec::new();
                let mut intents = Vec::new();
                let mut output = ctx.run_ui(
                    egui::RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), ..Default::default() },
                    |ui| {
                        ui.vertical_centered(|ui| {
                            ui.allocate_ui_with_layout(vec2(400.0, 0.0), Layout::top_down(Align::Min), |ui| {
                                rects.clear();
                                for path in ["/example/first", "/example/second"] {
                                    rects.push(repository_row(ui, path, 400.0, project.then(|| folder_name(path)), &mut intents).rect);
                                }
                                rects.push(ui.label("After the list").rect);
                            });
                        });
                    },
                );
                output.textures_delta.clear();
                (rects, intents)
            };
            let (before, _) = draw(vec![]);
            let hover = before[0].left_center() + vec2(50.0, 0.0);
            let (during, _) = draw(vec![egui::Event::PointerMoved(hover)]);
            assert_eq!(before, during, "Hover moved the list (project={project})");
            let remove = before[0].right_center() - vec2(18.0, 0.0);
            draw(vec![egui::Event::PointerMoved(remove)]);
            let click = |pressed| egui::Event::PointerButton {
                pos: remove,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![click(true)]);
            let (after, intents) = draw(vec![click(false)]);
            assert_eq!(before, after);
            assert!(matches!(intents.as_slice(), [Intent::RemoveBookmark(path)] if path == "/example/first"));
            let (left, _) = draw(vec![egui::Event::PointerMoved(Pos2::ZERO)]);
            assert_eq!(before, left);
        }
    }

    #[test]
    fn a_project_opens_on_double_click_not_single_click() {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut draw = |events| {
            time += 0.04;
            let mut intents = Vec::new();
            let mut rect = Rect::NOTHING;
            let mut output = ctx.run_ui(egui::RawInput { events, time: Some(time), ..Default::default() }, |ui| {
                rect = repository_row(ui, "/example/project", 400.0, Some("My title"), &mut intents).rect;
            });
            output.textures_delta.clear();
            (rect, intents)
        };
        let (rect, _) = draw(vec![]);
        let pos = rect.left_center() + vec2(50.0, 0.0);
        let click =
            |pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE };
        draw(vec![egui::Event::PointerMoved(pos), click(true)]);
        let (_, intents) = draw(vec![click(false)]);
        assert!(intents.is_empty());
        draw(vec![click(true)]);
        let (_, intents) = draw(vec![click(false)]);
        assert!(matches!(intents.as_slice(), [Intent::Open(path)] if path == Path::new("/example/project")));
    }
}
