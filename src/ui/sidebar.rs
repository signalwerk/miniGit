//! Left sidebar: views, branches, tags and remotes.

use std::path::{Path, PathBuf};

use egui::{Align, Layout, RichText, Sense, Ui, vec2};

use crate::app::{Intent, View};
use crate::git::parse::Branch;
use crate::git::repo::Snapshot;

/// A full-width row; returns its response for clicks and context menus.
fn row(ui: &mut Ui, selected: bool, contents: impl FnOnce(&mut Ui)) -> egui::Response {
    row_with_sense(ui, selected, Sense::click(), contents)
}

fn row_with_sense(ui: &mut Ui, selected: bool, sense: Sense, contents: impl FnOnce(&mut Ui)) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), sense);
    if selected {
        ui.painter().rect_filled(rect, 4.0, pal.accent_bg);
    } else if response.hovered() || response.context_menu_opened() {
        ui.painter().rect_filled(rect, 4.0, pal.hover);
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(6.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 6.0;
    contents(&mut child);
    response
}

/// Keep branch drags separate from other payloads and scoped to their repository.
#[derive(Clone)]
struct BranchDrag {
    root: PathBuf,
    name: String,
}

fn branch_drag(ui: &mut Ui, response: &egui::Response, branch: &Branch, root: &Path, intents: &mut Vec<Intent>) {
    if !branch.head {
        response.dnd_set_drag_payload(BranchDrag { root: root.to_owned(), name: branch.name.clone() });
        return;
    }
    if let Some(source) = response.dnd_hover_payload::<BranchDrag>()
        && source.root == root && source.name != branch.name
    {
        let pal = crate::theme::palette(ui.ctx());
        ui.painter().rect_stroke(response.rect, 4.0, egui::Stroke::new(1.5, pal.accent), egui::StrokeKind::Inside);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
        if let Some(source) = response.dnd_release_payload::<BranchDrag>() {
            intents.push(Intent::Merge(Some(source.name.clone())));
        }
    }
}

fn nav(ui: &mut Ui, label: &str, count: Option<usize>, selected: bool) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    row(ui, selected, |ui| {
        let color = if selected { pal.accent } else { pal.text };
        ui.label(RichText::new(label).strong().color(color));
        if let Some(n) = count.filter(|n| *n > 0) {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(n.to_string()).size(11.5).color(pal.text_dim));
            });
        }
    })
}

fn section(ui: &mut Ui, title: &str, count: usize, add: impl FnOnce(&mut Ui)) {
    let pal = crate::theme::palette(ui.ctx());
    egui::CollapsingHeader::new(RichText::new(format!("{title}  ·  {count}")).size(12.0).strong().color(pal.text_dim))
        .id_salt(title)
        .default_open(true)
        .show(ui, add);
}

/// Group slash-separated names visually; actions always use the original ref object.
fn ref_tree(ui: &mut Ui, id: &str, root: &Path, names: &[&str], mut entry: impl FnMut(&mut Ui, usize, &str)) {
    ui.push_id(root, |ui| {
        super::files::show(ui, id, true, names, |ui, index, _| {
            entry(ui, index, super::split_path(names[index]).0);
        });
    });
}

pub fn ui(ui: &mut Ui, snap: &Snapshot, view: View, root: &Path, history_ref: Option<&str>, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    ui.spacing_mut().item_spacing.y = 1.0;
    let changes = snap.files.len();
    if nav(ui, "Changes", Some(changes), view == View::Changes)
        .on_hover_text(format!("Stage and commit  ({}1)", super::cmd()))
        .clicked()
    {
        intents.push(Intent::ShowView(View::Changes));
    }
    ui.add_space(10.0);

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let current = snap.current_branch().unwrap_or("HEAD").to_owned();
        let locals: Vec<&Branch> = snap.local_branches().collect();
        section(ui, "Branches", locals.len(), |ui| {
            if locals.is_empty() {
                ui.label(RichText::new(if snap.head.unborn() { "No commits yet" } else { "None" }).color(pal.text_dim));
            }
            let names: Vec<&str> = locals.iter().map(|b| b.name.as_str()).collect();
            ref_tree(ui, "local-branches", root, &names, |ui, index, label| {
                let b = locals[index];
                let reference = format!("refs/heads/{}", b.name);
                let selected = view == View::History && history_ref == Some(reference.as_str());
                let sense = if b.head { Sense::click() } else { Sense::click_and_drag() };
                let r = row_with_sense(ui, selected, sense, |ui| {
                    let (mark, color) = if b.head { ("●", pal.accent) } else { (" ", pal.text) };
                    ui.label(RichText::new(mark).size(9.0).color(pal.accent));
                    let mut name = RichText::new(label).color(color);
                    if b.head {
                        name = name.strong();
                    }
                    ui.add(egui::Label::new(name).truncate().selectable(false));
                    let track = track_badge(&b.track);
                    if !track.is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(track).size(11.0).color(pal.text_dim));
                        });
                    }
                });
                let tip = match &b.upstream {
                    Some(up) => format!("{}\n{}\n{} · tracking {up}", b.name, b.subject, b.oid),
                    None => format!("{}\n{}\n{} · not published", b.name, b.subject, b.oid),
                };
                branch_drag(ui, &r, b, root, intents);
                let gesture = if b.head { "Drop another branch here to merge." } else { "Drag onto the current branch to merge." };
                let r = r.on_hover_text(format!("{tip}\nClick to view history. Double-click to check out.\n{gesture}"));
                if r.double_clicked() && !b.head {
                    intents.push(Intent::Checkout(b.name.clone()));
                } else if r.clicked() {
                    intents.push(Intent::ShowHistoryRef(Some(reference)));
                }
                r.context_menu(|ui| {
                    if ui.add_enabled(!b.head, egui::Button::new("Check Out")).clicked() {
                        intents.push(Intent::Checkout(b.name.clone()));
                    }
                    if ui.add_enabled(!b.head, egui::Button::new(format!("Merge into {current}…"))).clicked() {
                        intents.push(Intent::Merge(Some(b.name.clone())));
                    }
                    ui.separator();
                    if ui.button("New Branch from Here…").clicked() {
                        intents.push(Intent::NewBranch { start: Some(b.name.clone()) });
                    }
                    if ui.button("New Tag Here…").clicked() {
                        intents.push(Intent::NewTag { target: Some(b.name.clone()) });
                    }
                    if ui.button("Rename…").clicked() {
                        intents.push(Intent::RenameBranch(b.name.clone()));
                    }
                    if ui.add_enabled(!snap.remotes.is_empty(), egui::Button::new("Push")).clicked() {
                        intents.push(Intent::PushBranch(b.name.clone()));
                    }
                    ui.separator();
                    if ui.button("Copy Name").clicked() {
                        intents.push(Intent::Copy(b.name.clone()));
                    }
                    if ui.add_enabled(!b.head, egui::Button::new(RichText::new("Delete…").color(pal.del_fg))).clicked() {
                        intents.push(Intent::DeleteBranch { name: b.name.clone(), force: false });
                    }
                });
            });
            ui.add_space(2.0);
            if ui.small_button("+ New Branch…").clicked() {
                intents.push(Intent::NewBranch { start: None });
            }
        });
        ui.add_space(8.0);

        let remotes: Vec<&Branch> = snap.remote_branches().collect();
        if !remotes.is_empty() {
            section(ui, "Remote branches", remotes.len(), |ui| {
                let names: Vec<&str> = remotes.iter().map(|b| b.name.as_str()).collect();
                ref_tree(ui, "remote-branches", root, &names, |ui, index, label| {
                    let b = remotes[index];
                    let reference = format!("refs/remotes/{}", b.name);
                    let selected = view == View::History && history_ref == Some(reference.as_str());
                    let r = row_with_sense(ui, selected, Sense::click_and_drag(), |ui| {
                        ui.add(egui::Label::new(RichText::new(label).color(pal.text)).truncate().selectable(false));
                    })
                    .on_hover_text(format!("{}\n{}\n{}\nClick to view history. Double-click to check out.\nDrag onto the current branch to merge.", b.name, b.subject, b.oid));
                    branch_drag(ui, &r, b, root, intents);
                    if r.double_clicked() {
                        intents.push(Intent::CheckoutRemote(b.clone()));
                    } else if r.clicked() {
                        intents.push(Intent::ShowHistoryRef(Some(reference)));
                    }
                    r.context_menu(|ui| {
                        if ui.button("Check Out as Local Branch").clicked() {
                            intents.push(Intent::CheckoutRemote(b.clone()));
                        }
                        if ui.button(format!("Merge into {current}…")).clicked() {
                            intents.push(Intent::Merge(Some(b.name.clone())));
                        }
                        if ui.button("New Branch from Here…").clicked() {
                            intents.push(Intent::NewBranch { start: Some(b.name.clone()) });
                        }
                        ui.separator();
                        if ui.button("Copy Name").clicked() {
                            intents.push(Intent::Copy(b.name.clone()));
                        }
                        if ui.button(RichText::new("Delete on Remote…").color(pal.del_fg)).clicked() {
                            intents.push(Intent::DeleteRemoteBranch(b.clone()));
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }

        section(ui, "Tags", snap.tags.len(), |ui| {
            if snap.tags.is_empty() {
                ui.label(RichText::new("None").color(pal.text_dim));
            }
            let names: Vec<&str> = snap.tags.iter().map(|t| t.name.as_str()).collect();
            ref_tree(ui, "tags", root, &names, |ui, index, label| {
                let t = &snap.tags[index];
                let reference = format!("refs/tags/{}", t.name);
                let selected = view == View::History && history_ref == Some(reference.as_str());
                let r = row(ui, selected, |ui| {
                    ui.label(RichText::new("⚑").size(11.0).color(pal.text_dim));
                    ui.add(egui::Label::new(RichText::new(label).color(pal.text)).truncate().selectable(false));
                })
                .on_hover_text(format!(
                    "{}\n{}\n{} · {}\nClick to view history.",
                    t.name,
                    t.subject,
                    t.oid,
                    if t.annotated { "annotated" } else { "lightweight" }
                ));
                if r.clicked() {
                    intents.push(Intent::ShowHistoryRef(Some(reference)));
                }
                r.context_menu(|ui| {
                    if ui.add_enabled(!snap.remotes.is_empty(), egui::Button::new("Push Tag")).clicked() {
                        intents.push(Intent::PushTag(t.name.clone()));
                    }
                    if ui.button("New Branch from Tag…").clicked() {
                        intents.push(Intent::NewBranch { start: Some(t.name.clone()) });
                    }
                    if ui.button("Copy Name").clicked() {
                        intents.push(Intent::Copy(t.name.clone()));
                    }
                    ui.separator();
                    if ui.button(RichText::new("Delete…").color(pal.del_fg)).clicked() {
                        intents.push(Intent::DeleteTag(t.name.clone()));
                    }
                    if ui
                        .add_enabled(!snap.remotes.is_empty(), egui::Button::new(RichText::new("Delete on Remote…").color(pal.del_fg)))
                        .clicked()
                    {
                        intents.push(Intent::DeleteRemoteTag(t.name.clone()));
                    }
                });
            });
            ui.add_space(2.0);
            if ui.add_enabled(!snap.head.unborn(), egui::Button::new("+ New Tag…").small()).clicked() {
                intents.push(Intent::NewTag { target: None });
            }
        });
        ui.add_space(8.0);

        section(ui, "Remotes", snap.remotes.len(), |ui| {
            for remote in &snap.remotes {
                let r = row(ui, false, |ui| {
                    ui.label(RichText::new(&remote.name).color(pal.text));
                    ui.add(
                        egui::Label::new(RichText::new(crate::git::redact(&remote.url)).size(11.0).color(pal.text_dim))
                            .truncate()
                            .selectable(false),
                    );
                })
                .on_hover_text(crate::git::redact(&remote.url));
                r.context_menu(|ui| {
                    if ui.button("Copy URL").clicked() {
                        intents.push(Intent::Copy(remote.url.clone()));
                    }
                    if ui.button(RichText::new("Remove…").color(pal.del_fg)).clicked() {
                        intents.push(Intent::RemoveRemote(remote.name.clone()));
                    }
                });
            }
            ui.add_space(2.0);
            if ui.small_button("+ Add Remote…").clicked() {
                intents.push(Intent::AddRemote);
            }
        });
    });
    if let Some(source) = egui::DragAndDrop::payload::<BranchDrag>(ui.ctx())
        && source.root == root
        && let Some(pointer) = ui.ctx().pointer_interact_pos()
    {
        egui::Area::new(egui::Id::new("branch-drag-preview"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .fixed_pos(pointer + vec2(14.0, 14.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(format!("Merge {} into {}", source.name, snap.current_branch().unwrap_or("HEAD")));
                });
            });
    }
}

/// `ahead 2, behind 1` → `↑2 ↓1`; `gone` → `gone`.
fn track_badge(track: &str) -> String {
    let mut out = Vec::new();
    for part in track.split(", ") {
        if let Some(n) = part.strip_prefix("ahead ") {
            out.push(format!("↑{n}"));
        } else if let Some(n) = part.strip_prefix("behind ") {
            out.push(format!("↓{n}"));
        } else if part == "gone" {
            out.push("gone".into());
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, head: bool) -> Branch {
        Branch { name: name.into(), remote: name.starts_with("origin/"), upstream: None,
            track: String::new(), head, oid: "abc123".into(), subject: String::new() }
    }

    fn frame(ctx: &egui::Context, branches: &[Branch], events: Vec<egui::Event>) -> (Vec<egui::Rect>, Vec<Intent>) {
        let mut rects = Vec::new();
        let mut intents = Vec::new();
        let input = egui::RawInput { events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0))),
            ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                rects.clear();
                for b in branches {
                    let sense = if b.head { Sense::click() } else { Sense::click_and_drag() };
                    let response = row_with_sense(ui, false, sense, |ui| { ui.add(egui::Label::new(&b.name).selectable(false)); });
                    branch_drag(ui, &response, b, Path::new("/repo"), &mut intents);
                    rects.push(response.rect);
                }
            });
        });
        output.textures_delta.clear();
        (rects, intents)
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn dragging_local_or_remote_branch_onto_current_requests_merge() {
        for source in ["feature", "origin/feature", "feature/api/login", "origin/feature/api/login"] {
            for current_first in [false, true] {
                let ctx = egui::Context::default();
                let mut branches = vec![branch(source, false), branch("main", true)];
                if current_first { branches.reverse(); }
                let (rects, _) = frame(&ctx, &branches, vec![]);
                let source_index = usize::from(current_first);
                let start = rects[source_index].center();
                let target = rects[1 - source_index].center();
                frame(&ctx, &branches, vec![egui::Event::PointerMoved(start), button(start, true)]);
                frame(&ctx, &branches, vec![egui::Event::PointerMoved(start + vec2(12.0, 0.0))]);
                assert!(egui::DragAndDrop::has_payload_of_type::<BranchDrag>(&ctx));
                frame(&ctx, &branches, vec![egui::Event::PointerMoved(target)]);
                let (_, intents) = frame(&ctx, &branches, vec![button(target, false)]);
                assert!(matches!(intents.as_slice(), [Intent::Merge(Some(name))] if name == source));
            }
        }
    }

    #[test]
    fn invalid_branch_drops_do_not_request_merge() {
        for (source_root, source_name, target_index) in [("/other-repo", "feature", 0), ("/repo", "main", 0), ("/repo", "feature", 1)] {
            let ctx = egui::Context::default();
            let branches = [branch("main", true), branch("other", false)];
            let (rects, _) = frame(&ctx, &branches, vec![]);
            let target = rects[target_index].center();
            frame(&ctx, &branches, vec![egui::Event::PointerMoved(target), button(target, true)]);
            egui::DragAndDrop::set_payload(&ctx, BranchDrag { root: source_root.into(), name: source_name.into() });
            let (_, intents) = frame(&ctx, &branches, vec![button(target, false)]);
            assert!(intents.is_empty());
        }
    }

    #[test]
    fn escape_cancels_branch_drag() {
        let ctx = egui::Context::default();
        let branches = [branch("main", true)];
        let (rects, _) = frame(&ctx, &branches, vec![]);
        let target = rects[0].center();
        frame(&ctx, &branches, vec![egui::Event::PointerMoved(target), button(target, true)]);
        egui::DragAndDrop::set_payload(&ctx, BranchDrag { root: "/repo".into(), name: "feature".into() });
        frame(&ctx, &branches, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None,
            pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        assert!(!egui::DragAndDrop::has_any_payload(&ctx));
        let (_, intents) = frame(&ctx, &branches, vec![button(target, false)]);
        assert!(intents.is_empty());
    }

    #[test]
    fn clicking_refs_opens_their_history_and_there_is_no_history_navigation_row() {
        let snap = Snapshot {
            head: crate::git::parse::Head::default(), files: Vec::new(), unchanged: Vec::new(),
            branches: vec![branch("main", true), branch("feature", false), branch("origin/feature", false)],
            tags: vec![crate::git::parse::Tag { name: "v1".into(), oid: "abc".into(), subject: String::new(), annotated: false }],
            remotes: Vec::new(), state: crate::git::repo::RepoState::Normal, log: Vec::new(),
            history_scope: crate::git::repo::HistoryScope::Head, merge_msg: None,
        };
        for (name, reference, occurrence) in [("feature", "refs/heads/feature", 0), ("feature", "refs/remotes/origin/feature", 1), ("v1", "refs/tags/v1", 0)] {
            let ctx = egui::Context::default();
            let draw = |events| {
                let mut intents = Vec::new();
                let mut output = ctx.run_ui(egui::RawInput { events,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 800.0))),
                    ..Default::default() }, |ui| {
                    super::ui(ui, &snap, View::Changes, Path::new("/repo"), None, &mut intents);
                });
                let mut targets = Vec::new();
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        assert_ne!(text.galley.text(), "History");
                        if text.galley.text() == name { targets.push(egui::Rect::from_min_size(text.pos, text.galley.size()).center()); }
                    }
                }
                output.textures_delta.clear();
                (targets.get(occurrence).copied(), intents)
            };
            let pos = draw(vec![]).0.expect("visible reference row");
            draw(vec![egui::Event::PointerMoved(pos), button(pos, true)]);
            let (_, intents) = draw(vec![button(pos, false)]);
            assert!(matches!(intents.as_slice(), [Intent::ShowHistoryRef(Some(selected))] if selected == reference));
        }
    }

    #[test]
    fn nested_ref_labels_are_indented_and_actions_keep_full_names() {
        let snap = Snapshot {
            head: crate::git::parse::Head::default(), files: Vec::new(), unchanged: Vec::new(),
            branches: vec![branch("main", true), branch("feature/api/login", false), branch("feature/web/login", false),
                branch("origin/feature/api/login", false)],
            tags: vec![crate::git::parse::Tag { name: "release/2026/v1".into(), oid: "abc".into(), subject: String::new(), annotated: false }],
            remotes: Vec::new(), state: crate::git::repo::RepoState::Normal, log: Vec::new(),
            history_scope: crate::git::repo::HistoryScope::Head, merge_msg: None,
        };
        for (leaf, occurrence, reference) in [
            ("login", 0, "refs/heads/feature/api/login"),
            ("login", 1, "refs/heads/feature/web/login"),
            ("login", 2, "refs/remotes/origin/feature/api/login"),
            ("v1", 0, "refs/tags/release/2026/v1"),
        ] {
            let ctx = egui::Context::default();
            let mut time = 0.0;
            let mut draw = |events| {
                time += 0.1;
                let mut intents = Vec::new();
                let mut output = ctx.run_ui(egui::RawInput { events, time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(340.0, 900.0))),
                    ..Default::default() }, |ui| super::ui(ui, &snap, View::Changes, Path::new("/repo"), None, &mut intents));
                let labels: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some((text.galley.text().to_owned(), egui::Rect::from_min_size(text.pos, text.galley.size()))),
                    _ => None,
                }).collect();
                output.textures_delta.clear();
                (labels, intents)
            };
            let (labels, _) = draw(vec![]);
            for full in ["feature/api/login", "feature/web/login", "origin/feature/api/login", "release/2026/v1"] {
                assert!(!labels.iter().any(|(text, _)| text == full));
            }
            let x = |label| labels.iter().find(|(text, _)| text == label).unwrap().1.left();
            assert!(x("login") > x("api") && x("api") > x("feature"));
            assert!(x("v1") > x("2026") && x("2026") > x("release"));
            let pos = labels.iter().filter(|(text, _)| text == leaf).nth(occurrence).unwrap().1.center();
            draw(vec![egui::Event::PointerMoved(pos), button(pos, true)]);
            let (_, intents) = draw(vec![button(pos, false)]);
            assert!(matches!(intents.as_slice(), [Intent::ShowHistoryRef(Some(name))] if name == reference));
            draw(vec![button(pos, true)]);
            let (_, intents) = draw(vec![button(pos, false)]);
            if let Some(name) = reference.strip_prefix("refs/heads/") {
                assert!(matches!(intents.as_slice(), [Intent::Checkout(full)] if full == name));
            } else if let Some(name) = reference.strip_prefix("refs/remotes/") {
                assert!(matches!(intents.as_slice(), [Intent::CheckoutRemote(branch)] if branch.name == name));
            }
        }
    }

    #[test]
    fn ref_folder_collapse_is_scoped_to_section_and_repository() {
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut draw = |root: &str, events| {
            time += 0.2;
            let mut shown = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput { events, time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 600.0))),
                ..Default::default() }, |ui| {
                shown.clear();
                for section in ["local-branches", "tags"] {
                    ref_tree(ui, section, Path::new(root), &["shared/one", "shared/two"], |ui, index, label| {
                        shown.push((section, index)); ui.label(label);
                    });
                }
            });
            let folder = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "shared" => Some(egui::Rect::from_min_size(text.pos, text.galley.size()).center()),
                _ => None,
            });
            output.textures_delta.clear();
            (shown, folder)
        };
        let pos = draw("/repo", vec![]).1.unwrap();
        draw("/repo", vec![egui::Event::PointerMoved(pos), button(pos, true)]);
        draw("/repo", vec![button(pos, false)]);
        let (shown, _) = draw("/repo", vec![]);
        assert_eq!(shown, [("tags", 0), ("tags", 1)]);
        let (other_repo, _) = draw("/other-repo", vec![]);
        assert_eq!(other_repo.len(), 4);
    }

    #[test]
    fn track_badges() {
        assert_eq!(super::track_badge("ahead 2, behind 1"), "↑2 ↓1");
        assert_eq!(super::track_badge("gone"), "gone");
        assert_eq!(super::track_badge(""), "");
    }
}
