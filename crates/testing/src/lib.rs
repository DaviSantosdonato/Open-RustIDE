//! The tests of a project: found in the source, run with the project's own tool (cargo, pytest,
//! unittest, go, vitest, jest, node) and followed while they run. No window here: the workbench
//! draws what [`Board`] holds.
#![forbid(unsafe_code)]

pub mod find;
mod read;
mod run;

pub use run::{debug_launch, python, run, Event, Job, Trouble};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Kind {
    Cargo,
    Pytest,
    Unittest,
    Go,
    Vitest,
    Jest,
    Node,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Test {
    pub kind: Kind,
    /// The project (package, module) it belongs to, where its tool runs.
    pub dir: PathBuf,
    /// For Rust, the workspace; the same as `dir` for the others.
    pub root: PathBuf,
    pub file: PathBuf,
    /// The groups around it and its own name, as written in the file.
    pub path: Vec<String>,
    /// How its tool calls it.
    pub name: String,
    pub line: usize,
    /// Marked in the source to be left out.
    pub skip: bool,
    pub(crate) pytest: bool,
}

impl Test {
    pub fn title(&self) -> &str {
        self.path.last().map_or("", |s| s)
    }

    pub fn id(&self) -> Id {
        (self.file.clone(), self.name.clone())
    }
}

/// What tells a test apart from the others, even after the file changes.
pub type Id = (PathBuf, String);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Unknown,
    Queued,
    Skipped,
    Passed,
    Failed,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Outcome {
    pub state: State,
    /// What the tool said about a failure.
    pub message: String,
    /// The same in one line.
    pub brief: String,
    /// Where it failed.
    pub at: Option<(PathBuf, usize)>,
    pub ms: Option<f64>,
}

/// A result as the tool tells it, to be matched with a test of the list.
#[derive(Clone, PartialEq, Debug)]
pub struct Hit {
    pub kind: Kind,
    /// The project it ran in; for Go, the folder of the package.
    pub dir: PathBuf,
    /// The file of the test; for Rust, the root file of what was compiled.
    pub file: Option<PathBuf>,
    pub line: Option<usize>,
    /// For JavaScript, the groups and the title.
    pub path: Vec<String>,
    pub name: String,
    pub state: State,
    pub message: String,
    pub ms: Option<f64>,
}

pub struct Item {
    pub test: Test,
    pub result: Outcome,
}

#[derive(Default)]
pub struct Board {
    pub items: Vec<Item>,
    /// The tests asked for in the run under way.
    picked: HashSet<Id>,
    /// The ones that already have a result in this run.
    done: HashSet<Id>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Count {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub queued: usize,
}

/// Every test under a folder. Slow on big folders: meant for a thread.
pub fn scan(folder: &Path, exclude: &rustide_files::glob::GlobSet, stop: &AtomicBool) -> Vec<Test> {
    let mut out = Vec::new();
    for f in rustide_files::search::list_files(folder, exclude, 100_000).into_iter().filter(|f| find::may_have_tests(f)) {
        if stop.load(Ordering::Relaxed) {
            return Vec::new();
        }
        if std::fs::metadata(&f).is_ok_and(|m| m.len() < 2_000_000) {
            if let Ok(t) = std::fs::read_to_string(&f) {
                out.extend(find::in_file(folder, &f, &t));
            }
        }
    }
    find::settle_python(&mut out);
    out.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
    out
}

pub(crate) fn same(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = find::slashes(p);
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s
        }
    };
    a == b || norm(a) == norm(b)
}

/// Whether a title written with placeholders (`soma %i`, `${x}`, `$nome`) can become `actual`.
fn title_fits(written: &str, actual: &str) -> bool {
    written == actual || regex::Regex::new(&format!("^{}$", run::title_pattern(written))).is_ok_and(|r| r.is_match(actual))
}

impl Board {
    /// Puts a new list in place, keeping the results of the tests that are still there.
    pub fn replace(&mut self, tests: Vec<Test>) {
        let mut old: HashMap<Id, Outcome> = std::mem::take(&mut self.items).into_iter().map(|i| (i.test.id(), i.result)).collect();
        self.items = tests.into_iter().map(|t| Item { result: old.remove(&t.id()).unwrap_or_default(), test: t }).collect();
    }

    /// Reads one file again, as it is in the editor. Says whether the list changed.
    pub fn refresh_file(&mut self, folder: &Path, file: &Path, text: &str) -> bool {
        let mut new = if find::may_have_tests(file) { find::in_file(folder, file, text) } else { Vec::new() };
        if new.iter().any(|t| t.kind == Kind::Unittest) {
            // The rest of the project may already have settled on pytest.
            let pytest = self.items.iter().any(|i| i.test.kind == Kind::Pytest && i.test.dir == new[0].dir && i.test.file != file);
            if pytest {
                new[0].kind = Kind::Pytest;
            }
            find::settle_python(&mut new);
        }
        let now: Vec<&Test> = self.items.iter().map(|i| &i.test).filter(|t| t.file == file).collect();
        if now.len() == new.len() && now.iter().zip(&new).all(|(a, b)| **a == *b) {
            return false;
        }
        let mut all: Vec<Test> = self.items.iter().map(|i| i.test.clone()).filter(|t| t.file != file).collect();
        let at = all.partition_point(|t| t.file.as_path() < file);
        all.splice(at..at, new);
        self.replace(all);
        true
    }

    /// The tests of a file, in the order they are written.
    pub fn in_file(&self, file: &Path) -> &[Item] {
        let from = self.items.partition_point(|i| i.test.file.as_path() < file);
        let to = from + self.items[from..].partition_point(|i| i.test.file == file);
        &self.items[from..to]
    }

    /// The file changed: the lines where its tests failed no longer hold.
    pub fn forget_places(&mut self, file: &Path) {
        for i in &mut self.items {
            if i.result.at.as_ref().is_some_and(|a| a.0 == file) {
                i.result.at = None;
            }
        }
    }

    pub fn count(&self) -> Count {
        let mut c = Count { total: self.items.len(), ..Default::default() };
        for i in &self.items {
            match i.result.state {
                State::Passed => c.passed += 1,
                State::Failed => c.failed += 1,
                State::Skipped => c.skipped += 1,
                State::Queued => c.queued += 1,
                State::Unknown => {}
            }
        }
        c
    }

    /// Marks what is going to run and says how to run it.
    pub fn start(&mut self, pick: &[usize]) -> Vec<Job> {
        self.picked.clear();
        self.done.clear();
        for i in pick {
            let it = &mut self.items[*i];
            // What the source leaves out only runs when asked for by itself.
            if it.test.skip && pick.len() > 1 {
                it.result = Outcome { state: State::Skipped, ..Default::default() };
                continue;
            }
            it.result = Outcome { state: State::Queued, ..Default::default() };
            self.picked.insert(it.test.id());
        }
        let tests: Vec<Test> = self.items.iter().map(|i| i.test.clone()).collect();
        run::plan(&tests, pick)
    }

    fn find(&self, h: &Hit) -> Option<usize> {
        let all = || self.items.iter().enumerate().filter(|(_, i)| i.test.kind == h.kind);
        match h.kind {
            Kind::Cargo => {
                let src = h.file.as_deref()?;
                let target = run::target_of(src.strip_prefix(&h.dir).unwrap_or(src));
                let here = || {
                    all().filter(|(_, i)| {
                        same(&i.test.dir, &h.dir) && run::target_of(i.test.file.strip_prefix(&i.test.dir).unwrap_or(&i.test.file)).accepts(&target)
                    })
                };
                here()
                    .find(|(_, i)| i.test.name == h.name)
                    // One written test that becomes several: `soma::caso_1`.
                    .or_else(|| {
                        here().filter(|(_, i)| h.name.strip_prefix(&i.test.name).is_some_and(|r| r.starts_with("::"))).max_by_key(|(_, i)| i.test.name.len())
                    })
                    // A module kept in a file of another name.
                    .or_else(|| {
                        let last = h.name.rsplit("::").next();
                        let mut same = here().filter(|(_, i)| i.test.path.last().map(String::as_str) == last);
                        same.next().filter(|_| same.next().is_none())
                    })
            }
            Kind::Pytest => {
                let f = h.file.as_deref()?;
                let tail = h.name.split_once("::").map_or("", |x| x.1);
                all().find(|(_, i)| same(&i.test.file, f) && i.test.path.join("::") == tail)
            }
            Kind::Unittest => all().find(|(_, i)| same(&i.test.dir, &h.dir) && i.test.name == h.name),
            Kind::Go => all().find(|(_, i)| i.test.name == h.name && i.test.file.parent().is_some_and(|p| same(p, &h.dir))),
            Kind::Vitest | Kind::Jest | Kind::Node => {
                let f = h.file.as_deref()?;
                let here = || all().filter(|(_, i)| same(&i.test.file, f));
                let fits = |t: &Test| t.path.len() == h.path.len() && t.path.iter().zip(&h.path).all(|(a, b)| title_fits(a, b));
                here()
                    .find(|(_, i)| i.test.path == h.path)
                    .or_else(|| here().find(|(_, i)| Some(i.test.line) == h.line && fits(&i.test)))
                    .or_else(|| here().find(|(_, i)| fits(&i.test)))
            }
        }
        .map(|(n, _)| n)
    }

    /// Takes in a result. Returns the test it belongs to.
    pub fn take(&mut self, h: Hit) -> Option<usize> {
        let n = self.find(&h)?;
        let it = &mut self.items[n];
        let id = it.test.id();
        // Tools also list as skipped what was not asked for.
        if h.state == State::Skipped && !self.picked.contains(&id) {
            return None;
        }
        let again = !self.done.insert(id);
        // The same test with several values: one failure is enough.
        if again && it.result.state == State::Failed && (h.state != State::Failed || h.message.is_empty()) {
            return Some(n);
        }
        if again && h.state == State::Skipped {
            return Some(n);
        }
        let at = (h.state == State::Failed).then(|| read::failed_at(&it.test, &h.message)).flatten();
        let ms = if again { it.result.ms.zip(h.ms).map(|(a, b)| a + b) } else { h.ms };
        it.result = Outcome { state: h.state, brief: read::brief(h.kind, &h.message), message: h.message, at, ms };
        Some(n)
    }

    /// The run ended: what had no result goes back to not having one.
    pub fn finish(&mut self) {
        for i in self.items.iter_mut().filter(|i| i.result.state == State::Queued) {
            i.result = Outcome::default();
        }
        self.picked.clear();
    }

    /// The test at a line: the last that starts at or before it.
    pub fn at(&self, file: &Path, line: usize) -> Option<usize> {
        let here = self.items.iter().enumerate().filter(|(_, i)| i.test.file == file);
        // Attributes come right above the test.
        here.clone().filter(|(_, i)| i.test.line <= line).max_by_key(|(_, i)| i.test.line).or_else(|| here.min_by_key(|(_, i)| i.test.line)).map(|(n, _)| n)
    }
}
