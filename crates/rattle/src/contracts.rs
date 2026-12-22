//! Reads what a crate promises, straight from its sources: each function's signature, attributes and
//! contract clauses, and the invariants of its types. It needs no compiler, so it works anywhere, and
//! it proves nothing.

use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    /// 1-based.
    pub line: usize,
    pub public: bool,
    pub attributes: Vec<String>,
    /// From `fn` to the first clause, on one line.
    pub signature: String,
    /// (`requires`, `ensures sum`, …; the text in its braces).
    pub clauses: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Invariant {
    pub name: String,
    pub line: usize,
    pub claim: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contracts {
    /// `#![total]`, `#![dialect(Rust)]`, …
    pub crate_attributes: Vec<String>,
    pub functions: Vec<Function>,
    pub invariants: Vec<Invariant>,
}

const CLAUSES: &[&str] = &["requires", "ensures", "requires*", "ensures*", "always", "total_if", "panics_only_if", "canceled", "spec", "limited_to"];

#[derive(Clone, Debug, PartialEq)]
struct Token {
    text: String,
    /// Byte range in the source.
    from: usize,
    to: usize,
}

/// Words, and single characters for the rest. Comments are dropped; strings and chars are one token.
fn tokens(src: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut it = src.char_indices().peekable();
    let rest_starts = |i: usize, s: &str| src[i..].starts_with(s);
    while let Some((i, c)) = it.next() {
        let mut skip_to = |end: usize| while it.next_if(|(j, _)| *j < end).is_some() {};
        if c.is_whitespace() {
            continue;
        }
        if rest_starts(i, "//") {
            skip_to(src[i..].find('\n').map_or(src.len(), |n| i + n));
            continue;
        }
        if rest_starts(i, "/*") {
            skip_to(src[i..].find("*/").map_or(src.len(), |n| i + n + 2));
            continue;
        }
        let end = if c == '"' {
            let mut escaped = false;
            src[i + 1..]
                .char_indices()
                .find(|(_, c)| {
                    if escaped {
                        escaped = false;
                        false
                    } else {
                        escaped = *c == '\\';
                        *c == '"'
                    }
                })
                .map_or(src.len(), |(n, _)| i + n + 2)
        } else if c == '\'' {
            // A char literal; otherwise a lifetime or a label.
            let mut chars = src[i + 1..].char_indices();
            match (chars.next(), chars.next()) {
                (Some((_, '\\')), _) => src.get(i + 3..).and_then(|s| s.find('\'')).map_or(src.len(), |n| i + 3 + n + 1),
                (Some(_), Some((n, '\''))) => i + 1 + n + 1,
                _ => i + 1,
            }
        } else if c.is_alphanumeric() || c == '_' {
            src[i..].find(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(src.len(), |n| i + n)
        } else {
            i + c.len_utf8()
        };
        skip_to(end);
        out.push(Token { text: src[i..end].to_string(), from: i, to: end });
    }
    out
}

/// The index of the token that closes the bracket at `open`.
fn closing(t: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, k) in t.iter().enumerate().skip(open) {
        match k.text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn read(src: &str) -> Contracts {
    let t = tokens(src);
    let is = |i: usize, s: &str| t.get(i).is_some_and(|k: &Token| k.text == s);
    let line_of = |at: usize| src[..at].matches('\n').count() + 1;
    let mut out = Contracts::default();
    let mut attributes: Vec<String> = Vec::new();
    let mut public = false;
    let mut i = 0;
    while i < t.len() {
        if is(i, "#") {
            let inner = is(i + 1, "!");
            let open = i + 1 + inner as usize;
            if let Some(end) = is(open, "[").then(|| closing(&t, open)).flatten() {
                let text = one_line(&src[t[i].from..t[end].to]);
                if inner { &mut out.crate_attributes } else { &mut attributes }.push(text);
                i = end + 1;
                continue;
            }
        }
        match t[i].text.as_str() {
            "pub" => public = true,
            // `fn` in a type, as in `fn(u8)`, has no name.
            "fn" if t.get(i + 1).is_some_and(|k| k.text.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')) => {
                let (f, next) = function(src, &t, i, line_of(t[i].from), std::mem::take(&mut public), std::mem::take(&mut attributes));
                out.functions.push(f);
                i = next;
                continue;
            }
            "ghost" if is(i + 2, ":") && is(i + 3, "{") => {
                if let Some(end) = closing(&t, i + 3) {
                    out.invariants.push(Invariant { name: t[i + 1].text.clone(), line: line_of(t[i].from), claim: one_line(&src[t[i + 3].to..t[end].from]) });
                    i = end + 1;
                    continue;
                }
            }
            ";" | "{" | "}" => {
                public = false;
                attributes.clear();
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Reads the function whose `fn` is at `at`; returns it and where its body starts.
fn function(src: &str, t: &[Token], at: usize, line: usize, public: bool, attributes: Vec<String>) -> (Function, usize) {
    let mut clauses = Vec::new();
    let mut signature_end = None;
    let mut i = at + 2;
    while i < t.len() {
        match t[i].text.as_str() {
            "(" | "[" => i = closing(t, i).unwrap_or(t.len()),
            ";" => break,
            "{" => {
                // `KEYWORD {`, `KEYWORD NAME {` or `KEYWORD* {`; any other brace opens the body.
                let head = (1..=2).find_map(|n| {
                    let from = i.checked_sub(n).filter(|k| *k > at + 1)?;
                    let words = one_line(&src[t[from].from..t[i - 1].to]).replace(" *", "*");
                    CLAUSES.contains(&words.split(' ').next()?).then_some((from, words))
                });
                let Some((from, words)) = head else { break };
                let Some(end) = closing(t, i) else { break };
                signature_end.get_or_insert(t[from].from);
                clauses.push((words, one_line(&src[t[i].to..t[end].from])));
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    let end = signature_end.unwrap_or_else(|| t.get(i).map_or(src.len(), |k| k.from));
    let signature = one_line(&src[t[at].from..end]);
    (Function { name: t[at + 1].text.clone(), line, public, attributes, signature, clauses }, i)
}

/// The holes that an AnTT file still has: `?`, `?name` and `{! … !}`, as (line, text).
pub fn holes(antt: &str) -> Vec<(usize, String)> {
    let re = regex::Regex::new(r"(?:^|[\s(\[{,;=])(\?[A-Za-z0-9_-]*|\{!.*?!\})(?:$|[\s)\]},;])").unwrap();
    let mut comment = 0usize;
    let mut out = Vec::new();
    for (n, line) in antt.lines().enumerate() {
        let was_in = comment > 0;
        comment = (comment + line.matches("{-").count()).saturating_sub(line.matches("-}").count());
        if was_in || comment > 0 || line.trim_start().starts_with("{-") {
            continue;
        }
        let code = line.split(" -- ").next().unwrap_or("");
        if !code.trim_start().starts_with("--") {
            out.extend(re.captures_iter(code).map(|c| (n + 1, c[1].to_string())));
        }
    }
    out
}

/// The `.rt` files under a crate's `src/`, or the file itself.
pub fn sources(path: &Path) -> Vec<std::path::PathBuf> {
    files(path, "rt")
}

/// The files with an extension under a path, in a stable order.
pub fn files(path: &Path, extension: &str) -> Vec<std::path::PathBuf> {
    walkdir::WalkDir::new(path)
        .sort_by_file_name()
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == extension))
        .map(|e| e.into_path())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_signatures_clauses_and_invariants() {
        let src = r#"#![total]
ghost { from Rattle.contador.specs use teto };
// fn comentada() ensures { ⊤ } {}
#[derive(Drop)]
pub struct Contador { valor: u8, ghost dentro: { valor ≤ teto }, }
impl Contador {
    #[total]
    pub fn avancar(&mut self, f: fn(u8) -> u8)
        requires { self.old.valor < 10 }
        ensures sum { self.new ≡ { a = 1 } }
        always io { ⊤ }
    { if self.valor < 10 { let s = "}{"; let c = '{'; self.valor += 1; } }
}
trait T { fn sem_corpo(&self) -> [u8; 4]; }
fn main() -> u8 { 0 }
pub unsafe fn cru(p: *const u8) requires* { specs.at p } {}
"#;
        let c = read(src);
        assert_eq!(c.crate_attributes, ["#![total]"]);
        assert_eq!(c.invariants, [Invariant { name: "dentro".into(), line: 5, claim: "valor ≤ teto".into() }]);
        let names: Vec<_> = c.functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["avancar", "sem_corpo", "main", "cru"]);
        let f = &c.functions[0];
        assert_eq!((f.line, f.public, f.attributes.as_slice()), (8, true, ["#[total]".to_string()].as_slice()));
        assert_eq!(f.signature, "fn avancar(&mut self, f: fn(u8) -> u8)");
        assert_eq!(f.clauses[1], ("ensures sum".into(), "self.new ≡ { a = 1 }".into()));
        assert_eq!(f.clauses[2].0, "always io");
        assert_eq!(c.functions[1].signature, "fn sem_corpo(&self) -> [u8; 4]");
        assert!(!c.functions[2].public && c.functions[2].clauses.is_empty());
        assert_eq!(c.functions[3].clauses[0].0, "requires*");
    }

    #[test]
    fn unfinished_text_does_not_break_it() {
        for src in ["fn", "fn f(", "fn f() ensures {", "#[", "'", "\"", "/*", "ghost a: {", "fn f() -> u8 ensures { \"", "'\\", "}}}"] {
            read(src);
        }
    }

    #[test]
    fn finds_holes_outside_comments() {
        let src = "-- write ?here\nf = ?\ng x = rw p ?rest -- ?not\n{- ?no\n?no -}\nh = {! e !}\nok = get_elem? xs i\n";
        assert_eq!(holes(src), [(2, "?".to_string()), (3, "?rest".to_string()), (6, "{! e !}".to_string())]);
    }
}
