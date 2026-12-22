//! Saved work shares History's read-only file and diff panes.
use crate::app::{Intent, Repo};
use crate::git::{repo::Snapshot, stash::Stash};
use egui::{Align2, FontId, RichText, Sense, Ui, vec2};

pub fn create_button(ui: &mut Ui, snap: &Snapshot, intents: &mut Vec<Intent>) {
    if ui
        .add_enabled(snap.can_stash(), egui::Button::new("Stash Changes…"))
        .on_disabled_hover_text("Requires local changes, a first commit and no conflicts or operation in progress.")
        .clicked()
    {
        intents.push(Intent::NewStash(Vec::new()));
    }
}

pub fn actions(ui: &mut Ui, snap: &Snapshot, stash: &Stash, intents: &mut Vec<Intent>) {
    for (label, remove, tip) in [
        ("Apply…", false, "Restore changes and keep the stash"),
        ("Apply & Delete…", true, "Delete only if the changes apply successfully"),
    ] {
        if ui
            .add_enabled(snap.can_apply_stash(), egui::Button::new(label))
            .on_hover_text(tip)
            .on_disabled_hover_text("Finish the current operation and resolve conflicts first.")
            .clicked()
        {
            intents.push(Intent::ApplyStash(stash.clone(), remove));
        }
    }
    if ui.button(RichText::new("Delete Stash…").color(crate::theme::palette(ui.ctx()).del_fg)).clicked() {
        intents.push(Intent::DeleteStash(stash.clone()));
    }
}

/// Only expose actions for a preview still visible in the filtered list.
pub fn list(ui: &mut Ui, repo: &mut Repo, snap: &Snapshot, intents: &mut Vec<Intent>) -> bool {
    let pal = crate::theme::palette(ui.ctx());
    egui::Frame::new().fill(pal.panel).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.strong(format!("Stashes · {}", snap.stashes.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| create_button(ui, snap, intents));
        });
        ui.add(
            egui::TextEdit::singleline(&mut repo.stash_filter)
                .hint_text("Filter by message, branch or hash")
                .desired_width(f32::INFINITY),
        );
    });
    let query = repo.stash_filter.trim().to_lowercase();
    let entries: Vec<_> = snap
        .stashes
        .iter()
        .filter(|s| {
            query.is_empty()
                || s.message.to_lowercase().contains(&query)
                || s.hash.starts_with(&query)
                || s.key.contains(&query)
        })
        .collect();
    if entries.is_empty() {
        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            if snap.stashes.is_empty() {
                ui.strong("No stashes yet");
                super::hint(ui, "Save unfinished changes locally and restore them later.");
            } else {
                super::hint(ui, "No matching stashes");
            }
        });
        return false;
    }
    let visible = entries.iter().any(|s| Some(&s.hash) == repo.selected_commit.as_ref());
    if !visible {
        intents.push(Intent::SelectCommit(entries[0].hash.clone()));
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("stashes").auto_shrink([false, false]).show_rows(
        ui,
        50.0,
        entries.len(),
        |ui, range| {
            for &stash in &entries[range] {
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 50.0));
                let id = ui.make_persistent_id((&repo.root, &stash.hash, &stash.key));
                let response = ui.interact(rect, id, Sense::click()).on_hover_text(&stash.message);
                let p = ui.painter_at(rect);
                if repo.selected_commit.as_ref() == Some(&stash.hash) {
                    p.rect_filled(rect, 0.0, pal.accent_bg);
                } else if response.hovered() || response.context_menu_opened() {
                    p.rect_filled(rect, 0.0, pal.hover);
                }
                p.hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, pal.border));
                let (prefix, title) = stash.message.split_once(": ").unwrap_or(("", &stash.message));
                let p = p.with_clip_rect(rect.shrink(6.0));
                p.text(rect.min + vec2(10.0, 15.0), Align2::LEFT_CENTER, title, FontId::proportional(14.0), pal.text);
                let meta = format!("{}  ·  {}  {}", stash.key, stash.date, prefix);
                p.text(rect.min + vec2(10.0, 34.0), Align2::LEFT_CENTER, meta, FontId::proportional(11.5), pal.text_dim);
                if response.clicked() {
                    intents.push(Intent::SelectCommit(stash.hash.clone()));
                }
                response.context_menu(|ui| {
                    actions(ui, snap, stash, intents);
                    ui.separator();
                    if ui.button("Copy Message").clicked() {
                        intents.push(Intent::Copy(stash.message.clone()));
                    }
                    if ui.button("Copy Hash").clicked() {
                        intents.push(Intent::Copy(stash.hash.clone()));
                    }
                });
            }
        },
    );
    visible
}
