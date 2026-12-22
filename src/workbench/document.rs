//! An open text document: the editor state plus what the workbench attaches to it
//! (tokens, diagnostics, git hunks, search matches, view state).

use super::view_map::{self, ViewMap};
use eframe::egui::{Color32, Vec2};
use rustide_lsp::Diagnostic;
use rustide_syntax::TokenCache;
use rustide_text::diff::Hunk;
use rustide_text::{EditorState, Position, TextModel};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

/// A text an extension attaches before or after a range.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attachment {
    pub text: String,
    pub color: Option<Color32>,
    pub background: Option<Color32>,
    pub italic: bool,
}

/// A range decorated by an extension (`TextEditor.setDecorations`), with its colors resolved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decoration {
    /// The decoration type it belongs to; setting that type again replaces its ranges.
    pub key: String,
    pub start: Position,
    pub end: Position,
    pub background: Option<Color32>,
    pub color: Option<Color32>,
    pub border: Option<Color32>,
    pub ruler: Option<Color32>,
    pub underline: bool,
    pub strike: bool,
    pub italic: bool,
    pub opacity: Option<f32>,
    pub whole_line: bool,
    pub before: Option<Attachment>,
    pub after: Option<Attachment>,
    pub hover: String,
    /// A picture for the margin of its first line.
    pub gutter: Option<String>,
}

pub struct Document {
    pub path: Option<PathBuf>,
    pub untitled: String,
    pub ed: EditorState,
    pub language: String,
    pub encoding: &'static str,
    pub tokens: TokenCache,
    pub scroll: Vec2,
    pub diagnostics: Vec<Diagnostic>,
    pub hunks: Vec<Hunk>,
    pub head_text: Option<String>,
    pub hunks_version: u64,
    pub lsp_version: u64,
    pub last_edit: Option<Instant>,
    pub disk_mtime: Option<SystemTime>,
    pub reveal: bool,
    pub seen_version: u64,
    /// Bracket nesting depth at the start of each line, for the version it was computed at.
    pub bracket_depths: (u64, Vec<u32>),
    /// Name of a text that is not a file: one an extension provides (`git:/a.rs?HEAD`).
    pub uri: Option<String>,
    /// Lines on screen the last time it was drawn, as (first, last).
    pub visible: (usize, usize),
    /// Labels between the characters, as (line, char column, label with its padding): the hints
    /// of the language server and what extensions attach in the middle of a line.
    pub inlay: Vec<(usize, usize, String)>,
    hints: Vec<(usize, usize, String)>,
    /// Colors, borders and texts extensions put on ranges.
    pub decorations: Vec<Decoration>,
    /// Version the last inlay hint request was sent for.
    pub inlay_asked: u64,
    /// Colors by the language server's understanding of the code.
    pub semantic: super::more::Semantic,
    pub lenses: super::ext_more::Lenses,
    /// Merge conflicts in the text, for the version they were looked for in.
    pub conflicts: (u64, Vec<super::git_more::Conflict>),
    /// The three panes over this text, while its conflicts are being solved.
    pub merge: Option<Box<super::merge_view::Merge>>,
    /// Occurrences of the symbol under the cursor: (version, cursor, char ranges).
    pub highlights: (u64, Position, Vec<(Position, Position)>),
    /// Who last changed each line, for the version it was computed at.
    pub blame: (u64, Vec<rustide_git::BlameLine>),
    pub blame_asked: u64,
    /// Fields of the snippet still to visit with Tab, as (start, end) distances in bytes from
    /// the end of the document, which stay right while typing in an earlier field.
    pub snippet_fields: Vec<Vec<(usize, usize)>>,
    /// The field being filled: the length of the text when it was selected, and the distances
    /// from the end of each place it appears in, the main one first.
    pub snippet_at: (usize, Vec<(usize, usize)>),
    /// Folded blocks: the header line and its text, which finds it again after edits.
    pub folds: std::collections::BTreeMap<usize, String>,
    /// Word wrap switched for this editor only (Alt+Z), over `editor.wordWrap`.
    pub wrap: Option<bool>,
    /// Rows on screen for the current text, folds and width, with the key they were built for.
    view: (u64, std::sync::Arc<ViewMap>),
    /// How each line text wraps at (columns, tab size), so an edit only works out its own line.
    wraps: ((usize, usize), std::collections::HashMap<u64, view_map::Breaks>),
    /// Version and line count the folds were last checked against, and the first line edited since.
    folds_seen: (u64, usize),
    edited_from: usize,
}

pub fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok())
}

/// Indentation detection (`editor.detectIndentation`): the most common indent step of the
/// first 10 000 lines, and whether tabs or spaces lead more lines (VS Code `indentation.ts`).
pub fn detect_indentation(text: &str) -> Option<(usize, bool)> {
    let mut tabs = 0;
    let mut spaces = 0;
    let mut steps = [0usize; 9];
    let mut prev = 0usize;
    for line in text.lines().take(10_000) {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with('\t') {
            tabs += 1;
            continue;
        }
        let n = line.chars().take_while(|c| *c == ' ').count();
        if n > 0 {
            spaces += 1;
        }
        let d = n.abs_diff(prev);
        if (2..=8).contains(&d) {
            steps[d] += 1;
        }
        prev = n;
    }
    if tabs == 0 && spaces == 0 {
        return None;
    }
    if tabs > spaces {
        return Some((4, false));
    }
    let best = (2..=8).max_by_key(|&i| (steps[i], i == 4)).unwrap_or(4);
    Some((if steps[best] == 0 { 4 } else { best }, true))
}

impl Document {
    pub fn new(id: u64, path: Option<PathBuf>, text: &str, encoding: &'static str, language: &str) -> Document {
        let mut ed = EditorState::new(TextModel::new(text));
        let (lc, bc) = comment_tokens(language);
        ed.line_comment = lc.map(String::from);
        ed.block_comment = bc.map(|(a, b)| (a.to_string(), b.to_string()));
        let disk_mtime = path.as_deref().and_then(mtime);
        Document {
            untitled: crate::tf!("Sem título-{id}", "Untitled-{id}"),
            path,
            ed,
            language: language.into(),
            encoding,
            tokens: TokenCache::new(language),
            scroll: Vec2::ZERO,
            bracket_depths: (u64::MAX, Vec::new()),
            uri: None,
            visible: (0, 0),
            inlay: Vec::new(),
            hints: Vec::new(),
            decorations: Vec::new(),
            inlay_asked: u64::MAX,
            semantic: Default::default(),
            lenses: Default::default(),
            conflicts: (u64::MAX, Vec::new()),
            merge: None,
            blame: (u64::MAX, Vec::new()),
            blame_asked: u64::MAX,
            snippet_fields: Vec::new(),
            snippet_at: Default::default(),
            folds: Default::default(),
            wrap: None,
            view: (u64::MAX, Default::default()),
            wraps: Default::default(),
            folds_seen: (u64::MAX, 0),
            edited_from: usize::MAX,
            highlights: (u64::MAX, Position::new(usize::MAX, 0), Vec::new()),
            diagnostics: Vec::new(),
            hunks: Vec::new(),
            head_text: None,
            hunks_version: 0,
            lsp_version: 0,
            last_edit: None,
            disk_mtime,
            reveal: true,
            seen_version: 1,
        }
    }

    pub fn title(&self) -> String {
        self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.untitled.clone())
    }

    pub fn is_dirty(&self) -> bool {
        self.ed.model.is_dirty() || (self.path.is_none() && self.uri.is_none() && !self.ed.model.buffer.is_empty())
    }

    pub fn version(&self) -> u64 {
        self.ed.model.version
    }

    /// Bracket depth at the start of `line`. Recomputed for the whole file only after an edit.
    pub fn bracket_depth(&mut self, line: usize) -> u32 {
        let v = self.version();
        if self.bracket_depths.0 != v {
            let n = self.ed.model.line_count();
            let mut out = Vec::with_capacity(n + 1);
            let mut depth = 0u32;
            for l in 0..n {
                out.push(depth);
                for ch in self.ed.model.line(l).chars() {
                    match ch {
                        '(' | '[' | '{' => depth += 1,
                        ')' | ']' | '}' => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                }
            }
            out.push(depth);
            self.bracket_depths = (v, out);
        }
        self.bracket_depths.1.get(line).copied().unwrap_or(0)
    }

    pub fn set_language(&mut self, lang: &str) {
        self.language = lang.into();
        self.tokens.reset(lang);
        let (lc, bc) = comment_tokens(lang);
        self.ed.line_comment = lc.map(String::from);
        self.ed.block_comment = bc.map(|(a, b)| (a.to_string(), b.to_string()));
    }

    /// Called after the text changed: invalidates tokens from `line` on.
    pub fn changed_from(&mut self, line: usize) {
        self.edited_from = self.edited_from.min(line);
        self.tokens.invalidate_from(line);
        self.last_edit = Some(Instant::now());
        self.reveal = true;
    }

    /// Notices version changes made by any path (undo, LSP edits) and invalidates tokens.
    pub fn sync_version(&mut self) {
        if self.seen_version != self.version() {
            let line = self.ed.selections.iter().map(|s| s.start().line).min().unwrap_or(0).saturating_sub(1);
            self.edited_from = self.edited_from.min(line);
            self.tokens.invalidate_from(line);
            self.seen_version = self.version();
            if self.last_edit.is_none() {
                self.last_edit = Some(Instant::now());
            }
        }
    }

    /// Hints from a language server (or an extension) for the whole document.
    pub fn set_hints(&mut self, hints: Vec<(usize, usize, String)>) {
        self.hints = hints;
        self.merge_labels();
    }

    /// Replaces the ranges of the decoration type `key`.
    pub fn set_decorations(&mut self, key: &str, list: Vec<Decoration>) {
        self.decorations.retain(|d| d.key != key);
        self.decorations.extend(list);
        self.merge_labels();
    }

    fn merge_labels(&mut self) {
        self.inlay = self.hints.clone();
        for d in &self.decorations {
            for (at, a) in [(d.start, &d.before), (d.end, &d.after)] {
                // At the end of a line they are drawn after it and take no columns.
                if let Some(a) = a.as_ref().filter(|_| at.line < self.ed.model.line_count() && at.col < self.ed.model.line_len_chars(at.line)) {
                    self.inlay.push((at.line, at.col, a.text.clone()));
                }
            }
        }
    }

    /// Columns taken by inlay hints on `line` before char column `col`; `inclusive` also
    /// counts hints sitting exactly at `col` (text is drawn after them, the cursor before).
    pub fn hint_shift(&self, line: usize, col: usize, inclusive: bool) -> usize {
        self.inlay.iter().filter(|h| h.0 == line && (h.1 < col || (inclusive && h.1 == col))).map(|h| h.2.chars().count()).sum()
    }

    /// Visual column of the cursor at `col`, hints included.
    pub fn cursor_vcol(&self, line: usize, text: &str, col: usize) -> usize {
        self.ed.visual_col(text, col) + self.hint_shift(line, col, false)
    }

    /// Char column for a click at visual column `v`, skipping over hints.
    pub fn col_at_vcol(&self, line: usize, text: &str, v: f32) -> usize {
        if !self.inlay.iter().any(|h| h.0 == line) {
            return self.ed.col_from_visual(text, v);
        }
        let n = text.chars().count();
        (0..=n)
            .min_by(|a, b| {
                let da = (self.cursor_vcol(line, text, *a) as f32 - v).abs();
                let db = (self.cursor_vcol(line, text, *b) as f32 - v).abs();
                da.total_cmp(&db)
            })
            .unwrap_or(0)
    }

    /// The rows on screen for `wrap` columns (None: lines do not wrap), rebuilt when the text,
    /// the folds, the width or the hints changed. Folds around a cursor open first.
    pub fn view_map(&mut self, wrap: Option<usize>) -> std::sync::Arc<ViewMap> {
        use std::hash::{Hash, Hasher};
        self.track_folds();
        if !self.folds.is_empty() {
            self.reveal_cursors();
        }
        let tab = self.ed.options.tab_size.max(1);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.version(), wrap, tab).hash(&mut h);
        self.folds.keys().for_each(|k| k.hash(&mut h));
        if wrap.is_some() {
            self.inlay.hash(&mut h);
        }
        let key = h.finish();
        if self.view.0 != key {
            let model = &self.ed.model;
            let hidden: Vec<(usize, usize)> = self.folds.keys().filter_map(|&l| Some((l + 1, view_map::fold_end(model, l, tab)?))).collect();
            let mut hints: std::collections::HashMap<usize, Vec<(usize, &str)>> = Default::default();
            if wrap.is_some() {
                for (l, c, t) in &self.inlay {
                    hints.entry(*l).or_default().push((*c, t));
                }
            }
            let wide = (wrap.unwrap_or(0), tab);
            if self.wraps.0 != wide || self.wraps.1.len() > 2 * model.line_count() + 1000 {
                self.wraps = (wide, Default::default());
            }
            let known = std::cell::RefCell::new(&mut self.wraps.1);
            let breaks = |line: usize| {
                let text = model.line(line);
                let own = hints.get(&line);
                // Lines that surely fit skip the work below.
                if own.is_none() && text.len() <= wrap.unwrap_or(0) && !text.contains('\t') {
                    return (Vec::new(), 0);
                }
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (&text, own).hash(&mut h);
                let id = h.finish();
                if let Some(b) = known.borrow().get(&id) {
                    return b.clone();
                }
                let mut shown: Vec<char> = Vec::with_capacity(text.len());
                let mut col = 0;
                for (i, c) in text.chars().enumerate() {
                    for (_, t) in own.into_iter().flatten().filter(|h| h.0 == i) {
                        shown.extend(t.chars());
                    }
                    let n = if c == '\t' { tab - col % tab } else { 1 };
                    col += n;
                    shown.extend(std::iter::repeat_n(if c == '\t' { ' ' } else { c }, n));
                }
                let b = view_map::wrap_line(&shown, wrap.unwrap_or(usize::MAX));
                known.borrow_mut().insert(id, b.clone());
                b
            };
            let map = ViewMap::build(model.line_count(), &hidden, if wrap.is_some() { Some(&breaks) } else { None });
            self.view = (key, std::sync::Arc::new(map));
        }
        self.view.1.clone()
    }

    /// Moves the folds along with edits made since the last look.
    fn track_folds(&mut self) {
        let now = (self.version(), self.ed.model.line_count());
        if self.folds_seen != now {
            if !self.folds.is_empty() {
                let delta = now.1 as isize - self.folds_seen.1 as isize;
                self.folds = view_map::shift_folds(&self.folds, &self.ed.model, self.edited_from.saturating_add(1), delta);
            }
            // Decorations below the edit move with their lines until the extension sends new ones.
            let delta = now.1 as isize - self.folds_seen.1 as isize;
            // `edited_from` is the line before the edit, except on the first one.
            let edited = self.ed.primary().start().line.saturating_add_signed(-delta.max(0));
            let from = if self.edited_from == 0 && edited == 0 { 0 } else { self.edited_from.saturating_add(1) };
            self.lenses.shift(from, delta);
            if !self.decorations.is_empty() {
                for d in self.decorations.iter_mut().filter(|d| delta != 0 && d.start.line > from) {
                    d.start.line = d.start.line.saturating_add_signed(delta);
                    d.end.line = d.end.line.saturating_add_signed(delta);
                }
                self.merge_labels();
            }
            self.folds_seen = now;
        }
        self.edited_from = usize::MAX;
    }

    /// Opens the folds that hide a cursor.
    fn reveal_cursors(&mut self) {
        let tab = self.ed.options.tab_size;
        let (model, sels) = (&self.ed.model, &self.ed.selections);
        self.folds.retain(|&l, _| match view_map::fold_end(model, l, tab) {
            Some(end) => !sels.iter().any(|s| s.head.line > l && s.head.line <= end),
            None => false,
        });
    }

    /// Folds the block headed by `line`; cursors inside it move to the end of the header.
    pub fn fold(&mut self, line: usize) -> bool {
        self.track_folds();
        let Some(end) = view_map::fold_end(&self.ed.model, line, self.ed.options.tab_size) else { return false };
        let text = self.ed.model.line(line);
        let at = Position::new(line, text.chars().count());
        for s in &mut self.ed.selections {
            if s.head.line > line && s.head.line <= end {
                *s = rustide_text::Selection::caret(at);
            }
        }
        self.ed.normalize();
        self.folds.insert(line, text);
        true
    }

    /// Folds the innermost open block around `line`.
    pub fn fold_around(&mut self, line: usize) {
        let tab = self.ed.options.tab_size;
        let header = (0..=line).rev().find(|&l| {
            !self.folds.contains_key(&l) && view_map::can_fold(&self.ed.model, l, tab) && view_map::fold_end(&self.ed.model, l, tab).is_some_and(|e| e >= line)
        });
        if let Some(l) = header {
            self.fold(l);
        }
    }

    pub fn toggle_fold(&mut self, line: usize) {
        self.track_folds();
        if self.folds.remove(&line).is_none() {
            self.fold(line);
        }
    }

    pub fn fold_all(&mut self) {
        for l in view_map::all_folds(&self.ed.model, self.ed.options.tab_size) {
            self.fold(l);
        }
    }

    /// Folds the blocks `level` deep (1: the outermost), except those the cursor is in.
    pub fn fold_level(&mut self, level: usize) {
        let tab = self.ed.options.tab_size;
        let cursor = self.ed.primary().head.line;
        let mut open: Vec<usize> = Vec::new();
        for l in 0..self.ed.model.line_count() {
            open.retain(|&end| end >= l);
            if !view_map::can_fold(&self.ed.model, l, tab) {
                continue;
            }
            let Some(end) = view_map::fold_end(&self.ed.model, l, tab) else { continue };
            open.push(end);
            if open.len() == level && !(l..=end).contains(&cursor) {
                self.fold(l);
            }
        }
    }

    /// Up and down by rows on screen, which are not lines when something is folded or wrapped.
    pub fn move_rows(&mut self, delta: isize, extend: bool) {
        let map = self.view.1.clone();
        if map.is_identity() {
            self.ed.move_vertical(delta, extend);
            return;
        }
        let mut out = Vec::new();
        for s in &self.ed.selections {
            let text = self.ed.model.line(s.head.line);
            let v = self.cursor_vcol(s.head.line, &text, s.head.col);
            let r = map.row_of(s.head.line, v);
            let from = map.row(r);
            let goal = s.preferred_col.unwrap_or(v.saturating_sub(from.start) + from.indent);
            let target = r as isize + delta;
            let last = self.ed.model.line_count() - 1;
            let (p, goal) = if target < 0 {
                (Position::new(0, 0), None)
            } else if target >= map.count() as isize {
                (Position::new(last, self.ed.model.line_len_chars(last)), None)
            } else {
                let to = map.row(target as usize);
                let text = self.ed.model.line(to.line);
                let v = to.start.saturating_add(goal.saturating_sub(to.indent)).min(to.end - 1);
                (Position::new(to.line, self.col_at_vcol(to.line, &text, v as f32)), Some(goal))
            };
            let mut n = if extend { rustide_text::Selection::new(s.anchor, p) } else { rustide_text::Selection::caret(p) };
            n.preferred_col = goal;
            out.push(n);
        }
        self.ed.selections = out;
        self.ed.normalize();
        self.ed.model.can_merge_typing = false;
    }

    /// After moving sideways: a cursor that entered a folded block jumps over it.
    pub fn skip_folds(&mut self, forward: bool, extend: bool) {
        if self.folds.is_empty() {
            return;
        }
        let tab = self.ed.options.tab_size;
        let ranges: Vec<(usize, usize)> = self.folds.keys().filter_map(|&l| Some((l, view_map::fold_end(&self.ed.model, l, tab)?))).collect();
        for s in &mut self.ed.selections {
            // Nested folds: the outermost one comes first, in line order.
            if let Some(&(a, b)) = ranges.iter().find(|(a, b)| s.head.line > *a && s.head.line <= *b) {
                let last = self.ed.model.line_count() - 1;
                s.head = if forward && b < last { Position::new(b + 1, 0) } else { Position::new(a, self.ed.model.line_len_chars(a)) };
                if !extend {
                    s.anchor = s.head;
                }
            }
        }
        self.ed.normalize();
    }

    /// The row a line was drawn on, the last time.
    pub fn first_row(&self, line: usize) -> usize {
        self.view.1.first_row(line)
    }

    pub fn goto(&mut self, p: Position) {
        self.ed.set_cursor(p, false);
        self.reveal = true;
    }
}

/// Built-in comment tokens per language (extensions' language configurations override).
pub fn comment_tokens(lang: &str) -> (Option<&'static str>, Option<(&'static str, &'static str)>) {
    match lang {
        "python" | "shellscript" | "powershell" | "yaml" | "toml" | "makefile" | "dockerfile" | "ruby" | "r" | "perl" => (Some("#"), None),
        "lua" | "sql" | "haskell" => (Some("--"), None),
        "html" | "xml" | "markdown" => (None, Some(("<!--", "-->"))),
        "css" => (None, Some(("/*", "*/"))),
        "bat" => (Some("REM"), None),
        "ini" => (Some(";"), None),
        "antt" => (Some("--"), Some(("{-", "-}"))),
        "plaintext" | "json" => (None, None),
        _ => (Some("//"), Some(("/*", "*/"))),
    }
}

pub fn language_name(id: &str) -> String {
    match id {
        "rust" => "Rust".into(),
        "rattle" => "Rattle".into(),
        "antt" => "AnTT".into(),
        "typescript" => "TypeScript".into(),
        "typescriptreact" => "TypeScript JSX".into(),
        "javascript" => "JavaScript".into(),
        "javascriptreact" => "JavaScript JSX".into(),
        "python" => "Python".into(),
        "json" => "JSON".into(),
        "jsonc" => "JSON with Comments".into(),
        "markdown" => "Markdown".into(),
        "plaintext" => crate::i18n::t("Texto simples").into(),
        "cpp" => "C++".into(),
        "csharp" => "C#".into(),
        "shellscript" => crate::i18n::t("Script de shell").into(),
        "powershell" => "PowerShell".into(),
        "toml" => "TOML".into(),
        "yaml" => "YAML".into(),
        "html" => "HTML".into(),
        "css" => "CSS".into(),
        "go" => "Go".into(),
        other => {
            let mut s = other.to_string();
            if let Some(f) = s.get_mut(0..1) {
                f.make_ascii_uppercase();
            }
            s
        }
    }
}

pub const LANGUAGES: &[&str] = &[
    "plaintext",
    "rust",
    "rattle",
    "antt",
    "typescript",
    "typescriptreact",
    "javascript",
    "javascriptreact",
    "python",
    "go",
    "c",
    "cpp",
    "csharp",
    "java",
    "kotlin",
    "json",
    "jsonc",
    "toml",
    "yaml",
    "markdown",
    "html",
    "css",
    "xml",
    "shellscript",
    "powershell",
    "bat",
    "sql",
    "lua",
    "ruby",
    "php",
    "swift",
    "dart",
    "zig",
    "ini",
    "makefile",
    "dockerfile",
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_by_rows_skips_folds_and_follows_wrapped_rows() {
        let mut d = Document::new(1, None, "fn a() {\n    b();\n}\nlonga linha de texto aqui\nfim\n", "UTF-8", "rust");
        assert!(d.fold(0));
        assert_eq!(d.view_map(None).count(), 5);
        d.ed.set_cursor(Position::new(0, 0), false);
        d.move_rows(1, false);
        assert_eq!(d.ed.primary().head, Position::new(2, 0), "down from a folded header goes to the closing brace");
        d.move_rows(-1, false);
        d.ed.move_end(false);
        d.ed.move_right(false);
        d.skip_folds(true, false);
        assert_eq!(d.ed.primary().head, Position::new(2, 0), "right at the end of the header jumps the fold");
        // Typing above keeps the block folded.
        d.ed.set_cursor(Position::new(0, 0), false);
        d.ed.type_text("\n");
        d.changed_from(0);
        d.view_map(None);
        assert_eq!(d.folds.keys().copied().collect::<Vec<_>>(), vec![1]);
        // Jumping into it opens it.
        d.goto(Position::new(2, 1));
        d.view_map(None);
        assert!(d.folds.is_empty());
        // Wrapped rows: down stays on the same line, in its next row.
        let map = d.view_map(Some(12));
        assert_eq!(map.count(), d.ed.model.line_count() + 2);
        d.ed.set_cursor(Position::new(4, 3), false);
        d.move_rows(1, false);
        assert_eq!(d.ed.primary().head.line, 4);
        assert!(d.ed.primary().head.col > 3);
    }

    #[test]
    fn indentation() {
        assert_eq!(detect_indentation("a\n  b\n    c\n  d\n"), Some((2, true)));
        assert_eq!(detect_indentation("a\n\tb\n\t\tc\n"), Some((4, false)));
    }

    /// Run by hand: `cargo test --release wrap_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn wrap_cost_of_typing_in_a_big_file() {
        let text = "    let resultado = calcular(primeiro, segundo, terceiro) + outro_valor_qualquer(quarto, quinto);";
        let text: String = (0..50_000).map(|i| format!("{text} // {i}\n")).collect();
        let mut d = Document::new(1, None, &text, "UTF-8", "rust");
        for wrap in [None, Some(80)] {
            d.view_map(wrap);
            let start = std::time::Instant::now();
            for _ in 0..20 {
                d.ed.type_text("x");
                d.changed_from(0);
                d.view_map(wrap);
            }
            println!("{wrap:?}: {:?} per key", start.elapsed() / 20);
        }
    }
}
