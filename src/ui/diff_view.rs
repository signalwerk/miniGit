//! The built-in diff view: unified or side by side, with syntax colours,
//! word-level emphasis and collapsible unchanged regions.

use std::collections::HashSet;

use egui::{Align, Align2, Color32, FontId, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::code::{CodeStyle, line_job, paint_filler, paint_job, paint_line_number};
use super::{DiffSettings, icon_button, keys_free, segmented, toggle, toolbar_frame};
use crate::diff::{DiffOptions, FileDiff, RowKind, diff_docs};
use crate::highlight::{Highlights, highlight, language_name};
use crate::text::{TextDoc, human_size};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        let same = |a: &TextDoc, b: &TextDoc| a.binary == b.binary && a.size == b.size && a.text == b.text;
        same(&self.old, old) && same(&self.new, new)
    }

    fn recompute(&mut self) {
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
    pub fn ui(&mut self, ui: &mut Ui, s: &mut DiffSettings, actions: impl FnOnce(&mut Ui)) {
        if s.diff != self.opts {
            self.opts = s.diff;
            self.recompute();
        }
        let st = CodeStyle::new(ui.ctx(), s.font_size);
        self.rebuild_items(s);
        if keys_free(ui.ctx()) {
            self.keys(ui, s, st.row_h);
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        self.toolbar(ui, s, &st, actions);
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
            return;
        }
        if self.diff.rows.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Empty file").color(st.pal.text_dim));
            });
            return;
        }
        self.headers(ui, &st, s.unified);
        self.body(ui, &st, s.unified);
    }

    fn keys(&mut self, ui: &mut Ui, s: &mut DiffSettings, row_h: f32) {
        let (next, prev, uni, col, ws, bigger, smaller) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::N) || i.consume_key(Modifiers::NONE, Key::J),
                i.consume_key(Modifiers::NONE, Key::P) || i.consume_key(Modifiers::NONE, Key::K),
                i.consume_key(Modifiers::NONE, Key::U),
                i.consume_key(Modifiers::NONE, Key::C),
                i.consume_key(Modifiers::NONE, Key::W),
                i.consume_key(Modifiers::NONE, Key::Plus) || i.consume_key(Modifiers::NONE, Key::Equals),
                i.consume_key(Modifiers::NONE, Key::Minus),
            )
        });
        if next {
            self.next_hunk(row_h);
        }
        if prev {
            self.prev_hunk(row_h);
        }
        s.unified ^= uni;
        s.collapse ^= col;
        s.diff.ignore_whitespace ^= ws;
        if bigger {
            s.font_size = (s.font_size + 1.0).min(28.0);
        }
        if smaller {
            s.font_size = (s.font_size - 1.0).max(8.0);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, s: &mut DiffSettings, st: &CodeStyle, actions: impl FnOnce(&mut Ui)) {
        let toggles = |ui: &mut Ui, s: &mut DiffSettings| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                toggle(ui, &mut s.diff.ignore_whitespace, "Whitespace", "Ignore whitespace changes  (w)");
                toggle(ui, &mut s.collapse, "↕ Collapse", "Hide unchanged lines  (c)");
                segmented(
                    ui,
                    &mut s.unified,
                    &[(true, "☰ Unified", "One column  (u)"), (false, "◫ Split", "Side by side  (u)")],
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
    fn headers(&mut self, ui: &mut Ui, st: &CodeStyle, unified: bool) {
        let pal = st.pal;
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
        let n = self.diff.hunks.len();
        if icon_button(&mut right, "⏷", "Next change  (n)", n > 0).clicked() {
            self.next_hunk(st.row_h);
        }
        if icon_button(&mut right, "⏶", "Previous change  (p)", n > 0).clicked() {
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
    }

    fn body(&mut self, ui: &mut Ui, st: &CodeStyle, unified: bool) {
        let pal = st.pal;
        let max_line = self.old.len().max(self.new.len());
        let gutter = st.gutter_width(max_line);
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
        let h_off = self.h_off;
        area.show_rows(ui, st.row_h, self.items.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width();
            for index in range {
                let item = self.items[index];
                let sense = if matches!(item, Item::Fold(..)) { Sense::click() } else { Sense::hover() };
                let (rect, response) = ui.allocate_exact_size(vec2(width, st.row_h), sense);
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
                    Item::Row(r) => self.paint_split_row(&painter, rect, r, gutter, h_off, st),
                    Item::Both(r) | Item::Old(r) | Item::New(r) => {
                        self.paint_unified_row(&painter, rect, item, r, gutter, h_off, st)
                    }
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
    fn paint_unified_row(&self, p: &egui::Painter, rect: Rect, item: Item, r: usize, gutter: f32, h_off: f32, st: &CodeStyle) {
        let pal = st.pal;
        let row = &self.diff.rows[r];
        let (bg, gutter_bg, emph_bg, marker, marker_color) = match item {
            Item::Old(_) => (Some(pal.del_bg), pal.del_gutter, pal.del_emph, "−", pal.del_fg),
            Item::New(_) => (Some(pal.add_bg), pal.add_gutter, pal.add_emph, "+", pal.add_fg),
            _ => (None, pal.gutter_bg, Color32::TRANSPARENT, "", pal.text_dim),
        };
        let gutters = Rect::from_min_size(rect.min, vec2(gutter * 2.0, rect.height()));
        p.rect_filled(gutters, 0.0, gutter_bg);
        if let Some(bg) = bg {
            p.rect_filled(rect.with_min_x(gutters.right()), 0.0, bg);
        }
        let old_no = (!matches!(item, Item::New(_))).then_some(row.left).flatten().map(|l| l + 1);
        let new_no = (!matches!(item, Item::Old(_))).then_some(row.right).flatten().map(|l| l + 1);
        paint_line_number(p, Rect::from_min_size(rect.min, vec2(gutter, rect.height())), old_no, pal.gutter_fg, st);
        paint_line_number(
            p,
            Rect::from_min_size(pos2(rect.left() + gutter, rect.top()), vec2(gutter, rect.height())),
            new_no,
            pal.gutter_fg,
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
        paint_job(p, text_rect, line_job(text, spans, emph, emph_bg, st), h_off, st);
    }

    fn paint_split_row(&self, p: &egui::Painter, rect: Rect, r: usize, gutter: f32, h_off: f32, st: &CodeStyle) {
        let pal = st.pal;
        let row = &self.diff.rows[r];
        let half = rect.width() / 2.0;
        let sides = [
            (rect.left(), row.left, &self.old, &self.hl_old, &row.left_emph, pal.del_bg, pal.del_gutter, pal.del_emph),
            (rect.left() + half, row.right, &self.new, &self.hl_new, &row.right_emph, pal.add_bg, pal.add_gutter, pal.add_emph),
        ];
        for (x, line, doc, hl, emph, bg, gutter_bg, emph_bg) in sides {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(half, rect.height()));
            let changed = row.kind != RowKind::Equal;
            let Some(l) = line else {
                paint_filler(p, cell, st);
                continue;
            };
            let gutter_rect = Rect::from_min_size(cell.min, vec2(gutter, cell.height()));
            p.rect_filled(gutter_rect, 0.0, if changed { gutter_bg } else { pal.gutter_bg });
            if changed {
                p.rect_filled(cell.with_min_x(gutter_rect.right()), 0.0, bg);
            }
            paint_line_number(p, gutter_rect, Some(l + 1), pal.gutter_fg, st);
            let text_rect = cell.with_min_x(gutter_rect.right() + 8.0);
            let emph: &[std::ops::Range<usize>] = if changed { emph } else { &[] };
            paint_job(p, text_rect, line_job(doc.line(l), hl.line(l), emph, emph_bg, st), h_off, st);
        }
        p.vline(rect.left() + half, rect.y_range(), Stroke::new(1.0, pal.border));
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
