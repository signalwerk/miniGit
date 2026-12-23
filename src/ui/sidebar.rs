//! Left sidebar: views, branches, tags and remotes.

use std::path::{Path, PathBuf};

use egui::{Align, Layout, RichText, Sense, Ui, vec2};

use crate::app::{Intent, View};
use crate::git::parse::{Branch, FileStatus};
use crate::git::repo::Snapshot;

/// A full-width row; returns its response for clicks and context menus.
fn row(ui: &mut Ui, key: &str, selected: bool, contents: impl FnOnce(&mut Ui)) -> egui::Response {
    row_with_sense(ui, key, selected, Sense::click(), contents)
}

fn row_with_sense(ui: &mut Ui, key: &str, selected: bool, sense: Sense, contents: impl FnOnce(&mut Ui)) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 22.0));
    // Keep an open menu attached to its ref even when a refresh reorders the list.
    let response = ui.interact(rect, ui.make_persistent_id(("sidebar-row", key)), sense);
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
    child.style_mut().interaction.selectable_labels = false;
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
    row(ui, label, selected, |ui| {
        let color = if selected { pal.accent } else { pal.text };
        ui.label(RichText::new(label).strong().color(color));
        if let Some(n) = count.filter(|n| *n > 0) {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(n.to_string()).size(11.5).color(pal.text_dim));
            });
        }
    })
}

fn section(ui: &mut Ui, title: &str, count: usize, add: impl FnOnce(&mut Ui)) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    egui::CollapsingHeader::new(RichText::new(format!("{title}  ·  {count}")).size(12.0).strong().color(pal.text_dim))
        .id_salt(title)
        .default_open(true)
        .show(ui, add).header_response
}

fn header_menu(header: &egui::Response, actions: impl FnOnce(&mut Ui)) {
    header.context_menu(|ui| {
        actions(ui);
        if let Some(mut state) = egui::collapsing_header::CollapsingState::load(ui.ctx(), header.id) {
            ui.separator();
            if ui.button(if state.is_open() { "Collapse" } else { "Expand" }).clicked() {
                state.toggle(ui);
                state.store(ui.ctx());
            }
        }
    });
}

fn folder_menu(header: &egui::Response, path: &str) {
    header_menu(header, |ui| {
        if ui.button("Copy Folder Path").clicked() {
            ui.ctx().copy_text(path.to_owned());
        }
    });
}

fn repository_menu(ui: &mut Ui, snap: &Snapshot, intents: &mut Vec<Intent>) {
    if ui.button("New Branch…").clicked() {
        intents.push(Intent::NewBranch { start: None });
    }
    if ui.add_enabled(!snap.head.unborn(), egui::Button::new("New Tag…")).clicked() {
        intents.push(Intent::NewTag { target: None });
    }
    if ui.button("Add Submodule…").clicked() { intents.push(Intent::EditSubmodule(None)); }
    super::stashes::create_button(ui, snap, intents);
    if ui.button("Add Remote…").clicked() {
        intents.push(Intent::AddRemote);
    }
    ui.separator();
    if ui.button("Refresh").clicked() {
        intents.push(Intent::Refresh);
    }
    if ui.button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Open Folder" }).clicked() {
        intents.push(Intent::Reveal(None));
    }
}

/// Group slash-separated names visually; actions always use the original ref object.
fn ref_tree(ui: &mut Ui, id: &str, root: &Path, names: &[&str], mut entry: impl FnMut(&mut Ui, usize, &str)) {
    ui.push_id(root, |ui| {
        super::files::show_with_folder_menu(ui, id, names, folder_menu, |ui, index| {
            entry(ui, index, super::split_path(names[index]).0);
        });
    });
}

pub fn ui(ui: &mut Ui, snap: &Snapshot, view: View, root: &Path, history_ref: Option<&str>, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    ui.spacing_mut().item_spacing.y = 1.0;
    // Register the background first so rows and headers own the click over their contents.
    ui.interact(ui.available_rect_before_wrap(), ui.make_persistent_id(("sidebar-background", root)), Sense::click())
        .context_menu(|ui| repository_menu(ui, snap, intents));
    let changes = nav(ui, "Changes", Some(snap.files.len()), view == View::Changes)
        .on_hover_text(crate::shortcuts::current(ui.ctx()).0.tip(crate::shortcuts::Command::Menu(crate::platform::Action::ShowChanges), "Stage and commit"));
    if changes.clicked() {
        intents.push(Intent::ShowView(View::Changes));
    }
    changes.context_menu(|ui| {
        if ui.button("Show Changes").clicked() {
            intents.push(Intent::ShowView(View::Changes));
        }
        if ui.button("Refresh").clicked() {
            intents.push(Intent::Refresh);
        }
        ui.separator();
        super::stashes::create_button(ui, snap, intents);
        let resolved = snap.conflicts().next().is_none();
        if ui.add_enabled(resolved && snap.files.iter().any(FileStatus::stageable), egui::Button::new("Stage All")).clicked() {
            intents.push(Intent::StageAll);
        }
        if ui.add_enabled(resolved && snap.files.iter().any(FileStatus::staged), egui::Button::new("Unstage All")).clicked() {
            intents.push(Intent::UnstageAll);
        }
    });
    let stashes = nav(ui, "Stashes", Some(snap.stashes.len()), view == View::Stashes)
        .on_hover_text("Save and restore local work");
    if stashes.clicked() { intents.push(Intent::ShowView(View::Stashes)); }
    stashes.context_menu(|ui| {
        if ui.button("Show Stashes").clicked() { intents.push(Intent::ShowView(View::Stashes)); }
        super::stashes::create_button(ui, snap, intents);
        if let Some(latest) = snap.stashes.first() {
            ui.separator();
            ui.menu_button("Latest Stash", |ui| {
                ui.label(&latest.message);
                super::stashes::actions(ui, snap, latest, intents);
            });
        }
        if ui.button("Refresh").clicked() { intents.push(Intent::Refresh); }
    });
    ui.add_space(10.0);

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let current = snap.current_branch().unwrap_or("HEAD").to_owned();
        let locals: Vec<&Branch> = snap.local_branches().collect();
        let header = section(ui, "Branches", locals.len(), |ui| {
            if locals.is_empty() {
                ui.label(RichText::new(if snap.head.unborn() { "No commits yet" } else { "None" }).color(pal.text_dim));
            }
            let names: Vec<&str> = locals.iter().map(|b| b.name.as_str()).collect();
            ref_tree(ui, "local-branches", root, &names, |ui, index, label| {
                let b = locals[index];
                let reference = format!("refs/heads/{}", b.name);
                let selected = view == View::History && history_ref == Some(reference.as_str());
                let sense = if b.head { Sense::click() } else { Sense::click_and_drag() };
                let r = row_with_sense(ui, &reference, selected, sense, |ui| {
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
                    intents.push(Intent::ShowHistoryRef(Some(reference.clone())));
                }
                r.context_menu(|ui| {
                    if ui.button("Show History").clicked() {
                        intents.push(Intent::ShowHistoryRef(Some(reference)));
                    }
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
        header_menu(&header, |ui| {
            if ui.button("New Branch…").clicked() {
                intents.push(Intent::NewBranch { start: None });
            }
        });
        ui.add_space(8.0);

        let remotes: Vec<&Branch> = snap.remote_branches().collect();
        if !remotes.is_empty() {
            let header = section(ui, "Remote branches", remotes.len(), |ui| {
                let names: Vec<&str> = remotes.iter().map(|b| b.name.as_str()).collect();
                ref_tree(ui, "remote-branches", root, &names, |ui, index, label| {
                    let b = remotes[index];
                    let reference = format!("refs/remotes/{}", b.name);
                    let selected = view == View::History && history_ref == Some(reference.as_str());
                    let r = row_with_sense(ui, &reference, selected, Sense::click_and_drag(), |ui| {
                        ui.add(egui::Label::new(RichText::new(label).color(pal.text)).truncate().selectable(false));
                    })
                    .on_hover_text(format!("{}\n{}\n{}\nClick to view history. Double-click to check out.\nDrag onto the current branch to merge.", b.name, b.subject, b.oid));
                    branch_drag(ui, &r, b, root, intents);
                    if r.double_clicked() {
                        intents.push(Intent::CheckoutRemote(b.clone()));
                    } else if r.clicked() {
                        intents.push(Intent::ShowHistoryRef(Some(reference.clone())));
                    }
                    r.context_menu(|ui| {
                        if ui.button("Show History").clicked() {
                            intents.push(Intent::ShowHistoryRef(Some(reference)));
                        }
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
            header_menu(&header, |ui| {
                if ui.add_enabled(!snap.remotes.is_empty(), egui::Button::new("Fetch All Remotes")).clicked() {
                    intents.push(Intent::Fetch);
                }
            });
            ui.add_space(8.0);
        }

        let header = section(ui, "Tags", snap.tags.len(), |ui| {
            if snap.tags.is_empty() {
                ui.label(RichText::new("None").color(pal.text_dim));
            }
            let names: Vec<&str> = snap.tags.iter().map(|t| t.name.as_str()).collect();
            ref_tree(ui, "tags", root, &names, |ui, index, label| {
                let t = &snap.tags[index];
                let reference = format!("refs/tags/{}", t.name);
                let selected = view == View::History && history_ref == Some(reference.as_str());
                let r = row(ui, &reference, selected, |ui| {
                    ui.label(RichText::new("🏷").size(11.0).color(pal.text_dim));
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
                    intents.push(Intent::ShowHistoryRef(Some(reference.clone())));
                }
                r.context_menu(|ui| {
                    if ui.button("Show History").clicked() {
                        intents.push(Intent::ShowHistoryRef(Some(reference)));
                    }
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
        header_menu(&header, |ui| {
            if ui.add_enabled(!snap.head.unborn(), egui::Button::new("New Tag…")).clicked() {
                intents.push(Intent::NewTag { target: None });
            }
            if ui.add_enabled(!snap.tags.is_empty() && !snap.remotes.is_empty(), egui::Button::new("Push All Tags")).clicked() {
                intents.push(Intent::PushAllTags);
            }
        });
        ui.add_space(8.0);

        let header = section(ui, "Submodules", snap.submodules.len(), |ui| {
            for module in &snap.submodules {
                let status = super::submodules::status(snap, module);
                let key = format!("submodule/{}/{}", root.display(), module.path);
                let response = row(ui, &key, false, |ui| {
                    let color = if status == "Clean" { pal.text_dim } else { pal.accent };
                    ui.label(RichText::new("●").size(9.0).color(color));
                    if status != "Clean" {
                        let badge = if module.checkout.is_none() { "Init" } else { status.split(" · ").next().unwrap_or("") };
                        ui.label(RichText::new(badge).size(11.0).color(color));
                    }
                    ui.add(egui::Label::new(&module.path).truncate().selectable(false));
                }).on_hover_text(format!("{}\n{}\n{}", module.path, crate::git::redact(&module.url), status));
                if response.clicked() {
                    intents.push(Intent::OpenSubmodule(module.path.clone()));
                }
                response.context_menu(|ui| {
                    super::submodules::open(ui, module, intents);
                    super::submodules::manage(ui, module, intents);
                    ui.separator();
                    if ui.button("Copy Path").clicked() { intents.push(Intent::Copy(module.path.clone())); }
                    if ui.button("Copy URL").clicked() { intents.push(Intent::Copy(module.url.clone())); }
                });
            }
            if ui.small_button("+ Add Submodule…").clicked() { intents.push(Intent::EditSubmodule(None)); }
        });
        header_menu(&header, |ui| {
            if ui.button("Add Submodule…").clicked() { intents.push(Intent::EditSubmodule(None)); }
        });
        ui.add_space(6.0);
        let header = section(ui, "Remotes", snap.remotes.len(), |ui| {
            for remote in &snap.remotes {
                let r = row(ui, &remote.name, false, |ui| {
                    ui.label(RichText::new(&remote.name).color(pal.text));
                    ui.add(
                        egui::Label::new(RichText::new(crate::git::redact(&remote.url)).size(11.0).color(pal.text_dim))
                            .truncate()
                            .selectable(false),
                    );
                })
                .on_hover_text(crate::git::redact(&remote.url));
                r.context_menu(|ui| {
                    if ui.button("Edit Remote URL…").clicked() {
                        intents.push(Intent::EditRemote(remote.clone()));
                    }
                    ui.separator();
                    if ui.button("Copy Name").clicked() {
                        intents.push(Intent::Copy(remote.name.clone()));
                    }
                    if ui.button("Copy URL").clicked() {
                        intents.push(Intent::Copy(remote.url.clone()));
                    }
                    ui.separator();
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
        header_menu(&header, |ui| {
            if ui.button("Add Remote…").clicked() {
                intents.push(Intent::AddRemote);
            }
            if ui.add_enabled(!snap.remotes.is_empty(), egui::Button::new("Fetch All Remotes")).clicked() {
                intents.push(Intent::Fetch);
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
        Branch { name: name.into(), remote: name.starts_with("origin/"), upstream_ref: None, upstream: None,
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
                    let response = row_with_sense(ui, &b.name, false, sense, |ui| { ui.add(egui::Label::new(&b.name).selectable(false)); });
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
            submodules: vec![], stashes: vec![], history_scope: crate::git::repo::HistoryScope::Head, merge_msg: None,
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
    fn right_click_opens_only_the_target_menu_and_waits_for_a_choice() {
        let snap = Snapshot {
            head: crate::git::parse::Head::default(), files: Vec::new(), unchanged: Vec::new(),
            branches: vec![branch("main", true), branch("feature/api/login", false), branch("feature/web/login", false)],
            tags: Vec::new(), remotes: vec![crate::git::parse::Remote { name: "upstream".into(), url: "../old repo".into() }],
            state: crate::git::repo::RepoState::Normal, log: Vec::new(),
            submodules: vec![crate::git::submodule::Submodule {
                path: "vendor/lib".into(), index: "abc".into(), checkout: Some("abc".into()), ..Default::default()
            }], stashes: vec![], history_scope: crate::git::repo::HistoryScope::Head, merge_msg: None,
        };
        for (target, item) in [
            ("Submodules", "Add Submodule…"), ("vendor/lib", "Edit Submodule…"),
            ("login", "Show History"), ("web", "Collapse"), ("Branches", "New Branch…"),
            ("Changes", "Show Changes"), ("Stashes", "Show Stashes"), ("upstream", "Edit Remote URL…"), ("", "Add Remote…"),
        ] {
            let ctx = egui::Context::default();
            let mut time = 0.0;
            let mut draw = |events| {
                time += 0.2;
                let mut intents = Vec::new();
                let input = egui::RawInput { events, time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 840.0))),
                    ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| {
                    egui::Panel::left("sidebar").default_size(230.0).show(ui, |ui| {
                        super::ui(ui, &snap, View::Changes, Path::new("/repo"), None, &mut intents);
                    });
                });
                output.textures_delta.clear();
                let labels: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), egui::Rect::from_min_size(t.pos, t.galley.size()).center())),
                    _ => None,
                }).collect();
                (labels, intents)
            };
            let (labels, _) = draw(vec![]);
            let pos = if target.is_empty() { egui::pos2(60.0, 700.0) } else {
                labels.iter().rev().find(|(text, _)| text.starts_with(target)).unwrap().1
            };
            for pressed in [true, false] {
                let right = egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary,
                    pressed, modifiers: egui::Modifiers::NONE };
                assert!(draw(vec![egui::Event::PointerMoved(pos), right]).1.is_empty());
            }
            let (labels, _) = draw(vec![]);
            let choice = labels.iter().find(|(text, _)| text == item)
                .unwrap_or_else(|| panic!("Missing {item} on {target}: {labels:?}")).1;
            draw(vec![egui::Event::PointerMoved(choice), button(choice, true)]);
            let (_, intents) = draw(vec![button(choice, false)]);
            match target {
                "Submodules" => assert!(matches!(intents.as_slice(), [Intent::EditSubmodule(None)])),
                "vendor/lib" => assert!(matches!(intents.as_slice(), [Intent::EditSubmodule(Some(m))] if m.path == target)),
                "login" => assert!(matches!(intents.as_slice(), [Intent::ShowHistoryRef(Some(name))] if name == "refs/heads/feature/web/login")),
                "web" => assert_eq!(draw(vec![]).0.iter().filter(|(text, _)| text == "login").count(), 1),
                "Branches" => assert!(matches!(intents.as_slice(), [Intent::NewBranch { start: None }])),
                "Changes" => assert!(matches!(intents.as_slice(), [Intent::ShowView(View::Changes)])),
                "Stashes" => assert!(matches!(intents.as_slice(), [Intent::ShowView(View::Stashes)])),
                "upstream" => assert!(matches!(intents.as_slice(), [Intent::EditRemote(r)] if r == &snap.remotes[0])),
                _ => assert!(matches!(intents.as_slice(), [Intent::AddRemote])),
            }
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
            submodules: vec![], stashes: vec![], history_scope: crate::git::repo::HistoryScope::Head, merge_msg: None,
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
