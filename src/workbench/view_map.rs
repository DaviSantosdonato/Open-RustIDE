//! Which part of the file each row on screen shows. Without folds and word wrap a row is a
//! line and nothing is stored; otherwise every row says its line and the display columns it
//! covers (VS Code's `viewModel` with `modelLineProjection` and `hiddenAreas`).

use rustide_text::TextModel;
use std::collections::BTreeMap;

/// Where a line wraps (display columns) and how far its next rows are indented.
pub type Breaks = (Vec<usize>, usize);

/// One row on screen: display columns `start..end` of `line`, drawn `indent` columns in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub indent: usize,
}

impl Row {
    fn whole(line: usize) -> Row {
        Row { line, start: 0, end: usize::MAX, indent: 0 }
    }

    /// The first row of its line: the one with the line number.
    pub fn is_first(&self) -> bool {
        self.start == 0
    }

    pub fn is_last(&self) -> bool {
        self.end == usize::MAX
    }
}

#[derive(Clone, Debug, Default)]
pub struct ViewMap {
    lines: usize,
    /// Empty when every row is a whole line.
    rows: Vec<Row>,
    /// First row of each line; a hidden line points at the row of the fold that hides it.
    first: Vec<usize>,
    hidden: Vec<bool>,
}

impl ViewMap {
    pub fn identity(lines: usize) -> ViewMap {
        ViewMap { lines, ..Default::default() }
    }

    /// `hidden` lists the folded ranges (first and last hidden line); `breaks` tells how a line
    /// wraps, when word wrap is on.
    pub fn build(lines: usize, hidden: &[(usize, usize)], breaks: Option<&dyn Fn(usize) -> Breaks>) -> ViewMap {
        if hidden.is_empty() && breaks.is_none() {
            return ViewMap::identity(lines);
        }
        let mut off = vec![false; lines];
        for &(a, b) in hidden {
            for h in off.iter_mut().take(b + 1).skip(a) {
                *h = true;
            }
        }
        let mut rows: Vec<Row> = Vec::with_capacity(lines);
        let mut first = Vec::with_capacity(lines);
        for (line, &off) in off.iter().enumerate() {
            if off {
                first.push(rows.len().saturating_sub(1));
                continue;
            }
            first.push(rows.len());
            let (cuts, indent) = breaks.map(|f| f(line)).unwrap_or_default();
            let mut start = 0;
            for c in cuts {
                rows.push(Row { line, start, end: c, indent: if start == 0 { 0 } else { indent } });
                start = c;
            }
            rows.push(Row { line, start, end: usize::MAX, indent: if start == 0 { 0 } else { indent } });
        }
        ViewMap { lines, rows, first, hidden: off }
    }

    pub fn is_identity(&self) -> bool {
        self.rows.is_empty()
    }

    /// How many rows the file takes.
    pub fn count(&self) -> usize {
        if self.rows.is_empty() {
            self.lines
        } else {
            self.rows.len()
        }
    }

    pub fn row(&self, i: usize) -> Row {
        if self.rows.is_empty() {
            Row::whole(i.min(self.lines.saturating_sub(1)))
        } else {
            self.rows[i.min(self.rows.len() - 1)]
        }
    }

    /// First row of a line (the end of the view for a line past the end of the file).
    pub fn first_row(&self, line: usize) -> usize {
        if self.rows.is_empty() {
            line
        } else {
            self.first.get(line).copied().unwrap_or(self.rows.len())
        }
    }

    /// The row showing display column `vcol` of `line`.
    pub fn row_of(&self, line: usize, vcol: usize) -> usize {
        let mut r = self.first_row(line);
        while r + 1 < self.rows.len() && self.rows[r].line == line && vcol >= self.rows[r].end {
            r += 1;
        }
        r
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.hidden.get(line).copied().unwrap_or(false)
    }
}

/// Where to cut a line so each row fits `width` columns: after a space or a separator when the
/// row has one, else in the middle of the word. Rows after the first keep the line's own
/// indentation, so wrapped code still reads as one block.
pub fn wrap_line(chars: &[char], width: usize) -> Breaks {
    let width = width.max(8);
    if chars.len() <= width {
        return (Vec::new(), 0);
    }
    let lead = chars.iter().take_while(|c| **c == ' ').count();
    let indent = if lead * 2 <= width { lead } else { 0 };
    let mut cuts = Vec::new();
    let mut start = 0;
    let mut room = width;
    while chars.len() - start > room {
        let limit = start + room;
        // One space may hang past the edge, instead of starting the next row out of line.
        if chars[limit] == ' ' {
            if limit + 1 == chars.len() {
                break;
            }
            cuts.push(limit + 1);
            start = limit + 1;
            room = width - indent;
            continue;
        }
        // Never cut inside the leading indentation: that row would look empty.
        let floor = if start == 0 { indent + 1 } else { start + 1 };
        let cut = (floor..=limit)
            .rev()
            .find(|&i| {
                let before = chars[i - 1];
                before.is_whitespace() || (matches!(before, ',' | ';' | '.' | '/' | '\\' | '-' | ')' | ']' | '}' | '|' | '&') && chars[i] != before)
            })
            .unwrap_or(limit);
        cuts.push(cut);
        start = cut;
        room = width - indent;
    }
    (cuts, indent)
}

/// Leading whitespace in columns, or None for a blank line.
pub fn leading_cols(line: &str, tab: usize) -> Option<usize> {
    let tab = tab.max(1);
    let mut col = 0;
    for c in line.chars() {
        match c {
            ' ' => col += 1,
            '\t' => col += tab - col % tab,
            '\r' | '\n' => {}
            _ => return Some(col),
        }
    }
    None
}

/// Whether the lines under `line` are indented deeper than it.
pub fn can_fold(model: &TextModel, line: usize, tab: usize) -> bool {
    let Some(level) = leading_cols(&model.line(line), tab) else { return false };
    (line + 1..model.line_count().min(line + 200)).find_map(|l| leading_cols(&model.line(l), tab)).is_some_and(|n| n > level)
}

/// The last line folded away with `line` as the header. Blank lines at the end stay visible.
pub fn fold_end(model: &TextModel, line: usize, tab: usize) -> Option<usize> {
    let level = leading_cols(&model.line(line), tab)?;
    let mut end = None;
    for l in line + 1..model.line_count() {
        match leading_cols(&model.line(l), tab) {
            Some(n) if n <= level => break,
            Some(_) => end = Some(l),
            None => {}
        }
    }
    end
}

/// Every line that can be folded, for "fold all".
pub fn all_folds(model: &TextModel, tab: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut prev: Option<(usize, usize)> = None;
    for l in 0..model.line_count() {
        let Some(n) = leading_cols(&model.line(l), tab) else { continue };
        if let Some((p, level)) = prev {
            if n > level {
                out.push(p);
            }
        }
        prev = Some((l, n));
    }
    out
}

/// Follows folded headers through an edit that began near `from` and changed the number of lines
/// by `delta`: headers below it move along; one whose text is gone opens.
pub fn shift_folds(folds: &BTreeMap<usize, String>, model: &TextModel, from: usize, delta: isize) -> BTreeMap<usize, String> {
    let mut out = BTreeMap::new();
    let count = model.line_count();
    for (&line, text) in folds {
        if delta == 0 {
            if line < count {
                out.insert(line, model.line(line));
            }
            continue;
        }
        let moved = line as isize + delta;
        let order = if line >= from { [moved, line as isize] } else { [line as isize, moved] };
        if let Some(at) = order.into_iter().find(|&l| l >= 0 && (l as usize) < count && model.line(l as usize) == *text) {
            out.insert(at as usize, text.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "fn a() {\n    if x {\n        y();\n    }\n\n    z();\n}\nfn b() {\n    w();\n}\n";

    #[test]
    fn rows_are_lines_without_folds_or_wrap() {
        let v = ViewMap::build(5, &[], None);
        assert!(v.is_identity());
        assert_eq!((v.count(), v.row(3), v.row_of(3, 80)), (5, Row::whole(3), 3));
    }

    #[test]
    fn a_fold_hides_the_block_and_keeps_the_closing_brace() {
        let m = TextModel::new(CODE);
        assert_eq!(fold_end(&m, 0, 4), Some(5));
        assert_eq!(fold_end(&m, 1, 4), Some(2));
        assert!(can_fold(&m, 0, 4) && !can_fold(&m, 2, 4) && !can_fold(&m, 4, 4));
        assert_eq!(all_folds(&m, 4), vec![0, 1, 7]);
        let v = ViewMap::build(m.line_count(), &[(1, 5)], None);
        assert_eq!(v.count(), m.line_count() - 5);
        assert_eq!((v.row(0).line, v.row(1).line, v.row(2).line), (0, 6, 7));
        assert!(v.is_hidden(3) && !v.is_hidden(6));
        assert_eq!((v.first_row(3), v.first_row(6)), (0, 1));
    }

    #[test]
    fn long_lines_wrap_at_words_and_keep_the_indentation() {
        let chars: Vec<char> = "    let total = alpha + beta + gamma;".chars().collect();
        let (cuts, indent) = wrap_line(&chars, 20);
        assert_eq!(indent, 4);
        let mut start = 0;
        for &c in cuts.iter().chain([&chars.len()]) {
            assert!(c > start && c - start <= 20, "row {start}..{c} does not fit");
            start = c;
        }
        assert!(cuts.iter().all(|&c| chars[c - 1] == ' '), "cut inside a word: {cuts:?}");
        // One long word has to be cut somewhere.
        assert_eq!(wrap_line(&['x'; 25], 10).0, vec![10, 20]);
        assert_eq!(wrap_line(&['x'; 10], 10).0, Vec::<usize>::new());
        // More indentation than fits still ends.
        assert!(!wrap_line(&[[' '; 40].as_slice(), &['x'; 10]].concat(), 12).0.is_empty());
    }

    #[test]
    fn a_wrapped_line_takes_several_rows() {
        let breaks = |l: usize| if l == 1 { (vec![10, 20], 2) } else { (Vec::new(), 0) };
        let v = ViewMap::build(3, &[], Some(&breaks));
        assert_eq!(v.count(), 5);
        assert_eq!(v.row(2), Row { line: 1, start: 10, end: 20, indent: 2 });
        assert_eq!((v.row_of(1, 9), v.row_of(1, 10), v.row_of(1, 99), v.first_row(2)), (1, 2, 3, 4));
        assert!(v.row(1).is_first() && !v.row(1).is_last() && v.row(3).is_last());
    }

    #[test]
    fn folds_follow_their_header_through_edits() {
        let folds = BTreeMap::from([(0, "fn a() {".to_string()), (7, "fn b() {".to_string())]);
        // Two lines inserted inside a().
        let m = TextModel::new(&CODE.replace("    z();\n", "    z();\n    1;\n    2;\n"));
        assert_eq!(shift_folds(&folds, &m, 5, 2).into_keys().collect::<Vec<_>>(), vec![0, 9]);
        // b() removed.
        let m = TextModel::new("fn a() {\n    x\n}\n");
        assert_eq!(shift_folds(&folds, &m, 0, -7).into_keys().collect::<Vec<_>>(), vec![0]);
    }
}
