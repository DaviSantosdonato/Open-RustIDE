//! The less common commands of the editor: selection by structure, all occurrences, brackets,
//! lines as a list, letter case (VS Code `linesOperations.ts`, `smartSelect.ts`,
//! `bracketMatching.ts`, `blockCommentCommand.ts`, `cursorUndo.ts`).

use crate::editor::EditorState;
use crate::model::{Edit, EditKind, Position, Selection};
use crate::word::{classify, CharClass};

const BRACKETS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
/// How far from the cursor a bracket is looked for, in bytes.
const REACH: usize = 2_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Case {
    Upper,
    Lower,
    Title,
    Snake,
    Camel,
    Kebab,
}

/// The words of an identifier or of a text: `fooBar_baz qux` → foo, Bar, baz, qux.
fn words(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let c: Vec<char> = s.chars().collect();
    let mut cur = String::new();
    for (i, &ch) in c.iter().enumerate() {
        if !ch.is_alphanumeric() {
            out.extend(Some(std::mem::take(&mut cur)).filter(|w| !w.is_empty()));
            continue;
        }
        let prev = i.checked_sub(1).map(|p| c[p]);
        let next_lower = c.get(i + 1).is_some_and(|n| n.is_lowercase());
        if ch.is_uppercase() && prev.is_some_and(|p| p.is_lowercase() || p.is_numeric() || (p.is_uppercase() && next_lower)) {
            out.extend(Some(std::mem::take(&mut cur)).filter(|w| !w.is_empty()));
        }
        cur.push(ch);
    }
    out.extend(Some(cur).filter(|w| !w.is_empty()));
    out
}

fn capital(w: &str) -> String {
    let mut it = w.chars();
    it.next().map(|c| c.to_uppercase().chain(it.flat_map(|c| c.to_lowercase())).collect()).unwrap_or_default()
}

pub fn change_case(s: &str, case: Case) -> String {
    let by_line = |f: &dyn Fn(&str) -> String| s.split('\n').map(f).collect::<Vec<_>>().join("\n");
    // The separators at the ends are of the text, not of the name.
    let name = |f: &dyn Fn(&str) -> String| {
        by_line(&|l| {
            let core = l.trim_matches(|c: char| !c.is_alphanumeric());
            if core.is_empty() {
                return l.to_string();
            }
            let at = l.find(core).unwrap_or(0);
            format!("{}{}{}", &l[..at], f(core), &l[at + core.len()..])
        })
    };
    match case {
        Case::Upper => s.to_uppercase(),
        Case::Lower => s.to_lowercase(),
        Case::Title => {
            let mut out = String::new();
            let mut word = String::new();
            for c in s.chars() {
                if c.is_alphanumeric() || c == '\'' || c == '’' {
                    word.push(c);
                } else {
                    out.push_str(&capital(&std::mem::take(&mut word)));
                    out.push(c);
                }
            }
            out + &capital(&word)
        }
        Case::Snake => name(&|l| words(l).join("_").to_lowercase()),
        Case::Kebab => name(&|l| words(l).join("-").to_lowercase()),
        Case::Camel => name(&|l| words(l).iter().enumerate().map(|(i, w)| if i == 0 { w.to_lowercase() } else { capital(w) }).collect()),
    }
}

impl EditorState {
    fn select_after(&mut self, sels: Vec<Selection>) {
        self.selections = sels;
        self.model.set_selections_after(&self.selections);
    }

    // ----- occurrences ---------------------------------------------------------------------

    /// Ctrl+Shift+L: every occurrence of the selection, or of the word at the cursor.
    pub fn select_all_occurrences(&mut self) {
        let s = self.primary();
        let (from, needle, whole) = if s.is_empty() {
            let Some((a, _, w)) = self.word_at_cursor() else { return };
            (a, w, true)
        } else {
            (s.start(), self.model.text_in(s.start(), s.end()), false)
        };
        let text = self.model.text();
        let is_word = |c: Option<char>| c.is_some_and(|c| classify(c, &self.options.word_separators) == CharClass::Word);
        let mut found: Vec<Selection> = Vec::new();
        for (at, _) in text.match_indices(&needle) {
            let end = at + needle.len();
            if whole && (is_word(text[..at].chars().next_back()) || is_word(text[end..].chars().next())) {
                continue;
            }
            found.push(Selection::new(self.model.position_of(at), self.model.position_of(end)));
        }
        // The one at the cursor stays the main one.
        if let Some(i) = found.iter().position(|f| f.start() == from) {
            let p = found.remove(i);
            found.push(p);
            self.selections = found;
        }
    }

    /// Ctrl+K Ctrl+D: leaves the last occurrence out and goes on to the next.
    pub fn skip_occurrence(&mut self) {
        let n = self.selections.len();
        let last = self.primary();
        self.add_next_occurrence();
        if self.selections.len() > n {
            self.selections.retain(|s| *s != last);
        }
    }

    /// Shift+Alt+I: a cursor at the end of each selected line.
    pub fn cursors_at_line_ends(&mut self) {
        let mut out = Vec::new();
        for s in &self.selections {
            let (a, b) = (s.start(), s.end());
            for l in a.line..b.line {
                out.push(Selection::caret(Position::new(l, self.model.line_len_chars(l))));
            }
            if b.col > 0 || a.line == b.line {
                out.push(Selection::caret(b));
            }
        }
        self.selections = out;
        self.normalize();
    }

    /// The same columns on each line from `a` to `b` (Shift+Alt and drag).
    pub fn select_column(&mut self, a: Position, b: Position) {
        let lines: Vec<usize> = if a.line <= b.line { (a.line..=b.line).collect() } else { (b.line..=a.line).rev().collect() };
        let last = self.model.line_count() - 1;
        let mut out: Vec<Selection> = Vec::new();
        for l in lines.into_iter().filter(|l| *l <= last) {
            let len = self.model.line_len_chars(l);
            // A line too short for the block has no part in it.
            if len < a.col.min(b.col) && l != a.line {
                continue;
            }
            out.push(Selection::new(Position::new(l, a.col.min(len)), Position::new(l, b.col.min(len))));
        }
        if !out.is_empty() {
            self.selections = out;
        }
    }

    // ----- brackets ------------------------------------------------------------------------

    /// The pair of brackets that touches `p` or, failing that, goes around it: byte offsets of
    /// the opening and of the closing one.
    pub fn bracket_pair(&self, p: Position) -> Option<(usize, usize)> {
        let text = self.model.text();
        let at = self.model.offset_of(p);
        let touching = [text[at..].chars().next().map(|c| (at, c)), text[..at].chars().next_back().map(|c| (at - c.len_utf8(), c))];
        for (i, c) in touching.into_iter().flatten() {
            if BRACKETS.iter().any(|b| b.0 == c) {
                return close_of(&text, i, c).map(|e| (i, e));
            }
            if BRACKETS.iter().any(|b| b.1 == c) {
                return open_of(&text, i, Some(c)).map(|s| (s, i));
            }
        }
        let open = open_of(&text, at, None)?;
        Some((open, close_of(&text, open, text[open..].chars().next()?)?))
    }

    /// Ctrl+Shift+\: from one bracket to the other; from inside, to the closing one.
    pub fn jump_to_bracket(&mut self) {
        let sels: Vec<Selection> = self
            .selections
            .iter()
            .map(|s| match self.bracket_pair(s.head) {
                Some((a, b)) => {
                    let at = self.model.offset_of(s.head);
                    Selection::caret(self.model.position_of(if at == b || at == b + 1 { a } else { b }))
                }
                None => *s,
            })
            .collect();
        self.selections = sels;
        self.normalize();
    }

    pub fn select_to_bracket(&mut self) {
        let sels = self
            .selections
            .iter()
            .map(|s| match self.bracket_pair(s.head) {
                Some((a, b)) => Selection::new(self.model.position_of(a), self.model.position_of(b + 1)),
                None => *s,
            })
            .collect();
        self.selections = sels;
        self.normalize();
    }

    // ----- selection by structure ----------------------------------------------------------

    /// Shift+Alt+Right: word, inside of the quotes or brackets, with them, line, whole text.
    pub fn grow_selection(&mut self) {
        let before = self.selections.clone();
        let text = self.model.text();
        let grown: Vec<Selection> = before.iter().map(|s| self.grown(s, &text)).collect();
        if grown != before {
            // Moving the cursor in between starts over.
            if self.grown.last().is_none_or(|g| g.1 != before) {
                self.grown.clear();
            }
            self.grown.push((before, grown.clone()));
            self.selections = grown;
            self.normalize();
            if let Some(g) = self.grown.last_mut() {
                g.1 = self.selections.clone();
            }
        }
    }

    /// Shift+Alt+Left: back one step.
    pub fn shrink_selection(&mut self) {
        match self.grown.pop() {
            Some((before, now)) if now == self.selections => self.selections = before,
            _ => self.grown.clear(),
        }
    }

    fn grown(&self, s: &Selection, text: &str) -> Selection {
        let (a, b) = (self.model.offset_of(s.start()), self.model.offset_of(s.end()));
        let mut options: Vec<(usize, usize)> = Vec::new();
        if s.start().line == s.end().line {
            let line = self.model.line(s.start().line);
            let start = a - self.byte_col(&line, s.start().col);
            // The word.
            let word = |c: char| classify(c, &self.options.word_separators) == CharClass::Word;
            if text[a..b].chars().all(word) {
                let from = text[start..a].char_indices().rev().take_while(|c| word(c.1)).last().map_or(a, |c| start + c.0);
                let rest = &text[b..start + line.len()];
                options.push((from, b + rest.find(|c| !word(c)).unwrap_or(rest.len())));
            }
            // Text in quotes on this line.
            let mut open: Option<(char, usize)> = None;
            let mut escaped = false;
            for (i, c) in line.char_indices() {
                match (c, open) {
                    _ if escaped => escaped = false,
                    ('\\', _) => escaped = true,
                    ('"' | '\'' | '`', None) => open = Some((c, i)),
                    (_, Some((q, from))) if c == q => {
                        options.extend([(start + from + 1, start + i), (start + from, start + i + 1)]);
                        open = None;
                    }
                    _ => {}
                }
            }
        }
        // Each pair of brackets around.
        let mut at = a;
        for _ in 0..64 {
            let Some(open) = open_of(text, at, None) else { break };
            let c = text[open..].chars().next().unwrap_or('(');
            if let Some(close) = close_of(text, open, c) {
                options.extend([(open + 1, close), (open, close + 1)]);
                if close > b {
                    // The lines of the block, from its head.
                    let head = text[..open].rfind('\n').map_or(0, |i| i + 1);
                    let head = head + text[head..].len() - text[head..].trim_start_matches([' ', '\t']).len();
                    options.push((head.min(open), close + 1));
                }
            }
            at = open;
        }
        // Lines: without the indentation, then whole.
        let from = text[..a].rfind('\n').map_or(0, |i| i + 1);
        let to = text[b..].find('\n').map_or(text.len(), |i| b + i);
        let ink = from + text[from..to].len() - text[from..to].trim_start_matches([' ', '\t']).len();
        options.extend([(ink, to), (from, to), (0, text.len())]);
        let best = options.into_iter().filter(|(x, y)| *x <= a && *y >= b && (*x, *y) != (a, b)).min_by_key(|(x, y)| y - x);
        best.map_or(*s, |(x, y)| Selection::new(self.model.position_of(x), self.model.position_of(y)))
    }

    // ----- cursor history ------------------------------------------------------------------

    /// Remembers where the cursors were; called once per frame.
    pub fn track_cursors(&mut self) {
        if self.cursors.last().is_none_or(|(_, s)| *s != self.selections) {
            self.cursors.push((self.model.version, self.selections.clone()));
            if self.cursors.len() > 200 {
                self.cursors.remove(0);
            }
        }
    }

    /// Ctrl+U: the cursors as they were one movement ago.
    pub fn undo_cursor(&mut self) {
        self.track_cursors();
        self.cursors.pop();
        if let Some((_, s)) = self.cursors.last() {
            self.selections = s.iter().map(|s| Selection::new(self.model.clamp(s.anchor), self.model.clamp(s.head))).collect();
            // What is on screen is what the history ends with.
            let now = self.selections.clone();
            if let Some(l) = self.cursors.last_mut() {
                l.1 = now;
            }
        }
    }

    // ----- comments ------------------------------------------------------------------------

    /// Shift+Alt+A.
    pub fn toggle_block_comment(&mut self) {
        let Some((open, close)) = self.block_comment.clone() else { return self.toggle_line_comment() };
        let text = self.model.text();
        let before = self.selections.clone();
        let mut edits = Vec::new();
        // How each selection ends: its bytes in the old text, how much goes in before and inside.
        let mut spans: Vec<(usize, usize, isize)> = Vec::new();
        for s in &self.selections {
            let (a, b) = (self.model.offset_of(s.start()), self.model.offset_of(s.end()));
            let inside = &text[a..b];
            let trimmed = inside.trim();
            let around = text[..a].trim_end_matches(' ').ends_with(&open) && text[b..].trim_start_matches(' ').starts_with(&close);
            if trimmed.len() >= open.len() + close.len() && trimmed.starts_with(&open) && trimmed.ends_with(&close) {
                let from = a + inside.find(&open).unwrap_or(0);
                let to = from + trimmed.len();
                let lead = open.len() + usize::from(text[from + open.len()..to - close.len()].starts_with(' '));
                let core = &text[from + lead..to - close.len()];
                let tail = close.len() + usize::from(core.ends_with(' '));
                edits.push(Edit { start: from, end: from + lead, text: String::new() });
                edits.push(Edit { start: to - tail, end: to, text: String::new() });
                spans.push((a, b, -((lead + tail) as isize)));
            } else if around {
                let from = text[..a].trim_end_matches(' ').len() - open.len();
                let to = text.len() - text[b..].trim_start_matches(' ').len() + close.len();
                edits.push(Edit { start: from, end: a, text: String::new() });
                edits.push(Edit { start: b, end: to, text: String::new() });
                spans.push((a, b, 0));
            } else {
                edits.push(Edit { start: a, end: a, text: format!("{open} ") });
                edits.push(Edit { start: b, end: b, text: format!(" {close}") });
                spans.push((a, b, 0));
            }
        }
        let mut sorted: Vec<(usize, usize, usize)> = edits.iter().map(|e| (e.start, e.end, e.text.len())).collect();
        sorted.sort();
        self.model.apply(edits, before, EditKind::Other);
        let sels = spans
            .iter()
            .map(|&(a, b, inner)| {
                // Insertions at the edges stay outside of the selection, removals too.
                let shift = |at: usize, own: bool| -> isize {
                    sorted
                        .iter()
                        .filter(|(s, e, n)| if s == e { *s < at || (own && *s == at && *n > 0) } else { *e <= at && *s < at })
                        .map(|(s, e, n)| *n as isize - (e - s) as isize)
                        .sum()
                };
                let start = if a == b && sorted.iter().any(|e| e.0 == a && e.1 == a) {
                    a as isize + shift(a, false) + open.len() as isize + 1
                } else {
                    a as isize + shift(a, true)
                };
                let start = start.max(0) as usize;
                let end = if a == b { start } else { (start as isize + (b - a) as isize + inner).max(start as isize) as usize };
                Selection::new(self.model.position_of(start), self.model.position_of(end))
            })
            .collect();
        self.select_after(sels);
    }

    // ----- lines ---------------------------------------------------------------------------

    /// Ctrl+J in other systems: puts the next line at the end of this one.
    pub fn join_lines(&mut self) {
        let mut lines: Vec<usize> = Vec::new();
        for s in &self.selections {
            let (a, b) = (s.start().line, s.end().line);
            lines.extend(a..b.max(a + 1));
        }
        lines.sort_unstable();
        lines.dedup();
        lines.retain(|l| l + 1 < self.model.line_count());
        if lines.is_empty() {
            return;
        }
        let before = self.selections.clone();
        // Whether the line being put together has something in it already.
        let (mut last, mut some) = (usize::MAX, false);
        let edits: Vec<Edit> = lines
            .iter()
            .map(|&l| {
                let (this, next) = (self.model.line(l), self.model.line(l + 1));
                let kept = this.trim_end_matches([' ', '\t']).len();
                let ink = next.trim_start_matches([' ', '\t']);
                some = kept > 0 || (some && last == l.wrapping_sub(1));
                last = l;
                let glue = if !some || ink.is_empty() { "" } else { " " };
                let start = self.model.buffer.line_start(l) + kept;
                Edit { start, end: self.model.buffer.line_start(l + 1) + next.len() - ink.len(), text: glue.into() }
            })
            .collect();
        let starts = self.model.apply(edits, before, EditKind::Other);
        let sel = starts.last().map(|s| Selection::caret(self.model.position_of(*s)));
        self.select_after(sel.into_iter().collect());
    }

    /// Changes the selected lines as a list; with nothing selected, the whole text.
    pub fn map_lines(&mut self, f: impl Fn(Vec<String>) -> Vec<String>) {
        let all = self.selections.iter().all(|s| s.is_empty());
        let blocks: Vec<(usize, usize)> = if all {
            // The empty line at the end of the file is not a line of the list.
            let mut last = self.model.line_count() - 1;
            if last > 0 && self.model.line_len_chars(last) == 0 {
                last -= 1;
            }
            vec![(0, last)]
        } else {
            let mut v: Vec<(usize, usize)> = self
                .selections
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| (s.start().line, if s.end().col == 0 && s.end().line > s.start().line { s.end().line - 1 } else { s.end().line }))
                .collect();
            v.sort_unstable();
            v.dedup_by(|b, a| {
                let touch = b.0 <= a.1;
                a.1 = if touch { a.1.max(b.1) } else { a.1 };
                touch
            });
            v
        };
        let before = self.selections.clone();
        let mut edits = Vec::new();
        for &(a, b) in &blocks {
            let old: Vec<String> = (a..=b).map(|l| self.model.line(l)).collect();
            let new = f(old.clone());
            if new != old {
                edits.push(Edit { start: self.model.buffer.line_start(a), end: self.model.buffer.line_end(b), text: new.join("\n") });
            }
        }
        if edits.is_empty() {
            return;
        }
        let sizes: Vec<usize> = edits.iter().map(|e| e.text.len()).collect();
        let starts = self.model.apply(edits, before.clone(), EditKind::Other);
        let sels = if all {
            before.iter().map(|s| Selection::caret(self.model.clamp(s.head))).collect()
        } else {
            starts.iter().zip(sizes).map(|(s, n)| Selection::new(self.model.position_of(*s), self.model.position_of(s + n))).collect()
        };
        self.select_after(sels);
    }

    pub fn sort_lines(&mut self, down: bool) {
        self.map_lines(|mut l| {
            l.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
            if down {
                l.reverse();
            }
            l
        });
    }

    pub fn unique_lines(&mut self) {
        self.map_lines(|l| {
            let mut seen = std::collections::HashSet::new();
            l.into_iter().filter(|x| seen.insert(x.clone())).collect()
        });
    }

    /// Ctrl+Enter and Ctrl+Shift+Enter: an empty line below or above, with the indentation.
    pub fn insert_line(&mut self, above: bool) {
        let mut lines: Vec<usize> = self.selections.iter().map(|s| s.head.line).collect();
        lines.sort_unstable();
        lines.dedup();
        let before = self.selections.clone();
        let mut edits = Vec::new();
        let mut carets = Vec::new();
        for (i, &l) in lines.iter().enumerate() {
            let line = self.model.line(l);
            let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            carets.push(Selection::caret(Position::new(l + i + usize::from(!above), indent.chars().count())));
            let (at, text) =
                if above { (self.model.buffer.line_start(l), format!("{indent}\n")) } else { (self.model.buffer.line_end(l), format!("\n{indent}")) };
            edits.push(Edit { start: at, end: at, text });
        }
        self.model.apply(edits, before, EditKind::Other);
        self.select_after(carets);
    }

    /// Deletes from each cursor to an end of its line, or the selections.
    pub fn delete_to_line_end(&mut self, right: bool) {
        let mut ranges: Vec<(usize, usize)> = self
            .selections
            .iter()
            .map(|s| {
                let (a, b) = (self.model.offset_of(s.start()), self.model.offset_of(s.end()));
                let l = s.head.line;
                match (a == b, right) {
                    (false, _) => (a, b),
                    // At the end of a line, the line break goes.
                    (_, true) if self.model.buffer.line_end(l) == a => (a, (a + 1).min(self.model.buffer.len())),
                    (_, true) => (a, self.model.buffer.line_end(l)),
                    (_, false) => (self.model.buffer.line_start(l), a),
                }
            })
            .collect();
        ranges.sort_unstable();
        ranges.dedup_by(|b, a| b.0 < a.1 || b == a);
        if ranges.iter().all(|r| r.0 == r.1) {
            return;
        }
        let before = self.selections.clone();
        let edits = ranges.iter().map(|&(start, end)| Edit { start, end, text: String::new() }).collect();
        let starts = self.model.apply(edits, before, EditKind::Other);
        let sels = starts.iter().map(|s| Selection::caret(self.model.position_of(*s))).collect();
        self.select_after(sels);
    }

    // ----- characters ----------------------------------------------------------------------

    /// Changes the case of the selections, or of the words at the cursors.
    pub fn transform_case(&mut self, case: Case) {
        let mut items: Vec<(usize, usize, bool)> = Vec::new();
        for s in &self.selections {
            if !s.is_empty() {
                items.push((self.model.offset_of(s.start()), self.model.offset_of(s.end()), true));
                continue;
            }
            let l: Vec<char> = self.model.line(s.head.line).chars().collect();
            if let Some((a, b)) = crate::word::word_at(&l, s.head.col, &self.options.word_separators) {
                let at = |c| self.model.offset_of(Position::new(s.head.line, c));
                items.push((at(a), at(b), false));
            }
        }
        items.sort_unstable();
        items.dedup_by(|b, a| b.0 < a.1);
        let new: Vec<String> = items.iter().map(|i| change_case(&self.model.buffer.slice(i.0..i.1), case)).collect();
        if items.iter().zip(&new).all(|(i, n)| self.model.buffer.slice(i.0..i.1) == *n) {
            return;
        }
        let before = self.selections.clone();
        let edits = items.iter().zip(&new).map(|(i, n)| Edit { start: i.0, end: i.1, text: n.clone() }).collect();
        let starts = self.model.apply(edits, before, EditKind::Other);
        let sels = starts
            .iter()
            .zip(items.iter().zip(&new))
            .map(|(s, (i, n))| {
                let end = self.model.position_of(s + n.len());
                if i.2 {
                    Selection::new(self.model.position_of(*s), end)
                } else {
                    Selection::caret(end)
                }
            })
            .collect();
        self.select_after(sels);
    }

    /// Swaps the characters at the sides of each cursor.
    pub fn transpose(&mut self) {
        let before = self.selections.clone();
        let mut edits = Vec::new();
        let mut carets = Vec::new();
        for s in &self.selections {
            let l: Vec<char> = self.model.line(s.head.line).chars().collect();
            if !s.is_empty() || l.len() < 2 || s.head.col == 0 {
                carets.push(*s);
                continue;
            }
            let c = s.head.col.min(l.len() - 1);
            let at = |c| self.model.offset_of(Position::new(s.head.line, c));
            edits.push(Edit { start: at(c - 1), end: at(c + 1), text: [l[c], l[c - 1]].iter().collect() });
            carets.push(Selection::caret(Position::new(s.head.line, c + 1)));
        }
        edits.dedup_by(|b, a| b.start < a.end && a.start < b.end);
        if !edits.is_empty() {
            self.model.apply(edits, before, EditKind::Other);
            self.select_after(carets);
        }
    }
}

/// The closing bracket of the opening one at `open`.
fn close_of(text: &str, open: usize, c: char) -> Option<usize> {
    let close = BRACKETS.iter().find(|b| b.0 == c)?.1;
    let mut depth = 0usize;
    for (i, x) in text[open..].char_indices() {
        if i > REACH {
            return None;
        }
        if x == c {
            depth += 1;
        } else if x == close {
            depth -= 1;
            if depth == 0 {
                return Some(open + i);
            }
        }
    }
    None
}

/// The nearest bracket before `at` that is still open there: of the kind that `close` closes,
/// or of any kind.
fn open_of(text: &str, at: usize, close: Option<char>) -> Option<usize> {
    let mut depth = [0usize; 3];
    for (i, x) in text[..at].char_indices().rev() {
        if at - i > REACH {
            return None;
        }
        for (k, b) in BRACKETS.iter().enumerate() {
            if close.is_some_and(|c| c != b.1) {
                continue;
            }
            if x == b.1 {
                depth[k] += 1;
            } else if x == b.0 {
                if depth[k] == 0 {
                    return Some(i);
                }
                depth[k] -= 1;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TextModel;

    /// `|` is a cursor; `<` and `>` hold a selection.
    fn ed(marked: &str) -> EditorState {
        let (mut text, mut sels, mut open) = (String::new(), Vec::new(), 0);
        for c in marked.chars() {
            match c {
                '|' => sels.push((text.len(), text.len())),
                '<' => open = text.len(),
                '>' => sels.push((open, text.len())),
                c => text.push(c),
            }
        }
        let mut e = EditorState::new(TextModel::new(&text));
        e.selections = sels.iter().map(|(a, b)| Selection::new(e.model.position_of(*a), e.model.position_of(*b))).collect();
        e
    }

    fn show(e: &EditorState) -> String {
        let mut marks: Vec<(usize, u8, char)> = Vec::new();
        for s in &e.selections {
            let (a, b) = (e.model.offset_of(s.start()), e.model.offset_of(s.end()));
            if a == b {
                marks.push((a, 1, '|'));
            } else {
                marks.extend([(a, 2, '<'), (b, 0, '>')]);
            }
        }
        marks.sort_unstable();
        let mut t = e.model.text();
        for (at, _, c) in marks.into_iter().rev() {
            t.insert(at, c);
        }
        t
    }

    fn after(marked: &str, f: impl Fn(&mut EditorState)) -> String {
        let mut e = ed(marked);
        let text = e.model.text();
        f(&mut e);
        let out = show(&e);
        // One undo takes any of these back.
        if e.model.text() != text {
            e.undo();
            assert_eq!(e.model.text(), text);
        }
        out
    }

    #[test]
    fn occurrences() {
        assert_eq!(after("fo|o foobar foo\nfoo", |e| e.select_all_occurrences()), "<foo> foobar <foo>\n<foo>");
        assert_eq!(after("<fo>o foobar", |e| e.select_all_occurrences()), "<fo>o <fo>obar");
        let mut e = ed("<a> b a c a");
        e.add_next_occurrence();
        e.skip_occurrence();
        assert_eq!(show(&e), "<a> b a c <a>");
        assert_eq!(after("x<ab\ncd\ne>f", |e| e.cursors_at_line_ends()), "xab|\ncd|\ne|f");
        assert_eq!(after("|abcd\nab\nabcd", |e| e.select_column(Position::new(0, 1), Position::new(2, 3))), "a<bc>d\na<b>\na<bc>d");
    }

    #[test]
    fn brackets() {
        assert_eq!(after("f|(a[1], {})", |e| e.jump_to_bracket()), "f(a[1], {}|)");
        assert_eq!(after("f(a[1], {}|)", |e| e.jump_to_bracket()), "f|(a[1], {})");
        assert_eq!(after("f(a|a[1], {})", |e| e.jump_to_bracket()), "f(aa[1], {}|)");
        assert_eq!(after("f(a|a[1])", |e| e.select_to_bracket()), "f<(aa[1])>");
        assert_eq!(after("(|a", |e| e.jump_to_bracket()), "(|a", "never closed");
    }

    #[test]
    fn grow_and_shrink() {
        let mut e = ed("fn a() {\n    let x = f(\"o|la mundo\", 1);\n}\n");
        let mut seen = Vec::new();
        for _ in 0..12 {
            e.grow_selection();
            seen.push(e.model.text_in(e.primary().start(), e.primary().end()));
        }
        assert_eq!(seen[..5], ["ola", "ola mundo", "\"ola mundo\"", "\"ola mundo\", 1", "(\"ola mundo\", 1)"]);
        assert!(seen.contains(&"let x = f(\"ola mundo\", 1);".to_string()), "{seen:?}");
        assert!(seen.contains(&"{\n    let x = f(\"ola mundo\", 1);\n}".to_string()), "{seen:?}");
        assert_eq!(*seen.last().unwrap(), e.model.text());
        while !e.grown.is_empty() {
            e.shrink_selection();
        }
        assert_eq!(e.primary(), Selection::caret(Position::new(1, 16)));
        assert_eq!(after("é \"çã|o\"", |e| e.grow_selection()), "é \"<ção>\"");
    }

    #[test]
    fn block_comment() {
        assert_eq!(after("a <b c> d", |e| e.toggle_block_comment()), "a /* <b c> */ d");
        assert_eq!(after("a /* <b c> */ d", |e| e.toggle_block_comment()), "a <b c> d");
        assert_eq!(after("a </* b c */> d", |e| e.toggle_block_comment()), "a <b c> d");
        assert_eq!(after("<a> <b>", |e| e.toggle_block_comment()), "/* <a> */ /* <b> */");
        assert_eq!(after("a|b", |e| e.toggle_block_comment()), "a/* | */b");
    }

    #[test]
    fn lines() {
        assert_eq!(after("a|  \n  b\nc", |e| e.join_lines()), "a| b\nc");
        assert_eq!(after("<a\n\nb>\nc", |e| e.join_lines()), "a| b\nc");
        assert_eq!(after("c\n<b\na\n>d", |e| e.sort_lines(false)), "c\n<a\nb>\nd");
        assert_eq!(after("|b\nC\na\n", |e| e.sort_lines(true)), "|C\nb\na\n");
        assert_eq!(after("|b\na\nb\n", |e| e.unique_lines()), "|b\na\n");
        assert_eq!(after("  a|b\nc", |e| e.insert_line(false)), "  ab\n  |\nc");
        assert_eq!(after("  a|b\n|c", |e| e.insert_line(true)), "  |\n  ab\n|\nc");
        assert_eq!(after("ab|cd\nx|", |e| e.delete_to_line_end(true)), "ab|\nx|");
        assert_eq!(after("ab|\nx", |e| e.delete_to_line_end(true)), "ab|x");
        assert_eq!(after("ab|cd", |e| e.delete_to_line_end(false)), "|cd");
    }

    #[test]
    fn letters() {
        assert_eq!(after("<ação> b", |e| e.transform_case(Case::Upper)), "<AÇÃO> b");
        assert_eq!(after("ola mu|ndo", |e| e.transform_case(Case::Title)), "ola Mundo|");
        for (from, case, to) in [
            ("fooBar HTTPServer", Case::Snake, "foo_bar_http_server"),
            ("foo_bar baz", Case::Camel, "fooBarBaz"),
            ("FooBar", Case::Kebab, "foo-bar"),
            ("  _foo bar;\nBaz", Case::Snake, "  _foo_bar;\nbaz"),
        ] {
            assert_eq!(change_case(from, case), to);
        }
        assert_eq!(after("ab|c", |e| e.transpose()), "acb|");
        assert_eq!(after("abc|", |e| e.transpose()), "acb|");
        assert_eq!(after("|abc", |e| e.transpose()), "|abc");
    }

    #[test]
    fn cursors_go_back() {
        let mut e = ed("ab|c def");
        e.track_cursors();
        e.set_cursor(Position::new(0, 5), false);
        e.track_cursors();
        e.select_all();
        e.undo_cursor();
        assert_eq!(show(&e), "abc d|ef");
        e.undo_cursor();
        assert_eq!(show(&e), "ab|c def");
        e.undo_cursor();
        assert_eq!(show(&e), "ab|c def");
    }
}
