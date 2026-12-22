//! Reads what each test program prints.

use crate::{same, Hit, Kind, State, Test};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A path told by a program, as this system opens it (its folder may be inside WSL).
pub fn real(dir: &Path, p: &str) -> PathBuf {
    let p = p.strip_prefix("file://").map_or(p, |r| if cfg!(windows) && r.get(2..3) == Some(":") { &r[1..] } else { r });
    match rustide_rpc::wsl::place(dir) {
        Some(at) if p.starts_with('/') => rustide_rpc::wsl::to_windows(&at.distro, p),
        _ if cfg!(windows) => dir.join(p.replace('/', "\\")),
        _ => dir.join(p),
    }
}

#[derive(Default)]
pub struct Reader {
    kind: Option<Kind>,
    dir: PathBuf,
    /// Go: the name of the module.
    module: String,
    /// Rust: what was compiled, by the name of the executable: folder of the package, root file.
    built: HashMap<String, (PathBuf, PathBuf)>,
    current: Option<(PathBuf, PathBuf)>,
    /// A test whose result comes in another line.
    waiting: Option<String>,
    /// The failure being read: whose, and its text.
    failure: Option<(Hit, String)>,
    /// Failures told before their text.
    failed: VecDeque<Hit>,
    /// Go: what each test printed.
    printed: HashMap<String, String>,
    /// Node: the groups open.
    groups: Vec<String>,
    /// Something did not compile or load.
    pub broken: bool,
    pub any: bool,
}

static CARGO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^test (.+?)(?: - should panic)? \.\.\. ?(.*)$").unwrap());
static RUNNING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*Running .*\((.+)\)\s*$").unwrap());
static CARGO_FAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^---- (.+?)(?: - should panic)? stdout ----$").unwrap());
static PYTEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\S.*?\.py::.+?) (PASSED|FAILED|SKIPPED|ERROR|XFAIL|XPASS)(?: .*)?$").unwrap());
static PYTEST_X: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[gw\d+\](?: \[ *\d+%\])? (PASSED|FAILED|SKIPPED|ERROR|XFAIL|XPASS) (\S.*?\.py::.+?)\s*$").unwrap());
static PYTEST_FAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^_{2,} (?:ERROR at (?:setup|teardown) of )?(.+?) _{2,}$").unwrap());
static UNIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\w+) \(([\w.]+)\)(.*)$").unwrap());
static UNIT_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|\.\.\. )(ok|FAIL|ERROR|skipped .*|expected failure|unexpected success)$").unwrap());

impl Reader {
    pub fn new(kind: Kind, dir: &Path) -> Self {
        let module = std::fs::read_to_string(dir.join("go.mod"))
            .ok()
            .and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("module ").map(|m| m.trim().trim_matches('"').to_string())));
        Self { kind: Some(kind), dir: dir.into(), module: module.unwrap_or_default(), ..Default::default() }
    }

    fn hit(&self, state: State, name: &str) -> Hit {
        Hit {
            kind: self.kind.unwrap_or(Kind::Cargo),
            dir: self.dir.clone(),
            file: None,
            line: None,
            path: Vec::new(),
            name: name.into(),
            state,
            message: String::new(),
            ms: None,
        }
    }

    /// Takes a line; returns the results it tells and the text worth showing.
    pub fn line(&mut self, l: &str) -> (Vec<Hit>, Option<String>) {
        let mut out = Vec::new();
        let show = match self.kind {
            Some(Kind::Cargo) => self.cargo(l, &mut out),
            Some(Kind::Pytest) => self.pytest(l, &mut out),
            Some(Kind::Unittest) => self.unittest(l, &mut out),
            Some(Kind::Go) => self.go(l, &mut out),
            Some(Kind::Node) => self.node(l, &mut out),
            Some(Kind::Vitest | Kind::Jest) => self.report(l, &mut out),
            None => Some(l.into()),
        };
        self.any |= !out.is_empty();
        (out, show)
    }

    /// The program ended.
    pub fn end(&mut self) -> Vec<Hit> {
        let mut out = Vec::new();
        self.flush(&mut out);
        out.extend(self.failed.drain(..));
        out
    }

    fn flush(&mut self, out: &mut Vec<Hit>) {
        if let Some((mut h, text)) = self.failure.take() {
            h.message = text.trim_matches('\n').trim_end().to_string();
            out.push(h);
        }
    }

    /// The executables of `cargo`, for the debugger: root file and path.
    pub fn executable(&self, src: &Path) -> Option<&String> {
        self.built.iter().find(|(_, b)| same(&b.1, src)).map(|(k, _)| k)
    }

    fn cargo_hit(&self, state: State, name: &str) -> Hit {
        let mut h = self.hit(state, name);
        if let Some((dir, src)) = &self.current {
            (h.dir, h.file) = (dir.clone(), Some(src.clone()));
        }
        h
    }

    fn cargo(&mut self, l: &str, out: &mut Vec<Hit>) -> Option<String> {
        if l.starts_with("{\"reason\":") {
            let v: Value = serde_json::from_str(l).ok()?;
            match v["reason"].as_str()? {
                "compiler-artifact" => {
                    let exe = v["executable"].as_str()?;
                    let dir = real(&self.dir, v["manifest_path"].as_str()?).parent()?.to_path_buf();
                    self.built.insert(exe.to_string(), (dir, real(&self.dir, v["target"]["src_path"].as_str()?)));
                }
                "compiler-message" if v["message"]["level"] != "warning" => return v["message"]["rendered"].as_str().map(|s| s.trim_end().to_string()),
                "build-finished" if v["success"] == false => self.broken = true,
                _ => {}
            }
            return None;
        }
        if let Some(m) = RUNNING.captures(l) {
            let last = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or("").to_string();
            let exe = last(&m[1]);
            self.current = self.built.iter().find(|(k, _)| last(k) == exe).map(|(_, b)| b.clone());
        } else if let Some(m) = CARGO_FAIL.captures(l) {
            self.flush(out);
            self.failure = Some((self.cargo_hit(State::Failed, &m[1]), String::new()));
        } else if self.failure.is_some() && (l == "failures:" || l.starts_with("test result:")) {
            self.flush(out);
        } else if let Some((_, text)) = &mut self.failure {
            if !l.starts_with("note: run with `RUST_BACKTRACE") {
                text.push_str(l);
                text.push('\n');
            }
        } else {
            let (name, tail) = match CARGO.captures(l) {
                Some(m) => (m[1].to_string(), m[2].to_string()),
                None => (self.waiting.clone().unwrap_or_default(), l.trim().to_string()),
            };
            let state = match tail.as_str() {
                "ok" => Some(State::Passed),
                "FAILED" => Some(State::Failed),
                t if t.starts_with("ignored") => Some(State::Skipped),
                // The test wrote on the screen before its result.
                _ => None,
            };
            match state.filter(|_| !name.is_empty()) {
                Some(s) => {
                    self.waiting = None;
                    out.push(self.cargo_hit(s, &name));
                }
                None if CARGO.is_match(l) => self.waiting = Some(name),
                None => {}
            }
        }
        Some(l.into())
    }

    fn pytest(&mut self, l: &str, out: &mut Vec<Hit>) -> Option<String> {
        let told =
            PYTEST.captures(l).map(|m| (m[1].to_string(), m[2].to_string())).or_else(|| PYTEST_X.captures(l).map(|m| (m[2].to_string(), m[1].to_string())));
        if let Some((id, word)) = told.filter(|_| self.failure.is_none()) {
            let state = match word.as_str() {
                "PASSED" | "XPASS" => State::Passed,
                "FAILED" | "ERROR" => State::Failed,
                _ => State::Skipped,
            };
            // `test_x[1-2]` is `test_x` with values.
            let (file, rest) = id.split_once("::").unwrap_or((&id, ""));
            let base = rest.split('[').next().unwrap_or(rest);
            let mut h = self.hit(state, &format!("{file}::{base}"));
            h.file = Some(real(&self.dir, file));
            if state == State::Failed {
                h.path = vec![rest.replace("::", ".")];
                self.failed.push_back(h.clone());
            }
            out.push(h);
        } else if let Some(m) = PYTEST_FAIL.captures(l) {
            self.flush(out);
            if let Some(k) = self.failed.iter().position(|h| h.path[0] == m[1]) {
                self.failure = self.failed.remove(k).map(|h| (h, String::new()));
            } else if m[1].starts_with("ERROR collecting") {
                self.broken = true;
            }
        } else if self.failure.is_some() && l.starts_with("=====") {
            self.flush(out);
        } else if let Some((_, text)) = &mut self.failure {
            text.push_str(l);
            text.push('\n');
        }
        self.broken |= l.contains("No module named pytest");
        Some(l.into())
    }

    fn unittest(&mut self, l: &str, out: &mut Vec<Hit>) -> Option<String> {
        let full = |name: &str, place: &str| if place.ends_with(&format!(".{name}")) { place.to_string() } else { format!("{place}.{name}") };
        let head = l.strip_prefix("FAIL: ").or_else(|| l.strip_prefix("ERROR: "));
        if let Some(m) = head.and_then(|h| UNIT.captures(h)) {
            self.flush(out);
            self.broken |= m[2].starts_with("unittest.loader");
            self.failure = Some((self.hit(State::Failed, &full(&m[1], &m[2])), String::new()));
        } else if self.failure.is_some() && (l.starts_with("=====") || l.starts_with("Ran ")) {
            self.flush(out);
        } else if let Some((_, text)) = &mut self.failure {
            if !l.starts_with("-----") {
                text.push_str(l);
                text.push('\n');
            }
        } else {
            if let Some(m) = UNIT.captures(l) {
                self.waiting = Some(full(&m[1], &m[2]));
            }
            if let (Some(name), Some(m)) = (self.waiting.clone(), UNIT_END.captures(l)) {
                let state = match &m[1] {
                    "ok" | "expected failure" => State::Passed,
                    "FAIL" | "ERROR" | "unexpected success" => State::Failed,
                    _ => State::Skipped,
                };
                out.push(self.hit(state, &name));
                self.waiting = None;
            }
        }
        Some(l.into())
    }

    fn go(&mut self, l: &str, out: &mut Vec<Hit>) -> Option<String> {
        let Some(v) = l.starts_with('{').then(|| serde_json::from_str::<Value>(l).ok()).flatten() else {
            return Some(l.into());
        };
        let s = |k: &str| v[k].as_str().unwrap_or("");
        let text = s("Output");
        // What a subtest prints belongs to the test around it.
        let name = s("Test").split('/').next().unwrap_or("");
        let key = format!("{} {name}", s("Package"));
        match s("Action") {
            "output" if !name.is_empty() => {
                if !text.starts_with("=== ") && !text.trim_start().starts_with("--- ") {
                    self.printed.entry(key).or_default().push_str(text);
                }
            }
            "build-fail" => self.broken = true,
            a @ ("pass" | "fail" | "skip") if !name.is_empty() && !s("Test").contains('/') => {
                let state = match a {
                    "pass" => State::Passed,
                    "fail" => State::Failed,
                    _ => State::Skipped,
                };
                let mut h = self.hit(state, name);
                let rel = s("Package").strip_prefix(&self.module).unwrap_or("").trim_start_matches('/');
                h.dir = if rel.is_empty() { self.dir.clone() } else { real(&self.dir, rel) };
                h.ms = v["Elapsed"].as_f64().map(|e| e * 1000.0);
                let said = self.printed.remove(&key).unwrap_or_default();
                if state == State::Failed {
                    h.message = said.trim_end().to_string();
                }
                out.push(h);
            }
            _ => {}
        }
        (!text.is_empty()).then(|| text.trim_end().to_string())
    }

    fn node(&mut self, l: &str, out: &mut Vec<Hit>) -> Option<String> {
        let Some(v) = l.strip_prefix(crate::run::MARK).and_then(|j| serde_json::from_str::<Value>(j).ok()) else {
            return Some(l.into());
        };
        let nesting = v["nesting"].as_u64().unwrap_or(0) as usize;
        let name = v["name"].as_str().unwrap_or("").to_string();
        if v["type"] == "test:start" {
            self.groups.truncate(nesting);
            self.groups.resize(nesting, String::new());
            self.groups.push(name);
            return None;
        }
        let state = if v["skip"] == true {
            State::Skipped
        } else if v["type"] == "test:pass" {
            State::Passed
        } else {
            State::Failed
        };
        let mut h = self.hit(state, &name);
        h.path = self.groups.iter().take(nesting).cloned().chain([name]).collect();
        h.file = v["file"].as_str().map(|f| real(&self.dir, f));
        h.line = v["line"].as_u64().map(|l| l.saturating_sub(1) as usize);
        h.ms = v["ms"].as_f64();
        h.message = v["message"].as_str().unwrap_or("").trim().to_string();
        let word = match state {
            State::Passed => "ok",
            State::Skipped => "--",
            _ => "FALHOU",
        };
        let show = format!("{}{word} {}{}", "  ".repeat(nesting), h.name, if h.message.is_empty() { String::new() } else { format!("\n{}", h.message) });
        out.push(h);
        Some(show)
    }

    /// The report of vitest and jest, which have the same format.
    fn report(&mut self, l: &str, out: &mut Vec<Hit>) -> Option<String> {
        let Some(v) = l.starts_with("{\"num").then(|| serde_json::from_str::<Value>(l).ok()).flatten() else {
            return Some(strip_colors(l));
        };
        for f in v["testResults"].as_array().into_iter().flatten() {
            let file = f["name"].as_str().map(|n| real(&self.dir, n));
            let list = f["assertionResults"].as_array().cloned().unwrap_or_default();
            // A file that does not even load.
            if list.is_empty() && f["status"] == "failed" {
                self.broken = true;
            }
            for a in &list {
                let state = match a["status"].as_str().unwrap_or("") {
                    "passed" => State::Passed,
                    "failed" => State::Failed,
                    _ => State::Skipped,
                };
                let title = a["title"].as_str().unwrap_or("");
                let mut h = self.hit(state, title);
                h.path = a["ancestorTitles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str())
                    .filter(|t| !t.is_empty())
                    .map(String::from)
                    .chain([title.to_string()])
                    .collect();
                h.file = file.clone();
                h.line = a["location"]["line"].as_u64().map(|l| l.saturating_sub(1) as usize);
                h.ms = a["duration"].as_f64();
                h.message = a["failureMessages"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).map(strip_colors).collect::<Vec<_>>().join("\n");
                out.push(h);
            }
        }
        None
    }
}

static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new("\u{1b}\\[[0-9;]*[A-Za-z]").unwrap());

pub fn strip_colors(s: &str) -> String {
    COLOR.replace_all(s, "").into_owned()
}

static PANIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"panicked at (.+?):(\d+):\d+:").unwrap());

/// Where a failure happened, from its text.
pub fn failed_at(t: &Test, message: &str) -> Option<(PathBuf, usize)> {
    if t.kind == Kind::Cargo {
        let m = PANIC.captures(message)?;
        let line = m[2].parse::<usize>().ok()?.saturating_sub(1);
        let f = real(&t.root, &m[1]);
        // The compiler tells it from the workspace; a few versions, from the package.
        let f = if same(&f, &t.file) || f.is_file() { f } else { real(&t.dir, &m[1]) };
        return Some((if same(&f, &t.file) { t.file.clone() } else { f }, line));
    }
    let name = regex::escape(&t.file.file_name()?.to_string_lossy());
    let re = Regex::new(&format!(r#"{name}(?:"?, line |:|\()(\d+)"#)).ok()?;
    let lines: Vec<usize> = re.captures_iter(message).filter_map(|m| m[1].parse().ok()).collect();
    // Python tells the calls from the outside in; the others start where it failed.
    let line = if matches!(t.kind, Kind::Pytest | Kind::Unittest) { lines.last() } else { lines.first() };
    line.map(|l| (t.file.clone(), l.saturating_sub(1)))
}

/// A failure in one line.
pub fn brief(kind: Kind, message: &str) -> String {
    let lines: Vec<&str> = message.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let text = match kind {
        Kind::Cargo => {
            let from = lines.iter().position(|l| PANIC.is_match(l)).map_or(0, |p| p + 1);
            lines[from.min(lines.len())..].iter().take_while(|l| !l.starts_with("stack backtrace")).take(3).copied().collect::<Vec<_>>().join("  ")
        }
        Kind::Pytest => lines.iter().find_map(|l| l.strip_prefix("E ")).or(lines.last().copied()).unwrap_or("").trim().into(),
        Kind::Unittest => lines.last().copied().unwrap_or("").into(),
        Kind::Go => lines.first().map_or("", |l| l.split_once(".go:").and_then(|x| x.1.split_once(": ")).map_or(*l, |x| x.1)).into(),
        Kind::Vitest | Kind::Jest | Kind::Node => lines.first().copied().unwrap_or("").into(),
    };
    let short: String = text.chars().take(200).collect();
    short
}

/// Names seen once each, in order.
pub fn unique(it: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    it.into_iter().filter(|x| seen.insert(x.clone())).collect()
}
