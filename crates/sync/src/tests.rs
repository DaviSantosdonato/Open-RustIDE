use super::*;
use std::sync::atomic::AtomicBool;

/// Two computers with a place between them.
struct World {
    root: PathBuf,
    place: Place,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn world(name: &str, git: bool) -> World {
    let root = std::env::temp_dir().join(format!("rustide-sync-{name}-{git}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let there = root.join("nuvem");
    std::fs::create_dir_all(&there).unwrap();
    if git {
        let ok = std::process::Command::new("git").args(["init", "-q", "--bare"]).current_dir(&there).status().unwrap().success();
        assert!(ok);
    }
    World { root, place: if git { Place::Git(there.to_string_lossy().replace('\\', "/")) } else { Place::Folder(there) } }
}

impl World {
    fn on(&self, pc: &str, parts: Parts) {
        State::new(self.place.clone(), parts).save(&self.root.join(pc).join("sync")).unwrap();
    }
    fn file(&self, pc: &str, f: &str) -> PathBuf {
        self.root.join(pc).join("User").join(f)
    }
    fn put(&self, pc: &str, f: &str, t: &str) {
        let p = self.file(pc, f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }
    fn get(&self, pc: &str, f: &str) -> Value {
        std::fs::read_to_string(self.file(pc, f)).ok().and_then(|t| rustide_config::jsonc::parse(&t).ok()).unwrap_or(Value::Null)
    }
    fn round(&self, pc: &str, ext: &[&str], answer: Option<(Side, Vec<Conflict>)>) -> Result<Done, Error> {
        let (dir, user) = (self.root.join(pc).join("sync"), self.root.join(pc).join("User"));
        let state = State::load(&dir).unwrap();
        let (ignored, stop) = (Ignored::new(Vec::new()), AtomicBool::new(false));
        let job = Job { dir: &dir, user: &user, state, installed: ids(ext.iter().copied()), ignored, answer, asked: false, check: false, stop: &stop };
        let done = run(job)?;
        assert!(finish(&dir, &user, &done)?);
        Ok(done)
    }
}

fn both(name: &str, f: impl Fn(World)) {
    f(world(name, false));
    f(world(name, true));
}

#[test]
fn two_computers_end_up_equal() {
    both("iguais", |w| {
        w.on("a", Parts::default());
        w.on("b", Parts::default());
        w.put("a", "settings.json", "{\n  \"editor.fontSize\": 18, // grande\n  \"git.path\": \"C:/git.exe\"\n}\n");
        w.put("a", "keybindings.json", "[{\"key\":\"ctrl+k\",\"command\":\"x\"}]");
        w.put("a", "snippets/rust.json", "{\"um\":{\"body\":\"1\"}}");
        w.put("a", "profiles/Aulas/settings.json", "{\"editor.fontSize\":24}");
        assert!(w.round("a", &["a.b"], None).unwrap().sent);
        // The file that is shared does not carry what belongs to one computer.
        if let Place::Folder(f) = &w.place {
            let t = std::fs::read_to_string(f.join(FILE)).unwrap();
            assert!(t.contains("grande") && !t.contains("git.exe"), "{t}");
        }
        let d = w.round("b", &["c.d"], None).unwrap();
        assert_eq!((names(&d.install).collect::<Vec<_>>(), d.sent), (vec!["a.b"], true));
        assert_eq!(w.get("b", "settings.json"), json!({ "editor.fontSize": 18 }));
        assert_eq!(w.get("b", "profiles/Aulas/settings.json")["editor.fontSize"], 24);
        assert!(w.file("b", "keybindings.json").exists() && w.file("b", "snippets/rust.json").exists());

        // Each one changes something else, and one takes a profile and an extension away.
        w.put("b", "settings.json", "{\n  \"editor.fontSize\": 18,\n  \"editor.wordWrap\": \"on\"\n}\n");
        std::fs::remove_dir_all(w.file("b", "profiles/Aulas")).unwrap();
        w.round("b", &["c.d", "a.b"], None).unwrap();
        w.round("b", &["c.d"], None).unwrap();
        w.put("a", "settings.json", "{\n  \"editor.fontSize\": 20, // maior\n  \"git.path\": \"C:/git.exe\"\n}\n");
        let d = w.round("a", &["a.b"], None).unwrap();
        assert_eq!((names(&d.install).collect::<Vec<_>>(), names(&d.remove).collect::<Vec<_>>()), (vec!["c.d"], vec!["a.b"]));
        assert_eq!(w.get("a", "settings.json"), json!({ "editor.fontSize": 20, "git.path": "C:/git.exe", "editor.wordWrap": "on" }));
        assert!(std::fs::read_to_string(w.file("a", "settings.json")).unwrap().contains("// maior"));
        assert!(!w.file("a", "profiles/Aulas").exists());
        w.round("b", &["c.d"], None).unwrap();
        assert_eq!(w.get("b", "settings.json"), json!({ "editor.fontSize": 20, "editor.wordWrap": "on" }));

        // And then it is quiet: nothing goes back and forth.
        for pc in ["a", "b", "a", "b"] {
            let d = w.round(pc, &["c.d"], None).unwrap();
            assert!(!d.sent && d.changed() == 0 && d.install.is_empty() && d.remove.is_empty(), "{pc}");
        }
        // What was here before a change that came is kept.
        assert!(w.root.join("a/sync/backup").exists());
    });
}

#[test]
fn the_person_chooses_between_two_changes() {
    both("escolha", |w| {
        w.on("a", Parts::default());
        w.on("b", Parts::default());
        w.put("a", "settings.json", "{\"editor.fontSize\":12}");
        w.put("b", "settings.json", "{\"editor.fontSize\":16,\"editor.tabSize\":2}");
        w.round("a", &[], None).unwrap();
        let Err(Error::Conflicts(c)) = w.round("b", &[], None) else { panic!("no conflict") };
        assert_eq!((c.len(), c[0].here.as_str(), c[0].there.as_str()), (1, "16", "12"));
        assert_eq!(w.get("b", "settings.json")["editor.fontSize"], 16, "nothing changes before the choice");
        // A choice made for something else does not count.
        let old = vec![Conflict { there: "99".into(), ..c[0].clone() }];
        assert!(matches!(w.round("b", &[], Some((Side::There, old))), Err(Error::Conflicts(_))));
        w.round("b", &[], Some((Side::There, c))).unwrap();
        assert_eq!(w.get("b", "settings.json"), json!({ "editor.fontSize": 12, "editor.tabSize": 2 }));
        w.round("a", &[], None).unwrap();
        assert_eq!(w.get("a", "settings.json"), json!({ "editor.fontSize": 12, "editor.tabSize": 2 }));
    });
}

/// Services like OneDrive keep one of two files written at the same time.
#[test]
fn a_writing_that_was_lost_goes_again() {
    let w = world("perdida", false);
    let Place::Folder(there) = w.place.clone() else { unreachable!() };
    w.on("a", Parts::default());
    w.on("b", Parts::default());
    w.put("a", "settings.json", "{\"editor.tabSize\":2}");
    w.round("a", &[], None).unwrap();
    w.round("b", &[], None).unwrap();
    let old = std::fs::read(there.join(FILE)).unwrap();
    w.put("a", "settings.json", "{\"editor.tabSize\":2,\"editor.wordWrap\":\"on\"}");
    w.round("a", &[], None).unwrap();
    // The other one did not see it and wrote over it.
    std::fs::write(there.join(FILE), old).unwrap();
    w.put("b", "settings.json", "{\"editor.tabSize\":3}");
    w.round("b", &[], None).unwrap();
    w.round("a", &[], None).unwrap();
    w.round("b", &[], None).unwrap();
    for pc in ["a", "b"] {
        assert_eq!(w.get(pc, "settings.json"), json!({ "editor.tabSize": 3, "editor.wordWrap": "on" }), "{pc}");
    }
}

#[test]
fn a_part_that_is_off_stays_as_it_is() {
    let w = world("partes", false);
    w.on("a", Parts::default());
    w.on("b", Parts { settings: false, extensions: false, ..Parts::default() });
    w.put("a", "settings.json", "{\"editor.tabSize\":2}");
    w.put("b", "settings.json", "{\"editor.tabSize\":8}");
    w.put("b", "snippets/go.json", "{}");
    w.round("a", &["a.b"], None).unwrap();
    let d = w.round("b", &[], None).unwrap();
    assert!(d.install.is_empty());
    assert_eq!(w.get("b", "settings.json")["editor.tabSize"], 8);
    let d = w.round("a", &["a.b"], None).unwrap();
    assert!(d.remove.is_empty() && w.file("a", "snippets/go.json").exists());
    assert_eq!(w.get("a", "settings.json")["editor.tabSize"], 2);
    // Turned on later, the two sides meet for the first time.
    let dir = w.root.join("b/sync");
    let mut s = State::load(&dir).unwrap();
    s.parts = Parts::default();
    s.save(&dir).unwrap();
    assert!(matches!(w.round("b", &[], None), Err(Error::Conflicts(_))));
}

#[test]
fn a_shared_file_cannot_write_elsewhere() {
    let v = json!({ "version": 1, "extensions": ["a.b", "../x.y", "a"], "files": {
        "settings.json": "{}", "../fora.json": "x", "snippets/../../x.json": "x", "snippets/a.exe": "x", "profiles/../settings.json": "x",
        "profiles/a/b/settings.json": "x", "profiles/Aulas/settings.json": "{}", "C:/x.json": "x", "profile.txt": "x", "snippets/a\\b.json": "x" } });
    let d = Doc::read(&v.to_string()).unwrap();
    assert_eq!(d.files.keys().collect::<Vec<_>>(), ["profiles/Aulas/settings.json", "settings.json"]);
    assert_eq!(d.extensions.unwrap().len(), 1);
    assert_eq!(Doc::read(r#"{"version":2,"files":{}}"#), Err(Error::Newer));
    assert_eq!(Doc::read("{ meio"), Err(Error::Broken(FILE.into())));
}

#[test]
fn what_can_go_wrong_changes_nothing() {
    let w = world("erros", false);
    let Place::Folder(there) = w.place.clone() else { unreachable!() };
    w.on("a", Parts::default());
    w.put("a", "settings.json", "{ \"a\": ");
    assert_eq!(w.round("a", &[], None).unwrap_err(), Error::Broken("settings.json".into()));
    assert!(!there.join(FILE).exists());
    w.put("a", "settings.json", "{}");
    std::fs::write(there.join(FILE), "").unwrap();
    assert_eq!(w.round("a", &[], None).unwrap_err(), Error::Broken(FILE.into()));
    std::fs::remove_dir_all(&there).unwrap();
    assert_eq!(w.round("a", &[], None).unwrap_err(), Error::NoFolder(there));
}

/// Something typed while it was talking to the place is not lost.
#[test]
fn a_change_made_in_the_meantime_waits_for_the_next_round() {
    let w = world("meio", false);
    w.on("a", Parts::default());
    w.on("b", Parts::default());
    w.put("a", "settings.json", "{\"editor.tabSize\":2}");
    w.round("a", &[], None).unwrap();
    let (dir, user) = (w.root.join("b/sync"), w.root.join("b/User"));
    let stop = AtomicBool::new(false);
    let job = Job {
        dir: &dir,
        user: &user,
        state: State::load(&dir).unwrap(),
        installed: Ids::new(),
        ignored: Ignored::new(Vec::new()),
        answer: None,
        asked: false,
        check: false,
        stop: &stop,
    };
    let done = run(job).unwrap();
    w.put("b", "settings.json", "{\"editor.wordWrap\":\"on\"}");
    assert!(!finish(&dir, &user, &done).unwrap());
    assert_eq!(w.get("b", "settings.json"), json!({ "editor.wordWrap": "on" }));
    w.round("b", &[], None).unwrap();
    assert_eq!(w.get("b", "settings.json"), json!({ "editor.wordWrap": "on", "editor.tabSize": 2 }));
}

/// Two computers push to the repository at the same time.
#[test]
fn a_push_that_came_second_joins_and_goes_again() {
    let w = world("corrida", true);
    w.on("a", Parts::default());
    w.on("b", Parts::default());
    w.put("a", "settings.json", "{\"editor.tabSize\":2}");
    w.put("b", "settings.json", "{\"editor.wordWrap\":\"on\"}");
    std::thread::scope(|s| {
        let t: Vec<_> = ["a", "b"].map(|pc| s.spawn(|| w.round(pc, &[], None).unwrap())).into_iter().collect();
        t.into_iter().for_each(|t| drop(t.join().unwrap()));
    });
    w.round("a", &[], None).unwrap();
    w.round("b", &[], None).unwrap();
    for pc in ["a", "b"] {
        assert_eq!(w.get(pc, "settings.json"), json!({ "editor.tabSize": 2, "editor.wordWrap": "on" }));
    }
}

fn names(i: &Ids) -> impl Iterator<Item = &str> {
    i.keys().map(String::as_str)
}
