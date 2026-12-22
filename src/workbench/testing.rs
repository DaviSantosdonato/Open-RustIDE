//! The Testing view (VS Code `workbench/contrib/testing`): the project's tests in a tree, their
//! results, the marks beside the code and the commands that run them.

use super::a11y::Named;
use super::icons::{self, Icon};
use super::sidebar::{header, header_button, row_text};
use super::style::{self, Palette};
use super::{Action, Focus, PanelView, Severity, View, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense};
use rustide_files::glob::GlobSet;
use rustide_testing::{Board, Event, Id, Item, Kind, State, Test, Trouble};
use rustide_text::Position;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Testing {
    pub board: Board,
    /// The folder the list is about.
    folder: Option<PathBuf>,
    scan: Option<Receiver<Vec<Test>>>,
    /// A scan is wanted from then on.
    due: Option<Instant>,
    run: Option<Run>,
    /// Rust compiling for the debugger.
    debug: Option<Receiver<Debug>>,
    last: Vec<Id>,
    /// How long the last run took.
    pub took: Option<Duration>,
    filter: String,
    only_failed: bool,
    /// Rows opened or closed by the person.
    open: HashMap<String, bool>,
    selected: String,
    rows: Vec<Row>,
    /// What the rows were made for: they are only made again when it changes.
    rows_of: (u64, String, bool),
    changes: u64,
    /// The versions of the open files already read.
    versions: HashMap<PathBuf, u64>,
    looked: Option<Instant>,
    /// To redraw when something arrives.
    ctx: Option<egui::Context>,
}

struct Run {
    rx: Receiver<Event>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    started: Instant,
    trouble: Option<Trouble>,
    /// Failures of tests that are not in the list, such as the ones made by macros.
    unlisted: std::collections::BTreeSet<String>,
}

enum Debug {
    Line(String),
    Ready(Result<Value, Trouble>),
}

enum What {
    File(PathBuf),
    Group,
    Test(usize),
    /// What a failed test says.
    Failure(usize),
}

struct Row {
    what: What,
    depth: usize,
    label: String,
    detail: String,
    key: String,
    /// The tests under it.
    tests: Vec<usize>,
    /// Whether it can open, and whether it is.
    open: Option<bool>,
}

impl Testing {
    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    fn changed(&mut self) {
        self.changes += 1;
    }

    /// Looks for tests again in a moment: several files may change at once.
    pub fn file_changed(&mut self, p: &Path) {
        let made = p.components().any(|c| matches!(c.as_os_str().to_str(), Some("target" | "node_modules" | ".git" | "__pycache__" | ".venv" | "venv")));
        if !made && rustide_testing::find::may_have_tests(p) {
            self.due = Some(Instant::now() + Duration::from_millis(800));
        }
    }

    pub fn stop(&self) {
        if let Some(r) = &self.run {
            r.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The app is closing: what is running ends first.
    pub fn shutdown(&mut self) {
        self.stop();
        if let Some(t) = self.run.take().and_then(|mut r| r.thread.take()) {
            let until = Instant::now() + Duration::from_secs(1);
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    fn make_rows(&mut self) {
        let key = (self.changes, self.filter.clone(), self.only_failed);
        if self.rows_of == key {
            return;
        }
        self.rows_of = key;
        self.rows.clear();
        let want = self.filter.trim().to_lowercase();
        let shown = |i: &Item| {
            let named = want.is_empty()
                || i.test.path.join(" ").to_lowercase().contains(&want)
                || rustide_testing::find::slashes(&i.test.file).to_lowercase().contains(&want);
            named && (!self.only_failed || i.result.state == State::Failed)
        };
        let mut files: Vec<(PathBuf, Vec<usize>)> = Vec::new();
        for (n, i) in self.board.items.iter().enumerate().filter(|(_, i)| shown(i)) {
            match files.last_mut().filter(|f| f.0 == i.test.file) {
                Some(f) => f.1.push(n),
                None => files.push((i.test.file.clone(), vec![n])),
            }
        }
        let few = files.len() <= 12 || !want.is_empty() || self.only_failed;
        for (file, tests) in files {
            let failed = tests.iter().any(|i| self.board.items[*i].result.state == State::Failed);
            let key = file.to_string_lossy().into_owned();
            let open = self.open.get(&key).copied().unwrap_or(few || failed);
            let rel = self.folder.as_deref().and_then(|f| file.strip_prefix(f).ok()).unwrap_or(&file);
            self.rows.push(Row {
                depth: 0,
                label: file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                detail: rel.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                key: key.clone(),
                tests: tests.clone(),
                open: Some(open),
                what: What::File(file),
            });
            if open {
                // `mod tests` around everything says nothing.
                let items = &self.board.items;
                let first = &items[tests[0]].test;
                let skip = first.kind == Kind::Cargo
                    && first.path.len() > 1
                    && matches!(first.path[0].as_str(), "tests" | "test")
                    && tests.iter().all(|i| items[*i].test.path.len() > 1 && items[*i].test.path[0] == first.path[0]);
                self.push_level(&tests, skip as usize, 1, &key);
            }
        }
    }

    fn push_level(&mut self, tests: &[usize], level: usize, depth: usize, above: &str) {
        let mut k = 0;
        while k < tests.len() {
            let t = &self.board.items[tests[k]];
            let name = t.test.path[level].clone();
            let key = format!("{above}\n{name}");
            if t.test.path.len() == level + 1 {
                let failure = (t.result.state == State::Failed && !t.result.brief.is_empty()).then(|| t.result.brief.clone());
                let open = failure.is_some().then(|| self.open.get(&key).copied().unwrap_or(true));
                let detail = t.result.ms.map(duration).unwrap_or_default();
                self.rows.push(Row { what: What::Test(tests[k]), depth, label: name, detail, key: key.clone(), tests: vec![tests[k]], open });
                if let Some(label) = failure.filter(|_| open == Some(true)) {
                    self.rows.push(Row {
                        what: What::Failure(tests[k]),
                        depth: depth + 1,
                        label,
                        detail: String::new(),
                        key: key + "\n!",
                        tests: Vec::new(),
                        open: None,
                    });
                }
                k += 1;
                continue;
            }
            let same = |i: &usize| {
                let p = &self.board.items[*i].test.path;
                p.len() > level + 1 && p[level] == name
            };
            let end = k + tests[k..].iter().take_while(|i| same(i)).count();
            let group = tests[k..end].to_vec();
            let open = self.open.get(&key).copied().unwrap_or(true);
            self.rows.push(Row { what: What::Group, depth, label: name, detail: String::new(), key: key.clone(), tests: group.clone(), open: Some(open) });
            if open {
                self.push_level(&group, level + 1, depth + 1, &key);
            }
            k = end;
        }
    }

    /// The state of a group: the worst of its tests.
    fn state_of(&self, tests: &[usize]) -> State {
        let has = |s: State| tests.iter().any(|i| self.board.items[*i].result.state == s);
        let order = [State::Queued, State::Failed, State::Passed, State::Skipped];
        order.into_iter().find(|s| has(*s)).unwrap_or(State::Unknown)
    }
}

fn duration(ms: f64) -> String {
    let text = if ms < 1.0 {
        "< 1 ms".to_string()
    } else if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.1} s", ms / 1000.0)
    };
    if crate::i18n::is_english() {
        text
    } else {
        text.replace('.', ",")
    }
}

/// Whether the debugger can start on a test of this kind.
pub fn can_debug(k: Kind) -> bool {
    matches!(k, Kind::Cargo | Kind::Pytest | Kind::Unittest)
}

pub fn paint_state(ui: &egui::Ui, r: Rect, s: State, pal: &Palette) {
    let (name, color) = match s {
        State::Passed => ("pass", pal.test_passed),
        State::Failed => ("error", pal.test_failed),
        State::Skipped => ("debug-step-over", pal.desc),
        State::Unknown => ("circle-large-outline", pal.desc),
        State::Queued => {
            egui::Spinner::new().size(r.width() - 3.0).color(pal.debug_start).paint_at(ui, r.shrink(1.5));
            return;
        }
    };
    icons::paint_named(ui.painter(), r, name, color);
}

impl Workbench {
    fn tests_exclude(&self, root: &Path) -> GlobSet {
        let made =
            json!({"**/node_modules": true, "**/target": true, "**/.venv": true, "**/venv": true, "**/__pycache__": true, "**/.git": true, "**/dist": true});
        GlobSet::from_map(&self.settings.get("files.exclude")).merge(GlobSet::from_map(&made)).merge(rustide_files::search::gitignore(root))
    }

    fn scan_tests(&mut self) {
        let Some(folder) = self.folder.clone() else { return };
        let exclude = self.tests_exclude(&folder);
        let (tx, rx) = channel();
        self.testing.scan = Some(rx);
        self.testing.due = None;
        let ctx = self.testing.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(rustide_testing::scan(&folder, &exclude, &AtomicBool::new(false)));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    pub fn testing_tick(&mut self, ctx: &egui::Context) {
        if self.testing.folder != self.folder {
            self.testing.shutdown();
            self.testing = Testing { folder: self.folder.clone(), changes: self.testing.changes + 1, ..Default::default() };
            // Reading a whole folder inside WSL is slow: it waits for someone to look.
            let far = self.folder.as_deref().is_some_and(|f| rustide_rpc::wsl::place(f).is_some());
            if self.folder.is_some() && !far && self.screenshot.is_none() {
                self.testing.due = Some(Instant::now() + Duration::from_millis(300));
            }
        }
        self.testing.ctx.get_or_insert_with(|| ctx.clone());
        let looking = self.view == View::Testing && self.sidebar_visible;
        if looking && self.testing.looked.is_none() && self.folder.is_some() {
            self.testing.looked = Some(Instant::now());
            if self.testing.board.items.is_empty() && self.testing.scan.is_none() {
                self.testing.due = Some(Instant::now());
            }
        }
        if let Some(t) = self.testing.due {
            if t > Instant::now() {
                ctx.request_repaint_after(t - Instant::now());
            } else if self.testing.scan.is_none() {
                self.scan_tests();
            }
        }
        if let Some(list) = self.testing.scan.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.testing.scan = None;
            self.testing.board.replace(list);
            // Open files may differ from the disk.
            self.testing.versions.clear();
            self.testing.changed();
        }
        self.read_open_tests();
        self.follow_run();
        let mut ready = None;
        while let Some(m) = self.testing.debug.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match m {
                Debug::Line(l) => self.log_tests(&l),
                Debug::Ready(r) => ready = Some(r),
            }
        }
        match ready {
            Some(Ok(cfg)) => {
                self.testing.debug = None;
                self.start_debugging(Some(cfg));
            }
            Some(Err(t)) => {
                self.testing.debug = None;
                self.test_trouble(t);
            }
            None => {}
        }
    }

    /// The list follows what is typed, before saving.
    fn read_open_tests(&mut self) {
        let Some(folder) = self.folder.clone().filter(|_| self.testing.scan.is_none() && self.testing.looked.is_some() | !self.testing.board.items.is_empty())
        else {
            return;
        };
        let mut changed = false;
        for d in self.docs.values() {
            let Some(p) = d.path.as_ref().filter(|p| p.starts_with(&folder) && rustide_testing::find::may_have_tests(p)) else { continue };
            let (seen, now) = (self.testing.versions.get(p).copied(), d.version());
            if seen == Some(now) || d.last_edit.is_some_and(|t| t.elapsed() < Duration::from_millis(300)) {
                continue;
            }
            self.testing.versions.insert(p.clone(), now);
            if seen.is_some() {
                // The lines of the failures no longer hold.
                self.testing.board.forget_places(p);
                changed = true;
            }
            if d.is_dirty() || seen.is_some() {
                changed |= self.testing.board.refresh_file(&folder, p, &d.ed.model.text());
            }
        }
        if changed {
            self.testing.changed();
        }
    }

    fn log_tests(&mut self, text: &str) {
        self.log(crate::i18n::t("Testes"), text);
    }

    fn follow_run(&mut self) {
        let Some(mut run) = self.testing.run.take() else { return };
        let mut over = false;
        // A lot printed at once must not hold the window.
        for _ in 0..5000 {
            match run.rx.try_recv() {
                Ok(Event::Line(l)) => self.log_tests(&l),
                Ok(Event::Hit(h)) => {
                    let failed = (h.state == State::Failed).then(|| h.name.clone());
                    if self.testing.board.take(h).is_none() {
                        run.unlisted.extend(failed);
                    }
                    self.testing.changed();
                }
                Ok(Event::End(Ok(()))) => {}
                Ok(Event::End(Err(t))) => run.trouble = run.trouble.or(Some(t)),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    over = true;
                    break;
                }
            }
        }
        if !over {
            self.testing.run = Some(run);
            return;
        }
        self.testing.board.finish();
        self.testing.changed();
        self.testing.took = Some(run.started.elapsed());
        match run.trouble {
            Some(Trouble::Stopped) => self.status(crate::i18n::t("Testes parados.")),
            Some(t) => self.test_trouble(t),
            None => {
                let mut c = rustide_testing::Count::default();
                for i in self.testing.board.items.iter().filter(|i| self.testing.last.contains(&i.test.id())) {
                    c.passed += (i.result.state == State::Passed) as usize;
                    c.failed += (i.result.state == State::Failed) as usize;
                }
                let text = crate::tf!(
                    "Testes: {} {}, {} {}",
                    "Tests: {} {}, {} {}",
                    c.passed,
                    if c.passed == 1 { crate::i18n::t("passou") } else { crate::i18n::t("passaram") },
                    c.failed,
                    if c.failed == 1 { crate::i18n::t("falhou") } else { crate::i18n::t("falharam") }
                );
                self.log_tests(&text);
                self.status(&text);
                if !run.unlisted.is_empty() {
                    let names = run.unlisted.into_iter().collect::<Vec<_>>().join(", ");
                    let text = crate::tf!(
                        "Também falharam, fora da lista: {names}. O motivo está na saída.",
                        "Also failed, not in the list: {names}. The reason is in the output."
                    );
                    self.notify(Severity::Error, &text);
                    self.show_test_output();
                }
            }
        }
    }

    fn test_trouble(&mut self, t: Trouble) {
        let text = match t {
            Trouble::Stopped => return,
            Trouble::Broken => crate::i18n::t("O código dos testes não compilou ou não carregou. O motivo está na saída.").to_string(),
            Trouble::Code(c) => crate::tf!(
                "O programa dos testes terminou com erro (código {c}). O motivo está na saída.",
                "The test program ended with an error (code {c}). The reason is in the output."
            ),
            Trouble::Start(e) => {
                crate::tf!("Não deu para abrir o programa dos testes. Ele está instalado? ({e})", "Couldn't open the test program. Is it installed? ({e})")
            }
        };
        self.log_tests(&text);
        self.notify(Severity::Error, &text);
        self.show_test_output();
    }

    fn show_test_output(&mut self) {
        self.output_channel = crate::i18n::t("Testes").into();
        self.panel_view = PanelView::Output;
        self.panel_visible = true;
    }

    pub fn run_tests(&mut self, pick: Vec<usize>) {
        if self.testing.running() || pick.is_empty() {
            return;
        }
        if self.settings.bool("testing.saveBeforeTest", true) {
            let dirty: Vec<u64> = self.docs.iter().filter(|(_, d)| d.path.is_some() && d.is_dirty()).map(|(i, _)| *i).collect();
            for id in dirty {
                self.save_doc(id, false);
            }
        }
        self.testing.last = pick.iter().map(|i| self.testing.board.items[*i].test.id()).collect();
        let jobs = self.testing.board.start(&pick);
        self.testing.changed();
        let channel_name = crate::i18n::t("Testes");
        self.output.retain(|(c, _)| c != channel_name);
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (halt, ctx) = (stop.clone(), self.testing.ctx.clone());
        let thread = std::thread::spawn(move || {
            for j in jobs {
                if halt.load(Ordering::Relaxed) {
                    break;
                }
                let words: Vec<&str> = j.args.iter().map(String::as_str).filter(|a| a.len() < 200).collect();
                let _ = tx.send(Event::Line(format!("> {} {}", j.program, words.join(" "))));
                rustide_testing::run(&j, &halt, |e| {
                    let _ = tx.send(e);
                    if let Some(c) = &ctx {
                        c.request_repaint();
                    }
                });
            }
            drop(tx);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
        self.testing.run = Some(Run { rx, stop, thread: Some(thread), started: Instant::now(), trouble: None, unlisted: Default::default() });
    }

    fn debug_test(&mut self, i: usize) {
        let Some(t) = self.testing.board.items.get(i).map(|i| i.test.clone()) else { return };
        if self.testing.debug.is_some() {
            return;
        }
        if !can_debug(t.kind) {
            self.notify(Severity::Info, crate::i18n::t("Depurar um teste funciona em Rust e Python."));
            return;
        }
        self.status(crate::i18n::t("Preparando o teste para depurar…"));
        let (tx, rx) = channel();
        self.testing.debug = Some(rx);
        let ctx = self.testing.ctx.clone();
        std::thread::spawn(move || {
            let said = rustide_testing::debug_launch(&t, &AtomicBool::new(false), |l| {
                let _ = tx.send(Debug::Line(l));
            });
            let _ = tx.send(Debug::Ready(said.unwrap_or(Err(Trouble::Broken))));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn fix_test(&mut self, i: usize) {
        let Some(it) = self.testing.board.items.get(i) else { return };
        let place = rustide_testing::find::slashes(self.folder.as_deref().and_then(|f| it.test.file.strip_prefix(f).ok()).unwrap_or(&it.test.file));
        let name = it.test.path.join(" › ");
        let said: String = it.result.message.chars().take(4000).collect();
        let line = it.test.line + 1;
        let text = crate::tf!(
            "O teste \"{name}\" ({place}:{line}) falhou. Encontre a causa e corrija.\n\n```\n{said}\n```",
            "The test \"{name}\" ({place}:{line}) failed. Find the cause and fix it.\n\n```\n{said}\n```"
        );
        self.chat_ask(text);
    }

    fn goto_test(&mut self, file: &Path, line: usize) {
        self.open_path(file, Some(Position::new(line, 0)), true);
    }

    /// The test a command is about: the one given, or the one at the cursor.
    fn test_from(&self, args: Option<&Value>) -> Option<usize> {
        let (path, line) = match args {
            Some(a) => (PathBuf::from(a["path"].as_str()?), a["line"].as_u64()? as usize),
            None => {
                let d = self.active_doc_id().and_then(|i| self.docs.get(&i))?;
                (d.path.clone()?, d.ed.primary().head.line)
            }
        };
        self.testing.board.at(&path, line)
    }

    pub fn testing_command(&mut self, cmd: &str, args: Option<&Value>) -> bool {
        let all = |wb: &Self| (0..wb.testing.board.items.len()).collect::<Vec<_>>();
        let none = crate::i18n::t("Nenhum teste neste arquivo.");
        match cmd {
            "workbench.view.testing.focus" => {
                self.view = View::Testing;
                self.sidebar_visible = true;
                self.focus = Focus::Other;
            }
            "testing.runAll" => {
                let pick = all(self);
                self.run_tests(pick);
            }
            "testing.runAtCursor" => match self.test_from(args) {
                Some(i) => self.run_tests(vec![i]),
                None => self.status(none),
            },
            "testing.debugAtCursor" => match self.test_from(args) {
                Some(i) => self.debug_test(i),
                None => self.status(none),
            },
            "testing.runCurrentFile" => {
                let path = self.active_doc_id().and_then(|i| self.docs.get(&i)).and_then(|d| d.path.clone());
                let pick: Vec<usize> =
                    path.map(|p| self.testing.board.items.iter().enumerate().filter(|(_, i)| i.test.file == p).map(|(n, _)| n).collect()).unwrap_or_default();
                if pick.is_empty() {
                    self.status(none);
                }
                self.run_tests(pick);
            }
            "testing.reRunFailTests" => {
                let pick = self.testing.board.items.iter().enumerate().filter(|(_, i)| i.result.state == State::Failed).map(|(n, _)| n).collect();
                self.run_tests(pick);
            }
            "testing.reRunLastRun" => {
                let last = std::mem::take(&mut self.testing.last);
                let pick = self.testing.board.items.iter().enumerate().filter(|(_, i)| last.contains(&i.test.id())).map(|(n, _)| n).collect();
                self.testing.last = last;
                self.run_tests(pick);
            }
            "testing.cancelRun" => self.testing.stop(),
            "testing.refreshTests" => self.testing.due = Some(Instant::now()),
            "testing.showMostRecentOutput" => self.show_test_output(),
            "_testing.fix" => {
                if let Some(i) = self.test_from(args) {
                    self.fix_test(i);
                }
            }
            _ => return false,
        }
        true
    }
}

pub fn view(wb: &mut Workbench, ui: &mut egui::Ui) {
    let pal = wb.pal.clone();
    let mut run = |cmd: &str| wb.actions.push(Action::Run(cmd.into(), None));
    let h = header(ui, &pal, crate::i18n::t("Testes"));
    let count = wb.testing.board.count();
    if header_button(ui, &pal, h, 0, Icon::Output, crate::i18n::t("Mostrar a saída dos testes")) {
        run("testing.showMostRecentOutput");
    }
    if header_button(ui, &pal, h, 1, Icon::Refresh, crate::i18n::t("Procurar testes de novo")) {
        run("testing.refreshTests");
    }
    if wb.testing.run.is_some() {
        if header_button(ui, &pal, h, 2, Icon::Stop, crate::i18n::t("Parar os testes")) {
            run("testing.cancelRun");
        }
    } else if count.total > 0 {
        if header_button(ui, &pal, h, 2, Icon::RunAll, crate::i18n::t("Rodar todos os testes")) {
            run("testing.runAll");
        }
        if count.failed > 0 && header_button(ui, &pal, h, 3, Icon::RunErrors, crate::i18n::t("Rodar de novo os que falharam")) {
            run("testing.reRunFailTests");
        }
    }
    let note = |ui: &mut egui::Ui, text: &str| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| ui.label(RichText::new(text).size(style::UI_FONT).color(pal.desc)));
    };
    if wb.folder.is_none() {
        note(ui, crate::i18n::t("Abra uma pasta para ver os testes dela."));
        return;
    }
    if count.total == 0 {
        if wb.testing.scanning() || wb.testing.due.is_some() || wb.testing.looked.is_none() {
            note(ui, crate::i18n::t("Procurando testes…"));
        } else {
            note(ui, crate::i18n::t("Nenhum teste encontrado nesta pasta."));
            note(ui, crate::i18n::t("O painel reconhece testes de Rust, Python (pytest e unittest), Go, Vitest, Jest e node:test."));
        }
        return;
    }
    let t = &mut wb.testing;
    egui::Frame::NONE.inner_margin(egui::Margin { left: 12, right: 12, top: 2, bottom: 6 }).show(ui, |ui| {
        let w = ui.available_width();
        let mut toggles = [(Icon::Error, crate::i18n::t("Só os que falharam"), &mut t.only_failed)];
        style::input(ui, &mut t.filter, crate::i18n::t("Filtrar testes"), egui::Id::new("testing-filter"), w, &mut toggles);
    });
    summary(ui, &pal, t, count);
    t.make_rows();
    if t.rows.is_empty() {
        note(ui, crate::i18n::t("Nenhum teste com esse filtro."));
        return;
    }
    let mut toggle: Option<(String, bool)> = None;
    let mut select = None;
    let mut goto = None;
    let mut pick = None;
    let mut action: Option<(&str, usize)> = None;
    let row_h = style::LIST_ROW_HEIGHT;
    egui::ScrollArea::vertical().id_salt("testing").auto_shrink([false, false]).show_rows(ui, row_h, t.rows.len(), |ui, range| {
        for row in &t.rows[range] {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
            super::a11y::name(&resp, egui::WidgetType::Button, row.label.clone());
            style::row_state(ui.painter(), r, &pal, t.selected == row.key, false, resp.hovered());
            if resp.has_focus() {
                ui.painter().rect_stroke(r.shrink2(vec2(4.0, 1.0)), style::RADIUS_SMALL, egui::Stroke::new(1.0_f32, pal.focus), egui::StrokeKind::Inside);
            }
            let y = r.center().y;
            let mut x = r.min.x + 12.0 + row.depth as f32 * 12.0;
            if let Some(open) = row.open {
                icons::small(ui.painter(), pos2(x + 6.0, y), if open { Icon::ChevronDown } else { Icon::ChevronRight }, pal.icon_fg);
            }
            x += 16.0;
            let over = ui.rect_contains_pointer(r) || resp.has_focus();
            let mut right = r.max.x - 10.0;
            // The buttons at the right, under the mouse.
            let mut button = |ui: &mut egui::Ui, icon: Option<Icon>, tip: &str| {
                let b = Rect::from_center_size(pos2(right - 11.0, y), vec2(20.0, 20.0));
                right -= 22.0;
                let resp = ui.interact(b, ui.id().with((&row.key, tip)), Sense::click()).on_hover_text(tip).named(format!("{tip}: {}", row.label));
                match icon {
                    Some(i) => style::tool_button(ui.painter(), b, &resp, i, &pal),
                    None => {
                        if resp.hovered() {
                            ui.painter().rect_filled(b, style::RADIUS_SMALL, pal.surface);
                        }
                        icons::paint_ai(ui.painter(), b.shrink(2.0));
                    }
                }
                resp.clicked()
            };
            if let What::Failure(i) = row.what {
                if button(ui, None, crate::i18n::t("Corrigir com a IA")) {
                    action = Some(("_testing.fix", i));
                }
                row_text(ui, x + 9.0, y, right - 4.0, &row.label, FontId::proportional(12.0), pal.test_failed);
                if resp.clicked() {
                    let it = &t.board.items[i];
                    goto = Some(it.result.at.clone().unwrap_or((it.test.file.clone(), it.test.line)));
                }
                resp.on_hover_text(&t.board.items[i].result.message);
                continue;
            }
            if over {
                if t.run.is_none() && button(ui, Some(Icon::Play), crate::i18n::t("Rodar")) {
                    pick = Some(row.tests.clone());
                }
                if let What::Test(i) = row.what {
                    if can_debug(t.board.items[i].test.kind) && button(ui, Some(Icon::DebugSmall), crate::i18n::t("Depurar")) {
                        action = Some(("testing.debugAtCursor", i));
                    }
                }
            }
            paint_state(ui, Rect::from_center_size(pos2(x + 8.0, y), vec2(15.0, 15.0)), t.state_of(&row.tests), &pal);
            x += 21.0;
            if let What::File(f) = &row.what {
                icons::file_icon(ui.painter(), pos2(x + 8.0, y), &f.file_name().unwrap_or_default().to_string_lossy(), 16.0);
                x += 21.0;
            }
            let font = FontId::proportional(style::UI_FONT);
            let w = ui.painter().layout_no_wrap(row.label.clone(), font.clone(), pal.sidebar_fg).size().x;
            row_text(ui, x, y, right - 4.0, &row.label, font, pal.sidebar_fg);
            if !row.detail.is_empty() && right - (x + w) > 40.0 {
                row_text(ui, x + w + 8.0, y, right - 4.0, &row.detail, FontId::proportional(11.5), pal.desc);
            }
            if resp.clicked() {
                select = Some(row.key.clone());
                match (&row.what, row.open) {
                    // The arrow opens and closes; the rest of a test goes to it.
                    (What::Test(i), open) => {
                        let arrow = resp.interact_pointer_pos().is_some_and(|p| p.x < r.min.x + 28.0 + row.depth as f32 * 12.0);
                        match open.filter(|_| arrow) {
                            Some(o) => toggle = Some((row.key.clone(), !o)),
                            None => goto = Some((t.board.items[*i].test.file.clone(), t.board.items[*i].test.line)),
                        }
                    }
                    (_, Some(o)) => toggle = Some((row.key.clone(), !o)),
                    _ => {}
                }
            }
        }
    });
    if let Some(k) = select {
        t.selected = k;
    }
    if let Some((k, o)) = toggle {
        t.open.insert(k, o);
        t.changed();
    }
    if let Some((cmd, i)) = action {
        let test = &t.board.items[i].test;
        let args = json!({"path": test.file.to_string_lossy(), "line": test.line});
        wb.actions.push(Action::Run(cmd.into(), Some(args)));
    }
    if let Some((f, l)) = goto {
        wb.goto_test(&f, l);
    }
    if let Some(p) = pick {
        wb.run_tests(p);
    }
}

/// How many passed and failed, with a bar.
fn summary(ui: &mut egui::Ui, pal: &Palette, t: &Testing, c: rustide_testing::Count) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let y = r.min.y + 9.0;
    let mut x = r.min.x + 14.0;
    let mut part = |state: State, n: usize| {
        paint_state(ui, Rect::from_center_size(pos2(x + 7.0, y), vec2(14.0, 14.0)), state, pal);
        let at = ui.painter().text(pos2(x + 18.0, y), Align2::LEFT_CENTER, n.to_string(), style::semibold(12.0), pal.sidebar_fg);
        x = at.max.x + 12.0;
    };
    part(State::Passed, c.passed);
    part(State::Failed, c.failed);
    if c.skipped > 0 {
        part(State::Skipped, c.skipped);
    }
    let said = match (&t.run, t.took) {
        (Some(run), _) => {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            crate::tf!("faltam {} · {} s", "{} left · {} s", c.queued, run.started.elapsed().as_secs())
        }
        (None, Some(d)) => crate::tf!("de {} · {}", "of {} · {}", c.total, duration(d.as_secs_f64() * 1000.0)),
        (None, None) => crate::tf!("de {}", "of {}", c.total),
    };
    ui.painter().text(pos2(r.max.x - 14.0, y), Align2::RIGHT_CENTER, said, FontId::proportional(12.0), pal.desc);
    let bar = Rect::from_min_max(pos2(r.min.x + 14.0, r.min.y + 20.0), pos2(r.max.x - 14.0, r.min.y + 23.0));
    ui.painter().rect_filled(bar, 1.5, pal.surface);
    let mut from = bar.min.x;
    for (n, color) in [(c.passed, pal.test_passed), (c.failed, pal.test_failed), (c.skipped, pal.desc)] {
        let to = from + bar.width() * n as f32 / c.total.max(1) as f32;
        ui.painter().rect_filled(Rect::from_min_max(pos2(from, bar.min.y), pos2(to, bar.max.y)), 1.5, color);
        from = to;
    }
}

/// The mark of a test in the margin of the editor.
pub fn paint_mark(ui: &egui::Ui, c: egui::Pos2, size: f32, s: State, hovered: bool, pal: &Palette) {
    let r = Rect::from_center_size(c, vec2(size, size));
    let run = hovered && s != State::Queued;
    if run || s == State::Unknown {
        let color: Color32 = if s == State::Failed { pal.test_failed } else { pal.debug_start };
        icons::paint_named(ui.painter(), r, "play", color);
    } else {
        paint_state(ui, r, s, pal);
    }
}
