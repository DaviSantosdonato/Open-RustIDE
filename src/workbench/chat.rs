//! The chat with Claude Code or Codex, in the bar opposite the side bar. The assistant is the
//! program installed on this computer (`crates/ai`); this file keeps the conversation, builds
//! what goes along with each message and keeps the history. `chat_view.rs` draws it.

use super::{Action, Workbench};
use rustide_ai::{Agent, Answer, Ask, Event, Failure, Kind, Mode, Model, Options, Provider, Status, Tool};
use rustide_config::paths;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Conversations kept on disk, for all folders.
const KEPT: usize = 200;
/// Lines of a selection that go along with a message; the assistant can read the rest.
const SELECTION_LINES: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// What the person wrote, and the names of what went along.
    User {
        text: String,
        with: Vec<String>,
    },
    Text {
        id: String,
        text: String,
    },
    Tool(Tool),
    Note(String),
    Error(String),
    /// The assistant is not signed in.
    Login,
    /// The assistant is not installed.
    Missing,
}

/// A request of the assistant and what the person filled in so far.
pub struct Asked {
    pub ask: Ask,
    pub replies: Vec<String>,
}

#[derive(Default)]
pub struct Chat {
    pub visible: bool,
    pub width: f32,
    pub entries: Vec<Entry>,
    /// Height of each entry at a width, so the ones out of sight are not laid out.
    pub heights: Vec<(f32, f32)>,
    pub open_tools: std::collections::HashSet<String>,
    pub asked: Vec<Asked>,
    pub input: String,
    pub focus: bool,
    pub composer: f32,
    /// Files attached by hand, besides the one in the editor.
    pub files: Vec<PathBuf>,
    /// The person took the active file out of the next message.
    pub without_active: bool,
    pub busy: Option<Instant>,
    pub using: String,
    pub mode: Mode,
    pub prefs: Prefs,
    /// A message waiting for the person to trust the folder.
    pub untrusted: Option<String>,
    /// The window, to wake it when the assistant says something.
    pub ctx: eframe::egui::Context,
    agent: Option<Agent>,
    session: Option<String>,
    folder: Option<PathBuf>,
    /// File name of this conversation in the history.
    saved_as: Option<String>,
    loaded: bool,
}

/// Choices that outlive the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prefs {
    pub provider: Provider,
    /// Model chosen for each assistant, by its id.
    pub model: BTreeMap<String, String>,
    pub models: BTreeMap<String, Vec<Model>>,
    /// Folders where the assistant may start.
    pub trusted: Vec<PathBuf>,
}

impl Prefs {
    fn from_json(v: &Value) -> Prefs {
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        let model = |m: &Value| Model { id: s(&m["id"]), name: s(&m["name"]), detail: s(&m["detail"]) };
        Prefs {
            provider: Provider::from_id(v["provider"].as_str().unwrap_or("")).unwrap_or_default(),
            model: v["model"].as_object().into_iter().flatten().filter_map(|(k, m)| Some((k.clone(), m.as_str()?.to_string()))).collect(),
            models: v["models"].as_object().into_iter().flatten().map(|(k, l)| (k.clone(), l.as_array().into_iter().flatten().map(model).collect())).collect(),
            trusted: v["trusted"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(PathBuf::from)).collect(),
        }
    }

    fn to_json(&self) -> Value {
        let list = |l: &Vec<Model>| l.iter().map(|m| json!({"id": m.id, "name": m.name, "detail": m.detail})).collect::<Vec<_>>();
        json!({
            "provider": self.provider.id(),
            "model": self.model,
            "models": self.models.iter().map(|(k, l)| (k.clone(), json!(list(l)))).collect::<serde_json::Map<_, _>>(),
            "trusted": self.trusted.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        })
    }
}

fn dir() -> PathBuf {
    paths::user_data_dir().join("User").join("chat")
}

fn write_json(path: &Path, v: &Value) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(path, v.to_string());
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

impl Chat {
    pub fn new(ctx: &eframe::egui::Context) -> Chat {
        Chat { ctx: ctx.clone(), ..Default::default() }
    }

    /// Reads the choices the first time they are needed.
    pub fn load(&mut self) {
        if !std::mem::replace(&mut self.loaded, true) {
            self.prefs = read_json(&dir().join("prefs.json")).map(|v| Prefs::from_json(&v)).unwrap_or_default();
        }
    }

    /// A made-up conversation for screenshots of the interface (`--screenshot ... chat`).
    pub fn show_example(&mut self) {
        self.visible = true;
        let tool = |id: &str, kind, subject: &str, diff: &str, status| Tool {
            id: id.into(),
            kind,
            name: String::new(),
            subject: subject.into(),
            diff: diff.into(),
            output: String::new(),
            status,
        };
        let change = "-    pub fn title(&self) -> String {\n+    /// O nome do arquivo, ou o do rascunho.\n+    pub fn title(&self) -> String {\n";
        self.push(Entry::User { text: "Documente a função title e rode os testes".into(), with: vec!["document.rs:210-218".into()] });
        self.push(Entry::Text { id: "a".into(), text: "Vou ler o arquivo e escrever a documentação de `title`:\n\n```rust\n/// O nome do arquivo.\npub fn title(&self) -> String\n```\n\n- fica **igual** ao resto do arquivo\n- nada muda no comportamento".into() });
        self.push(Entry::Tool(tool("1", Kind::Read, "src/workbench/document.rs", "", Status::Ok)));
        self.push(Entry::Tool(tool("2", Kind::Edit, "src/workbench/document.rs", change, Status::Running)));
        let ask = Ask {
            id: "p".into(),
            tool: tool("2", Kind::Edit, "src/workbench/document.rs", change, Status::Running),
            reason: String::new(),
            questions: vec![],
            remember: true,
        };
        self.asked.push(Asked { ask, replies: vec![] });
        self.busy = Some(Instant::now());
        self.using = "Sonnet".into();
    }

    fn save_prefs(&self) {
        write_json(&dir().join("prefs.json"), &self.prefs.to_json());
    }

    pub fn push(&mut self, e: Entry) {
        self.entries.push(e);
        self.heights.push((0.0, 0.0));
    }

    /// Marks an entry to be measured again.
    fn changed(&mut self, i: usize) {
        if let Some(h) = self.heights.get_mut(i) {
            *h = (0.0, 0.0);
        }
    }

    /// Ends this conversation and starts an empty one; the old one stays in the history.
    pub fn reset(&mut self) {
        self.agent = None;
        self.session = None;
        self.saved_as = None;
        self.busy = None;
        self.untrusted = None;
        self.using.clear();
        self.entries.clear();
        self.heights.clear();
        self.open_tools.clear();
        self.asked.clear();
    }

    /// The name of the model for the button under the message.
    pub fn model_label(&self) -> String {
        let p = self.prefs.provider.id();
        let known = self.prefs.models.get(p);
        let name = |id: &str| known.into_iter().flatten().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_else(|| id.to_string());
        match self.prefs.model.get(p) {
            Some(id) => name(id),
            None if !self.using.is_empty() => name(&self.using),
            None => self.prefs.provider.name().into(),
        }
    }

    /// Takes what the assistant said into the conversation. Returns lines for the log and whether
    /// the turn ended.
    pub fn take(&mut self, events: Vec<Event>) -> (Vec<String>, bool) {
        let (mut log, mut ended) = (Vec::new(), false);
        for e in events {
            match e {
                Event::Models(l) => {
                    if !l.is_empty() {
                        self.prefs.models.insert(self.prefs.provider.id().into(), l);
                        self.save_prefs();
                    }
                }
                Event::Using(m) => self.using = m,
                Event::Switched { from, to } => self.push(Entry::Note(crate::tf!(
                    "O modelo {from}, da sua configuração, não está disponível nesta conta. Usando {to}.",
                    "The model {from}, from your settings, is not available to this account. Using {to}."
                ))),
                Event::Session(s) => self.session = Some(s),
                Event::Text { id, more } => match self.text_at(&id) {
                    Some(i) => {
                        if let Entry::Text { text, .. } = &mut self.entries[i] {
                            text.push_str(&more);
                        }
                        self.changed(i);
                    }
                    None => self.push(Entry::Text { id, text: more }),
                },
                Event::TextDone { id, text: whole } => match self.text_at(&id) {
                    Some(i) => {
                        self.entries[i] = Entry::Text { id, text: whole };
                        self.changed(i);
                    }
                    None if !whole.trim().is_empty() => self.push(Entry::Text { id, text: whole }),
                    None => {}
                },
                Event::Thinking => {}
                Event::Tool(t) => match self.entries.iter().rposition(|e| matches!(e, Entry::Tool(o) if o.id == t.id)) {
                    Some(i) => {
                        self.entries[i] = Entry::Tool(t);
                        self.changed(i);
                    }
                    None => self.push(Entry::Tool(t)),
                },
                Event::Ask(ask) => {
                    let replies = vec![String::new(); ask.questions.len()];
                    self.asked.push(Asked { ask, replies });
                }
                Event::AskGone(id) => self.asked.retain(|a| a.ask.id != id),
                Event::Done(fail) => {
                    self.settle();
                    self.fail(fail);
                    ended = true;
                }
                Event::Log(l) => log.push(l),
                Event::Exited(tail) => {
                    self.agent = None;
                    if self.busy.is_some() {
                        self.settle();
                        let name = self.prefs.provider.name();
                        let what = crate::tf!("O {name} fechou antes de terminar.", "{name} closed before finishing.");
                        self.push(Entry::Error(if tail.is_empty() { what } else { format!("{what}\n{tail}") }));
                        ended = true;
                    }
                }
            }
        }
        (log, ended)
    }

    fn text_at(&self, id: &str) -> Option<usize> {
        // Ids start over when the process does, so only this turn counts.
        let from = self.entries.iter().rposition(|e| matches!(e, Entry::User { .. })).unwrap_or(0);
        (from..self.entries.len()).rev().find(|&i| matches!(&self.entries[i], Entry::Text { id: o, .. } if o == id))
    }

    fn fail(&mut self, f: Option<Failure>) {
        match f {
            Some(Failure::Login) => {
                // The next message starts the assistant again, which reads the new sign-in.
                self.agent = None;
                self.push(Entry::Login);
            }
            Some(Failure::Said(s)) => self.push(Entry::Error(s)),
            None => {}
        }
    }

    /// The turn is over: nothing is running or waiting any more.
    fn settle(&mut self) {
        self.busy = None;
        self.asked.clear();
        for i in 0..self.entries.len() {
            if let Entry::Tool(t) = &mut self.entries[i] {
                if t.status == Status::Running {
                    t.status = Status::Failed;
                    self.changed(i);
                }
            }
        }
    }

    /// The conversation as it goes to disk.
    fn to_json(&self) -> Value {
        let entries: Vec<Value> = self.entries.iter().filter_map(entry_json).collect();
        json!({
            "folder": self.folder.as_ref().map(|f| f.to_string_lossy()),
            "provider": self.prefs.provider.id(),
            "session": self.session,
            "title": self.title(),
            "entries": entries,
        })
    }

    fn title(&self) -> String {
        let first = self.entries.iter().find_map(|e| if let Entry::User { text, .. } = e { Some(text.as_str()) } else { None }).unwrap_or("");
        first.lines().next().unwrap_or("").chars().take(80).collect()
    }

    fn save(&mut self) {
        if self.session.is_none() || self.entries.is_empty() {
            return;
        }
        let name = self.saved_as.get_or_insert_with(|| {
            let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            format!("{ms}.json")
        });
        let file = dir().join(name);
        write_json(&file, &self.to_json());
        let old = history_files();
        for f in old.iter().skip(KEPT) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// Opens a conversation of the history, ready to go on.
    fn restore(&mut self, file: &str) -> bool {
        // Only names this app gives: digits and `.json`.
        let plain = file.strip_suffix(".json").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let Some(v) = plain.then(|| read_json(&dir().join(file))).flatten() else { return false };
        self.reset();
        self.prefs.provider = Provider::from_id(v["provider"].as_str().unwrap_or("")).unwrap_or_default();
        self.session = v["session"].as_str().map(String::from);
        self.saved_as = Some(file.into());
        for e in v["entries"].as_array().into_iter().flatten().filter_map(entry_from) {
            self.push(e);
        }
        true
    }
}

fn kind_id(k: Kind) -> &'static str {
    match k {
        Kind::Read => "read",
        Kind::Edit => "edit",
        Kind::Run => "run",
        Kind::Search => "search",
        Kind::Web => "web",
        Kind::Task => "task",
        Kind::Other => "other",
    }
}

fn entry_json(e: &Entry) -> Option<Value> {
    Some(match e {
        Entry::User { text, with } => json!({"user": text, "with": with}),
        Entry::Text { text, .. } => json!({"text": text}),
        Entry::Tool(t) => {
            json!({"tool": t.name, "kind": kind_id(t.kind), "subject": t.subject, "diff": t.diff, "output": t.output, "ok": t.status == Status::Ok})
        }
        Entry::Note(n) => json!({"note": n}),
        Entry::Error(n) => json!({"error": n}),
        Entry::Login | Entry::Missing => return None,
    })
}

fn entry_from(v: &Value) -> Option<Entry> {
    let s = |k: &str| v[k].as_str().map(String::from);
    if let Some(text) = s("user") {
        let with = v["with"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(String::from)).collect();
        return Some(Entry::User { text, with });
    }
    if let Some(name) = s("tool") {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let kinds = [Kind::Read, Kind::Edit, Kind::Run, Kind::Search, Kind::Web, Kind::Task];
        return Some(Entry::Tool(Tool {
            id: format!("old-{n}"),
            kind: kinds.into_iter().find(|k| v["kind"] == kind_id(*k)).unwrap_or(Kind::Other),
            name,
            subject: s("subject").unwrap_or_default(),
            diff: s("diff").unwrap_or_default(),
            output: s("output").unwrap_or_default(),
            status: if v["ok"] == true { Status::Ok } else { Status::Failed },
        }));
    }
    s("text").map(|text| Entry::Text { id: String::new(), text }).or_else(|| s("note").map(Entry::Note)).or_else(|| s("error").map(Entry::Error))
}

/// Saved conversations, newest first.
fn history_files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "json")
                && p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    v.sort();
    v.reverse();
    v
}

/// Whether Rattle code may live here: it is built with Bazel, here, above or one folder below.
fn has_bazel(folder: &Path) -> bool {
    let marked = |d: &Path| ["MODULE.bazel", "WORKSPACE", "WORKSPACE.bazel"].iter().any(|f| d.join(f).is_file());
    folder.ancestors().any(marked) || std::fs::read_dir(folder).into_iter().flatten().flatten().any(|e| marked(&e.path()))
}

/// What the assistant is told about the editor, after the person's own words.
fn with_context(text: &str, notes: &[String]) -> String {
    if notes.is_empty() {
        return text.to_string();
    }
    format!("{text}\n\n<editor_context>\n{}\n</editor_context>", notes.join("\n"))
}

/// The active file and its selection, for a message.
pub struct Active {
    pub path: PathBuf,
    pub name: String,
    /// First and last selected line, from 1.
    pub lines: Option<(usize, usize)>,
}

impl Workbench {
    /// The file in the editor, when it is one the assistant can open.
    pub fn chat_active(&self) -> Option<Active> {
        let d = self.docs.get(&self.active_doc_id()?)?;
        let path = d.path.clone()?;
        let s = d.ed.primary();
        let (a, b) = (s.start(), s.end());
        // A selection that ends at the start of a line does not include that line.
        let last = if b.col == 0 && b.line > a.line { b.line - 1 } else { b.line };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Some(Active { path, name, lines: (!s.is_empty()).then_some((a.line + 1, last + 1)) })
    }

    fn chat_relative(&self, p: &Path) -> String {
        let r = self.folder.as_deref().and_then(|f| p.strip_prefix(f).ok()).unwrap_or(p);
        r.to_string_lossy().replace('\\', "/")
    }

    /// Names and notes of what goes along with the next message.
    fn chat_context(&self) -> (Vec<String>, Vec<String>) {
        let (mut names, mut notes) = (Vec::new(), Vec::new());
        if let Some(a) = self.chat_active().filter(|_| !self.chat.without_active) {
            let rel = self.chat_relative(&a.path);
            match a.lines {
                Some((from, to)) => {
                    names.push(format!("{}:{from}-{to}", a.name));
                    let d = &self.docs[&self.active_doc_id().unwrap_or_default()];
                    let text = d.ed.model.text_in(d.ed.primary().start(), d.ed.primary().end());
                    let kept: Vec<&str> = text.lines().take(SELECTION_LINES).collect();
                    notes.push(format!("The user selected lines {from} to {to} of {rel}:\n{}", kept.join("\n")));
                }
                None => {
                    names.push(a.name);
                    notes.push(format!("The user has {rel} open in the editor."));
                }
            }
        }
        for f in &self.chat.files {
            names.push(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            notes.push(format!("The user attached {}.", self.chat_relative(f)));
        }
        (names, notes)
    }

    pub fn chat_open(&mut self) {
        self.chat.load();
        self.chat.visible = true;
        self.chat.focus = true;
        self.focus = super::Focus::Other;
    }

    pub fn chat_toggle(&mut self) {
        if self.chat.visible {
            self.chat.visible = false;
            self.editor_focus_request = true;
        } else {
            self.chat_open();
        }
    }

    /// Sends the message being written.
    pub fn chat_send(&mut self) {
        let text = self.chat.input.trim().to_string();
        if text.is_empty() || self.chat.busy.is_some() || self.chat.untrusted.is_some() {
            return;
        }
        let Some(folder) = self.folder.clone() else {
            self.actions.push(Action::Run("workbench.action.files.openFolder".into(), None));
            return;
        };
        if !self.chat.prefs.trusted.contains(&folder) {
            // Once per folder: its settings may run commands as soon as the assistant starts.
            self.chat.untrusted = Some(text);
            return;
        }
        self.chat.input.clear();
        self.chat_say(text);
    }

    /// The answer to "do you trust this folder?".
    pub fn chat_trust(&mut self, yes: bool) {
        let Some(text) = self.chat.untrusted.take() else { return };
        if let Some(f) = self.folder.clone().filter(|_| yes) {
            self.chat.prefs.trusted.push(f);
            self.chat.save_prefs();
            self.chat.input.clear();
            self.chat_say(text);
        }
    }

    fn chat_say(&mut self, text: String) {
        let Some(folder) = self.folder.clone() else { return };
        // The assistant reads files from disk.
        if self.settings.bool("ai.saveBeforeSending", true) {
            let dirty: Vec<u64> =
                self.docs.iter().filter(|(_, d)| d.is_dirty() && d.path.as_ref().is_some_and(|p| p.starts_with(&folder))).map(|(i, _)| *i).collect();
            for id in dirty {
                self.save_doc(id, false);
            }
        }
        let (with, notes) = self.chat_context();
        let full = with_context(&text, &notes);
        self.chat.push(Entry::User { text, with });
        self.chat.files.clear();
        self.chat.without_active = false;
        if self.chat_start(&folder) {
            self.chat.busy = Some(Instant::now());
            if let Some(a) = &mut self.chat.agent {
                a.send(&full);
            }
        }
    }

    /// The program of an assistant, from the settings or where it installs itself.
    pub fn assistant_program(&self, p: Provider) -> Option<PathBuf> {
        // From the person's own settings only: a folder does not choose what runs.
        let own = self.settings.user.values.get(&format!("ai.{}.path", p.id())).and_then(|v| v.as_str()).unwrap_or("");
        rustide_ai::find(p, own)
    }

    fn chat_start(&mut self, folder: &Path) -> bool {
        self.chat.folder = Some(folder.to_path_buf());
        if self.chat.agent.as_ref().is_some_and(|a| a.alive()) {
            return true;
        }
        let provider = self.chat.prefs.provider;
        let Some(program) = self.assistant_program(provider) else {
            self.chat.push(Entry::Missing);
            return false;
        };
        let rattle = crate::install::exe_path().filter(|_| has_bazel(folder));
        let o = Options {
            provider,
            program,
            cwd: folder.to_path_buf(),
            model: self.chat.prefs.model.get(provider.id()).cloned(),
            mode: self.chat.mode,
            resume: self.chat.session.clone(),
            rattle,
            data: dir(),
            bare: None,
        };
        let ctx = self.chat.ctx.clone();
        match Agent::start(&o, move || ctx.request_repaint()) {
            Ok(a) => {
                self.chat.agent = Some(a);
                true
            }
            Err(e) => {
                let name = provider.name();
                self.chat.push(Entry::Error(crate::tf!("Não deu para abrir o {name}: {e}", "Couldn't start {name}: {e}")));
                false
            }
        }
    }

    pub fn chat_stop(&mut self) {
        if let Some(a) = &mut self.chat.agent {
            a.stop();
        }
        self.chat.asked.clear();
    }

    pub fn chat_answer(&mut self, id: &str, answer: Answer) {
        let Some(i) = self.chat.asked.iter().position(|a| a.ask.id == id) else { return };
        let asked = self.chat.asked.remove(i);
        let Some(a) = &mut self.chat.agent else { return };
        a.answer(id, &answer);
        // Approving a plan is asking for the work to start.
        if asked.ask.tool.name == "ExitPlanMode" && answer == Answer::Allow {
            self.chat.mode = Mode::Ask;
            a.set_mode(Mode::Ask);
        }
    }

    pub fn chat_set_mode(&mut self, m: Mode) {
        self.chat.mode = m;
        if let Some(a) = &mut self.chat.agent {
            a.set_mode(m);
        }
    }

    /// Chooses the assistant and its model (None: the one it uses by itself).
    pub fn chat_set_model(&mut self, p: Provider, model: Option<String>) {
        self.chat.load();
        if p != self.chat.prefs.provider {
            // Another assistant cannot go on with this conversation.
            self.chat.reset();
            self.chat.prefs.provider = p;
        } else if let Some(a) = &mut self.chat.agent {
            a.set_model(model.clone());
        }
        match model {
            Some(m) => self.chat.prefs.model.insert(p.id().into(), m),
            None => self.chat.prefs.model.remove(p.id()),
        };
        self.chat.using.clear();
        self.chat.save_prefs();
        self.chat.focus = true;
    }

    pub fn chat_model_picker(&mut self) {
        self.chat.load();
        let mut items = Vec::new();
        for p in Provider::ALL {
            let installed = self.assistant_program(p).is_some();
            let detail = if installed { crate::i18n::t("O modelo configurado nele") } else { crate::i18n::t("Não encontrado neste computador") };
            let action = |m: Option<&str>| Action::Run("chat.setModel".into(), Some(json!({"provider": p.id(), "model": m})));
            items.push(super::quick_input::PickItem { label: p.name().into(), detail: detail.into(), action: action(None) });
            for m in self.chat.prefs.models.get(p.id()).into_iter().flatten().filter(|m| installed && m.id != "default") {
                items
                    .push(super::quick_input::PickItem { label: format!("{} · {}", p.name(), m.name), detail: m.detail.clone(), action: action(Some(&m.id)) });
            }
        }
        self.open_picker(crate::i18n::t("Assistente e modelo"), items);
    }

    pub fn chat_mode_picker(&mut self) {
        let t = crate::i18n::t;
        let items = Mode::ALL
            .into_iter()
            .map(|m| {
                let detail = match m {
                    Mode::Ask => t("Mostra a mudança ou o comando e espera você permitir"),
                    Mode::Edit => t("Muda arquivos desta pasta sem perguntar; o resto ainda pergunta"),
                    Mode::Plan => t("Lê e responde, sem mudar nada"),
                };
                super::quick_input::PickItem {
                    label: mode_name(m).into(),
                    detail: detail.into(),
                    action: Action::Run("chat.setMode".into(), Some(json!(m.id()))),
                }
            })
            .collect();
        self.open_picker(t("O que a IA pode fazer"), items);
    }

    pub fn chat_history(&mut self) {
        let here = self.folder.as_ref().map(|f| f.to_string_lossy().into_owned());
        let mut items = Vec::new();
        for f in history_files() {
            let Some(v) = read_json(&f).filter(|v| v["folder"].as_str() == here.as_deref()) else { continue };
            let provider = Provider::from_id(v["provider"].as_str().unwrap_or("")).unwrap_or_default();
            items.push(super::quick_input::PickItem {
                label: v["title"].as_str().unwrap_or("").into(),
                detail: provider.name().into(),
                action: Action::Run("chat.restore".into(), Some(json!(f.file_name().map(|n| n.to_string_lossy().into_owned())))),
            });
        }
        if items.is_empty() {
            self.status(crate::i18n::t("Ainda não há conversas nesta pasta."));
            return;
        }
        self.open_picker(crate::i18n::t("Conversas nesta pasta"), items);
    }

    /// Sends a ready-made request about the selection or the line of the cursor.
    fn chat_about(&mut self, fix: bool) {
        let Some(a) = self.chat_active() else { return };
        let Some(d) = self.active_doc() else { return };
        let (from, to) = a.lines.unwrap_or((d.ed.primary().head.line + 1, d.ed.primary().head.line + 1));
        let near = d.diagnostics.iter().filter(|x| x.range.start.0 < to && x.range.end.0 + 1 >= from);
        let found: Vec<String> = near.map(|x| format!("- {}: {}", x.range.start.0 + 1, x.message)).take(20).collect();
        let place = if from == to { format!("{}:{from}", a.name) } else { format!("{}:{from}-{to}", a.name) };
        let mut text = match (fix, found.is_empty()) {
            (false, _) => crate::tf!("Explique este código ({place}).", "Explain this code ({place})."),
            (true, true) => crate::tf!("Encontre e corrija o problema neste código ({place}).", "Find and fix the problem in this code ({place})."),
            (true, false) => crate::tf!("Corrija estes problemas ({place}):", "Fix these problems ({place}):"),
        };
        if fix {
            for f in found {
                text.push('\n');
                text.push_str(&f);
            }
        }
        self.chat_open();
        if self.chat.busy.is_some() {
            self.status(crate::i18n::t("A IA ainda está respondendo."));
            return;
        }
        // What was being written is not lost.
        let draft = std::mem::replace(&mut self.chat.input, text);
        self.chat_send();
        if self.chat.untrusted.is_none() {
            self.chat.input = draft;
        }
    }

    pub fn chat_shutdown(&mut self) {
        self.chat.agent = None;
        self.suggest.stop();
    }

    /// The chat's commands. False when `cmd` is not one of them.
    pub fn chat_command(&mut self, cmd: &str, args: Option<&Value>) -> bool {
        match cmd {
            "workbench.action.chat.toggle" => self.chat_toggle(),
            "workbench.action.chat.open" => self.chat_open(),
            "workbench.action.chat.newChat" => {
                self.chat.reset();
                self.chat_open();
            }
            "workbench.action.chat.history" => self.chat_history(),
            "workbench.action.chat.cancel" => self.chat_stop(),
            "chat.selectModel" => self.chat_model_picker(),
            "chat.selectMode" => self.chat_mode_picker(),
            "chat.setModel" => {
                let a = args.cloned().unwrap_or_default();
                if let Some(p) = a["provider"].as_str().and_then(Provider::from_id) {
                    self.chat_set_model(p, a["model"].as_str().map(String::from));
                }
            }
            "chat.setMode" => {
                if let Some(m) = args.and_then(|a| a.as_str()).and_then(Mode::from_id) {
                    self.chat_set_mode(m);
                    self.chat.focus = true;
                }
            }
            "chat.restore" => {
                if args.and_then(|a| a.as_str()).is_some_and(|f| self.chat.restore(f)) {
                    self.chat_open();
                }
            }
            "chat.attachFile" => {
                let given = args.and_then(|a| a.as_str()).map(PathBuf::from).or_else(|| self.chat_active().map(|a| a.path));
                if let Some(p) = given.filter(|p| !self.chat.files.contains(p)) {
                    self.chat.files.push(p);
                }
                self.chat_open();
            }
            "editor.action.inlineSuggest.trigger" => self.suggest_now(),
            "git.generateCommitMessage" => self.commit_message(),
            "chat.explain" => self.chat_about(false),
            "chat.fix" => self.chat_about(true),
            "chat.signIn" => {
                let p = self.chat.prefs.provider;
                if let Some(exe) = self.assistant_program(p) {
                    let login = if p == Provider::Claude { "auth login" } else { "login" };
                    let exe = exe.to_string_lossy();
                    // PowerShell only runs a quoted path after `&`; cmd has no such thing.
                    let line = if !exe.contains(' ') { format!("{exe} {login}") } else { format!("{} {login}", p.id()) };
                    self.run_in_terminal(&line, None);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn chat_tick(&mut self) {
        // A conversation belongs to the folder where it started.
        if self.chat.folder.is_some() && self.chat.folder != self.folder {
            self.chat.reset();
            self.chat.folder = None;
            self.chat.files.clear();
        }
        let Some(a) = &mut self.chat.agent else { return };
        let events = a.poll();
        if events.is_empty() {
            return;
        }
        let (log, ended) = self.chat.take(events);
        for l in log {
            self.log("Chat", &l);
        }
        if ended {
            self.chat.save();
            self.scm.request_refresh();
        }
    }
}

pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Ask => crate::i18n::t("Perguntar antes"),
        Mode::Edit => crate::i18n::t("Editar sozinha"),
        Mode::Plan => crate::i18n::t("Só planejar"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: &str, status: Status) -> Tool {
        Tool { id: id.into(), kind: Kind::Edit, name: "Edit".into(), subject: "a.rs".into(), diff: "-a\n+b\n".into(), output: String::new(), status }
    }

    #[test]
    fn a_turn_becomes_a_conversation() {
        let _l = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = Chat { loaded: true, busy: Some(Instant::now()), ..Default::default() };
        c.push(Entry::User { text: "oi".into(), with: vec![] });
        let (_, ended) = c.take(vec![
            Event::Text { id: "t1".into(), more: "Va".into() },
            Event::Text { id: "t1".into(), more: "mos".into() },
            Event::TextDone { id: "t1".into(), text: "Vamos".into() },
            Event::Tool(tool("u", Status::Running)),
        ]);
        assert!(!ended && c.entries.len() == 3, "{:?}", c.entries);
        // A turn that ends takes what was still running with it.
        let (_, ended) = c.take(vec![Event::Done(Some(Failure::Said("limite".into())))]);
        assert!(ended && c.busy.is_none());
        assert!(matches!(&c.entries[2], Entry::Tool(t) if t.status == Status::Failed));
        assert_eq!(c.entries[3], Entry::Error("limite".into()));
        // The same id in the next turn is another text.
        c.push(Entry::User { text: "de novo".into(), with: vec![] });
        c.take(vec![Event::Text { id: "t1".into(), more: "Sim".into() }]);
        assert!(matches!(&c.entries[1], Entry::Text { text, .. } if text == "Vamos"));
        assert_eq!(c.heights.len(), c.entries.len());
    }

    #[test]
    fn entries_and_choices_survive_the_disk() {
        let list = [
            Entry::User { text: "oi".into(), with: vec!["a.rs:1-2".into()] },
            Entry::Note("n".into()),
            Entry::Error("e".into()),
            Entry::Text { id: String::new(), text: "t".into() },
        ];
        for e in list {
            assert_eq!(entry_from(&entry_json(&e).unwrap()), Some(e));
        }
        let Some(Entry::Tool(t)) = entry_from(&entry_json(&Entry::Tool(tool("x", Status::Ok))).unwrap()) else { panic!() };
        assert_eq!((t.kind, t.diff.as_str(), t.status), (Kind::Edit, "-a\n+b\n", Status::Ok));
        assert_eq!(entry_json(&Entry::Login), None);
        let p = Prefs {
            provider: Provider::Codex,
            model: [("codex".to_string(), "m".to_string())].into(),
            models: [("codex".to_string(), vec![Model { id: "m".into(), name: "M".into(), detail: "d".into() }])].into(),
            trusted: vec!["/p".into()],
        };
        assert_eq!(Prefs::from_json(&p.to_json()), p);
        assert!(!Chat::default().restore("../../segredo.json"), "only its own files");
    }

    #[test]
    fn context_goes_after_the_words() {
        assert_eq!(with_context("oi", &[]), "oi");
        assert_eq!(with_context("oi", &["The user has a.rs open.".into()]), "oi\n\n<editor_context>\nThe user has a.rs open.\n</editor_context>");
    }
}
