//! A stand-in for Claude Code (`-p ... stream-json`) and for Codex (`app-server`), with messages
//! in the shapes the real ones send. It "changes" `notas.txt` of its folder, if allowed.

use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn say(v: Value) {
    let mut o = std::io::stdout().lock();
    writeln!(o, "{v}").unwrap();
    o.flush().unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let lines = std::io::stdin().lock().lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok());
    if has("app-server") {
        codex(lines);
    } else if has("--system-prompt") {
        for m in lines.filter(|m| m["type"] == "user") {
            let text = m["message"]["content"][0]["text"].as_str().unwrap_or("");
            let text = if text.contains("<CURSOR>") { "mundo\nfim" } else { "Muda as notas" };
            say(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}, "parent_tool_use_id": null}));
            say(json!({"type": "result", "subtype": "success", "is_error": false}));
        }
    } else {
        claude(lines);
    }
}

fn change() {
    std::fs::write("notas.txt", "mudou\n").unwrap();
}

fn claude(lines: impl Iterator<Item = Value>) {
    let file = std::env::current_dir().unwrap().join("notas.txt");
    let input = json!({"file_path": file, "old_string": "ola", "new_string": "mudou"});
    let result = |e: bool, t: &str| json!({"type": "result", "subtype": "success", "is_error": e, "result": t});
    let block = |b: Value| json!({"type": "assistant", "message": {"content": [b]}, "parent_tool_use_id": null});
    for m in lines {
        match m["type"].as_str().unwrap_or("") {
            "control_request" if m["request"]["subtype"] == "initialize" => say(json!({"type": "control_response", "response": {
                "subtype": "success", "request_id": m["request_id"],
                "response": {"models": [{"value": "default", "displayName": "Default"}, {"value": "teste", "displayName": "Teste 1", "description": "d"}]}}})),
            "control_request" if m["request"]["subtype"] == "interrupt" => {
                say(json!({"type": "result", "subtype": "error_during_execution", "is_error": true}))
            }
            "user" => {
                say(json!({"type": "system", "subtype": "init", "cwd": std::env::current_dir().unwrap(), "session_id": "s1", "model": "teste"}));
                let text = m["message"]["content"][0]["text"].as_str().unwrap_or("");
                if text.starts_with("entrar") {
                    say(result(true, "Not logged in · Please run /login"));
                } else if text.starts_with("cair") {
                    eprintln!("motivo da queda");
                    std::process::exit(3);
                } else if text.starts_with("esperar") {
                    // Until it is told to stop.
                } else {
                    let ev = |e: Value| json!({"type": "stream_event", "event": e, "parent_tool_use_id": null});
                    say(ev(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})));
                    say(ev(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Vou mudar"}})));
                    say(block(json!({"type": "text", "text": "Vou mudar as notas."})));
                    say(block(json!({"type": "tool_use", "id": "u1", "name": "Edit", "input": input})));
                    say(json!({"type": "control_request", "request_id": "p1", "request": {
                        "subtype": "can_use_tool", "tool_name": "Edit", "input": input, "tool_use_id": "u1", "permission_suggestions": []}}));
                }
            }
            "control_response" => {
                let ok = m["response"]["response"]["behavior"] == "allow";
                if ok {
                    change();
                }
                say(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "u1", "is_error": !ok, "content": "x"}]},
                    "parent_tool_use_id": null, "tool_use_result": {"structuredPatch": [{"lines": ["-ola", "+mudou"]}]}}));
                say(block(json!({"type": "text", "text": if ok { "Pronto." } else { "Certo, não mudei." }})));
                say(result(false, ""));
            }
            _ => {}
        }
    }
}

fn codex(lines: impl Iterator<Item = Value>) {
    let file = std::env::current_dir().unwrap().join("notas.txt");
    let item = |status: &str| json!({"type": "fileChange", "id": "f1", "status": status, "changes": [{"path": file, "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-ola\n+mudou\n"}]});
    let note = |method: &str, p: Value| say(json!({"method": method, "params": p}));
    let done = |status: &str, e: Value| note("turn/completed", json!({"threadId": "t", "turn": {"id": "u", "status": status, "error": e}}));
    for m in lines {
        let answer = |r: Value| say(json!({"id": m["id"], "result": r}));
        match m["method"].as_str().unwrap_or("") {
            "initialize" => answer(json!({"userAgent": "fake"})),
            "model/list" => answer(json!({"data": [{"model": "gpt-a", "displayName": "GPT A", "description": "", "isDefault": true}]})),
            "thread/start" => answer(json!({"thread": {"id": "t"}, "model": "gpt-antigo", "modelProvider": "openai"})),
            "turn/start" => {
                answer(json!({"turn": {"id": "u"}}));
                note("turn/started", json!({"threadId": "t", "turn": {"id": "u"}}));
                if m["params"]["model"] != "gpt-a" {
                    done("failed", json!({"message": "model not found", "codexErrorInfo": "other"}));
                    continue;
                }
                note("item/agentMessage/delta", json!({"threadId": "t", "itemId": "m1", "delta": "Vou"}));
                note("item/completed", json!({"threadId": "t", "item": {"type": "agentMessage", "id": "m1", "text": "Vou mudar."}}));
                note("item/started", json!({"threadId": "t", "item": item("inProgress")}));
                say(json!({"id": 0, "method": "item/fileChange/requestApproval", "params": {"itemId": "f1", "threadId": "t", "turnId": "u"}}));
            }
            "turn/interrupt" => {
                answer(json!({}));
                done("interrupted", Value::Null);
            }
            "" if m["result"]["decision"].is_string() => {
                let ok = m["result"]["decision"] != "decline";
                if ok {
                    change();
                }
                note("item/completed", json!({"threadId": "t", "item": item(if ok { "completed" } else { "declined" })}));
                done("completed", Value::Null);
            }
            _ => {}
        }
    }
}
