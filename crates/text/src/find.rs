//! Find in a model (VS Code `findModel.ts` / `textModelSearch.ts`): literal or regex,
//! match case, whole word. Matches are byte ranges of the model text.

use regex::{Regex, RegexBuilder};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub query: String,
    pub regex: bool,
    pub match_case: bool,
    pub whole_word: bool,
}

pub fn build_regex(o: &FindOptions) -> Option<Regex> {
    if o.query.is_empty() {
        return None;
    }
    let mut pat = if o.regex { o.query.clone() } else { regex::escape(&o.query) };
    if o.whole_word {
        pat = format!(r"\b(?:{pat})\b");
    }
    RegexBuilder::new(&pat).case_insensitive(!o.match_case).multi_line(true).build().ok()
}

/// All matches, capped at `limit` (VS Code caps find decorations at 19999 in the widget).
pub fn find_all(text: &str, o: &FindOptions, limit: usize) -> Vec<(usize, usize)> {
    let Some(re) = build_regex(o) else { return Vec::new() };
    re.find_iter(text).filter(|m| m.end() > m.start()).take(limit).map(|m| (m.start(), m.end())).collect()
}

/// Replacement text for one match (regex mode expands `$1`).
pub fn replacement_for(text: &str, range: (usize, usize), o: &FindOptions, replace: &str) -> String {
    if !o.regex {
        return replace.to_string();
    }
    match build_regex(o) {
        Some(re) => re.replace(&text[range.0..range.1], replace).into_owned(),
        None => replace.to_string(),
    }
}

/// `new` with the capitals of `old`: ALL, none, or only the First.
pub fn with_case_of(old: &str, new: &str) -> String {
    let letters = || old.chars().filter(|c| c.is_alphabetic());
    let first = |f: &dyn Fn(char) -> String| {
        let mut c = new.chars();
        c.next().map(|x| f(x) + c.as_str()).unwrap_or_default()
    };
    if letters().count() > 1 && letters().all(char::is_uppercase) {
        new.to_uppercase()
    } else if letters().count() > 0 && letters().all(char::is_lowercase) {
        new.to_lowercase()
    } else {
        match old.chars().next() {
            Some(c) if c.is_uppercase() => first(&|x| x.to_uppercase().collect()),
            Some(c) if c.is_lowercase() => first(&|x| x.to_lowercase().collect()),
            _ => new.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capitals_of_the_replaced_text() {
        for (old, want) in [("FOO", "BARRA"), ("foo", "barra"), ("Foo", "Barra"), ("fooBar", "barra"), ("12", "barra")] {
            assert_eq!(with_case_of(old, "barra"), want, "{old}");
        }
    }
    #[test]
    fn whole_word_case() {
        let o = FindOptions { query: "Foo".into(), whole_word: true, ..Default::default() };
        assert_eq!(find_all("foo food FOO", &o, 100), vec![(0, 3), (9, 12)]);
        let o2 = FindOptions { query: r"(\w+)@".into(), regex: true, ..Default::default() };
        assert_eq!(replacement_for("ab@", (0, 3), &o2, "<$1>"), "<ab>");
    }
}
