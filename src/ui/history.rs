//! The History view: commit list, commit details, changed files and diff.

use egui::{Align2, Color32, FontId, Margin, RichText, Sense, Ui, pos2, vec2};

use super::{DiffSettings, file_row};
use crate::app::{Intent, Repo, Selection, ToolAvailability};
use crate::git::parse::Commit;
use crate::theme::Palette;

pub fn ui(
    ui: &mut Ui,
    repo: &mut Repo,
    diff: &mut DiffSettings,
    all_branches: &mut bool,
    tools: ToolAvailability,
    intents: &mut Vec<Intent>,
) {
    let pal = crate::theme::palette(ui.ctx());
    let Some(snap) = repo.snap.clone() else { return };

    egui::Panel::left("commits")
        .resizable(true)
        .default_size(340.0)
        .size_range(260.0..=720.0)
        .frame(egui::Frame::new().fill(pal.bg))
        .show(ui, |ui| {
            egui::Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if ui.checkbox(all_branches, "All branches").on_hover_text("Show commits of every branch and tag").changed() {
                        intents.push(Intent::Refresh);
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut repo.history_filter)
                            .hint_text("Filter: message, author, hash")
                            .desired_width(f32::INFINITY),
                    );
                });
            });
            let filter = repo.history_filter.trim().to_lowercase();
            let commits: Vec<&Commit> = snap
                .log
                .iter()
                .filter(|c| {
                    filter.is_empty()
                        || c.subject.to_lowercase().contains(&filter)
                        || c.author.to_lowercase().contains(&filter)
                        || c.hash.starts_with(&filter)
                })
                .collect();
            if commits.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(if snap.log.is_empty() { "No commits yet" } else { "No matching commits" }).color(pal.text_dim));
                });
                return;
            }
            let current = snap.current_branch().unwrap_or("HEAD").to_owned();
            let remotes: Vec<String> = snap.remotes.iter().map(|r| format!("{}/", r.name)).collect();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 44.0, commits.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for c in &commits[range] {
                    let selected = repo.selected_commit.as_deref() == Some(c.hash.as_str());
                    let r = commit_row(ui, c, selected, &remotes, pal);
                    if r.clicked() {
                        intents.push(Intent::SelectCommit(c.hash.clone()));
                    }
                    r.context_menu(|ui| {
                        if ui.button("Copy Hash").clicked() {
                            intents.push(Intent::Copy(c.hash.clone()));
                        }
                        if ui.button("Copy Message").clicked() {
                            intents.push(Intent::Copy(c.subject.clone()));
                        }
                        ui.separator();
                        if ui.button("New Branch from Here…").clicked() {
                            intents.push(Intent::NewBranch { start: Some(c.hash.clone()) });
                        }
                        if ui.button("New Tag Here…").clicked() {
                            intents.push(Intent::NewTag { target: Some(c.hash.clone()) });
                        }
                        if ui.button(format!("Merge into {current}…")).clicked() {
                            intents.push(Intent::Merge(Some(c.hash.clone())));
                        }
                        ui.separator();
                        if ui.button("Check Out Commit…").clicked() {
                            intents.push(Intent::CheckoutCommit(c.hash.clone()));
                        }
                    });
                }
            });
        });

    egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(pal.bg)).show(ui, |ui| {
        let Some(detail) = repo.detail.clone() else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                if repo.selected_commit.is_some() {
                    ui.spinner();
                } else {
                    ui.label(RichText::new("Select a commit").color(pal.text_dim));
                }
            });
            return;
        };
        egui::Panel::top("commit-detail")
            .frame(egui::Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(14, 10)))
            .show(ui, |ui| {
                let (subject, body) = detail.message.split_once('\n').unwrap_or((&detail.message, ""));
                ui.add(egui::Label::new(RichText::new(subject).size(16.0).strong()).wrap());
                let body = body.trim();
                if !body.is_empty() {
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("commit-body").max_height(110.0).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(body).color(pal.text)).wrap().selectable(true));
                    });
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&detail.author).color(pal.text_dim));
                    ui.label(RichText::new("·").color(pal.text_dim));
                    ui.label(RichText::new(&detail.date).color(pal.text_dim));
                    ui.label(RichText::new("·").color(pal.text_dim));
                    if ui
                        .add(egui::Button::new(RichText::new(&detail.hash[..detail.hash.len().min(10)]).monospace()).small())
                        .on_hover_text(format!("{}\nClick to copy", detail.hash))
                        .clicked()
                    {
                        intents.push(Intent::Copy(detail.hash.clone()));
                    }
                    if detail.parents.len() > 1 {
                        ui.label(RichText::new(format!("merge of {} parents", detail.parents.len())).color(pal.text_dim));
                    }
                    if detail.committer != detail.author {
                        ui.label(RichText::new(format!("· committed by {}", detail.committer)).color(pal.text_dim));
                    }
                });
            });
        egui::Panel::left("commit-files")
            .resizable(true)
            .default_size(210.0)
            .size_range(150.0..=480.0)
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(Margin::symmetric(6, 6)))
            .show(ui, |ui| {
                ui.label(RichText::new(format!("{} changed file{}", detail.files.len(), if detail.files.len() == 1 { "" } else { "s" }))
                    .size(12.5)
                    .strong()
                    .color(pal.text_dim));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for file in &detail.files {
                        let sel = Selection::CommitFile {
                            hash: detail.hash.clone(),
                            parent: detail.parents.first().cloned(),
                            file: file.clone(),
                        };
                        let selected = repo.selection.as_ref() == Some(&sel);
                        let label = match &file.orig {
                            Some(o) => format!("{} ← {}", file.path, super::split_path(o).0),
                            None => file.path.clone(),
                        };
                        let r = file_row(ui, file.status, &label, selected, ui.available_width());
                        if r.clicked() {
                            intents.push(Intent::Select(sel.clone()));
                        }
                        r.context_menu(|ui| {
                            if ui.add_enabled(tools.diff, egui::Button::new("Open in External Diff")).clicked() {
                                intents.push(Intent::ExternalDiff(sel.clone()));
                            }
                            if ui.button("Copy Path").clicked() {
                                intents.push(Intent::Copy(file.path.clone()));
                            }
                        });
                    }
                });
            });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let Some(sel) = repo.selection.clone() else { return };
            match &mut repo.diff {
                Some(view) => view.ui(ui, diff, |ui| {
                    let (name, _) = super::split_path(sel.path());
                    ui.label(RichText::new(name).strong()).on_hover_text(sel.path());
                    ui.add_space(6.0);
                    if ui
                        .add_enabled(tools.diff, egui::Button::new("External Diff"))
                        .on_disabled_hover_text("Choose an external diff tool in Preferences")
                        .clicked()
                    {
                        intents.push(Intent::ExternalDiff(sel.clone()));
                    }
                    ui.add_space(6.0);
                }),
                None => {
                    ui.add_space(60.0);
                    ui.vertical_centered(|ui| match &repo.diff_error {
                        Some(e) => {
                            ui.label(RichText::new(e).color(pal.del_fg));
                        }
                        None => {
                            ui.spinner();
                        }
                    });
                }
            }
        });
    });
}

fn commit_row(ui: &mut Ui, c: &Commit, selected: bool, remotes: &[String], pal: &Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let p = ui.painter_at(rect);
    if selected {
        p.rect_filled(rect, 0.0, pal.accent_bg);
    } else if response.hovered() || response.context_menu_opened() {
        p.rect_filled(rect, 0.0, pal.hover);
    }
    p.hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, pal.border.gamma_multiply(0.5)));
    let mut x = rect.left() + 10.0;
    let top = rect.top() + 13.0;
    for r in &c.refs {
        let (text, fg, bg) = ref_style(r, remotes, pal);
        let galley = p.layout_no_wrap(text, FontId::proportional(11.0), fg);
        let w = galley.size().x + 10.0;
        if x + w > rect.right() - 80.0 {
            break;
        }
        let badge = egui::Rect::from_min_size(pos2(x, top - 8.0), vec2(w, 16.0));
        p.rect_filled(badge, 4.0, bg);
        p.galley(pos2(x + 5.0, top - galley.size().y / 2.0), galley, fg);
        x += w + 4.0;
    }
    let subject = p.layout(
        c.subject.clone(),
        FontId::proportional(13.0),
        pal.text,
        (rect.right() - x - 10.0).max(20.0),
    );
    // Single line: clip what does not fit.
    let clip = egui::Rect::from_min_max(pos2(x, rect.top()), pos2(rect.right() - 8.0, rect.top() + 22.0));
    p.with_clip_rect(clip).galley(pos2(x, top - 8.0), subject, pal.text);
    let meta = format!("{}  ·  {}  ·  {}", c.short, c.author, c.relative);
    p.with_clip_rect(rect.shrink2(vec2(8.0, 0.0))).text(
        pos2(rect.left() + 10.0, rect.top() + 31.0),
        Align2::LEFT_CENTER,
        meta,
        FontId::proportional(11.5),
        pal.text_dim,
    );
    response.on_hover_text(format!("{}\n{} <{}>\n{}", c.subject, c.author, c.email, c.date))
}

/// Badge text and colours for a decoration like `HEAD -> main`, `origin/x`, `tag: v1`.
fn ref_style(r: &str, remotes: &[String], pal: &Palette) -> (String, Color32, Color32) {
    if let Some(branch) = r.strip_prefix("HEAD -> ") {
        (branch.to_owned(), Color32::WHITE, pal.accent)
    } else if r == "HEAD" {
        ("HEAD".into(), Color32::WHITE, pal.conflict)
    } else if let Some(tag) = r.strip_prefix("tag: ") {
        (format!("⚑ {tag}"), pal.conflict, pal.conflict_bg)
    } else if remotes.iter().any(|prefix| r.starts_with(prefix.as_str())) {
        (r.to_owned(), pal.text_dim, pal.toolbar)
    } else {
        (r.to_owned(), pal.accent, pal.accent_bg)
    }
}
