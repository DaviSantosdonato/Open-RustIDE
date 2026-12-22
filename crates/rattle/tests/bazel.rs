//! The whole path from an assistant's message to Bazel and back, with a script in Bazel's place.
//! Only where Rattle itself builds: on Windows the command goes through WSL.
#![cfg(target_os = "linux")]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const BAZEL: &str = r#"#!/bin/sh
# Anything left on standard input would be the assistant's next message.
[ -z "$(cat)" ] || { echo "ERROR: got input" >&2; exit 9; }
case "$*" in
  *slow*) sleep 60 ;;
  "run --color=no --curses=no //app:hello.dev -- --only main")
    printf 'error: `main` has goals that its tactic does not prove\n  --> app/src/main.rt:1:4\n   |\n 1 | fn main() {}\n   |    ^^^^\n    goal returns, line 1 : ⟦result ≡ 0⟧\n\n' >&2
    exit 1 ;;
  "build --color=no --curses=no //app:hello") echo "INFO: Build completed successfully" >&2 ;;
  *) echo "ERROR: unexpected: $*" >&2; exit 2 ;;
esac
"#;

#[test]
fn an_assistant_checks_proves_and_cancels() {
    let dir = std::env::temp_dir().join(format!("rustide-mcp-bazel-{}", std::process::id()));
    for (name, rule) in [("app", "hello"), ("slow", "slow")] {
        std::fs::create_dir_all(dir.join(name).join("src")).unwrap();
        std::fs::write(dir.join(name).join("BUILD.bazel"), format!("rattle_binary(name = \"{rule}\")\n")).unwrap();
        std::fs::write(dir.join(name).join("src/main.rt"), "fn main() {}\n").unwrap();
    }
    std::fs::write(dir.join("MODULE.bazel"), "").unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("bin/bazel"), BAZEL).unwrap();
    std::fs::set_permissions(dir.join("bin/bazel"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PATH", format!("{}:{}", dir.join("bin").display(), std::env::var("PATH").unwrap()));

    let (ours, theirs) = UnixStream::pair().unwrap();
    let input = theirs.try_clone().unwrap();
    let server = std::thread::spawn(move || rustide_rattle::mcp::serve(BufReader::new(input), theirs, "1"));
    ours.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut lines = BufReader::new(ours.try_clone().unwrap()).lines();
    let mut out = ours.try_clone().unwrap();
    let mut send = |v: Value| writeln!(out, "{v}").unwrap();
    let mut next = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    let call = |id: u64, tool: &str, args: Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": args}});
    let app = dir.join("app").to_string_lossy().into_owned();

    send(call(1, "rattle_check", json!({"path": app, "only": "main"})));
    let r = &next()["result"]["structuredContent"];
    assert_eq!(r["status"], "failed", "{r}");
    assert_eq!(r["findings"][0]["open_goals"], json!([{"name": "returns", "claim": "⟦result ≡ 0⟧"}]));
    assert_eq!(r["findings"][0]["file"], json!(dir.join("app/src/main.rt")));

    send(call(2, "rattle_build", json!({"path": app})));
    let r = &next()["result"]["structuredContent"];
    assert_eq!(r["status"], "proved", "{r}");

    // Canceled: no answer to 3, and the server still answers 4 at once.
    let start = Instant::now();
    send(call(3, "rattle_build", json!({"path": dir.join("slow")})));
    std::thread::sleep(Duration::from_millis(500));
    send(json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 3}}));
    send(json!({"jsonrpc": "2.0", "id": 4, "method": "ping"}));
    assert_eq!(next()["id"], 4);
    ours.shutdown(std::net::Shutdown::Write).unwrap();
    server.join().unwrap();
    assert!(start.elapsed() < Duration::from_secs(20), "the build went on after being canceled");
    let _ = std::fs::remove_dir_all(&dir);
}
