//! The Model Context Protocol server: `open-rustide --mcp`. One JSON-RPC message per line on standard
//! input and output. An assistant (Claude Code, Codex, Cursor…) starts it and gets tools to look at a
//! Rattle crate, check it, prove it, read its contracts and search Rattle's own documentation.
//!
//! It never says that something is proved unless Bazel's build of the whole crate passed, and it names
//! what the crate's rule leaves out of that claim.

use crate::{contracts, docs, run, Crate, Finding};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Newest first.
const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Tools for Rattle (.rt code with contracts, .antt specs and proofs), the verified language. \
Work in this loop: rattle_crate to see the crate; rattle_docs before writing syntax you are not sure of (Rattle and AnTT are new, so habits from Rust, Lean and Agda mislead); \
edit the files; rattle_check after each edit to get the open goals; rattle_build at the end. \
Only rattle_build with status \"proved\" means that the crate is proved. A clean rattle_check does not. \
Never get a pass by weakening a contract or adding `proved = False`, `unproved` or `axioms`, unless the user asked for it; say which goal is open instead.";

/// Characters of findings and of raw output in one answer: assistants pay for each one.
const MAX_DETAILS: usize = 6_000;
const MAX_FINDINGS: usize = 30;
const MAX_ANSWER: usize = 60_000;

type Running = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

struct Client<W> {
    out: Arc<Mutex<W>>,
}

impl<W: Write> Client<W> {
    fn send(&self, v: &Value) {
        let mut line = v.to_string();
        line.push('\n');
        if let Ok(mut w) = self.out.lock() {
            // The client may be gone; the reading side notices that.
            let _ = w.write_all(line.as_bytes()).and_then(|_| w.flush());
        }
    }
}

impl<W> Clone for Client<W> {
    fn clone(&self) -> Self {
        Client { out: self.out.clone() }
    }
}

/// Serves until the input ends. Tools run in threads of their own, so that a build that takes minutes
/// can be canceled.
pub fn serve<W: Write + Send + 'static>(input: impl BufRead, output: W, version: &str) {
    let client = Client { out: Arc::new(Mutex::new(output)) };
    let running: Running = Default::default();
    let mut threads: Vec<std::thread::JoinHandle<()>> = Vec::new();
    for line in input.split(b'\n') {
        let Ok(line) = line else { break };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        threads.retain(|t| !t.is_finished());
        match serde_json::from_slice::<Value>(&line) {
            // The 2025-03-26 protocol may send several messages at once.
            Ok(Value::Array(all)) => all.into_iter().for_each(|m| threads.extend(receive(m, &client, &running, version))),
            Ok(m) => threads.extend(receive(m, &client, &running, version)),
            Err(e) => client.send(&error(Value::Null, -32700, &format!("Parse error: {e}"))),
        }
    }
    // The client closed: stop the builds, let quick answers out.
    if let Ok(r) = running.lock() {
        r.values().for_each(|stop| stop.store(true, Ordering::Relaxed));
    }
    for t in threads {
        let _ = t.join();
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn receive<W: Write + Send + 'static>(m: Value, client: &Client<W>, running: &Running, version: &str) -> Option<std::thread::JoinHandle<()>> {
    let Some(method) = m["method"].as_str() else {
        // An answer to something we never ask, or not a message at all.
        if m.get("result").is_none() && m.get("error").is_none() {
            client.send(&error(m.get("id").cloned().unwrap_or(Value::Null), -32600, "Invalid request"));
        }
        return None;
    };
    let params = &m["params"];
    let Some(id) = m.get("id").filter(|v| !v.is_null()).cloned() else {
        if method == "notifications/cancelled" {
            if let Some(stop) = running.lock().ok().and_then(|mut r| r.remove(&params["requestId"].to_string())) {
                stop.store(true, Ordering::Relaxed);
            }
        }
        return None;
    };
    let reply = |r: Value| client.send(&json!({"jsonrpc": "2.0", "id": id, "result": r}));
    match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or("");
            let protocol = PROTOCOLS.iter().find(|p| **p == asked).unwrap_or(&PROTOCOLS[0]);
            reply(json!({
                "protocolVersion": protocol,
                "capabilities": {"tools": {}, "resources": {}},
                "serverInfo": {"name": "open-rustide-rattle", "title": "Rattle (Open RustIDE)", "version": version},
                "instructions": INSTRUCTIONS,
            }));
        }
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({"tools": tools()})),
        "resources/list" => reply(json!({"resources": docs::DOCS.iter().map(|d| json!({
            "uri": format!("rattle://docs/{}", d.id), "name": d.id, "description": d.about, "mimeType": "text/markdown",
        })).collect::<Vec<_>>()})),
        "resources/templates/list" => reply(json!({"resourceTemplates": []})),
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or("");
            match uri.strip_prefix("rattle://docs/").and_then(docs::find) {
                Some(d) => reply(json!({"contents": [{"uri": uri, "mimeType": "text/markdown", "text": d.text}]})),
                None => client.send(&error(id, -32002, &format!("Resource not found: {uri}"))),
            }
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("").to_string();
            if !tools().iter().any(|t| t["name"] == name.as_str()) {
                client.send(&error(id, -32602, &format!("Unknown tool: {name}")));
                return None;
            }
            let args = params["arguments"].clone();
            let token = params["_meta"].get("progressToken").cloned();
            let stop = Arc::new(AtomicBool::new(false));
            let key = id.to_string();
            if let Ok(mut r) = running.lock() {
                r.insert(key.clone(), stop.clone());
            }
            let (client, running) = (client.clone(), running.clone());
            return Some(std::thread::spawn(move || {
                let mut told = 0;
                let mut tick = |took: Duration| {
                    let seconds = took.as_secs();
                    if let Some(token) = token.as_ref().filter(|_| seconds >= told + 5) {
                        told = seconds;
                        client.send(&json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {
                            "progressToken": token, "progress": seconds, "message": format!("Bazel is running ({seconds} s)"),
                        }}));
                    }
                    !stop.load(Ordering::Relaxed)
                };
                // A panic must not leave the client waiting.
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(&name, &args, &mut tick)));
                let result = match done.unwrap_or_else(|_| Err("Internal error in the Open RustIDE server".into())) {
                    Ok(Answer::Text(t)) => json!({"content": [{"type": "text", "text": t}], "isError": false}),
                    Ok(Answer::Data(v)) => {
                        let text = serde_json::to_string_pretty(&v).unwrap_or_default();
                        json!({"content": [{"type": "text", "text": text}], "structuredContent": v, "isError": false})
                    }
                    Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                };
                // Canceling takes the request off the list: the protocol wants no answer to it.
                if running.lock().is_ok_and(|mut r| r.remove(&key).is_some()) {
                    client.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
                }
            }));
        }
        _ => client.send(&error(id, -32601, &format!("Method not found: {method}"))),
    }
    None
}

pub fn tools() -> Vec<Value> {
    let path = json!({"type": "string", "description": "A file of the crate, or its folder. Absolute, or relative to the folder where the client started this server."});
    let timeout = json!({"type": "integer", "minimum": 10, "maximum": 21600, "description": "Seconds before Bazel is interrupted. Default 900. The first build also checks Rattle's library, which takes minutes."});
    let tool = |name: &str, title: &str, about: &str, properties: Value, required: Value, reads: bool| {
        json!({
            "name": name, "title": title, "description": about,
            "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
            "annotations": {"title": title, "readOnlyHint": reads, "destructiveHint": false, "idempotentHint": true, "openWorldHint": !reads},
        })
    };
    vec![
        tool(
            "rattle_crate",
            "Look at a Rattle crate",
            "Finds the Rattle crate of a file or folder: its Bazel target, its files (src, specs, proofs), the holes left in its proofs, and anything in BUILD.bazel that weakens what a passing build proves. If the folder holds several crates, lists them. Runs nothing.",
            json!({"path": path}),
            json!(["path"]),
            true,
        ),
        tool(
            "rattle_check",
            "Check a crate and get its open goals",
            "Runs `bazel run TARGET.dev`: rechecks only what changed since the last run and returns the errors and open proof goals, each with the known facts and the text to paste in proofs/. Use it after each edit. It gives no verdict: finish with rattle_build. Bazel runs the project's own build files, so use it only on code the user trusts.",
            json!({"path": path, "only": {"type": "string", "description": "Check just the functions whose name starts with this."}, "timeout_seconds": timeout}),
            json!(["path"]),
            false,
        ),
        tool(
            "rattle_build",
            "Build and prove a crate",
            "Runs `bazel build TARGET`, which compiles the crate and checks every proof. The status is \"proved\" only if the whole build passed and the crate's rule skips nothing; otherwise \"proved_with_exceptions\", \"built_without_proofs\", \"failed\", \"timed_out\" or \"no_toolchain\". Slower than rattle_check. Bazel runs the project's own build files, so use it only on code the user trusts.",
            json!({"path": path, "timeout_seconds": timeout}),
            json!(["path"]),
            false,
        ),
        tool(
            "rattle_contracts",
            "Read what a crate promises",
            "Reads the .rt sources and lists each function's signature, attributes and contract clauses (requires, ensures, total_if…), and the ghost invariants of types. Points out public functions that promise nothing. It reads the text only: it does not say whether the contracts are proved.",
            json!({"path": path, "public_only": {"type": "boolean", "description": "Leave out private functions. Default false."}}),
            json!(["path"]),
            true,
        ),
        tool(
            "rattle_docs",
            "Search Rattle's documentation",
            "Searches the official Rattle and AnTT documentation, kept offline: syntax, contracts, tactics, lemmas, and what each compiler message or open goal means. Give `query` a few plain words or a piece of an error message, or `document` to read one whole. With neither, lists the documents.",
            json!({
                "query": {"type": "string"},
                "document": {"type": "string", "enum": docs::DOCS.iter().map(|d| d.id).collect::<Vec<_>>()},
            }),
            json!([]),
            true,
        ),
    ]
}

enum Answer {
    Text(String),
    Data(Value),
}

fn call(name: &str, args: &Value, tick: &mut dyn FnMut(Duration) -> bool) -> Result<Answer, String> {
    match name {
        "rattle_docs" => read_docs(args),
        "rattle_crate" => look(&path_of(args)?),
        "rattle_contracts" => promises(&path_of(args)?, args["public_only"] == true),
        _ => {
            let c = crate_for(&path_of(args)?)?;
            let limit = Duration::from_secs(args["timeout_seconds"].as_u64().unwrap_or(900).clamp(10, 21_600));
            let trial = name == "rattle_check";
            if trial && c.exceptions().iter().any(|e| e.skips_all) {
                return Err(format!(
                    "{} has `proved` set to something other than True, so it has no .dev target and nothing to check. rattle_build only compiles it.",
                    c.target()
                ));
            }
            let args = if trial { run::trial(&c, args["only"].as_str())? } else { run::build(&c)? };
            let out = run::bazel(&c, &args, limit, tick);
            Ok(Answer::Data(report(&c, &out, trial)))
        }
    }
}

fn path_of(args: &Value) -> Result<PathBuf, String> {
    let p = args["path"].as_str().filter(|p| !p.trim().is_empty()).ok_or("`path` is missing: give a file or folder of the crate")?;
    let p = std::path::absolute(p).map_err(|e| format!("Bad path {p}: {e}"))?;
    if p.exists() {
        Ok(p)
    } else {
        Err(format!("{} does not exist", p.display()))
    }
}

fn crate_for(path: &Path) -> Result<Crate, String> {
    if let Some(c) = crate::crate_at(path) {
        return Ok(c);
    }
    let below = if path.is_dir() { crate::crates_below(path) } else { Vec::new() };
    match below.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!(
            "{} is not in a Rattle crate: no folder above it has a BUILD.bazel with rattle_binary or rattle_library inside a module with MODULE.bazel. rattle_docs with document \"rattle\" shows a whole crate to copy.",
            path.display()
        )),
        many => Err(format!("There are {} crates below {}. Give the path of one: {}", many.len(), path.display(), many.iter().map(|c| c.dir().display().to_string()).collect::<Vec<_>>().join(", "))),
    }
}

fn read_docs(args: &Value) -> Result<Answer, String> {
    if let Some(id) = args["document"].as_str() {
        let d = docs::find(id).ok_or_else(|| format!("No document `{id}`. There are: {}", docs::DOCS.iter().map(|d| d.id).collect::<Vec<_>>().join(", ")))?;
        return Ok(Answer::Text(d.text.to_string()));
    }
    let query = args["query"].as_str().unwrap_or("").trim();
    if query.is_empty() {
        return Ok(Answer::Text(docs::DOCS.iter().map(|d| format!("- `{}`: {}\n", d.id, d.about)).collect()));
    }
    let found = docs::search(query, 5);
    if found.is_empty() {
        return Ok(Answer::Text(format!("Nothing about \"{query}\". Try other words, or read the document `rattle`.")));
    }
    let mut text = String::new();
    for s in found {
        text.push_str(&format!("## {} (document `{}`)\n\n{}\n\n", s.heading, s.doc, clip(s.text.trim(), 5_000)));
    }
    Ok(Answer::Text(text))
}

/// Cuts at a character, and says so.
fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        None => s.to_string(),
        Some((at, _)) => format!("{}\n[… {} more characters]", &s[..at], s[at..].chars().count()),
    }
}

fn relative(p: &Path, root: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

fn exceptions(c: &Crate) -> Vec<Value> {
    c.exceptions()
        .iter()
        .map(|e| {
            let means = match e.attribute {
                "proved" => "the build may skip every proof of this crate, and then guarantees nothing",
                "axioms" => "the proofs may rest on these unproved assumptions",
                "unproved_tests" => "these test modules are not proved",
                _ => "these modules are left out of the proof",
            };
            json!({"attribute": e.attribute, "value": e.value, "means": means})
        })
        .collect()
}

fn look(path: &Path) -> Result<Answer, String> {
    let c = match crate_for(path) {
        Ok(c) => c,
        Err(e) => {
            let below = if path.is_dir() { crate::crates_below(path) } else { Vec::new() };
            if below.is_empty() {
                return Err(e);
            }
            return Ok(Answer::Data(json!({
                "crates": below.iter().map(|c| json!({"target": c.target(), "folder": c.dir().to_string_lossy()})).collect::<Vec<_>>(),
            })));
        }
    };
    let dir = c.dir();
    let mut files = Map::new();
    for (folder, extension) in [("src", "rt"), ("src", "rs"), ("specs", "antt"), ("proofs", "antt"), ("lemmas", "antt")] {
        let found: Vec<Value> = contracts::files(&dir.join(folder), extension).iter().map(|p| json!(relative(p, &dir))).collect();
        if !found.is_empty() {
            files.entry(folder).or_insert_with(|| json!([])).as_array_mut().unwrap().extend(found);
        }
    }
    let mut holes = Vec::new();
    for p in contracts::files(&dir, "antt") {
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        holes.extend(contracts::holes(&text).into_iter().map(|(line, hole)| json!({"file": relative(&p, &dir), "line": line, "hole": hole})));
    }
    Ok(Answer::Data(json!({
        "target": c.target(),
        "kind": if c.binary { "binary" } else { "library" },
        "module_root": c.root.to_string_lossy(),
        "folder": dir.to_string_lossy(),
        "files": files,
        "holes_in_proofs": holes,
        "weakens_the_proof": exceptions(&c),
        "rule": c.rule,
    })))
}

fn promises(path: &Path, public_only: bool) -> Result<Answer, String> {
    let (base, sources) = if path.is_file() {
        (path.parent().unwrap_or(path).to_path_buf(), vec![path.to_path_buf()])
    } else {
        let dir = crate_for(path)?.dir();
        (dir.clone(), contracts::sources(&dir.join("src")))
    };
    let (mut files, mut silent, mut size, mut left_out) = (Vec::new(), Vec::new(), 0, 0);
    for p in &sources {
        let text = std::fs::read_to_string(p).map_err(|e| format!("Couldn't read {}: {e}", p.display()))?;
        let c = contracts::read(&text);
        let file = relative(p, &base);
        let functions: Vec<Value> = c
            .functions
            .iter()
            .filter(|f| f.public || !public_only)
            .map(|f| {
                let promises = f.clauses.iter().any(|(k, _)| k.starts_with("ensures"));
                if f.public && !promises && (f.signature.contains("->") || f.signature.contains("&mut")) {
                    silent.push(format!("{file}:{} {}", f.line, f.name));
                }
                json!({
                    "name": f.name, "line": f.line, "public": f.public, "attributes": f.attributes, "signature": f.signature,
                    "clauses": f.clauses.iter().map(|(k, t)| json!({"clause": k, "text": t})).collect::<Vec<_>>(),
                })
            })
            .collect();
        let entry = json!({
            "file": file, "crate_attributes": c.crate_attributes, "functions": functions,
            "invariants": c.invariants.iter().map(|i| json!({"name": i.name, "line": i.line, "claim": i.claim})).collect::<Vec<_>>(),
        });
        size += entry.to_string().len();
        if size > MAX_ANSWER {
            left_out += 1;
        } else {
            files.push(entry);
        }
    }
    let mut answer = json!({
        "note": "Read from the text. Whether these hold is what rattle_build says.",
        "files": files,
        "public_functions_with_no_ensures": silent,
    });
    if left_out > 0 {
        answer["files_left_out"] = json!(left_out);
        answer["how_to_see_them"] = json!("Give the path of one .rt file.");
    }
    Ok(Answer::Data(answer))
}

const NO_TOOLCHAIN: &str = "Bazel didn't start, so nothing was checked: this says nothing about the code. Rattle builds only on x86-64 Linux (on Windows, in the default WSL distribution, with `bazel` in its PATH), \
and its compiler is built from https://github.com/anthropics/rattle, which takes hours the first time. Tell the user; don't install it without asking.";

fn report(c: &Crate, out: &run::Output, trial: bool) -> Value {
    let findings = crate::parse_all(&out.text);
    let errors = findings.iter().filter(|f| f.error).count();
    let weak = c.exceptions();
    let (status, summary) = match &out.end {
        run::End::NoTool(_) => ("no_toolchain", NO_TOOLCHAIN.to_string()),
        run::End::TimedOut => (
            "timed_out",
            format!("Interrupted after {} s. It says nothing about the code: raise timeout_seconds, or use rattle_check with `only`.", out.took.as_secs()),
        ),
        run::End::Canceled => ("canceled", "Interrupted by the client.".to_string()),
        run::End::Exit(0) if trial => {
            ("no_open_goals", "No error and no open goal in what was checked. This is not a verdict: run rattle_build to prove the crate.".to_string())
        }
        run::End::Exit(0) if weak.iter().any(|e| e.skips_all) => {
            ("built_without_proofs", "It compiled, but its rule sets `proved`, so the proofs may have been skipped and nothing is guaranteed.".to_string())
        }
        run::End::Exit(0) if !weak.is_empty() => {
            ("proved_with_exceptions", "The build passed and its proofs check, apart from what `weakens_the_proof` lists.".to_string())
        }
        run::End::Exit(0) => {
            ("proved", "The build passed: every proof of the crate checks. It proves what the contracts say, so check that they say enough.".to_string())
        }
        run::End::Exit(_) if errors > 0 => ("failed", format!("{errors} error(s). Fix the first ones first: the others may follow from them.")),
        run::End::Exit(code) => (
            "failed",
            format!("Bazel failed (status {code}) without an error from Rattle: see output_tail. It is often BUILD.bazel, MODULE.bazel or the toolchain."),
        ),
    };
    let mut v = json!({
        "status": status, "summary": summary, "target": c.target(), "command": out.command, "seconds": out.took.as_secs(),
        "findings": listed(c, &findings),
    });
    if findings.len() > MAX_FINDINGS {
        v["findings_left_out"] = json!(findings.len() - MAX_FINDINGS);
    }
    if !weak.is_empty() {
        v["weakens_the_proof"] = json!(exceptions(c));
    }
    if status != "proved" && status != "no_open_goals" && errors == 0 {
        let lines: Vec<&str> = out.text.lines().filter(|l| !l.trim().is_empty()).collect();
        let text = match &out.end {
            run::End::NoTool(e) => e.clone(),
            _ => lines[lines.len().saturating_sub(60)..].join("\n"),
        };
        v["output_tail"] = json!(clip(&text, MAX_DETAILS));
    }
    v
}

fn listed(c: &Crate, findings: &[Finding]) -> Vec<Value> {
    // Errors first, and the details share what one answer may hold.
    let mut order: Vec<&Finding> = findings.iter().collect();
    order.sort_by_key(|f| !f.error);
    order.truncate(MAX_FINDINGS);
    let each = (MAX_ANSWER / order.len().max(1)).min(MAX_DETAILS);
    order
        .iter()
        .map(|f| {
            let mut v = json!({"severity": if f.error { "error" } else { "warning" }, "message": f.message});
            if !f.path.is_empty() {
                v["file"] = json!(crate::resolve(&f.path, &c.root, &c.pkg).to_string_lossy());
                v["line"] = json!(f.line);
                v["column"] = json!(f.col);
            }
            let goals: Vec<Value> = f.goals().iter().map(|(name, claim)| json!({"name": name, "claim": clip(claim, 1_000)})).collect();
            if !goals.is_empty() {
                v["open_goals"] = json!(goals);
            }
            if !f.details.is_empty() {
                v["details"] = json!(clip(f.details.trim_end(), each));
            }
            v
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::sample;

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Sends the messages and returns the answers by id.
    fn talk(messages: &[Value]) -> HashMap<String, Value> {
        let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
        let sink = Sink::default();
        serve(input.as_bytes(), sink.clone(), "9.9.9");
        let out = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        out.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).map(|v| (v["id"].to_string(), v)).collect()
    }

    fn call_tool(id: u64, name: &str, args: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
    }

    #[test]
    fn speaks_the_protocol() {
        let r = talk(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05", "capabilities": {}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": "dois", "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "nada"}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}}),
            json!({"jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": {"uri": "rattle://docs/antt"}}),
            json!([{"jsonrpc": "2.0", "id": 6, "method": "ping"}]),
            call_tool(7, "rm", json!({})),
            json!(42),
        ]);
        assert_eq!(r.len(), 8);
        assert_eq!(r["1"]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(r["1"]["result"]["serverInfo"]["version"], "9.9.9");
        assert_eq!(r["\"dois\""]["result"]["tools"].as_array().unwrap().len(), 5);
        assert_eq!(r["3"]["error"]["code"], -32601);
        assert_eq!(r["4"]["result"]["protocolVersion"], PROTOCOLS[0]);
        assert!(r["5"]["result"]["contents"][0]["text"].as_str().unwrap().contains("# AnTT"));
        assert_eq!(r["6"]["result"], json!({}));
        assert_eq!(r["7"]["error"]["code"], -32602);
        assert_eq!(r["null"]["error"]["code"], -32600);
    }

    #[test]
    fn a_line_that_is_not_json_gets_an_error_and_the_server_goes_on() {
        let sink = Sink::default();
        serve(&b"{oops\n\xff\xfe\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n"[..], sink.clone(), "1");
        let out = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        assert_eq!(out.matches("-32700").count(), 2);
        assert!(out.lines().last().unwrap().contains("\"result\":{}"));
    }

    #[test]
    fn looks_at_a_crate_and_its_contracts() {
        let dir = sample("mcp", "rattle_library(name = \"hello\", unproved = [\"io\"])\n");
        let hello = dir.join("apps/hello");
        std::fs::write(hello.join("src/main.rt"), "pub fn a(x: u8) -> u8 { x }\npub fn b() -> u8 ensures { result ≡ 1 } { 1 }\n").unwrap();
        std::fs::create_dir_all(hello.join("proofs")).unwrap();
        std::fs::write(hello.join("proofs/Lib.antt"), "b = ?falta\n").unwrap();
        let p = |p: &Path| json!({"path": p.to_string_lossy()});
        let r = talk(&[
            call_tool(1, "rattle_crate", p(&hello.join("src/main.rt"))),
            call_tool(2, "rattle_contracts", p(&dir)),
            call_tool(3, "rattle_crate", p(&dir.join("nada"))),
            call_tool(4, "rattle_docs", json!({"query": "loop invariant"})),
            call_tool(5, "rattle_check", json!({"path": hello.to_string_lossy(), "only": "a; calc"})),
        ]);
        let of = |id: &str| r[id]["result"]["structuredContent"].clone();
        assert_eq!(of("1")["target"], "//apps/hello:hello");
        assert_eq!(of("1")["holes_in_proofs"][0]["hole"], "?falta");
        assert_eq!(of("1")["weakens_the_proof"][0]["attribute"], "unproved");
        assert_eq!(of("1")["files"]["proofs"], json!(["proofs/Lib.antt"]));
        assert_eq!(of("2")["public_functions_with_no_ensures"], json!(["src/main.rt:1 a"]));
        assert_eq!(of("2")["files"][0]["functions"][1]["clauses"][0]["text"], "result ≡ 1");
        assert_eq!(r["3"]["result"]["isError"], true);
        assert!(r["4"]["result"]["content"][0]["text"].as_str().unwrap().contains("(document `"));
        assert_eq!(r["5"]["result"]["isError"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn says_proved_only_when_it_is() {
        let of = |rule: &str, end: run::End, text: &str, trial: bool| {
            let c = Crate { root: "/m".into(), pkg: "p".into(), name: "n".into(), binary: false, rule: rule.into() };
            report(&c, &run::Output { end, text: text.into(), took: Duration::from_secs(3), command: "bazel".into() }, trial)
        };
        let plain = "rattle_library(name = \"n\")";
        assert_eq!(of(plain, run::End::Exit(0), "", false)["status"], "proved");
        assert_eq!(of(plain, run::End::Exit(0), "", true)["status"], "no_open_goals");
        assert_eq!(of("rattle_library(name = \"n\", proved = False)", run::End::Exit(0), "", false)["status"], "built_without_proofs");
        assert_eq!(of("rattle_library(name = \"n\", axioms = [\"a\"])", run::End::Exit(0), "", false)["status"], "proved_with_exceptions");
        assert_eq!(of(plain, run::End::TimedOut, "", false)["status"], "timed_out");
        let gone = of(plain, run::End::NoTool("bazel: not found".into()), "", false);
        assert_eq!((gone["status"].as_str(), gone["output_tail"].as_str()), (Some("no_toolchain"), Some("bazel: not found")));
        let bad = of(plain, run::End::Exit(1), "error: `f` has goals\n  --> src/lib.rt:3:8\n   |\n    goal returns : ⟦x⟧\n", true);
        assert_eq!(bad["status"], "failed");
        assert_eq!(bad["findings"][0]["open_goals"][0]["name"], "returns");
        assert_eq!(bad["findings"][0]["line"], 3);
        assert!(bad.get("output_tail").is_none());
        assert_eq!(of(plain, run::End::Exit(2), "ERROR: no such package", false)["output_tail"], "ERROR: no such package");
    }
}
