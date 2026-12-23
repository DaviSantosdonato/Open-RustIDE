//! Features (<https://containers.dev/implementors/features>): tools that a configuration asks to
//! have in the container. They come from a registry of images, an address or the project, and are
//! installed by building one more image over the one of the project.

use crate::plan::{commands, expand, mount, texts, Cmd};
use rustide_rpc::ssh::quote;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the ones written with a single name are.
const OFFICIAL: &str = "ghcr.io/devcontainers/features";
const MAX: u64 = 100 * 1024 * 1024;
const MAX_FILES: usize = 5000;

/// One that the configuration asks for: its name, as written, and its options.
#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub id: String,
    pub options: Value,
}

pub fn wanted(v: &Value) -> Vec<Feature> {
    let all = v.as_object().into_iter().flatten().filter(|(_, o)| **o != Value::Bool(false));
    all.map(|(id, options)| Feature { id: id.clone(), options: options.clone() }).collect()
}

#[derive(Clone, Debug, PartialEq)]
enum From {
    /// Registry, path there and tag or digest.
    Registry(String, String, String),
    Address(String),
    Folder(PathBuf),
}

/// Where one comes from. `dir` is the folder of the configuration.
fn source(id: &str, dir: &Path) -> Result<From, String> {
    if id.starts_with("./") || id.starts_with("../") {
        // A project only brings what is its own.
        let real = |p: &Path| std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
        let f = real(&dir.join(id))?;
        return if f.starts_with(real(dir)?) { Ok(From::Folder(f)) } else { Err(".devcontainer/…?".into()) };
    }
    if id.contains("://") {
        return if safe(id) { Ok(From::Address(id.into())) } else { Err("https://…?".into()) };
    }
    let long = if id.contains('/') { id.to_string() } else { format!("{OFFICIAL}/{}", if id.contains([':', '@']) { id.into() } else { format!("{id}:1") }) };
    let (host, rest) = long.split_once('/').unwrap_or_default();
    let (path, tag) = match rest.split_once('@') {
        Some((p, d)) => (p.split(':').next().unwrap_or(p), d),
        None => rest.split_once(':').unwrap_or((rest, "latest")),
    };
    let plain = |s: &str, more: &str| !s.is_empty() && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c));
    if plain(host, ".-:") && plain(path, "._-/") && plain(tag, "._-:") {
        Ok(From::Registry(host.to_lowercase(), path.to_lowercase(), tag.into()))
    } else {
        Err("?".into())
    }
}

/// The name without the version, to compare.
fn bare(id: &str) -> String {
    let id = id.split('@').next().unwrap_or(id);
    let (head, last) = id.rsplit_once('/').map_or(("", id), |(h, l)| (h, l));
    let last = last.split(':').next().unwrap_or(last);
    if head.is_empty() { format!("{OFFICIAL}/{last}") } else { format!("{head}/{last}") }.to_lowercase()
}

/// Encrypted, or in this same computer.
fn safe(url: &str) -> bool {
    url.starts_with("https://") || url.strip_prefix("http://").is_some_and(|r| is_here(r.split('/').next().unwrap_or(r)))
}

fn is_here(host: &str) -> bool {
    ["localhost", "127.0.0.1"].contains(&host.split(':').next().unwrap_or(host))
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(120)).user_agent("open-rustide").build()
}

fn body(r: ureq::Response) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    r.into_reader().take(MAX + 1).read_to_end(&mut v).map_err(|e| e.to_string())?;
    if v.len() as u64 > MAX {
        return Err("> 100 MB".into());
    }
    Ok(v)
}

/// A download from a registry, with the pass it gives to anyone who asks.
struct Registry {
    agent: ureq::Agent,
    base: String,
    pass: Option<String>,
}

impl Registry {
    fn get(&mut self, path: &str) -> Result<Vec<u8>, String> {
        for _ in 0..2 {
            let mut r = self.agent.get(&format!("{}/{path}", self.base)).set("Accept", "application/vnd.oci.image.manifest.v1+json");
            if let Some(p) = &self.pass {
                r = r.set("Authorization", &format!("Bearer {p}"));
            }
            match r.call() {
                Ok(r) => return body(r),
                Err(ureq::Error::Status(401, r)) if self.pass.is_none() => {
                    let ask = r.header("WWW-Authenticate").and_then(pass_address).ok_or("401")?;
                    let v: Value = serde_json::from_slice(&body(self.agent.get(&ask).call().map_err(|e| e.to_string())?)?).map_err(|e| e.to_string())?;
                    self.pass = Some(v["token"].as_str().or(v["access_token"].as_str()).ok_or("401")?.to_string());
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("401".into())
    }
}

/// `Bearer realm="…",service="…",scope="…"` as the address that gives the pass.
fn pass_address(header: &str) -> Option<String> {
    let field = |k: &str| header.split_once(&format!("{k}=\""))?.1.split('"').next();
    let realm = field("realm").filter(|r| header.starts_with("Bearer") && safe(r))?;
    let more: Vec<String> = ["service", "scope"].iter().filter_map(|k| Some(format!("{k}={}", field(k)?.replace('&', "%26").replace(' ', "%20")))).collect();
    Some(format!("{realm}?{}", more.join("&")))
}

fn check(bytes: &[u8], digest: &str) -> Result<(), String> {
    let has: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    if digest.strip_prefix("sha256:") == Some(has.as_str()) {
        Ok(())
    } else {
        Err(format!("SHA-256: {digest} != {has}"))
    }
}

/// Puts the files of one in `to`.
fn bring(from: &From, to: &Path) -> Result<(), String> {
    let bytes = match from {
        From::Folder(f) => return copy(f, to, &mut 0),
        From::Address(u) => body(agent().get(u).call().map_err(|e| e.to_string())?)?,
        From::Registry(host, path, tag) => {
            let scheme = if is_here(host) { "http" } else { "https" };
            let mut r = Registry { agent: agent(), base: format!("{scheme}://{host}/v2/{path}"), pass: None };
            let list = r.get(&format!("manifests/{tag}"))?;
            if tag.starts_with("sha256:") {
                check(&list, tag)?;
            }
            let v: Value = serde_json::from_slice(&list).map_err(|e| e.to_string())?;
            let layers = v["layers"].as_array().ok_or("layers?")?;
            let ours = |l: &&Value| l["mediaType"].as_str().is_some_and(|m| m.starts_with("application/vnd.devcontainers.layer"));
            let digest = layers.iter().find(ours).and_then(|l| l["digest"].as_str()).ok_or("layers?")?;
            let bytes = r.get(&format!("blobs/{digest}"))?;
            check(&bytes, digest)?;
            bytes
        }
    };
    open(&bytes, to)
}

/// Opens a `.tar`, compressed or not. Only files and folders, and only inside `to`.
fn open(bytes: &[u8], to: &Path) -> Result<(), String> {
    let r: Box<dyn Read + '_> = if bytes.starts_with(&[0x1f, 0x8b]) { Box::new(flate2::read::GzDecoder::new(bytes)) } else { Box::new(bytes) };
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(r.take(4 * MAX));
    tar.set_preserve_permissions(false);
    for (k, e) in tar.entries().map_err(|e| e.to_string())?.enumerate() {
        let mut e = e.map_err(|e| e.to_string())?;
        if k >= MAX_FILES {
            return Err(format!("> {MAX_FILES}"));
        }
        if matches!(e.header().entry_type(), tar::EntryType::Regular | tar::EntryType::Directory) {
            e.unpack_in(to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn copy(from: &Path, to: &Path, count: &mut usize) -> Result<(), String> {
    let said = |e: std::io::Error| format!("{}: {e}", from.display());
    std::fs::create_dir_all(to).map_err(said)?;
    for e in std::fs::read_dir(from).map_err(said)? {
        let e = e.map_err(said)?;
        let (kind, to) = (e.file_type().map_err(said)?, to.join(e.file_name()));
        *count += 1;
        if *count > MAX_FILES {
            return Err(format!("> {MAX_FILES}"));
        }
        if kind.is_dir() {
            copy(&e.path(), &to, count)?;
        } else if kind.is_file() {
            let mut bytes = std::fs::read(e.path()).map_err(said)?;
            // Git on Windows may have changed the ends of the lines, and a script does not run so.
            if to.extension().is_some_and(|x| x == "sh") {
                bytes = String::from_utf8_lossy(&bytes).replace("\r\n", "\n").into_bytes();
            }
            std::fs::write(&to, bytes).map_err(said)?;
        }
    }
    Ok(())
}

/// The files of the ones in the project, so that changing them counts as changing the
/// configuration.
pub fn own_files(list: &[Feature], dir: &Path) -> Vec<u8> {
    fn walk(d: &Path, out: &mut Vec<u8>, left: &mut usize) {
        let mut all: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect();
        all.sort();
        for p in all {
            if *left == 0 {
                return;
            }
            *left -= 1;
            if p.is_dir() {
                walk(&p, out, left);
            } else if p.metadata().is_ok_and(|m| m.len() < 1024 * 1024) {
                out.extend(p.file_name().unwrap_or_default().to_string_lossy().bytes());
                out.extend(std::fs::read(&p).unwrap_or_default());
            }
        }
    }
    let mut out = Vec::new();
    for f in list {
        if let Ok(From::Folder(d)) = source(&f.id, dir) {
            walk(&d, &mut out, &mut 500);
        }
    }
    out
}

/// The name of an option as the script receives it.
fn variable(option: &str) -> String {
    let s: String = option.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_uppercase() } else { '_' }).collect();
    let rest = s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
    if rest.len() == s.len() {
        s
    } else {
        format!("_{rest}")
    }
}

/// One that is already here.
#[derive(Debug)]
struct Ready {
    id: String,
    /// The folder with its files, by number.
    at: usize,
    options: Vec<(String, String)>,
    about: Value,
    needs: Vec<usize>,
}

/// What they change in how the container runs. It is kept in the image, as a label.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    pub args: Vec<String>,
    /// Those of them that let the container see or do more on this computer.
    pub reach: Vec<String>,
    pub entrypoints: Vec<String>,
    pub create: Vec<Cmd>,
    pub start: Vec<Cmd>,
    /// The same as `args`, as Compose writes it.
    pub service: Map<String, Value>,
}

impl Extra {
    pub fn label(&self) -> String {
        let cmds = |l: &[Cmd]| l.iter().map(Cmd::json).collect::<Vec<_>>();
        json!({ "args": self.args, "reach": self.reach, "entrypoints": self.entrypoints, "service": self.service,
            "create": cmds(&self.create), "start": cmds(&self.start) })
        .to_string()
    }

    pub fn read(label: &str) -> Option<Extra> {
        let v: Value = serde_json::from_str(label).ok()?;
        let cmds = |k: &str| v[k].as_array().into_iter().flatten().flat_map(commands).collect();
        Some(Extra {
            args: texts(&v["args"]),
            reach: texts(&v["reach"]),
            entrypoints: texts(&v["entrypoints"]),
            create: cmds("create"),
            start: cmds("start"),
            service: v["service"].as_object()?.clone(),
        })
    }
}

/// The features of a configuration, brought to `dir` in the order they go in.
#[derive(Debug)]
pub struct Set {
    dir: PathBuf,
    list: Vec<Ready>,
    pub extra: Extra,
}

/// What `prepare` needs of the configuration.
pub struct Ask<'a> {
    pub list: &'a [Feature],
    pub order: &'a [String],
    /// The folder of the configuration, the one of the project and the one there.
    pub config: &'a Path,
    pub here: &'a str,
    pub there: &'a str,
    pub id: &'a str,
}

/// Brings all of them, and the ones they need. The error has the name of the one that failed.
pub fn prepare(ask: &Ask, dir: &Path, say: &dyn Fn(&str), stop: &dyn Fn() -> bool) -> Result<Set, (String, String)> {
    let locked = lock(ask.config);
    let mut list: Vec<Ready> = Vec::new();
    // Who asked for it waits for it.
    let mut queue: std::collections::VecDeque<(Feature, Option<usize>)> = ask.list.iter().map(|f| (f.clone(), None)).collect();
    while let Some((f, by)) = queue.pop_front() {
        if stop() {
            return Err(Default::default());
        }
        let fail = |e: String| (f.id.clone(), e);
        let options = given(&f.options);
        let same = |r: &Ready| bare(&r.id) == bare(&f.id) && given(&r.about["_given"]) == options;
        let k = match list.iter().position(same) {
            Some(k) => k,
            None => {
                let k = list.len();
                if k >= 50 {
                    return Err(fail("> 50".into()));
                }
                say(&format!("feature {}", f.id));
                let to = dir.join(k.to_string());
                bring(&source(locked.get(&f.id).and_then(|l| l["resolved"].as_str()).unwrap_or(&f.id), ask.config).map_err(fail)?, &to).map_err(fail)?;
                let text = std::fs::read_to_string(to.join("devcontainer-feature.json")).map_err(|e| fail(format!("devcontainer-feature.json: {e}")))?;
                let mut about = rustide_config::jsonc::parse(&text).ok().filter(Value::is_object).ok_or_else(|| fail("devcontainer-feature.json?".into()))?;
                if !to.join("install.sh").is_file() {
                    return Err(fail("install.sh?".into()));
                }
                for f in wanted(&about["dependsOn"]) {
                    queue.push_back((f, Some(k)));
                }
                about["_given"] = f.options.clone();
                let mut all: Vec<(String, String)> =
                    about["options"].as_object().into_iter().flatten().map(|(n, o)| (n.clone(), plain(&o["default"]))).collect();
                for (n, v) in options {
                    all.retain(|(a, _)| *a != n);
                    all.push((n, v));
                }
                list.push(Ready { id: f.id.clone(), at: k, options: all, about, needs: Vec::new() });
                k
            }
        };
        if let Some(by) = by {
            list[by].needs.push(k);
        }
    }
    let list = sort(list, ask.order).ok_or_else(|| ("features".to_string(), "dependsOn: A → B → A".to_string()))?;
    let extra = extra(&list, &|s| expand(s, ask.here, ask.there, ask.id));
    Ok(Set { dir: dir.into(), list, extra })
}

/// `devcontainer-lock.json`: the exact ones a project settled on.
fn lock(config: &Path) -> Map<String, Value> {
    let text = ["devcontainer-lock.json", ".devcontainer-lock.json"].iter().find_map(|f| std::fs::read_to_string(config.join(f)).ok());
    text.and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["features"].as_object().cloned()).unwrap_or_default()
}

fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// The options as written: a text alone is the version.
fn given(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), plain(v))).collect(),
        Value::String(s) => vec![("version".into(), s.clone())],
        _ => Vec::new(),
    }
}

/// The order they go in: after what each one needs, after what it prefers to come after, and
/// first the ones the configuration put first. `None` when they wait for each other.
fn sort(list: Vec<Ready>, order: &[String]) -> Option<Vec<Ready>> {
    let names: Vec<String> = list.iter().map(|r| bare(&r.id)).collect();
    let first = |k: usize| order.iter().position(|o| bare(o) == names[k]).map_or(0, |p| order.len() - p);
    let mut wait: Vec<Vec<usize>> = Vec::new();
    for (k, r) in list.iter().enumerate() {
        let after: Vec<String> = texts(&r.about["installsAfter"]).iter().map(|a| bare(a)).collect();
        let soft = (0..list.len()).filter(|o| *o != k && after.contains(&names[*o]));
        wait.push(r.needs.iter().copied().chain(soft).collect());
    }
    let mut done: Vec<usize> = Vec::new();
    while done.len() < list.len() {
        let ready = |hard: bool| -> Vec<usize> {
            let waits = |k: usize| if hard { &list[k].needs } else { &wait[k] };
            (0..list.len()).filter(|k| !done.contains(k) && waits(*k).iter().all(|w| done.contains(w))).collect()
        };
        let mut now = ready(false);
        if now.is_empty() {
            // A preference does not stop it; a need does.
            now = ready(true);
            now.truncate(1);
        }
        let top = now.iter().map(|k| first(*k)).max()?;
        done.extend(now.into_iter().filter(|k| first(*k) == top));
    }
    let mut list: Vec<Option<Ready>> = list.into_iter().map(Some).collect();
    done.into_iter().map(|k| list[k].take()).collect()
}

fn extra(list: &[Ready], change: &dyn Fn(&str) -> String) -> Extra {
    let mut e = Extra::default();
    let mut push = |key: &str, v: Value| {
        let at = e.service.entry(key).or_insert_with(|| json!([]));
        if let Some(a) = at.as_array_mut().filter(|a| !a.contains(&v)) {
            a.push(v);
        }
    };
    let mut args: Vec<String> = Vec::new();
    let mut reach: Vec<String> = Vec::new();
    for r in list {
        let v = &r.about;
        for (key, flag, compose) in [("capAdd", "--cap-add", "cap_add"), ("securityOpt", "--security-opt", "security_opt")] {
            for x in texts(&v[key]) {
                reach.push(format!("{flag} {x}"));
                push(compose, json!(x));
                args.extend([flag.into(), x]);
            }
        }
        for m in v["mounts"].as_array().into_iter().flatten().filter_map(mount).map(|m| change(&m)) {
            let field = |names: &[&str]| m.split(',').find_map(|f| f.split_once('=').filter(|(k, _)| names.contains(k)).map(|x| x.1.to_string()));
            // Without a kind it is a volume of Docker, as in `docker run`.
            let kind = field(&["type"]).unwrap_or_else(|| "volume".into());
            if kind == "bind" {
                reach.push(m.clone());
            }
            let mut vol = json!({ "type": kind, "target": field(&["target", "dst", "destination"]) });
            if let Some(s) = field(&["source", "src"]) {
                vol["source"] = json!(s);
            }
            push("volumes", vol);
            args.extend(["--mount".into(), m]);
        }
    }
    for (key, flag) in [("privileged", "--privileged"), ("init", "--init")] {
        if list.iter().any(|r| r.about[key] == true) {
            args.push(flag.into());
            e.service.insert(key.into(), true.into());
            if key == "privileged" {
                reach.push(flag.into());
            }
        }
    }
    reach.sort();
    reach.dedup();
    (e.args, e.reach) = (args, reach);
    let all = |keys: &[&str]| list.iter().flat_map(|r| keys.iter().flat_map(|k| commands(&r.about[*k])).collect::<Vec<_>>()).collect::<Vec<_>>();
    let all = |keys: &[&str]| {
        all(keys).into_iter().map(|c| match c {
            Cmd::Line(l) => Cmd::Line(change(&l)),
            Cmd::Words(w) => Cmd::Words(w.iter().map(|w| change(w)).collect()),
        })
    };
    e.create = all(&["onCreateCommand", "updateContentCommand", "postCreateCommand"]).collect();
    e.start = all(&["postStartCommand", "postAttachCommand"]).collect();
    e.entrypoints = list.iter().filter_map(|r| r.about["entrypoint"].as_str()).filter(|s| !s.is_empty()).map(change).collect();
    e
}

/// A text between quotes in a Dockerfile, where `$NAME` still counts.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace(['\n', '\r'], " "))
}

impl Set {
    /// Writes what `docker build` needs, over the image `base`. `user` is the one of that image, and
    /// `person` the one who works in the container.
    pub fn write(&self, base: &str, user: &str, person: &str) -> std::io::Result<PathBuf> {
        const AT: &str = "/tmp/.rustide-features";
        let name = |u: &str| u.split(':').next().filter(|u| !u.is_empty()).unwrap_or("root").to_string();
        let mut d = format!("FROM {base}\nUSER root\n");
        for r in &self.list {
            for (k, v) in r.about["containerEnv"].as_object().into_iter().flatten() {
                if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.is_empty() {
                    d += &format!("ENV {k}={}\n", quoted(&plain(v)));
                }
            }
            let mut s = String::from("set -e\ncd \"$(dirname \"$0\")\"\n");
            for (k, v) in &r.options {
                s += &format!("export {}={}\n", variable(k), quote(v));
            }
            s += &format!("export _REMOTE_USER={} _CONTAINER_USER={}\n", quote(&name(person)), quote(&name(user)));
            s += "home() {\n  h=$(grep -E \"^$1:|^[^:]*:[^:]*:$1:\" /etc/passwd | head -n 1 | cut -d: -f6)\n  if [ -n \"$h\" ]; then echo \"$h\"; elif [ \"$1\" = root ]; then echo /root; else echo \"/home/$1\"; fi\n}\n";
            s += "export _REMOTE_USER_HOME=\"$(home \"$_REMOTE_USER\")\" _CONTAINER_USER_HOME=\"$(home \"$_CONTAINER_USER\")\"\n";
            s += "chmod -R 0755 .\n./install.sh\n";
            std::fs::write(self.dir.join(r.at.to_string()).join(".rustide-run.sh"), s)?;
            d += &format!("COPY {0}/ {AT}/{0}/\nRUN sh {AT}/{0}/.rustide-run.sh && rm -rf {AT}/{0}\n", r.at);
        }
        d += &format!("USER {}\n", if user.is_empty() { "root" } else { user });
        let f = self.dir.join("Dockerfile");
        std::fs::write(&f, d)?;
        Ok(f)
    }
}

/// Well-known ones, all official, for the person to add from a list.
pub const KNOWN: &[(&str, &str)] = &[
    ("Node.js", "ghcr.io/devcontainers/features/node:1"),
    ("Python", "ghcr.io/devcontainers/features/python:1"),
    ("Rust", "ghcr.io/devcontainers/features/rust:1"),
    ("Go", "ghcr.io/devcontainers/features/go:1"),
    ("Java", "ghcr.io/devcontainers/features/java:1"),
    (".NET", "ghcr.io/devcontainers/features/dotnet:2"),
    ("PHP", "ghcr.io/devcontainers/features/php:1"),
    ("Ruby", "ghcr.io/devcontainers/features/ruby:1"),
    ("Git", "ghcr.io/devcontainers/features/git:1"),
    ("GitHub CLI", "ghcr.io/devcontainers/features/github-cli:1"),
    ("Zsh, curl, sudo", "ghcr.io/devcontainers/features/common-utils:2"),
    ("Docker", "ghcr.io/devcontainers/features/docker-in-docker:2"),
    ("AWS CLI", "ghcr.io/devcontainers/features/aws-cli:1"),
    ("Azure CLI", "ghcr.io/devcontainers/features/azure-cli:1"),
    ("Terraform", "ghcr.io/devcontainers/features/terraform:1"),
    ("Kubernetes, Helm", "ghcr.io/devcontainers/features/kubectl-helm-minikube:1"),
];

/// Adds one to a configuration, and keeps the rest of the text as it is.
pub fn add(text: &str, id: &str) -> Option<String> {
    let v = rustide_config::jsonc::parse(text).ok()?;
    let mut all = v["features"].as_object().cloned().unwrap_or_default();
    if !all.keys().any(|k| bare(k) == bare(id)) {
        all.insert(id.into(), json!({}));
    }
    rustide_config::jsonc::set_key(text, "features", Some(&Value::Object(all)))
}

#[cfg(test)]
#[path = "features_tests.rs"]
mod tests;
