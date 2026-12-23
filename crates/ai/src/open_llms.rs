//! Open-LLMs, the project's sibling that runs models on this computer's processor. The editor
//! uses the server the person left open or starts one of its own, with no window, that ends
//! with the editor.
//!
//! Its service takes text only, so tools are explained to the model in words and what it asks
//! for is read from what it writes.

use crate::*;
use serde_json::json;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

pub const ID: &str = "openllms";
/// Said when it is not on this computer.
pub const MISSING: &str = "Open-LLMs was not found on this computer";
/// Said when the model keeps failing at the same point.
pub const STUCK: &str = "the model could not use the tools after several tries";
/// Rounds in a row in which nothing worked before giving up.
pub const TRIES: usize = 4;
/// Characters of a result of a tool: a model on the processor reads slowly.
pub const RESULT: usize = 8_000;
/// And of the project's own notes for assistants.
pub const NOTES: usize = 4_000;

const OPEN: &str = "<tool_call>";
const CLOSE: &str = "</tool_call>";
const RESPONSE: &str = "<tool_response>";
/// After each result: small models forget what comes next.
fn go_on(asked: &str, language: &str) -> String {
    let asked = clip(asked.lines().next().unwrap_or(""), 200);
    format!("Go on with the request: \"{asked}\"\nIf a file still has to change, call edit_file now; do not ask. If all is done, say so briefly.\n{language}")
}

struct Engine {
    child: Child,
    /// When it closes, also because the editor ended, the server ends.
    _stdin: Option<ChildStdin>,
    url: String,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

fn file_name() -> &'static str {
    if cfg!(windows) {
        "open-llms.exe"
    } else {
        "open-llms"
    }
}

/// Where it is installed: `configured`, the PATH or where its installers put it.
pub fn find(configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        return rustide_rpc::which(configured.trim());
    }
    if let Some(p) = rustide_rpc::which("open-llms") {
        return Some(p);
    }
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut dirs = Vec::new();
    if cfg!(windows) {
        dirs.extend(var("LOCALAPPDATA").map(|d| d.join("Programs").join("open-llms")));
    } else {
        dirs.push("/usr/local/bin".into());
    }
    dirs.extend(var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| h.join(".local").join("bin")));
    dirs.into_iter().map(|d| d.join(file_name())).find(|p| p.is_file())
}

/// The file as the site gives it, still in the downloads. Not started before the person says so.
pub fn downloaded() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let dir = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads");
    ["open-llms-windows-amd64.exe", "open-llms-windows-arm64.exe"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

fn answers(url: &str) -> bool {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_millis(1500)).redirects(0).build();
    let Ok(r) = agent.get(&format!("{url}/status")).call() else { return false };
    let mut s = String::new();
    let _ = r.into_reader().take(100_000).read_to_string(&mut s);
    serde_json::from_str::<Value>(&s).is_ok_and(|v| v["versao"].is_string())
}

/// The address to talk to, starting the server when there is none. `None`: not installed.
pub fn ready(program: &Path) -> Result<Option<String>, String> {
    let mut engine = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = engine.as_mut() {
        if matches!(e.child.try_wait(), Ok(None)) {
            return Ok(Some(e.url.clone()));
        }
        *engine = None;
    }
    let usual = service(ID).map_or("", |s| s.url);
    if answers(usual) {
        return Ok(Some(usual.into()));
    }
    if program.as_os_str().is_empty() {
        return Ok(None);
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    let mut c = Command::new(program);
    c.args(["api", "--porta", &port.to_string(), "--com-o-app"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    rustide_rpc::no_console_window(&mut c);
    let mut child = c.spawn().map_err(|e| format!("{}: {e}", program.display()))?;
    let (tx, rx) = channel();
    let (out, err) = (child.stdout.take(), child.stderr.take());
    std::thread::spawn(move || {
        for l in out.into_iter().flat_map(|o| BufReader::new(o).lines().map_while(Result::ok)) {
            if l.contains("API em") {
                let _ = tx.send(Ok(()));
            }
        }
        let _ = tx.send(Err(()));
    });
    let (say, said) = channel();
    std::thread::spawn(move || {
        let mut last = String::new();
        for l in err.into_iter().flat_map(|e| BufReader::new(e).lines().map_while(Result::ok)) {
            if !l.trim().is_empty() {
                last = l.trim().to_string();
            }
        }
        let _ = say.send(last);
    });
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(())) => {
            let url = format!("http://127.0.0.1:{port}/v1");
            *engine = Some(Engine { _stdin: child.stdin.take(), child, url: url.clone() });
            Ok(Some(url))
        }
        r => {
            let _ = child.kill();
            let _ = child.wait();
            let last = said.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
            let late = matches!(r, Err(RecvTimeoutError::Timeout));
            Err(if last.is_empty() { if late { "it took too long to start" } else { "it closed while starting" }.into() } else { last })
        }
    }
}

/// Ends the server this editor started.
pub fn stop() {
    let e = ENGINE.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(mut e) = e {
        e._stdin = None;
        for _ in 0..40 {
            if matches!(e.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = e.child.kill();
        let _ = e.child.wait();
    }
}

/// A model of its catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub id: String,
    pub name: String,
    pub size_gb: f64,
    pub downloaded: bool,
    /// 0: fits in this computer's memory; 1: tight; 2: does not fit.
    pub fit: u64,
}

pub fn catalog(v: &Value) -> Vec<Local> {
    let one = |m: &Value| {
        let i = &m["open_llms"];
        let id = m["id"].as_str()?.to_string();
        Some(Local {
            name: i["nome"].as_str().unwrap_or(&id).into(),
            size_gb: i["tamanho_gb"].as_f64().unwrap_or(0.0),
            downloaded: i["baixada"] == true,
            fit: i["cabe"].as_u64().unwrap_or(0),
            id,
        })
    };
    let mut l: Vec<Local> = v["data"].as_array().into_iter().flatten().filter_map(one).collect();
    l.sort_by_key(|m| (!m.downloaded, m.fit));
    l
}

/// What it is doing before the answer (downloading, loading), in its own words.
pub fn doing(v: &Value) -> Option<String> {
    let o = &v["open_llms"];
    let s = o["status"].as_str().filter(|s| !s.is_empty())?;
    let (done, total) = (o["feito"].as_f64().unwrap_or(0.0), o["total"].as_f64().unwrap_or(0.0));
    Some(if total > 0.0 { format!("{s} {:.0}%", (done / total * 100.0).min(100.0)) } else { s.into() })
}

/// The tools, for the end of the system prompt.
pub fn explain(tools: &Value) -> String {
    let mut s = String::from(
        "\n\n# Tools\n\n\
You work on the project only through these tools. To use one, write exactly this and nothing after it:\n\n\
<tool_call>\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"src/main.rs\"}}\n</tool_call>\n\n\
The editor runs it and sends you the result in <tool_response>. Never write a <tool_response> yourself, and never say you changed a file \
or ran a command without the tool. Code shown in an answer changes nothing: when a change was asked for, call edit_file at once, without \
asking first, because the editor itself asks the person to allow it. When nothing is left to do, answer without a tool, in the language the person writes in. ? marks what may be left out.\n",
    );
    for t in tools.as_array().into_iter().flatten() {
        let need = |k: &str| t["parameters"]["required"].as_array().is_some_and(|r| r.iter().any(|x| x == k));
        let mut args: Vec<String> =
            t["parameters"]["properties"].as_object().into_iter().flatten().map(|(k, _)| if need(k) { k.clone() } else { format!("{k}?") }).collect();
        args.sort_by_key(|a| a.ends_with('?'));
        s.push_str(&format!("\n- {}({}): {}", t["name"].as_str().unwrap_or(""), args.join(", "), t["description"].as_str().unwrap_or("")));
    }
    s
}

/// How much of the text so far is for the person: nothing from the first call on, nor the
/// beginning of what may be one.
pub fn visible(text: &str) -> &str {
    let end = [OPEN, RESPONSE].iter().filter_map(|t| text.find(t)).min();
    if let Some(i) = end {
        return text[..i].trim_end();
    }
    let held = (1..OPEN.len().max(RESPONSE.len())).rev().find(|n| [OPEN, RESPONSE].iter().any(|t| *n < t.len() && text.ends_with(&t[..*n]))).unwrap_or(0);
    &text[..text.len() - held]
}

/// It began to make up the result: the rest is not worth waiting for.
pub fn enough(text: &str) -> bool {
    text.contains(RESPONSE)
}

/// Whether a quote at the end of what came before `rest` closes the text: what follows is the
/// end of the JSON, the next name or the value of this one.
fn closes(rest: &str, name: bool) -> bool {
    let r = rest.trim_start();
    if name {
        return r.starts_with(':');
    }
    if r.trim_matches(|c: char| c == '}' || c == ']' || c.is_whitespace()).is_empty() {
        return true;
    }
    let next = r.trim_start_matches('}').trim_start();
    let Some(next) = next.strip_prefix(',').map(str::trim_start).and_then(|n| n.strip_prefix('"')) else { return false };
    let word = next.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
    word.len() < next.len() && word.strip_prefix('"').is_some_and(|w| w.trim_start().starts_with(':'))
}

/// What small models get wrong inside the texts of a JSON: line breaks, tabs, quotes and
/// backslashes of the code, written as they are.
fn repaired(s: &str) -> String {
    let (mut out, mut inside, mut name) = (String::new(), false, false);
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if !inside {
            if c == '"' {
                inside = true;
                name = out.trim_end().ends_with(['{', ',']);
            }
            out.push(c);
            continue;
        }
        match c {
            '\\' => {
                out.push('\\');
                match it.peek() {
                    Some((_, n)) if "\"\\/bfnrtu".contains(*n) => {
                        out.push(*n);
                        it.next();
                    }
                    _ => out.push('\\'),
                }
            }
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => {}
            '"' if closes(&s[i + 1..], name) => {
                inside = false;
                out.push('"');
            }
            '"' => out.push_str("\\\""),
            c => out.push(c),
        }
    }
    out
}

fn unfenced(s: &str) -> &str {
    let s = s.trim();
    let Some(rest) = s.strip_prefix("```") else { return s };
    let rest = rest.split_once('\n').map_or(rest, |(_, r)| r);
    rest.trim_end().strip_suffix("```").unwrap_or(rest).trim()
}

/// Name and arguments. Arguments that are not a JSON come as written: the model is told.
fn call(s: &str) -> Option<(String, String)> {
    let s = unfenced(s);
    let v: Value = serde_json::from_str(s).ok().or_else(|| {
        // The last brace is often forgotten.
        let r = repaired(s);
        ["", "}", "}}"].iter().find_map(|end| serde_json::from_str(&format!("{r}{end}")).ok())
    })?;
    let name = v["name"].as_str()?.to_string();
    let args = ["arguments", "parameters"].iter().map(|k| &v[*k]).find(|a| !a.is_null());
    Some((name, args.map_or("{}".into(), |a| a.as_str().map_or(a.to_string(), String::from))))
}

/// Without a result it made up.
pub fn own(text: &str) -> &str {
    text.split(RESPONSE).next().unwrap_or("").trim_end()
}

/// The calls in a whole answer.
pub fn calls(text: &str, tools: &Value) -> Vec<(String, String)> {
    let known = |n: &str| tools.as_array().into_iter().flatten().any(|t| t["name"] == n);
    let own = own(text);
    let mut out = Vec::new();
    for part in own.split(OPEN).skip(1) {
        let inner = part.split(CLOSE).next().unwrap_or("");
        out.push(call(inner).unwrap_or_else(|| ("tool".into(), inner.trim().into())));
    }
    if out.is_empty() {
        // Some forget the marks and write only the JSON.
        out.extend(call(own).filter(|(n, _)| known(n)));
    }
    out
}

/// A request: tools in words, their results as messages of the person.
pub fn body(model: &str, system: &str, messages: &[Value], tools: &Value, language: &str) -> Value {
    let with_tools = tools.as_array().is_some_and(|t| !t.is_empty());
    let system = if with_tools {
        format!("{system}{}{}", explain(tools), if language.is_empty() { String::new() } else { format!("\n\n{language}") })
    } else {
        system.to_string()
    };
    let mut out = vec![json!({"role": "system", "content": system})];
    let mut asked = "";
    for m in messages {
        if let Some(t) = m["user"].as_str() {
            asked = t;
            out.push(json!({"role": "user", "content": t}));
        } else if let Some(t) = m["assistant"].as_str() {
            // As it wrote it, calls included.
            out.push(json!({"role": "assistant", "content": m["raw"]["said"].as_str().unwrap_or(t)}));
        }
        if let Some(l) = m["results"].as_array() {
            let one = |r: &Value| {
                let text = r["text"].as_str().unwrap_or("");
                let failed = if r["failed"] == true { "Failed: " } else { "" };
                let more = if text.chars().count() > RESULT { "\n(cut here; ask for a smaller part)" } else { "" };
                format!("{RESPONSE}\n{failed}{}{more}\n</tool_response>", clip(text, RESULT))
            };
            out.push(json!({"role": "user", "content": format!("{}\n{}", l.iter().map(one).collect::<Vec<_>>().join("\n"), go_on(asked, language))}));
        }
    }
    // Code is not to become something its memory "knows" about the person.
    json!({"model": model, "messages": out, "stream": true, "open_llms": {"sem_memoria": true, "memoria_auto": false}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Value {
        json!([{"name": "edit_file", "description": "Edit.", "parameters": {"properties": {"path": {}, "all": {}}, "required": ["path"]}}])
    }

    #[test]
    fn a_call_is_read_and_not_shown() {
        let t = "Vou mudar.\n<tool_call>\n{\"name\": \"edit_file\", \"arguments\": {\"path\": \"a\", \"x\": \"um\ndois\"}}\n</tool_call>\n<tool_response>feito";
        assert_eq!(visible(t), "Vou mudar.");
        assert!(enough(t));
        let c = calls(t, &tools());
        assert_eq!(c.len(), 1);
        assert_eq!(serde_json::from_str::<Value>(&c[0].1).unwrap()["x"], "um\ndois");
        // As it comes, nothing of the mark shows.
        for i in (0..t.len()).filter(|i| t.is_char_boundary(*i)) {
            assert!(!visible(&t[..i]).contains('<'), "{i}");
        }
        assert_eq!(visible("a < b"), "a < b");
    }

    #[test]
    fn calls_written_in_other_ways() {
        assert_eq!(
            calls("```json\n{\"name\": \"edit_file\", \"parameters\": {\"path\": \"a\"}}\n```", &tools()),
            [("edit_file".into(), "{\"path\":\"a\"}".into())]
        );
        assert!(calls("{\"name\": \"outra\", \"arguments\": {}}", &tools()).is_empty());
        assert!(calls("É assim: {\"name\": \"edit_file\"}", &tools()).is_empty());
        // Broken: kept as it is, so the model is told.
        assert_eq!(calls("<tool_call>{\"name\": </tool_call>", &tools())[0].0, "tool");
        assert_eq!(calls("<tool_call>{\"name\": \"edit_file\", \"arguments\": {}}", &tools()).len(), 1);
        // As Qwen3 4B wrote it: the quotes of the code bare, and the last brace missing.
        let t = "<tool_call>\n{\"name\": \"edit_file\", \"arguments\": {\"path\": \"a.py\", \"old_text\": \"def f(a):\\n    \"\"\"Doc.\"\"\"\\n    g(\"x\", \"y\")\", \"new_text\": \"r\"\\d\"\", \"all\": true}\n</tool_call>";
        let c = calls(t, &tools());
        let v: Value = serde_json::from_str(&c[0].1).unwrap();
        assert_eq!((c[0].0.as_str(), &v["path"], &v["all"]), ("edit_file", &json!("a.py"), &json!(true)));
        assert_eq!(v["old_text"], "def f(a):\n    \"\"\"Doc.\"\"\"\n    g(\"x\", \"y\")");
        assert_eq!(v["new_text"], "r\"\\d\"");
    }

    #[test]
    fn a_request_has_the_tools_in_words() {
        let m = [
            json!({"user": "oi"}),
            json!({"assistant": "Vou ver.", "raw": {"said": "Vou ver.<tool_call>x</tool_call>"}}),
            json!({"results": [{"text": "a".repeat(RESULT + 5), "failed": true}]}),
        ];
        let b = body("q", "s", &m, &tools(), "Responda em português.");
        assert!(b["messages"][0]["content"].as_str().unwrap().contains("- edit_file(path, all?): Edit."));
        assert_eq!(b["messages"][2]["content"], "Vou ver.<tool_call>x</tool_call>");
        let r = b["messages"][3]["content"].as_str().unwrap();
        assert!(
            r.starts_with("<tool_response>\nFailed: aaa")
                && r.contains("cut here")
                && r.contains("request: \"oi\"")
                && r.ends_with("Responda em português.")
                && r.len() < RESULT + 500
        );
        assert_eq!((&b["open_llms"]["sem_memoria"], &b["tools"]), (&json!(true), &Value::Null));
        assert_eq!(body("q", "s", &[], &json!([]), "")["messages"][0]["content"], "s");
    }

    #[test]
    fn its_models_and_what_it_is_doing() {
        let v = json!({"data": [
            {"id": "g", "open_llms": {"nome": "Grande", "tamanho_gb": 9.0, "cabe": 2, "baixada": false}},
            {"id": "p", "open_llms": {"nome": "Pequena", "tamanho_gb": 0.6, "cabe": 0, "baixada": false}},
            {"id": "q", "open_llms": {"nome": "Qwen3 4B", "tamanho_gb": 2.5, "cabe": 1, "baixada": true}}]});
        assert_eq!(catalog(&v).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["q", "p", "g"]);
        assert_eq!(doing(&json!({"open_llms": {"status": "Baixando X", "feito": 1, "total": 4}})).as_deref(), Some("Baixando X 25%"));
        assert_eq!(doing(&json!({"open_llms": {"status": "Carregando X", "feito": 0, "total": 0}})).as_deref(), Some("Carregando X"));
        assert_eq!(doing(&json!({"choices": []})), None);
    }
}
