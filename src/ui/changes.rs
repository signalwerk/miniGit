//! The Changes view: conflicts, unstaged and staged files, commit box and diff.

use egui::{Align, Layout, Margin, RichText, Ui, vec2};

use super::{DiffSettings, file_row, hint};
use crate::app::{Intent, Repo, Selection, ToolAvailability};
use crate::git::parse::{FileStatus, Kind};
use crate::git::repo::{RepoState, Resolution};

#[derive(Clone, Copy, PartialEq)]
enum Area {
    Conflict,
    Unstaged,
    Staged,
}

pub fn ui(ui: &mut Ui, repo: &mut Repo, diff: &mut DiffSettings, tools: ToolAvailability, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    let Some(snap) = repo.snap.clone() else { return };

    egui::Panel::left("files")
        .resizable(true)
        .default_size(320.0)
        .size_range(240.0..=640.0)
        .frame(egui::Frame::new().fill(pal.bg))
        .show(ui, |ui| {
            egui::Panel::bottom("commit-box")
                .frame(egui::Frame::new().fill(pal.panel).inner_margin(Margin::same(10)))
                .show(ui, |ui| commit_box(ui, repo, &snap, intents));
            egui::CentralPanel::no_frame()
                .frame(egui::Frame::new().inner_margin(Margin::symmetric(6, 6)))
                .show(ui, |ui| file_lists(ui, repo, &snap.files, tools, intents));
        });

    egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(pal.bg)).show(ui, |ui| {
        if snap.state != RepoState::Normal {
            state_banner(ui, snap.state, snap.conflicts().count(), intents);
        }
        let Some(sel) = repo.selection.clone() else {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                if snap.files.is_empty() {
                    ui.label(RichText::new("✔").size(34.0).color(pal.add_fg));
                    ui.label(RichText::new("No local changes").size(18.0).strong());
                    ui.add_space(4.0);
                    let last = snap.log.first().map(|c| format!("Last commit: {} · {}", c.subject, c.relative));
                    ui.label(RichText::new(last.unwrap_or_else(|| "Create files in this folder to get started.".into())).color(pal.text_dim));
                } else {
                    ui.label(RichText::new("Select a file to see its changes").color(pal.text_dim));
                }
            });
            return;
        };
        match &mut repo.diff {
            Some(view) => {
                let file = repo.snap.as_ref().and_then(|s| s.files.iter().find(|f| f.path == sel.path()).cloned());
                view.ui(ui, diff, |ui| diff_actions(ui, &sel, file, tools, intents));
            }
            None => {
                ui.add_space(60.0);
                ui.vertical_centered(|ui| match &repo.diff_error {
                    Some(e) => {
                        ui.label(RichText::new("Could not load the file").strong().color(pal.del_fg));
                        ui.label(RichText::new(e).color(pal.text_dim));
                    }
                    None => {
                        ui.spinner();
                    }
                });
            }
        }
    });
}

fn state_banner(ui: &mut Ui, state: RepoState, conflicts: usize, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    egui::Frame::new().fill(pal.conflict_bg).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("⚠ {}", state.label())).strong().color(pal.conflict));
            let text = if conflicts > 0 {
                format!("Resolve {conflicts} conflicted file{} — then commit to finish.", if conflicts == 1 { "" } else { "s" })
            } else if state == RepoState::Merging {
                "All conflicts resolved. Commit to finish the merge.".to_owned()
            } else {
                "All conflicts resolved. Continue to finish.".to_owned()
            };
            ui.label(RichText::new(text).color(pal.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Abort…").on_hover_text("Go back to the state before it started").clicked() {
                    intents.push(Intent::AbortOp);
                }
            });
        });
    });
}

fn diff_actions(ui: &mut Ui, sel: &Selection, file: Option<FileStatus>, tools: ToolAvailability, intents: &mut Vec<Intent>) {
    let (name, _) = super::split_path(sel.path());
    ui.label(RichText::new(name).strong()).on_hover_text(sel.path());
    ui.add_space(6.0);
    match (sel, file) {
        (Selection::Conflict(_), Some(f)) => {
            if ui
                .add_enabled(tools.merge, egui::Button::new("Open in Merge Tool"))
                .on_hover_text("Resolve in the merge tool chosen in Preferences")
                .on_disabled_hover_text("Choose a merge tool in Preferences")
                .clicked()
            {
                intents.push(Intent::MergeTool(f.clone()));
            }
            if ui.button("Use Ours").on_hover_text("Keep the version from the current branch").clicked() {
                intents.push(Intent::Resolve(f.clone(), Resolution::Ours));
            }
            if ui.button("Use Theirs").on_hover_text("Take the version being merged in").clicked() {
                intents.push(Intent::Resolve(f.clone(), Resolution::Theirs));
            }
            if ui.button("Mark Resolved").on_hover_text("Stage the file as it is in the working tree").clicked() {
                intents.push(Intent::Resolve(f, Resolution::AsIs));
            }
        }
        (Selection::Unstaged(path), Some(f)) => {
            if ui.button("Stage").clicked() {
                intents.push(Intent::Stage(vec![path.clone()]));
            }
            if ui.button("Discard…").clicked() {
                intents.push(Intent::Discard(f));
            }
        }
        (Selection::Staged(path), Some(_)) if ui.button("Unstage").clicked() => {
            intents.push(Intent::Unstage(vec![path.clone()]));
        }
        _ => {}
    }
    if !matches!(sel, Selection::Conflict(_))
        && ui
            .add_enabled(tools.diff, egui::Button::new("External Diff"))
            .on_hover_text("Open in the diff tool chosen in Preferences")
            .on_disabled_hover_text("Choose an external diff tool in Preferences")
            .clicked()
    {
        intents.push(Intent::ExternalDiff(sel.clone()));
    }
    ui.add_space(6.0);
}

fn header(ui: &mut Ui, title: &str, count: usize, action: Option<(&str, Intent)>, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(24.0);
        ui.label(RichText::new(title).strong().size(12.5).color(pal.text_dim));
        ui.label(RichText::new(count.to_string()).size(11.5).color(pal.text_dim));
        if let Some((label, intent)) = action
            && count > 0
        {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button(label).clicked() {
                    intents.push(intent);
                }
            });
        }
    });
}

fn file_lists(ui: &mut Ui, repo: &Repo, files: &[FileStatus], tools: ToolAvailability, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    let conflicts: Vec<&FileStatus> = files.iter().filter(|f| f.kind == Kind::Conflict).collect();
    let unstaged: Vec<&FileStatus> = files.iter().filter(|f| f.unstaged()).collect();
    let staged: Vec<&FileStatus> = files.iter().filter(|f| f.staged()).collect();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        if !conflicts.is_empty() {
            header(ui, "Conflicts", conflicts.len(), None, intents);
            for f in &conflicts {
                file_entry(ui, repo, f, Area::Conflict, tools, intents);
            }
            ui.add_space(8.0);
        }
        header(ui, "Unstaged", unstaged.len(), Some(("Stage All", Intent::StageAll)), intents);
        if unstaged.is_empty() {
            hint(ui, "  No unstaged changes");
        }
        for f in &unstaged {
            file_entry(ui, repo, f, Area::Unstaged, tools, intents);
        }
        ui.add_space(8.0);
        header(ui, "Staged", staged.len(), Some(("Unstage All", Intent::UnstageAll)), intents);
        if staged.is_empty() {
            ui.label(RichText::new("  Stage files to include them in the next commit").size(12.0).color(pal.text_dim));
        }
        for f in &staged {
            file_entry(ui, repo, f, Area::Staged, tools, intents);
        }
    });
}

fn file_entry(ui: &mut Ui, repo: &Repo, f: &FileStatus, area: Area, tools: ToolAvailability, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    let sel = match area {
        Area::Conflict => Selection::Conflict(f.path.clone()),
        Area::Unstaged => Selection::Unstaged(f.path.clone()),
        Area::Staged => Selection::Staged(f.path.clone()),
    };
    let code = match area {
        Area::Conflict => 'U',
        Area::Unstaged => f.unstaged_code(),
        Area::Staged => f.staged_code(),
    };
    let selected = repo.selection.as_ref() == Some(&sel);
    let width = ui.available_width();
    let label = match (&f.orig, area) {
        (Some(orig), Area::Staged) => format!("{} ← {}", f.path, super::split_path(orig).0),
        _ => f.path.clone(),
    };
    let response = file_row(ui, code, &label, selected, width);
    let response = if area == Area::Conflict { response.on_hover_text(f.conflict_label()) } else { response };

    // Quick stage / unstage button on hover.
    let quick = match area {
        Area::Unstaged => Some(("+", "Stage", Intent::Stage(vec![f.path.clone()]))),
        Area::Staged => Some(("−", "Unstage", Intent::Unstage(vec![f.path.clone()]))),
        Area::Conflict => None,
    };
    let mut quick_clicked = false;
    if let Some((icon, tip, intent)) = quick
        && ui.rect_contains_pointer(response.rect)
    {
        let rect = egui::Rect::from_center_size(response.rect.right_center() - vec2(14.0, 0.0), vec2(20.0, 18.0));
        let button = egui::Button::new(RichText::new(icon).strong().color(pal.accent)).fill(pal.panel);
        if ui.put(rect, button).on_hover_text(tip).clicked() {
            intents.push(intent);
            quick_clicked = true;
        }
    }
    if response.clicked() && !quick_clicked {
        intents.push(Intent::Select(sel.clone()));
    }
    if response.double_clicked() {
        match area {
            Area::Unstaged => intents.push(Intent::Stage(vec![f.path.clone()])),
            Area::Staged => intents.push(Intent::Unstage(vec![f.path.clone()])),
            Area::Conflict if tools.merge => intents.push(Intent::MergeTool(f.clone())),
            Area::Conflict => {}
        }
    }
    response.context_menu(|ui| {
        match area {
            Area::Conflict => {
                if ui.add_enabled(tools.merge, egui::Button::new("Open in Merge Tool")).clicked() {
                    intents.push(Intent::MergeTool(f.clone()));
                }
                if ui.button("Use Ours").clicked() {
                    intents.push(Intent::Resolve(f.clone(), Resolution::Ours));
                }
                if ui.button("Use Theirs").clicked() {
                    intents.push(Intent::Resolve(f.clone(), Resolution::Theirs));
                }
                if ui.button("Mark Resolved").clicked() {
                    intents.push(Intent::Resolve(f.clone(), Resolution::AsIs));
                }
            }
            Area::Unstaged => {
                if ui.button("Stage").clicked() {
                    intents.push(Intent::Stage(vec![f.path.clone()]));
                }
                if ui.add_enabled(tools.diff, egui::Button::new("Open in External Diff")).clicked() {
                    intents.push(Intent::ExternalDiff(sel.clone()));
                }
                if ui.button(RichText::new("Discard Changes…").color(pal.del_fg)).clicked() {
                    intents.push(Intent::Discard(f.clone()));
                }
            }
            Area::Staged => {
                if ui.button("Unstage").clicked() {
                    intents.push(Intent::Unstage(vec![f.path.clone()]));
                }
                if ui.add_enabled(tools.diff, egui::Button::new("Open in External Diff")).clicked() {
                    intents.push(Intent::ExternalDiff(sel.clone()));
                }
            }
        }
        ui.separator();
        if ui.button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Open Folder" }).clicked() {
            intents.push(Intent::Reveal(Some(f.path.clone())));
        }
        if ui.button("Copy Path").clicked() {
            intents.push(Intent::Copy(f.path.clone()));
        }
    });
}

fn commit_box(ui: &mut Ui, repo: &mut Repo, snap: &crate::git::repo::Snapshot, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    let staged = snap.files.iter().filter(|f| f.staged()).count();
    let unstaged = snap.files.iter().filter(|f| f.unstaged()).count();
    let conflicts = snap.conflicts().count();
    ui.add(
        egui::TextEdit::multiline(&mut repo.commit_msg)
            .hint_text("Commit message\n\nSummary in the first line, details below.")
            .desired_rows(4)
            .desired_width(f32::INFINITY)
            .font(egui::TextStyle::Body),
    );
    ui.add_space(6.0);
    let normal = snap.state == RepoState::Normal;
    if normal {
        let was = repo.amend;
        ui.add_enabled_ui(!snap.head.unborn(), |ui| {
            ui.checkbox(&mut repo.amend, "Amend last commit")
                .on_hover_text("Replace the last commit with the staged changes and this message");
        });
        if repo.amend && !was {
            intents.push(Intent::LoadAmendMessage);
        }
        ui.add_space(4.0);
    }
    let has_message = !repo.commit_msg.trim().is_empty();
    let branch = snap.current_branch().unwrap_or("detached HEAD");
    ui.horizontal(|ui| {
        let (label, intent, enabled) = if !normal {
            let label = match snap.state {
                RepoState::Merging => "Commit Merge".to_owned(),
                other => format!("Continue {}", other.label().replace(" in progress", "")),
            };
            (label, Intent::ContinueOp, conflicts == 0 && (has_message || snap.state != RepoState::Merging))
        } else if staged == 0 && unstaged > 0 && !repo.amend {
            (format!("Stage All & Commit to {branch}"), Intent::Commit { stage_all: true }, has_message)
        } else {
            let verb = if repo.amend { "Amend" } else { "Commit" };
            (format!("{verb} {staged} to {branch}"), Intent::Commit { stage_all: false }, has_message && (staged > 0 || repo.amend))
        };
        let width = ui.available_width();
        let button = egui::Button::new(RichText::new(label).strong().color(egui::Color32::WHITE))
            .fill(pal.accent)
            .min_size(vec2(width, 30.0));
        if ui
            .add_enabled(enabled, button)
            .on_hover_text(format!("{}↩", super::cmd()))
            .on_disabled_hover_text(if conflicts > 0 {
                "Resolve all conflicts first"
            } else if !has_message {
                "Enter a commit message"
            } else {
                "Stage changes to commit"
            })
            .clicked()
        {
            intents.push(intent);
        }
    });
}
