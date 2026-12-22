use super::*;
use std::sync::{Arc, Mutex};

/// The scripts run by the `sh` of this computer.
#[cfg(unix)]
struct Here;

#[cfg(unix)]
impl Far for Here {
    fn run(&self, script: &str, input: &[u8], _large: bool) -> io::Result<Output> {
        rustide_rpc::remote::feed(std::process::Command::new("sh").args(["-c", script]), input)
    }
}

struct Pair {
    e: Engine,
    far: Box<dyn Far>,
    told: Arc<Mutex<Vec<Event>>>,
    root: PathBuf,
    state: PathBuf,
}

fn open(far: Box<dyn Far>, path: &str, dir: &Path) -> (Engine, Arc<Mutex<Vec<Event>>>) {
    let told: Arc<Mutex<Vec<Event>>> = Default::default();
    let t = told.clone();
    let opt = Options { max_file: 1000, ..Default::default() };
    (Engine::new(far, path, &dir.join("copia"), &dir.join("estado.json"), opt, Box::new(move |e| t.lock().unwrap().push(e))), told)
}

impl Pair {
    fn there(&self, script: &str) -> String {
        let o = self.far.run(&format!("cd {} && {{ {script}\n}}", self.e.path), &[], false).unwrap();
        String::from_utf8_lossy(&o.out).into_owned()
    }
    fn here(&self, f: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(f)).ok()
    }
    fn save(&self, f: &str, t: &str) {
        std::fs::write(self.root.join(f), t).unwrap();
    }
    fn pass(&mut self) -> Vec<Event> {
        self.told.lock().unwrap().clear();
        self.e.pass().unwrap();
        self.told.lock().unwrap().clone()
    }
}

/// Everything that can happen to a file on either side.
fn both_sides(make: impl Fn() -> Box<dyn Far>) {
    let id = format!("{}-{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], "");
    let path = format!("/tmp/rustide-pasta-{id}");
    let dir = std::env::temp_dir().join(format!("rustide-copia-{id}"));
    let far = make();
    let setup = format!(
        "rm -rf {path}; mkdir -p {path}/src/fundo {path}/vazia {path}/node_modules/x && cd {path} && printf 'um\\n' >a.txt && printf 'fn x() {{}}\\r\\n' >'src/fundo/com espaço.rs' && printf '#!/bin/sh\\n' >roda.sh && chmod 750 roda.sh && printf x >node_modules/x/i.js && head -c 5000 /dev/zero >grande.bin && ln -s a.txt atalho && printf '%s' -n >./-n"
    );
    assert_eq!(far.run(&setup, &[], false).unwrap().code, 0);
    let (e, told) = open(make(), &path, &dir);
    let mut p = Pair { e, far, told, root: dir.join("copia"), state: dir.join("estado.json") };

    // All comes, but what is too much.
    let ev = p.pass();
    assert!(ev.contains(&Event::Ready { files: 4, large: 1, names: 1 }), "{ev:?}");
    assert_eq!(p.here("a.txt").as_deref(), Some("um\n"));
    assert_eq!(p.here("src/fundo/com espaço.rs").as_deref(), Some("fn x() {}\r\n"));
    assert_eq!(p.here("-n").as_deref(), Some("-n"));
    assert!(p.root.join("vazia").is_dir() && !p.root.join("node_modules").exists() && !p.root.join("grande.bin").exists());
    assert_eq!(p.pass(), []);

    // One side changes, the other follows, and permissions stay.
    p.there("printf 'dois\\n' >a.txt; mkdir nova; printf n >nova/n.txt; rm ./-n");
    p.save("roda.sh", "#!/bin/sh\necho oi\n");
    p.save("src/novo.rs", "// d'água\n");
    std::fs::create_dir(p.root.join("daqui")).unwrap();
    let ev = p.pass();
    assert!(ev.iter().any(|e| matches!(e, Event::Synced { down, up } if down.len() == 2 && up.len() == 2)), "{ev:?}");
    assert_eq!((p.here("a.txt").as_deref(), p.here("nova/n.txt").as_deref(), p.here("-n")), (Some("dois\n"), Some("n"), None));
    assert_eq!(p.there("./roda.sh; cat src/novo.rs; ls -d daqui; ls -l roda.sh | cut -c1-10"), "oi\n// d'água\ndaqui\n-rwxr-x---\n");
    assert_eq!(p.pass(), []);

    // Both change: nobody is overwritten until someone chooses.
    p.there("printf 'de lá\\n' >a.txt");
    p.save("a.txt", "daqui\n");
    let a = p.root.join("a.txt");
    assert!(p.pass().contains(&Event::Conflict { path: a.clone(), gone: false }));
    assert_eq!(p.pass(), []);
    assert_eq!((p.here("a.txt").as_deref(), p.there("cat a.txt").as_str()), (Some("daqui\n"), "de lá\n"));
    assert_eq!(std::fs::read_to_string(p.e.theirs(&a).unwrap()).unwrap(), "de lá\n");
    assert!(p.e.solve(&a, true).unwrap());
    assert_eq!(p.there("cat a.txt"), "daqui\n");
    p.there("printf 'de lá 2\\n' >a.txt");
    p.save("a.txt", "daqui 2\n");
    p.pass();
    // News after the question: the answer is not about them.
    p.there("printf 'de lá 3\\n' >a.txt");
    assert!(!p.e.solve(&a, true).unwrap());
    p.pass();
    assert_eq!(p.there("cat a.txt"), "de lá 3\n");
    assert!(p.e.solve(&a, false).unwrap());
    assert_eq!(p.here("a.txt").as_deref(), Some("de lá 3\n"));
    assert_eq!(p.pass(), []);
    // The same change on both sides is no conflict.
    p.there("printf igual >a.txt");
    p.save("a.txt", "igual");
    assert_eq!(p.pass(), []);

    // Open with changes: the copy waits, and saving shows both.
    p.e.held.insert(a.clone());
    p.there("printf 'outra' >a.txt");
    p.pass();
    assert_eq!(p.here("a.txt").as_deref(), Some("igual"));
    p.e.held.clear();
    p.save("a.txt", "minha");
    assert!(p.pass().contains(&Event::Conflict { path: a.clone(), gone: false }));
    p.e.solve(&a, true).unwrap();

    // Missing here is not deleted there; deleted by the person is, if nobody changed it.
    std::fs::remove_file(&a).unwrap();
    p.pass();
    assert_eq!((p.here("a.txt").as_deref(), p.there("cat a.txt").as_str()), (Some("minha"), "minha"));
    std::fs::remove_file(&a).unwrap();
    p.e.moves.push(Move::Gone(a.clone()));
    p.pass();
    assert_eq!((p.here("a.txt"), p.there("ls a.txt 2>/dev/null").as_str()), (None, ""));
    let n = p.root.join("nova");
    p.there("printf mudou >nova/n.txt");
    std::fs::remove_dir_all(&n).unwrap();
    p.e.moves.push(Move::Gone(n.clone()));
    assert!(p.pass().iter().any(|e| matches!(e, Event::Refused(..))));
    assert_eq!(p.here("nova/n.txt").as_deref(), Some("mudou"));

    // A new name keeps permissions and what was never copied.
    p.there("mkdir -p src/node_modules; printf x >src/node_modules/i.js");
    std::fs::rename(p.root.join("src"), p.root.join("fonte")).unwrap();
    std::fs::rename(p.root.join("roda.sh"), p.root.join("corre.sh")).unwrap();
    p.e.moves.push(Move::To(p.root.join("src"), p.root.join("fonte")));
    p.e.moves.push(Move::To(p.root.join("roda.sh"), p.root.join("corre.sh")));
    p.pass();
    assert_eq!(p.there("cat fonte/node_modules/i.js; ./corre.sh; ls -d src roda.sh 2>/dev/null"), "xoi\n");
    assert!(!p.root.join("src").exists() && p.here("fonte/novo.rs").is_some());
    assert_eq!(p.pass(), []);

    // Deleted there: what is unchanged here goes, what changed is asked.
    p.save("fonte/novo.rs", "// mais\n");
    p.there("rm -r fonte corre.sh");
    let f = p.root.join("fonte").join("novo.rs");
    assert!(p.pass().contains(&Event::Conflict { path: f.clone(), gone: true }));
    assert!(p.here("corre.sh").is_none() && f.exists());
    p.e.solve(&f, true).unwrap();
    assert_eq!(p.there("cat fonte/novo.rs"), "// mais\n");

    // What cannot be written there says so, once, and stays here.
    // The administrator can write anywhere: there, a file in place of a folder does it.
    p.there("printf ro >fixo.txt; chmod 444 fixo.txt");
    p.pass();
    let fixo = p.root.join("fixo.txt");
    p.save("fixo.txt", "novo");
    let root = p.there("id -u") == "0\n";
    let said = p.pass().iter().any(|e| matches!(e, Event::Refused(f, _) if *f == fixo));
    assert_eq!(said, !root);
    assert_eq!(p.pass(), []);
    let there = if root { "novo" } else { "ro" };
    assert_eq!((p.here("fixo.txt").as_deref(), p.there("cat fixo.txt; ls -A | grep rustide").as_str()), (Some("novo"), there));

    // Closed and opened again, with changes on both sides meanwhile.
    drop(p.e);
    std::fs::write(p.root.join("vazia").join("v.txt"), "v").unwrap();
    p.far.run(&format!("printf z >{path}/z.txt"), &[], false).unwrap();
    let (e, told) = open(make(), &path, &dir);
    (p.e, p.told) = (e, told);
    p.pass();
    assert_eq!((p.here("z.txt").as_deref(), p.there("cat vazia/v.txt").as_str()), (Some("z"), "v"));
    // The copy erased by someone: all comes again, nothing goes there.
    let before = p.there("find . | sort");
    std::fs::remove_dir_all(&p.root).unwrap();
    assert!(p.state.is_file());
    let (e, told) = open(make(), &path, &dir);
    (p.e, p.told) = (e, told);
    p.pass();
    assert_eq!(p.there("find . | sort"), before);
    assert_eq!(p.here("z.txt").as_deref(), Some("z"));

    p.far.run(&format!("rm -rf {path}"), &[], false).unwrap();
    // The whole folder gone is an error, and the copy stays.
    assert_eq!(p.e.pass().unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(p.here("z.txt").is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[cfg(unix)]
fn both_sides_stay_the_same_without_losing_changes() {
    both_sides(|| Box::new(Here));
}

/// With a real one: `RUSTIDE_SSH=nome RUSTIDE_SSH_CONFIG=arquivo cargo test -- --ignored ssh`.
#[test]
#[ignore]
fn by_ssh_both_sides_stay_the_same() {
    let host = std::env::var("RUSTIDE_SSH").unwrap();
    ssh::set_program(None, std::env::var_os("RUSTIDE_SSH_CONFIG").map(PathBuf::from));
    both_sides(|| Box::new(Ssh(host.clone())));
}

#[test]
fn names_that_leave_the_copy_are_not_taken() {
    for k in ["../x", "a/../../x", "a//b", "a\\..\\x", "", "a\nb", "x.rustide-tmp"] {
        assert!(!fits(k), "{k}");
    }
    assert!(fits("a b/ç.rs") && fits(".env"));
    #[cfg(windows)]
    for k in ["C:/x", "con", "a/NUL.txt", "a.", "b ", "a?b", "x:y"] {
        assert!(!fits(k), "{k}");
    }
    let l = parse(b"1 2\nf 644 3 1.5 2.5 ./a b\0f 644 1 1 1 ./../x\0f 644 1 1 1 /etc/passwd\0d 0 0 0 0 ./d\0l 0 0 0 0 ./l\0g 0 0 0 0 9 9,\0");
    assert_eq!((l.files.len(), l.files["a b"].stamp.as_str(), l.dirs.len(), l.links, l.odd, l.git.as_str()), (1, "3 1.5 2.5", 1, 1, 1, "9 9,"));
}
