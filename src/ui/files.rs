//! Shared flat/tree file lists. Indices keep actions tied to the original paths.

use std::collections::BTreeMap;

use egui::Ui;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FileListSettings {
    pub tree: bool,
    pub show_unchanged: bool,
}

pub enum Entry<'a> {
    File { index: usize, tree: bool },
    Folder { name: &'a str, path: &'a str, id: egui::Id, indices: &'a [usize] },
}

#[derive(Clone, Copy)]
enum Folders {
    Plain,
    Controls(egui::Id),
    WithMenu(fn(&egui::Response, &str)),
}

#[derive(Default)]
struct Tree<'a> {
    dirs: BTreeMap<&'a str, Tree<'a>>,
    files: Vec<(&'a str, usize)>,
    indices: Vec<usize>,
}

impl<'a> Tree<'a> {
    fn insert(&mut self, path: &'a str, index: usize) {
        self.indices.push(index);
        if let Some((dir, rest)) = path.split_once('/') {
            self.dirs.entry(dir).or_default().insert(rest, index);
        } else {
            self.files.push((path, index));
        }
    }

    fn show(&mut self, ui: &mut Ui, prefix: &str, folders: Folders, entry: &mut impl FnMut(&mut Ui, Entry<'_>)) {
        for (name, dir) in &mut self.dirs {
            let path = format!("{prefix}/{name}");
            if let Folders::Controls(root) = folders {
                // Recursive disclosure must also reach folders under closed ancestors.
                let id = root.with(path.trim_start_matches('/'));
                egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
                    .show_header(ui, |ui| {
                        entry(ui, Entry::Folder { name, path: path.trim_start_matches('/'), id, indices: &dir.indices });
                    })
                    .body(|ui| dir.show(ui, &path, folders, entry));
            } else {
                let header = egui::CollapsingHeader::new(*name).id_salt(&path).default_open(true)
                    .show(ui, |ui| dir.show(ui, &path, folders, entry));
                if let Folders::WithMenu(menu) = folders {
                    menu(&header.header_response, path.trim_start_matches('/'));
                }
            }
        }
        self.files.sort_by_key(|(name, _)| *name);
        for (_, index) in &self.files {
            entry(ui, Entry::File { index: *index, tree: true });
        }
    }
}

pub fn show(ui: &mut Ui, id: &str, tree: bool, paths: &[&str], mut entry: impl FnMut(&mut Ui, usize, bool)) {
    render(ui, id, tree, Folders::Plain, paths, |ui, node| {
        if let Entry::File { index, tree } = node {
            entry(ui, index, tree);
        }
    });
}

pub fn show_with_folder_menu(
    ui: &mut Ui, id: &str, paths: &[&str], menu: fn(&egui::Response, &str), mut entry: impl FnMut(&mut Ui, usize),
) {
    render(ui, id, true, Folders::WithMenu(menu), paths, |ui, node| {
        if let Entry::File { index, .. } = node {
            entry(ui, index);
        }
    });
}

pub fn show_with_controls(ui: &mut Ui, id: &str, tree: bool, paths: &[&str], entry: impl FnMut(&mut Ui, Entry<'_>)) {
    render(ui, id, tree, Folders::Controls(ui.make_persistent_id(id)), paths, entry);
}

fn render(ui: &mut Ui, id: &str, tree: bool, folders: Folders, paths: &[&str], mut entry: impl FnMut(&mut Ui, Entry<'_>)) {
    ui.push_id(id, |ui| {
        if tree {
            let mut root = Tree::default();
            for (index, path) in paths.iter().enumerate() {
                root.insert(path, index);
            }
            root.show(ui, "", folders, &mut entry);
        } else {
            for index in 0..paths.len() {
                entry(ui, Entry::File { index, tree: false });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_controls_receive_only_their_descendant_files() {
        let paths = ["src/a.rs", "src/nested/b.rs", "tests/a.rs", "README.md"];
        let ctx = egui::Context::default();
        let mut groups = Vec::new();
        let mut leaves = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            groups.clear();
            leaves.clear();
            show_with_controls(ui, "test-folder-controls", true, &paths, |ui, entry| match entry {
                Entry::Folder { indices, name, .. } => {
                    ui.label(name);
                    groups.push(indices.iter().map(|i| paths[*i]).collect::<Vec<_>>());
                }
                Entry::File { index, .. } => {
                    leaves.push(paths[index]);
                    ui.label(paths[index]);
                }
            });
        });
        output.textures_delta.clear();
        assert_eq!(groups, [vec!["src/a.rs", "src/nested/b.rs"], vec!["src/nested/b.rs"], vec!["tests/a.rs"]]);
        leaves.sort();
        let mut expected = paths.to_vec();
        expected.sort();
        assert_eq!(leaves, expected);
    }

    #[test]
    fn tree_preserves_original_paths_for_duplicate_file_names() {
        let paths = ["tests/a.rs", "src/nested/a.rs", "src/a.rs", "README.md"];
        for tree in [false, true] {
            let ctx = egui::Context::default();
            let mut shown = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                shown.clear();
                show(ui, "test-files", tree, &paths, |ui, index, is_tree| {
                    assert_eq!(is_tree, tree);
                    shown.push(paths[index]);
                    ui.label(paths[index]);
                });
            });
            output.textures_delta.clear();
            if tree {
                assert_eq!(shown, ["src/nested/a.rs", "src/a.rs", "tests/a.rs", "README.md"]);
            } else {
                assert_eq!(shown, paths);
            }
        }
    }
}
