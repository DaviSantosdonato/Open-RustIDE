//! Solving merge conflicts in three panes: the version here and the one coming in, side by side
//! and lined up, over the result. The result is the file's own editor, conflict markers and all,
//! so saving, undoing and the language server work as always, and a merge left half way stays
//! marked in the file.

use super::a11y::Named;
use super::diff_view::{align, line_job};
use super::document::Document;
use super::git_more::{change_text, conflicts, Conflict, CURRENT, INCOMING};
use super::{icons, style, Action, Dialog, Severity, View, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind};
use rustide_syntax::TokenCache;
use rustide_text::diff::{diff_lines, Hunk};
use rustide_text::Position;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

const PANE_HEAD: f32 = 28.0;
const RESULT_HEAD: f32 = 36.0;
/// Texts whose places are remembered, for undo and redo.
const KNOWN: usize = 500;

type Span = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Current,
    Incoming,
}
use Side::{Current, Incoming};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Still marked in the result.
    Open,
    /// One side, or both in this order.
    Picked(Vec<Side>),
    /// Written by hand.
    Manual,
}

/// One conflict, from when it was found to however it was solved.
struct Region {
    /// The lines the merge wrote, markers included.
    original: Vec<String>,
    sides: [Vec<String>; 2],
    /// Its lines in the result, now.
    at: Span,
    /// Its lines in each version.
    within: [Span; 2],
    /// The last choice made here, to tell apart choices that give the same text.
    pick: Vec<Side>,
}

/// A line of the panes on top: a line of each version, or a gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    lines: [Option<usize>; 2],
    region: Option<usize>,
}

/// The file at the three ends of the merge, as git keeps it: base, current and incoming.
type Stages = [Option<String>; 3];

pub struct Merge {
    names: [String; 2],
    texts: [Vec<String>; 2],
    /// Lines each version changed since the common ancestor.
    changed: [Vec<bool>; 2],
    tokens: [TokenCache; 2],
    regions: Vec<Region>,
    rows: Vec<Row>,
    /// The result as last seen, and its version.
    lines: Vec<String>,
    version: u64,
    known: HashMap<u64, Vec<Span>>,
    stages: Option<Receiver<Stages>>,
    scroll: f32,
    scroll_x: f32,
    /// Of the panes, the last time they were drawn.
    height: f32,
    share: f32,
    /// Scroll of the panes and first line of the result, the last time they were lined up.
    lined: (f32, usize),
    focus: usize,
    started: bool,
    /// Git listed the file as in conflict; when it no longer does, the merge ended elsewhere.
    listed: bool,
}

fn split(text: &str) -> Vec<String> {
    text.split('\n').map(String::from).collect()
}

fn refs(v: &[String]) -> Vec<&str> {
    v.iter().map(|s| s.as_str()).collect()
}

fn key(lines: &[String]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.hash(&mut h);
    h.finish()
}

/// The text with every conflict solved for one side, and where each one ended up.
fn one_side(lines: &[String], all: &[Conflict], side: Side) -> (Vec<String>, Vec<Span>) {
    let (mut out, mut at, mut next) = (Vec::new(), Vec::new(), 0);
    for c in all {
        out.extend_from_slice(&lines[next..c.start]);
        let start = out.len();
        out.extend_from_slice(&lines[body(c, side)]);
        at.push((start, out.len()));
        next = c.end + 1;
    }
    out.extend_from_slice(&lines[next..]);
    (out, at)
}

fn body(c: &Conflict, side: Side) -> std::ops::Range<usize> {
    match side {
        Current => c.start + 1..c.base.unwrap_or(c.mid),
        Incoming => c.mid + 1..c.end,
    }
}

/// Where lines `s..e` went after the changes of `hunks`. What is written right before or right
/// after them stays outside.
fn shift((s, e): Span, hunks: &[Hunk]) -> Span {
    let (mut ns, mut ne) = (s, e);
    for h in hunks {
        let end = h.old_start + h.old_len;
        let moved = |x: usize| (x + h.new_len).saturating_sub(h.old_len);
        if end <= s {
            (ns, ne) = (moved(ns), moved(ne));
        } else if h.old_start < e {
            if h.old_start < s {
                ns = h.new_start;
            }
            ne = if end > e { h.new_start + h.new_len } else { moved(ne) };
        }
    }
    (ns, ne.max(ns))
}

/// Finds the conflicts, at `spans` of `from`, in the whole version `to`.
fn locate(from: &[String], spans: &[Span], to: &[String]) -> Option<Vec<Span>> {
    let hunks = diff_lines(&refs(from), &refs(to));
    let mut least = 0;
    spans
        .iter()
        .map(|&(s, e)| {
            let n = e - s;
            let guess = shift((s, e), &hunks).0.max(least);
            let fits = |p: usize| p >= least && p + n <= to.len() && to[p..p + n] == from[s..e];
            let p = if fits(guess) { guess } else { (0..=to.len().saturating_sub(n)).filter(|&p| fits(p)).min_by_key(|p| p.abs_diff(guess))? };
            least = p + n;
            Some((p, p + n))
        })
        .collect()
}

impl Merge {
    /// The conflicts of `text`; `None` when it has none.
    pub fn new(text: &str, language: &str) -> Option<Merge> {
        let lines = split(text);
        let all = conflicts(lines.iter().map(|s| s.as_str()));
        let first = all.first()?;
        let name = |i: usize| lines[i].get(7..).unwrap_or("").trim().to_string();
        let names = [name(first.start), name(first.end)];
        let ((ours, a), (theirs, b)) = (one_side(&lines, &all, Current), one_side(&lines, &all, Incoming));
        let regions = all
            .iter()
            .enumerate()
            .map(|(i, c)| Region {
                original: lines[c.start..=c.end].to_vec(),
                sides: [lines[body(c, Current)].to_vec(), lines[body(c, Incoming)].to_vec()],
                at: (c.start, c.end + 1),
                within: [a[i], b[i]],
                pick: Vec::new(),
            })
            .collect();
        let mut m = Merge {
            names,
            changed: [vec![false; ours.len()], vec![false; theirs.len()]],
            texts: [ours, theirs],
            tokens: [TokenCache::new(language), TokenCache::new(language)],
            regions,
            rows: Vec::new(),
            lines,
            version: u64::MAX,
            known: HashMap::new(),
            stages: None,
            scroll: 0.0,
            scroll_x: 0.0,
            height: 0.0,
            share: 0.5,
            lined: (0.0, 0),
            focus: 0,
            started: false,
            listed: false,
        };
        m.remember();
        m.line_up();
        Some(m)
    }

    /// Shows the versions as they are in each branch, instead of the ones worked out from the
    /// file, where what did not conflict is already merged.
    fn set_stages(&mut self, stages: Stages, language: &str) {
        let [base, ours, theirs] = stages.map(|t| t.map(|t| split(&t.replace("\r\n", "\n"))));
        for (k, full) in [ours, theirs].into_iter().enumerate() {
            let Some(full) = full else { continue };
            let spans: Vec<Span> = self.regions.iter().map(|r| r.within[k]).collect();
            let Some(found) = locate(&self.texts[k], &spans, &full) else { continue };
            self.regions.iter_mut().zip(found).for_each(|(r, at)| r.within[k] = at);
            self.changed[k] = vec![false; full.len()];
            for h in base.iter().flat_map(|b| diff_lines(&refs(b), &refs(&full))) {
                self.changed[k][h.new_start..h.new_start + h.new_len].fill(true);
            }
            self.texts[k] = full;
            self.tokens[k] = TokenCache::new(language);
        }
        self.line_up();
    }

    /// Lines the two versions up, each conflict in rows of its own.
    fn line_up(&mut self) {
        let mut rows = Vec::new();
        let mut from = [0, 0];
        let between = |rows: &mut Vec<Row>, from: [usize; 2], to: [usize; 2]| {
            let part = |k: usize| refs(&self.texts[k][from[k]..to[k]]);
            let (a, b) = (part(0), part(1));
            rows.extend(
                align(a.len(), b.len(), &diff_lines(&a, &b))
                    .into_iter()
                    .map(|r| Row { lines: [r.old.map(|l| l + from[0]), r.new.map(|l| l + from[1])], region: None }),
            );
        };
        for (i, r) in self.regions.iter().enumerate() {
            between(&mut rows, from, [r.within[0].0, r.within[1].0]);
            let line = |k: usize, n: usize| Some(r.within[k].0 + n).filter(|l| *l < r.within[k].1);
            // A conflict always has a row, where its button goes.
            let n = r.within.iter().map(|w| w.1 - w.0).max().unwrap_or(0).max(1);
            rows.extend((0..n).map(|n| Row { lines: [line(0, n), line(1, n)], region: Some(i) }));
            from = [r.within[0].1, r.within[1].1];
        }
        between(&mut rows, from, [self.texts[0].len(), self.texts[1].len()]);
        self.rows = rows;
    }

    fn remember(&mut self) {
        if self.known.len() >= KNOWN {
            self.known.clear();
        }
        self.known.insert(key(&self.lines), self.regions.iter().map(|r| r.at).collect());
    }

    /// Follows the edits made to the result.
    pub fn sync(&mut self, doc: &Document) {
        if self.version == doc.version() {
            return;
        }
        self.version = doc.version();
        let now = split(&doc.ed.model.text());
        if let Some(at) = self.known.get(&key(&now)) {
            self.regions.iter_mut().zip(at).for_each(|(r, at)| r.at = *at);
            self.lines = now;
            return;
        }
        let hunks = diff_lines(&refs(&self.lines), &refs(&now));
        for r in &mut self.regions {
            r.at = shift(r.at, &hunks);
        }
        self.lines = now;
        self.remember();
    }

    fn with(&self, i: usize, pick: &[Side]) -> Vec<String> {
        let r = &self.regions[i];
        if pick.is_empty() {
            return r.original.clone();
        }
        pick.iter().flat_map(|s| r.sides[*s as usize].clone()).collect()
    }

    pub fn state(&self, i: usize) -> State {
        let r = &self.regions[i];
        let now = &self.lines[r.at.0..r.at.1];
        if now.iter().any(|l| l.starts_with("<<<<<<<") || l.starts_with(">>>>>>>")) {
            return State::Open;
        }
        let picks: [&[Side]; 5] = [&r.pick, &[Current], &[Incoming], &[Current, Incoming], &[Incoming, Current]];
        match picks.into_iter().find(|p| !p.is_empty() && self.with(i, p) == now) {
            Some(p) => State::Picked(p.to_vec()),
            None => State::Manual,
        }
    }

    fn open(&self) -> Vec<usize> {
        (0..self.regions.len()).filter(|&i| self.state(i) == State::Open).collect()
    }

    /// Conflicts still in the text, the ones this view did not start with included.
    pub fn pending(&self) -> usize {
        self.open().len().max(conflicts(self.lines.iter().map(|s| s.as_str())).len())
    }

    /// Puts the sides of `pick`, in order, in place of the conflicts `which`. No side brings the
    /// conflict back.
    fn choose(&mut self, doc: &mut Document, which: &[usize], pick: &[Side]) {
        self.sync(doc);
        let (mut out, mut at, mut next) = (Vec::new(), Vec::new(), 0);
        for i in 0..self.regions.len() {
            let (s, e) = self.regions[i].at;
            out.extend_from_slice(&self.lines[next.min(s)..s]);
            let start = out.len();
            if which.contains(&i) {
                out.extend(self.with(i, pick));
                self.regions[i].pick = pick.to_vec();
            } else {
                out.extend_from_slice(&self.lines[s..e]);
            }
            at.push((start, out.len()));
            next = e;
        }
        out.extend_from_slice(&self.lines[next..]);
        self.known.insert(key(&out), at);
        change_text(doc, &out.join("\n"));
        self.sync(doc);
        if let Some(&i) = which.first() {
            self.focus = i;
            doc.changed_from(self.regions[i].at.0);
            doc.goto(Position::new(self.regions[i].at.0, 0));
        }
    }

    /// Adds a side to a conflict's choice, or takes it away.
    fn toggle(&mut self, doc: &mut Document, i: usize, side: Side) {
        self.sync(doc);
        let mut pick = match self.state(i) {
            State::Picked(p) => p,
            _ => Vec::new(),
        };
        match pick.iter().position(|s| *s == side) {
            Some(k) => {
                pick.remove(k);
            }
            None => pick.push(side),
        }
        self.choose(doc, &[i], &pick);
    }

    /// The open conflict after (or before) the one in focus, going around.
    fn next_open(&self, back: bool) -> Option<usize> {
        let open = self.open();
        if back {
            open.iter().rev().find(|i| **i < self.focus).or(open.last()).copied()
        } else {
            open.iter().find(|i| **i > self.focus).or(open.first()).copied()
        }
    }

    fn first_row(&self, i: usize) -> usize {
        self.rows.iter().position(|r| r.region == Some(i)).unwrap_or(0)
    }

    fn go(&mut self, doc: &mut Document, i: usize, lh: f32) {
        self.focus = i;
        let a = self.first_row(i);
        let n = self.rows[a..].iter().take_while(|r| r.region == Some(i)).count();
        // A conflict already in sight stays where it is.
        let drawn = self.height > 0.0;
        if drawn && (a as f32 * lh < self.scroll || (a + n) as f32 * lh > self.scroll + self.height) {
            self.scroll = (a as f32 - 3.0).max(0.0) * lh;
        }
        doc.goto(Position::new(self.regions[i].at.0, 0));
    }

    /// The same places in the panes and in the result: (row, line).
    fn anchors(&self) -> Vec<(f32, f32)> {
        let mut v = vec![(0.0, 0.0)];
        for (i, r) in self.regions.iter().enumerate() {
            let a = self.first_row(i);
            let n = self.rows[a..].iter().take_while(|x| x.region == Some(i)).count();
            v.push((a as f32, r.at.0 as f32));
            v.push(((a + n) as f32, r.at.1 as f32));
        }
        v.push((self.rows.len() as f32, self.lines.len() as f32));
        v
    }

    /// Tint of a line of the result that belongs to a conflict already solved.
    pub fn tint(&self, line: usize) -> Option<Color32> {
        let i = self.regions.iter().position(|r| (r.at.0..r.at.1).contains(&line))?;
        (self.state(i) != State::Open).then(|| SOLVED.gamma_multiply(0.12))
    }
}

const SOLVED: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);

/// Goes from `x`, measured by the first of each pair, to the second one's measure.
fn follow(pairs: impl Iterator<Item = (f32, f32)>, x: f32) -> f32 {
    let mut last = (0.0, 0.0);
    for p in pairs {
        if x < p.0 {
            return last.1 + (x - last.0) / (p.0 - last.0) * (p.1 - last.1);
        }
        last = p;
    }
    last.1
}

/// Draws the panes and the bar of the result; returns what is left for the result's editor.
pub fn merge_editor(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect, id: u64, gi: usize) -> Rect {
    let Some(mut m) = wb.docs.get_mut(&id).and_then(|d| d.merge.take()) else { return rect };
    let left = draw(wb, ui, rect, id, gi, &mut m);
    if let Some(d) = wb.docs.get_mut(&id) {
        d.merge = Some(m);
    }
    left
}

fn draw(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect, id: u64, gi: usize, m: &mut Merge) -> Rect {
    let pal = wb.pal.clone();
    let theme = wb.theme.clone();
    let (lh, cw) = (wb.line_height, wb.char_width);
    let font = FontId::monospace(wb.font_size);
    let branch = wb.scm.status.branch.clone();
    let Some(doc) = wb.docs.get_mut(&id) else { return rect };
    m.sync(doc);
    match m.stages.as_ref().map(|r| r.try_recv()) {
        Some(Ok(s)) => {
            m.stages = None;
            m.set_stages(s, &doc.language);
            m.started = false;
        }
        Some(Err(std::sync::mpsc::TryRecvError::Empty)) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(30)),
        _ => m.stages = None,
    }
    let room = (rect.height() - RESULT_HEAD).max(1.0);
    m.height = room * m.share - PANE_HEAD;
    if !m.started {
        m.started = true;
        let first = m.open().first().copied().unwrap_or(0);
        m.go(doc, first, lh);
    }

    let split_y = (rect.min.y + room * m.share).round();
    let top = Rect::from_min_max(rect.min, pos2(rect.max.x, split_y));
    let bar = Rect::from_min_size(pos2(rect.min.x, split_y), vec2(rect.width(), RESULT_HEAD));
    let result = Rect::from_min_max(pos2(rect.min.x, bar.max.y), rect.max);
    let body = Rect::from_min_max(pos2(top.min.x, top.min.y + PANE_HEAD), top.max);
    let half = (rect.width() / 2.0).round();
    ui.painter().rect_filled(Rect::from_min_max(rect.min, bar.max), 0.0, pal.editor_bg);

    // Whichever half the mouse is on leads; the other follows.
    let resp = ui.interact(body, egui::Id::new(("merge-panes", gi)), Sense::hover());
    let over_top = ui.rect_contains_pointer(top);
    if resp.hovered() {
        let d = ui.input(|i| i.smooth_scroll_delta);
        m.scroll -= d.y;
        m.scroll_x -= d.x;
    }
    let most = |v: &[String]| v.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * cw;
    let num_w = cw * 5.0 + 12.0;
    if m.scroll_x != 0.0 {
        let widest = most(&m.texts[0]).max(most(&m.texts[1]));
        m.scroll_x = m.scroll_x.clamp(0.0, (widest - half + num_w + 60.0).max(0.0));
    }
    let limit = |m: &Merge| (m.rows.len() as f32 * lh - body.height() + lh * 2.0).max(0.0);
    m.scroll = m.scroll.clamp(0.0, limit(m));
    if over_top && m.scroll != m.lined.0 {
        let line = follow(m.anchors().into_iter(), m.scroll / lh);
        doc.scroll.y = (doc.first_row(line as usize) as f32 + line.fract()) * lh;
    } else if !over_top && doc.visible.0 != m.lined.1 {
        m.scroll = follow(m.anchors().into_iter().map(|(r, l)| (l, r)), doc.visible.0 as f32) * lh;
        m.scroll = m.scroll.clamp(0.0, limit(m));
    }
    m.lined = (m.scroll, doc.visible.0);
    let caret = doc.ed.primary().head.line;
    if let Some(i) = m.regions.iter().position(|r| (r.at.0..r.at.1).contains(&caret)) {
        m.focus = i;
    }

    // The panes.
    let states: Vec<State> = (0..m.regions.len()).map(|i| m.state(i)).collect();
    let mut toggle: Option<(usize, Side)> = None;
    let mut all: Option<Side> = None;
    let first = (m.scroll / lh).floor() as usize;
    let last = (first + (body.height() / lh).ceil() as usize + 1).min(m.rows.len());
    for side in [Current, Incoming] {
        let k = side as usize;
        let color = if side == Current { CURRENT } else { INCOMING };
        let pane = Rect::from_min_max(pos2(rect.min.x + k as f32 * half, body.min.y), pos2(if k == 0 { rect.min.x + half } else { rect.max.x }, body.max.y));
        let head = Rect::from_min_max(pos2(pane.min.x, top.min.y), pos2(pane.max.x, body.min.y));
        let (title, accept, accept_all) = if side == Current {
            (crate::i18n::t("Atual"), crate::i18n::t("Aceitar a atual"), crate::i18n::t("Aceitar a atual em todos"))
        } else {
            (crate::i18n::t("A que chega"), crate::i18n::t("Aceitar a que chega"), crate::i18n::t("Aceitar a que chega em todos"))
        };
        let name = if m.names[k] == "HEAD" && !matches!(branch.as_str(), "" | "HEAD") { &branch } else { &m.names[k] };
        let p = ui.painter_at(head);
        p.rect_filled(Rect::from_center_size(pos2(head.min.x + 16.0, head.center().y), vec2(8.0, 8.0)), 4.0, color);
        let t = p.text(pos2(head.min.x + 28.0, head.center().y), Align2::LEFT_CENTER, title, style::semibold(12.0), pal.fg);
        let g = p.layout_no_wrap(crate::i18n::t("Aceitar em todos").to_string(), FontId::proportional(12.0), pal.link);
        let b = Rect::from_min_max(pos2(head.max.x - g.size().x - 22.0, head.min.y + 3.0), pos2(head.max.x - 6.0, head.max.y - 3.0));
        p.with_clip_rect(Rect::from_min_max(head.min, pos2(b.min.x - 6.0, head.max.y))).text(
            pos2(t.max.x + 8.0, head.center().y),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(12.0),
            pal.desc,
        );
        let r = ui.interact(b, egui::Id::new(("merge-all", gi, k)), Sense::click()).named(accept_all);
        if r.hovered() || r.has_focus() {
            p.rect_filled(b, style::RADIUS_SMALL, pal.surface);
        }
        p.galley(b.center() - g.size() / 2.0, g, pal.link);
        if r.clicked() {
            all = Some(side);
        }

        let painter = ui.painter_at(pane);
        let count = m.texts[k].len();
        for (n, row) in m.rows[first..last].iter().enumerate() {
            let y = body.min.y + (first + n) as f32 * lh - m.scroll;
            let cell = Rect::from_min_size(pos2(pane.min.x, y), vec2(pane.width(), lh));
            let picked = row.region.map(|i| match &states[i] {
                State::Open => 0.16,
                State::Picked(p) if p.contains(&side) => 0.22,
                _ => 0.05,
            });
            if let Some(f) = picked {
                painter.rect_filled(cell, 0.0, color.gamma_multiply(f));
            }
            let Some(l) = row.lines[k] else {
                if picked.is_none() {
                    painter.rect_filled(cell, 0.0, pal.line_highlight.gamma_multiply(0.6));
                } else if m.regions[row.region.unwrap_or(0)].sides[k].is_empty() && (first + n == 0 || m.rows[first + n - 1].region != row.region) {
                    let gone = crate::i18n::t("Este lado não tem este trecho");
                    painter.text(pos2(cell.min.x + num_w + 18.0, cell.center().y), Align2::LEFT_CENTER, gone, FontId::proportional(12.0), pal.desc);
                }
                continue;
            };
            if picked.is_none() && m.changed[k][l] {
                painter.rect_filled(cell, 0.0, color.gamma_multiply(0.05));
            }
            if m.changed[k][l] || picked.is_some() {
                painter.rect_filled(Rect::from_min_size(pos2(cell.min.x + num_w, y), vec2(3.0, lh)), 0.0, color.gamma_multiply(0.8));
            }
            painter.text(pos2(cell.min.x + num_w - 8.0, cell.center().y), Align2::RIGHT_CENTER, (l + 1).to_string(), font.clone(), pal.line_num);
            let texts = &m.texts[k];
            let toks = m.tokens[k].tokens(l, count, &|i| texts[i].clone()).to_vec();
            let g = ui.fonts(|f| f.layout_job(line_job(&texts[l], &toks, &theme, &pal, &font)));
            let clip = painter.with_clip_rect(Rect::from_min_max(pos2(cell.min.x + num_w + 6.0, y), pos2(cell.max.x - 4.0, y + lh)).intersect(pane));
            clip.galley(pos2(cell.min.x + num_w + 18.0 - m.scroll_x, y + (lh - g.size().y) / 2.0), g, pal.editor_fg);
        }
        // The choice of each conflict on screen, and a frame around the one in focus.
        let mut seen: Vec<usize> = m.rows[first..last].iter().filter_map(|r| r.region).collect();
        seen.dedup();
        for i in seen {
            let a = m.first_row(i);
            let n = m.rows[a..].iter().take_while(|r| r.region == Some(i)).count();
            let y = body.min.y + a as f32 * lh - m.scroll;
            let whole = Rect::from_min_size(pos2(pane.min.x, y), vec2(pane.width(), n as f32 * lh));
            if i == m.focus {
                painter.rect_stroke(whole.shrink2(vec2(1.0, 0.0)), 2.0, Stroke::new(1.0_f32, color), StrokeKind::Inside);
            }
            // It stays in sight while any of the conflict is.
            let y = y.max(body.min.y).min(whole.max.y - lh);
            let order = match &states[i] {
                State::Picked(p) => p.iter().position(|s| *s == side).map(|at| (at, p.len())),
                _ => None,
            };
            let label = match order {
                Some((0, 2)) => crate::i18n::t("Aceita, primeiro"),
                Some((1, 2)) => crate::i18n::t("Aceita, depois"),
                Some(_) => crate::i18n::t("Aceita"),
                None => crate::i18n::t("Aceitar"),
            };
            let g = painter.layout_no_wrap(label.to_string(), FontId::proportional(12.0), pal.fg);
            let h = lh.min(22.0);
            let b = Rect::from_min_size(pos2(pane.max.x - g.size().x - 42.0, y + (lh - h) / 2.0), vec2(g.size().x + 34.0, h));
            if !body.contains_rect(b.shrink(2.0)) {
                continue;
            }
            let spoken = format!("{accept} ({})", i + 1);
            let r = ui.interact(b, egui::Id::new(("merge-pick", gi, k, i)), Sense::click()).named(&spoken);
            painter.rect_filled(b, style::RADIUS_SMALL, if r.hovered() { style::over(pal.surface, pal.editor_bg) } else { pal.editor_bg });
            painter.rect_stroke(b, style::RADIUS_SMALL, Stroke::new(1.0_f32, if r.has_focus() { pal.focus } else { pal.card_border }), StrokeKind::Inside);
            let check = Rect::from_center_size(pos2(b.min.x + 14.0, b.center().y), vec2(13.0, 13.0));
            if order.is_some() {
                painter.rect_filled(check, 3.0, pal.button_bg);
                icons::paint_named(&painter, check.shrink(0.5), "check", pal.button_fg);
            } else {
                painter.rect_stroke(check, 3.0, Stroke::new(1.0_f32, pal.icon_fg), StrokeKind::Inside);
            }
            painter.galley(pos2(check.max.x + 6.0, b.center().y - g.size().y / 2.0), g, pal.fg);
            if r.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if r.clicked() {
                toggle = Some((i, side));
            }
        }
        if m.tokens[k].pending() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(8));
        }
    }
    let line = Stroke::new(1.0_f32, pal.card_border);
    ui.painter().vline(rect.min.x + half, top.y_range(), line);
    ui.painter().hline(rect.x_range(), body.min.y - 0.5, line);

    // The bar of the result, which also sets the size of the two halves.
    let grip = ui.interact(bar, egui::Id::new(("merge-split", gi)), Sense::drag());
    if grip.hovered() || grip.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if grip.dragged() {
        m.share = (m.share + grip.drag_delta().y / room).clamp(0.2, 0.8);
    }
    let p = ui.painter_at(bar);
    p.hline(bar.x_range(), bar.min.y + 0.5, line);
    p.hline(bar.x_range(), bar.max.y - 0.5, line);
    let cy = bar.center().y;
    let t = p.text(pos2(bar.min.x + 14.0, cy), Align2::LEFT_CENTER, crate::i18n::t("Resultado"), style::semibold(12.0), pal.fg);
    let n = m.pending();
    let (said, color) = match n {
        0 => (crate::i18n::t("Tudo resolvido").to_string(), pal.test_passed),
        1 => (crate::i18n::t("Falta 1 conflito").to_string(), pal.desc),
        _ => (crate::tf!("Faltam {n} conflitos", "{n} conflicts left"), pal.desc),
    };
    let mut x = bar.max.x - 10.0;
    let mut run: Option<&str> = None;
    for (label, cmd, main) in [(crate::i18n::t("Concluir"), "mergeEditor.acceptMerge", true), (crate::i18n::t("Só o texto"), "merge.openResult", false)] {
        let w = p.layout_no_wrap(label.to_string(), FontId::proportional(style::UI_FONT), pal.fg).size().x + 24.0;
        let b = Rect::from_min_max(pos2(x - w, cy - 13.0), pos2(x, cy + 13.0));
        x = b.min.x - 8.0;
        let r = ui.interact(b, egui::Id::new((cmd, gi)), Sense::click()).named(label);
        style::button_at(&p, b, &r, label, main);
        if r.clicked() {
            run = Some(cmd);
        }
    }
    for (icon, tip, cmd) in [
        ("arrow-down", crate::i18n::t("Próximo conflito"), "merge.goToNextUnhandledConflict"),
        ("arrow-up", crate::i18n::t("Conflito anterior"), "merge.goToPreviousUnhandledConflict"),
    ] {
        let b = Rect::from_center_size(pos2(x - 12.0, cy), vec2(24.0, 24.0));
        x = b.min.x - 2.0;
        let r = ui.interact(b, egui::Id::new((cmd, gi)), Sense::click()).on_hover_text(tip).named(tip);
        if r.hovered() || r.has_focus() {
            p.rect_filled(b, style::RADIUS_SMALL, pal.surface);
        }
        icons::paint_named(&p, b.shrink(4.0), icon, pal.icon_fg);
        if r.clicked() {
            run = Some(cmd);
        }
    }
    p.with_clip_rect(Rect::from_min_max(bar.min, pos2(x - 4.0, bar.max.y))).text(
        pos2(t.max.x + 10.0, cy),
        Align2::LEFT_CENTER,
        said,
        FontId::proportional(12.0),
        color,
    );

    if let Some((i, side)) = toggle {
        m.toggle(doc, i, side);
    }
    if let Some(side) = all {
        let every: Vec<usize> = (0..m.regions.len()).collect();
        m.choose(doc, &every, &[side]);
    }
    if toggle.is_some() || all.is_some() {
        ui.ctx().request_repaint();
    }
    if let Some(cmd) = run {
        wb.actions.push(Action::Run(cmd.into(), Some(json!({ "doc": id }))));
    }
    result
}

/// Over the text of a file with conflicts: the way into the three panes.
pub fn merge_button(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect, id: u64, gi: usize) {
    let Some(d) = wb.docs.get(&id) else { return };
    if d.merge.is_some() || d.conflicts.1.is_empty() || rect.width() < 420.0 || rect.height() < 120.0 {
        return;
    }
    let label = crate::i18n::t("Resolver em três painéis");
    let w = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(style::UI_FONT), wb.pal.fg).size().x + 28.0;
    // In the middle: messages show up at the right.
    let b = Rect::from_min_size(pos2(rect.center().x - w / 2.0, rect.max.y - 46.0), vec2(w, 28.0));
    let r = ui.interact(b, egui::Id::new(("merge-open", gi)), Sense::click()).named(label);
    style::button_at(ui.painter(), b, &r, label, true);
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.clicked() {
        wb.actions.push(Action::Run("git.openMergeEditor".into(), Some(json!({ "doc": id }))));
    }
}

/// Whether the file still has conflict markers.
fn marked(path: &Path) -> bool {
    rustide_files::read_text(path).is_ok_and(|t| !conflicts(t.0.lines()).is_empty())
}

impl Workbench {
    /// Runs the command if it is one of this module's.
    pub fn merge_command(&mut self, cmd: &str, args: &Option<Value>) -> bool {
        let lh = self.line_height;
        let path = args.as_ref().and_then(|a| a["path"].as_str()).map(PathBuf::from);
        let doc = args.as_ref().and_then(|a| a["doc"].as_u64()).or(self.active_doc_id());
        if cmd == "git.openMergeEditor" {
            if let Some(p) = &path {
                self.open_path(p, None, false);
            }
            if let Some(id) = path.as_ref().map_or(doc, |_| self.active_doc_id()) {
                self.start_merge(id);
            }
            return true;
        }
        let known = matches!(
            cmd,
            "merge.goToNextUnhandledConflict"
                | "merge.goToPreviousUnhandledConflict"
                | "merge.toggleActiveConflictInput1"
                | "merge.toggleActiveConflictInput2"
                | "merge.acceptAllInput1"
                | "merge.acceptAllInput2"
                | "merge.openResult"
                | "mergeEditor.acceptMerge"
        );
        if !known {
            return false;
        }
        let Some((id, d, mut m)) = doc.and_then(|id| self.docs.get_mut(&id).map(|d| (id, d))).and_then(|(id, d)| d.merge.take().map(|m| (id, d, m))) else {
            self.status(crate::i18n::t("Abra antes um arquivo com conflitos nos três painéis"));
            return true;
        };
        m.sync(d);
        let every: Vec<usize> = (0..m.regions.len()).collect();
        let mut keep = true;
        match cmd {
            "merge.goToNextUnhandledConflict" | "merge.goToPreviousUnhandledConflict" => {
                if let Some(i) = m.next_open(cmd.contains("Previous")) {
                    m.go(d, i, lh);
                }
            }
            "merge.toggleActiveConflictInput1" => m.toggle(d, m.focus, Current),
            "merge.toggleActiveConflictInput2" => m.toggle(d, m.focus, Incoming),
            "merge.acceptAllInput1" => m.choose(d, &every, &[Current]),
            "merge.acceptAllInput2" => m.choose(d, &every, &[Incoming]),
            "merge.openResult" => keep = false,
            _ if m.pending() > 0 => {
                if let Some(i) = m.next_open(false) {
                    m.go(d, i, lh);
                }
                let n = m.pending();
                let text = if n == 1 {
                    crate::i18n::t("Ainda falta 1 conflito").to_string()
                } else {
                    crate::tf!("Ainda faltam {n} conflitos", "{n} conflicts still to solve")
                };
                d.merge = Some(m);
                self.notify(Severity::Warning, &text);
                return true;
            }
            _ => {
                let path = d.path.clone();
                d.merge = Some(m);
                // Without the file saved, git would take the old one.
                if self.save_doc(id, false) {
                    if let Some(p) = path {
                        self.finish_merge(id, p);
                    }
                }
                return true;
            }
        }
        if keep {
            d.merge = Some(m);
        }
        true
    }

    fn start_merge(&mut self, id: u64) {
        let repo = self.scm.repo();
        let Some(d) = self.docs.get_mut(&id) else { return };
        if d.merge.is_some() {
            return;
        }
        let Some(mut m) = Merge::new(&d.ed.model.text(), &d.language) else {
            let said = crate::i18n::t("Este arquivo não tem conflitos marcados no texto. Se um lado o apagou, prepare-o para ficar com ele, ou apague-o.");
            self.status(said);
            return;
        };
        if let (Some(repo), Some(path)) = (repo, d.path.clone()) {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send([1, 2, 3].map(|n| repo.show_stage(n, &path)));
            });
            m.stages = Some(rx);
        }
        d.merge = Some(Box::new(m));
    }

    /// The file is solved and saved: git hears it, and the person hears what is left.
    fn finish_merge(&mut self, id: u64, path: PathBuf) {
        let left = self.scm.status.merge.iter().filter(|c| c.path != path).count();
        if let Some(repo) = self.scm.repo() {
            let going = repo.in_progress();
            if self.scm.message.trim().is_empty() && going != Some("rebase") {
                self.scm.message = repo.merge_message().unwrap_or_default();
            }
            self.scm.run_op("add", move |r| r.stage(&[path]).map(|_| String::new()));
            let text = match (left, going) {
                (0, Some("rebase")) => crate::i18n::t("Conflitos resolvidos. Agora use \"Git: continuar o rebase\".").to_string(),
                (0, _) => crate::i18n::t("Conflitos resolvidos. Agora é só fazer o commit.").to_string(),
                (1, _) => crate::i18n::t("Arquivo resolvido. Falta 1 arquivo com conflito.").to_string(),
                (n, _) => crate::tf!("Arquivo resolvido. Faltam {n} arquivos com conflito.", "File solved. {n} files with conflicts left."),
            };
            self.notify(Severity::Info, &text);
            self.view = View::Scm;
            self.sidebar_visible = true;
        }
        if let Some(d) = self.docs.get_mut(&id) {
            d.merge = None;
        }
        for gi in (0..self.groups.len()).rev() {
            if let Some(ti) = self.groups[gi].tabs.iter().position(|t| *t == super::Tab::Doc(id)) {
                self.close_tab(gi, ti, false);
            }
        }
    }

    /// Stages files that were in conflict, after a word about the ones still marked.
    pub fn stage_solved(&mut self, paths: Vec<PathBuf>) {
        let (open, ready): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| marked(p));
        if !ready.is_empty() {
            self.scm.run_op("add", move |r| r.stage(&ready).map(|_| String::new()));
        }
        if let Some(p) = open.first() {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if open.len() == 1 {
                self.dialog = Some(Dialog::Confirm {
                    title: crate::tf!("Preparar \"{name}\" com conflitos?", "Stage \"{name}\" with conflicts?"),
                    detail: crate::i18n::t("O arquivo ainda tem conflitos marcados, e eles iriam para o commit.").into(),
                    action: "git:stageMarked".into(),
                    target: p.clone(),
                });
            } else {
                let n = open.len();
                self.notify(
                    Severity::Warning,
                    &crate::tf!("{n} arquivos ainda têm conflitos e ficaram de fora.", "{n} files still have conflicts and were left out."),
                );
            }
        }
    }

    /// Closes the panes of a file whose merge ended elsewhere (aborted, or solved in a terminal).
    pub fn merge_tick(&mut self) {
        if self.scm.root.is_none() {
            return;
        }
        let list = &self.scm.status.merge;
        for d in self.docs.values_mut() {
            let Some(m) = &mut d.merge else { continue };
            let here = d.path.as_ref().is_some_and(|p| list.iter().any(|c| c.path == *p));
            if m.listed && !here {
                d.merge = None;
            } else {
                m.listed |= here;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "um\n<<<<<<< HEAD\nA\n=======\nB\nBB\n>>>>>>> outra\nmeio\n<<<<<<< HEAD\n=======\nnovo\n>>>>>>> outra\nfim\n";

    fn start() -> (Document, Merge) {
        (Document::new(1, None, TEXT, "utf8", "plaintext"), Merge::new(TEXT, "plaintext").unwrap())
    }

    #[test]
    fn choices_add_up_and_come_undone() {
        let (mut d, mut m) = start();
        assert_eq!(m.names, ["HEAD", "outra"]);
        assert_eq!(m.pending(), 2);
        m.toggle(&mut d, 0, Incoming);
        assert_eq!(m.state(0), State::Picked(vec![Incoming]));
        assert_eq!(m.pending(), 1);
        m.toggle(&mut d, 0, Current);
        assert!(d.ed.model.text().starts_with("um\nB\nBB\nA\nmeio\n<<<<<<<"), "both, in the order they were picked");
        m.toggle(&mut d, 0, Incoming);
        m.toggle(&mut d, 0, Current);
        assert_eq!(d.ed.model.text(), TEXT, "no side brings the conflict back");
        // A side with nothing in it is a choice like the others.
        m.toggle(&mut d, 1, Current);
        assert_eq!(m.state(1), State::Picked(vec![Current]));
        m.toggle(&mut d, 1, Incoming);
        assert_eq!(m.state(1), State::Picked(vec![Current, Incoming]));
        // Undo takes the choices back one by one.
        d.ed.undo();
        m.sync(&d);
        assert_eq!((m.state(0), m.state(1)), (State::Open, State::Picked(vec![Current])));
        d.ed.undo();
        m.sync(&d);
        assert_eq!(m.pending(), 2);
        m.choose(&mut d, &[0, 1], &[Incoming]);
        assert_eq!(d.ed.model.text(), "um\nB\nBB\nmeio\nnovo\nfim\n");
        assert_eq!(m.pending(), 0);
    }

    #[test]
    fn edits_around_and_inside_a_conflict() {
        let (mut d, mut m) = start();
        m.toggle(&mut d, 0, Current);
        let edit = |d: &mut Document, m: &mut Merge, from: &str, to: &str| {
            let t = d.ed.model.text().replacen(from, to, 1);
            change_text(d, &t);
            m.sync(d);
        };
        edit(&mut d, &mut m, "um\n", "um\ndois\ntres\n");
        assert_eq!(m.state(0), State::Picked(vec![Current]), "lines typed above only push it down");
        edit(&mut d, &mut m, "A\n", "A mudado\n");
        assert_eq!(m.state(0), State::Manual);
        assert_eq!(m.state(1), State::Open);
        m.toggle(&mut d, 0, Incoming);
        m.toggle(&mut d, 1, Incoming);
        assert_eq!(d.ed.model.text(), "um\ndois\ntres\nB\nBB\nmeio\nnovo\nfim\n");
    }

    #[test]
    fn the_versions_of_each_branch() {
        let (_, mut m) = start();
        let s = |t: &str| Some(t.to_string());
        // Only here: `so aqui`; only there: `so la`. The result already has both.
        m.lines = split(TEXT);
        m.set_stages([s("um\nO\nmeio\nfim\n"), s("um\r\nA\r\nmeio\r\nfim\r\nso aqui\r\n"), s("so la\num\nB\nBB\nmeio\nnovo\nfim\n")], "plaintext");
        assert_eq!(m.regions[0].within, [(1, 2), (2, 4)]);
        assert_eq!(m.regions[1].within, [(3, 3), (5, 6)]);
        assert!(m.changed[1][0] && !m.changed[1][1], "what each side changed is marked");
        // Each line shows once, and a conflict starts on the same row in both panes.
        for k in 0..2 {
            let shown: Vec<usize> = m.rows.iter().filter_map(|r| r.lines[k]).collect();
            assert_eq!(shown, (0..m.texts[k].len()).collect::<Vec<_>>());
        }
        assert_eq!(m.rows[m.first_row(0)].lines, [Some(1), Some(2)]);
        assert_eq!(m.rows[m.first_row(1)].lines, [None, Some(5)]);
        // A version that does not match the file is not shown.
        let before = m.texts[0].clone();
        m.set_stages([None, s("outra coisa\n"), None], "plaintext");
        assert_eq!(m.texts[0], before);
    }

    #[test]
    fn places_follow_from_one_half_to_the_other() {
        let (_, m) = start();
        let row = m.first_row(1) as f32;
        assert_eq!(follow(m.anchors().into_iter(), row), m.regions[1].at.0 as f32);
        assert_eq!(follow(m.anchors().into_iter().map(|(a, b)| (b, a)), m.regions[1].at.0 as f32), row);
        assert!(Merge::new("sem conflito\n", "plaintext").is_none());
    }

    #[test]
    fn a_file_with_windows_line_endings_keeps_them() {
        let mut d = Document::new(1, None, &TEXT.replace('\n', "\r\n"), "utf8", "plaintext");
        let mut m = Merge::new(&d.ed.model.text(), "plaintext").unwrap();
        m.choose(&mut d, &[0, 1], &[Incoming]);
        assert_eq!(m.pending(), 0);
        assert_eq!(d.ed.model.text(), "um\nB\nBB\nmeio\nnovo\nfim\n");
        assert_eq!(d.ed.model.eol, rustide_text::Eol::CrLf);
    }
}
