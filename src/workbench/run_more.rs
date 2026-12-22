//! Terminal, tasks and debugger beyond the basics: finding text in the terminal, naming it and
//! choosing its shell; tasks whose errors land in Problems; restarting, running to the cursor
//! and stopping on exceptions; pinned tabs.

use super::a11y::Named;
use super::icons::Icon;
use super::quick_input::PickItem;
use super::{style, Action, Dialog, Tab, Workbench};
use eframe::egui::{self, pos2, vec2, FontId, Key, Rect, Sense, Stroke};
use regex::Regex;
use rustide_lsp::{Diagnostic, Range, Severity};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// The search box of the terminal.
#[derive(Default)]
pub struct TermFind {
    pub query: String,
    /// (line that keeps its number, first column, last column + 1)
    pub matches: Vec<(usize, usize, usize)>,
    pub at: Option<usize>,
    pub fresh: bool,
}

/// A task running in a terminal, watched for errors.
pub struct TaskWatch {
    command: String,
    cwd: PathBuf,
    pub dirty: bool,
    seen: Instant,
    files: BTreeSet<PathBuf>,
}

#[derive(Default)]
pub struct Run {
    pub find: Option<TermFind>,
    last_task: Option<Value>,
}

/// Where `query` shows in rows of text, ignoring case.
fn find_all(rows: impl Iterator<Item = (usize, String)>, query: &str) -> Vec<(usize, usize, usize)> {
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let q: Vec<char> = query.chars().map(low).collect();
    let mut out = Vec::new();
    if q.is_empty() {
        return out;
    }
    for (n, row) in rows {
        let row: Vec<char> = row.chars().map(low).collect();
        let mut i = 0;
        while i + q.len() <= row.len() {
            if row[i..i + q.len()] == q[..] {
                out.push((n, i, i + q.len()));
                i += q.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

static RUST_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(error|warning)(?:\[(\w+)\])?: (.+)$").unwrap());
static RUST_AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*--> (.+?):(\d+):(\d+)$").unwrap());
static PANIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"panicked at (.+?):(\d+):(\d+):$").unwrap());
static PARENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([^\s(][^(]*)\((\d+)(?:,(\d+))?[^)]*\)\s*:\s*(?:fatal )?(error|warning)\s*([A-Z]*\d*)\s*:\s*(.+)$").unwrap());
static COLONS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^((?:[A-Za-z]:[\\/])?[^\s:][^:]*):(\d+):(\d+)(?::| -)\s*(?:(?:fatal )?(error|warning|note|info)\b:?)?\s*([A-Z]+\d+(?::|\s))?\s*(.+)$").unwrap()
});
static PY_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*File "(.+?)", line (\d+)"#).unwrap());
static PY_ERROR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][\w.]*(?:Error|Exception|Interrupt|Exit)(?::.*)?$").unwrap());

/// Errors and warnings in what a compiler wrote: rustc and cargo, tsc, gcc and clang, MSVC, go,
/// eslint and Python tracebacks. Only of files that exist.
pub fn problems_in(text: &str, cwd: &Path) -> BTreeMap<PathBuf, Vec<Diagnostic>> {
    let mut out: BTreeMap<PathBuf, Vec<Diagnostic>> = BTreeMap::new();
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut add = |file: &str, line: &str, col: &str, severity: &str, code: &str, message: &str| {
        let path = cwd.join(file.trim().replace('\\', "/"));
        let (Ok(line), col) = (line.parse::<usize>(), col.parse::<usize>().unwrap_or(1)) else { return };
        if line == 0 || !path.is_file() {
            return;
        }
        let at = (line - 1, col.max(1) - 1);
        let d = Diagnostic {
            range: Range { start: at, end: at },
            severity: if severity == "warning" { Severity::Warning } else { Severity::Error },
            message: message.trim().to_string(),
            source: "task".into(),
            code: code.trim_matches([':', ' ']).to_string(),
            raw: Value::Null,
        };
        let list = out.entry(path.components().collect()).or_default();
        if !list.iter().any(|x| x.range == d.range && x.message == d.message) {
            list.push(d);
        }
    };
    let mut head: Option<(usize, String, String, String)> = None;
    let mut py: Option<(String, String)> = None;
    for (i, l) in lines.iter().enumerate() {
        let c = |c: &regex::Captures, n: usize| c.get(n).map(|m| m.as_str().to_string()).unwrap_or_default();
        if let Some(m) = RUST_AT.captures(l) {
            if let Some((_, sev, code, msg)) = head.take().filter(|h| i - h.0 <= 4) {
                add(&c(&m, 1), &c(&m, 2), &c(&m, 3), &sev, &code, &msg);
            }
        } else if let Some(m) = RUST_HEAD.captures(l) {
            head = Some((i, c(&m, 1), c(&m, 2), c(&m, 3)));
        } else if let Some(m) = PANIC.captures(l) {
            add(&c(&m, 1), &c(&m, 2), &c(&m, 3), "error", "panic", lines.get(i + 1).unwrap_or(&""));
        } else if let Some(m) = PARENS.captures(l) {
            add(&c(&m, 1), &c(&m, 2), &c(&m, 3), &c(&m, 4), &c(&m, 5), &c(&m, 6));
        } else if let Some(m) = PY_FILE.captures(l) {
            // The last one named is where it happened.
            py = Some((c(&m, 1), c(&m, 2)));
        } else if let Some((f, n)) = py.take_if(|_| PY_ERROR.is_match(l)) {
            add(&f, &n, "1", "error", "", l);
        } else if let Some(m) = COLONS.captures(l) {
            let sev = c(&m, 4);
            if sev != "note" && sev != "info" {
                add(&c(&m, 1), &c(&m, 2), &c(&m, 3), &sev, &c(&m, 5), &c(&m, 6));
            }
        }
    }
    out
}

/// Text of a terminal with the rows a long line was cut into put back together.
fn unwrapped(s: &rustide_terminal::screen::Screen) -> String {
    let mut out = String::new();
    for i in 0..s.total_lines() {
        let row: String = s.line_at(i).iter().map(|c| c.ch).collect();
        out.push_str(&row);
        // A row used to its last column goes on in the next.
        if row.chars().count() < s.cols || row.ends_with([' ', '\0']) {
            out.push('\n');
        }
    }
    out
}

/// One argument of a task, in quotes when the shell would split it.
pub(super) fn quoted(a: &str) -> String {
    if a.contains([' ', '\t']) && !a.starts_with(['"', '\'']) {
        format!("\"{a}\"")
    } else {
        a.to_string()
    }
}

/// Label, command line, folder and whether it builds (and is the default one).
struct Task {
    label: String,
    command: String,
    cwd: Option<PathBuf>,
    build: bool,
    default: bool,
}

/// A task of `tasks.json`, with its variables already filled in.
fn task_from_json(t: &Value, wsl: bool) -> Option<Task> {
    let os = if wsl {
        "linux"
    } else if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    };
    // What the system's own section says comes first.
    let get = |k: &str| if t[os][k].is_null() { &t[k] } else { &t[os][k] };
    let word = |v: &Value| v.as_str().or(v["value"].as_str()).unwrap_or("").to_string();
    let mut command = match t["type"].as_str() {
        Some("npm") => format!("npm run {}", t["script"].as_str()?),
        Some("cargo") => format!("cargo {}", word(get("command"))),
        _ => word(get("command")),
    };
    for a in get("args").as_array().into_iter().flatten() {
        command.push(' ');
        command.push_str(&quoted(&word(a)));
    }
    if command.trim().is_empty() {
        return None;
    }
    Some(Task {
        label: t["label"].as_str().unwrap_or(&command).to_string(),
        cwd: get("options")["cwd"].as_str().map(PathBuf::from),
        build: t["group"] == "build" || t["group"]["kind"] == "build",
        default: t["group"]["isDefault"] == true,
        command,
    })
}

/// The expression under a column: a name with what it hangs from (`a.b`, `self->x`, `m::X`).
pub fn expression_at(line: &str, col: usize) -> Option<String> {
    let c: Vec<char> = line.chars().collect();
    let word = |i: usize| c.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_');
    if !word(col) {
        return None;
    }
    let mut b = col;
    while word(b) {
        b += 1;
    }
    let mut a = col;
    loop {
        while a > 0 && word(a - 1) {
            a -= 1;
        }
        let step = if a >= 2 && c[a - 1] == '.' && word(a - 2) {
            1
        } else if a >= 3 && (c[a - 2..a] == [':', ':'] || c[a - 2..a] == ['-', '>']) && word(a - 3) {
            2
        } else {
            break;
        };
        a -= step;
    }
    Some(c[a..b].iter().collect()).filter(|s: &String| !s.starts_with(|c: char| c.is_ascii_digit()))
}

impl Workbench {
    /// Runs the command if it is one of this module's.
    pub fn run_more_command(&mut self, cmd: &str, args: &Option<Value>) -> bool {
        match cmd {
            "workbench.action.terminal.focusFind" => {
                let picked = self.terminals.get(self.active_terminal).and_then(|t| {
                    let (a, b) = t.selection.filter(|(a, b)| a != b && a.0 == b.0)?;
                    Some(t.term.screen.lock().unwrap().text_between(a, b))
                });
                let query = picked.or(self.run.find.take().map(|f| f.query)).unwrap_or_default();
                self.run.find = Some(TermFind { query, fresh: true, ..Default::default() });
            }
            "workbench.action.terminal.rename" => {
                if let Some(t) = self.terminals.get(self.active_terminal) {
                    self.dialog = Some(Dialog::Input {
                        title: crate::i18n::t("Nome do terminal").into(),
                        value: t.name.clone().unwrap_or_default(),
                        action: "termRename".into(),
                        target: PathBuf::new(),
                    });
                }
            }
            "workbench.action.terminal.newWithProfile" => {
                if let Some(p) = args.as_ref().and_then(|a| a.as_array()) {
                    let word = |v: &Value| v.as_str().unwrap_or("").to_string();
                    self.new_terminal_with(&word(&p[0]), &p[1..].iter().map(word).collect::<Vec<_>>(), &[], None);
                    return true;
                }
                let items = rustide_terminal::profiles()
                    .into_iter()
                    .map(|(name, shell, args)| {
                        let line: Vec<Value> = std::iter::once(&shell).chain(&args).map(|s| json!(s)).collect();
                        PickItem { label: name, detail: shell, action: Action::Run(cmd.into(), Some(Value::Array(line))) }
                    })
                    .collect();
                self.open_picker(crate::i18n::t("Escolha o programa do terminal"), items);
            }
            "workbench.action.tasks.runTask" | "workbench.action.tasks.build" => self.choose_task(cmd.ends_with("build")),
            "workbench.action.tasks.reRunTask" => match self.run.last_task.clone() {
                Some(t) => self.start_task(&t),
                None => self.choose_task(false),
            },
            "_rustide.startTask" => {
                if let Some(t) = args {
                    self.start_task(t);
                }
            }
            "workbench.action.debug.restart" => {
                let Some(cfg) = self.debug.last_config.clone() else {
                    self.start_debugging(None);
                    return true;
                };
                if let Some(mut c) = self.debug.client.take().filter(|c| c.state != rustide_dap::State::Ended) {
                    c.disconnect();
                }
                self.debug.frames.clear();
                self.start_debugging(Some(cfg));
            }
            "editor.debug.action.runToCursor" => {
                let at = self.active_doc().and_then(|d| Some((d.path.clone()?, d.ed.primary().head.line)));
                if !self.debug.stopped() {
                    self.status(crate::i18n::t("Isto funciona com o programa parado no depurador"));
                } else if let (Some((path, line)), Some(c)) = (at, self.debug.client.as_mut()) {
                    let mut lines = self.debug.breakpoints.get(&path).cloned().unwrap_or_default();
                    lines.insert(line);
                    c.set_breakpoints(&path, &lines.into_iter().collect::<Vec<_>>());
                    c.continue_();
                    self.debug.run_to = Some(path);
                }
            }
            "workbench.debug.viewlet.action.removeAllBreakpoints" => {
                for (p, lines) in std::mem::take(&mut self.debug.breakpoints) {
                    if let Some(c) = self.debug.client.as_mut() {
                        c.set_breakpoints(&p, &[]);
                    }
                    for l in lines {
                        self.debug.bp_options.remove(&(p.clone(), l));
                    }
                }
            }
            "workbench.action.pinEditor" | "workbench.action.unpinEditor" => {
                let at = |k: &str| args.as_ref().and_then(|a| a[k].as_u64()).map(|v| v as usize);
                let gi = at("group").unwrap_or(self.active_group);
                let Some(g) = self.groups.get_mut(gi) else { return true };
                let ti = at("tab").unwrap_or(g.active);
                let Some(tab) = g.tabs.get(ti).cloned() else { return true };
                g.pinned.retain(|t| *t != tab);
                if cmd.ends_with("pinEditor") && !cmd.contains("unpin") {
                    g.pinned.push(tab);
                    if g.preview == Some(ti) {
                        g.preview = None;
                    }
                }
                g.settle_pins();
            }
            _ => return false,
        }
        true
    }

    fn choose_task(&mut self, build: bool) {
        let Some(f) = self.folder.clone() else {
            self.status(crate::i18n::t("Abra uma pasta para rodar tarefas."));
            return;
        };
        let file = self.active_doc().and_then(|d| d.path.clone());
        let mut tasks: Vec<Task> = Vec::new();
        let wsl = self.far_place().is_some();
        if let Ok(t) = std::fs::read_to_string(f.join(".vscode").join("tasks.json")) {
            match rustide_config::jsonc::parse(&t) {
                Ok(v) => {
                    let v = rustide_dap::substitute(&v, &f, file.as_deref());
                    tasks.extend(v["tasks"].as_array().into_iter().flatten().filter_map(|t| task_from_json(t, wsl)));
                }
                Err(e) => self.notify(super::Severity::Error, &crate::tf!("O tasks.json tem um erro: {e}", "tasks.json has an error: {e}")),
            }
        }
        let found = |label: &str, command: &str, build| Task { label: label.into(), command: command.into(), cwd: None, build, default: false };
        if f.join("Cargo.toml").exists() {
            tasks.push(found("cargo: build", "cargo build", true));
            tasks.push(found("cargo: check", "cargo check", true));
            tasks.push(found("cargo: test", "cargo test", false));
            tasks.push(found("cargo: run", "cargo run", false));
        }
        if let Some(v) = std::fs::read_to_string(f.join("package.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            for (k, _) in v["scripts"].as_object().into_iter().flatten() {
                tasks.push(found(&format!("npm: {k}"), &format!("npm run {k}"), k == "build"));
            }
        }
        tasks.retain(|t| !build || t.build);
        if tasks.is_empty() {
            self.status(crate::i18n::t("Nenhuma tarefa. Crie .vscode/tasks.json para configurar tarefas."));
            return;
        }
        let value = |t: &Task| json!({ "label": t.label, "command": t.command, "cwd": t.cwd.as_ref().map(|c| f.join(c)).unwrap_or(f.clone()) });
        if let Some(t) = tasks.iter().find(|t| build && t.default) {
            let v = value(t);
            self.start_task(&v);
            return;
        }
        let items = tasks
            .iter()
            .map(|t| PickItem { label: t.label.clone(), detail: t.command.clone(), action: Action::Run("_rustide.startTask".into(), Some(value(t))) })
            .collect();
        self.open_picker(if build { crate::i18n::t("Escolha a tarefa de build") } else { crate::i18n::t("Escolha a tarefa") }, items);
    }

    pub(super) fn start_task(&mut self, t: &Value) {
        let (Some(command), Some(cwd)) = (t["command"].as_str(), t["cwd"].as_str().map(PathBuf::from)) else { return };
        // What the last task found is about to be found again, or not.
        for w in self.terminals.iter_mut().filter_map(|t| t.task.take()).collect::<Vec<_>>() {
            for f in w.files {
                self.set_diagnostics(&f, "task", Vec::new());
            }
        }
        self.run.last_task = Some(t.clone());
        let n = self.terminals.len();
        // As it is going to appear in the terminal.
        let command = &rustide_rpc::remote::place(&cwd).map_or(command.to_string(), |p| rustide_rpc::remote::localize(command, &p.host));
        self.run_in_terminal(command, Some(cwd.clone()));
        if self.terminals.len() > n {
            let tab = self.terminals.last_mut().unwrap();
            tab.name = t["label"].as_str().map(String::from);
            tab.task = Some(TaskWatch { command: command.into(), cwd, dirty: true, seen: Instant::now(), files: BTreeSet::new() });
        }
    }

    pub fn run_tick(&mut self, ctx: &egui::Context) {
        let mut news = Vec::new();
        for t in &mut self.terminals {
            let Some(w) = t.task.as_mut().filter(|w| w.dirty) else { continue };
            if w.seen.elapsed() < Duration::from_millis(400) {
                ctx.request_repaint_after(Duration::from_millis(400));
                continue;
            }
            (w.dirty, w.seen) = (false, Instant::now());
            let text = unwrapped(&t.term.screen.lock().unwrap());
            // Run again in the same terminal, only the last run counts.
            let from = text.rfind(&w.command).unwrap_or(0);
            let mut found = problems_in(&text[from..], &w.cwd);
            let now: BTreeSet<PathBuf> = found.keys().cloned().collect();
            for gone in w.files.difference(&now) {
                found.insert(gone.clone(), Vec::new());
            }
            w.files = now;
            news.push(found);
        }
        for (path, list) in news.into_iter().flatten() {
            self.set_diagnostics(&path, "task", list);
        }
    }

    /// The value of what the mouse rests on, from the program stopped in the debugger.
    pub fn debug_hover(&mut self, id: u64, p: rustide_text::Position) {
        if !self.debug.stopped() {
            return;
        }
        let Some(e) = self.docs.get(&id).and_then(|d| expression_at(&d.ed.model.line(p.line), p.col)) else { return };
        let frame = self.debug.frames.get(self.debug.current_frame).map(|f| f.id);
        if let Some(c) = self.debug.client.as_mut() {
            c.evaluate_hover(&e, frame);
        }
    }
}

impl super::Group {
    /// Pinned tabs come first, in the order they were pinned; the active one stays active.
    pub fn settle_pins(&mut self) {
        let Self { tabs, pinned, active, preview, .. } = self;
        pinned.retain(|p| tabs.contains(p));
        if pinned.is_empty() || tabs[..pinned.len()].iter().all(|t| pinned.contains(t)) {
            return;
        }
        let (on, seen) = (tabs.get(*active).cloned(), preview.and_then(|p| tabs.get(p).cloned()));
        tabs.sort_by_key(|t| !pinned.contains(t));
        let find = |t: Option<Tab>| t.and_then(|t| tabs.iter().position(|x| *x == t));
        *active = find(on).unwrap_or(0);
        *preview = find(seen);
    }

    pub fn is_pinned(&self, ti: usize) -> bool {
        self.tabs.get(ti).is_some_and(|t| self.pinned.contains(t))
    }
}

/// The search box over the terminal: Enter goes up to older text, Shift+Enter comes back.
pub fn term_find(wb: &mut Workbench, ui: &mut egui::Ui, body: Rect) {
    let Some(mut f) = wb.run.find.take() else { return };
    let pal = wb.pal.clone();
    let Some(tab) = wb.terminals.get_mut(wb.active_terminal) else { return };
    let (w, mut close, mut step) = (330.0f32.min(body.width() - 20.0), false, 0i32);
    let mut changed = f.fresh;
    let at = pos2(body.max.x - w - 18.0, body.min.y + 4.0);
    egui::Area::new(egui::Id::new("term-find")).fixed_pos(at).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        let frame = egui::Frame::NONE.fill(pal.widget_bg).stroke(Stroke::new(1.0_f32, pal.widget_border)).corner_radius(style::RADIUS_LARGE);
        frame.shadow(ui.style().visuals.popup_shadow).show(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
            let field = Rect::from_min_max(pos2(r.min.x + 8.0, r.min.y + 5.0), pos2(r.max.x - 150.0, r.max.y - 5.0));
            let id = egui::Id::new("term-find-text");
            let edit = egui::TextEdit::singleline(&mut f.query).id(id).hint_text(crate::i18n::t("Localizar no terminal")).vertical_align(egui::Align::Center);
            let resp = ui.put(field, edit);
            super::a11y::name(&resp, egui::WidgetType::TextEdit, crate::i18n::t("Localizar no terminal"));
            changed |= resp.changed();
            if f.fresh {
                resp.request_focus();
            }
            if resp.has_focus() || resp.lost_focus() {
                ui.input_mut(|i| {
                    if i.consume_key(egui::Modifiers::NONE, Key::Escape) {
                        close = true;
                    } else if i.consume_key(egui::Modifiers::SHIFT, Key::Enter) {
                        step = 1;
                    } else if i.consume_key(egui::Modifiers::NONE, Key::Enter) {
                        step = -1;
                    }
                });
                if step != 0 {
                    resp.request_focus();
                }
            }
            let n = f.matches.len();
            let count = match f.at {
                Some(i) if n > 0 => crate::tf!("{} de {n}", "{} of {n}", i + 1),
                _ if f.query.is_empty() => String::new(),
                _ => crate::i18n::t("Nada").to_string(),
            };
            ui.painter().text(pos2(field.max.x + 8.0, r.center().y), egui::Align2::LEFT_CENTER, count, FontId::proportional(12.0), pal.desc);
            for (k, icon, tip) in
                [(0, Icon::Close, crate::i18n::t("Fechar")), (1, Icon::ArrowDown, crate::i18n::t("Próximo")), (2, Icon::ArrowUp, crate::i18n::t("Anterior"))]
            {
                let b = Rect::from_center_size(pos2(r.max.x - 18.0 - k as f32 * 24.0, r.center().y), vec2(22.0, 22.0));
                let resp = ui.interact(b, ui.id().with(("term-find", k)), Sense::click()).on_hover_text(tip).named(tip);
                style::tool_button(ui.painter(), b, &resp, icon, &pal);
                if resp.clicked() {
                    match k {
                        0 => close = true,
                        1 => step = 1,
                        _ => step = -1,
                    }
                }
            }
        });
    });
    f.fresh = false;
    if close {
        wb.terminal_focus_request = true;
        return;
    }
    let s = tab.term.screen.lock().unwrap();
    let before = f.at.and_then(|i| f.matches.get(i).copied());
    let rows = (0..s.total_lines()).map(|i| (s.dropped + i, s.line_at(i).iter().map(|c| c.ch).collect::<String>()));
    f.matches = find_all(rows, &f.query);
    let n = f.matches.len();
    // New text keeps coming: the marked match is found again by where it is.
    f.at = if n == 0 {
        None
    } else if changed {
        Some(n - 1)
    } else {
        Some(before.and_then(|b| f.matches.iter().position(|m| *m == b)).unwrap_or(n - 1))
    };
    if step != 0 && n > 0 {
        f.at = f.at.map(|i| (i as i32 + step).rem_euclid(n as i32) as usize);
    }
    if let (true, Some(m)) = (changed || step != 0, f.at.map(|i| f.matches[i])) {
        let line = m.0 - s.dropped;
        let first = s.total_lines() - s.rows - tab.scroll_offset.min(s.scrollback.len());
        if !(first..first + s.rows).contains(&line) {
            tab.scroll_offset = (s.total_lines() - s.rows).saturating_sub(line.saturating_sub(s.rows / 2)).min(s.scrollback.len());
        }
        ui.ctx().request_repaint();
    }
    drop(s);
    wb.run.find = Some(f);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compilers_are_understood() {
        let dir = std::env::temp_dir().join(format!("rustide-matchers-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        for f in ["src/main.rs", "src/app.ts", "a.c", "main.go", "x.py"] {
            std::fs::write(dir.join(f), "x\n").unwrap();
        }
        let out = "\
   Compiling demo v0.1.0
error[E0308]: mismatched types
 --> src\\main.rs:3:5
  |
warning: unused variable: `x`
  --> src/main.rs:7:9
error: could not compile `demo`
thread 'main' panicked at src/main.rs:9:1:
deu ruim
src/app.ts(4,7): error TS2322: Type 'string' is not assignable to type 'number'.
src/app.ts:5:1 - error TS1005: ';' expected.
a.c:2:3: warning: unused variable 'y' [-Wunused-variable]
a.c:2:3: note: declared here
./main.go:8:2: undefined: foo
nada.c:1:1: error: this file is not here
12:30:15: started
Traceback (most recent call last):
  File \"outro.py\", line 1, in <module>
  File \"x.py\", line 12, in f
ValueError: valor errado
";
        let p = problems_in(out, &dir);
        let get = |f: &str| -> Vec<(usize, usize, bool, String, String)> {
            let path: PathBuf = dir.join(f).components().collect();
            let list = p.get(&path).cloned().unwrap_or_default();
            list.into_iter().map(|d| (d.range.start.0, d.range.start.1, d.severity == Severity::Error, d.code, d.message)).collect()
        };
        assert_eq!(
            get("src/main.rs"),
            [
                (2, 4, true, "E0308".into(), "mismatched types".into()),
                (6, 8, false, "".into(), "unused variable: `x`".into()),
                (8, 0, true, "panic".into(), "deu ruim".into())
            ]
        );
        assert_eq!(
            get("src/app.ts"),
            [(3, 6, true, "TS2322".into(), "Type 'string' is not assignable to type 'number'.".into()), (4, 0, true, "TS1005".into(), "';' expected.".into())]
        );
        assert_eq!(get("a.c"), [(1, 2, false, "".into(), "unused variable 'y' [-Wunused-variable]".into())]);
        assert_eq!(get("main.go"), [(7, 1, true, "".into(), "undefined: foo".into())]);
        assert_eq!(get("x.py"), [(11, 0, true, "".into(), "ValueError: valor errado".into())]);
        assert_eq!(p.len(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_rows_come_back_together() {
        let mut s = rustide_terminal::screen::Screen::new(10, 4, 100);
        for (i, c) in "abcdefghijkl".chars().enumerate() {
            s.lines[i / 10][i % 10].ch = c;
        }
        assert_eq!(unwrapped(&s).lines().next().unwrap().trim_end(), "abcdefghijkl");
    }

    #[test]
    fn tasks_expressions_and_search() {
        let t = task_from_json(
            &json!({"label": "x", "command": "cc", "args": ["a b.c", "-O2", {"value": "z"}], "group": {"kind": "build", "isDefault": true}}),
            false,
        );
        let t = t.unwrap();
        assert_eq!((t.command.as_str(), t.build, t.default), ("cc \"a b.c\" -O2 z", true, true));
        assert_eq!(task_from_json(&json!({"type": "npm", "script": "dev"}), false).unwrap().command, "npm run dev");
        assert!(task_from_json(&json!({"label": "vazia"}), false).is_none());
        let own = json!({"command": "x", "windows": {"command": "x.exe"}, "linux": {"command": "./x"}});
        assert_eq!(task_from_json(&own, true).unwrap().command, "./x");

        assert_eq!(expression_at("  x = self.a.bc + 1;", 13).as_deref(), Some("self.a.bc"));
        assert_eq!(expression_at("p->next", 4).as_deref(), Some("p->next"));
        assert_eq!(expression_at("a + 12", 4), None);
        assert_eq!(expression_at("a + b", 2), None);

        let rows = ["Erro: ERRO", "nada", "erroerro"].iter().enumerate().map(|(i, s)| (i + 5, s.to_string()));
        assert_eq!(find_all(rows, "erro"), [(5, 0, 4), (5, 6, 10), (7, 0, 4), (7, 4, 8)]);
    }

    #[test]
    fn pinned_tabs_come_first() {
        let mut g = super::super::Group { tabs: vec![Tab::Doc(1), Tab::Doc(2), Tab::Doc(3)], active: 1, preview: Some(0), ..Default::default() };
        g.pinned = vec![Tab::Doc(3)];
        g.settle_pins();
        assert_eq!(g.tabs, [Tab::Doc(3), Tab::Doc(1), Tab::Doc(2)]);
        assert_eq!((g.active, g.preview), (2, Some(1)));
        g.tabs.remove(0);
        g.settle_pins();
        assert!(g.pinned.is_empty());
    }
}
