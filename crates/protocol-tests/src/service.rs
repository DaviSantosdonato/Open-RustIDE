//! A stand-in for a service of models, on a port of this computer: OpenAI's chat completions and
//! Anthropic's messages, with the streams the real ones send. The good key is `boa`.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

pub struct Service {
    /// With `/v1`.
    pub url: String,
    /// Path and body of what was asked, in order.
    pub asked: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Service {
    pub fn start() -> Service {
        Service::with(false)
    }

    /// As Open-LLMs: no key, a catalog of its own, tools only in words.
    pub fn open_llms() -> Service {
        Service::with(true)
    }

    fn with(sibling: bool) -> Service {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/v1", l.local_addr().unwrap().port());
        let asked: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
        let list = asked.clone();
        std::thread::spawn(move || {
            for c in l.incoming().map_while(Result::ok) {
                let list = list.clone();
                std::thread::spawn(move || serve(c, &list, sibling));
            }
        });
        Service { url, asked }
    }

    pub fn bodies(&self, path: &str) -> Vec<Value> {
        self.asked.lock().unwrap().iter().filter(|(p, _)| p == path).map(|(_, b)| b.clone()).collect()
    }
}

fn reply(c: &mut TcpStream, status: &str, body: &str) {
    let _ =
        write!(c, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\nretry-after: 0\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
}

/// Each event in its own write, as they come from the net.
fn stream(c: &mut TcpStream, events: &[Value]) {
    let _ = write!(c, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: hi\n\n");
    for e in events {
        let name = e["type"].as_str().map(|t| format!("event: {t}\n")).unwrap_or_default();
        if write!(c, "{name}data: {e}\n\n").and_then(|_| c.flush()).is_err() {
            return;
        }
    }
}

fn serve(mut c: TcpStream, asked: &Mutex<Vec<(String, Value)>>, sibling: bool) {
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    let _ = r.read_line(&mut line);
    let path = line.split(' ').nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
    let (mut size, mut good) = (0, false);
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        let (k, v) = line.trim().split_once(':').unwrap_or(("", ""));
        match (k.to_lowercase().as_str(), v.trim()) {
            ("content-length", n) => size = n.parse().unwrap_or(0),
            ("authorization", "Bearer boa") | ("x-api-key", "boa") => good = true,
            _ => {}
        }
    }
    let mut body = vec![0; size];
    let _ = r.read_exact(&mut body);
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    asked.lock().unwrap().push((path.clone(), body.clone()));
    if sibling {
        return match path.as_str() {
            "/v1/models" => reply(&mut c, "200 OK", MODELS),
            "/v1/chat/completions" => open_llms(&mut c, &body),
            _ => reply(&mut c, "404 Not Found", "{}"),
        };
    }
    if !good {
        return reply(&mut c, "401 Unauthorized", r#"{"error": {"message": "bad key"}}"#);
    }
    match path.as_str() {
        "/v1/models" => reply(&mut c, "200 OK", r#"{"data": [{"id": "modelo-a", "name": "Modelo A", "context_length": 128000}, {"id": "text-embedding-x"}]}"#),
        "/v1/chat/completions" => {
            let times = asked.lock().unwrap().len();
            openai(&mut c, &body, times)
        }
        "/v1/messages" => anthropic(&mut c, &body),
        _ => reply(&mut c, "404 Not Found", "{}"),
    }
}

/// The last thing said, by whom, whatever the shape.
fn last(body: &Value) -> (String, String) {
    let m = body["messages"].as_array().and_then(|m| m.last()).cloned().unwrap_or_default();
    let text = match &m["content"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str().or(b["content"].as_str())).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    };
    let result = m["content"][0]["type"] == "tool_result";
    (if result { "tool".into() } else { m["role"].as_str().unwrap_or("").to_string() }, text)
}

const MODELS: &str = r#"{"data": [
  {"id": "grande", "open_llms": {"nome": "Grande 70B", "tamanho_gb": 40.5, "cabe": 2, "baixada": false}},
  {"id": "qwen3-4b", "open_llms": {"nome": "Qwen3 4B", "tamanho_gb": 2.5, "cabe": 0, "baixada": true}}]}"#;

/// The call comes in pieces, inside the text, and goes on to make up its result.
fn open_llms(c: &mut TcpStream, body: &Value) {
    let d = |d: Value| json!({"choices": [{"index": 0, "delta": d, "finish_reason": null}]});
    let (_, text) = last(body);
    let mut e = vec![json!({"choices": [{"index": 0, "delta": {}}], "open_llms": {"status": "Carregando Qwen3 4B", "feito": 0, "total": 0}})];
    e.push(d(json!({"reasoning_content": "hmm"})));
    let answer = if text.starts_with("<tool_response>") {
        "Pronto.".to_string()
    } else if text.starts_with("mude") {
        format!("Vou mudar.\n<tool_call>\n{{\"name\": \"edit_file\", \"arguments\": {EDIT}}}\n</tool_call>\n<tool_response>inventado")
    } else {
        "Oi.".into()
    };
    let letters: Vec<char> = answer.chars().collect();
    e.extend(letters.chunks(5).map(|p| d(json!({"content": p.iter().collect::<String>()}))));
    e.push(json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}));
    stream(c, &e);
}

const EDIT: &str = r#"{"path": "notas.txt", "old_text": "ola", "new_text": "mudou"}"#;

fn openai(c: &mut TcpStream, body: &Value, times: usize) {
    let d = |d: Value, end: Value| json!({"choices": [{"index": 0, "delta": d, "finish_reason": end}]});
    let say = |t: &str| vec![d(json!({"role": "assistant", "content": ""}), Value::Null), d(json!({"content": t}), Value::Null), d(json!({}), json!("stop"))];
    let (who, text) = last(body);
    let system = body["messages"][0]["content"].as_str().unwrap_or("");
    if system.starts_with("You complete code") {
        return stream(c, &say("mundo\nfim"));
    }
    if system.starts_with("You edit code") {
        return stream(c, &say("```\nLINHA NOVA\n```"));
    }
    if who == "tool" {
        return stream(c, &say(if text.contains("declined") { "Certo, não mudei." } else { "Pronto." }));
    }
    if text.starts_with("cheio") && times < 3 {
        return reply(c, "429 Too Many Requests", r#"{"error": {"message": "slow down"}}"#);
    }
    if text.starts_with("esperar") {
        stream(c, &[d(json!({"content": "Come"}), Value::Null)]);
        std::thread::sleep(std::time::Duration::from_secs(20));
        return;
    }
    if !text.starts_with("mude") {
        return stream(c, &say("Oi."));
    }
    let (a, b) = EDIT.split_at(20);
    let call = |v: Value| d(json!({"tool_calls": [v]}), Value::Null);
    stream(
        c,
        &[
            d(json!({"content": "Vou "}), Value::Null),
            d(json!({"content": "mudar."}), Value::Null),
            call(json!({"index": 0, "id": "c1", "type": "function", "function": {"name": "edit_file", "arguments": ""}})),
            call(json!({"index": 0, "function": {"arguments": a}})),
            call(json!({"index": 0, "function": {"arguments": b}})),
            d(json!({}), json!("tool_calls")),
        ],
    )
}

fn anthropic(c: &mut TcpStream, body: &Value) {
    let (who, _) = last(body);
    let mut e = vec![json!({"type": "message_start", "message": {"role": "assistant", "content": []}})];
    let mut block = |i: usize, start: Value, delta: Value| {
        e.push(json!({"type": "content_block_start", "index": i, "content_block": start}));
        e.push(json!({"type": "content_block_delta", "index": i, "delta": delta}));
        e.push(json!({"type": "content_block_stop", "index": i}));
    };
    block(0, json!({"type": "thinking", "thinking": "", "signature": ""}), json!({"type": "signature_delta", "signature": "assinado"}));
    let why = if who == "tool" {
        block(1, json!({"type": "text", "text": ""}), json!({"type": "text_delta", "text": "Pronto."}));
        "end_turn"
    } else {
        block(1, json!({"type": "tool_use", "id": "u1", "name": "edit_file", "input": {}}), json!({"type": "input_json_delta", "partial_json": EDIT}));
        "tool_use"
    };
    e.push(json!({"type": "message_delta", "delta": {"stop_reason": why}}));
    e.push(json!({"type": "message_stop"}));
    stream(c, &e);
}
