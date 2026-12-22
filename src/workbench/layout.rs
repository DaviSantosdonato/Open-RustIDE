//! How editor groups share the editor area: columns side by side, each split into groups one
//! above the other. Also keeps apart the views of a file open in more than one group, which
//! share one document.

use super::{style, Group, Tab, Workbench};
use eframe::egui::{self, pos2, vec2, Rect, Vec2};
use rustide_text::Selection;

pub const MAX_GROUPS: usize = 9;
const MIN_SIZE: f32 = 90.0;

/// Where a group scrolled to and its cursors, kept while another group shows the same file.
#[derive(Clone, Debug)]
pub struct SavedView {
    doc: u64,
    scroll: Vec2,
    selections: Vec<Selection>,
}

/// Where a dragged tab lands in the body of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// The side of `r` the pointer is close to, if any.
pub fn side_at(r: Rect, p: egui::Pos2) -> Option<Side> {
    let (x, y) = ((p.x - r.min.x) / r.width().max(1.0), (p.y - r.min.y) / r.height().max(1.0));
    [(x, Side::Left), (1.0 - x, Side::Right), (y, Side::Top), (1.0 - y, Side::Bottom)]
        .into_iter()
        .filter(|s| (0.0..0.25).contains(&s.0))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|s| s.1)
}

pub fn half(r: Rect, side: Side) -> Rect {
    let c = r.center();
    match side {
        Side::Left => Rect::from_min_max(r.min, pos2(c.x, r.max.y)),
        Side::Right => Rect::from_min_max(pos2(c.x, r.min.y), r.max),
        Side::Top => Rect::from_min_max(r.min, pos2(r.max.x, c.y)),
        Side::Bottom => Rect::from_min_max(pos2(r.min.x, c.y), r.max),
    }
}

/// The groups of each column, as ranges.
fn columns(groups: &[Group]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        match out.last_mut() {
            Some(c) if g.below => c.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// Splits `len` by weight, with `gap` between the parts: (start, size) of each.
fn share(len: f32, gap: f32, weights: &[f32]) -> Vec<(f32, f32)> {
    let total: f32 = weights.iter().sum::<f32>().max(0.001);
    let room = (len - gap * weights.len().saturating_sub(1) as f32).max(0.0);
    let mut at = 0.0;
    weights
        .iter()
        .map(|w| {
            let size = room * w / total;
            let r = (at, size);
            at += size + gap;
            r
        })
        .collect()
}

impl Workbench {
    /// Opens the active tab in a new group to the right, or below.
    pub fn split_group(&mut self, below: bool) {
        let g = self.active_group;
        let Some(tab) = self.groups[g].active_tab().cloned() else { return };
        if self.groups.len() >= MAX_GROUPS {
            self.status(crate::i18n::t("Já há grupos de editores demais"));
            return;
        }
        let view = self.current_view(g);
        self.groups[g].view = view.clone();
        let new = Group { tabs: vec![tab], view, ..Default::default() };
        self.insert_group(g, if below { Side::Bottom } else { Side::Right }, new);
        self.editor_focus_request = true;
    }

    /// Puts a group beside `at` and makes it the active one. The two share the space `at` had.
    fn insert_group(&mut self, at: usize, side: Side, mut new: Group) {
        let col = columns(&self.groups).into_iter().find(|c| c.contains(&at)).unwrap_or(at..at + 1);
        let i = match side {
            Side::Top | Side::Bottom => {
                self.groups[at].height /= 2.0;
                (new.height, new.width) = (self.groups[at].height, self.groups[at].width);
                if side == Side::Bottom {
                    new.below = true;
                    at + 1
                } else {
                    new.below = std::mem::replace(&mut self.groups[at].below, true);
                    // The width of a column is the one of its first group.
                    at
                }
            }
            Side::Left | Side::Right => {
                self.groups[col.start].width /= 2.0;
                new.width = self.groups[col.start].width;
                if side == Side::Right {
                    col.end
                } else {
                    col.start
                }
            }
        };
        self.groups.insert(i, new);
        self.active_group = i;
        self.shown_group = i;
    }

    /// Goes to the column at the right, making one when there is none.
    pub fn group_beside(&mut self) {
        let end = columns(&self.groups).into_iter().find(|c| c.contains(&self.active_group)).map(|c| c.end).unwrap_or(self.groups.len());
        if end < self.groups.len() {
            self.active_group = end;
        } else if self.groups.len() < MAX_GROUPS {
            self.insert_group(self.active_group, Side::Right, Group::default());
        }
    }

    /// Takes a group out; its neighbour in the column takes its place.
    pub fn remove_group(&mut self, i: usize) {
        if self.groups.len() < 2 {
            return;
        }
        let g = self.groups.remove(i);
        if let Some(next) = self.groups.get_mut(i).filter(|n| n.below && !g.below) {
            next.below = false;
            next.width = g.width;
        }
        self.groups[0].below = false;
        if self.active_group > i {
            self.active_group -= 1;
        }
        self.active_group = self.active_group.min(self.groups.len() - 1);
        if self.shown_group == i {
            // The document has the closed group's cursors; the one shown now brings its own back.
            self.load_view(self.active_group);
            self.shown_group = self.active_group;
        } else if self.shown_group > i {
            self.shown_group -= 1;
        }
    }

    /// Moves a tab to a new group on a side of `to` (a tab dropped near an edge).
    pub fn split_with_tab(&mut self, from: usize, ti: usize, to: usize, side: Side) {
        let alone = self.groups.get(from).is_none_or(|g| ti >= g.tabs.len() || (from == to && g.tabs.len() < 2));
        if alone || to >= self.groups.len() || self.groups.len() >= MAX_GROUPS {
            return;
        }
        let view = self.current_view(self.shown_group);
        self.groups[self.shown_group].view = view;
        // Beside itself first (empty), then the tab moves in the usual way.
        self.insert_group(to, side, Group::default());
        let new = self.active_group;
        let from = if from >= new { from + 1 } else { from };
        self.move_tab(from, ti, new, 0);
    }

    fn current_view(&self, gi: usize) -> Option<SavedView> {
        let Some(Tab::Doc(id)) = self.groups.get(gi)?.active_tab() else { return None };
        let d = self.docs.get(id)?;
        Some(SavedView { doc: *id, scroll: d.scroll, selections: d.ed.selections.clone() })
    }

    /// Gives the document the scroll and cursors a group kept for it.
    fn load_view(&mut self, gi: usize) {
        let Some(Tab::Doc(id)) = self.groups.get(gi).and_then(|g| g.active_tab()) else { return };
        let (Some(v), Some(d)) = (self.groups[gi].view.clone().filter(|v| v.doc == *id), self.docs.get_mut(id)) else { return };
        d.scroll = v.scroll;
        let model = &d.ed.model;
        // The text may have changed meanwhile.
        let clamp = |p: rustide_text::Position| {
            let line = p.line.min(model.line_count().saturating_sub(1));
            rustide_text::Position::new(line, p.col.min(model.line(line).chars().count()))
        };
        let sels: Vec<Selection> = v.selections.iter().map(|s| Selection { anchor: clamp(s.anchor), head: clamp(s.head), ..*s }).collect();
        if !sels.is_empty() {
            d.ed.selections = sels;
        }
    }

    /// Whether another group is showing the same file.
    fn shares_doc(&self, gi: usize) -> bool {
        let tab = self.groups[gi].active_tab();
        matches!(tab, Some(Tab::Doc(_))) && self.groups.iter().enumerate().any(|(i, g)| i != gi && g.active_tab() == tab)
    }

    /// The editor area: every group with its dividers.
    pub fn editor_area(&mut self, ui: &mut egui::Ui, rect: Rect) {
        self.shown_group = self.shown_group.min(self.groups.len() - 1);
        if self.shown_group != self.active_group {
            // The document goes from the view of one group to the other's.
            if self.shares_doc(self.active_group) {
                let view = self.current_view(self.shown_group);
                self.groups[self.shown_group].view = view;
                self.load_view(self.active_group);
            }
            self.shown_group = self.active_group;
        }
        let gap = style::GAP;
        let cols = columns(&self.groups);
        let widths: Vec<f32> = cols.iter().map(|c| self.groups[c.start].width).collect();
        let xs = share(rect.width(), gap, &widths);
        let mut rects = vec![Rect::NOTHING; self.groups.len()];
        for (c, (x, w)) in cols.iter().zip(&xs) {
            let heights: Vec<f32> = self.groups[c.clone()].iter().map(|g| g.height).collect();
            for (i, (y, h)) in c.clone().zip(share(rect.height(), gap, &heights)) {
                rects[i] = Rect::from_min_size(pos2(rect.min.x + x, rect.min.y + y), vec2(*w, h));
            }
        }
        for (gi, &r) in rects.iter().enumerate() {
            if gi >= self.groups.len() {
                break;
            }
            style::card_bg(ui.painter(), r, self.pal.editor_bg);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(("group", gi)));
            child.set_clip_rect(r);
            self.group_in(&mut child, gi);
            style::card_finish(ui.painter(), r, self.pal.base, self.pal.card_border);
        }
        self.dividers(ui, rect, &cols, &rects);
    }

    fn group_in(&mut self, ui: &mut egui::Ui, gi: usize) {
        if gi == self.shown_group || !self.shares_doc(gi) {
            super::editor_view::group_ui(self, ui, gi);
            return;
        }
        // Same file as another group: draw it with this group's own scroll and cursors.
        let Some(Tab::Doc(id)) = self.groups[gi].active_tab().cloned() else { return };
        let mine = self.current_view(gi);
        if self.groups[gi].view.as_ref().is_none_or(|v| v.doc != id) {
            self.groups[gi].view = mine.clone();
        }
        let reveal = self.docs.get_mut(&id).map(|d| std::mem::replace(&mut d.reveal, false)).unwrap_or(false);
        self.load_view(gi);
        super::editor_view::group_ui(self, ui, gi);
        if gi < self.groups.len() {
            let after = self.current_view(gi);
            if after.as_ref().is_some_and(|v| v.doc == id) {
                self.groups[gi].view = after;
            }
        }
        if let (Some(v), Some(d)) = (mine, self.docs.get_mut(&id)) {
            d.scroll = v.scroll;
            d.ed.selections = v.selections;
            d.reveal = reveal;
        }
    }

    /// The gaps between groups: drag to resize, double click to even out.
    fn dividers(&mut self, ui: &mut egui::Ui, area: Rect, cols: &[std::ops::Range<usize>], rects: &[Rect]) {
        // Closing a tab while drawing may have changed the groups; next frame has them right.
        if rects.len() != self.groups.len() {
            return;
        }
        let gap = style::GAP;
        let accent = self.pal.accent;
        let bar = |ui: &mut egui::Ui, id: egui::Id, r: Rect, vertical: bool| -> (f32, bool) {
            let resp = ui.interact(r, id, egui::Sense::click_and_drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
                let c = r.center();
                let stroke = egui::Stroke::new(2.0_f32, accent);
                match vertical {
                    true => ui.painter().vline(c.x, egui::Rangef::new(c.y - 24.0, c.y + 24.0), stroke),
                    false => ui.painter().hline(egui::Rangef::new(c.x - 24.0, c.x + 24.0), c.y, stroke),
                };
            }
            let d = if resp.dragged() { resp.drag_delta() } else { Vec2::ZERO };
            (if vertical { d.x } else { d.y }, resp.double_clicked())
        };
        // Moves `delta` points from one part to the next, keeping both usable.
        let pass = |a: f32, b: f32, sizes: (f32, f32), delta: f32| -> (f32, f32) {
            let (sum, len) = (a + b, (sizes.0 + sizes.1).max(1.0));
            let at = (sizes.0 + delta).clamp(MIN_SIZE.min(len / 2.0), (len - MIN_SIZE).max(len / 2.0));
            (sum * at / len, sum * (1.0 - at / len))
        };
        for (k, w) in cols.windows(2).enumerate() {
            let (a, b) = (w[0].start, w[1].start);
            let r = Rect::from_min_max(pos2(rects[a].max.x, area.min.y), pos2(rects[a].max.x + gap, area.max.y));
            let (d, even) = bar(ui, egui::Id::new(("group-col", k)), r, true);
            if d != 0.0 {
                let (x, y) = pass(self.groups[a].width, self.groups[b].width, (rects[a].width(), rects[b].width()), d);
                (self.groups[a].width, self.groups[b].width) = (x, y);
            }
            if even {
                cols.iter().for_each(|c| self.groups[c.start].width = 1.0);
            }
        }
        for c in cols {
            for i in c.start..c.end.saturating_sub(1) {
                let r = Rect::from_min_max(pos2(rects[i].min.x, rects[i].max.y), pos2(rects[i].max.x, rects[i].max.y + gap));
                let (d, even) = bar(ui, egui::Id::new(("group-row", i)), r, false);
                if d != 0.0 {
                    let (x, y) = pass(self.groups[i].height, self.groups[i + 1].height, (rects[i].height(), rects[i + 1].height()), d);
                    (self.groups[i].height, self.groups[i + 1].height) = (x, y);
                }
                if even {
                    self.groups[c.clone()].iter_mut().for_each(|g| g.height = 1.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_shares_and_sides() {
        let g = |below| Group { below, ..Default::default() };
        assert_eq!(columns(&[g(false), g(true), g(false)]), [0..2, 2..3]);
        assert_eq!(share(110.0, 10.0, &[1.0, 3.0]), [(0.0, 25.0), (35.0, 75.0)]);
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        assert_eq!(side_at(r, pos2(95.0, 50.0)), Some(Side::Right));
        assert_eq!(side_at(r, pos2(50.0, 90.0)), Some(Side::Bottom));
        assert_eq!(side_at(r, pos2(50.0, 50.0)), None);
        assert_eq!(half(r, Side::Top).max, pos2(100.0, 50.0));
    }
}
