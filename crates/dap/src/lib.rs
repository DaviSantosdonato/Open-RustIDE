//! Debug Adapter Protocol client (VS Code `workbench/contrib/debug`: `rawDebugSession.ts`,
//! `debugSession.ts`). The start sequence is VS Code's: `initialize` -> `launch`/`attach`
//! -> wait for the `initialized` event -> `setBreakpoints` per file ->
//! `setExceptionBreakpoints` -> `configurationDone`.
#![forbid(unsafe_code)]

use rustide_rpc::{Incoming, Process};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct StackFrame {
    pub id: i64,
    pub name: String,
    pub path: Option<PathBuf>,
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub type_name: String,
    pub reference: i64,
}

#[derive(Clone, Debug)]
pub struct Scope {
    pub name: String,
    pub reference: i64,
}

/// What a breakpoint does besides stopping (DAP `SourceBreakpoint`): stop only when `condition`
/// holds, after `hit_condition` hits, or log `log_message` instead of stopping (a logpoint).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BreakpointOptions {
    pub condition: String,
    pub hit_condition: String,
    pub log_message: String,
}

impl BreakpointOptions {
    pub fn is_plain(&self) -> bool {
        self.condition.is_empty() && self.hit_condition.is_empty() && self.log_message.is_empty()
    }
}

#[derive(Debug)]
pub enum DapEvent {
    Initialized,
    Stopped {
        thread_id: i64,
        reason: String,
        description: String,
    },
    Continued,
    Output {
        category: String,
        text: String,
    },
    Threads(Vec<(i64, String)>),
    StackTrace {
        thread_id: i64,
        frames: Vec<StackFrame>,
    },
    Scopes {
        frame_id: i64,
        scopes: Vec<Scope>,
    },
    Variables {
        reference: i64,
        variables: Vec<Variable>,
    },
    /// An answer to `evaluate`; `watch` when it was for a watch expression (then `result` holds
    /// the error text if the adapter could not evaluate it).
    Evaluate {
        expression: String,
        result: String,
        watch: bool,
    },
    /// The value of what the mouse rests on.
    Hover {
        result: String,
    },
    /// The adapter changed a variable (`setVariable`).
    VariableSet {
        reference: i64,
        name: String,
        value: String,
    },
    BreakpointsVerified {
        path: PathBuf,
        lines: Vec<(usize, bool)>,
    },
    Terminated,
    Exited(i64),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Initializing,
    Running,
    Stopped,
    Ended,
}

pub struct DapClient {
    proc: Process,
    seq: i64,
    pending: HashMap<i64, (String, Value)>,
    pub state: State,
    pub stopped_thread: Option<i64>,
    launch: Value,
    request_kind: String,
    breakpoints: BTreeMap<PathBuf, Vec<usize>>,
    options: HashMap<(PathBuf, usize), BreakpointOptions>,
    pub capabilities: Value,
    /// Exception filters turned on or off; the others follow the adapter's default.
    pub exceptions: HashMap<String, bool>,
}

impl DapClient {
    /// `config` is one launch.json configuration (`type`, `request`, `program`...).
    pub fn start(adapter: &[String], config: Value, cwd: &Path, breakpoints: BTreeMap<PathBuf, Vec<usize>>) -> std::io::Result<DapClient> {
        let proc = Process::spawn(adapter, Some(cwd))?;
        let mut c = DapClient {
            proc,
            seq: 1,
            pending: HashMap::new(),
            state: State::Initializing,
            stopped_thread: None,
            request_kind: config["request"].as_str().unwrap_or("launch").to_string(),
            launch: config,
            breakpoints,
            options: HashMap::new(),
            capabilities: Value::Null,
            exceptions: HashMap::new(),
        };
        let adapter_id = c.launch["type"].as_str().unwrap_or("open-rustide").to_string();
        c.request(
            "initialize",
            json!({
                "clientID": "open-rustide", "clientName": "Open RustIDE", "adapterID": adapter_id,
                "pathFormat": "path", "linesStartAt1": true, "columnsStartAt1": true,
                "supportsVariableType": true, "supportsRunInTerminalRequest": false, "locale": "en"
            }),
        );
        Ok(c)
    }

    fn request(&mut self, command: &str, args: Value) -> i64 {
        let seq = self.seq;
        self.seq += 1;
        self.pending.insert(seq, (command.to_string(), args.clone()));
        let _ = self.proc.send(&json!({"seq": seq, "type": "request", "command": command, "arguments": args}));
        seq
    }

    pub fn set_breakpoints(&mut self, path: &Path, lines: &[usize]) {
        self.breakpoints.insert(path.to_path_buf(), lines.to_vec());
        if self.state != State::Initializing {
            self.send_breakpoints(path);
        }
    }

    /// Sets what the breakpoint at `line` does besides stopping; sent with the file's breakpoints.
    pub fn set_breakpoint_options(&mut self, path: &Path, line: usize, opts: BreakpointOptions) {
        let key = (path.to_path_buf(), line);
        if opts.is_plain() {
            self.options.remove(&key);
        } else {
            self.options.insert(key, opts);
        }
        if self.state != State::Initializing && self.breakpoints.contains_key(path) {
            self.send_breakpoints(path);
        }
    }

    fn send_breakpoints(&mut self, path: &Path) {
        let lines = self.breakpoints.get(path).cloned().unwrap_or_default();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bps: Vec<Value> = lines
            .iter()
            .map(|l| {
                let mut b = json!({"line": l + 1});
                if let Some(o) = self.options.get(&(path.to_path_buf(), *l)) {
                    for (k, v) in [("condition", &o.condition), ("hitCondition", &o.hit_condition), ("logMessage", &o.log_message)] {
                        if !v.is_empty() {
                            b[k] = json!(v);
                        }
                    }
                }
                b
            })
            .collect();
        self.request(
            "setBreakpoints",
            json!({
                "source": {"name": name, "path": path.to_string_lossy()},
                "breakpoints": bps,
                "sourceModified": false
            }),
        );
    }

    pub fn continue_(&mut self) {
        let t = self.stopped_thread.unwrap_or(1);
        self.request("continue", json!({"threadId": t}));
        self.state = State::Running;
    }
    pub fn next(&mut self) {
        let t = self.stopped_thread.unwrap_or(1);
        self.request("next", json!({"threadId": t}));
        self.state = State::Running;
    }
    pub fn step_in(&mut self) {
        let t = self.stopped_thread.unwrap_or(1);
        self.request("stepIn", json!({"threadId": t}));
        self.state = State::Running;
    }
    pub fn step_out(&mut self) {
        let t = self.stopped_thread.unwrap_or(1);
        self.request("stepOut", json!({"threadId": t}));
        self.state = State::Running;
    }
    pub fn pause(&mut self) {
        let t = self.stopped_thread.unwrap_or(1);
        self.request("pause", json!({"threadId": t}));
    }
    pub fn stack_trace(&mut self, thread_id: i64) {
        self.request("stackTrace", json!({"threadId": thread_id, "startFrame": 0, "levels": 50}));
    }
    pub fn scopes(&mut self, frame_id: i64) {
        self.request("scopes", json!({"frameId": frame_id}));
    }
    pub fn variables(&mut self, reference: i64) {
        self.request("variables", json!({"variablesReference": reference}));
    }
    pub fn evaluate(&mut self, expression: &str, frame_id: Option<i64>) {
        self.request("evaluate", json!({"expression": expression, "frameId": frame_id, "context": "repl"}));
    }
    /// Evaluates a watch expression; the answer comes as `Evaluate { watch: true, .. }`.
    pub fn evaluate_watch(&mut self, expression: &str, frame_id: Option<i64>) {
        self.request("evaluate", json!({"expression": expression, "frameId": frame_id, "context": "watch"}));
    }
    /// Asks the adapter to change a variable of `reference` (when it supports `setVariable`).
    pub fn set_variable(&mut self, reference: i64, name: &str, value: &str) {
        self.request("setVariable", json!({"variablesReference": reference, "name": name, "value": value}));
    }
    /// Like `evaluate`, for what the mouse rests on: answers with `Hover`, and an error is silent.
    pub fn evaluate_hover(&mut self, expression: &str, frame_id: Option<i64>) {
        self.request("evaluate", json!({"expression": expression, "frameId": frame_id, "context": "hover"}));
    }

    /// Kinds of exception the adapter can stop on: id, label and whether it is on.
    pub fn exception_filters(&self) -> Vec<(String, String, bool)> {
        let list = self.capabilities["exceptionBreakpointFilters"].as_array();
        list.into_iter()
            .flatten()
            .filter_map(|f| {
                let id = f["filter"].as_str()?.to_string();
                let on = self.exceptions.get(&id).copied().unwrap_or(f["default"] == true);
                Some((id, f["label"].as_str().unwrap_or("").to_string(), on))
            })
            .collect()
    }

    pub fn set_exception(&mut self, id: &str, on: bool) {
        self.exceptions.insert(id.to_string(), on);
        if self.state != State::Initializing && self.state != State::Ended {
            self.send_exceptions();
        }
    }

    fn send_exceptions(&mut self) {
        let on: Vec<String> = self.exception_filters().into_iter().filter(|f| f.2).map(|f| f.0).collect();
        self.request("setExceptionBreakpoints", json!({"filters": on}));
    }

    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities[capability].as_bool().unwrap_or(false)
    }
    pub fn disconnect(&mut self) {
        self.request("disconnect", json!({"restart": false, "terminateDebuggee": true}));
        self.state = State::Ended;
    }

    pub fn poll(&mut self) -> Vec<DapEvent> {
        let mut out = Vec::new();
        while let Ok(m) = self.proc.rx.try_recv() {
            match m {
                Incoming::Exited => {
                    if self.state != State::Ended {
                        self.state = State::Ended;
                        out.push(DapEvent::Terminated);
                    }
                }
                Incoming::Stderr(s) => out.push(DapEvent::Output { category: "stderr".into(), text: s + "\n" }),
                Incoming::Message(v) => self.handle(v, &mut out),
            }
        }
        out
    }

    fn handle(&mut self, v: Value, out: &mut Vec<DapEvent>) {
        match v["type"].as_str() {
            Some("event") => {
                let b = &v["body"];
                match v["event"].as_str().unwrap_or("") {
                    "initialized" => {
                        let files: Vec<PathBuf> = self.breakpoints.keys().cloned().collect();
                        for f in files {
                            self.send_breakpoints(&f);
                        }
                        self.send_exceptions();
                        self.request("configurationDone", json!({}));
                        self.state = State::Running;
                        out.push(DapEvent::Initialized);
                    }
                    "stopped" => {
                        let t = b["threadId"].as_i64().unwrap_or(1);
                        self.stopped_thread = Some(t);
                        self.state = State::Stopped;
                        self.request("threads", json!({}));
                        self.stack_trace(t);
                        out.push(DapEvent::Stopped {
                            thread_id: t,
                            reason: b["reason"].as_str().unwrap_or("").into(),
                            description: b["description"].as_str().or(b["text"].as_str()).unwrap_or("").into(),
                        });
                    }
                    "continued" => {
                        self.state = State::Running;
                        out.push(DapEvent::Continued);
                    }
                    "output" => out.push(DapEvent::Output {
                        category: b["category"].as_str().unwrap_or("console").into(),
                        text: b["output"].as_str().unwrap_or("").into(),
                    }),
                    "terminated" => {
                        self.state = State::Ended;
                        out.push(DapEvent::Terminated);
                    }
                    "exited" => out.push(DapEvent::Exited(b["exitCode"].as_i64().unwrap_or(0))),
                    _ => {}
                }
            }
            Some("response") => {
                let rs = v["request_seq"].as_i64().unwrap_or(-1);
                let Some((cmd, args)) = self.pending.remove(&rs) else { return };
                if v["success"] == false {
                    let msg = v["body"]["error"]["format"].as_str().or(v["message"].as_str()).unwrap_or("request failed");
                    if cmd == "evaluate" && args["context"] == "watch" {
                        out.push(DapEvent::Evaluate { expression: args["expression"].as_str().unwrap_or("").into(), result: msg.into(), watch: true });
                        return;
                    }
                    if cmd == "evaluate" && args["context"] == "hover" {
                        return;
                    }
                    out.push(DapEvent::Error(format!("{cmd}: {msg}")));
                    return;
                }
                let b = &v["body"];
                match cmd.as_str() {
                    "initialize" => {
                        self.capabilities = b.clone();
                        let kind = self.request_kind.clone();
                        let cfg = self.launch.clone();
                        self.request(&kind, cfg);
                    }
                    "threads" => {
                        let t = b["threads"]
                            .as_array()
                            .map(|a| a.iter().map(|t| (t["id"].as_i64().unwrap_or(0), t["name"].as_str().unwrap_or("").to_string())).collect())
                            .unwrap_or_default();
                        out.push(DapEvent::Threads(t));
                    }
                    "stackTrace" => {
                        let frames: Vec<StackFrame> = b["stackFrames"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .map(|f| StackFrame {
                                        id: f["id"].as_i64().unwrap_or(0),
                                        name: f["name"].as_str().unwrap_or("").into(),
                                        path: f["source"]["path"].as_str().map(PathBuf::from),
                                        line: f["line"].as_u64().unwrap_or(1).saturating_sub(1) as usize,
                                        column: f["column"].as_u64().unwrap_or(1).saturating_sub(1) as usize,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if let Some(f) = frames.first() {
                            self.scopes(f.id);
                        }
                        out.push(DapEvent::StackTrace { thread_id: args["threadId"].as_i64().unwrap_or(0), frames });
                    }
                    "scopes" => {
                        let scopes: Vec<Scope> = b["scopes"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .map(|s| Scope { name: s["name"].as_str().unwrap_or("").into(), reference: s["variablesReference"].as_i64().unwrap_or(0) })
                                    .collect()
                            })
                            .unwrap_or_default();
                        for s in &scopes {
                            if s.reference > 0 {
                                self.variables(s.reference);
                            }
                        }
                        out.push(DapEvent::Scopes { frame_id: args["frameId"].as_i64().unwrap_or(0), scopes });
                    }
                    "variables" => {
                        let variables = b["variables"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .map(|x| Variable {
                                        name: x["name"].as_str().unwrap_or("").into(),
                                        value: x["value"].as_str().unwrap_or("").into(),
                                        type_name: x["type"].as_str().unwrap_or("").into(),
                                        reference: x["variablesReference"].as_i64().unwrap_or(0),
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        out.push(DapEvent::Variables { reference: args["variablesReference"].as_i64().unwrap_or(0), variables });
                    }
                    "evaluate" if args["context"] == "hover" => out.push(DapEvent::Hover { result: b["result"].as_str().unwrap_or("").into() }),
                    "evaluate" => out.push(DapEvent::Evaluate {
                        expression: args["expression"].as_str().unwrap_or("").into(),
                        result: b["result"].as_str().unwrap_or("").into(),
                        watch: args["context"] == "watch",
                    }),
                    "setVariable" => out.push(DapEvent::VariableSet {
                        reference: args["variablesReference"].as_i64().unwrap_or(0),
                        name: args["name"].as_str().unwrap_or("").into(),
                        value: b["value"].as_str().unwrap_or("").into(),
                    }),
                    "setBreakpoints" => {
                        let path = PathBuf::from(args["source"]["path"].as_str().unwrap_or(""));
                        let lines = b["breakpoints"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .map(|bp| (bp["line"].as_u64().unwrap_or(1).saturating_sub(1) as usize, bp["verified"].as_bool().unwrap_or(false)))
                                    .collect()
                            })
                            .unwrap_or_default();
                        out.push(DapEvent::BreakpointsVerified { path, lines });
                    }
                    _ => {}
                }
            }
            Some("request") => {
                // Reverse requests (runInTerminal, startDebugging) are declined.
                let seq = self.seq;
                self.seq += 1;
                let _ = self.proc.send(
                    &json!({"seq": seq, "type": "response", "request_seq": v["seq"], "success": false, "command": v["command"], "message": "not supported"}),
                );
            }
            _ => {}
        }
    }
}

/// Reads `.vscode/launch.json` configurations, substituting the common variables
/// (`${workspaceFolder}`, `${file}`, `${fileBasenameNoExtension}`, `${fileDirname}`).
pub fn substitute(v: &Value, workspace: &Path, file: Option<&Path>) -> Value {
    match v {
        Value::String(s) => {
            let mut r = s.replace("${workspaceFolder}", &workspace.to_string_lossy());
            r = r.replace("${workspaceFolderBasename}", &workspace.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            if let Some(f) = file {
                r = r.replace("${file}", &f.to_string_lossy());
                r = r.replace("${fileBasename}", &f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                r = r.replace("${fileBasenameNoExtension}", &f.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                r = r.replace("${fileDirname}", &f.parent().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            }
            r = r.replace("${pathSeparator}", std::path::MAIN_SEPARATOR_STR);
            Value::String(r)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| substitute(x, workspace, file)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), substitute(x, workspace, file))).collect()),
        x => x.clone(),
    }
}
