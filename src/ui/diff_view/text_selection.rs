//! History selections use display rows, so scrolling a row out of view doesn't lose its text.
use super::{CodeStyle, DiffView, Item};
use crate::text::TAB_WIDTH;
use egui::{Galley, Painter, Rect, text::CharIndex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pane {
    Unified,
    Left,
    Right,
}

#[derive(Clone, Copy)]
pub(super) enum TextHit {
    Hover(f32),
    Start { x: f32, extend: bool, down: bool },
    Drag(f32),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Point {
    item: usize,
    byte: usize,
    column: usize,
}

impl Point {
    // The galley expands tabs, but the clipboard should keep the source characters.
    fn at(item: usize, text: &str, target: usize) -> Self {
        let mut column = 0;
        for (byte, ch) in text.char_indices() {
            let width = if ch == '\t' { TAB_WIDTH } else { 1 };
            if target < column + width.div_ceil(2) {
                return Self { item, byte, column };
            }
            column += width;
        }
        Self { item, byte: text.len(), column }
    }
}

#[derive(Default)]
pub(super) struct TextSelection {
    range: Option<(Pane, Point, Point)>,
    pub(super) dragging: bool,
}

impl TextSelection {
    pub(super) fn selected(&self) -> bool {
        self.range.is_some_and(|(_, a, b)| a != b)
    }

    pub(super) fn pointer(&mut self, response: &egui::Response, drag: Option<f32>) -> Option<TextHit> {
        if let Some(x) = drag {
            return Some(TextHit::Drag(x));
        }
        if !response.enabled() || !response.contains_pointer() {
            return None;
        }
        response.ctx.input(|i| {
            let x = i.pointer.interact_pos()?.x;
            if i.pointer.primary_pressed() {
                if !i.modifiers.shift {
                    self.range = None;
                }
                Some(TextHit::Start { x, extend: i.modifiers.shift, down: i.pointer.primary_down() })
            } else {
                Some(TextHit::Hover(x))
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn cell(
        &mut self,
        p: &Painter,
        item: usize,
        pane: Pane,
        rect: Rect,
        offset: f32,
        galley: &Galley,
        text: &str,
        hit: Option<TextHit>,
        st: &CodeStyle,
    ) {
        let origin = rect.left() - offset;
        let row = galley.rows.first();
        let point = |x: f32| {
            let column = row.map_or(0, |r| r.char_at(x - origin).0);
            Point::at(item, text, column)
        };
        match hit {
            Some(TextHit::Hover(x)) if rect.x_range().contains(x) => {
                p.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            Some(TextHit::Start { x, extend, down }) if rect.x_range().contains(x) => {
                let end = point(x);
                let anchor = match self.range {
                    Some((side, start, _)) if extend && side == pane => start,
                    _ => end,
                };
                self.range = Some((pane, anchor, end));
                self.dragging = down;
                p.ctx().request_repaint();
            }
            Some(TextHit::Drag(x)) => {
                if let Some((side, _, end)) = &mut self.range
                    && *side == pane
                {
                    p.ctx().set_cursor_icon(egui::CursorIcon::Text);
                    let next = point(x.max(rect.left()).min(rect.right()));
                    if *end != next {
                        *end = next;
                        p.ctx().request_repaint();
                    }
                }
            }
            _ => {}
        }

        let Some((side, a, b)) = self.range else { return };
        let (start, end) = (a.min(b), a.max(b));
        if pane != side || !(start.item..=end.item).contains(&item) || a == b {
            return;
        }
        let x = |col| origin + row.map_or(0.0, |r| r.x_offset(CharIndex(col)));
        let left = if item == start.item { x(start.column) } else { origin };
        // Include the selected newline, even on an empty line.
        let right = if item == end.item { x(end.column) } else { origin + galley.size().x + st.char_w * 0.5 };
        let highlight = rect.with_min_x(left).with_max_x(right).intersect(rect);
        if highlight.is_positive() {
            p.rect_filled(highlight, 0.0, st.pal.accent.gamma_multiply(0.42));
        }
    }
}

impl DiffView {
    pub(super) fn selected_text(&self) -> String {
        let Some((pane, a, b)) = self.text.range else { return String::new() };
        let (start, end) = (a.min(b), a.max(b));
        let mut result = String::new();
        for i in start.item..=end.item {
            let line = match self.items[i] {
                Item::Fold(..) => continue,
                Item::Old(r) => self.diff.rows[r].left.map(|l| self.old.line(l)),
                Item::Both(r) | Item::New(r) => self.diff.rows[r].right.map(|l| self.new.line(l)),
                Item::Row(r) if pane == Pane::Left => self.diff.rows[r].left.map(|l| self.old.line(l)),
                Item::Row(r) => self.diff.rows[r].right.map(|l| self.new.line(l)),
            };
            let Some(line) = line else { continue };
            if i != start.item {
                result.push('\n');
            }
            let from = if i == start.item { start.byte } else { 0 };
            let to = if i == end.item { end.byte } else { line.len() };
            result.push_str(&line[from..to]);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextDoc;
    use crate::ui::DiffSettings;

    #[test]
    fn folded_rows_are_omitted_and_expanding_invalidates_display_positions() {
        let middle = "unchanged\n".repeat(100);
        let mut v = DiffView::new(
            "file".into(),
            TextDoc::from_string(format!("old\n{middle}end\n")),
            TextDoc::from_string(format!("new\n{middle}done\n")),
            "before".into(),
            "after".into(),
            Default::default(),
        );
        let settings = DiffSettings { unified: true, collapse: true, context: 0, ..Default::default() };
        v.rebuild_items(&settings);
        assert!(matches!(v.items[2], Item::Fold(1, 101)));
        v.text.range = Some((Pane::Unified, Point::at(0, "old", 1), Point::at(4, "done", 2)));
        assert_eq!(v.selected_text(), "ld\nnew\nend\ndo");
        v.expanded.insert(1);
        v.rebuild_items(&settings);
        assert!(!v.text.selected());
    }
}
