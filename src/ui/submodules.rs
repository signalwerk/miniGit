use crate::app::Intent;
use crate::git::{redact, repo::Snapshot, submodule::Submodule};
use egui::{RichText, Ui};

pub fn status(snap: &Snapshot, module: &Submodule) -> String {
    let file = snap.files.iter().find(|f| f.path == module.path);
    let mut labels = Vec::new();
    if module.checkout.is_none() {
        labels.push("Not initialized");
    }
    if let Some(f) = file {
        if f.kind == crate::git::parse::Kind::Conflict {
            labels.push("Conflict");
        }
        if f.staged() {
            labels.push("Staged");
        }
        if let Some(flags) = &f.sub {
            if flags.commit_changed {
                labels.push("New commit");
            }
            if flags.modified {
                labels.push("Modified");
            }
            if flags.untracked {
                labels.push("Untracked files");
            }
        }
    }
    if labels.is_empty() {
        labels.push("Clean");
    }
    labels.join(" · ")
}

pub fn open(ui: &mut Ui, module: &Submodule, intents: &mut Vec<Intent>) {
    let label = if module.checkout.is_some() { "Open Submodule" } else { "Initialize Submodule…" };
    if ui.button(label).clicked() {
        intents.push(Intent::OpenSubmodule(module.path.clone()));
    }
}

pub fn manage(ui: &mut Ui, module: &Submodule, intents: &mut Vec<Intent>) {
    if module.index.is_empty() {
        super::hint(ui, "Resolve the submodule conflict in Changes first.");
        return;
    }
    if module.checkout.is_some() {
        if ui.button("Check Out Recorded Commit…").clicked() {
            intents.push(Intent::UpdateSubmodule(module.clone(), false));
        }
        if ui.button("Update from Remote…").clicked() {
            intents.push(Intent::UpdateSubmodule(module.clone(), true));
        }
    }
    if ui.button("Edit Submodule…").clicked() {
        intents.push(Intent::EditSubmodule(Some(module.clone())));
    }
    if ui.button(RichText::new("Remove Submodule…").color(crate::theme::palette(ui.ctx()).del_fg)).clicked() {
        intents.push(Intent::RemoveSubmodule(module.clone()));
    }
}

pub fn preview(ui: &mut Ui, snap: &Snapshot, module: &Submodule, intents: &mut Vec<Intent>) {
    let file = snap.files.iter().find(|f| f.path == module.path);
    let flags = file.and_then(|f| f.sub.as_ref());
    egui::Frame::new().inner_margin(16).show(ui, |ui| {
        ui.heading(&module.path);
        ui.label(status(snap, module));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            open(ui, module, intents);
            if let Some(f) = file {
                let conflict = f.kind == crate::git::parse::Kind::Conflict;
                if (f.stageable() || conflict)
                    && module.checkout.is_some()
                    && ui.button(if conflict { "Stage Resolution" } else { "Stage New Commit" }).clicked()
                {
                    intents.push(Intent::Stage(vec![module.path.clone()]));
                }
                if f.staged() && ui.button("Unstage").clicked() {
                    intents.push(Intent::Unstage(vec![module.path.clone()]));
                }
            }
            ui.menu_button("Manage", |ui| manage(ui, module, intents));
        });
        ui.add_space(12.0);
        egui::Grid::new("submodule-info").spacing([14.0, 8.0]).show(ui, |ui| {
            let url = redact(&module.url);
            for (label, value) in [
                ("Repository", url.as_str()),
                ("Tracking branch", if module.branch.is_empty() { "Remote default" } else { &module.branch }),
                (
                    "Parent HEAD",
                    flags.and_then(|s| s.previous.as_deref()).unwrap_or(if file.is_none() { &module.index } else { "—" }),
                ),
                ("Parent index", if module.index.is_empty() { "Unmerged" } else { module.index.as_str() }),
                ("Checked out", module.checkout.as_deref().unwrap_or("—")),
            ] {
                super::hint(ui, label);
                ui.add(egui::Label::new(value).wrap().selectable(true));
                ui.end_row();
            }
        });
        ui.add_space(14.0);
        super::hint(
            ui,
            "Commit file changes in the submodule first. Then stage the new commit here to update the parent repository.",
        );
    });
}
