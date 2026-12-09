//! Left sidebar: views, branches, tags and remotes.

use egui::{Align, Layout, RichText, Sense, Ui, vec2};

use crate::app::{Intent, View};
use crate::git::parse::Branch;
use crate::git::repo::Snapshot;

/// A full-width row; returns its response for clicks and context menus.
fn row(ui: &mut Ui, selected: bool, contents: impl FnOnce(&mut Ui)) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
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
        .show_unindented(ui, add);
}

pub fn ui(ui: &mut Ui, snap: &Snapshot, view: View, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    ui.spacing_mut().item_spacing.y = 1.0;
    let changes = snap.files.len();
    if nav(ui, "Changes", Some(changes), view == View::Changes)
        .on_hover_text(format!("Stage and commit  ({}1)", super::cmd()))
        .clicked()
    {
        intents.push(Intent::ShowView(View::Changes));
    }
    if nav(ui, "History", None, view == View::History)
        .on_hover_text(format!("Commits on this branch  ({}2)", super::cmd()))
        .clicked()
    {
        intents.push(Intent::ShowView(View::History));
    }
    ui.add_space(10.0);

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let current = snap.current_branch().unwrap_or("HEAD").to_owned();
        let locals: Vec<&Branch> = snap.local_branches().collect();
        section(ui, "Branches", locals.len(), |ui| {
            if locals.is_empty() {
                ui.label(RichText::new(if snap.head.unborn() { "No commits yet" } else { "None" }).color(pal.text_dim));
            }
            for b in locals {
                let r = row(ui, false, |ui| {
                    let (mark, color) = if b.head { ("●", pal.accent) } else { (" ", pal.text) };
                    ui.label(RichText::new(mark).size(9.0).color(pal.accent));
                    let mut name = RichText::new(&b.name).color(color);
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
                    Some(up) => format!("{}\n{} · tracking {up}", b.subject, b.oid),
                    None => format!("{}\n{} · not published", b.subject, b.oid),
                };
                let r = r.on_hover_text(tip);
                if r.double_clicked() && !b.head {
                    intents.push(Intent::Checkout(b.name.clone()));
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
            }
            ui.add_space(2.0);
            if ui.small_button("+ New Branch…").clicked() {
                intents.push(Intent::NewBranch { start: None });
            }
        });
        ui.add_space(8.0);

        let remotes: Vec<&Branch> = snap.remote_branches().collect();
        if !remotes.is_empty() {
            section(ui, "Remote branches", remotes.len(), |ui| {
                for b in remotes {
                    let r = row(ui, false, |ui| {
                        ui.add(egui::Label::new(RichText::new(&b.name).color(pal.text)).truncate().selectable(false));
                    })
                    .on_hover_text(format!("{}\n{}", b.subject, b.oid));
                    if r.double_clicked() {
                        intents.push(Intent::CheckoutRemote(b.clone()));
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
                }
            });
            ui.add_space(8.0);
        }

        section(ui, "Tags", snap.tags.len(), |ui| {
            if snap.tags.is_empty() {
                ui.label(RichText::new("None").color(pal.text_dim));
            }
            for t in &snap.tags {
                let r = row(ui, false, |ui| {
                    ui.label(RichText::new("⚑").size(11.0).color(pal.text_dim));
                    ui.add(egui::Label::new(RichText::new(&t.name).color(pal.text)).truncate().selectable(false));
                })
                .on_hover_text(format!(
                    "{}\n{} · {}",
                    t.subject,
                    t.oid,
                    if t.annotated { "annotated" } else { "lightweight" }
                ));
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
            }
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
    #[test]
    fn track_badges() {
        assert_eq!(super::track_badge("ahead 2, behind 1"), "↑2 ↓1");
        assert_eq!(super::track_badge("gone"), "gone");
        assert_eq!(super::track_badge(""), "");
    }
}
