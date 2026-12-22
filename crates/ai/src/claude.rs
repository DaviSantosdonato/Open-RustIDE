//! Claude Code: `claude -p --input-format stream-json --output-format stream-json`. Permissions
//! come as `control_request`s (`--permission-prompt-tool stdio`), as in its Agent SDK.

use crate::*;
use serde_json::json;
use std::collections::HashMap;

pub fn args(o: &Options) -> Vec<String> {
    let mut a: Vec<String> =
        ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"].map(String::from).into();
    let mut put = |k: &str, v: &str| a.extend([k.to_string(), v.to_string()]);
    if let Some(m) = &o.model {
        put("--model", m);
    }
    if let Some(prompt) = &o.bare {
        put("--system-prompt", prompt);
        put("--tools", "");
        put("--setting-sources", "");
        put("--effort", "low");
        a.extend(["--strict-mcp-config", "--no-session-persistence"].map(String::from));
        return a;
    }
    put("--permission-prompt-tool", "stdio");
    put("--permission-mode", mode_name(o.mode));
    if let Some(s) = &o.resume {
        put("--resume", s);
    }
    if o.rattle.is_some() {
        put("--mcp-config", &rattle_file(o).to_string_lossy());
    }
    a
}

/// A file and not the text itself: quotes do not survive the `.cmd` npm installs on Windows.
pub fn rattle_file(o: &Options) -> PathBuf {
    o.data.join("rattle-mcp.json")
}

pub fn rattle_config(exe: &Path) -> String {
    json!({"mcpServers": {"rattle": {"command": exe.to_string_lossy(), "args": ["--mcp"]}}}).to_string()
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Ask => "default",
        Mode::Edit => "acceptEdits",
        Mode::Plan => "plan",
    }
}

#[derive(Default)]
pub struct Session {
    next: u64,
    /// The text being written now, and how many came before.
    open: Option<String>,
    texts: u64,
    tools: HashMap<String, Tool>,
    /// Permission requests waiting: input and what "always" would add.
    asks: HashMap<String, (Value, Value)>,
    stopping: bool,
    cwd: PathBuf,
}

impl Session {
    fn control(&mut self, request: Value) -> Vec<Value> {
        self.next += 1;
        vec![json!({"type": "control_request", "request_id": format!("rustide-{}", self.next), "request": request})]
    }

    fn new_text(&mut self) -> String {
        self.texts += 1;
        format!("t{}", self.texts)
    }

    /// `inner`: from a helper it started. Only the files those change matter here.
    fn assistant(&mut self, m: &Value, inner: bool, ev: &mut Vec<Event>) {
        // A failure of the service, written as if it were an answer; the result repeats it.
        if m["error"].is_string() {
            if !inner {
                self.open = None;
            }
            return;
        }
        for b in m["message"]["content"].as_array().into_iter().flatten() {
            match b["type"].as_str() {
                Some("text") if !inner => {
                    let id = self.open.take().unwrap_or_else(|| self.new_text());
                    ev.push(Event::TextDone { id, text: b["text"].as_str().unwrap_or("").into() });
                }
                Some("tool_use") => {
                    let t = tool(b["id"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or(""), &b["input"], &self.cwd);
                    if inner && t.kind != Kind::Edit {
                        continue;
                    }
                    self.tools.insert(t.id.clone(), t.clone());
                    // These come as questions of their own.
                    if !matches!(t.name.as_str(), "AskUserQuestion" | "ExitPlanMode" | "TodoWrite" | "ToolSearch") {
                        ev.push(Event::Tool(t));
                    }
                }
                _ => {}
            }
        }
    }

    fn results(&mut self, m: &Value, ev: &mut Vec<Event>) {
        for b in m["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_result") {
            let Some(mut t) = b["tool_use_id"].as_str().and_then(|id| self.tools.remove(id)) else { continue };
            if matches!(t.name.as_str(), "AskUserQuestion" | "ExitPlanMode" | "TodoWrite" | "ToolSearch") {
                continue;
            }
            let failed = b["is_error"] == true;
            t.status = if failed { Status::Failed } else { Status::Ok };
            let text = match &b["content"] {
                Value::String(s) => s.clone(),
                Value::Array(a) => a.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"),
                _ => String::new(),
            };
            // What it read is in the file; what it changed is in the diff.
            if failed || !matches!(t.kind, Kind::Read | Kind::Edit) {
                t.output = clip(text.trim_end(), 6000);
            }
            let r = &m["tool_use_result"];
            if let Some(c) = t.changes.first_mut().filter(|_| !failed) {
                c.before = match r["originalFile"].as_str() {
                    Some(text) => Before::Text(text.into()),
                    None if r["type"] == "create" => Before::Missing,
                    None => Before::Unknown,
                };
            }
            if let Some(hunks) = r["structuredPatch"].as_array().filter(|h| !h.is_empty()) {
                let line = |l: &Value| l.as_str().map(|l| format!("{l}\n"));
                t.diff = clip(&hunks.iter().flat_map(|h| h["lines"].as_array().into_iter().flatten().filter_map(line)).collect::<String>(), 20000);
            }
            ev.push(Event::Tool(t));
        }
    }

    fn permission(&mut self, m: &Value, out: &mut Vec<Value>, ev: &mut Vec<Event>) {
        let (id, r) = (m["request_id"].as_str().unwrap_or("").to_string(), &m["request"]);
        if r["subtype"] != "can_use_tool" {
            out.push(json!({"type": "control_response", "response": {"subtype": "error", "request_id": id, "error": "not supported"}}));
            return;
        }
        let input = &r["input"];
        let t = tool(r["tool_use_id"].as_str().unwrap_or(""), r["tool_name"].as_str().unwrap_or(""), input, &self.cwd);
        // "Always" lasts for this conversation: nothing is written to the person's settings.
        let mut always = r["permission_suggestions"].clone();
        for s in always.as_array_mut().into_iter().flatten() {
            s["destination"] = json!("session");
        }
        let questions = if t.name == "AskUserQuestion" {
            let option = |o: &Value| Some((o["label"].as_str()?.to_string(), o["description"].as_str().unwrap_or("").to_string()));
            let list = input["questions"].as_array().into_iter().flatten().map(|q| Question {
                id: q["question"].as_str().unwrap_or("").into(),
                text: q["question"].as_str().unwrap_or("").into(),
                options: q["options"].as_array().into_iter().flatten().filter_map(option).collect(),
                many: q["multiSelect"] == true,
            });
            list.collect()
        } else {
            Vec::new()
        };
        let plan = input["plan"].as_str().filter(|_| t.name == "ExitPlanMode");
        ev.push(Event::Ask(Ask {
            id: id.clone(),
            reason: plan.or(r["decision_reason"].as_str()).unwrap_or("").into(),
            remember: always.as_array().is_some_and(|a| !a.is_empty()) && plan.is_none(),
            questions,
            tool: t,
        }));
        self.asks.insert(id, (input.clone(), always));
    }
}

impl crate::Session for Session {
    fn start(&mut self) -> Vec<Value> {
        self.control(json!({"subtype": "initialize"}))
    }

    fn receive(&mut self, m: &Value, out: &mut Vec<Value>) -> Vec<Event> {
        let mut ev = Vec::new();
        // What helpers it starts say to it is not part of this conversation.
        let inner = m["parent_tool_use_id"].is_string();
        match m["type"].as_str().unwrap_or("") {
            "control_response" => {
                if let Some(list) = m["response"]["response"]["models"].as_array() {
                    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
                    ev.push(Event::Models(
                        list.iter().map(|x| Model { id: s(&x["value"]), name: s(&x["displayName"]), detail: s(&x["description"]) }).collect(),
                    ));
                }
                if m["response"]["subtype"] == "error" {
                    ev.push(Event::Log(m["response"]["error"].to_string()));
                }
            }
            "control_request" => self.permission(m, out, &mut ev),
            "control_cancel_request" => {
                if let Some(id) = m["request_id"].as_str() {
                    self.asks.remove(id);
                    ev.push(Event::AskGone(id.into()));
                }
            }
            "system" if m["subtype"] == "init" => {
                self.cwd = PathBuf::from(m["cwd"].as_str().unwrap_or(""));
                ev.extend(m["session_id"].as_str().map(|s| Event::Session(s.into())));
                ev.extend(m["model"].as_str().map(|s| Event::Using(s.into())));
            }
            "stream_event" if !inner => {
                let e = &m["event"];
                match (e["type"].as_str().unwrap_or(""), e["content_block"]["type"].as_str(), e["delta"]["type"].as_str()) {
                    ("content_block_start", Some("text"), _) => self.open = Some(self.new_text()),
                    ("content_block_start", Some("thinking"), _) => ev.push(Event::Thinking),
                    ("content_block_delta", _, Some("text_delta")) => {
                        let id = self.open.clone().unwrap_or_else(|| self.new_text());
                        self.open = Some(id.clone());
                        ev.push(Event::Text { id, more: e["delta"]["text"].as_str().unwrap_or("").into() });
                    }
                    _ => {}
                }
            }
            "assistant" => self.assistant(m, inner, &mut ev),
            "user" => self.results(m, &mut ev),
            "result" => {
                self.open = None;
                let stopped = std::mem::take(&mut self.stopping);
                let fail = (m["is_error"] == true && !stopped).then(|| {
                    let list = m["errors"].as_array().map(|a| a.iter().filter_map(|e| e.as_str()).collect::<Vec<_>>().join("\n"));
                    let text = m["result"].as_str().map(String::from).or(list).filter(|t| !t.is_empty());
                    let text = text.unwrap_or_else(|| m["subtype"].as_str().unwrap_or("error").to_string());
                    let l = text.to_lowercase();
                    if l.contains("/login") || l.contains("not logged in") || l.contains("oauth token has expired") {
                        Failure::Login
                    } else {
                        Failure::Said(text)
                    }
                });
                ev.push(Event::Done(fail));
            }
            _ => {}
        }
        ev
    }

    fn send(&mut self, text: &str, images: &[Image]) -> Vec<Value> {
        self.stopping = false;
        let picture = |i: &Image| json!({"type": "image", "source": {"type": "base64", "media_type": i.media, "data": i.base64}});
        let mut content: Vec<Value> = images.iter().map(picture).collect();
        // An empty text is refused by the service.
        if !text.is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
        vec![json!({"type": "user", "message": {"role": "user", "content": content}})]
    }

    fn answer(&mut self, id: &str, a: &Answer) -> Vec<Value> {
        let Some((mut input, always)) = self.asks.remove(id) else { return Vec::new() };
        let r = match a {
            Answer::Deny => json!({"behavior": "deny", "message": "The user declined this action in Open RustIDE."}),
            Answer::Allow => json!({"behavior": "allow", "updatedInput": input}),
            Answer::AllowAlways => json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": always}),
            Answer::Reply(list) => {
                let asked = input["questions"].as_array().into_iter().flatten().filter_map(|q| q["question"].as_str().map(String::from));
                let answers: serde_json::Map<String, Value> = asked.zip(list.iter().map(|t| json!(t))).collect();
                input["answers"] = Value::Object(answers);
                json!({"behavior": "allow", "updatedInput": input})
            }
        };
        vec![json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": r}})]
    }

    fn stop(&mut self) -> Vec<Value> {
        self.stopping = true;
        self.asks.clear();
        self.control(json!({"subtype": "interrupt"}))
    }

    fn set_mode(&mut self, m: Mode) -> Vec<Value> {
        self.control(json!({"subtype": "set_permission_mode", "mode": mode_name(m)}))
    }

    fn set_model(&mut self, m: Option<String>) -> Vec<Value> {
        self.control(json!({"subtype": "set_model", "model": m.unwrap_or_else(|| "default".into())}))
    }
}

fn tool(id: &str, name: &str, input: &Value, cwd: &Path) -> Tool {
    let s = |k: &str| input[k].as_str().unwrap_or("");
    let (kind, subject) = match name {
        "Read" | "NotebookRead" => (Kind::Read, short_path(s("file_path"), cwd)),
        "Edit" | "Write" | "MultiEdit" => (Kind::Edit, short_path(s("file_path"), cwd)),
        "NotebookEdit" => (Kind::Edit, short_path(s("notebook_path"), cwd)),
        "Bash" | "PowerShell" => (Kind::Run, s("command").to_string()),
        "Grep" | "Glob" => (Kind::Search, s("pattern").to_string()),
        "WebSearch" => (Kind::Web, s("query").to_string()),
        "WebFetch" => (Kind::Web, s("url").to_string()),
        "Task" | "Agent" => (Kind::Task, s("description").to_string()),
        _ => {
            // The first short text it was given tells which one this is.
            let first = input.as_object().into_iter().flatten().find_map(|(_, v)| v.as_str());
            (Kind::Other, clip(first.unwrap_or("").lines().next().unwrap_or(""), 120))
        }
    };
    let diff = match name {
        "Edit" => replaced(s("old_string"), s("new_string")),
        "Write" => replaced("", s("content")),
        "MultiEdit" => {
            let one = |e: &Value| replaced(e["old_string"].as_str().unwrap_or(""), e["new_string"].as_str().unwrap_or(""));
            input["edits"].as_array().into_iter().flatten().map(one).collect()
        }
        _ => String::new(),
    };
    let changed = input["file_path"].as_str().or(input["notebook_path"].as_str()).filter(|_| kind == Kind::Edit);
    let changes = changed.map(|p| Change { path: cwd.join(p), before: Before::Unknown }).into_iter().collect();
    Tool { id: id.into(), kind, name: name.into(), subject, diff: clip(&diff, 20000), output: String::new(), status: Status::Running, changes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session as _;

    fn feed(s: &mut Session, lines: &[Value]) -> (Vec<Event>, Vec<Value>) {
        let mut out = Vec::new();
        let ev = lines.iter().flat_map(|l| s.receive(l, &mut out)).collect();
        (ev, out)
    }

    #[test]
    fn a_text_is_streamed_and_then_settled_under_the_same_id() {
        let mut s = Session::default();
        let delta = |t: &str| json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": t}}, "parent_tool_use_id": null});
        let (ev, _) = feed(
            &mut s,
            &[
                json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}, "parent_tool_use_id": null}),
                delta("Tro"),
                delta("quei"),
                json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Troquei"}]}, "parent_tool_use_id": null}),
                json!({"type": "result", "subtype": "success", "is_error": false, "result": "Troquei"}),
            ],
        );
        let id = "t1".to_string();
        assert_eq!(
            ev,
            [
                Event::Text { id: id.clone(), more: "Tro".into() },
                Event::Text { id: id.clone(), more: "quei".into() },
                Event::TextDone { id, text: "Troquei".into() },
                Event::Done(None)
            ]
        );
    }

    #[test]
    fn an_edit_asks_first_and_ends_with_the_real_diff() {
        let mut s = Session::default();
        let cwd = if cfg!(windows) { r"C:\p" } else { "/p" };
        let file = Path::new(cwd).join("a.rs").to_string_lossy().into_owned();
        let input = json!({"file_path": file, "old_string": "oi", "new_string": "ola", "replace_all": false});
        let (ev, _) = feed(
            &mut s,
            &[
                json!({"type": "system", "subtype": "init", "cwd": cwd, "session_id": "s1", "model": "claude-x"}),
                json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "u1", "name": "Edit", "input": input}]}, "parent_tool_use_id": null}),
                json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool", "tool_name": "Edit", "input": input, "tool_use_id": "u1",
                       "permission_suggestions": [{"type": "addRules", "destination": "localSettings"}]}}),
            ],
        );
        assert_eq!(ev[0], Event::Session("s1".into()));
        let Event::Ask(a) = ev.last().unwrap() else { panic!("{ev:?}") };
        assert_eq!((a.tool.subject.as_str(), a.tool.diff.as_str(), a.remember), ("a.rs", "-oi\n+ola\n", true));
        // "Always" stays in this conversation.
        let r = s.answer("r1", &Answer::AllowAlways);
        assert_eq!(r[0]["response"]["response"]["updatedPermissions"][0]["destination"], "session");
        assert_eq!(r[0]["response"]["response"]["updatedInput"], input);
        assert!(s.answer("r1", &Answer::Allow).is_empty(), "each request is answered once");
        let (ev, _) = feed(
            &mut s,
            &[json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "u1", "content": "updated"}]}, "parent_tool_use_id": null,
                     "tool_use_result": {"originalFile": "fn oi()\n", "structuredPatch": [{"lines": ["-fn oi()", "+fn ola()"]}]}})],
        );
        let Event::Tool(t) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!((t.status, t.diff.as_str(), t.output.as_str()), (Status::Ok, "-fn oi()\n+fn ola()\n", ""));
        assert_eq!(t.changes, [Change { path: file.into(), before: Before::Text("fn oi()\n".into()) }]);
    }

    #[test]
    fn files_changed_by_helpers_are_told_and_the_rest_is_not() {
        let mut s = Session::default();
        let say = |b: Value| json!({"type": "assistant", "message": {"content": [b]}, "parent_tool_use_id": "task"});
        let (ev, _) = feed(
            &mut s,
            &[
                say(json!({"type": "text", "text": "pensando"})),
                say(json!({"type": "tool_use", "id": "r", "name": "Read", "input": {"file_path": "a.rs"}})),
                say(json!({"type": "tool_use", "id": "w", "name": "Write", "input": {"file_path": "novo.rs", "content": "x"}})),
                json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "w", "content": "ok"}]}, "parent_tool_use_id": "task",
                       "tool_use_result": {"type": "create", "originalFile": null, "structuredPatch": []}}),
            ],
        );
        assert_eq!(ev.len(), 2, "{ev:?}");
        let Event::Tool(t) = &ev[1] else { panic!("{ev:?}") };
        assert_eq!((t.subject.as_str(), &t.changes[0].before), ("novo.rs", &Before::Missing));
    }

    #[test]
    fn pictures_go_before_the_words() {
        let i = Image { path: "a.png".into(), media: "image/png".into(), base64: "AAAA".into() };
        let v = Session::default().send("o que é?", std::slice::from_ref(&i));
        let c = &v[0]["message"]["content"];
        assert_eq!((&c[0]["source"]["media_type"], &c[0]["source"]["data"], &c[1]["text"]), (&json!("image/png"), &json!("AAAA"), &json!("o que é?")));
        assert_eq!(Session::default().send("", &[i])[0]["message"]["content"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn questions_are_answered_by_their_text() {
        let mut s = Session::default();
        let input = json!({"questions": [{"question": "Qual banco?", "options": [{"label": "SQLite", "description": "um arquivo"}], "multiSelect": false}]});
        let (ev, _) = feed(
            &mut s,
            &[json!({"type": "control_request", "request_id": "q", "request": {"subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": input}})],
        );
        let Event::Ask(a) = &ev[0] else { panic!("{ev:?}") };
        assert_eq!(a.questions[0].options[0].0, "SQLite");
        let r = s.answer("q", &Answer::Reply(vec!["SQLite".into()]));
        assert_eq!(r[0]["response"]["response"]["updatedInput"]["answers"]["Qual banco?"], "SQLite");
    }

    #[test]
    fn failures_say_what_happened() {
        let mut s = Session::default();
        let bad = |t: &str| json!({"type": "result", "subtype": "success", "is_error": true, "result": t});
        assert_eq!(feed(&mut s, &[bad("Not logged in · Please run /login")]).0, [Event::Done(Some(Failure::Login))]);
        assert_eq!(feed(&mut s, &[bad("Limit reached")]).0, [Event::Done(Some(Failure::Said("Limit reached".into())))]);
        // Stopping on purpose is no failure.
        s.stop();
        assert_eq!(feed(&mut s, &[json!({"type": "result", "subtype": "error_during_execution", "is_error": true})]).0, [Event::Done(None)]);
        // An unknown request gets an answer, so the assistant does not wait for ever.
        let (_, out) = feed(&mut s, &[json!({"type": "control_request", "request_id": "x", "request": {"subtype": "hook_callback"}})]);
        assert_eq!(out[0]["response"]["subtype"], "error");
    }

    #[test]
    fn the_command_line_follows_the_options() {
        let o = Options { mode: Mode::Edit, resume: Some("s".into()), rattle: Some("/x/o".into()), ..Default::default() };
        let a = args(&o).join(" ");
        assert!(a.contains("--permission-mode acceptEdits") && a.contains("--resume s") && a.contains("rattle-mcp.json"), "{a}");
        assert!(!a.contains("dangerously") && !a.contains("--model"), "{a}");
        let b = args(&Options { bare: Some("p".into()), ..Default::default() });
        let at = b.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(b[at + 1], "", "suggestions have no tools");
    }
}
