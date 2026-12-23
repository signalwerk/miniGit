//! The Changes view: one file tree/list with staging controls, commit box and diff.

use egui::{Align, Layout, Margin, RichText, Ui, vec2};

use super::diff_view::DiffMode;
use super::files::{self, FileListSettings};
use super::{DiffSettings, hint};
use crate::app::{Intent, Repo, Selection, ToolAvailability};
use crate::shortcuts::{self, Command};
use crate::git::parse::{FileStatus, Kind};
use crate::git::repo::{RepoState, Resolution};

mod navigation;
#[cfg(test)]
use navigation::focus_list;
use navigation::{FileNavigation, ListKey, ListRow};

pub fn ui(
    ui: &mut Ui,
    repo: &mut Repo,
    diff: &mut DiffSettings,
    lists: &mut FileListSettings,
    tools: ToolAvailability,
    intents: &mut Vec<Intent>,
) {
    let pal = crate::theme::palette(ui.ctx());
    let Some(snap) = repo.snap.clone() else { return };

    egui::Panel::left(crate::ui::window_id(ui.ctx(), "files")).resizable(true).default_size(320.0).size_range(240.0..=640.0).frame(egui::Frame::new().fill(pal.bg)).show(
        ui,
        |ui| {
            egui::Panel::bottom(crate::ui::window_id(ui.ctx(), "commit-box"))
                .frame(egui::Frame::new().fill(pal.panel).inner_margin(Margin::same(10)))
                .show(ui, |ui| commit_box(ui, repo, &snap, intents));
            egui::CentralPanel::no_frame()
                .frame(egui::Frame::new().inner_margin(Margin::symmetric(6, 6)))
                .show(ui, |ui| file_lists(ui, repo, lists, tools, intents));
        },
    );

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
                    let last = snap
                        .log
                        .iter()
                        .find(|c| snap.head.oid.as_deref() == Some(c.hash.as_str()))
                        .map(|c| format!("Last commit: {} · {}", c.subject, c.relative));
                    let fallback =
                        if snap.head.unborn() { "Create files in this folder to get started." } else { "Working tree is clean." };
                    ui.label(RichText::new(last.unwrap_or_else(|| fallback.into())).color(pal.text_dim));
                } else {
                    ui.label(RichText::new("Select a file to see its changes").color(pal.text_dim));
                }
            });
            return;
        };
        if let Some(module) = snap.submodules.iter().find(|m| m.path == sel.path()) {
            super::submodules::preview(ui, &snap, module, intents);
            return;
        }
        if let Some(file) = repo.file(sel.path()) && file.sub.is_some() {
            ui.label(format!("Removed submodule · {}", file.path));
            if file.staged() && ui.button("Unstage Removal").clicked() {
                intents.push(Intent::Unstage(vec![file.path.clone()]));
            }
            return;
        }
        match &mut repo.diff {
            Some(view) => {
                let file = snap.files.iter().find(|f| f.path == sel.path());
                let editable = matches!(sel, Selection::Unstaged(_)) && file.is_some_and(FileStatus::unstaged);
                let mode = if editable { DiffMode::EditLines } else { DiffMode::ReadOnly };
                let selected = view.has_selection();
                if let Some(action) = view.ui(ui, diff, mode, |ui| diff_actions(ui, &sel, file.cloned(), selected, tools, intents))
                    && let Some(file) = file
                {
                    intents.push(Intent::EditLines(Box::new(view.edit(file, action))));
                }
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

fn diff_actions(ui: &mut Ui, sel: &Selection, file: Option<FileStatus>, selected: bool, tools: ToolAvailability, intents: &mut Vec<Intent>) {
    let (name, _) = super::split_path(sel.path());
    ui.label(RichText::new(name).strong()).on_hover_text(sel.path());
    ui.add_space(6.0);
    if matches!(sel, Selection::Unchanged(_)) {
        hint(ui, "Unchanged · Working tree");
    }
    if let Some(f) = &file
        && f.staged()
        && f.unstaged()
    {
        if ui.selectable_label(matches!(sel, Selection::Unstaged(_)), "Unstaged").clicked() {
            intents.push(Intent::Select(Selection::Unstaged(f.path.clone())));
        }
        if ui.selectable_label(matches!(sel, Selection::Staged(_)), "Staged").clicked() {
            intents.push(Intent::Select(Selection::Staged(f.path.clone())));
        }
        ui.separator();
    }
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
            let hint = "Clear the line selection to act on the entire file";
            if ui.add_enabled(!selected, egui::Button::new("Stage")).on_disabled_hover_text(hint).clicked() {
                intents.push(Intent::Stage(vec![path.clone()]));
            }
            if ui.add_enabled(!selected, egui::Button::new("Discard…")).on_disabled_hover_text(hint).clicked() {
                intents.push(Intent::Discard(f));
            }
        }
        (Selection::Staged(_), Some(f)) if ui.button("Unstage").clicked() => {
            intents.push(Intent::Unstage(unstage_paths(&[&f])));
        }
        _ => {}
    }
    if !matches!(sel, Selection::Conflict(_) | Selection::Unchanged(_))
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

/// One entry per path, independent of which side has changes.
fn visible_files(snap: &crate::git::repo::Snapshot, show_unchanged: bool) -> Vec<FileStatus> {
    let mut files = snap.files.clone();
    if show_unchanged {
        files.extend(snap.unchanged.iter().map(|path| FileStatus {
            path: path.clone(), orig: None, x: '.', y: '.', kind: Kind::Tracked,
            sub: snap.submodules.iter().any(|m| &m.path == path).then(Default::default),
        }));
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

fn file_lists(ui: &mut Ui, repo: &Repo, lists: &mut FileListSettings, tools: ToolAvailability, intents: &mut Vec<Intent>) {
    let snap = repo.snap.as_ref().unwrap();
    // A line selection owns Escape. Don't let Space stage its entire file either.
    let implicit_focus = repo.diff.as_ref().is_none_or(|v| !v.has_selection() && !v.has_text_selection());
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut lists.tree, "Tree view").on_hover_text("Group files into collapsible folders");
        if ui.checkbox(&mut lists.show_unchanged, "Show unchanged").on_hover_text("Include unchanged tracked files").changed()
            && !lists.show_unchanged
            && matches!(repo.selection, Some(Selection::Unchanged(_)))
        {
            intents.push(Intent::Refresh);
        }
    });
    let files = visible_files(snap, lists.show_unchanged);
    let group: Vec<&FileStatus> = files.iter().collect();
    ui.horizontal(|ui| {
        staging_control(ui, &group, true, intents);
        let staged = snap.files.iter().filter(|f| f.staged()).count();
        ui.label(RichText::new(format!("{} files · {staged} staged", files.len())).size(12.0))
            .on_hover_text("Status columns show staged changes, then working-tree changes.");
    });
    ui.add_space(4.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        if files.is_empty() {
            hint(ui, "No changed files");
        }
        ui.push_id(&repo.root, |ui| file_tree(ui, &files, repo.selection.as_ref(), lists.tree, implicit_focus, tools, intents));
    });
}

fn file_tree(
    ui: &mut Ui,
    files: &[FileStatus],
    selection: Option<&Selection>,
    tree: bool,
    implicit_focus: bool,
    tools: ToolAvailability,
    intents: &mut Vec<Intent>,
) {
    let focus_id = ui.make_persistent_id("file-navigation");
    ui.interact(ui.available_rect_before_wrap(), focus_id, egui::Sense::focusable_noninteractive());
    let mut navigation = ui.ctx().data_mut(|data| data.remove_temp::<FileNavigation>(focus_id)).unwrap_or_default();
    navigation.sync_preview(selection);
    let mut row_actions = Vec::new();
    let popup_was_open = egui::Popup::is_any_open(ui.ctx());
    let selected_files = if popup_was_open && navigation.selected.len() > 1 {
        files.iter().filter(|f| navigation.selected.contains(&ListKey::File(f.path.clone()))
            || f.path.match_indices('/').any(|(i, _)| navigation.selected.contains(&ListKey::Folder(f.path[..i].into()))))
            .collect::<Vec<_>>()
    } else { Vec::new() };
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let mut rows = Vec::new();
    files::show_with_controls(ui, "working-files", tree, &paths, |ui, entry| match entry {
        files::Entry::File { index, tree } => {
            let file = &files[index];
            let key = ListKey::File(file.path.clone());
            let highlight = navigation.selected.contains(&key);
            let response = ui.push_id(&file.path, |ui| file_entry(ui, highlight, file, tree, tools, &selected_files, &mut row_actions)).inner;
            rows.push(ListRow { key, rect: response.rect, indices: vec![index], folder: None });
        }
        files::Entry::Folder { name, path, id, indices } => {
            let key = ListKey::Folder(path.to_owned());
            let content_left = ui.cursor().left();
            let background = ui.painter().add(egui::Shape::Noop);
            let children: Vec<&FileStatus> = indices.iter().map(|i| &files[*i]).collect();
            staging_control(ui, &children, false, &mut row_actions);
            let (staged, unstaged) = aggregate_status(&children);
            status_cell(ui, staged, "Staged changes in this folder", None, &mut row_actions);
            status_cell(ui, unstaged, "Working-tree changes in this folder", None, &mut row_actions);
            let label_left = ui.cursor().left();
            ui.add(egui::Label::new(name).truncate().selectable(false));
            let rect = ui.min_rect().with_min_x(content_left).with_max_x(ui.max_rect().right());
            ui.interact(rect.with_min_x(label_left), id.with("menu"), egui::Sense::click())
                .context_menu(|ui| {
                    stash_paths_button(ui, &children, navigation.selected.contains(&key), &selected_files, &mut row_actions);
                    ignore_menu(ui, path, true, &mut row_actions);
                });
            if navigation.selected.contains(&key) {
                ui.painter().set(background, egui::Shape::rect_filled(rect, 4.0, crate::theme::palette(ui.ctx()).accent_bg));
            }
            rows.push(ListRow { key, rect, indices: indices.to_vec(), folder: Some(id) });
        }
    });
    let available = ui.is_enabled() && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
        && !popup_was_open && !egui::Popup::is_any_open(ui.ctx());
    if available {
        navigation.interact(ui, focus_id, &mut rows, files, &mut row_actions, implicit_focus);
    }
    intents.extend(row_actions);
    if let Some(row) = rows.iter().find(|r| navigation.focus.as_ref() == Some(&r.key))
        && (!navigation.selected.contains(&row.key) || navigation.selected.len() > 1)
    {
        let stroke = egui::Stroke::new(1.0, crate::theme::palette(ui.ctx()).accent);
        ui.painter().rect_stroke(row.rect, 4.0, stroke, egui::StrokeKind::Inside);
    }
    ui.ctx().data_mut(|data| data.insert_temp(focus_id, navigation));
}

/// Mixed checkboxes stage the remaining changes. Fully checked ones unstage.
fn staging_state(files: &[&FileStatus], all: bool) -> (bool, bool, Option<Intent>) {
    let eligible: Vec<_> = files.iter().filter(|f| f.kind != Kind::Conflict && (f.staged() || f.stageable())).collect();
    if eligible.is_empty() {
        return (false, false, None);
    }
    let fully_staged = eligible.iter().all(|f| f.staged() && !f.stageable());
    let partial = !fully_staged && eligible.iter().any(|f| f.staged());
    let paths =
        if fully_staged { unstage_paths(files) } else { eligible.iter().filter(|f| f.stageable()).map(|f| f.path.clone()).collect() };
    let action = if all && files.iter().all(|f| f.kind != Kind::Conflict) {
        if fully_staged { Intent::UnstageAll } else { Intent::StageAll }
    } else if fully_staged {
        Intent::Unstage(paths)
    } else {
        Intent::Stage(paths)
    };
    (fully_staged, partial, Some(action))
}

fn staging_control(ui: &mut Ui, files: &[&FileStatus], all: bool, intents: &mut Vec<Intent>) -> egui::Response {
    let (fully_staged, partial, action) = staging_state(files, all);
    let mut checked = fully_staged;
    let response = ui.add_enabled(action.is_some(), egui::Checkbox::without_text(&mut checked).indeterminate(partial));
    let response = response
        .on_hover_text(shortcuts::current(ui.ctx()).0.tip(
            Command::Row(egui::Key::Space, egui::Modifiers::NONE),
            if fully_staged { "Unstage" } else if partial { "Partly staged. Click to stage remaining changes." } else { "Stage" },
        ))
        .on_disabled_hover_text("No changes to stage, or conflicts need resolution first");
    if response.changed()
        && let Some(action) = action
    {
        intents.push(action);
    }
    response
}

fn unstage_paths(files: &[&FileStatus]) -> Vec<String> {
    let mut paths = Vec::new();
    for file in files.iter().filter(|f| f.staged()) {
        paths.push(file.path.clone());
        if file.x == 'R'
            && let Some(original) = &file.orig
        {
            paths.push(original.clone());
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

fn aggregate_status(files: &[&FileStatus]) -> (char, char) {
    let combine = |staged: bool| {
        if files.iter().any(|f| f.kind == Kind::Conflict) {
            return 'U';
        }
        let mut code = '.';
        for f in files {
            let next = if f.kind == Kind::Conflict {
                'U'
            } else if staged && f.staged() {
                f.staged_code()
            } else if !staged && f.unstaged() {
                f.unstaged_code()
            } else {
                '.'
            };
            if next == '.' {
                continue;
            }
            if code != '.' && code != next {
                return '*';
            }
            code = next;
        }
        code
    };
    (combine(true), combine(false))
}

fn status_cell(ui: &mut Ui, code: char, tip: &str, selection: Option<Selection>, intents: &mut Vec<Intent>) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(16.0, 16.0), if selection.is_some() { egui::Sense::click() } else { egui::Sense::hover() });
    if code != '.' {
        let pal = crate::theme::palette(ui.ctx());
        let color = super::status_color(pal, code);
        ui.painter().rect_filled(rect, 3.0, color.gamma_multiply(0.18));
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, code, egui::FontId::monospace(10.5), color);
    }
    if response.clicked()
        && let Some(selection) = selection
    {
        intents.push(Intent::Select(selection));
    }
    response.on_hover_text(tip)
}

fn file_entry(
    ui: &mut Ui,
    selected: bool,
    f: &FileStatus,
    tree: bool,
    tools: ToolAvailability,
    selected_files: &[&FileStatus],
    intents: &mut Vec<Intent>,
) -> egui::Response {
    let pal = crate::theme::palette(ui.ctx());
    let sel = Selection::for_file(f);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 4.0, pal.accent_bg);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, pal.hover);
    }
    let mut child =
        ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
    child.spacing_mut().item_spacing.x = 6.0;
    let stage = staging_control(&mut child, &[f], false, intents);
    let (staged_code, unstaged_code) = aggregate_status(&[f]);
    let staged = status_cell(
        &mut child,
        staged_code,
        "Staged changes · click to view",
        f.staged().then(|| Selection::Staged(f.path.clone())),
        intents,
    );
    let unstaged = status_cell(
        &mut child,
        unstaged_code,
        "Working-tree changes · click to view",
        f.unstaged().then(|| Selection::Unstaged(f.path.clone())),
        intents,
    );
    if f.sub.is_some() {
        child.label(RichText::new("Submodule").size(11.0).color(pal.accent));
    }
    let path = if tree { super::split_path(&f.path).0 } else { &f.path };
    let name = match &f.orig {
        Some(orig) => format!("{path} ← {}", super::split_path(orig).0),
        None => path.to_owned(),
    };
    // The file name and folder use separate labels in flat mode, as in History.
    let (name, folder) = super::split_path(&name);
    child.add(egui::Label::new(RichText::new(name).color(pal.text)).truncate().selectable(false));
    if !folder.is_empty() {
        child.add(egui::Label::new(RichText::new(folder).size(11.5).color(pal.text_dim)).truncate().selectable(false));
    }
    let control_clicked = stage.clicked() || staged.clicked() || unstaged.clicked();
    if response.double_clicked() && !control_clicked {
        if f.sub.is_some() {
            intents.push(Intent::OpenSubmodule(f.path.clone()));
        } else if f.kind == Kind::Conflict && tools.merge {
            intents.push(Intent::MergeTool(f.clone()));
        } else if f.unstaged() {
            intents.push(Intent::Stage(vec![f.path.clone()]));
        } else if f.staged() {
            intents.push(Intent::Unstage(unstage_paths(&[f])));
        }
    }
    response.context_menu(|ui| {
        if f.sub.is_some() {
            if f.x != 'D' && ui.button("Open Submodule").clicked() {
                intents.push(Intent::OpenSubmodule(f.path.clone()));
            }
            if f.stageable() && ui.button("Stage Submodule").clicked() {
                intents.push(Intent::Stage(vec![f.path.clone()]));
            }
            if f.staged() && ui.button("Unstage").clicked() {
                intents.push(Intent::Unstage(unstage_paths(&[f])));
            }
            if ui.button("Copy Path").clicked() { intents.push(Intent::Copy(f.path.clone())); }
            return;
        }
        if f.kind == Kind::Conflict {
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
        } else {
            if f.unstaged() {
                if ui.button(if f.staged() { "Stage Remaining Changes" } else { "Stage" }).clicked() {
                    intents.push(Intent::Stage(vec![f.path.clone()]));
                }
                if ui.button("View Unstaged Changes").clicked() {
                    intents.push(Intent::Select(Selection::Unstaged(f.path.clone())));
                }
                if ui.button(RichText::new("Discard Changes…").color(pal.del_fg)).clicked() {
                    intents.push(Intent::Discard(f.clone()));
                }
            }
            if f.staged() {
                if ui.button("Unstage").clicked() {
                    intents.push(Intent::Unstage(unstage_paths(&[f])));
                }
                if ui.button("View Staged Changes").clicked() {
                    intents.push(Intent::Select(Selection::Staged(f.path.clone())));
                }
            }
            if (f.staged() || f.unstaged()) && ui.add_enabled(tools.diff, egui::Button::new("Open in External Diff")).clicked() {
                intents.push(Intent::ExternalDiff(sel.clone()));
            }
        }
        ui.separator();
        stash_paths_button(ui, &[f], selected, selected_files, intents);
        ignore_menu(ui, &f.path, false, intents);
        ui.separator();
        if ui.button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Open Folder" }).clicked() {
            intents.push(Intent::Reveal(Some(f.path.clone())));
        }
        if ui.button("Copy Path").clicked() {
            intents.push(Intent::Copy(f.path.clone()));
        }
    });
    response.on_hover_text(if f.kind == Kind::Conflict { format!("{}\nConflict: {}", f.path, f.conflict_label()) } else { f.path.clone() })
}

fn stash_paths_button(ui: &mut Ui, files: &[&FileStatus], selected: bool, group: &[&FileStatus], intents: &mut Vec<Intent>) {
    let multi = selected && !group.is_empty();
    let files = if multi { group } else { files };
    let changed: Vec<_> = files.iter().copied().filter(|f| f.sub.is_none() && (f.staged() || f.unstaged())).collect();
    if !changed.is_empty() && ui.button(if multi { "Stash Selected Changes…" } else { "Stash Changes…" }).clicked() {
        let mut paths = unstage_paths(&changed);
        paths.extend(changed.iter().filter(|f| !f.staged()).map(|f| f.path.clone()));
        intents.push(Intent::NewStash(paths));
    }
}

fn ignore_menu(ui: &mut Ui, path: &str, folder: bool, intents: &mut Vec<Intent>) {
    use crate::git::ignore;

    ui.menu_button("Ignore", |ui| {
        let name = super::split_path(path).0;
        let exact = ignore::exact(path, folder);
        let mut preset = |label: &str, pattern: String| {
            let issue = ignore::problem(&pattern);
            let button = ui.add_enabled(issue.is_none(), egui::Button::new(label));
            if button.on_hover_text(format!("Add {pattern} to .gitignore")).clicked() {
                intents.push(Intent::Run(crate::app::Op::Ignore(pattern)));
            }
        };
        preset(if folder { "This Folder Only" } else { "This File Only" }, exact.clone());
        let target = if folder { "All Folders" } else { "Anything" };
        preset(&format!("{target} Named “{name}”"), ignore::anywhere(name, folder));
        if !folder && let Some(ext) = std::path::Path::new(name).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty()) {
            preset(&format!("All .{ext} Files"), ignore::extension(ext));
        }
        ui.separator();
        if ui.button("Custom Pattern…").clicked() {
            intents.push(Intent::CustomIgnore(exact));
        }
        ui.separator();
        hint(ui, "Tracked files stay tracked.");
    });
}

fn commit_box(ui: &mut Ui, repo: &mut Repo, snap: &crate::git::repo::Snapshot, intents: &mut Vec<Intent>) {
    let pal = crate::theme::palette(ui.ctx());
    let staged = snap.files.iter().filter(|f| f.staged()).count();
    let unstaged = snap.files.iter().filter(|f| f.stageable()).count();
    let conflicts = snap.conflicts().count();
    super::field_label(ui, "Subject");
    ui.add(
        egui::TextEdit::singleline(&mut repo.commit_subject)
            .id_salt(("commit-subject", &repo.root))
            .hint_text("Commit subject")
            .desired_width(f32::INFINITY)
            .font(egui::TextStyle::Body),
    );
    ui.add_space(6.0);
    super::field_label(ui, "Description (optional)");
    egui::ScrollArea::vertical().id_salt(("commit-description-scroll", &repo.root)).max_height(110.0).auto_shrink([false, true])
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut repo.commit_description)
                    .id_salt(("commit-description", &repo.root))
                    .hint_text("Describe why these changes were made…")
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Body),
            );
        });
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
    let has_subject = !repo.commit_subject.trim().is_empty();
    let branch = snap.current_branch().unwrap_or("detached HEAD");
    ui.horizontal(|ui| {
        let (label, intent, enabled) = if !normal {
            let label = match snap.state {
                RepoState::Merging => "Commit Merge".to_owned(),
                other => format!("Continue {}", other.label().replace(" in progress", "")),
            };
            (label, Intent::ContinueOp, conflicts == 0 && (has_subject || snap.state != RepoState::Merging))
        } else if staged == 0 && unstaged > 0 && !repo.amend {
            (format!("Stage All & Commit to {branch}"), Intent::Commit { stage_all: true }, has_subject)
        } else {
            let verb = if repo.amend { "Amend" } else { "Commit" };
            (format!("{verb} {staged} to {branch}"), Intent::Commit { stage_all: false }, has_subject && (staged > 0 || repo.amend))
        };
        let width = ui.available_width();
        let button =
            egui::Button::new(RichText::new(label).strong().color(egui::Color32::WHITE)).fill(pal.accent).min_size(vec2(width, 30.0));
        if ui
            .add_enabled(enabled, button)
            .on_hover_text(shortcuts::current(ui.ctx()).0.tip(Command::Commit, "Commit"))
            .on_disabled_hover_text(if conflicts > 0 {
                "Resolve all conflicts first"
            } else if !has_subject {
                "Enter a commit subject"
            } else {
                "Stage changes to commit"
            })
            .clicked()
        {
            intents.push(intent);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    fn file(path: &str, x: char, y: char, kind: Kind) -> FileStatus {
        FileStatus { path: path.into(), orig: None, x, y, kind, sub: None }
    }

    struct ListHarness {
        ctx: egui::Context,
        files: Vec<FileStatus>,
        selection: Option<Selection>,
        tree: bool,
        time: f64,
        focus_next: bool,
        implicit_focus: bool,
        state: FileNavigation,
    }

    impl ListHarness {
        fn new(files: Vec<FileStatus>, tree: bool) -> Self {
            let selection = files.first().map(Selection::for_file);
            Self {
                ctx: egui::Context::default(), files, selection, tree, time: 0.0, focus_next: true,
                implicit_focus: true, state: FileNavigation::default(),
            }
        }

        fn frame(
            &mut self,
            events: Vec<egui::Event>,
            editor: Option<(&mut String, bool)>,
            modal: bool,
        ) -> (Vec<Intent>, Option<ListKey>, f32) {
            self.time += 0.1;
            let mut intents = Vec::new();
            let mut navigation = None;
            let mut scroll = 0.0;
            let mut editor = editor;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    events,
                    time: Some(self.time),
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 260.0))),
                    ..Default::default()
                },
                |ui| {
                    if let Some((text, focus)) = &mut editor {
                        let response = ui.text_edit_singleline(*text);
                        if *focus {
                            response.request_focus();
                        }
                    }
                    let shown = egui::ScrollArea::vertical().id_salt("test-file-navigation").auto_shrink([false, false]).max_height(110.0).show(ui, |ui| {
                        let id = ui.make_persistent_id("file-navigation");
                        if self.focus_next {
                            focus_list(ui, id);
                        }
                        file_tree(
                            ui,
                            &self.files,
                            self.selection.as_ref(),
                            self.tree,
                            self.implicit_focus,
                            ToolAvailability { diff: false, merge: false },
                            &mut intents,
                        );
                        navigation = ui.ctx().data(|data| data.get_temp::<FileNavigation>(id));
                    });
                    scroll = shown.state.offset.y;
                    if modal {
                        egui::Modal::new(egui::Id::new("test-modal")).show(ui.ctx(), |ui| {
                            ui.label("Dialog");
                        });
                    }
                },
            );
            output.textures_delta.clear();
            self.focus_next = false;
            for intent in &intents {
                match intent {
                    Intent::Select(selection) => self.selection = Some(selection.clone()),
                    Intent::ClearFileSelection => self.selection = None,
                    _ => {}
                }
            }
            self.state = navigation.unwrap();
            (intents, self.state.focus.clone(), scroll)
        }

        fn key(&mut self, key: egui::Key) -> (Vec<Intent>, Option<ListKey>, f32) {
            self.frame(key_events(key), None, false)
        }

        fn press(&mut self, key: Key, modifiers: Modifiers) -> Vec<Intent> {
            let mut events = key_events(key);
            for event in &mut events {
                if let egui::Event::Key { modifiers: m, .. } = event {
                    *m = modifiers;
                }
            }
            self.frame(events, None, false).0
        }

        fn click(&mut self, x: f32, y: f32, modifiers: Modifiers) -> Vec<Intent> {
            let pos = egui::pos2(x, y);
            let click = |pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers };
            self.frame(vec![egui::Event::PointerMoved(pos), click(true)], None, false);
            self.frame(vec![click(false)], None, false).0
        }

        fn check(&self, selected: &[&str], anchor: Option<&str>, focus: Option<&str>) {
            let key = |path: &str| match path.strip_suffix('/') {
                Some(dir) => ListKey::Folder(dir.into()),
                None => ListKey::File(path.into()),
            };
            assert_eq!(self.state.selected, selected.iter().map(|p| key(p)).collect());
            assert_eq!(self.state.anchor, anchor.map(key));
            assert_eq!(self.state.focus, focus.map(key));
        }
    }

    fn list(paths: &[&str], tree: bool) -> ListHarness {
        let mut list = ListHarness::new(paths.iter().map(|p| file(p, '.', 'M', Kind::Tracked)).collect(), tree);
        list.frame(vec![], None, false);
        list
    }

    #[test]
    fn right_click_opens_file_and_folder_menus_without_staging() {
        for tree in [false, true] {
            let mut l = list(&["logs/app.log"], tree);
            let pos = egui::pos2(105.0, 12.0);
            let click = |pressed| egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Secondary, modifiers: Modifiers::NONE,
            };
            l.frame(vec![egui::Event::PointerMoved(pos), click(true)], None, false);
            assert!(l.frame(vec![click(false)], None, false).0.is_empty());
            assert!(egui::Popup::is_any_open(&l.ctx), "tree={tree}");
        }
    }

    #[test]
    fn click_modifiers_and_empty_space_share_focus_with_arrows() {
        let mut l = list(&["a", "b", "c"], false);
        l.click(150.0, 42.0, Modifiers::NONE);
        l.check(&["b"], Some("b"), Some("b"));
        l.click(150.0, 68.0, Modifiers::COMMAND);
        l.check(&["b", "c"], Some("c"), Some("c"));
        l.click(150.0, 68.0, Modifiers::COMMAND);
        l.check(&["b"], Some("c"), Some("c"));
        l.click(150.0, 14.0, Modifiers::SHIFT);
        l.check(&["a", "b", "c"], Some("c"), Some("a"));
        l.press(Key::ArrowDown, Modifiers::SHIFT);
        l.check(&["b", "c"], Some("c"), Some("b"));
        l.click(150.0, 14.0, Modifiers::NONE);
        l.click(150.0, 68.0, Modifiers::COMMAND);
        l.click(150.0, 42.0, Modifiers::COMMAND | Modifiers::SHIFT);
        l.check(&["a", "b", "c"], Some("c"), Some("b"));
        l.click(150.0, 102.0, Modifiers::NONE);
        l.check(&[], None, None);
        assert!(l.selection.is_none());
        l.click(150.0, 42.0, Modifiers::SHIFT);
        l.check(&["b"], Some("b"), Some("b"));
    }

    #[test]
    fn remapped_range_navigation_uses_the_original_gesture() {
        let mut l = list(&["a", "b", "c"], false);
        let mut bindings = shortcuts::Bindings::default();
        bindings.assign(Command::Row(Key::ArrowDown, Modifiers::SHIFT), Some(shortcuts::chord(Key::F6, Modifiers::NONE))).unwrap();
        bindings.publish(&l.ctx, false);
        l.press(Key::ArrowDown, Modifiers::SHIFT);
        l.check(&["a"], Some("a"), Some("a"));
        l.key(Key::F6);
        l.check(&["a", "b"], Some("a"), Some("b"));
    }

    #[test]
    fn modified_clicks_select_without_staging_and_diff_focus_keeps_escape() {
        let mut l = list(&["a", "b", "c"], false);
        let intents = l.click(14.0, 42.0, Modifiers::COMMAND);
        assert!(matches!(intents.as_slice(), [Intent::Select(Selection::Unstaged(path))] if path == "b"));
        l.check(&["a", "b"], Some("b"), Some("b"));
        l.implicit_focus = false;
        l.ctx.memory_mut(|memory| memory.stop_text_input());
        assert!(l.key(Key::Escape).0.is_empty());
        assert!(l.key(Key::Space).0.is_empty());
        l.check(&["a", "b"], Some("b"), Some("b"));
    }

    #[test]
    fn additive_ranges_shrink_cross_anchor_and_keep_prior_selection() {
        let mut l = list(&["a", "b", "c", "d", "e"], false);
        let add = Modifiers::COMMAND | Modifiers::SHIFT;
        l.press(Key::ArrowDown, Modifiers::COMMAND);
        l.press(Key::ArrowDown, Modifiers::COMMAND);
        l.check(&["a"], Some("a"), Some("c"));
        assert_eq!(l.selection.as_ref().map(Selection::path), Some("a"));
        l.press(Key::Space, Modifiers::COMMAND);
        l.check(&["a", "c"], Some("c"), Some("c"));
        l.press(Key::ArrowDown, add | Modifiers::ALT);
        l.check(&["a", "c", "d", "e"], Some("c"), Some("e"));
        l.press(Key::ArrowUp, add);
        l.check(&["a", "c", "d"], Some("c"), Some("d"));
        l.press(Key::ArrowUp, add);
        l.press(Key::ArrowUp, add);
        l.check(&["a", "b", "c"], Some("c"), Some("b"));
        l.press(Key::ArrowDown, Modifiers::SHIFT);
        l.check(&["c"], Some("c"), Some("c"));
        l.press(Key::A, Modifiers::COMMAND);
        l.check(&["a", "b", "c", "d", "e"], Some("c"), Some("c"));
        l.key(Key::Escape);
        l.check(&[], None, None);
        l.press(Key::ArrowUp, Modifiers::COMMAND);
        l.check(&[], None, Some("e"));
        l.press(Key::ArrowUp, Modifiers::SHIFT);
        l.check(&["d", "e"], Some("e"), Some("d"));
        l.press(Key::ArrowUp, Modifiers::ALT);
        l.key(Key::ArrowUp);
        l.check(&["a"], Some("a"), Some("a"));
        l.key(Key::Escape);
        l.key(Key::ArrowDown);
        l.check(&["a"], Some("a"), Some("a"));
    }

    #[test]
    fn disclosure_is_independent_and_collapse_only_prunes_hidden_rows() {
        let mut l = list(&["src/a", "z"], true);
        l.press(Key::ArrowDown, Modifiers::SHIFT);
        l.check(&["src/a", "z"], Some("src/a"), Some("z"));
        l.click(10.0, 10.0, Modifiers::NONE);
        l.check(&["z"], Some("src/"), Some("z"));
        l.click(10.0, 10.0, Modifiers::NONE);
        l.check(&["z"], Some("src/"), Some("z"));
        l.press(Key::ArrowUp, Modifiers::COMMAND);
        l.check(&["z"], Some("src/"), Some("src/a"));
        l.click(10.0, 10.0, Modifiers::NONE);
        l.check(&["z"], Some("src/"), Some("src/"));
        l.press(Key::A, Modifiers::COMMAND);
        l.check(&["src/", "z"], Some("src/"), Some("src/"));
        l.key(Key::ArrowRight);
        l.frame(vec![], None, false);
        l.check(&["src/", "z"], Some("src/"), Some("src/"));
    }

    #[test]
    fn recursive_disclosure_reaches_folders_inside_closed_ancestors() {
        let mut l = list(&["p/q/r/a", "p/b", "z"], true);
        l.press(Key::ArrowUp, Modifiers::ALT);
        l.press(Key::ArrowDown, Modifiers::ALT | Modifiers::SHIFT);
        l.check(&["p/", "p/q/", "p/q/r/", "p/q/r/a", "p/b", "z"], Some("p/"), Some("z"));
        l.press(Key::ArrowUp, Modifiers::COMMAND | Modifiers::ALT);
        l.press(Key::ArrowLeft, Modifiers::ALT);
        l.frame(vec![], None, false);
        l.check(&["p/", "z"], Some("p/"), Some("p/"));
        l.key(Key::ArrowRight);
        l.press(Key::A, Modifiers::COMMAND);
        l.check(&["p/", "p/q/", "p/b", "z"], Some("p/"), Some("p/"));
        l.key(Key::ArrowLeft);
        l.press(Key::ArrowRight, Modifiers::ALT);
        l.press(Key::A, Modifiers::COMMAND);
        l.check(&["p/", "p/q/", "p/q/r/", "p/q/r/a", "p/b", "z"], Some("p/"), Some("p/"));
        l.key(Key::ArrowRight);
        l.check(&["p/q/"], Some("p/q/"), Some("p/q/"));
    }

    fn key_events(key: egui::Key) -> Vec<egui::Event> {
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
            .collect()
    }

    #[test]
    fn space_stages_the_selection_even_when_focus_moves_elsewhere() {
        let mut l = list(&["a", "b", "c"], false);
        l.click(150.0, 68.0, Modifiers::COMMAND);
        l.press(Key::ArrowUp, Modifiers::COMMAND);
        l.check(&["a", "c"], Some("c"), Some("b"));
        assert!(matches!(l.key(Key::Space).0.as_slice(), [Intent::Stage(paths)] if paths == &["a", "c"]));
        l.files[0].x = 'M';
        l.files[0].y = '.';
        l.files[2].x = 'M';
        assert!(matches!(l.key(Key::Space).0.as_slice(), [Intent::Stage(paths)] if paths == &["c"]));
        l.files[2].y = '.';
        assert!(matches!(l.key(Key::Space).0.as_slice(), [Intent::Unstage(paths)] if paths == &["a", "c"]));
    }

    #[test]
    fn space_handles_overlapping_folders_and_select_all_without_focus() {
        let mut l = list(&["src/api/a", "src/b", "src/conflict", "src/unchanged", "z"], true);
        l.files[2] = file("src/conflict", 'U', 'U', Kind::Conflict);
        l.files[3] = file("src/unchanged", '.', '.', Kind::Tracked);
        l.press(Key::ArrowUp, Modifiers::ALT);
        l.press(Key::ArrowDown, Modifiers::SHIFT);
        l.press(Key::ArrowDown, Modifiers::SHIFT);
        l.check(&["src/", "src/api/", "src/api/a"], Some("src/"), Some("src/api/a"));
        assert!(matches!(l.key(Key::Space).0.as_slice(), [Intent::Stage(paths)] if paths == &["src/api/a", "src/b"]));
        l.key(Key::Escape);
        l.press(Key::ArrowDown, Modifiers::COMMAND);
        assert!(l.key(Key::Space).0.is_empty());
        l.key(Key::Escape);
        l.press(Key::A, Modifiers::COMMAND);
        assert!(l.state.focus.is_none());
        assert!(matches!(l.key(Key::Space).0.as_slice(), [Intent::Stage(paths)] if paths == &["src/api/a", "src/b", "z"]));
    }

    #[test]
    fn arrows_select_files_and_space_uses_checkbox_staging_rules() {
        let mut list = ListHarness::new(vec![file("a", '.', 'M', Kind::Tracked), file("b", 'M', 'M', Kind::Tracked)], false);
        list.frame(vec![], None, false);
        assert!(matches!(list.key(egui::Key::ArrowDown).0.as_slice(), [Intent::Select(Selection::Unstaged(path))] if path == "b"));
        assert!(matches!(list.key(egui::Key::Space).0.as_slice(), [Intent::Stage(paths)] if paths == &["b"]));
        list.files[1].y = '.';
        list.selection = Some(Selection::Staged("b".into()));
        assert!(matches!(list.key(egui::Key::Space).0.as_slice(), [Intent::Unstage(paths)] if paths == &["b"]));
        assert!(matches!(list.key(egui::Key::ArrowUp).0.as_slice(), [Intent::Select(Selection::Unstaged(path))] if path == "a"));
        assert!(list.key(egui::Key::ArrowUp).0.is_empty());
    }

    #[test]
    fn clicking_a_file_gives_the_list_keyboard_focus() {
        let mut list = ListHarness::new(vec![file("a", '.', 'M', Kind::Tracked), file("b", '.', 'M', Kind::Tracked)], false);
        list.focus_next = false;
        list.frame(vec![], None, false);
        let pos = egui::pos2(150.0, 42.0);
        let click =
            |pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE };
        list.frame(vec![egui::Event::PointerMoved(pos), click(true)], None, false);
        assert_eq!(list.frame(vec![click(false)], None, false).1, Some(ListKey::File("b".into())));
        assert!(matches!(list.key(egui::Key::Space).0.as_slice(), [Intent::Stage(paths)] if paths == &["b"]));
        assert_eq!(list.key(egui::Key::ArrowUp).1, Some(ListKey::File("a".into())));
    }

    #[test]
    fn tree_arrows_expand_collapse_and_skip_hidden_children() {
        let mut list = ListHarness::new(
            vec![file("src/a", '.', 'M', Kind::Tracked), file("src/b", '.', 'M', Kind::Tracked), file("z", '.', 'M', Kind::Tracked)],
            true,
        );
        list.frame(vec![], None, false);
        assert_eq!(list.key(egui::Key::ArrowLeft).1, Some(ListKey::Folder("src".into())));
        list.key(egui::Key::ArrowLeft);
        assert_eq!(list.key(egui::Key::ArrowDown).1, Some(ListKey::File("z".into())));
        assert_eq!(list.key(egui::Key::ArrowUp).1, Some(ListKey::Folder("src".into())));
        list.key(egui::Key::ArrowRight);
        assert_eq!(list.key(egui::Key::ArrowRight).1, Some(ListKey::File("src/a".into())));
        list.key(egui::Key::ArrowLeft);
        assert!(matches!(list.key(egui::Key::Space).0.as_slice(), [Intent::Stage(paths)] if paths == &["src/a", "src/b"]));
    }

    #[test]
    fn typing_dialogs_conflicts_and_space_repeat_do_not_stage_files() {
        let mut list = ListHarness::new(vec![file("a", '.', 'M', Kind::Tracked)], false);
        list.frame(vec![], None, false);
        let mut message = "message".to_owned();
        list.frame(vec![], Some((&mut message, true)), false);
        let mut events = key_events(egui::Key::Space);
        events.push(egui::Event::Text(" ".into()));
        events.extend(key_events(egui::Key::ArrowDown));
        assert!(list.frame(events, Some((&mut message, false)), false).0.is_empty());
        assert!(message.contains(' '));
        list.focus_next = true;
        list.frame(vec![], None, false);
        let held_space =
            egui::Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        assert!(matches!(list.frame(vec![held_space.clone()], None, false).0.as_slice(), [Intent::Stage(_)]));
        assert!(list.frame(vec![held_space], None, false).0.is_empty());
        list.frame(
            vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            None,
            true,
        );
        assert!(list.frame(key_events(egui::Key::Space), None, true).0.is_empty());
        for file in [file("a", '.', '.', Kind::Tracked), file("a", 'U', 'U', Kind::Conflict)] {
            let mut list = ListHarness::new(vec![file], false);
            list.frame(vec![], None, false);
            assert!(list.key(egui::Key::Space).0.is_empty());
        }
    }

    #[test]
    fn keyboard_selection_scrolls_into_view() {
        let files = (0..20).map(|i| file(&format!("file-{i:02}"), '.', 'M', Kind::Tracked)).collect();
        let mut list = ListHarness::new(files, false);
        list.frame(vec![], None, false);
        for _ in 0..19 {
            list.key(egui::Key::ArrowDown);
        }
        assert_eq!(list.selection.as_ref().map(Selection::path), Some("file-19"));
        let (_, _, scroll) = list.frame(vec![], None, false);
        assert!(scroll > 0.0);
    }

    fn checkbox_action(files: &[FileStatus], all: bool) -> Vec<Intent> {
        let ctx = egui::Context::default();
        let draw = |events| {
            let mut intents = Vec::new();
            let mut rect = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                let group: Vec<_> = files.iter().collect();
                rect = staging_control(ui, &group, all, &mut intents).rect;
            });
            output.textures_delta.clear();
            (rect, intents)
        };
        let pos = draw(vec![]).0.center();
        let click =
            |pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE };
        draw(vec![egui::Event::PointerMoved(pos), click(true)]);
        draw(vec![click(false)]).1
    }

    #[test]
    fn changed_and_unchanged_paths_form_one_list_without_duplicate_partial_files() {
        let snapshot = crate::git::repo::Snapshot {
            head: crate::git::parse::Head::default(),
            files: vec![
                file("src/partial", 'M', 'M', Kind::Tracked),
                file("src/staged", 'M', '.', Kind::Tracked),
                file("src/dirty", '.', 'M', Kind::Tracked),
                file("src/conflict", 'U', 'U', Kind::Conflict),
            ],
            unchanged: vec!["src/clean".into()],
            branches: Vec::new(),
            tags: Vec::new(),
            remotes: Vec::new(),
            state: RepoState::Normal,
            log: Vec::new(),
            submodules: vec![], stashes: vec![], history_scope: crate::git::repo::HistoryScope::Head,
            merge_msg: None,
        };
        let files = visible_files(&snapshot, true);
        assert_eq!(
            files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["src/clean", "src/conflict", "src/dirty", "src/partial", "src/staged"]
        );
        assert_eq!(visible_files(&snapshot, false).len(), 4);
        assert!(files.iter().find(|f| f.path == "src/partial").is_some_and(|f| f.staged() && f.unstaged()));
    }

    #[test]
    fn file_checkboxes_stage_unstage_and_handle_partial_files_and_renames() {
        for f in [file("a", '.', 'M', Kind::Tracked), file("a", 'M', 'M', Kind::Tracked), file("a", '?', '?', Kind::Untracked)] {
            assert!(matches!(checkbox_action(&[f], false).as_slice(), [Intent::Stage(paths)] if paths == &["a"]));
        }
        assert!(
            matches!(checkbox_action(&[file("a", 'M', '.', Kind::Tracked)], false).as_slice(), [Intent::Unstage(paths)] if paths == &["a"])
        );
        let mut renamed = file("new", 'R', '.', Kind::Tracked);
        renamed.orig = Some("old".into());
        assert!(matches!(checkbox_action(&[renamed], false).as_slice(), [Intent::Unstage(paths)] if paths == &["new", "old"]));
        for f in [file("a", '.', '.', Kind::Tracked), file("a", 'U', 'U', Kind::Conflict)] {
            assert!(checkbox_action(&[f], false).is_empty());
        }
    }

    #[test]
    fn folder_checkboxes_exclude_conflicts_and_already_staged_files_when_staging() {
        let group = [
            file("src/a", 'M', '.', Kind::Tracked),
            file("src/b", '.', 'M', Kind::Tracked),
            file("src/c", 'U', 'U', Kind::Conflict),
            file("src/d", '.', '.', Kind::Tracked),
        ];
        assert!(matches!(checkbox_action(&group, false).as_slice(), [Intent::Stage(paths)] if paths == &["src/b"]));
        assert!(matches!(checkbox_action(&group, true).as_slice(), [Intent::Stage(paths)] if paths == &["src/b"]));
        assert!(matches!(checkbox_action(&group[..2], true).as_slice(), [Intent::StageAll]));
        assert!(matches!(checkbox_action(&[group[0].clone()], true).as_slice(), [Intent::UnstageAll]));
    }

    #[test]
    fn partially_staged_files_have_one_row_and_both_diffs_are_selectable() {
        let ctx = egui::Context::default();
        let f = file("src/a.rs", 'M', 'M', Kind::Tracked);
        let draw = |events| {
            let mut intents = Vec::new();
            let mut row = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 100.0))),
                    ..Default::default()
                },
                |ui| {
                    row = file_entry(ui, false, &f, false, ToolAvailability { diff: false, merge: false }, &[], &mut intents).rect;
                },
            );
            let badges: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.rect.size() == vec2(16.0, 16.0) => Some(rect.rect),
                    _ => None,
                })
                .collect();
            output.textures_delta.clear();
            (row, badges, intents)
        };
        let (row, badges, _) = draw(vec![]);
        assert_eq!(badges.len(), 2);
        let click_at = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        for (index, badge) in badges.iter().enumerate() {
            let pos = badge.center();
            draw(vec![egui::Event::PointerMoved(pos), click_at(pos, true)]);
            let (_, _, intents) = draw(vec![click_at(pos, false)]);
            let expected = if index == 0 { Selection::Staged(f.path.clone()) } else { Selection::Unstaged(f.path.clone()) };
            assert!(matches!(intents.as_slice(), [Intent::Select(selection)] if selection == &expected));
        }
        let checkbox = row.left_center() + vec2(12.0, 0.0);
        draw(vec![egui::Event::PointerMoved(checkbox), click_at(checkbox, true)]);
        assert!(matches!(draw(vec![click_at(checkbox, false)]).2.as_slice(), [Intent::Stage(paths)] if paths == &["src/a.rs"]));
    }
}
