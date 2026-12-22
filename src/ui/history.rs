//! The History view: commit list, commit details, changed files and diff.

use egui::{Align2, Color32, FontId, Margin, RichText, Sense, Ui, pos2, vec2};

use super::diff_view::DiffMode;
use super::{file_row, files};
use crate::app::{Intent, Repo, Selection, ToolAvailability};
use crate::git::parse::{Commit, Direction};
use crate::theme::Palette;

pub fn ui(
    ui: &mut Ui,
    repo: &mut Repo,
    settings: &mut crate::app::Settings,
    tools: ToolAvailability,
    intents: &mut Vec<Intent>,
) {
    let crate::app::Settings { diff, files: lists, history_all: all_branches, .. } = settings;
    let pal = crate::theme::palette(ui.ctx());
    let Some(snap) = repo.snap.clone() else { return };
    let stashes = repo.view == crate::app::View::Stashes;
    let mut show_preview = true;
    let scope = repo.history_scope(*all_branches);
    let history_ready = snap.history_scope == scope;

    egui::Panel::left(crate::ui::window_id(ui.ctx(), "commits"))
        .resizable(true)
        .default_size(340.0)
        .size_range(260.0..=720.0)
        .frame(egui::Frame::new().fill(pal.bg))
        .show(ui, |ui| {
            if stashes {
                show_preview = super::stashes::list(ui, repo, &snap, intents);
                return;
            }
            egui::Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let title = match &scope {
                    crate::git::repo::HistoryScope::Reference(reference) => {
                        if let Some(name) = reference.strip_prefix("refs/tags/") { format!("Tag: {name}") }
                        else if let Some(name) = reference.strip_prefix("refs/heads/") { format!("Branch: {name}") }
                        else if let Some(name) = reference.strip_prefix("refs/remotes/") { format!("Remote branch: {name}") }
                        else { reference.clone() }
                    }
                    _ => "History".into(),
                };
                ui.label(RichText::new(title).strong());
                ui.horizontal(|ui| {
                    if ui.checkbox(all_branches, "All branches").on_hover_text("Show commits of every branch and tag").changed() {
                        intents.push(Intent::ShowHistoryRef(None));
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
                    history_ready && (filter.is_empty()
                        || c.subject.to_lowercase().contains(&filter)
                        || c.author.to_lowercase().contains(&filter)
                        || c.hash.starts_with(&filter))
                })
                .collect();
            if commits.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    if !history_ready { ui.spinner(); }
                    ui.label(RichText::new(if !history_ready { "Loading history…" } else if snap.log.is_empty() { "No commits yet" } else { "No matching commits" }).color(pal.text_dim));
                });
                return;
            }
            let current = snap.current_branch().unwrap_or("HEAD").to_owned();
            let remotes: Vec<String> = snap.remotes.iter().map(|r| format!("{}/", r.name)).collect();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 44.0, commits.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for c in &commits[range] {
                    let selected = repo.selected_commit.as_deref() == Some(c.hash.as_str());
                    let (r, context_tag) = commit_row(ui, c, selected, &remotes, pal);
                    if r.clicked() {
                        intents.push(Intent::SelectCommit(c.hash.clone()));
                    }
                    r.context_menu(|ui| {
                        if let Some(tag) = &context_tag
                            && ui.button("Copy Tag Name").clicked()
                        {
                            intents.push(Intent::Copy(tag.clone()));
                        }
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
        if !show_preview { return; }
        let Some(detail) = repo.detail.clone() else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                if repo.selected_commit.is_some() {
                    ui.spinner();
                } else {
                    ui.label(RichText::new(if stashes { "Select a stash to preview it" } else { "Select a commit" }).color(pal.text_dim));
                }
            });
            return;
        };
        egui::Panel::top(crate::ui::window_id(ui.ctx(), "commit-detail"))
            .frame(egui::Frame::new().fill(pal.panel).inner_margin(Margin::symmetric(14, 10)))
            .show(ui, |ui| {
                if stashes && let Some(entry) = snap.stashes.iter().find(|s| s.hash == detail.hash) {
                    ui.horizontal_wrapped(|ui| super::stashes::actions(ui, &snap, entry, intents));
                    ui.add_space(8.0);
                }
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
                    if !stashes && detail.parents.len() > 1 {
                        ui.label(RichText::new(format!("merge of {} parents", detail.parents.len())).color(pal.text_dim));
                    }
                    if detail.committer != detail.author {
                        ui.label(RichText::new(format!("· committed by {}", detail.committer)).color(pal.text_dim));
                    }
                });
            });
        let staged = Selection::showing_index(&detail, repo.selection.as_ref());
        let shown = if staged { &detail.stash_index } else { &detail.files };
        egui::Panel::left(crate::ui::window_id(ui.ctx(), "commit-files"))
            .resizable(true)
            .default_size(210.0)
            .size_range(150.0..=480.0)
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(Margin::symmetric(6, 6)))
            .show(ui, |ui| {
                if stashes && !detail.stash_index.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (index, label) in [(false, "Working tree"), (true, "Staged")] {
                            let next = Selection::preview(&detail, repo.selection.as_ref(), index);
                            if ui.add_enabled(next.is_some(), egui::Button::selectable(index == staged, label)).clicked()
                                && let Some(sel) = next
                            {
                                intents.push(Intent::Select(sel));
                            }
                        }
                    });
                }
                ui.label(RichText::new(format!("{} changed file{}", shown.len(), if shown.len() == 1 { "" } else { "s" }))
                    .size(12.5)
                    .strong()
                    .color(pal.text_dim));
                ui.checkbox(&mut lists.tree, "Tree view");
                ui.add_space(4.0);
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let paths: Vec<&str> = shown.iter().map(|f| f.path.as_str()).collect();
                    ui.push_id(&repo.root, |ui| files::show(ui, "commit-files", lists.tree, &paths, |ui, index, tree| {
                        let file = &shown[index];
                        let sel = Selection::from_detail(&detail, file, staged);
                        let selected = repo.selection.as_ref() == Some(&sel);
                        let path = if tree { super::split_path(&file.path).0 } else { &file.path };
                        let label = match &file.orig {
                            Some(o) => format!("{} ← {}", path, super::split_path(o).0),
                            None => path.to_owned(),
                        };
                        let r = file_row(ui, file.status, &label, selected, ui.available_width()).on_hover_text(&file.path);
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
                    }));
                });
            });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let Some(sel) = repo.selection.clone() else { return };
            match &mut repo.diff {
                Some(view) => {
                    view.ui(ui, diff, DiffMode::ReadOnly, |ui| {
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
                    });
                }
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

fn commit_row(ui: &mut Ui, c: &Commit, selected: bool, remotes: &[String], pal: &Palette) -> (egui::Response, Option<String>) {
    let tag_id = ui.id().with(("history-context-tag", &c.hash));
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    // Remember the tag under the initial right-click while the pointer moves into the menu.
    if response.secondary_clicked() { ui.ctx().data_mut(|data| data.remove_temp::<String>(tag_id)); }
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
        if response.secondary_clicked()
            && response.interact_pointer_pos().is_some_and(|pos| badge.contains(pos))
            && let Some(tag) = r.strip_prefix("tag: ")
        {
            ui.ctx().data_mut(|data| data.insert_temp(tag_id, tag.to_owned()));
        }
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
    let mut tooltip = format!("{}\n{} <{}>\n{}", c.subject, c.author, c.email, c.date);
    let mut meta_rect = rect.shrink2(vec2(8.0, 0.0));
    if let Some(direction) = c.direction {
        let (arrow, description) = match direction {
            Direction::Push => ("↑", "Outgoing commit · only on the local side"),
            Direction::Pull => ("↓", "Incoming commit · only on the upstream side"),
        };
        tooltip.push_str(&format!("\n{arrow} {description}"));
        p.text(pos2(meta_rect.right(), rect.top() + 31.0), Align2::RIGHT_CENTER, arrow, FontId::proportional(15.0), pal.text_dim);
        meta_rect.max.x -= 19.0;
    }
    p.with_clip_rect(meta_rect).text(
        pos2(rect.left() + 10.0, rect.top() + 31.0),
        Align2::LEFT_CENTER,
        meta,
        FontId::proportional(11.5),
        pal.text_dim,
    );
    let context_tag = ui.ctx().data(|data| data.get_temp::<String>(tag_id));
    (response.on_hover_text(tooltip), context_tag)
}

/// Badge text and colours for a decoration like `HEAD -> main`, `origin/x`, `tag: v1`.
fn ref_style(r: &str, remotes: &[String], pal: &Palette) -> (String, Color32, Color32) {
    if let Some(branch) = r.strip_prefix("HEAD -> ") {
        (branch.to_owned(), Color32::WHITE, pal.accent)
    } else if r == "HEAD" {
        ("HEAD".into(), Color32::WHITE, pal.conflict)
    } else if let Some(tag) = r.strip_prefix("tag: ") {
        (format!("🏷 {tag}"), pal.conflict, pal.conflict_bg)
    } else if remotes.iter().any(|prefix| r.starts_with(prefix.as_str())) {
        (r.to_owned(), pal.text_dim, pal.toolbar)
    } else {
        (r.to_owned(), pal.accent, pal.accent_bg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_context_keeps_the_exact_badge_name_until_another_right_click() {
        let ctx = egui::Context::default();
        let commit = Commit {
            direction: None, hash: "abcdef".into(), short: "abc".into(), parents: Vec::new(), author: "Test".into(),
            email: "test@example.com".into(), date: String::new(), relative: String::new(),
            refs: vec!["tag: releases/one".into(), "tag: releases/two".into()], subject: "Tagged commit".into(),
        };
        let draw = |events| {
            let mut tag = None;
            let mut output = ctx.run_ui(egui::RawInput { events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 100.0))),
                ..Default::default() }, |ui| {
                tag = commit_row(ui, &commit, false, &[], crate::theme::palette(&ctx)).1;
            });
            let badge_color = crate::theme::palette(&ctx).conflict_bg;
            let badges: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == badge_color => Some(rect.rect),
                _ => None,
            }).collect();
            output.textures_delta.clear();
            (badges, tag)
        };
        let (badges, _) = draw(vec![]);
        assert_eq!(badges.len(), 2);
        let click = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Secondary, modifiers: egui::Modifiers::NONE,
        };
        for (badge, name) in badges.iter().zip(["releases/one", "releases/two"]) {
            let pos = badge.center();
            draw(vec![egui::Event::PointerMoved(pos), click(pos, true)]);
            assert_eq!(draw(vec![click(pos, false)]).1.as_deref(), Some(name));
            assert_eq!(draw(vec![egui::Event::PointerMoved(pos2(500.0, 30.0))]).1.as_deref(), Some(name));
        }
        let subject = pos2(500.0, 13.0);
        draw(vec![egui::Event::PointerMoved(subject), click(subject, true)]);
        assert!(draw(vec![click(subject, false)]).1.is_none());
    }
}
