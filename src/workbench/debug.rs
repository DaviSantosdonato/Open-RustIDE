//! Run and Debug: breakpoints, launch.json configurations, the debug session and its
//! views' data (VS Code `debugService.ts`, `debugModel.ts`, `debugConfigurationManager`).

use super::{Action, PanelView, Severity, Workbench};
use rustide_config::jsonc;
use rustide_dap::{BreakpointOptions, DapClient, DapEvent, Scope, StackFrame, State, Variable};
use rustide_text::Position;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct DebugState {
    pub client: Option<DapClient>,
    pub breakpoints: BTreeMap<PathBuf, BTreeSet<usize>>,
    /// Conditions, hit counts and log messages of breakpoints, by file and line.
    pub bp_options: HashMap<(PathBuf, usize), BreakpointOptions>,
    /// Watch expressions, in the order they were added, and their last values.
    pub watches: Vec<String>,
    pub watch_values: HashMap<String, String>,
    pub verified: HashMap<PathBuf, Vec<(usize, bool)>>,
    pub configs: Vec<Value>,
    pub selected: usize,
    pub threads: Vec<(i64, String)>,
    pub frames: Vec<StackFrame>,
    pub current_frame: usize,
    pub scopes: Vec<Scope>,
    pub variables: HashMap<i64, Vec<Variable>>,
    pub expanded: HashSet<i64>,
    pub console: Vec<(String, String)>,
    pub repl_input: String,
    pub stop_reason: String,
    pub launch_error: Option<String>,
    /// The configuration of the last session, for Restart.
    pub last_config: Option<Value>,
    /// Which exceptions stop the program: what the person chose, and what the debugger offers.
    pub exceptions: HashMap<String, bool>,
    pub exception_filters: Vec<(String, String, bool)>,
    /// The file with the breakpoint that Run to Cursor lent.
    pub run_to: Option<PathBuf>,
}

impl DebugState {
    pub fn active(&self) -> bool {
        self.client.as_ref().map(|c| c.state != State::Ended).unwrap_or(false)
    }

    pub fn stopped(&self) -> bool {
        self.client.as_ref().map(|c| c.state == State::Stopped).unwrap_or(false)
    }

    pub fn current_location(&self) -> Option<(PathBuf, usize)> {
        if !self.stopped() {
            return None;
        }
        let f = self.frames.get(self.current_frame)?;
        Some((f.path.clone()?, f.line))
    }

    pub fn load_launch(&mut self, folder: &Path) {
        self.configs.clear();
        if let Ok(t) = std::fs::read_to_string(folder.join(".vscode").join("launch.json")) {
            if let Ok(v) = jsonc::parse(&t) {
                self.configs = v["configurations"].as_array().cloned().unwrap_or_default();
            }
        }
        self.selected = self.selected.min(self.configs.len().saturating_sub(1));
    }

    pub fn poll(&mut self) -> Vec<DapEvent> {
        match self.client.as_mut() {
            Some(c) => c.poll(),
            None => Vec::new(),
        }
    }
}

/// A launch configuration for the active file when there is no launch.json
/// (VS Code asks a debugger extension for one; these follow the usual adapters).
pub fn default_config(lang: &str, file: &Path, folder: &Path) -> Option<Value> {
    Some(match lang {
        "python" => {
            json!({"type": "debugpy", "request": "launch", "name": "Python: Current File", "program": file, "console": "internalConsole", "cwd": folder})
        }
        "javascript" | "typescript" => json!({"type": "node", "request": "launch", "name": "Node: Current File", "program": file, "cwd": folder}),
        "rust" | "c" | "cpp" => {
            let name = folder.file_name()?.to_string_lossy().into_owned();
            let exe = folder.join("target").join("debug").join(if cfg!(windows) { format!("{name}.exe") } else { name });
            json!({"type": "lldb", "request": "launch", "name": crate::i18n::t("Depurar executável"), "program": exe, "cwd": folder, "stopOnEntry": false})
        }
        _ => return None,
    })
}

pub const LAUNCH_TEMPLATE: &str = r#"{
    // Use IntelliSense to learn about possible attributes.
    // Debug adapters are configured in the "debug.adapters" setting by "type".
    "version": "0.2.0",
    "configurations": [
        {
            "type": "lldb",
            "request": "launch",
            "name": "Debug executable",
            "program": "${workspaceFolder}/target/debug/${workspaceFolderBasename}",
            "args": [],
            "cwd": "${workspaceFolder}"
        },
        {
            "type": "debugpy",
            "request": "launch",
            "name": "Python: Current File",
            "program": "${file}",
            "console": "internalConsole"
        }
    ]
}
"#;

impl Workbench {
    pub fn toggle_breakpoint(&mut self, path: &Path, line: usize) {
        let set = self.debug.breakpoints.entry(path.to_path_buf()).or_default();
        if !set.remove(&line) {
            set.insert(line);
        }
        let lines: Vec<usize> = set.iter().copied().collect();
        if !lines.contains(&line) {
            self.debug.bp_options.remove(&(path.to_path_buf(), line));
        }
        if set.is_empty() {
            self.debug.breakpoints.remove(path);
        }
        if let Some(c) = self.debug.client.as_mut() {
            c.set_breakpoints(path, &lines);
        }
    }

    pub fn start_debugging(&mut self, config: Option<Value>) {
        if self.debug.active() {
            if let Some(c) = self.debug.client.as_mut() {
                if c.state == State::Stopped {
                    c.continue_();
                }
            }
            return;
        }
        let Some(folder) = self.folder.clone() else {
            self.notify(Severity::Info, crate::i18n::t("Abra uma pasta para depurar."));
            return;
        };
        let file = self.active_doc_id().and_then(|id| self.docs.get(&id)).and_then(|d| d.path.clone());
        let lang = self.active_doc_id().and_then(|id| self.docs.get(&id)).map(|d| d.language.clone()).unwrap_or_default();
        let cfg =
            config.or_else(|| self.debug.configs.get(self.debug.selected).cloned()).or_else(|| file.as_ref().and_then(|f| default_config(&lang, f, &folder)));
        let Some(cfg) = cfg else {
            self.notify(Severity::Info, crate::i18n::t("Nenhuma configuração de depuração. Use 'criar um launch.json' em Rodar e depurar."));
            return;
        };
        rustide_rpc::ssh::settle(&folder);
        let given = cfg.clone();
        let cfg = rustide_dap::substitute(&cfg, &folder, file.as_deref());
        let ty = cfg["type"].as_str().unwrap_or("").to_string();
        let adapters = self.settings.get("debug.adapters");
        let mut cmd: Vec<String> =
            adapters.get(&ty).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        // Linux has no plain `python`.
        if rustide_rpc::remote::place(&folder).is_some() && cmd.first().is_some_and(|c| c == "python") {
            cmd[0] = "python3".into();
        }
        if ty == "lldb" && !cmd.is_empty() && !super::wsl::has_program(&folder, &cmd[0]) {
            for alt in ["lldb-dap", "lldb-vscode", "codelldb"] {
                if super::wsl::has_program(&folder, alt) {
                    cmd = vec![alt.to_string()];
                    break;
                }
            }
        }
        if cmd.is_empty() || !super::wsl::has_program(&folder, &cmd[0]) {
            let msg = crate::tf!(
                "Não há adaptador de depuração para '{ty}'. Instale um (por exemplo lldb-dap ou debugpy) e indique-o em \"debug.adapters\".",
                "No debug adapter for '{ty}'. Install one (for example lldb-dap or debugpy) and set it in \"debug.adapters\"."
            );
            self.debug.launch_error = Some(msg.clone());
            self.debug.console.push(("stderr".into(), msg.clone() + "\n"));
            self.notify(Severity::Error, &msg);
            return;
        }
        let bps: BTreeMap<PathBuf, Vec<usize>> = self.debug.breakpoints.iter().map(|(p, s)| (p.clone(), s.iter().copied().collect())).collect();
        match DapClient::start(&cmd, cfg.clone(), &folder, bps) {
            Ok(mut c) => {
                for ((p, l), o) in &self.debug.bp_options {
                    c.set_breakpoint_options(p, *l, o.clone());
                }
                c.exceptions = self.debug.exceptions.clone();
                self.debug.client = Some(c);
                self.debug.last_config = Some(given);
                self.debug.run_to = None;
                self.debug.launch_error = None;
                self.debug.frames.clear();
                self.debug.variables.clear();
                self.debug.console.push((
                    "console".into(),
                    crate::tf!("Iniciando '{}' com {}\n", "Starting '{}' with {}\n", cfg["name"].as_str().unwrap_or(&ty), cmd.join(" ")),
                ));
                self.view = super::View::Debug;
                self.sidebar_visible = true;
                self.panel_visible = true;
                self.panel_view = PanelView::DebugConsole;
            }
            Err(e) => self.notify(
                Severity::Error,
                &crate::tf!("Não deu para iniciar o adaptador de depuração '{}': {e}", "Couldn't start the debug adapter '{}': {e}", cmd.join(" ")),
            ),
        }
    }

    pub fn on_debug_event(&mut self, e: DapEvent) {
        match e {
            DapEvent::Initialized => {
                if let Some(c) = &self.debug.client {
                    self.debug.exception_filters = c.exception_filters();
                }
            }
            DapEvent::Hover { result } => {
                if let Some(h) = self.hover.as_mut() {
                    let value = format!("```\n{result}\n```");
                    h.text = if h.text.is_empty() { value } else { format!("{value}\n---\n{}", h.text) };
                }
            }
            DapEvent::Stopped { reason, description, .. } => {
                self.debug.stop_reason = if description.is_empty() { reason } else { description };
                self.debug.current_frame = 0;
                self.debug.variables.clear();
                if let Some(p) = self.debug.run_to.take() {
                    let own: Vec<usize> = self.debug.breakpoints.get(&p).into_iter().flatten().copied().collect();
                    if let Some(c) = self.debug.client.as_mut() {
                        c.set_breakpoints(&p, &own);
                    }
                }
            }
            DapEvent::Continued => self.debug.frames.clear(),
            DapEvent::Output { category, text } => {
                if category != "telemetry" {
                    self.debug.console.push((category, text));
                }
            }
            DapEvent::Threads(t) => self.debug.threads = t,
            DapEvent::StackTrace { frames, .. } => {
                if let Some(f) = frames.first() {
                    if let Some(p) = &f.path {
                        self.actions.push(Action::Open { path: p.clone(), pos: Some(Position::new(f.line, f.column)), preview: false });
                    }
                }
                self.debug.frames = frames;
                self.evaluate_watches();
            }
            DapEvent::Scopes { scopes, .. } => self.debug.scopes = scopes,
            DapEvent::Variables { reference, variables } => {
                self.debug.variables.insert(reference, variables);
            }
            DapEvent::Evaluate { expression, result, watch: true } => {
                self.debug.watch_values.insert(expression, result);
            }
            DapEvent::Evaluate { expression, result, watch: false } => self.debug.console.push(("repl".into(), format!("> {expression}\n{result}\n"))),
            DapEvent::VariableSet { reference, name, value } => {
                if let Some(v) = self.debug.variables.get_mut(&reference).and_then(|vs| vs.iter_mut().find(|v| v.name == name)) {
                    v.value = value;
                }
                // Other views of the same data (watches) may have changed too.
                self.evaluate_watches();
            }
            DapEvent::BreakpointsVerified { path, lines } => {
                self.debug.verified.insert(path, lines);
            }
            DapEvent::Terminated | DapEvent::Exited(_) => {
                if let DapEvent::Exited(code) = e {
                    self.debug
                        .console
                        .push(("console".into(), crate::tf!("O processo terminou com o código {code}\n", "The process exited with code {code}\n")));
                }
                if let Some(c) = self.debug.client.as_mut() {
                    c.state = State::Ended;
                }
                self.debug.frames.clear();
            }
            DapEvent::Error(m) => {
                self.debug.console.push(("stderr".into(), m.clone() + "\n"));
                self.log(crate::i18n::t("Depurar"), &m);
            }
        }
    }

    /// Re-evaluates every watch expression in the selected frame (after a stop or a change).
    pub fn evaluate_watches(&mut self) {
        let frame = self.debug.frames.get(self.debug.current_frame).map(|f| f.id);
        if let (Some(c), Some(f)) = (self.debug.client.as_mut(), frame) {
            for w in &self.debug.watches {
                c.evaluate_watch(w, Some(f));
            }
        }
    }

    pub fn add_watch(&mut self, expression: &str) {
        let e = expression.trim();
        if e.is_empty() || self.debug.watches.iter().any(|w| w == e) {
            return;
        }
        self.debug.watches.push(e.to_string());
        self.evaluate_watches();
    }

    pub fn remove_watch(&mut self, expression: &str) {
        self.debug.watches.retain(|w| w != expression);
        self.debug.watch_values.remove(expression);
    }

    /// Sets the condition (`kind` "condition"), hit count ("hit") or log message ("log") of the
    /// breakpoint at `line`, creating the breakpoint if there is none.
    pub fn set_breakpoint_option(&mut self, path: &Path, line: usize, kind: &str, value: &str) {
        if !self.debug.breakpoints.get(path).map(|s| s.contains(&line)).unwrap_or(false) {
            self.toggle_breakpoint(path, line);
        }
        let key = (path.to_path_buf(), line);
        let mut o = self.debug.bp_options.get(&key).cloned().unwrap_or_default();
        let v = value.trim().to_string();
        match kind {
            "hit" => o.hit_condition = v,
            "log" => o.log_message = v,
            _ => o.condition = v,
        }
        if let Some(c) = self.debug.client.as_mut() {
            c.set_breakpoint_options(path, line, o.clone());
        }
        if o.is_plain() {
            self.debug.bp_options.remove(&key);
        } else {
            self.debug.bp_options.insert(key, o);
        }
    }

    /// Opens the box that edits a breakpoint's condition, hit count or log message.
    pub fn edit_breakpoint_dialog(&mut self, path: &Path, line: usize, kind: &str) {
        let o = self.debug.bp_options.get(&(path.to_path_buf(), line)).cloned().unwrap_or_default();
        let (title, value) = match kind {
            "hit" => (crate::tf!("Parar depois de quantas passagens (linha {})", "Stop after how many hits (line {})", line + 1), o.hit_condition),
            "log" => (
                crate::tf!(
                    "Mensagem no console em vez de parar (linha {}); use {{x}} para valores",
                    "Message to log instead of stopping (line {}); use {{x}} for values",
                    line + 1
                ),
                o.log_message,
            ),
            _ => (
                crate::tf!("Parar só quando esta condição for verdadeira (linha {})", "Stop only when this condition is true (line {})", line + 1),
                o.condition,
            ),
        };
        self.dialog = Some(super::Dialog::Input { title, value, action: format!("debugBp:{kind}:{line}"), target: path.to_path_buf() });
    }

    pub fn select_frame(&mut self, i: usize) {
        self.debug.current_frame = i;
        if let Some(f) = self.debug.frames.get(i).cloned() {
            if let Some(c) = self.debug.client.as_mut() {
                c.scopes(f.id);
                for w in &self.debug.watches {
                    c.evaluate_watch(w, Some(f.id));
                }
            }
            if let Some(p) = f.path {
                self.actions.push(Action::Open { path: p, pos: Some(Position::new(f.line, f.column)), preview: false });
            }
        }
    }
}
