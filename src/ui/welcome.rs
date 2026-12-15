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

fn repository_search(ui: &mut Ui) -> (String, bool) {
    let id = super::window_id(ui.ctx(), "repository-search");
    let mut search = ui.data(|data| data.get_temp::<String>(id)).unwrap_or_default();
    let field = ui.add(
        egui::TextEdit::singleline(&mut search)
            .id(id)
            .hint_text("Search repositories")
            .margin(egui::Margin::symmetric(25, 5))
            .desired_width(f32::INFINITY),
    );
    let center = field.rect.left_center() + vec2(11.0, -1.5);
    let stroke = Stroke::new(1.5, crate::theme::palette(ui.ctx()).text_dim);
    ui.painter().circle_stroke(center, 4.5, stroke);
    ui.painter().line_segment([center + vec2(3.2, 3.2), center + vec2(7.0, 7.0)], stroke);
    let mut changed = field.changed();
    if !search.is_empty() {
        let rect = Rect::from_center_size(field.rect.right_center() - vec2(13.0, 0.0), vec2(20.0, 20.0));
        if ui.place(rect, egui::Button::new("×").frame_when_inactive(false)).on_hover_text("Clear search").clicked() {
            search.clear();
            field.request_focus();
            changed = true;
        }
    }
    let query = search.trim().to_lowercase();
    if changed {
        ui.data_mut(|data| data.insert_temp(id, search));
    }
    (query, changed)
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
            let (query, changed) = repository_search(ui);
            ui.add_space(6.0);
            if ui.button("+ Add Repository…").clicked() {
                intents.push(Intent::PickProject);
            }
            ui.add_space(8.0);
            ui.separator();
            let mut list = egui::ScrollArea::vertical().id_salt("saved-repositories-scroll").auto_shrink([false, false]);
            if changed {
                list = list.vertical_scroll_offset(0.0);
            }
            list.show(ui, |ui| {
                if repositories.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new("Add a repository or drop a Git folder into this window.").color(pal.text_dim))
                            .wrap(),
                    );
                    return;
                }
                let mut matches = repositories.iter().filter(|p| {
                    query.is_empty() || p.title().to_lowercase().contains(&query) || p.path().to_lowercase().contains(&query)
                }).peekable();
                if matches.peek().is_none() {
                    ui.label(RichText::new("No matching repositories").color(pal.text_dim));
                }
                for project in matches {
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
    fn sidebar_search_matches_custom_titles_and_paths_and_clears() {
        use egui::{Event, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        let projects = [
            Project::Titled { path: "/work/first".into(), title: "Zürich".into() },
            Project::Folder("/home/second".into()),
        ];
        let recent = vec!["/home/second".into(), "/other/third".into()];
        let frame = |events: Vec<Event>| {
            let mut intents = Vec::new();
            // Separate typing from the following double-click in egui's click counter.
            let dt = if matches!(events.first(), Some(Event::Text(_))) { 1.0 } else { 0.04 };
            let mut out = ctx.run_ui(egui::RawInput {
                events, time: Some(ctx.input(|i| i.time) + dt),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default()
            }, |root| ui(root, &recent, &projects, None, &mut intents));
            out.textures_delta.clear();
            let labels = out.shapes.into_iter().filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5)),
                _ => None,
            }).collect::<std::collections::HashMap<_, _>>();
            (labels, intents)
        };
        let click = |pos| {
            let button = |pressed| Event::PointerButton { pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE };
            frame(vec![Event::PointerMoved(pos), button(true)]);
            frame(vec![button(false)])
        };
        frame(vec![]);
        let field = ctx.read_response(crate::ui::window_id(&ctx, "repository-search")).unwrap().rect;
        click(field.center());
        let (filtered, _) = frame(vec![Event::Text("ZÜR".into())]);
        assert!(filtered.contains_key("Zürich") && filtered.contains_key("third"));
        assert!(!filtered.contains_key("second"));
        assert!(frame(vec![Event::Text("xxx".into())]).0.contains_key("No matching repositories"));
        let (all, _) = click(field.right_center() - vec2(13.0, 0.0));
        assert!(all.contains_key("Zürich") && all.contains_key("second"));
        let (filtered, _) = frame(vec![Event::Text("WORK/FIR".into())]);
        assert!(!filtered.contains_key("second"));
        let row = filtered["Zürich"];
        click(row);
        assert!(matches!(click(row).1.as_slice(), [Intent::Open(path)] if path == Path::new("/work/first")));
    }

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
