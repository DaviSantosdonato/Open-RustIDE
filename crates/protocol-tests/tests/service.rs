//! The real client of the services against a scripted one.

use rustide_ai::{keys, models, service, Agent, Answer, Event, Failure, Image, Key, Mode, Options, Provider, Status};
use rustide_protocol_tests::service::Service;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

fn done(e: &Event) -> bool {
    matches!(e, Event::Done(_))
}

/// One at a time: the keys in memory are of the whole process.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let d = std::env::temp_dir().join(format!("rustide-service-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("p")).unwrap();
        std::fs::write(d.join("p").join("notas.txt"), "ola\n").unwrap();
        Place(d)
    }
    fn notes(&self) -> String {
        std::fs::read_to_string(self.0.join("p").join("notas.txt")).unwrap()
    }
    fn options(&self, id: &str, s: &Service) -> Options {
        Options {
            provider: Provider::Api(service(id).unwrap()),
            cwd: self.0.join("p"),
            data: self.0.join("dados"),
            model: Some("modelo-a".into()),
            url: s.url.clone(),
            ..Default::default()
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(o: &Options) -> Agent {
    Agent::start(o, || {}).unwrap()
}

fn asked(ev: &[Event]) -> String {
    ev.iter().find_map(|e| if let Event::Ask(a) = e { Some(a.id.clone()) } else { None }).unwrap()
}

/// What was sent before stays as it was in every later request.
fn only_grows(bodies: &[Value]) {
    for w in bodies.windows(2) {
        assert_eq!((&w[0]["system"], &w[0]["tools"]), (&w[1]["system"], &w[1]["tools"]));
        let (a, b) = (w[0]["messages"].as_array().unwrap(), w[1]["messages"].as_array().unwrap());
        assert!(b.starts_with(a), "{a:?}\n{b:?}");
    }
}

#[test]
fn a_file_changes_only_after_a_yes_and_the_conversation_goes_on() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    keys::only_in_memory();
    for (id, path) in [("custom", "/v1/chat/completions"), ("anthropic", "/v1/messages")] {
        keys::set(service(id).unwrap(), " boa\n").unwrap();
        let (place, s) = (Place::new(id), Service::start());
        let mut o = place.options(id, &s);
        let mut a = start(&o);
        a.send("mude");
        let ev = until(&mut a, |e| matches!(e, Event::Ask(_)));
        let session = ev.iter().find_map(|e| if let Event::Session(s) = e { Some(s.clone()) } else { None }).unwrap();
        a.answer(&asked(&ev), &Answer::Deny);
        let ev = until(&mut a, done);
        assert!(ev.iter().any(|e| matches!(e, Event::Tool(t) if t.status == Status::Failed)), "{ev:?}");
        assert_eq!(place.notes(), "ola\n");
        // The conversation is kept: another process goes on with it.
        drop(a);
        o.resume = Some(session);
        let mut a = start(&o);
        a.send("mude");
        let ev = until(&mut a, |e| matches!(e, Event::Ask(_)));
        a.answer(&asked(&ev), &Answer::AllowAlways);
        let ev = until(&mut a, done);
        assert_eq!(ev.last(), Some(&Event::Done(None)));
        assert!(ev.iter().any(|e| matches!(e, Event::Tool(t) if t.status == Status::Ok && t.diff == "-ola\n+mudou\n")), "{ev:?}");
        assert!(ev.iter().any(|e| matches!(e, Event::TextDone { text, .. } if text == "Pronto.")), "{ev:?}");
        assert_eq!(place.notes(), "mudou\n");
        let bodies = s.bodies(path);
        assert_eq!(bodies.len(), 4);
        only_grows(&bodies);
        if id == "anthropic" {
            assert_eq!(bodies[3]["messages"][1]["content"][0], json!({"type": "thinking", "thinking": "", "signature": "assinado"}));
        }
        // "Always" holds: the next change does not ask.
        std::fs::write(place.0.join("p").join("notas.txt"), "ola\n").unwrap();
        a.send("mude");
        assert!(!until(&mut a, done).iter().any(|e| matches!(e, Event::Ask(_))));
        assert_eq!(place.notes(), "mudou\n");
    }
}

#[test]
fn modes_stopping_waiting_and_bad_keys() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    keys::only_in_memory();
    let custom = service("custom").unwrap();
    let (place, s) = (Place::new("modos"), Service::start());
    let o = place.options("custom", &s);

    let mut a = start(&o);
    a.send("oi");
    assert_eq!(until(&mut a, done).last(), Some(&Event::Done(Some(Failure::Login))), "no key");
    keys::set(custom, "boa").unwrap();

    let mut a = start(&o);
    a.set_mode(Mode::Plan);
    a.send("mude");
    let ev = until(&mut a, done);
    assert!(!ev.iter().any(|e| matches!(e, Event::Ask(_) | Event::Tool(_))), "{ev:?}");
    assert_eq!(place.notes(), "ola\n");

    a.send("esperar");
    until(&mut a, |e| matches!(e, Event::Text { .. }));
    let t = Instant::now();
    a.stop();
    assert_eq!(until(&mut a, done).last(), Some(&Event::Done(None)));
    assert!(t.elapsed() < Duration::from_secs(2), "stopping waited for the service");

    a.set_mode(Mode::Edit);
    a.send("mude");
    assert!(!until(&mut a, done).iter().any(|e| matches!(e, Event::Ask(_))));
    assert_eq!(place.notes(), "mudou\n");

    // A busy service is asked again.
    let busy = Service::start();
    let mut a = start(&place.options("custom", &busy));
    a.send("cheio");
    assert_eq!(until(&mut a, done).last(), Some(&Event::Done(None)));
    assert_eq!(busy.bodies("/v1/chat/completions").len(), 3);

    assert_eq!(models(custom, &s.url, &Key("ruim".into())), Err(Failure::Login));
    let l = models(custom, &s.url, &Key("boa".into())).unwrap();
    assert_eq!((l.len(), l[0].name.as_str()), (1, "Modelo A"));
    assert!(matches!(models(custom, "http://exemplo.com/v1", &Key("boa".into())), Err(Failure::Said(_))), "a key never goes out in the clear");
}

#[test]
fn an_image_goes_along_and_short_answers_keep_nothing() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    keys::only_in_memory();
    keys::set(service("custom").unwrap(), "boa").unwrap();
    let (place, s) = (Place::new("imagem"), Service::start());
    let png = place.0.join("a.png");
    std::fs::write(&png, b"png").unwrap();
    let mut a = start(&place.options("custom", &s));
    a.send_with("", &[Image::read(Path::new(&png), "image/png").unwrap()]);
    until(&mut a, done);
    let b = &s.bodies("/v1/chat/completions")[0];
    assert_eq!(b["messages"][1]["content"], json!([{"type": "image_url", "image_url": {"url": "data:image/png;base64,cG5n"}}]));

    let mut a = start(&Options { bare: Some("You complete code".into()), ..place.options("custom", &s) });
    for _ in 0..2 {
        a.send("a<CURSOR>");
        assert!(until(&mut a, done).iter().any(|e| matches!(e, Event::TextDone { text, .. } if text == "mundo\nfim")));
    }
    let b = s.bodies("/v1/chat/completions").pop().unwrap();
    assert_eq!((b["messages"].as_array().unwrap().len(), b["tools"].is_null()), (2, true));
    assert_eq!(std::fs::read_dir(place.0.join("dados").join("sessions")).unwrap().count(), 1);
}
