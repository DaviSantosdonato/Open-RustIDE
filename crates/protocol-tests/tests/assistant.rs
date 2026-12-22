//! The real client of the chat against a scripted Claude Code and Codex.

use rustide_ai::{Agent, Answer, Event, Failure, Options, Provider, Status};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Polls until `last` is true for an event; returns all of them.
fn until(a: &mut Agent, last: impl Fn(&Event) -> bool) -> Vec<Event> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut all = Vec::new();
    loop {
        for e in a.poll() {
            let end = last(&e);
            all.push(e);
            if end {
                return all;
            }
        }
        assert!(Instant::now() < deadline, "no answer in time: {all:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn start(provider: Provider, name: &str) -> (Agent, PathBuf) {
    let cwd = std::env::temp_dir().join(format!("rustide-ai-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::write(cwd.join("notas.txt"), "ola\n").unwrap();
    let o = Options { provider, program: env!("CARGO_BIN_EXE_fake-assistant").into(), cwd: cwd.clone(), ..Default::default() };
    (Agent::start(&o, || {}).unwrap(), cwd)
}

fn ask(ev: &[Event]) -> &rustide_ai::Ask {
    ev.iter().find_map(|e| if let Event::Ask(a) = e { Some(a) } else { None }).unwrap()
}

#[test]
fn both_change_a_file_only_after_a_yes() {
    for p in Provider::INSTALLED {
        let (mut a, cwd) = start(p, p.id());
        let notes = || std::fs::read_to_string(cwd.join("notas.txt")).unwrap();
        a.send("mude");
        let ev = until(&mut a, |e| matches!(e, Event::Ask(_)));
        assert!(ev.iter().any(|e| matches!(e, Event::Models(m) if !m.is_empty())), "{ev:?}");
        assert_eq!(ev.iter().any(|e| matches!(e, Event::Switched { .. })), p == Provider::Codex);
        assert!(ask(&ev).tool.subject == "notas.txt" && ask(&ev).tool.diff.contains("+mudou"), "{ev:?}");
        assert_eq!(notes(), "ola\n");
        a.answer(&ask(&ev).id, &Answer::Deny);
        let end = until(&mut a, |e| matches!(e, Event::Done(_)));
        assert!(end.iter().any(|e| matches!(e, Event::Tool(t) if t.status == Status::Failed)), "{end:?}");
        assert_eq!(notes(), "ola\n", "{} changed the file after a no", p.name());

        a.send("mude");
        let ev = until(&mut a, |e| matches!(e, Event::Ask(_)));
        a.answer(&ask(&ev).id, &Answer::Allow);
        let end = until(&mut a, |e| matches!(e, Event::Done(_)));
        assert!(end.iter().any(|e| matches!(e, Event::Tool(t) if t.status == Status::Ok)), "{end:?}");
        assert_eq!(notes(), "mudou\n");
        drop(a);
        let _ = std::fs::remove_dir_all(cwd);
    }
}

#[test]
fn stopping_signing_in_and_falling_over() {
    let (mut a, cwd) = start(Provider::Claude, "fim");
    a.send("esperar");
    until(&mut a, |e| matches!(e, Event::Session(_)));
    a.stop();
    assert_eq!(until(&mut a, |e| matches!(e, Event::Done(_))).last(), Some(&Event::Done(None)));
    a.send("entrar");
    assert_eq!(until(&mut a, |e| matches!(e, Event::Done(_))).last(), Some(&Event::Done(Some(Failure::Login))));
    a.send("cair");
    let ev = until(&mut a, |e| matches!(e, Event::Exited(_)));
    assert_eq!(ev.last(), Some(&Event::Exited("motivo da queda".into())));
    assert!(!a.alive());
    let _ = std::fs::remove_dir_all(cwd);
}

/// With the real programs and the person's account: `cargo test -p rustide-protocol-tests --test
/// assistant -- --ignored --nocapture`.
#[test]
#[ignore]
fn the_installed_claude_asks_before_running_a_command() {
    let cwd = std::env::temp_dir().join(format!("rustide-ai-live-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).unwrap();
    let program = rustide_ai::find(Provider::Claude, "").expect("Claude Code is not installed");
    let o = Options { program, cwd: cwd.clone(), model: Some("haiku".into()), ..Default::default() };
    let mut a = Agent::start(&o, || {}).unwrap();
    a.send("Run exactly this shell command and tell me what it printed: node -e \"console.log(6*7)\"");
    let ev = until(&mut a, |e| matches!(e, Event::Ask(_) | Event::Done(_)));
    eprintln!("{ev:#?}");
    a.answer(&ask(&ev).id, &Answer::Allow);
    let end = until(&mut a, |e| matches!(e, Event::Done(_)));
    eprintln!("{end:#?}");
    assert!(end.iter().any(|e| matches!(e, Event::Tool(t) if t.output.contains("42"))));
    let _ = std::fs::remove_dir_all(cwd);
}

#[test]
#[ignore]
fn the_installed_codex_opens_a_conversation() {
    let program = rustide_ai::find(Provider::Codex, "").expect("Codex is not installed");
    let o = Options { provider: Provider::Codex, program, cwd: std::env::temp_dir(), mode: rustide_ai::Mode::Plan, ..Default::default() };
    let mut a = Agent::start(&o, || {}).unwrap();
    a.send("Responda só: ok");
    let ev = until(&mut a, |e| matches!(e, Event::Done(_)));
    eprintln!("{ev:#?}");
    assert!(ev.iter().any(|e| matches!(e, Event::Session(_))));
}

#[test]
#[ignore]
fn the_installed_claude_completes_code() {
    let program = rustide_ai::find(Provider::Claude, "").expect("Claude Code is not installed");
    let bare = Some("You complete code. Reply only with the text to insert at <CURSOR>, no fences, no explanation.".into());
    let o = Options { program, cwd: std::env::temp_dir(), model: Some("haiku".into()), bare, ..Default::default() };
    let mut a = Agent::start(&o, || {}).unwrap();
    for ask in ["File: a.rs (rust)\n\nfn soma(a: i32, b: i32) -> i32 {\n    <CURSOR>\n}\n", "File: a.py (python)\n\ndef dobro(x):\n    return <CURSOR>\n"] {
        let t = Instant::now();
        a.send(ask);
        let ev = until(&mut a, |e| matches!(e, Event::Done(_)));
        eprintln!("{:?} {ev:?}", t.elapsed());
        assert!(ev.iter().any(|e| matches!(e, Event::TextDone { text, .. } if !text.trim().is_empty())));
    }
}

#[test]
#[ignore]
fn the_installed_claude_changes_a_file_after_a_yes() {
    let cwd = std::env::temp_dir().join(format!("rustide-ai-edit-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).unwrap();
    let file = cwd.join("notas.txt");
    std::fs::write(&file, "ola\n").unwrap();
    let program = rustide_ai::find(Provider::Claude, "").expect("Claude Code is not installed");
    let o = Options { program, cwd: cwd.clone(), model: Some("haiku".into()), ..Default::default() };
    let mut a = Agent::start(&o, || {}).unwrap();
    a.send("Read notas.txt, then use the Edit tool to replace the word ola with mudou. Do nothing else.");
    let ev = until(&mut a, |e| matches!(e, Event::Ask(_) | Event::Done(_)));
    let Some(Event::Ask(q)) = ev.last() else { panic!("{ev:#?}") };
    assert!(q.tool.subject == "notas.txt" && q.tool.diff.contains("+mudou"), "{q:#?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ola\n", "changed before the yes");
    a.answer(&q.id, &Answer::Allow);
    let end = until(&mut a, |e| matches!(e, Event::Done(_)));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mudou\n", "{end:#?}");
    drop(a);
    let _ = std::fs::remove_dir_all(cwd);
}

#[test]
#[ignore]
fn the_installed_claude_sees_an_image() {
    let program = rustide_ai::find(Provider::Claude, "").expect("Claude Code is not installed");
    let o = Options { program, cwd: std::env::temp_dir(), model: Some("haiku".into()), ..Default::default() };
    let mut a = Agent::start(&o, || {}).unwrap();
    let png = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vermelho.png");
    a.send_with("What color is this image? One word, in English.", &[rustide_ai::Image::read(&png, "image/png").unwrap()]);
    let ev = until(&mut a, |e| matches!(e, Event::Done(_)));
    assert!(ev.iter().any(|e| matches!(e, Event::TextDone { text, .. } if text.to_lowercase().contains("red"))), "{ev:#?}");
}
