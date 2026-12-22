//! Codex: `codex app-server`, JSON-RPC with one message per line. Conversations are "threads",
//! and permissions come as requests from the server.

use crate::*;
use serde_json::json;
use std::collections::HashMap;

enum Pending {
    Command,
    File,
    Permissions(Value),
    Questions(Vec<String>),
    Elicitation,
}

pub struct Session {
    o: Options,
    next: u64,
    /// Requests sent, by what they were.
    sent: HashMap<u64, &'static str>,
    thread: Option<String>,
    turn: Option<String>,
    /// Messages written before the thread was ready.
    waiting: Vec<(String, Vec<Image>)>,
    models: Option<Vec<(String, bool)>>,
    /// Model and provider of the thread, until it is checked against the list.
    unchecked: Option<(String, String)>,
    tools: HashMap<String, Tool>,
    asks: HashMap<String, (Value, Pending)>,
    failure: Option<Failure>,
    stopping: bool,
}

impl Session {
    pub fn new(o: &Options) -> Session {
        Session {
            o: o.clone(),
            next: 0,
            sent: HashMap::new(),
            thread: None,
            turn: None,
            waiting: Vec::new(),
            models: None,
            unchecked: None,
            tools: HashMap::new(),
            asks: HashMap::new(),
            failure: None,
            stopping: false,
        }
    }

    fn call(&mut self, method: &'static str, params: Value) -> Value {
        self.next += 1;
        self.sent.insert(self.next, method);
        json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params})
    }

    fn policy(&self) -> (&'static str, &'static str) {
        match self.o.mode {
            Mode::Ask => ("untrusted", "workspace-write"),
            Mode::Edit => ("on-request", "workspace-write"),
            Mode::Plan => ("never", "read-only"),
        }
    }

    fn open_thread(&mut self) -> Value {
        let (approval, sandbox) = self.policy();
        let mut p = json!({"cwd": self.o.cwd.to_string_lossy(), "approvalPolicy": approval, "sandbox": sandbox});
        if let Some(m) = &self.o.model {
            p["model"] = json!(m);
        }
        if let Some(exe) = &self.o.rattle {
            p["config"] = json!({"mcp_servers.rattle": {"command": exe.to_string_lossy(), "args": ["--mcp"]}});
        }
        match self.o.resume.clone() {
            Some(id) => {
                p["threadId"] = json!(id);
                self.call("thread/resume", p)
            }
            None => self.call("thread/start", p),
        }
    }

    fn turn(&mut self, text: &str, images: &[Image]) -> Value {
        let (approval, sandbox) = self.policy();
        let sandbox = if sandbox == "read-only" { json!({"type": "readOnly"}) } else { json!({"type": "workspaceWrite"}) };
        let mut input: Vec<Value> = images.iter().map(|i| json!({"type": "localImage", "path": i.path.to_string_lossy()})).collect();
        if !text.is_empty() {
            input.push(json!({"type": "text", "text": text}));
        }
        let mut p = json!({"threadId": self.thread, "input": input, "approvalPolicy": approval, "sandboxPolicy": sandbox});
        if let Some(m) = &self.o.model {
            p["model"] = json!(m);
        }
        self.call("turn/start", p)
    }

    /// Sends what waited, once the thread is there and its model was checked.
    fn flush(&mut self, out: &mut Vec<Value>, ev: &mut Vec<Event>) {
        if self.thread.is_none() {
            return;
        }
        if let Some((model, provider)) = &self.unchecked {
            let Some(list) = &self.models else { return };
            // Codex takes a model of the settings that the account does not have and only fails
            // on the first message. The list only covers OpenAI's own models.
            if provider == "openai" && !list.is_empty() && !list.iter().any(|(m, _)| m == model) {
                let to = list.iter().find(|(_, d)| *d).unwrap_or(&list[0]).0.clone();
                ev.push(Event::Switched { from: model.clone(), to: to.clone() });
                ev.push(Event::Using(to.clone()));
                self.o.model = Some(to);
            }
            self.unchecked = None;
        }
        for (t, images) in std::mem::take(&mut self.waiting) {
            let v = self.turn(&t, &images);
            out.push(v);
        }
    }

    fn response(&mut self, m: &Value, out: &mut Vec<Value>, ev: &mut Vec<Event>) {
        let what = m["id"].as_u64().and_then(|i| self.sent.remove(&i)).unwrap_or("");
        let r = &m["result"];
        if let Some(e) = m["error"]["message"].as_str() {
            match what {
                // Without the list the model just goes unchecked.
                "model/list" => {
                    self.models = Some(Vec::new());
                    self.flush(out, ev);
                }
                "thread/start" | "thread/resume" | "turn/start" => {
                    self.waiting.clear();
                    ev.push(Event::Done(Some(failure(e, &Value::Null))));
                }
                _ => ev.push(Event::Log(format!("{what}: {e}"))),
            }
            return;
        }
        match what {
            "initialize" => {
                out.push(json!({"jsonrpc": "2.0", "method": "initialized"}));
                out.push(self.call("model/list", json!({})));
                out.push(self.open_thread());
            }
            "model/list" => {
                let s = |v: &Value| v.as_str().unwrap_or("").to_string();
                let list: Vec<&Value> = r["data"].as_array().into_iter().flatten().filter(|x| x["hidden"] != true).collect();
                self.models = Some(list.iter().map(|x| (s(&x["model"]), x["isDefault"] == true)).collect());
                ev.push(Event::Models(list.iter().map(|x| Model { id: s(&x["model"]), name: s(&x["displayName"]), detail: s(&x["description"]) }).collect()));
                self.flush(out, ev);
            }
            "thread/start" | "thread/resume" => {
                self.thread = r["thread"]["id"].as_str().map(String::from);
                ev.extend(self.thread.clone().map(Event::Session));
                if let Some(model) = r["model"].as_str() {
                    ev.push(Event::Using(model.into()));
                    self.unchecked = Some((model.into(), r["modelProvider"].as_str().unwrap_or("").into()));
                }
                self.flush(out, ev);
            }
            "turn/start" => self.turn = r["turn"]["id"].as_str().map(String::from),
            _ => {}
        }
    }

    fn request(&mut self, m: &Value, out: &mut Vec<Value>, ev: &mut Vec<Event>) {
        let (id, p) = (m["id"].clone(), &m["params"]);
        let key = id.to_string();
        let known = p["itemId"].as_str().and_then(|i| self.tools.get(i)).cloned();
        let blank = |kind: Kind, subject: &str| Tool {
            id: p["itemId"].as_str().unwrap_or("").into(),
            kind,
            name: String::new(),
            subject: subject.into(),
            diff: String::new(),
            output: String::new(),
            status: Status::Running,
            changes: Vec::new(),
        };
        let (tool, pending, questions, remember) = match m["method"].as_str().unwrap_or("") {
            "item/commandExecution/requestApproval" => {
                let mut t = known.unwrap_or_else(|| blank(Kind::Run, ""));
                if let Some(c) = p["command"].as_str() {
                    t.subject = c.into();
                }
                (t, Pending::Command, Vec::new(), true)
            }
            "item/fileChange/requestApproval" => (known.unwrap_or_else(|| blank(Kind::Edit, "")), Pending::File, Vec::new(), true),
            "item/permissions/requestApproval" => {
                let want = serde_json::to_string_pretty(&p["permissions"]).unwrap_or_default();
                (blank(Kind::Other, &want), Pending::Permissions(p["permissions"].clone()), Vec::new(), false)
            }
            "item/tool/requestUserInput" => {
                let s = |v: &Value| v.as_str().unwrap_or("").to_string();
                let q: Vec<Question> = p["questions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|q| Question {
                        id: s(&q["id"]),
                        text: s(&q["question"]),
                        options: q["options"].as_array().into_iter().flatten().map(|o| (s(&o["label"]), s(&o["description"]))).collect(),
                        many: false,
                    })
                    .collect();
                (blank(Kind::Other, ""), Pending::Questions(q.iter().map(|q| q.id.clone()).collect()), q, false)
            }
            // A form of an MCP server; the ones with fields to fill in are declined.
            "mcpServer/elicitation/request" if p["requestedSchema"]["required"].as_array().is_none_or(|r| r.is_empty()) && p["mode"] != "url" => {
                let mut t = blank(Kind::Other, "");
                t.name = p["serverName"].as_str().unwrap_or("").into();
                (t, Pending::Elicitation, Vec::new(), false)
            }
            "mcpServer/elicitation/request" => {
                out.push(json!({"jsonrpc": "2.0", "id": id, "result": {"action": "decline", "content": null}}));
                return;
            }
            other => {
                ev.push(Event::Log(format!("codex: {other}")));
                out.push(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported by Open RustIDE"}}));
                return;
            }
        };
        let reason = p["reason"].as_str().or(p["message"].as_str()).unwrap_or("").to_string();
        self.asks.insert(key.clone(), (id, pending));
        ev.push(Event::Ask(Ask { id: key, tool, reason, questions, remember }));
    }

    fn item(&mut self, i: &Value, done: bool, ev: &mut Vec<Event>) {
        let s = |k: &str| i[k].as_str().unwrap_or("");
        let id = s("id").to_string();
        match s("type") {
            "agentMessage" | "plan" if done => {
                ev.push(Event::TextDone { id, text: s("text").into() });
                return;
            }
            "reasoning" if !done => {
                ev.push(Event::Thinking);
                return;
            }
            _ => {}
        }
        let (kind, name, subject) = match s("type") {
            "commandExecution" => (Kind::Run, "", s("command").to_string()),
            "fileChange" => {
                let paths = i["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str());
                (Kind::Edit, "", paths.map(|p| short_path(p, &self.o.cwd)).collect::<Vec<_>>().join(", "))
            }
            "mcpToolCall" => (Kind::Other, s("server"), s("tool").to_string()),
            "webSearch" => (Kind::Web, "", s("query").to_string()),
            _ => return,
        };
        let failed = matches!(s("status"), "failed" | "declined") || i["error"].is_object();
        let t = Tool {
            id: id.clone(),
            kind,
            name: name.into(),
            subject,
            diff: clip(&i["changes"].as_array().into_iter().flatten().map(change).collect::<String>(), 20000),
            output: clip(i["aggregatedOutput"].as_str().or(i["error"]["message"].as_str()).unwrap_or("").trim_end(), 6000),
            status: match (done, failed) {
                (_, true) => Status::Failed,
                (true, _) => Status::Ok,
                _ => Status::Running,
            },
            changes: i["changes"].as_array().into_iter().flatten().flat_map(|c| changed(c, &self.o.cwd)).collect(),
        };
        self.tools.insert(id, t.clone());
        ev.push(Event::Tool(t));
    }
}

/// The files of one change (two when it moves one) and what they held before.
fn changed(c: &Value, cwd: &Path) -> Vec<Change> {
    let Some(path) = c["path"].as_str().map(|p| cwd.join(p)) else { return Vec::new() };
    let d = c["diff"].as_str().unwrap_or("");
    let patch = d.starts_with("@@") || d.starts_with("--- ");
    let moved = c["kind"]["move_path"].as_str().map(|p| Change { path: cwd.join(p), before: Before::Missing });
    let before = match c["kind"]["type"].as_str() {
        Some("add") => Before::Missing,
        Some("delete") if !patch => Before::Text(d.into()),
        Some("update") if patch && moved.is_none() => Before::Patch(d.into()),
        _ => Before::Unknown,
    };
    [Change { path, before }].into_iter().chain(moved).collect()
}

/// The lines of one changed file. New and deleted files come as their whole text.
fn change(c: &Value) -> String {
    let d = c["diff"].as_str().unwrap_or("");
    match c["kind"]["type"].as_str() {
        Some("add") if !d.starts_with("@@") => replaced("", d),
        Some("delete") if !d.starts_with("@@") => replaced(d, ""),
        _ => d
            .lines()
            .filter(|l| !l.starts_with("@@") && !l.starts_with("--- ") && !l.starts_with("+++ ") && !l.starts_with('\\'))
            .map(|l| format!("{l}\n"))
            .collect(),
    }
}

/// Errors of the service come as JSON inside the message.
fn failure(message: &str, info: &Value) -> Failure {
    let inner = serde_json::from_str::<Value>(message).ok().and_then(|v| v["error"]["message"].as_str().map(String::from));
    if info == "unauthorized" || message.contains("401 Unauthorized") {
        return Failure::Login;
    }
    Failure::Said(inner.unwrap_or_else(|| message.to_string()))
}

impl crate::Session for Session {
    fn start(&mut self) -> Vec<Value> {
        vec![self.call("initialize", json!({"clientInfo": {"name": "open_rustide", "title": "Open RustIDE", "version": env!("CARGO_PKG_VERSION")}}))]
    }

    fn receive(&mut self, m: &Value, out: &mut Vec<Value>) -> Vec<Event> {
        let mut ev = Vec::new();
        let Some(method) = m["method"].as_str() else {
            self.response(m, out, &mut ev);
            return ev;
        };
        if m.get("id").is_some() {
            self.request(m, out, &mut ev);
            return ev;
        }
        let p = &m["params"];
        // Helpers run in threads of their own.
        if p["threadId"].is_string() && self.thread.is_some() && p["threadId"].as_str() != self.thread.as_deref() {
            // The files they change matter all the same.
            if p["item"]["type"] == "fileChange" && matches!(method, "item/started" | "item/completed") {
                self.item(&p["item"], method == "item/completed", &mut ev);
            }
            return ev;
        }
        match method {
            "turn/started" => self.turn = p["turn"]["id"].as_str().map(String::from),
            "item/agentMessage/delta" => {
                ev.push(Event::Text { id: p["itemId"].as_str().unwrap_or("").into(), more: p["delta"].as_str().unwrap_or("").into() });
            }
            "item/started" => self.item(&p["item"], false, &mut ev),
            "item/completed" => self.item(&p["item"], true, &mut ev),
            "serverRequest/resolved" => {
                let key = p["requestId"].to_string();
                if self.asks.remove(&key).is_some() {
                    ev.push(Event::AskGone(key));
                }
            }
            "error" if p["willRetry"] != true => {
                self.failure = Some(failure(p["error"]["message"].as_str().unwrap_or(""), &p["error"]["codexErrorInfo"]));
            }
            "turn/completed" => {
                self.turn = None;
                let t = &p["turn"];
                let last = self.failure.take();
                let stopped = std::mem::take(&mut self.stopping) || t["status"] == "interrupted";
                let fail = (t["status"] == "failed" && !stopped).then(|| match t["error"]["message"].as_str() {
                    Some(e) => failure(e, &t["error"]["codexErrorInfo"]),
                    None => last.unwrap_or(Failure::Said("failed".into())),
                });
                ev.push(Event::Done(fail));
            }
            "warning" | "configWarning" => {
                ev.push(Event::Log(p["message"].as_str().or(p["summary"].as_str()).unwrap_or("").into()));
            }
            _ => {}
        }
        ev
    }

    fn send(&mut self, text: &str, images: &[Image]) -> Vec<Value> {
        self.stopping = false;
        self.failure = None;
        if self.thread.is_none() || self.unchecked.is_some() {
            self.waiting.push((text.into(), images.to_vec()));
            return Vec::new();
        }
        vec![self.turn(text, images)]
    }

    fn answer(&mut self, id: &str, a: &Answer) -> Vec<Value> {
        let Some((id, what)) = self.asks.remove(id) else { return Vec::new() };
        let yes = matches!(a, Answer::Allow | Answer::AllowAlways);
        let r = match what {
            Pending::Command | Pending::File => json!({"decision": match a {
                Answer::AllowAlways => "acceptForSession",
                Answer::Allow => "accept",
                _ => "decline",
            }}),
            Pending::Permissions(want) => json!({"permissions": if yes { want } else { json!({}) }, "scope": "turn"}),
            Pending::Questions(ids) => {
                let texts = if let Answer::Reply(t) = a { t.clone() } else { Vec::new() };
                let answers: serde_json::Map<String, Value> = ids.into_iter().zip(texts).map(|(i, t)| (i, json!({"answers": [t]}))).collect();
                json!({"answers": answers})
            }
            Pending::Elicitation => json!({"action": if yes { "accept" } else { "decline" }, "content": if yes { json!({}) } else { Value::Null }}),
        };
        vec![json!({"jsonrpc": "2.0", "id": id, "result": r})]
    }

    fn stop(&mut self) -> Vec<Value> {
        self.stopping = true;
        self.waiting.clear();
        // What waits for an answer is refused, or the turn would not end.
        let ids: Vec<String> = self.asks.keys().cloned().collect();
        let mut out: Vec<Value> = ids.iter().flat_map(|i| self.answer(i, &Answer::Deny)).collect();
        if let (Some(t), Some(turn)) = (self.thread.clone(), self.turn.clone()) {
            out.push(self.call("turn/interrupt", json!({"threadId": t, "turnId": turn})));
        }
        out
    }

    fn set_mode(&mut self, m: Mode) -> Vec<Value> {
        // Goes along with the next message.
        self.o.mode = m;
        Vec::new()
    }

    fn set_model(&mut self, m: Option<String>) -> Vec<Value> {
        self.o.model = m;
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session as _;

    fn ready(configured: &str) -> (Session, Vec<Event>, Vec<Value>) {
        let cwd = if cfg!(windows) { r"C:\p" } else { "/p" };
        let mut s = Session::new(&Options { provider: Provider::Codex, cwd: cwd.into(), ..Default::default() });
        s.start();
        assert!(s.send("oi", &[]).is_empty(), "nothing goes out before the thread exists");
        let mut out = Vec::new();
        let mut ev = s.receive(&json!({"id": 1, "result": {}}), &mut out);
        assert_eq!(out.iter().filter_map(|m| m["method"].as_str()).collect::<Vec<_>>(), ["initialized", "model/list", "thread/start"]);
        out.clear();
        ev.extend(s.receive(&json!({"id": 3, "result": {"thread": {"id": "th"}, "model": configured, "modelProvider": "openai"}}), &mut out));
        assert!(out.is_empty(), "the model is not checked yet");
        ev.extend(s.receive(&json!({"id": 2, "result": {"data": [{"model": "gpt-a", "displayName": "A", "description": "", "isDefault": true}]}}), &mut out));
        (s, ev, out)
    }

    #[test]
    fn a_model_the_account_lacks_is_swapped_for_the_default() {
        let (_, ev, out) = ready("gpt-x");
        assert!(ev.contains(&Event::Switched { from: "gpt-x".into(), to: "gpt-a".into() }), "{ev:?}");
        assert_eq!((out[0]["method"].as_str(), out[0]["params"]["model"].as_str()), (Some("turn/start"), Some("gpt-a")));
        let (_, ev, out) = ready("gpt-a");
        assert!(!ev.iter().any(|e| matches!(e, Event::Switched { .. })));
        assert!(out[0]["params"]["model"].is_null(), "the person's own choice is left alone");
        assert_eq!(out[0]["params"]["approvalPolicy"], "untrusted");
    }

    #[test]
    fn a_file_change_shows_its_diff_in_the_request() {
        let (mut s, _, _) = ready("gpt-a");
        let mut out = Vec::new();
        let file = s.o.cwd.join("a.rs").to_string_lossy().into_owned();
        let item = |status: &str| json!({"type": "fileChange", "id": "i1", "status": status, "changes": [{"path": file, "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-oi\n+ola\n"}]});
        s.receive(&json!({"method": "item/started", "params": {"threadId": "th", "item": item("inProgress")}}), &mut out);
        let ev =
            s.receive(&json!({"id": 0, "method": "item/fileChange/requestApproval", "params": {"itemId": "i1", "threadId": "th", "reason": null}}), &mut out);
        let Event::Ask(a) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!((a.tool.subject.as_str(), a.tool.diff.as_str()), ("a.rs", "-oi\n+ola\n"));
        assert_eq!(s.answer(&a.id, &Answer::Allow)[0], json!({"jsonrpc": "2.0", "id": 0, "result": {"decision": "accept"}}));
        let ev = s.receive(&json!({"method": "item/completed", "params": {"threadId": "th", "item": item("declined")}}), &mut out);
        assert!(matches!(&ev[0], Event::Tool(t) if t.status == Status::Failed));
        // Another thread's news is not ours.
        let text = json!({"type": "agentMessage", "id": "m", "text": "x"});
        assert!(s.receive(&json!({"method": "item/completed", "params": {"threadId": "outra", "item": text}}), &mut out).is_empty());
        // But the files it changes are.
        let ev = s.receive(&json!({"method": "item/completed", "params": {"threadId": "outra", "item": item("completed")}}), &mut out);
        let Event::Tool(t) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!(t.changes, [Change { path: file.into(), before: Before::Patch("@@ -1 +1 @@\n-oi\n+ola\n".into()) }]);
    }

    #[test]
    fn failures_and_stopping() {
        let (mut s, _, _) = ready("gpt-a");
        let mut out = Vec::new();
        let done =
            |status: &str, e: Value| json!({"method": "turn/completed", "params": {"threadId": "th", "turn": {"id": "u", "status": status, "error": e}}});
        let limit = json!({"message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded"});
        assert_eq!(s.receive(&done("failed", limit), &mut out), [Event::Done(Some(Failure::Said("You've hit your usage limit.".into())))]);
        let nested = json!({"message": r#"{"type":"error","error":{"message":"no such model"}}"#, "codexErrorInfo": "other"});
        assert_eq!(s.receive(&done("failed", nested), &mut out), [Event::Done(Some(Failure::Said("no such model".into())))]);
        assert_eq!(s.receive(&done("failed", json!({"message": "x", "codexErrorInfo": "unauthorized"})), &mut out), [Event::Done(Some(Failure::Login))]);

        s.receive(&json!({"method": "turn/started", "params": {"threadId": "th", "turn": {"id": "u2"}}}), &mut out);
        s.receive(
            &json!({"id": 9, "method": "item/commandExecution/requestApproval", "params": {"itemId": "c", "threadId": "th", "command": "rm -r x"}}),
            &mut out,
        );
        let sent = s.stop();
        assert_eq!(sent[0]["result"]["decision"], "decline");
        assert_eq!((sent[1]["method"].as_str(), sent[1]["params"]["turnId"].as_str()), (Some("turn/interrupt"), Some("u2")));
        assert_eq!(s.receive(&done("interrupted", Value::Null), &mut out), [Event::Done(None)]);
    }

    #[test]
    fn unknown_requests_are_refused_aloud() {
        let (mut s, _, _) = ready("gpt-a");
        let mut out = Vec::new();
        s.receive(&json!({"id": 4, "method": "item/tool/call", "params": {}}), &mut out);
        assert_eq!(out[0]["error"]["code"], -32601);
    }
}
