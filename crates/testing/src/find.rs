//! Finds tests by reading the source, so the list shows up without compiling or running anything.

use crate::{Kind, Test};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A test as written in one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// The groups around it (modules, classes, `describe`) and its own name.
    pub path: Vec<String>,
    pub line: usize,
    pub skip: bool,
    /// Only pytest runs it: a function, or a class that isn't a `TestCase`.
    pub pytest: bool,
}

/// Whether the file's name says it may hold tests.
pub fn may_have_tests(file: &Path) -> bool {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "rs" => true,
        "py" => name.starts_with("test_") || name.ends_with("_test.py") || name == "tests.py",
        "go" => name.ends_with("_test.go"),
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => {
            let stem = name.rsplit_once('.').map_or("", |s| s.0);
            let folder = file.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy();
            stem.ends_with(".test")
                || stem.ends_with(".spec")
                || stem.ends_with("-test")
                || stem.ends_with("_test")
                || folder == "__tests__"
                || folder == "test"
        }
        _ => false,
    }
}

/// Source with comments and texts replaced by spaces (line breaks stay), and the texts taken out,
/// by where they start.
struct Clean {
    code: Vec<char>,
    texts: Vec<(usize, String)>,
}

fn clean(text: &str, js: bool) -> Clean {
    let c: Vec<char> = text.chars().collect();
    let mut code = c.clone();
    let mut texts = Vec::new();
    let blank = |code: &mut Vec<char>, a: usize, b: usize| {
        for x in &mut code[a..b.min(c.len())] {
            if *x != '\n' {
                *x = ' ';
            }
        }
    };
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    let (mut i, mut last) = (0, '\0');
    while i < c.len() {
        let start = i;
        match (c[i], at(i + 1)) {
            ('/', '/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                blank(&mut code, start, i);
            }
            ('/', '*') => {
                let mut depth = 1;
                i += 2;
                while i < c.len() && depth > 0 {
                    if c[i] == '*' && at(i + 1) == '/' {
                        depth -= 1;
                        i += 2;
                    } else if !js && c[i] == '/' && at(i + 1) == '*' {
                        depth += 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                blank(&mut code, start, i);
            }
            // r"..." and r#"..."#
            ('r', '"' | '#') if !js && (start == 0 || !word(c[start - 1]) || c[start - 1] == 'b') => {
                let hashes = c[i + 1..].iter().take_while(|x| **x == '#').count();
                if at(i + 1 + hashes) != '"' {
                    i += 1;
                    last = 'r';
                    continue;
                }
                i += 2 + hashes;
                while i < c.len() && !(c[i] == '"' && c[i + 1..].iter().take_while(|x| **x == '#').count() >= hashes) {
                    i += 1;
                }
                i += 1 + hashes;
                blank(&mut code, start, i);
                last = '"';
            }
            // A lifetime, not a character.
            ('\'', n) if !js && n != '\\' && at(i + 2) != '\'' => i += 1,
            (q @ ('"' | '\'' | '`'), _) if q != '`' || js => {
                i += 1;
                let mut s = String::new();
                while i < c.len() && c[i] != q {
                    if c[i] == '\\' {
                        i += 1;
                    }
                    if js && q != '`' && at(i) == '\n' {
                        break;
                    }
                    s.push(at(i));
                    i += 1;
                }
                i += 1;
                texts.push((start, s));
                blank(&mut code, start, i);
                last = '"';
            }
            // A regular expression: a slash where a value is expected.
            ('/', _) if js && "(,=:[!&|?{};\0>".contains(last) => {
                i += 1;
                let mut set = false;
                while i < c.len() && c[i] != '\n' && (set || c[i] != '/') {
                    match c[i] {
                        '\\' => i += 1,
                        '[' => set = true,
                        ']' => set = false,
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
                blank(&mut code, start, i);
                last = '"';
            }
            (ch, _) => {
                if !ch.is_whitespace() {
                    last = ch;
                }
                i += 1;
            }
        }
    }
    Clean { code, texts }
}

fn ident(code: &[char], mut i: usize) -> (String, usize) {
    let mut s = String::new();
    while let Some(ch) = code.get(i).filter(|c| c.is_alphanumeric() || **c == '_' || **c == '$') {
        s.push(*ch);
        i += 1;
    }
    (s, i)
}

fn spaces(code: &[char], mut i: usize) -> usize {
    while code.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    i
}

pub fn rust(text: &str) -> Vec<Found> {
    let code = clean(text, false).code;
    let mut out = Vec::new();
    // Modules around, by the depth of braces where each began.
    let mut mods: Vec<(usize, String)> = Vec::new();
    let (mut depth, mut line, mut i) = (0usize, 0usize, 0usize);
    let (mut test, mut skip) = (false, false);
    while i < code.len() {
        match code[i] {
            '\n' => {
                line += 1;
                i += 1;
            }
            '{' => {
                depth += 1;
                i += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if mods.last().is_some_and(|m| m.0 == depth) {
                    mods.pop();
                }
                i += 1;
            }
            ';' => {
                (test, skip) = (false, false);
                i += 1;
            }
            '#' if code.get(spaces(&code, i + 1)) == Some(&'[') => {
                let from = spaces(&code, i + 1);
                let (mut open, mut k) = (0, from);
                while k < code.len() {
                    match code[k] {
                        '[' => open += 1,
                        ']' => open -= 1,
                        '\n' => line += 1,
                        _ => {}
                    }
                    k += 1;
                    if open == 0 {
                        break;
                    }
                }
                let inner: String = code[from + 1..(k.max(from + 2) - 1).min(code.len())].iter().collect();
                let path = inner.split(['(', '=']).next().unwrap_or("").trim().to_string();
                let name = path.rsplit("::").next().unwrap_or("").trim();
                test |= matches!(name, "test" | "rstest" | "test_case" | "quickcheck" | "test_log");
                skip |= name == "ignore";
                i = k;
            }
            ch if ch.is_alphabetic() || ch == '_' => {
                let (w, k) = ident(&code, i);
                i = k;
                if w == "mod" || w == "fn" {
                    let (name, k) = ident(&code, spaces(&code, i));
                    // `$name` belongs to a macro.
                    if name.is_empty() || name.contains('$') {
                        (test, skip) = (false, false);
                        continue;
                    }
                    if w == "mod" {
                        let b = spaces(&code, k);
                        if code.get(b) == Some(&'{') {
                            line += code[i..b].iter().filter(|c| **c == '\n').count();
                            mods.push((depth, name));
                            depth += 1;
                            i = b + 1;
                        }
                    } else if test {
                        let path = mods.iter().map(|m| m.1.clone()).chain([name]).collect();
                        out.push(Found { path, line, skip, pytest: false });
                    }
                    (test, skip) = (false, false);
                }
            }
            _ => i += 1,
        }
    }
    out
}

pub fn js(text: &str) -> Vec<Found> {
    let Clean { code, texts } = clean(text, true);
    let mut out = Vec::new();
    let mut groups: Vec<(usize, String, bool)> = Vec::new();
    let (mut depth, mut line, mut i, mut last) = (0usize, 0usize, 0usize, '\0');
    while i < code.len() {
        let ch = code[i];
        match ch {
            '\n' => line += 1,
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if groups.last().is_some_and(|g| g.0 == depth) {
                    groups.pop();
                }
            }
            _ if (ch.is_alphabetic() || ch == '_' || ch == '$') && last != '.' => {
                let (w, mut k) = ident(&code, i);
                let group = matches!(w.as_str(), "describe" | "suite" | "context");
                if group || matches!(w.as_str(), "it" | "test") {
                    let mut skip = false;
                    // `.skip`, `.only`, `.each([...])`
                    loop {
                        if code.get(k) == Some(&'.') {
                            let (m, n) = ident(&code, k + 1);
                            skip |= m == "skip" || m == "todo";
                            k = n;
                            if m == "each" || m == "for" || m == "runIf" || m == "skipIf" {
                                k = spaces(&code, k);
                                if code.get(k) == Some(&'(') {
                                    let mut open = 0;
                                    while k < code.len() {
                                        match code[k] {
                                            '(' => open += 1,
                                            ')' => open -= 1,
                                            _ => {}
                                        }
                                        k += 1;
                                        if open == 0 {
                                            break;
                                        }
                                    }
                                }
                                k = spaces(&code, k);
                            }
                            continue;
                        }
                        break;
                    }
                    let open = spaces(&code, k);
                    if code.get(open) == Some(&'(') {
                        let first = spaces_or_text(&code, open + 1, &texts);
                        if let Some(name) = first {
                            skip |= groups.iter().any(|g| g.2);
                            if group {
                                groups.push((depth, name, skip));
                            } else {
                                let path = groups.iter().map(|g| g.1.clone()).chain([name]).collect();
                                out.push(Found { path, line, skip, pytest: false });
                            }
                        }
                        line += code[i..open].iter().filter(|c| **c == '\n').count();
                        i = open;
                        last = w.chars().last().unwrap_or('\0');
                        continue;
                    }
                }
                let (_, k) = ident(&code, i);
                last = code[k - 1];
                i = k;
                continue;
            }
            _ => {}
        }
        if !ch.is_whitespace() {
            last = ch;
        }
        i += 1;
    }
    out
}

/// The text written right after an opening parenthesis.
fn spaces_or_text(code: &[char], from: usize, texts: &[(usize, String)]) -> Option<String> {
    let k = texts.partition_point(|t| t.0 < from);
    let (at, s) = texts.get(k)?;
    code[from..*at].iter().all(|c| c.is_whitespace()).then(|| s.clone())
}

static PY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)(?:(class)\s+(\w+)\s*(?:\(([^)]*)\))?|(?:async\s+)?def\s+(\w+)\s*\()").unwrap());

pub fn python(text: &str) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    // Classes around: indentation, name, whether it is a `TestCase`, whether it holds tests.
    let mut classes: Vec<(usize, String, bool, bool)> = Vec::new();
    let mut quote: Option<&str> = None;
    let mut skip = false;
    for (n, l) in text.lines().enumerate() {
        if let Some(q) = quote {
            if l.contains(q) {
                quote = None;
            }
            continue;
        }
        let t = l.trim();
        for q in ["\"\"\"", "'''"] {
            if l.matches(q).count() % 2 == 1 {
                quote = Some(q);
                break;
            }
        }
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with('@') {
            skip |= t.contains("skip") && !t.contains("skipif") && !t.contains("skipIf") && !t.contains("skipUnless");
            continue;
        }
        let indent = l.len() - l.trim_start().len();
        while classes.last().is_some_and(|c| c.0 >= indent) {
            classes.pop();
        }
        if let Some(m) = PY.captures(l) {
            if m.get(2).is_some() {
                let case = m.get(4).is_some_and(|b| b.as_str().contains("Test"));
                let name = m[3].to_string();
                let holds = case || (name.starts_with("Test") && classes.iter().all(|c| c.3));
                classes.push((indent, name, case, holds));
            } else {
                let name = &m[5];
                let inside = classes.last();
                let direct = inside.is_none_or(|c| c.3 && out.last().is_none_or(|_| true));
                if name.starts_with("test") && direct && (indent == 0 || inside.is_some()) {
                    let path = classes.iter().map(|c| c.1.clone()).chain([name.to_string()]).collect();
                    out.push(Found { path, line: n, skip, pytest: !inside.is_some_and(|c| c.2) });
                }
                // What is defined inside a function is not a test.
                classes.push((indent, name.to_string(), false, false));
            }
        }
        skip = false;
    }
    out
}

static GO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^func ((?:Test|Fuzz)(?:[^a-z\s(]\w*)?)\s*\(\s*\w+ \*testing\.[TF]\s*\)").unwrap());

pub fn go(text: &str) -> Vec<Found> {
    let test = |(line, l)| Some(Found { path: vec![GO.captures(l)?[1].to_string()], line, skip: false, pytest: false });
    text.lines().enumerate().filter_map(test).collect()
}

/// Reads a file, going up to the folder of the project, until `want` accepts one.
fn above(file: &Path, name: &str, stop: Option<&Path>, want: impl Fn(&str) -> bool) -> Option<PathBuf> {
    for d in file.ancestors().skip(1) {
        if std::fs::read_to_string(d.join(name)).is_ok_and(|t| want(&t)) {
            return Some(d.to_path_buf());
        }
        if stop == Some(d) {
            return None;
        }
    }
    None
}

/// Which test program a JavaScript project uses, by its `package.json`.
fn js_kind(package: &str) -> Option<Kind> {
    let v: serde_json::Value = serde_json::from_str(package).ok()?;
    let has = |n: &str| ["devDependencies", "dependencies"].iter().any(|d| v[d].get(n).is_some());
    if has("vitest") {
        Some(Kind::Vitest)
    } else if has("jest") || has("react-scripts") {
        Some(Kind::Jest)
    } else {
        None
    }
}

/// The modules a Rust file stands for inside its crate.
pub fn rust_modules(rel: &Path, main_beside: bool) -> Vec<String> {
    let mut p: Vec<String> = rel.with_extension("").components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    match p.first().map(String::as_str) {
        Some("src") => {
            p.remove(0);
            if p.first().is_some_and(|x| x == "bin") {
                p.drain(..p.len().min(2));
            }
        }
        Some("tests") => {
            p.remove(0);
            if p.len() == 1 || main_beside {
                p.remove(0);
            }
        }
        _ => {}
    }
    if p.last().is_some_and(|x| x == "mod") || (p.len() == 1 && (p[0] == "lib" || p[0] == "main")) {
        p.pop();
    }
    p
}

const PY_CONFIG: [&str; 5] = ["pyproject.toml", "pytest.ini", "setup.py", "setup.cfg", "tox.ini"];

/// The tests of one file. `folder` is the one open in the editor.
pub fn in_file(folder: &Path, file: &Path, text: &str) -> Vec<Test> {
    let make = |found: Vec<Found>, kind: Kind, dir: &Path, root: &Path, name: &dyn Fn(&Found) -> String| -> Vec<Test> {
        let one = |f: Found| Test {
            kind,
            dir: dir.into(),
            root: root.into(),
            file: file.into(),
            name: name(&f),
            path: f.path,
            line: f.line,
            skip: f.skip,
            pytest: f.pytest,
        };
        found.into_iter().map(one).collect()
    };
    match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "rs" => {
            if !text.contains("test") {
                return Vec::new();
            }
            let found = rust(text);
            let Some(dir) = (!found.is_empty()).then(|| above(file, "Cargo.toml", None, |t| t.contains("[package]"))).flatten() else { return Vec::new() };
            let rel = file.strip_prefix(&dir).unwrap_or(file);
            if rel.starts_with("examples") || rel.starts_with("benches") {
                return Vec::new();
            }
            let root = above(&dir.join("x"), "Cargo.toml", None, |t| t.lines().any(|l| l.trim().starts_with("[workspace"))).unwrap_or_else(|| dir.clone());
            let mods = rust_modules(rel, rel.starts_with("tests") && file.parent().is_some_and(|p| p.join("main.rs").is_file()));
            make(found, Kind::Cargo, &dir, &root, &|f| mods.iter().chain(&f.path).cloned().collect::<Vec<_>>().join("::"))
        }
        "py" => {
            let found = python(text);
            let dir = file.ancestors().skip(1).take_while(|d| d.starts_with(folder)).find(|d| PY_CONFIG.iter().any(|c| d.join(c).is_file())).unwrap_or(folder);
            let rel = slashes(file.strip_prefix(dir).unwrap_or(file));
            let kind =
                if text.contains("import pytest") || text.contains("from pytest") || found.iter().any(|f| f.pytest) { Kind::Pytest } else { Kind::Unittest };
            let module = rel.trim_end_matches(".py").replace('/', ".");
            make(found, kind, dir, dir, &|f| {
                if kind == Kind::Pytest {
                    format!("{rel}::{}", f.path.join("::"))
                } else {
                    format!("{module}.{}", f.path.join("."))
                }
            })
        }
        "go" => {
            let Some(dir) = above(file, "go.mod", None, |_| true) else { return Vec::new() };
            make(go(text), Kind::Go, &dir, &dir, &|f| f.path[0].clone())
        }
        _ => {
            if text.contains("@playwright/test") || text.contains("bun:test") {
                return Vec::new();
            }
            let named = above(file, "package.json", Some(folder), |t| js_kind(t).is_some());
            let (kind, dir) = if text.contains("node:test") {
                (Kind::Node, above(file, "package.json", Some(folder), |_| true).unwrap_or_else(|| folder.into()))
            } else if let Some(dir) = named {
                let kind = std::fs::read_to_string(dir.join("package.json")).ok().and_then(|t| js_kind(&t));
                (kind.unwrap_or(Kind::Jest), dir)
            } else {
                return Vec::new();
            };
            make(js(text), kind, &dir, &dir, &|f| f.path.join(" "))
        }
    }
}

/// Python projects run with one tool: pytest, as soon as something asks for it.
pub fn settle_python(tests: &mut [Test]) {
    let mut dirs: Vec<PathBuf> = tests.iter().filter(|t| t.kind == Kind::Pytest).map(|t| t.dir.clone()).collect();
    for t in tests.iter().filter(|t| t.kind == Kind::Unittest) {
        let asks = |c: &str| std::fs::read_to_string(t.dir.join(c)).is_ok_and(|s| s.contains("pytest"));
        if !dirs.contains(&t.dir) && (PY_CONFIG.iter().any(|c| asks(c)) || t.dir.join("conftest.py").is_file()) {
            dirs.push(t.dir.clone());
        }
    }
    dirs.dedup();
    for t in tests.iter_mut().filter(|t| t.kind == Kind::Unittest && dirs.contains(&t.dir)) {
        t.kind = Kind::Pytest;
        t.name = format!("{}::{}", slashes(t.file.strip_prefix(&t.dir).unwrap_or(&t.file)), t.path.join("::"));
    }
}

pub fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(f: &[Found]) -> Vec<(String, usize, bool)> {
        f.iter().map(|f| (f.path.join("/"), f.line, f.skip)).collect()
    }

    #[test]
    fn rust_tests() {
        let src = "fn a() { let x = '{'; let s = \"#[test] fn no() {\"; let r = r#\"}\"\"#; }\n// #[test] fn no() {}\n/* #[test]\nfn no() {} */\nmod outro;\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn um<'a>() { let _: &'a str; }\n    mod dentro {\n        #[tokio::test(flavor = \"x\")]\n        #[ignore = \"lento\"]\n        async fn dois() {}\n    }\n    fn ajuda() {}\n    macro_rules! m { ($n:ident) => { #[test] fn $n() {} } }\n    #[test]\n    #[cfg(windows)]\n    pub fn tres() {}\n}\n#[test]\nfn fora() {}\n";
        assert_eq!(
            names(&rust(src)),
            [("tests/um".into(), 9, false), ("tests/dentro/dois".into(), 13, true), ("tests/tres".into(), 19, false), ("fora".into(), 22, false)]
        );
    }

    #[test]
    fn rust_modules_of_a_file() {
        let m = |p: &str, main| rust_modules(Path::new(p), main).join("::");
        for (p, want) in [
            ("src/lib.rs", ""),
            ("src/a/b.rs", "a::b"),
            ("src/a/mod.rs", "a"),
            ("src/bin/x.rs", ""),
            ("src/bin/x/main.rs", ""),
            ("tests/geral.rs", ""),
            ("tests/comum/mod.rs", "comum"),
            ("lib.rs", ""),
        ] {
            assert_eq!(m(p, false), want, "{p}");
        }
        assert_eq!(m("tests/geral/main.rs", true), "");
        assert_eq!(m("tests/geral/a.rs", true), "a");
    }

    #[test]
    fn javascript_tests() {
        let src = "import { it } from 'vitest';\nconst re = /it\\('(no)/;\ndescribe('conta', () => {\n  it('soma (um)', () => { expect(f(1)).toBe(2); });\n  // it('no', () => {})\n  describe.skip(\"dentro\", () => {\n    test(`crase`, () => {});\n  });\n  it.each([[1, 2], [3, 4]])('caso %i', (a) => {});\n});\ntest.skip(\n  'solto', () => {});\nx.test('no');\nit(nome, () => {});\n";
        assert_eq!(
            names(&js(src)),
            [("conta/soma (um)".into(), 3, false), ("conta/dentro/crase".into(), 6, true), ("conta/caso %i".into(), 8, false), ("solto".into(), 10, true)]
        );
    }

    #[test]
    fn python_tests() {
        let src = "\"\"\"doc\ndef test_no(): pass\n\"\"\"\nimport unittest\nclass Conta(unittest.TestCase):\n    def setUp(self): pass\n    @unittest.skip('x')\n    def test_a(self):\n        def test_no(): pass\n    def test_b(self): pass\nclass TestX:\n    async def test_c(self): pass\nclass Ajuda:\n    def test_no(self): pass\n@pytest.mark.parametrize('n', [1])\ndef test_d(n): pass\n";
        let f = python(src);
        assert_eq!(
            names(&f),
            [("Conta/test_a".into(), 7, true), ("Conta/test_b".into(), 9, false), ("TestX/test_c".into(), 11, false), ("test_d".into(), 15, false)]
        );
        assert_eq!(f.iter().map(|f| f.pytest).collect::<Vec<_>>(), [false, false, true, true]);
    }

    #[test]
    fn go_tests() {
        let src = "package a\nfunc TestSoma(t *testing.T) {\n}\nfunc Testar(t *testing.T) {}\nfunc FuzzX(f *testing.F) {}\nfunc TestMain(m *testing.M) {}\n";
        assert_eq!(names(&go(src)), [("TestSoma".into(), 1, false), ("FuzzX".into(), 4, false)]);
    }
}
