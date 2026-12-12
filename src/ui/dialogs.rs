//! Modal dialogs: forms for operations, confirmations, errors, preferences.

use std::path::PathBuf;

use egui::{Key, RichText, Ui};

use super::{
    danger_button, dialog_footer, dialog_modal, dialog_title, field_label, hint, primary_button, secondary_button,
    section_title, segmented,
};
use crate::app::{Intent, Op, PrefsState, Settings};
use crate::git::parse::repo_name_from_url;
use crate::git::repo::{PullMode, Snapshot};
use crate::git::{Git, GitError};
use crate::theme::ThemeChoice;
use crate::tools::Tool;
use crate::update::State as UpdateState;

pub enum Dialog {
    Clone { url: String, parent: String, name: String, name_edited: bool, focus: bool },
    NewBranch { name: String, start: String, checkout: bool, focus: bool },
    RenameBranch { old: String, name: String, focus: bool },
    Merge { branch: String, no_ff: bool },
    NewTag { name: String, target: String, message: String, push: bool, can_push: bool, focus: bool },
    AddRemote { name: String, url: String, focus: bool },
    Confirm { title: String, message: String, confirm: String, danger: bool, intent: Box<Intent> },
    Error { title: String, error: GitError },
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
                            ui.selectable_value(start, t.name.clone(), format!("⚑ {}", t.name));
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
    pub check_updates: bool,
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

pub fn preferences(ctx: &egui::Context, settings: &mut Settings, prefs: &mut PrefsState, update: &UpdateState, git: &Git) -> PrefsOut {
    let pal = crate::theme::palette(ctx);
    let mut out = PrefsOut { close: false, save_identity: false, check_updates: false };
    let modal = dialog_modal(ctx, "preferences").show(ctx, |ui| {
        ui.set_width(520.0_f32.min(ctx.content_rect().width() - 80.0));
        dialog_title(ui, "Preferences");
        let max_h = (ctx.content_rect().height() - 220.0).max(200.0);
        egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
            section_title(ui, "Appearance");
            if segmented(ui, &mut settings.theme, &[
                (ThemeChoice::System, "System", "Follow the system appearance"),
                (ThemeChoice::Light, "Light", "Use light appearance"),
                (ThemeChoice::Dark, "Dark", "Use dark appearance"),
            ]) {
                settings.theme.apply(ui.ctx());
            }
            ui.add_space(4.0);
            ui.checkbox(&mut settings.reopen_last, "Restore open windows on startup");
            ui.add_space(18.0);

            section_title(ui, "Git");
            field_label(ui, "Git executable");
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
            field_label(ui, "Git identity (global user.name / user.email, used for commits)");
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 70.0) / 2.0;
                ui.add(egui::TextEdit::singleline(&mut prefs.name).hint_text("Your Name").desired_width(w));
                ui.add(egui::TextEdit::singleline(&mut prefs.email).hint_text("you@example.com").desired_width(w));
                let changed = (prefs.name.clone(), prefs.email.clone()) != prefs.identity_saved;
                if ui.add_enabled(changed, egui::Button::new("Save")).clicked() {
                    out.save_identity = true;
                }
            });
            ui.add_space(18.0);

            section_title(ui, "External diff tool");
            tool_picker(ui, "diff-tool", &mut settings.diff_tool, &mut settings.diff_cmd, false, git);
            ui.add_space(14.0);
            section_title(ui, "Merge tool");
            tool_picker(ui, "merge-tool", &mut settings.merge_tool, &mut settings.merge_cmd, true, git);
            ui.add_space(18.0);

            section_title(ui, "Updates");
            ui.checkbox(&mut settings.auto_update, "Check for updates automatically");
            hint(ui, "On startup and every 24 hours while MiniGit is open.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let busy = matches!(update, UpdateState::Checking | UpdateState::Installing(_) | UpdateState::Installed(_));
                if ui.add_enabled(!busy, egui::Button::new("Check for Updates")).clicked() {
                    out.check_updates = true;
                }
                match update {
                    UpdateState::Checking => {
                        ui.spinner();
                    }
                    UpdateState::UpToDate => {
                        ui.label(RichText::new("MiniGit is up to date.").size(12.5).color(pal.add_fg));
                    }
                    UpdateState::Available(m) => {
                        ui.label(RichText::new(format!("MiniGit {} is available.", m.version)).size(12.5).color(pal.add_fg));
                    }
                    UpdateState::Failed(e) => {
                        ui.label(RichText::new("Could not check for updates.").size(12.5).color(pal.del_fg)).on_hover_text(e);
                    }
                    UpdateState::Installing(_) => {
                        ui.label("Installing update…");
                    }
                    UpdateState::Installed(_) => {
                        ui.label("Restart to finish the update.");
                    }
                    UpdateState::Idle => {}
                }
            });
        });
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

pub fn shortcuts(ctx: &egui::Context) -> bool {
    let pal = crate::theme::palette(ctx);
    let c = super::cmd();
    let s = super::shift();
    let mut close = false;
    let sections: [(&str, Vec<(&str, String)>); 5] = [
        (
            "Repository",
            vec![
                ("New repository overview window", format!("{c}N")),
                ("Open / clone / new repository", format!("{c}O / {c}{s}O / {c}{s}N")),
                ("Close repository", format!("{c}W")),
                ("Fetch / pull / push", format!("{c}{s}F / {c}{s}L / {c}{s}P")),
                ("New branch / merge / new tag", format!("{c}{s}B / {c}{s}M / {c}{s}T")),
                ("Show in file manager", format!("{c}{s}R")),
                ("Commit", format!("{c}↩")),
            ],
        ),
        (
            "View",
            vec![
                ("Changes / history", format!("{c}1 / {c}2")),
                ("Refresh", format!("{c}R")),
                ("Show / hide log", format!("{c}L")),
                ("Preferences", format!("{c},")),
            ],
        ),
        (
            "Changes file list / tree",
            vec![
                ("Previous / next row", "↑ / ↓".into()),
                ("Collapse / expand folder", "← / →".into()),
                ("Stage / unstage selected file or folder", "Space".into()),
            ],
        ),
        (
            "Diff (when not typing)",
            vec![
                ("Next / previous change", "n / p · j / k".into()),
                ("Unified ⇄ side by side", "u".into()),
                ("Collapse unchanged lines", "c".into()),
                ("Ignore whitespace", "w".into()),
                ("Font size", "+ / −".into()),
            ],
        ),
        ("Mouse", vec![("Stage / unstage a file", "double-click".into()), ("Check out a branch", "double-click".into())]),
    ];
    let modal = dialog_modal(ctx, "shortcuts").show(ctx, |ui| {
        ui.set_width(460.0);
        dialog_title(ui, "Keyboard Shortcuts");
        let max_h = (ctx.content_rect().height() - 200.0).max(160.0);
        egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
            for (title, rows) in &sections {
                section_title(ui, title);
                egui::Grid::new(title).num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    for (action, keys) in rows {
                        ui.label(RichText::new(*action).size(13.0));
                        ui.label(RichText::new(keys).monospace().size(12.0).color(pal.text_dim));
                        ui.end_row();
                    }
                });
                ui.add_space(14.0);
            }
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
    fn validates_ref_names_like_git() {
        for ok in ["main", "feature/x", "v1.0.0", "fix-123", "user/topic_a"] {
            assert_eq!(ref_name_problem(ok), None, "{ok}");
        }
        for bad in ["", "a b", "a..b", "-x", "x/", "x.lock", "a:b", "x/.hidden", ".x", "a//b", "@"] {
            assert!(ref_name_problem(bad).is_some(), "{bad}");
        }
    }
}
