//! A stand-in for a service of models, on a port of this computer: OpenAI's chat completions and
//! Anthropic's messages, with the streams the real ones send. The good key is `boa`.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct Service {
    /// With `/v1`.
    pub url: String,
    /// Path and body of what was asked, in order.
    pub asked: Arc<Mutex<Vec<(String, Value)>>>,
    /// The panel has Google and GitHub, and confirms e-mails (the code is `123456`).
    pub logins: Arc<AtomicBool>,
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
        let (list, logins) = (asked.clone(), Arc::new(AtomicBool::new(false)));
        let on = logins.clone();
        std::thread::spawn(move || {
            for c in l.incoming().map_while(Result::ok) {
                let (list, on) = (list.clone(), on.clone());
                std::thread::spawn(move || serve(c, &list, sibling, on.load(Ordering::Relaxed)));
            }
        });
        Service { url, asked, logins }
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

fn serve(mut c: TcpStream, asked: &Mutex<Vec<(String, Value)>>, sibling: bool, logins: bool) {
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    let _ = r.read_line(&mut line);
    let target = line.split(' ').nth(1).unwrap_or("").to_string();
    let path = target.split('?').next().unwrap_or("").to_string();
    let (mut size, mut good) = (0, false);
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        let (k, v) = line.trim().split_once(':').unwrap_or(("", ""));
        match (k.to_lowercase().as_str(), v.trim()) {
            ("content-length", n) => size = n.parse().unwrap_or(0),
            ("authorization", "Bearer boa" | "Bearer sk-panel") | ("x-api-key", "boa") => good = true,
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
    if path.starts_with("/api/") {
        return panel(&mut c, &target, &path, &body, good, asked, logins);
    }
    if path == "/app/logins.json" && logins {
        return reply(&mut c, "200 OK", r#"{"ponte": 1}"#);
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

/// As the New API panel of Open World: the account is `ana` with `senha-boa`, the code `presente`.
fn panel(c: &mut TcpStream, target: &str, path: &str, body: &Value, good: bool, asked: &Mutex<Vec<(String, Value)>>, logins: bool) {
    let ok = |d: Value| json!({"success": true, "message": "", "data": d}).to_string();
    let no = |k: &str| json!({"success": false, "message": k, "message_key": k}).to_string();
    let made = asked.lock().unwrap().iter().any(|(p, b)| p == "/api/token/" && b.is_object());
    let open = ["/api/status", "/api/user/register", "/api/user/login", "/api/verification", "/api/oauth/state", "/api/oauth/google"].contains(&path);
    if !open && !good {
        return reply(c, "401 Unauthorized", &no("Unauthorized, invalid access token"));
    }
    let answer = match path {
        "/api/status" if logins => ok(json!({"quota_per_unit": 500000, "email_verification": true, "user_agreement_enabled": true, "github_oauth": true,
            "custom_oauth_providers": [{"slug": "google", "name": "Google"}]})),
        "/api/verification" if target.ends_with("?email=ana%40exemplo.com") => ok(Value::Null),
        "/api/oauth/state" => ok(json!({"flow_token": "estado+1"})),
        "/api/oauth/google" if target.ends_with("?code=c1&state=estado%2B1") => {
            ok(json!({"access_token": "boa", "user": {"username": "google_1", "email": "ana@exemplo.com", "quota": 0}}))
        }
        "/api/user/register" if logins && body["verification_code"] != "123456" => no("Verification code is incorrect or has expired"),
        "/api/status" => ok(json!({"quota_per_unit": 500000, "register_enabled": true, "password_register_enabled": true})),
        "/api/user/register" if body["username"] == "dono" => no("Username already exists or has been deleted"),
        "/api/user/register" => ok(Value::Null),
        "/api/user/login" if body["username"] == "dois" => ok(json!({"challenge": "2fa"})),
        "/api/user/login" if body["password"] != "senha-boa" => no("Username or password is incorrect, or user has been banned"),
        "/api/user/login" => ok(json!({"access_token": "boa", "user": {"username": body["username"], "quota": 750000, "used_quota": 5}})),
        "/api/token/" if body.is_object() => ok(Value::Null),
        "/api/token/" if made => ok(json!({"items": [{"id": 7, "name": "Open RustIDE", "status": 1, "unlimited_quota": true, "expired_time": -1}]})),
        "/api/token/" => ok(json!({"items": [{"id": 3, "name": "outra", "status": 1, "unlimited_quota": true, "expired_time": -1}]})),
        "/api/token/7/key" => ok(json!({"key": "sk-panel"})),
        "/api/usage/token/" => json!({"code": true, "data": {"user_quota": {"total_available": 250000, "total_used": 500000}}}).to_string(),
        "/api/subscription/plans" => ok(json!([
            {"plan": {"id": 2, "title": "Plus", "subtitle": "Todo dia", "price_amount": 1.0, "total_amount": 600000, "duration_unit": "month", "duration_value": 1}},
            {"plan": {"id": 3, "title": "Pro", "price_amount": 9.0, "total_amount": 6000000, "duration_unit": "month", "duration_value": 1}},
            {"plan": {"id": 4, "title": "Só no site", "price_amount": 1.0, "total_amount": 1, "allow_balance_pay": false}},
        ])),
        "/api/subscription/self" => {
            let bought = asked.lock().unwrap().iter().any(|(p, b)| p == "/api/subscription/balance/pay" && b["plan_id"] == 2);
            let end = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 30 * 86_400;
            let sub = json!({"subscription": {"plan_id": 2, "amount_total": 600000, "amount_used": 100000, "end_time": end}});
            ok(json!({"subscriptions": if bought { vec![sub] } else { vec![] }}))
        }
        "/api/subscription/balance/pay" if body["plan_id"] == 2 => ok(Value::Null),
        // Hangs up without an answer.
        "/api/subscription/balance/pay" if body["plan_id"] == 5 => return,
        "/api/subscription/balance/pay" if body["plan_id"] == 3 => no("Insufficient balance"),
        "/api/subscription/balance/pay" => no("Subscription plan is not enabled"),
        "/api/user/topup" if body["key"] == "presente" => ok(json!(500000)),
        "/api/user/topup" => no("Redemption failed, please try again later"),
        _ => return reply(c, "404 Not Found", "{}"),
    };
    reply(c, "200 OK", &answer)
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
