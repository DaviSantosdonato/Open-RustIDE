use super::*;
use std::io::Write;
use std::net::TcpListener;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("rustide-features-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// A feature in the project.
fn own(d: &Dir, name: &str, about: Value) {
    let f = d.0.join("config").join(name);
    std::fs::create_dir_all(&f).unwrap();
    std::fs::write(f.join("devcontainer-feature.json"), about.to_string()).unwrap();
    std::fs::write(f.join("install.sh"), "#!/bin/sh\r\necho ok\r\n").unwrap();
}

fn get(d: &Dir, features: Value, order: &[&str]) -> Result<Set, (String, String)> {
    let order: Vec<String> = order.iter().map(|s| s.to_string()).collect();
    let ask = Ask { list: &wanted(&features), order: &order, config: &d.0.join("config"), here: "/ana/loja", there: "/w", id: "abc" };
    let out = d.0.join("saida");
    let _ = std::fs::remove_dir_all(&out);
    prepare(&ask, &out, &|_| {}, &|| false)
}

fn ids(s: &Set) -> Vec<&str> {
    s.list.iter().map(|r| r.id.as_str()).collect()
}

#[test]
fn where_each_one_comes_from() {
    let at = Path::new(".");
    let reg = |h: &str, p: &str, t: &str| Ok(From::Registry(h.into(), p.into(), t.into()));
    assert_eq!(source("ghcr.io/Dono/coisas/node:1.2", at), reg("ghcr.io", "dono/coisas/node", "1.2"));
    assert_eq!(source("ghcr.io/a/b", at), reg("ghcr.io", "a/b", "latest"));
    assert_eq!(source("ghcr.io/a/b@sha256:00", at), reg("ghcr.io", "a/b", "sha256:00"));
    assert_eq!(source("node", at), reg("ghcr.io", "devcontainers/features/node", "1"));
    assert_eq!(source("localhost:5000/a/b:1", at), reg("localhost:5000", "a/b", "1"));
    assert!(matches!(source("https://x.org/f.tgz", at), Ok(From::Address(_))));
    for bad in ["http://x.org/f.tgz", "ghcr.io/a/../b:1", "ghcr.io/a b:1", "file:///etc/passwd", "./nao-existe", "ghcr.io/a?x=1"] {
        assert!(source(bad, at).is_err(), "{bad}");
    }
    let d = dir("fora");
    own(&d, "a", json!({}));
    own(&d, "../fora", json!({}));
    let c = d.0.join("config");
    assert!(matches!(source("./a", &c), Ok(From::Folder(_))) && source("../fora", &c).is_err() && source("./a/../../fora", &c).is_err());
}

#[test]
fn options_become_variables() {
    let names = ["version", "installTools", "a-b", "1x", "_y"].map(variable);
    assert_eq!(names, ["VERSION", "INSTALLTOOLS", "A_B", "_X", "_Y"]);
    let d = dir("opcoes");
    own(
        &d,
        "a",
        json!({ "id": "a", "options": { "version": { "default": "lts" }, "extra": { "type": "boolean", "default": true } },
        "containerEnv": { "PATH": "/opt/a:${PATH}", "RUIM=1\nRUN x": "y" } }),
    );
    let s = get(&d, json!({ "./a": { "extra": false, "nota": "it's" } }), &[]).unwrap();
    let f = std::fs::read_to_string(s.write("python:3.13", "", "ana:ana").unwrap()).unwrap();
    assert!(f.starts_with("FROM python:3.13\nUSER root\nENV PATH=\"/opt/a:${PATH}\"\nCOPY 0/ ") && f.ends_with("USER root\n") && !f.contains("RUIM"), "{f}");
    let run = std::fs::read_to_string(s.dir.join("0").join(".rustide-run.sh")).unwrap();
    for l in ["export VERSION='lts'", "export EXTRA='false'", "_REMOTE_USER='ana' _CONTAINER_USER='root'", "export NOTA="] {
        assert!(run.contains(l) || run.replace('\'', "").contains(&l.replace('\'', "")), "{l}\n{run}");
    }
    // A script saved on Windows runs there.
    assert_eq!(std::fs::read_to_string(s.dir.join("0").join("install.sh")).unwrap(), "#!/bin/sh\necho ok\n");
    // A text alone is the version.
    assert!(get(&d, json!({ "./a": "20" }), &[]).unwrap().list[0].options.contains(&("version".into(), "20".into())));
}

#[test]
fn the_order_they_go_in() {
    let d = dir("ordem");
    own(&d, "a", json!({ "id": "a", "dependsOn": { "./c": {} } }));
    own(&d, "b", json!({ "id": "b", "installsAfter": ["./a", "./ausente"] }));
    own(&d, "c", json!({ "id": "c" }));
    own(&d, "d", json!({ "id": "d" }));
    let s = get(&d, json!({ "./b": {}, "./a": {}, "./d": {}, "./x": false }), &[]).unwrap();
    assert_eq!(ids(&s), ["./d", "./c", "./a", "./b"]);
    let s = get(&d, json!({ "./b": {}, "./a": {}, "./d": {} }), &["./c", "./a"]).unwrap();
    assert_eq!(ids(&s), ["./c", "./a", "./b", "./d"]);
    // The same one twice goes in once; with other options, twice.
    assert_eq!(get(&d, json!({ "./a": {}, "./c": {} }), &[]).unwrap().list.len(), 2);
    assert_eq!(get(&d, json!({ "./a": {}, "./c": "2" }), &[]).unwrap().list.len(), 3);
    own(&d, "e", json!({ "dependsOn": { "./f": {} } }));
    own(&d, "f", json!({ "dependsOn": { "./e": {} } }));
    assert_eq!(get(&d, json!({ "./e": {} }), &[]).unwrap_err().0, "features");
    // Preferring to come after each other does not stop them.
    own(&d, "g", json!({ "installsAfter": ["./h"] }));
    own(&d, "h", json!({ "installsAfter": ["./g"] }));
    assert_eq!(get(&d, json!({ "./g": {}, "./h": {} }), &[]).unwrap().list.len(), 2);
}

#[test]
fn what_they_ask_of_this_computer_is_told() {
    let d = dir("acesso");
    own(
        &d,
        "a",
        json!({ "privileged": true, "init": true, "capAdd": ["SYS_PTRACE"], "entrypoint": "/usr/local/share/docker-init.sh",
        "mounts": [{ "source": "dados-${devcontainerId}", "target": "/var/lib/docker", "type": "volume" }, "type=bind,source=/var/run/docker.sock,target=/s"],
        "postCreateCommand": "echo ${containerWorkspaceFolder}", "postStartCommand": ["a", "b"] }),
    );
    let e = get(&d, json!({ "./a": {} }), &[]).unwrap().extra;
    assert_eq!(e.reach, ["--cap-add SYS_PTRACE", "--privileged", "type=bind,source=/var/run/docker.sock,target=/s"]);
    assert!(e.args.iter().any(|a| a.contains("source=dados-abc")) && e.args.contains(&"--init".to_string()), "{:?}", e.args);
    assert_eq!(e.service["volumes"][0], json!({ "type": "volume", "source": "dados-abc", "target": "/var/lib/docker" }));
    assert_eq!((&e.create[..], &e.start[..]), (&[Cmd::Line("echo /w".into())][..], &[Cmd::Words(vec!["a".into(), "b".into()])][..]));
    assert_eq!(Extra::read(&e.label()), Some(e));
}

fn tar_of(files: &[(&str, &str)]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for (n, t) in files {
        let mut h = tar::Header::new_gnu();
        // Written by hand: the library refuses names that leave the folder.
        h.as_old_mut().name[..n.len()].copy_from_slice(n.as_bytes());
        h.set_size(t.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append(&h, t.as_bytes()).unwrap();
    }
    b.into_inner().unwrap()
}

fn sha(b: &[u8]) -> String {
    format!("sha256:{}", Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// A registry that asks for a pass, as the one of GitHub does.
fn registry(layer: Vec<u8>, digest: String) -> (String, Vec<u8>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = l.local_addr().unwrap().to_string();
    let list = json!({ "layers": [{ "mediaType": "application/vnd.devcontainers.layer.v1+tar", "digest": digest }] }).to_string().into_bytes();
    let (at, manifest) = (host.clone(), list.clone());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let (mut all, mut buf) = (Vec::new(), [0; 1024]);
            while !all.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(n @ 1..) => all.extend(&buf[..n]),
                    _ => break,
                }
            }
            let t = String::from_utf8_lossy(&all).into_owned();
            let path = t.split(' ').nth(1).unwrap_or_default();
            let (code, head, body) = if path.starts_with("/passe?service=s&scope=repository:x/y:pull") {
                ("200 OK", String::new(), br#"{"token":"abc"}"#.to_vec())
            } else if !t.contains("Bearer abc") {
                (
                    "401 Unauthorized",
                    format!("WWW-Authenticate: Bearer realm=\"http://{at}/passe\",service=\"s\",scope=\"repository:x/y:pull\"\r\n"),
                    Vec::new(),
                )
            } else if path.starts_with("/v2/x/y/manifests/") {
                ("200 OK", String::new(), manifest.clone())
            } else {
                ("200 OK", String::new(), layer.clone())
            };
            let _ = s.write_all(format!("HTTP/1.1 {code}\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(&body);
        }
    });
    (host, list)
}

#[test]
fn one_from_a_registry() {
    let d = dir("registro");
    std::fs::create_dir_all(d.0.join("config")).unwrap();
    let layer = tar_of(&[("./devcontainer-feature.json", r#"{"id":"y"}"#), ("./install.sh", "echo"), ("../fora.txt", "nao")]);
    let (host, list) = registry(layer.clone(), sha(&layer));
    let s = get(&d, json!({ format!("{host}/x/y:1"): {} }), &[]).unwrap();
    assert!(s.dir.join("0").join("install.sh").is_file() && !s.dir.join("fora.txt").exists());
    // Settled on one exact version, by the lock file.
    let lock = |digest: &str| {
        std::fs::write(
            d.0.join("config").join("devcontainer-lock.json"),
            json!({ "features": { format!("{host}/x/y:1"): { "resolved": format!("{host}/x/y@{digest}") } } }).to_string(),
        )
        .unwrap()
    };
    lock(&sha(&list));
    get(&d, json!({ format!("{host}/x/y:1"): {} }), &[]).unwrap();
    lock(&sha(b"outra"));
    assert!(get(&d, json!({ format!("{host}/x/y:1"): {} }), &[]).unwrap_err().1.starts_with("SHA-256"));
    // What arrives is not what was announced.
    let (host, _) = registry(layer, sha(b"outra coisa"));
    let (id, why) = get(&d, json!({ format!("{host}/x/y:1"): {} }), &[]).unwrap_err();
    assert!(id.contains("/x/y:1") && why.starts_with("SHA-256"), "{why}");
}

#[test]
fn adding_one_keeps_the_text() {
    let t = add("{\n  // meu\n  \"image\": \"x\"\n}\n", KNOWN[0].1).unwrap();
    assert!(t.contains("// meu") && t.contains("features/node:1\": {}"), "{t}");
    assert_eq!(add(&t, "ghcr.io/devcontainers/features/node:2").unwrap(), t);
    for (_, id) in KNOWN {
        assert!(matches!(source(id, Path::new(".")), Ok(From::Registry(..))));
    }
}
