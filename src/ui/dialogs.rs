//! Modal dialogs: forms for operations, confirmations, errors, preferences.

use std::path::PathBuf;

use egui::{Key, RichText, Ui};

use super::{
    danger_button, dialog_footer, dialog_modal, dialog_title, field_label, hint, primary_button, secondary_button,
    section_title,
};
use crate::app::{Intent, Op, PrefsState, Settings};
use crate::git::parse::{Remote, repo_name_from_url};
use crate::git::repo::{PullMode, Snapshot};
use crate::git::{Git, GitError};
use crate::theme::ThemeChoice;
use crate::tools::Tool;
use crate::update::State as UpdateState;

pub enum Dialog {
    Submodule { old: Option<crate::git::submodule::Submodule>, path: String, url: String, branch: String, focus: bool, reveal: bool },
    NewStash { draft: crate::git::stash::Draft, focus: bool },
    ApplyStash { stash: crate::git::stash::Stash, remove: bool, restore_index: bool },
    Clone { url: String, parent: String, name: String, name_edited: bool, focus: bool },
    NewBranch { name: String, start: String, checkout: bool, focus: bool },
    RenameBranch { old: String, name: String, focus: bool },
    Merge { branch: String, no_ff: bool },
    NewTag { name: String, target: String, message: String, push: bool, can_push: bool, focus: bool },
    CustomIgnore { pattern: String, focus: bool },
    AddRemote { name: String, url: String, focus: bool },
    EditRemote { remote: Remote, url: String, focus: bool, reveal: bool },
    Confirm { title: String, message: String, confirm: String, danger: bool, intent: Box<Intent> },
    Error { title: String, error: GitError },
    RepositoryTitle { path: String, title: String, focus: bool },
    RemoveRepository { path: String },
}

pub enum DialogResult {
    None,
    Close,
    Submit(Intent),
    PickCloneParent,
}

/// Why git would refuse this branch or tag name (a quick local check;
/// git validates again when the command runs).
pub fn ref_name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("Enter a name.");
    }
    if name.chars().any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c)) {
        return Some("Names cannot contain spaces or any of ~ ^ : ? * [ \\");
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") {
        return Some("Names cannot contain “..”, “@{” or “//”.");
    }
    if name.starts_with(['-', '/', '.']) || name.ends_with(['/', '.']) || name.ends_with(".lock") || name == "@" {
        return Some("That name is not allowed.");
    }
    if name.split('/').any(|part| part.starts_with('.')) {
        return Some("Name parts cannot start with a dot.");
    }
    None
}

fn text_field(ui: &mut Ui, value: &mut String, hint_text: &str, focus: &mut bool) -> egui::Response {
    let r = ui.add(egui::TextEdit::singleline(value).hint_text(hint_text).desired_width(f32::INFINITY));
    if std::mem::take(focus) {
        r.request_focus();
    }
    r
}

fn problem(ui: &mut Ui, text: Option<&str>, shown: bool) {
    if let (Some(text), true) = (text, shown) {
        let pal = crate::theme::palette(ui.ctx());
        ui.label(RichText::new(text).size(12.0).color(pal.del_fg));
    }
}

fn enter(ui: &Ui) -> bool {
    ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift)
}

pub fn ui(ctx: &egui::Context, dialog: &mut Dialog, snap: Option<&Snapshot>, git: &Git) -> DialogResult {
    let pal = crate::theme::palette(ctx);
    let mut result = DialogResult::None;
    let modal = dialog_modal(ctx, "dialog").show(ctx, |ui| {
        ui.set_width(460.0_f32.min(ctx.content_rect().width() - 80.0));
        match dialog {
            Dialog::RepositoryTitle { path, title, focus } => {
                dialog_title(ui, "Edit Repository Title");
                ui.add(egui::Label::new(RichText::new(path.as_str()).monospace()).wrap());
                ui.add_space(10.0);
                field_label(ui, "Title");
                let mut field = egui::TextEdit::singleline(title)
                    .hint_text(crate::projects::folder_name(path))
                    .desired_width(f32::INFINITY)
                    .show(ui);
                if std::mem::take(focus) {
                    field.response.request_focus();
                    field.state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all(&field.galley)));
                    field.state.store(ui.ctx(), field.response.id);
                }
                hint(ui, "Leave the title empty to use the folder name.");
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Save", true).clicked() || enter(ui) {
                        result = DialogResult::Submit(Intent::SetRepositoryTitle { path: path.clone(), title: title.clone() });
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::RemoveRepository { path } => {
                dialog_title(ui, "Remove Repository");
                ui.add(egui::Label::new(RichText::new(path.as_str()).monospace()).wrap());
                ui.add_space(12.0);
                ui.label("Remove this repository from the list, or move its folder to Trash?");
                ui.add_space(8.0);
                hint(ui, "Remove from List keeps all files on disk. Move to Trash moves the entire folder, including Git history and uncommitted changes, to the system Trash.");
                let exists = std::path::Path::new(path.as_str()).is_dir();
                if !exists { hint(ui, "This folder is missing. You can still remove it from the list."); }
                dialog_footer(ui, |ui| {
                    if secondary_button(ui, "Cancel").clicked() { result = DialogResult::Close; }
                    if ui.add_enabled_ui(exists, |ui| danger_button(ui, "Move to Trash")).inner.clicked() {
                        result = DialogResult::Submit(Intent::Confirmed(Box::new(Intent::RemoveRepository { path: path.clone(), trash: true })));
                    }
                    if primary_button(ui, "Remove from List", true).clicked() {
                        result = DialogResult::Submit(Intent::Confirmed(Box::new(Intent::RemoveRepository { path: path.clone(), trash: false })));
                    }
                });
            }
            Dialog::Clone { url, parent, name, name_edited, focus } => {
                dialog_title(ui, "Clone Repository");
                field_label(ui, "Repository URL");
                if text_field(ui, url, "https://github.com/owner/repo.git  or  git@github.com:owner/repo.git", focus).changed()
                    && !*name_edited
                {
                    *name = repo_name_from_url(url);
                }
                ui.add_space(10.0);
                field_label(ui, "Clone into");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(parent).desired_width(ui.available_width() - 90.0));
                    if ui.button("Choose…").clicked() {
                        result = DialogResult::PickCloneParent;
                    }
                });
                ui.add_space(6.0);
                field_label(ui, "Folder name");
                if ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY)).changed() {
                    *name_edited = true;
                }
                let dest = PathBuf::from(parent.trim()).join(name.trim());
                let exists = !name.trim().is_empty()
                    && dest.exists()
                    && std::fs::read_dir(&dest).is_ok_and(|mut d| d.next().is_some());
                ui.add_space(4.0);
                if exists {
                    ui.label(RichText::new(format!("{} already exists and is not empty.", dest.display())).size(12.0).color(pal.del_fg));
                } else if !name.trim().is_empty() {
                    hint(ui, &format!("→ {}", dest.display()));
                }
                ui.add_space(10.0);
                hint(
                    ui,
                    "Private repositories: MiniGit asks for credentials when the server needs them. Over HTTPS, use a personal access token as the password. Over SSH, load your key into ssh-agent.",
                );
                let ok = !url.trim().is_empty() && !name.trim().is_empty() && !parent.trim().is_empty() && !exists;
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Clone", ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::Clone { url: url.trim().to_owned(), dest: dest.clone() }));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::NewBranch { name, start, checkout, focus } => {
                dialog_title(ui, "New Branch");
                field_label(ui, "Name");
                text_field(ui, name, "feature/my-change", focus);
                let issue = ref_name_problem(name.trim());
                let taken = snap.is_some_and(|s| s.local_branches().any(|b| b.name == name.trim()));
                problem(ui, if taken { Some("A branch with this name already exists.") } else { issue }, !name.is_empty());
                ui.add_space(10.0);
                field_label(ui, "Start from");
                let current = snap.and_then(|s| s.current_branch()).unwrap_or("HEAD");
                let shown = if start.is_empty() { format!("{current} (current)") } else { short_rev(start) };
                egui::ComboBox::from_id_salt("branch-start").selected_text(shown).width(ui.available_width()).show_ui(ui, |ui| {
                    ui.selectable_value(start, String::new(), format!("{current} (current)"));
                    if let Some(s) = snap {
                        for b in &s.branches {
                            if !b.head {
                                ui.selectable_value(start, b.name.clone(), &b.name);
                            }
                        }
                        for t in &s.tags {
                            ui.selectable_value(start, t.name.clone(), format!("🏷 {}", t.name));
                        }
                    }
                });
                ui.add_space(8.0);
                ui.checkbox(checkout, "Switch to the new branch");
                let ok = issue.is_none() && !taken;
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Create Branch", ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::CreateBranch {
                            name: name.trim().to_owned(),
                            start: (!start.is_empty()).then(|| start.clone()),
                            checkout: *checkout,
                        }));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::RenameBranch { old, name, focus } => {
                dialog_title(ui, "Rename Branch");
                field_label(ui, &format!("New name for {old}"));
                text_field(ui, name, "", focus);
                let issue = ref_name_problem(name.trim());
                problem(ui, issue, true);
                let ok = issue.is_none() && name.trim() != old;
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Rename", ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::RenameBranch { old: old.clone(), new: name.trim().to_owned() }));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::Merge { branch, no_ff } => {
                let current = snap.and_then(|s| s.current_branch()).unwrap_or("HEAD").to_owned();
                dialog_title(ui, &format!("Merge into {current}"));
                field_label(ui, "Branch to merge");
                let shown = if branch.is_empty() { "Choose a branch".to_owned() } else { short_rev(branch) };
                egui::ComboBox::from_id_salt("merge-branch").selected_text(shown).width(ui.available_width()).show_ui(ui, |ui| {
                    if let Some(s) = snap {
                        for b in s.branches.iter().filter(|b| !b.head) {
                            ui.selectable_value(branch, b.name.clone(), &b.name);
                        }
                    }
                });
                ui.add_space(8.0);
                ui.checkbox(no_ff, "Always create a merge commit (--no-ff)");
                ui.add_space(6.0);
                hint(ui, "Changes that do not conflict are combined automatically. If there are conflicts, MiniGit lists them under Changes so you can resolve them.");
                let ok = !branch.is_empty();
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Merge", ok).clicked() {
                        result = DialogResult::Submit(Intent::Run(Op::Merge { rev: branch.clone(), no_ff: *no_ff }));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::NewTag { name, target, message, push, can_push, focus } => {
                dialog_title(ui, "New Tag");
                field_label(ui, "Name");
                text_field(ui, name, "v1.0.0", focus);
                let issue = ref_name_problem(name.trim());
                let taken = snap.is_some_and(|s| s.tags.iter().any(|t| t.name == name.trim()));
                problem(ui, if taken { Some("A tag with this name already exists.") } else { issue }, !name.is_empty());
                ui.add_space(10.0);
                field_label(ui, "Commit");
                hint(ui, if target.is_empty() { "The current commit (HEAD)" } else { target.as_str() });
                ui.add_space(10.0);
                field_label(ui, "Message (optional: creates an annotated tag)");
                ui.add(egui::TextEdit::multiline(message).desired_rows(3).desired_width(f32::INFINITY));
                ui.add_space(8.0);
                ui.add_enabled_ui(*can_push, |ui| {
                    ui.checkbox(push, "Push the tag to the remote");
                });
                let ok = issue.is_none() && !taken;
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Create Tag", ok).clicked() {
                        result = DialogResult::Submit(Intent::Run(Op::CreateTag {
                            name: name.trim().to_owned(),
                            target: (!target.is_empty()).then(|| target.clone()),
                            message: message.clone(),
                            push: *push && *can_push,
                        }));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::Submodule { old, path, url, branch, focus, reveal } => {
                let editing = old.is_some();
                dialog_title(ui, if editing { "Edit Submodule" } else { "Add Submodule" });
                field_label(ui, "Repository URL");
                let previous = repo_name_from_url(url);
                let sensitive = crate::git::redact(url) != *url;
                let field = ui.add(egui::TextEdit::singleline(url).hint_text("https://github.com/owner/repo.git")
                    .password(sensitive && !*reveal).desired_width(f32::INFINITY));
                if std::mem::take(focus) { field.request_focus(); }
                if sensitive { ui.checkbox(reveal, "Show URL"); }
                if !editing && field.changed() && (path.is_empty() || *path == previous) {
                    *path = repo_name_from_url(url);
                }
                ui.add_space(8.0);
                field_label(ui, "Folder in this repository");
                ui.add(egui::TextEdit::singleline(path).hint_text("vendor/library").desired_width(f32::INFINITY));
                ui.add_space(8.0);
                field_label(ui, "Tracking branch (optional)");
                ui.add(egui::TextEdit::singleline(branch).hint_text("Remote default").desired_width(f32::INFINITY));
                let error = crate::git::submodule::path_problem(path)
                    .or_else(|| if branch.is_empty() || (editing && branch == ".") { None } else { ref_name_problem(branch) });
                problem(ui, error, !path.is_empty());
                hint(ui, if old.as_ref().is_some_and(|m| m.path != *path) { "Git will move the folder and stage the rename. Choose a destination inside an existing folder." }
                    else if editing { "Updates .gitmodules. Use Update from Remote to change the checkout." }
                    else { "Git clones the repository and stages .gitmodules and the submodule commit." });
                let changed = old.as_ref().is_none_or(|m| m.path != *path || m.url != url.trim() || m.branch != *branch);
                let ok = changed && !url.trim().is_empty() && error.is_none();
                dialog_footer(ui, |ui| {
                    if primary_button(ui, if editing { "Save" } else { "Add Submodule" }, ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::SaveSubmodule {
                            old: old.clone(), path: path.clone(), url: url.trim().into(), branch: branch.clone(),
                        }));
                    }
                    if secondary_button(ui, "Cancel").clicked() { result = DialogResult::Close; }
                });
            }
            Dialog::NewStash { draft, focus } => {
                dialog_title(ui, "Stash Changes");
                let Some(snap) = snap else { return };
                let includes = |path: &String| draft.paths.is_empty() || draft.paths.contains(path);
                let files: Vec<_> = snap.files.iter().filter(|f| includes(&f.path)).collect();
                let untracked = files.iter().filter(|f| f.kind == crate::git::parse::Kind::Untracked).count();
                let other_staged = snap.files.iter().any(|f| f.staged() && !includes(&f.path));
                if draft.paths.is_empty() {
                    ui.label(format!("All changes on {}", snap.current_branch().unwrap_or("detached HEAD")));
                } else {
                    egui::ScrollArea::vertical().max_height(90.0).show(ui, |ui| {
                        for file in &files { ui.monospace(&file.path); }
                    });
                }
                ui.add_space(8.0);
                field_label(ui, "Message (optional)");
                text_field(ui, &mut draft.message, "What are you working on?", focus);
                ui.add_space(8.0);
                if untracked > 0 {
                    ui.checkbox(&mut draft.untracked, format!("Include untracked files ({untracked})"));
                }
                if files.iter().any(|f| f.staged()) {
                    ui.checkbox(&mut draft.keep_index, "Keep staged changes in the working tree");
                    if draft.keep_index { hint(ui, "Staged changes are saved in the stash and also left staged."); }
                }
                let count = files.len() - if draft.untracked { 0 } else { untracked };
                let ok = snap.can_stash() && count > 0 && !other_staged;
                if other_staged {
                    problem(ui, Some("Git would also save other staged files. Unstage those files first or stash all changes."), true);
                } else {
                    hint(ui, &format!("{count} file{} to save locally. Ignored files stay in place.", if count == 1 { "" } else { "s" }));
                }
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Create Stash", ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::CreateStash(draft.clone())));
                    }
                    if secondary_button(ui, "Cancel").clicked() { result = DialogResult::Close; }
                });
            }
            Dialog::ApplyStash { stash, remove, restore_index } => {
                let Some(snap) = snap else { return };
                dialog_title(ui, if *remove { "Apply & Delete Stash" } else { "Apply Stash" });
                ui.label(RichText::new(format!("{} · {}", stash.key, stash.message)).strong());
                ui.add_space(8.0);
                ui.label(format!("Apply to {}{}", snap.current_branch().unwrap_or("detached HEAD"),
                    if snap.files.is_empty() { "." } else { " alongside existing local changes." }));
                ui.checkbox(restore_index, "Restore which changes were staged");
                hint(ui, if *remove { "Delete only after a successful apply. Conflicts keep the stash." }
                    else { "Keep the stash for reuse." });
                let ok = snap.can_apply_stash() && snap.stashes.contains(stash);
                problem(ui, Some("The stash list or repository state changed. Refresh and try again."), !ok);
                dialog_footer(ui, |ui| {
                    if primary_button(ui, if *remove { "Apply & Delete" } else { "Apply" }, ok).clicked() {
                        result = DialogResult::Submit(Intent::Run(Op::ApplyStash {
                            stash: stash.clone(), restore_index: *restore_index, remove: *remove,
                        }));
                    }
                    if secondary_button(ui, "Cancel").clicked() { result = DialogResult::Close; }
                });
            }
            Dialog::CustomIgnore { pattern, focus } => {
                dialog_title(ui, "Custom Ignore Pattern");
                field_label(ui, "Pattern for the repository’s .gitignore");
                text_field(ui, pattern, "*.log", focus);
                let issue = crate::git::ignore::problem(pattern);
                problem(ui, issue, !pattern.is_empty());
                hint(ui, "Use /build/ for a folder at the root or *.log for logs anywhere. Tracked files stay tracked.");
                dialog_footer(ui, |ui| {
                    let ok = issue.is_none();
                    if primary_button(ui, "Add Pattern", ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::Ignore(pattern.clone())));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::AddRemote { name, url, focus } => {
                dialog_title(ui, "Add Remote");
                field_label(ui, "Name");
                text_field(ui, name, "origin", focus);
                ui.add_space(8.0);
                field_label(ui, "URL");
                ui.add(egui::TextEdit::singleline(url).hint_text("https://… or git@…").desired_width(f32::INFINITY));
                let taken = snap.is_some_and(|s| s.remotes.iter().any(|r| r.name == name.trim()));
                problem(ui, taken.then_some("A remote with this name already exists."), true);
                let ok = ref_name_problem(name.trim()).is_none() && !url.trim().is_empty() && !taken;
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Add Remote", ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::AddRemote {
                            name: name.trim().to_owned(),
                            url: url.trim().to_owned(),
                        }));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::EditRemote { remote, url, focus, reveal } => {
                dialog_title(ui, "Edit Remote URL");
                field_label(ui, &format!("URL for {}", remote.name));
                let sensitive = crate::git::redact(&remote.url) != remote.url || crate::git::redact(url) != *url;
                let field = ui.add(egui::TextEdit::singleline(url).hint_text("https://… or git@…")
                    .password(sensitive && !*reveal).desired_width(f32::INFINITY));
                if std::mem::take(focus) {
                    field.request_focus();
                }
                if sensitive {
                    ui.checkbox(reveal, "Show URL with password");
                }
                hint(ui, "A separate push URL, if configured, stays unchanged.");
                let url = url.trim();
                let ok = !url.is_empty() && url != remote.url;
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "Save", ok).clicked() || (ok && enter(ui)) {
                        result = DialogResult::Submit(Intent::Run(Op::EditRemote { remote: remote.clone(), url: url.to_owned() }));
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::Confirm { title, message, confirm, danger, intent } => {
                dialog_title(ui, title);
                ui.add(egui::Label::new(RichText::new(message.as_str()).color(pal.text)).wrap());
                dialog_footer(ui, |ui| {
                    let clicked = if *danger { danger_button(ui, confirm).clicked() } else { primary_button(ui, confirm, true).clicked() };
                    if clicked {
                        result = DialogResult::Submit((**intent).clone());
                    }
                    if secondary_button(ui, "Cancel").clicked() {
                        result = DialogResult::Close;
                    }
                });
            }
            Dialog::Error { title, error } => {
                ui.label(RichText::new(format!("⚠ {title}")).size(19.0).strong().color(pal.del_fg));
                ui.add_space(10.0);
                if let Some(h) = error.hint() {
                    ui.add(egui::Label::new(RichText::new(h).size(14.0).color(pal.text)).wrap());
                    ui.add_space(10.0);
                }
                field_label(ui, if error.command.is_empty() { "Details" } else { "Git said" });
                let mut details = String::new();
                if !error.command.is_empty() {
                    details.push_str(&format!("$ {}\n", error.command));
                }
                details.push_str(&error.message);
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut details.as_str())
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(4),
                    );
                });
                dialog_footer(ui, |ui| {
                    if primary_button(ui, "OK", true).clicked() || enter(ui) {
                        result = DialogResult::Close;
                    }
                    if secondary_button(ui, "Copy Details").clicked() {
                        ui.ctx().copy_text(details.clone());
                    }
                });
            }
        }
    });
    if modal.should_close() && matches!(result, DialogResult::None) {
        result = DialogResult::Close;
    }
    let _ = git;
    result
}

fn short_rev(rev: &str) -> String {
    if rev.len() == 40 && rev.chars().all(|c| c.is_ascii_hexdigit()) { format!("commit {}", &rev[..8]) } else { rev.to_owned() }
}

pub struct PrefsOut {
    pub close: bool,
    pub save_identity: bool,
    pub update: Option<super::UpdateAction>,
}

fn tool_picker(ui: &mut Ui, id: &str, tool: &mut Tool, cmd: &mut String, merge: bool, git: &Git) {
    let pal = crate::theme::palette(ui.ctx());
    egui::ComboBox::from_id_salt(id).selected_text(tool.label()).width(300.0).show_ui(ui, |ui| {
        for t in Tool::ALL {
            ui.selectable_value(tool, t, t.label());
        }
    });
    ui.add_space(4.0);
    match *tool {
        Tool::Custom => {
            ui.add(
                egui::TextEdit::singleline(cmd)
                    .font(egui::TextStyle::Monospace)
                    .hint_text(if merge {
                        r#"mytool "$LOCAL" "$REMOTE" "$BASE" -o "$MERGED""#
                    } else {
                        r#"mytool "$LOCAL" "$REMOTE""#
                    })
                    .desired_width(f32::INFINITY),
            );
            hint(
                ui,
                if merge {
                    "Runs with /bin/sh. $LOCAL is your version, $REMOTE theirs, $BASE the common ancestor; write the result to $MERGED. Exit with 0 when resolved."
                } else {
                    "Runs with /bin/sh. $LOCAL is the old version, $REMOTE the new one."
                },
            );
        }
        Tool::GitConfig => hint(
            ui,
            if merge {
                "Runs git mergetool with your merge.tool setting."
            } else {
                "Runs git difftool with your diff.tool setting."
            },
        ),
        Tool::None => hint(ui, if merge { "Resolve conflicts with Use Ours / Use Theirs, or edit the file and mark it resolved." } else { "Only the built-in diff view." }),
        t => {
            let template = if merge { t.merge_template() } else { t.diff_template() };
            ui.label(RichText::new(template.unwrap_or_default()).monospace().size(11.5).color(pal.text_dim));
            if !t.installed(git) {
                ui.label(
                    RichText::new(format!("“{}” was not found on this computer.", t.program().unwrap_or_default()))
                        .size(12.0)
                        .color(pal.del_fg),
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    General,
    Git,
    Tools,
    Shortcuts,
    Updates,
}

impl Tab {
    fn draw(self, ui: &mut Ui, label: &str, width: f32, selected: bool) -> bool {
        use egui::{Align2, FontId, Stroke, StrokeKind, vec2};
        let pal = crate::theme::palette(ui.ctx());
        let (rect, response) = ui.allocate_exact_size(vec2(width, 60.0), egui::Sense::click());
        let p = ui.painter();
        if selected || response.hovered() {
            p.rect_filled(rect, 8.0, if selected { pal.accent_bg } else { pal.hover });
        }
        let color = if selected { pal.accent } else if response.hovered() { pal.text } else { pal.text_dim };
        let stroke = Stroke::new(1.7, color);
        let center = rect.center_top() + vec2(0.0, 19.5);
        let at = |x, y| center + vec2(x, y);
        let line = |x, y, u, v| p.line_segment([at(x, y), at(u, v)], stroke);
        let box_at = |x, y, w, h| {
            p.rect_stroke(egui::Rect::from_center_size(at(x, y), vec2(w, h)), 2.5, stroke, StrokeKind::Middle)
        };
        match self {
            Self::General => {
                for (x, y) in [(-4.0, -7.0), (4.0, 0.0), (-2.0, 7.0)] {
                    line(-10.0, y, x - 2.4, y);
                    line(x + 2.4, y, 10.0, y);
                    p.circle_stroke(at(x, y), 2.4, stroke);
                }
            }
            Self::Git => {
                line(-6.0, -5.0, -6.0, 5.0);
                line(-6.0, 2.0, 6.0, -2.0);
                line(6.0, -2.0, 6.0, -5.0);
                for (x, y) in [(-6.0, -7.5), (-6.0, 7.5), (6.0, -7.5)] {
                    p.circle_stroke(at(x, y), 2.5, stroke);
                }
            }
            Self::Tools => {
                box_at(0.0, 0.0, 22.0, 18.0);
                line(0.0, -9.0, 0.0, 9.0);
                line(-8.0, -3.5, -3.0, -3.5);
                line(3.0, 3.0, 8.0, 3.0);
                line(5.5, 0.5, 5.5, 5.5);
            }
            Self::Shortcuts => {
                box_at(0.0, 0.0, 24.0, 16.0);
                for y in [-4.0, 0.0] {
                    for x in [-8.0, -4.0, 0.0, 4.0, 8.0] {
                        p.circle_filled(at(x, y), 1.0, color);
                    }
                }
                line(-6.0, 4.0, 6.0, 4.0);
            }
            Self::Updates => {
                p.circle_stroke(center, 10.5, stroke);
                line(0.0, -5.0, 0.0, 5.0);
                line(0.0, -5.0, -4.5, -0.5);
                line(0.0, -5.0, 4.5, -0.5);
            }
        }
        p.text(rect.center_bottom() - vec2(0.0, 14.0), Align2::CENTER_CENTER, label, FontId::proportional(13.0), color);
        response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }
}

fn appearance(ui: &mut Ui, theme: &mut ThemeChoice) {
    use crate::theme::{DARK, LIGHT};
    use egui::{Align2, FontId, Rect, Stroke, StrokeKind, vec2};
    let pal = crate::theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let width = (ui.available_width() - 24.0) / 3.0;
        for (choice, label) in [(ThemeChoice::System, "System"), (ThemeChoice::Light, "Light"), (ThemeChoice::Dark, "Dark")] {
            let (rect, response) = ui.allocate_exact_size(vec2(width, 106.0), egui::Sense::click());
            if response.clone().on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                *theme = choice;
                theme.apply(ui.ctx());
            }
            let selected = *theme == choice;
            let p = ui.painter();
            let preview = rect.with_max_y(rect.bottom() - 26.0).shrink(3.0);
            for (colors, clip) in [(&LIGHT, preview.with_max_x(preview.center().x)), (&DARK, preview.with_min_x(preview.center().x))] {
                if choice == ThemeChoice::Light && colors.dark || choice == ThemeChoice::Dark && !colors.dark {
                    continue;
                }
                let painter = p.with_clip_rect(if choice == ThemeChoice::System { clip } else { preview });
                painter.rect_filled(preview, 5.0, colors.bg);
                let at = |x, y| preview.left_top() + vec2(x, y);
                let sidebar = preview.width() * 0.32;
                let bar = |x, y, w, h, color| painter.rect_filled(Rect::from_min_size(at(x, y), vec2(w, h)), 2.0, color);
                bar(0.0, 0.0, preview.width(), 13.0, colors.toolbar);
                for i in 0..3 { painter.circle_filled(at(7.0 + 7.0 * i as f32, 6.5), 1.8, colors.text_dim); }
                bar(0.0, 13.0, sidebar, preview.height() - 13.0, colors.panel);
                bar(4.0, 22.0, sidebar - 8.0, 11.0, colors.accent_bg);
                for i in 0..4 {
                    let y = 26.0 + i as f32 * 11.0;
                    bar(8.0, y, sidebar - 19.0, 3.0, if i == 0 { colors.accent } else { colors.border });
                    let x = sidebar + 9.0;
                    let w = preview.width() - x - 10.0;
                    if i == 1 || i == 2 {
                        bar(x - 4.0, y - 4.0, w + 8.0, 11.0, if i == 1 { colors.del_bg } else { colors.add_bg });
                    }
                    let color = [colors.text_dim, colors.del_fg, colors.add_fg, colors.text_dim][i];
                    bar(x, y, w * [0.58, 0.7, 0.9, 0.4][i], 3.0, color);
                }
            }
            let color = if selected { pal.accent } else if response.hovered() { pal.text_dim } else { pal.border };
            p.rect_stroke(preview.expand(2.0), 6.0, Stroke::new(if selected { 2.0 } else { 1.0 }, color), StrokeKind::Middle);
            p.text(rect.center_bottom() - vec2(0.0, 10.0), Align2::CENTER_CENTER, label,
                FontId::proportional(13.0), if selected { pal.accent } else { pal.text });
        }
    });
}

pub fn preferences(ctx: &egui::Context, settings: &mut Settings, prefs: &mut PrefsState, update: &UpdateState, git: &Git) -> PrefsOut {
    let pal = crate::theme::palette(ctx);
    let mut out = PrefsOut { close: false, save_identity: false, update: None };
    let modal = dialog_modal(ctx, "preferences").show(ctx, |ui| {
        ui.set_width(566.0_f32.min(ctx.content_rect().width() - 80.0));
        dialog_title(ui, "Preferences");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = (ui.available_width() - 16.0) / 5.0;
            for (tab, label) in [
                (Tab::General, "General"), (Tab::Git, "Git"), (Tab::Tools, "Tools"),
                (Tab::Shortcuts, "Shortcuts"), (Tab::Updates, "Updates"),
            ] {
                if tab.draw(ui, label, width, prefs.tab == tab) {
                    prefs.editor.cancel();
                    prefs.tab = tab;
                }
            }
        });
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(10.0);
        let height = (ctx.content_rect().height() - 266.0).clamp(126.0, 352.0);
        if prefs.tab == Tab::Shortcuts {
            prefs.editor.ui(ui, &mut settings.bindings, height);
        } else {
            egui::ScrollArea::vertical().id_salt(prefs.tab).max_height(height).auto_shrink([false, false]).show(ui, |ui| {
                match prefs.tab {
                    Tab::General => {
                        section_title(ui, "Appearance");
                        appearance(ui, &mut settings.theme);
                        ui.add_space(22.0);
                        section_title(ui, "Startup");
                        ui.checkbox(&mut settings.reopen_last, "Restore open windows on startup");
                    }
                    Tab::Git => {
                        section_title(ui, "Git executable");
                        ui.add(
                            egui::TextEdit::singleline(&mut settings.git_path)
                                .hint_text(format!("Automatic ({})", git.exe.display()))
                                .desired_width(f32::INFINITY),
                        );
                        match &prefs.git_version {
                            Ok(v) => hint(ui, v),
                            Err(e) => {
                                ui.label(RichText::new(e).size(12.0).color(pal.del_fg));
                            }
                        }
                        ui.add_space(10.0);
                        field_label(ui, "Pull combines remote changes by");
                        egui::ComboBox::from_id_salt("pull-mode").selected_text(settings.pull_mode.label()).width(220.0).show_ui(ui, |ui| {
                            for mode in PullMode::ALL {
                                ui.selectable_value(&mut settings.pull_mode, mode, mode.label());
                            }
                        });
                        ui.add_space(10.0);
                        section_title(ui, "Commit identity");
                        hint(ui, "Saved in your global Git configuration.");
                        ui.horizontal(|ui| {
                            let w = (ui.available_width() - 70.0) / 2.0;
                            ui.add(egui::TextEdit::singleline(&mut prefs.name).hint_text("Your Name").desired_width(w));
                            ui.add(egui::TextEdit::singleline(&mut prefs.email).hint_text("you@example.com").desired_width(w));
                            let changed = (prefs.name.clone(), prefs.email.clone()) != prefs.identity_saved;
                            if ui.add_enabled(changed, egui::Button::new("Save")).clicked() {
                                out.save_identity = true;
                            }
                        });
                    }
                    Tab::Tools => {
                        section_title(ui, "External diff tool");
                        tool_picker(ui, "diff-tool", &mut settings.diff_tool, &mut settings.diff_cmd, false, git);
                        ui.add_space(14.0);
                        section_title(ui, "Merge tool");
                        tool_picker(ui, "merge-tool", &mut settings.merge_tool, &mut settings.merge_cmd, true, git);
                    }
                    Tab::Updates => {
                        section_title(ui, "Updates");
                        ui.checkbox(&mut settings.auto_update, "Check for updates automatically");
                        hint(ui, "On startup and every 24 hours while MiniGit is open.");
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            let busy = matches!(update, UpdateState::Checking | UpdateState::Installing(_) | UpdateState::Installed(_));
                            if ui.add_enabled(!busy, egui::Button::new("Check for Updates")).clicked() {
                                out.update = Some(super::UpdateAction::Check);
                            }
                            match update {
                                UpdateState::Checking => {
                                    ui.spinner();
                                }
                                UpdateState::UpToDate => {
                                    ui.label(RichText::new("MiniGit is up to date.").size(12.5).color(pal.add_fg));
                                }
                                UpdateState::Available(_) | UpdateState::Installing(_) | UpdateState::Installed(_) => {
                                    if let Some(action) = super::update_control(ui, update) {
                                        out.update = Some(action);
                                    }
                                }
                                UpdateState::Failed(e) => {
                                    ui.label(RichText::new("Update failed.").size(12.5).color(pal.del_fg)).on_hover_text(e);
                                }
                                UpdateState::Idle => {}
                            }
                        });
                    }
                    Tab::Shortcuts => unreachable!(),
                }
            });
        }
        dialog_footer(ui, |ui| {
            if primary_button(ui, "Done", true).clicked() {
                out.close = true;
            }
        });
    });
    out.close |= modal.should_close();
    out
}

pub fn about(ctx: &egui::Context) -> bool {
    let pal = crate::theme::palette(ctx);
    let mut close = false;
    let modal = dialog_modal(ctx, "about").show(ctx, |ui| {
        ui.set_width(320.0);
        ui.vertical_centered(|ui| {
            let (icon, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
            super::welcome::paint_logo(ui.painter(), icon.center(), 64.0);
            ui.add_space(12.0);
            ui.label(RichText::new("About MiniGit").size(22.0).strong());
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Version {}", crate::update::CURRENT)).size(13.0).color(pal.text_dim));
            ui.add_space(18.0);
            ui.label(RichText::new("A small, native Git client.").size(14.0));
            ui.add_space(16.0);
            ui.hyperlink_to("minigit.signalwerk.ch", crate::app::WEBSITE);
            ui.add_space(6.0);
            ui.label(RichText::new("MIT licensed").size(12.0).color(pal.text_dim));
        });
        dialog_footer(ui, |ui| {
            if secondary_button(ui, "Close").clicked() {
                close = true;
            }
        });
    });
    close || modal.should_close()
}

#[cfg(test)]
mod tests {
    use super::ref_name_problem;

    #[test]
    fn updates_tab_offers_the_available_release_and_restart() {
        use super::{Git, PrefsState, Settings, Tab, UpdateState, preferences};
        use crate::ui::UpdateAction;
        use egui::{Event, Modifiers, PointerButton};

        let ctx = egui::Context::default();
        let git = Git::new("", None, None);
        let mut settings = Settings::default();
        let mut prefs = PrefsState {
            tab: Tab::Updates, editor: Default::default(), name: String::new(), email: String::new(),
            identity_saved: Default::default(), git_version: Ok(String::new()),
        };
        let mut frame = |state: &UpdateState, events| {
            let mut action = None;
            let mut out = ctx.run_ui(egui::RawInput {
                events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            }, |_| {
                action = preferences(&ctx, &mut settings, &mut prefs, state, &git).update;
            });
            out.textures_delta.clear();
            let labels = out.shapes.into_iter().filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5)),
                _ => None,
            }).collect::<std::collections::HashMap<_, _>>();
            (labels, action)
        };
        let release = crate::update::Manifest {
            version: "9.1.0".into(), notes_url: Some("https://example.org/release".into()), macos: None,
        };
        let available = UpdateState::Available(release.clone());
        let installed = UpdateState::Installed("MiniGit.app".into());
        let update = "⬆ Update to 9.1.0";
        frame(&UpdateState::Idle, vec![]);
        assert!(!frame(&UpdateState::UpToDate, vec![]).0.contains_key(update));
        let mut click = |state: &UpdateState, label: &str| {
            let pos = frame(state, vec![]).0[label];
            let button = |pressed| Event::PointerButton { pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE };
            frame(state, vec![Event::PointerMoved(pos), button(true)]);
            frame(state, vec![button(false)]).1
        };
        assert!(matches!(click(&available, "Check for Updates"), Some(UpdateAction::Check)));
        assert!(matches!(click(&available, update), Some(UpdateAction::OpenRelease(url)) if url == "https://example.org/release"));
        assert!(matches!(click(&installed, "⟳ Restart to update"), Some(UpdateAction::Restart(path)) if path == std::path::Path::new("MiniGit.app")));
        let busy = frame(&UpdateState::Installing(release), vec![]).0;
        assert!(busy.contains_key("Installing 9.1.0…") && !busy.contains_key(update));
    }

    #[test]
    fn validates_ref_names_like_git() {
        for ok in ["main", "feature/x", "v1.0.0", "fix-123", "user/topic_a"] {
            assert_eq!(ref_name_problem(ok), None, "{ok}");
        }
        for bad in ["", "a b", "a..b", "-x", "x/", "x.lock", "a:b", "x/.hidden", ".x", "a//b", "@"] {
            assert!(ref_name_problem(bad).is_some(), "{bad}");
        }
    }
}
