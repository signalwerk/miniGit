//! The built-in diff view: unified or side by side, with syntax colours,
//! word-level emphasis and collapsible unchanged regions.

use std::collections::HashSet;

use egui::{Align, Align2, Color32, FontId, Layout, Modifiers, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::code::{CodeStyle, line_job, paint_filler, paint_job, paint_line_number};
use super::{DiffSettings, icon_button, keys_free, segmented, toggle, toolbar_frame};
use crate::diff::{DiffOptions, FileDiff, RowKind, diff_docs};
use crate::git::lines::{Action, Edit};
use crate::git::parse::FileStatus;
use crate::highlight::{Highlights, highlight, language_name};
use crate::text::{TextDoc, human_size};
use crate::shortcuts::{self, Command};

mod text_selection;
use text_selection::{Pane, TextHit, TextSelection};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiffMode {
    EditLines,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Item {
    /// Side by side: one diff row.
    Row(usize),
    /// Unified: an unchanged line, a removed line, an added line.
    Both(usize),
    Old(usize),
    New(usize),
    /// Hidden unchanged rows `start..end`.
    Fold(usize, usize),
}

#[derive(Default)]
struct Selection {
    items: HashSet<Item>,
    anchor: Option<usize>,
    drag: Option<Drag>,
}

struct Drag {
    initial: HashSet<Item>,
    subtract: bool,
    end: Option<usize>,
}

pub struct DiffView {
    pub path: String,
    old: TextDoc,
    new: TextDoc,
    old_label: String,
    new_label: String,
    diff: FileDiff,
    hl_old: Highlights,
    hl_new: Highlights,
    lang: Option<&'static str>,
    opts: DiffOptions,
    items: Vec<Item>,
    selection: Selection,
    text: TextSelection,
    items_key: Option<(bool, bool, usize, usize)>,
    hunk_items: Vec<usize>,
    expanded: HashSet<usize>,
    max_chars: usize,
    h_off: f32,
    pending_scroll: Option<f32>,
    current_hunk: Option<usize>,
    /// Width the caller's toolbar actions took last frame.
    actions_w: f32,
}

impl DiffView {
    pub fn new(path: String, old: TextDoc, new: TextDoc, old_label: String, new_label: String, opts: DiffOptions) -> Self {
        let hl_old = highlight(&old, &path);
        let hl_new = highlight(&new, &path);
        let max_chars = old.max_line_chars().max(new.max_line_chars());
        let mut view = Self {
            lang: language_name(&path),
            path,
            diff: FileDiff::default(),
            old,
            new,
            old_label,
            new_label,
            hl_old,
            hl_new,
            opts,
            items: Vec::new(),
            selection: Selection::default(),
            text: TextSelection::default(),
            items_key: None,
            hunk_items: Vec::new(),
            expanded: HashSet::new(),
            max_chars,
            h_off: 0.0,
            pending_scroll: None,
            current_hunk: None,
            actions_w: 300.0,
        };
        view.recompute();
        view
    }

    /// Whether reloaded contents equal what is shown (keeps scroll and folds).
    pub fn same_content(&self, old: &TextDoc, new: &TextDoc) -> bool {
        let same = |a: &TextDoc, b: &TextDoc| a.binary == b.binary && a.lossy == b.lossy && a.size == b.size && a.text == b.text;
        same(&self.old, old) && same(&self.new, new)
    }

    fn recompute(&mut self) {
        self.selection = Selection::default();
        self.diff = if self.is_binary() { FileDiff::default() } else { diff_docs(&self.old, &self.new, self.opts) };
        self.items_key = None;
        self.current_hunk = None;
    }

    fn is_binary(&self) -> bool {
        self.old.binary || self.new.binary
    }

    fn rebuild_items(&mut self, s: &DiffSettings) {
        let key = (s.unified, s.collapse, s.context, self.expanded.len());
        if self.items_key == Some(key) {
            return;
        }
        if self.items_key.is_some_and(|k| k.0 != s.unified) {
            self.selection.items.clear();
        }
        self.text = TextSelection::default();
        self.selection.anchor = None;
        self.selection.drag = None;
        self.items_key = Some(key);
        let rows = &self.diff.rows;
        let mut keep = vec![!s.collapse || self.diff.hunks.is_empty(); rows.len()];
        if s.collapse {
            for h in &self.diff.hunks {
                let from = h.start.saturating_sub(s.context);
                let to = (h.end + s.context).min(rows.len());
                keep[from..to].iter_mut().for_each(|k| *k = true);
            }
        }
        let mut items = Vec::with_capacity(rows.len());
        let mut hunk_items = Vec::with_capacity(self.diff.hunks.len());
        let mut i = 0;
        while i < rows.len() {
            if !keep[i] {
                let start = i;
                while i < rows.len() && !keep[i] {
                    i += 1;
                }
                if i - start > 1 && !self.expanded.contains(&start) {
                    items.push(Item::Fold(start, i));
                } else {
                    for r in start..i {
                        items.push(if s.unified { Item::Both(r) } else { Item::Row(r) });
                    }
                }
                continue;
            }
            match self.diff.hunks.iter().find(|h| h.start == i) {
                Some(h) => {
                    hunk_items.push(items.len());
                    if s.unified {
                        let range = h.start..h.end;
                        items.extend(range.clone().filter(|&r| rows[r].left.is_some()).map(Item::Old));
                        items.extend(range.filter(|&r| rows[r].right.is_some()).map(Item::New));
                    } else {
                        items.extend((h.start..h.end).map(Item::Row));
                    }
                    i = h.end;
                }
                None => {
                    items.push(if s.unified { Item::Both(i) } else { Item::Row(i) });
                    i += 1;
                }
            }
        }
        self.items = items;
        self.hunk_items = hunk_items;
    }

    fn go_to_hunk(&mut self, index: usize, row_h: f32) {
        if let Some(&item) = self.hunk_items.get(index) {
            self.current_hunk = Some(index);
            self.pending_scroll = Some(((item as f32) - 3.0).max(0.0) * row_h);
        }
    }

    fn next_hunk(&mut self, row_h: f32) {
        let n = self.hunk_items.len();
        if n > 0 {
            self.go_to_hunk(self.current_hunk.map_or(0, |c| (c + 1).min(n - 1)), row_h);
        }
    }

    fn prev_hunk(&mut self, row_h: f32) {
        if !self.hunk_items.is_empty() {
            self.go_to_hunk(self.current_hunk.map_or(0, |c| c.saturating_sub(1)), row_h);
        }
    }

    /// Draw the view. `actions` adds buttons to the left of the toolbar.
    pub fn ui(&mut self, ui: &mut Ui, s: &mut DiffSettings, mode: DiffMode, actions: impl FnOnce(&mut Ui)) -> Option<Action> {
        let st = CodeStyle::new(ui.ctx(), s.font_size);
        if keys_free(ui.ctx()) {
            self.keys(ui, s, st.row_h);
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        self.toolbar(ui, s, &st, actions);
        if s.diff != self.opts {
            self.opts = s.diff;
            self.recompute();
        }
        self.rebuild_items(s);
        let editable = mode == DiffMode::EditLines && !self.old.lossy && !self.new.lossy;
        let clear = (self.has_selection() || self.text.selected()) && !ui.ctx().text_edit_focused()
            && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
            && !shortcuts::take(ui.ctx(), |cmd, _| cmd == Command::Clear).is_empty();
        let outside = ui.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| !ui.max_rect().contains(p)));
        let clear_lines = clear && !self.text.selected();
        if clear || outside {
            self.text = TextSelection::default();
        }
        if !editable || clear_lines {
            self.selection = Selection::default();
        }
        if self.is_binary() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Binary file").size(18.0).strong());
                ui.add_space(6.0);
                let size = |d: &TextDoc| if d.size == 0 { "—".to_owned() } else { human_size(d.size as u64) };
                ui.label(
                    RichText::new(format!("{}  →  {}", size(&self.old), size(&self.new))).color(st.pal.text_dim),
                );
            });
            return None;
        }
        if self.diff.rows.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Empty file").color(st.pal.text_dim));
            });
            return None;
        }
        let keyboard = if self.has_selection() && keys_free(ui.ctx()) {
            shortcuts::take(ui.ctx(), |cmd, _| matches!(cmd, Command::StageLines | Command::DiscardLines))
                .into_iter().find_map(|(cmd, repeat)| match (cmd, repeat) {
                    (Command::StageLines, false) => Some(Action::Stage),
                    (Command::DiscardLines, false) => Some(Action::Discard),
                    _ => None,
                })
        } else { None };
        let action = self.headers(ui, &st, s.unified).or(keyboard);
        self.body(ui, &st, s.unified, editable);
        if self.text.selected() && keys_free(ui.ctx()) && !shortcuts::current(ui.ctx()).1
            && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
            && ui.input(|i| i.events.contains(&egui::Event::Copy))
        {
            ui.ctx().copy_text(self.selected_text());
        }
        action
    }

    pub fn has_text_selection(&self) -> bool {
        self.text.selected()
    }

    pub fn has_selection(&self) -> bool {
        !self.selection.items.is_empty()
    }

    pub fn edit(&self, file: &FileStatus, action: Action) -> Edit {
        let items = &self.selection.items;
        Edit::new(file, &self.old, &self.new, &self.diff, action, |r| {
            let both = items.contains(&Item::Row(r));
            let row = &self.diff.rows[r];
            (row.left.is_some() && (both || items.contains(&Item::Old(r))),
             row.right.is_some() && (both || items.contains(&Item::New(r))))
        })
    }

    fn changed(&self, item: Item) -> bool {
        match item {
            Item::Row(r) => self.diff.rows[r].kind != RowKind::Equal,
            Item::Old(_) | Item::New(_) => true,
            _ => false,
        }
    }

    fn start_selection(&mut self, index: usize, modifiers: Modifiers) {
        let item = self.items[index];
        if !modifiers.shift || self.selection.anchor.is_none() {
            self.selection.anchor = Some(index);
        }
        self.selection.drag = Some(Drag {
            subtract: !modifiers.shift && self.selection.items.contains(&item),
            initial: self.selection.items.clone(),
            end: None,
        });
        self.extend_selection(index);
    }

    fn extend_selection(&mut self, end: usize) {
        let (Some(start), Some(drag)) = (self.selection.anchor, &self.selection.drag) else { return };
        if drag.end == Some(end) {
            return;
        }
        let mut items = drag.initial.clone();
        for &item in &self.items[start.min(end)..=start.max(end)] {
            if drag.subtract {
                items.remove(&item);
            } else if self.changed(item) {
                items.insert(item);
            }
        }
        self.selection.items = items;
        self.selection.drag.as_mut().unwrap().end = Some(end);
    }

    fn keys(&mut self, ui: &mut Ui, s: &mut DiffSettings, row_h: f32) {
        use Command::*;
        let actions = shortcuts::take(ui.ctx(), |cmd, _| {
            matches!(cmd, Next | NextAlt | Previous | PreviousAlt | Layout | Collapse | Whitespace | Larger | LargerAlt | Smaller)
        });
        for (cmd, repeat) in actions {
            match cmd {
                Next | NextAlt => self.next_hunk(row_h),
                Previous | PreviousAlt => self.prev_hunk(row_h),
                Layout if !repeat => s.unified ^= true,
                Collapse if !repeat => s.collapse ^= true,
                Whitespace if !repeat => s.diff.ignore_whitespace ^= true,
                Larger | LargerAlt => s.font_size = (s.font_size + 1.0).min(28.0),
                Smaller => s.font_size = (s.font_size - 1.0).max(8.0),
                _ => {}
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, s: &mut DiffSettings, st: &CodeStyle, actions: impl FnOnce(&mut Ui)) {
        let bindings = shortcuts::current(ui.ctx()).0;
        let toggles = |ui: &mut Ui, s: &mut DiffSettings| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                toggle(ui, &mut s.diff.ignore_whitespace, "Whitespace", &bindings.tip(Command::Whitespace, "Ignore whitespace changes"));
                toggle(ui, &mut s.collapse, "↕ Collapse", &bindings.tip(Command::Collapse, "Hide unchanged lines"));
                segmented(
                    ui,
                    &mut s.unified,
                    &[(true, "☰ Unified", &bindings.tip(Command::Layout, "One column")), (false, "◫ Split", &bindings.tip(Command::Layout, "Side by side"))],
                );
            });
        };
        // Width of the view options, measured once (they never change size).
        const TOGGLES_W: f32 = 330.0;
        toolbar_frame(st.pal).show(ui, |ui| {
            ui.set_width(ui.available_width());
            // When the actions and view options do not fit side by side, use two rows.
            if ui.available_width() < self.actions_w + TOGGLES_W {
                ui.spacing_mut().item_spacing.y = 4.0;
                let row = ui.horizontal(|ui| actions(ui));
                self.actions_w = row.response.rect.width();
                ui.horizontal(|ui| toggles(ui, s));
            } else {
                ui.horizontal(|ui| {
                    let start = ui.cursor().left();
                    actions(ui);
                    self.actions_w = ui.cursor().left() - start;
                    toggles(ui, s);
                });
            }
        });
    }

    /// Which versions are compared, change navigation and counts.
    fn headers(&mut self, ui: &mut Ui, st: &CodeStyle, unified: bool) -> Option<Action> {
        let pal = st.pal;
        let bindings = shortcuts::current(ui.ctx()).0;
        let h = 26.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(rect, 0.0, pal.panel);
        p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, pal.border));
        let font = FontId::proportional(12.0);
        let text_w = |text: &str| p.layout_no_wrap(text.to_owned(), font.clone(), pal.text_dim).size().x;
        // Width of one "± label" pair, as painted by `label` below.
        let label_w = |text: &str| 24.0 + text_w(text);

        // Navigation and counts first (right-aligned), so the labels get what is left.
        let mut right = ui.new_child(
            egui::UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 0.0))).layout(Layout::right_to_left(Align::Center)),
        );
        if self.text.selected() {
            if right.button("Copy").on_hover_text(format!("Copy selected text ({}C)", super::cmd())).clicked() {
                ui.ctx().copy_text(self.selected_text());
            }
            if icon_button(&mut right, "×", &bindings.tip(Command::Clear, "Clear selected text"), true).clicked() {
                self.text = TextSelection::default();
            }
        }
        if self.has_selection() {
            let stage = right.button("Stage Lines").on_hover_text(bindings.tip(Command::StageLines, "Stage the selected changes")).clicked();
            let discard = right.button("Discard Lines")
                .on_hover_text(bindings.tip(Command::DiscardLines, "Discard the selected changes after confirmation")).clicked();
            if icon_button(&mut right, "×", &bindings.tip(Command::Clear, "Clear marked lines"), true).clicked() {
                self.selection = Selection::default();
            }
            let count = self.selection.items.len();
            let unit = if unified { "line" } else { "row" };
            if right.available_width() > 110.0 {
                p.text(pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER,
                    format!("{count} {unit}{} selected", if count == 1 { "" } else { "s" }), font, pal.text);
            }
            return if stage { Some(Action::Stage) } else if discard { Some(Action::Discard) } else { None };
        }
        let n = self.diff.hunks.len();
        if icon_button(&mut right, "⏷", &bindings.tip(Command::Next, "Next change"), n > 0).clicked() {
            self.next_hunk(st.row_h);
        }
        if icon_button(&mut right, "⏶", &bindings.tip(Command::Previous, "Previous change"), n > 0).clicked() {
            self.prev_hunk(st.row_h);
        }
        let status = match (n, self.current_hunk) {
            (0, _) => "No differences".to_owned(),
            (n, Some(c)) => format!("{} of {n}", c + 1),
            (n, None) => format!("{n} change{}", if n == 1 { "" } else { "s" }),
        };
        right.label(RichText::new(status).size(12.0).color(pal.text));
        if n > 0 {
            right.label(RichText::new(format!("−{}", self.diff.removed)).size(12.0).color(pal.del_fg).monospace());
            right.label(RichText::new(format!("+{}", self.diff.added)).size(12.0).color(pal.add_fg).monospace());
        }
        let labels_end = |right: &Ui| right.min_rect().left() - 12.0;
        let wanted = if unified {
            rect.left() + label_w(&self.old_label) + 8.0 + label_w(&self.new_label)
        } else {
            rect.left() + rect.width() / 2.0 + label_w(&self.new_label)
        };
        if let Some(lang) = self.lang
            && wanted + text_w(lang) + 8.0 < labels_end(&right)
        {
            right.label(RichText::new(lang).size(12.0).color(pal.text_dim));
        }
        let limit = labels_end(&right);

        let label = |x: f32, max_x: f32, sign: &str, color: Color32, text: &str| -> f32 {
            if max_x - x < 40.0 {
                return x;
            }
            p.text(pos2(x + 10.0, rect.center().y), Align2::LEFT_CENTER, sign, FontId::monospace(12.0), color);
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font.clone(), pal.text_dim);
            job.wrap = egui::text::TextWrapping::truncate_at_width(max_x - x - 24.0);
            let galley = p.layout_job(job);
            let pos = pos2(x + 24.0, rect.center().y - galley.size().y / 2.0);
            let end = pos.x + galley.size().x;
            p.galley(pos, galley, pal.text_dim);
            end
        };
        if unified {
            // Share the space so a long old label cannot push the new one out.
            let old_w = label_w(&self.old_label);
            let room = limit - rect.left();
            let old_max = if old_w + 8.0 + label_w(&self.new_label) <= room { old_w } else { (room / 2.0 - 4.0).min(old_w) };
            let end = label(rect.left(), rect.left() + old_max + 1.0, "−", pal.del_fg, &self.old_label);
            label(end + 8.0, limit, "+", pal.add_fg, &self.new_label);
        } else {
            let half = rect.width() / 2.0;
            label(rect.left(), rect.left() + half - 8.0, "−", pal.del_fg, &self.old_label);
            label(rect.left() + half, limit, "+", pal.add_fg, &self.new_label);
            p.vline(rect.left() + half, rect.y_range(), Stroke::new(1.0, pal.border));
        }
        None
    }

    fn body(&mut self, ui: &mut Ui, st: &CodeStyle, unified: bool, editable: bool) {
        let pal = st.pal;
        let max_line = self.old.len().max(self.new.len());
        let gutter = st.gutter_width(max_line) + if editable { 12.0 } else { 0.0 };
        let body_rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(body_rect, 0.0, pal.bg);
        let mut area = egui::ScrollArea::vertical().id_salt("diff-body").auto_shrink([false, false]);
        if let Some(offset) = self.pending_scroll.take() {
            area = area.vertical_scroll_offset(offset);
        }
        let text_w = if unified { body_rect.width() - 2.0 * gutter - 16.0 } else { body_rect.width() / 2.0 - gutter };
        let h_max = (self.max_chars as f32 * st.char_w + 40.0 - text_w).max(0.0);
        self.h_off = self.h_off.clamp(0.0, h_max);
        let mut toggle_fold = None;
        area.show_rows(ui, st.row_h, self.items.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width();
            let mut drag = None;
            if self.selection.drag.is_some() || self.text.dragging {
                if let Some(pos) = ui.ctx().pointer_interact_pos() {
                    let y = pos.y.clamp(body_rect.top(), body_rect.bottom().max(body_rect.top()));
                    let index = range.start + ((y - ui.cursor().top()) / st.row_h) as usize;
                    let index = index.min(self.items.len() - 1);
                    if self.text.dragging {
                        drag = Some((index, pos.x));
                    } else {
                        self.extend_selection(index);
                    }
                    if y != pos.y && ui.input(|i| i.pointer.primary_down()) {
                        let speed = ((y - pos.y) * 12.0).clamp(-900.0, 900.0);
                        let delta = speed * ui.input(|i| i.stable_dt.min(0.05));
                        ui.scroll_with_delta_animation(vec2(0.0, delta), egui::style::ScrollAnimation::none());
                        ui.ctx().request_repaint();
                    }
                }
                if !ui.input(|i| i.pointer.primary_down()) {
                    self.selection.drag = None;
                    self.text.dragging = false;
                }
            }
            for index in range {
                let item = self.items[index];
                let fold = matches!(item, Item::Fold(..));
                let sense = if fold { Sense::click() } else { Sense::click_and_drag() };
                let (rect, response) = ui.allocate_exact_size(vec2(width, st.row_h), sense);
                // Only the gutter starts a line gesture. A drag keeps its original
                // purpose even when it crosses a gutter or the split divider.
                let gutters = match item {
                    _ if !editable || !self.changed(item) => [None, None],
                    Item::Row(r) => [
                        self.diff.rows[r].left.map(|_| rect.left()..rect.left() + gutter),
                        self.diff.rows[r].right.map(|_| rect.center().x..rect.center().x + gutter),
                    ],
                    _ => [Some(rect.left()..rect.left() + 2.0 * gutter + 16.0), None],
                };
                let in_gutter = response.contains_pointer() && response.enabled()
                    && ui.ctx().pointer_interact_pos().is_some_and(|pos| gutters.iter().flatten().any(|g| g.contains(&pos.x)));
                if in_gutter && ui.input(|i| i.pointer.primary_pressed()) {
                    self.start_selection(index, ui.input(|i| i.modifiers));
                    if !ui.input(|i| i.pointer.primary_down()) {
                        self.selection.drag = None;
                    }
                    ui.ctx().request_repaint();
                }
                if in_gutter && response.hovered() && !self.text.dragging {
                    response.clone().on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Click or drag to mark or unmark lines. Shift-click extends the range.");
                }
                let hit = if !fold && (!in_gutter || drag.is_some()) && self.selection.drag.is_none() {
                    self.text.pointer(&response, drag.filter(|(row, _)| *row == index).map(|(_, x)| x))
                } else { None };
                let painter = ui.painter_at(rect);
                match item {
                    Item::Fold(start, end) => {
                        let hovered = response.hovered();
                        painter.rect_filled(rect, 0.0, if hovered { pal.accent_bg } else { pal.fold_bg });
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            format!("⋯  {} unchanged lines", end - start),
                            FontId::proportional(12.0),
                            if hovered { pal.accent } else { pal.text_dim },
                        );
                        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            toggle_fold = Some(start);
                        }
                    }
                    Item::Row(r) => self.paint_split_row(&painter, rect, index, r, gutter, hit, st),
                    Item::Both(r) | Item::Old(r) | Item::New(r) => {
                        self.paint_unified_row(&painter, rect, index, r, gutter, hit, st)
                    }
                }
                for g in gutters.into_iter().flatten() {
                    let center = pos2(g.start + 10.0, rect.center().y);
                    paint_line_checkbox(&painter, center, self.selection.items.contains(&item), st);
                }
            }
        });
        if let Some(start) = toggle_fold {
            self.expanded.insert(start);
        }
        // Horizontal scrolling of the code columns (trackpad or shift + wheel).
        if ui.rect_contains_pointer(body_rect) {
            let dx = ui.input(|i| i.smooth_scroll_delta.x);
            if dx != 0.0 {
                self.h_off = (self.h_off - dx).clamp(0.0, h_max);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_unified_row(&mut self, p: &egui::Painter, rect: Rect, index: usize, r: usize, gutter: f32, hit: Option<TextHit>, st: &CodeStyle) {
        let item = self.items[index];
        let pal = st.pal;
        let row = &self.diff.rows[r];
        let (bg, gutter_bg, emph_bg, marker, marker_color) = match item {
            Item::Old(_) => (Some(pal.del_bg), pal.del_gutter, pal.del_emph, "−", pal.del_fg),
            Item::New(_) => (Some(pal.add_bg), pal.add_gutter, pal.add_emph, "+", pal.add_fg),
            _ => (None, pal.gutter_bg, Color32::TRANSPARENT, "", pal.text_dim),
        };
        let gutters = Rect::from_min_size(rect.min, vec2(gutter * 2.0, rect.height()));
        let selected = self.selection.items.contains(&item);
        let (gutter_bg, fg) = if selected { (pal.accent, pal.bg) } else { (gutter_bg, pal.gutter_fg) };
        p.rect_filled(gutters, 0.0, gutter_bg);
        if let Some(bg) = bg {
            p.rect_filled(rect.with_min_x(gutters.right()), 0.0, bg);
        }
        let old_no = (!matches!(item, Item::New(_))).then_some(row.left).flatten().map(|l| l + 1);
        let new_no = (!matches!(item, Item::Old(_))).then_some(row.right).flatten().map(|l| l + 1);
        paint_line_number(p, Rect::from_min_size(rect.min, vec2(gutter, rect.height())), old_no, fg, st);
        paint_line_number(
            p,
            Rect::from_min_size(pos2(rect.left() + gutter, rect.top()), vec2(gutter, rect.height())),
            new_no,
            fg,
            st,
        );
        p.text(
            pos2(gutters.right() + 8.0, rect.center().y),
            Align2::CENTER_CENTER,
            marker,
            st.font.clone(),
            marker_color,
        );
        let (text, spans, emph) = match item {
            Item::New(_) => {
                let l = row.right.unwrap_or(0);
                (self.new.line(l), self.hl_new.line(l), row.right_emph.as_slice())
            }
            Item::Old(_) => {
                let l = row.left.unwrap_or(0);
                (self.old.line(l), self.hl_old.line(l), row.left_emph.as_slice())
            }
            _ => {
                let l = row.right.unwrap_or(0);
                (self.new.line(l), self.hl_new.line(l), &[][..])
            }
        };
        let text_rect = rect.with_min_x(gutters.right() + 18.0);
        let galley = paint_job(p, text_rect, line_job(text, spans, emph, emph_bg, st), self.h_off, st);
        self.text.cell(p, index, Pane::Unified, text_rect, self.h_off, &galley, text, hit, st);
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_split_row(&mut self, p: &egui::Painter, rect: Rect, index: usize, r: usize, gutter: f32, hit: Option<TextHit>, st: &CodeStyle) {
        let pal = st.pal;
        let row = &self.diff.rows[r];
        let half = rect.width() / 2.0;
        let sides = [
            (Pane::Left, rect.left(), row.left, &self.old, &self.hl_old, &row.left_emph, pal.del_bg, pal.del_gutter, pal.del_emph),
            (Pane::Right, rect.left() + half, row.right, &self.new, &self.hl_new, &row.right_emph, pal.add_bg, pal.add_gutter, pal.add_emph),
        ];
        for (pane, x, line, doc, hl, emph, bg, gutter_bg, emph_bg) in sides {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(half, rect.height()));
            let changed = row.kind != RowKind::Equal;
            let Some(l) = line else {
                paint_filler(p, cell, st);
                continue;
            };
            let gutter_rect = Rect::from_min_size(cell.min, vec2(gutter, cell.height()));
            let selected = self.selection.items.contains(&Item::Row(r));
            p.rect_filled(gutter_rect, 0.0, if selected { pal.accent } else if changed { gutter_bg } else { pal.gutter_bg });
            if changed {
                p.rect_filled(cell.with_min_x(gutter_rect.right()), 0.0, bg);
            }
            paint_line_number(p, gutter_rect, Some(l + 1), if selected { pal.bg } else { pal.gutter_fg }, st);
            let text_rect = cell.with_min_x(gutter_rect.right() + 8.0);
            let emph: &[std::ops::Range<usize>] = if changed { emph } else { &[] };
            let text = doc.line(l);
            let galley = paint_job(p, text_rect, line_job(text, hl.line(l), emph, emph_bg, st), self.h_off, st);
            self.text.cell(p, index, pane, text_rect, self.h_off, &galley, text, hit, st);
        }
        p.vline(rect.left() + half, rect.y_range(), Stroke::new(1.0, pal.border));
    }
}

fn paint_line_checkbox(painter: &egui::Painter, center: egui::Pos2, checked: bool, st: &CodeStyle) {
    let color = if checked { st.pal.bg } else { st.pal.gutter_fg };
    let rect = Rect::from_center_size(center, vec2(12.0, 12.0));
    painter.rect_stroke(rect, 2.5, Stroke::new(1.0, color), egui::StrokeKind::Inside);
    if checked {
        let corner = center + vec2(-1.0, 3.0);
        let stroke = Stroke::new(1.6, color);
        painter.line_segment([center + vec2(-3.5, 0.0), corner], stroke);
        painter.line_segment([corner, center + vec2(3.5, -3.0)], stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(old: &str, new: &str) -> DiffView {
        DiffView::new(
            "a.rs".into(),
            TextDoc::from_string(old.into()),
            TextDoc::from_string(new.into()),
            "old".into(),
            "new".into(),
            DiffOptions::default(),
        )
    }

    #[test]
    fn pointer_drag_selects_a_replacement_and_the_header_stages_it() {
        use egui::{Event, PointerButton};
        let mut v = view("before\nremoved\nend\n", "before\ninserted\nend\n");
        let ctx = egui::Context::default();
        let mut settings = DiffSettings::default();
        let mut frame = |v: &mut DiffView, events: Vec<Event>| {
            let mut action = None;
            let mut out = ctx.run_ui(egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 400.0))),
                ..Default::default()
            }, |ui| {
                action = v.ui(ui, &mut settings, DiffMode::EditLines, |_| {});
            });
            out.textures_delta.clear();
            let mut positions = std::collections::HashMap::new();
            for shape in out.shapes {
                if let egui::Shape::Text(t) = shape.shape {
                    positions.insert(t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5);
                }
            }
            (action, positions)
        };
        let button = |pos, pressed| Event::PointerButton {
            pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
        };
        let (_, pos) = frame(&mut v, vec![]);
        let (a, b) = (pos2(10.0, pos["removed"].y), pos2(10.0, pos["inserted"].y));
        frame(&mut v, vec![Event::PointerMoved(a), button(a, true)]);
        assert_eq!(v.selection.items, HashSet::from([Item::Old(1)]));
        frame(&mut v, vec![Event::PointerMoved(b)]);
        frame(&mut v, vec![button(b, false)]);
        let (from, to) = (pos["removed"], pos["inserted"]);
        frame(&mut v, vec![Event::PointerMoved(from), button(from, true)]);
        frame(&mut v, vec![Event::PointerMoved(to)]);
        frame(&mut v, vec![button(to, false)]);
        let text = v.selected_text();
        assert!(text.contains('\n'));
        assert_eq!(v.selection.items, HashSet::from([Item::Old(1), Item::New(1)]));
        for count in [1, 2] {
            frame(&mut v, vec![Event::PointerMoved(a), button(a, true)]);
            frame(&mut v, vec![button(a, false)]);
            assert_eq!(v.selection.items.len(), count);
            assert!(v.selection.items.contains(&Item::New(1)));
            assert_eq!(v.selected_text(), text);
        }
        let (_, pos) = frame(&mut v, vec![Event::Copy]);
        assert!(pos.contains_key("Copy"));
        for (label, expected) in [("Stage Lines", Action::Stage), ("Discard Lines", Action::Discard)] {
            let p = pos[label];
            frame(&mut v, vec![Event::PointerMoved(p), button(p, true)]);
            assert_eq!(frame(&mut v, vec![button(p, false)]).0, Some(expected));
        }
    }

    #[test]
    fn copies_source_text_by_glyph_in_both_layouts_and_modes() {
        use egui::{Event, OutputCommand, PointerButton, text::CharIndex};
        let button = |pos, pressed| Event::PointerButton {
            pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
        };
        let at = |out: &egui::FullOutput, label: &str, column| {
            out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + vec2(t.galley.rows[0].x_offset(CharIndex(column)), t.galley.size().y * 0.5))
                }
                _ => None,
            }).unwrap_or_else(|| panic!("Missing {label}"))
        };
        let copied = |out: egui::FullOutput| out.platform_output.commands.into_iter().find_map(|cmd| match cmd {
            OutputCommand::CopyText(text) => Some(text),
            _ => None,
        });
        for (unified, mode) in [true, false].into_iter().flat_map(|u| [DiffMode::ReadOnly, DiffMode::EditLines].map(|m| (u, m))) {
            let mut v = view("café\tone\n\noldest\nfinish\n", "café\tone\n\nnewest\nextra\nfinish\n");
            let ctx = egui::Context::default();
            let mut settings = DiffSettings { unified, collapse: false, ..Default::default() };
            let mut frame = |events| {
                let mut out = ctx.run_ui(egui::RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 400.0))),
                    ..Default::default()
                }, |ui| {
                    assert_eq!(v.ui(ui, &mut settings, mode, |_| {}), None);
                    assert!(!v.has_selection());
                });
                out.textures_delta.clear();
                out
            };
            let layout = frame(vec![]);
            let a = at(&layout, "café    one", 2);
            let b = at(&layout, "finish", 3);
            let (from, to) = if unified { (b, a) } else { (a, b) };
            frame(vec![Event::PointerMoved(from), button(from, true)]);
            frame(vec![Event::PointerMoved(to)]);
            let selected = frame(vec![button(to, false)]);
            let expected = if unified { "fé\tone\n\noldest\nnewest\nextra\nfin" } else { "fé\tone\n\noldest\nfin" };
            assert_eq!(copied(frame(vec![Event::Copy])).as_deref(), Some(expected));

            let copy = at(&selected, "Copy", 2);
            frame(vec![Event::PointerMoved(copy), button(copy, true)]);
            assert_eq!(copied(frame(vec![button(copy, false)])).as_deref(), Some(expected));

            if !unified {
                let right = at(&layout, "newest", 1);
                let left = at(&layout, "oldest", 2);
                frame(vec![Event::PointerMoved(right), button(right, true)]);
                frame(vec![Event::PointerMoved(left)]);
                frame(vec![button(left, false)]);
                assert_eq!(copied(frame(vec![Event::Copy])).as_deref(), Some("n"));
            }
            let escape = Event::Key {
                key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE,
            };
            frame(vec![escape]);
            assert_eq!(copied(frame(vec![Event::Copy])), None);
        }
    }

    #[test]
    fn split_ranges_skip_context_and_allow_disjoint_changes() {
        let mut v = view("one\nsame\nold\n", "two\nsame\nnew\nextra\n");
        v.rebuild_items(&DiffSettings { unified: false, ..Default::default() });
        v.start_selection(0, Modifiers::NONE);
        v.start_selection(3, Modifiers::SHIFT);
        assert_eq!(v.selection.items, HashSet::from([Item::Row(0), Item::Row(2), Item::Row(3)]));
        v.start_selection(2, Modifiers::COMMAND);
        assert_eq!(v.selection.items, HashSet::from([Item::Row(0), Item::Row(3)]));
        v.rebuild_items(&DiffSettings::default());
        assert!(!v.has_selection());
    }

    #[test]
    fn unchanged_contents_are_visible_even_with_collapse_enabled() {
        let text: String = (0..20).map(|i| format!("line {i}\n")).collect();
        let mut v = view(&text, &text);
        v.rebuild_items(&DiffSettings::default());
        assert_eq!(v.items, (0..20).map(Item::Both).collect::<Vec<_>>());
        assert!(v.hunk_items.is_empty());
    }

    #[test]
    fn unified_items_group_removals_before_additions_and_fold_context() {
        let old: String = (0..20).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "LINE ten\n");
        let mut v = view(&old, &new);
        let s = DiffSettings { context: 2, ..Default::default() };
        v.rebuild_items(&s);
        assert_eq!(v.items.first(), Some(&Item::Fold(0, 8)));
        assert!(v.items.contains(&Item::Old(10)) && v.items.contains(&Item::New(10)));
        let old_pos = v.items.iter().position(|i| *i == Item::Old(10)).unwrap();
        assert_eq!(v.items[old_pos + 1], Item::New(10));
        assert_eq!(v.items.last(), Some(&Item::Fold(13, 20)));
        assert_eq!(v.hunk_items, vec![old_pos]);

        v.expanded.insert(0);
        v.rebuild_items(&s);
        assert_eq!(v.items.first(), Some(&Item::Both(0)));

        let split = DiffSettings { unified: false, collapse: false, ..s };
        v.rebuild_items(&split);
        assert_eq!(v.items.len(), 20);
    }
}
