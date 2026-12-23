//! What a `devcontainer.json` asks for (<https://containers.dev/implementors/json_reference>),
//! with its variables already changed by their values.

use crate::features::{self, Feature};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Image(String),
    Build { file: PathBuf, context: PathBuf, args: Vec<(String, String)>, target: Option<String> },
    Compose { files: Vec<PathBuf>, service: String, services: Vec<String> },
}

/// A command of the configuration: a line for the shell, or a program and its arguments.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Line(String),
    Words(Vec<String>),
}

impl Cmd {
    pub fn text(&self) -> String {
        match self {
            Cmd::Line(l) => l.clone(),
            Cmd::Words(w) => w.join(" "),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Cmd::Line(l) => l.clone().into(),
            Cmd::Words(w) => w.clone().into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The name in the configuration, or the one of the folder.
    pub title: String,
    pub folder: PathBuf,
    pub file: PathBuf,
    /// Changes when the container has to be made again.
    pub hash: String,
    pub source: Source,
    /// Where the folder is, there.
    pub workspace: String,
    /// What goes to `docker run`, besides what is always there.
    pub args: Vec<String>,
    /// Those of them that let the container see or do more on this computer.
    pub reach: Vec<String>,
    pub own_command: bool,
    pub user: Option<String>,
    pub env: Vec<(String, String)>,
    /// Once, when it is made; and each time it starts.
    pub create: Vec<Cmd>,
    pub start: Vec<Cmd>,
    pub stop: bool,
    /// Tools to install in it, and which go first.
    pub features: Vec<Feature>,
    pub order: Vec<String>,
    /// The access that they ask for and the person already agreed to.
    pub allowed: Vec<String>,
    /// What is asked for and not done here.
    pub ignored: Vec<String>,
}

/// The configuration of a folder, if it has one.
pub fn find(folder: &Path) -> Option<PathBuf> {
    let dir = folder.join(".devcontainer");
    if let Some(f) = [dir.join("devcontainer.json"), folder.join(".devcontainer.json")].into_iter().find(|f| f.is_file()) {
        return Some(f);
    }
    let mut more: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path().join("devcontainer.json")).filter(|f| f.is_file()).collect();
    more.sort();
    more.into_iter().next()
}

/// FNV-1a: the same in every version of the editor.
pub fn hash(parts: &[&[u8]]) -> String {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in parts.iter().flat_map(|p| p.iter().chain(&[0])) {
        h = (h ^ *b as u64).wrapping_mul(0x100_0000_01b3);
    }
    format!("{h:016x}")
}

fn base(p: &str) -> &str {
    p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p)
}

/// Changes the variables of a text. `there` is empty while the place in the container is not known.
pub(crate) fn expand(s: &str, folder: &str, there: &str, id: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        let Some(end) = rest[i..].find('}') else { break };
        out.push_str(&rest[..i]);
        let whole = &rest[i..=i + end];
        let name = &whole[2..whole.len() - 1];
        match name {
            "localWorkspaceFolder" => out.push_str(folder),
            "localWorkspaceFolderBasename" => out.push_str(base(folder)),
            "containerWorkspaceFolder" => out.push_str(there),
            "containerWorkspaceFolderBasename" => out.push_str(base(there)),
            "devcontainerId" => out.push_str(id),
            _ => match name.strip_prefix("localEnv:").or(name.strip_prefix("env:")) {
                Some(v) => {
                    let (v, or) = v.split_once(':').unwrap_or((v, ""));
                    out.push_str(&std::env::var(v).unwrap_or_else(|_| or.to_string()));
                }
                // Known only when it runs.
                None => out.push_str(whole),
            },
        }
        rest = &rest[i + end + 1..];
    }
    out + rest
}

fn walk(v: &mut Value, f: &impl Fn(&str) -> String) {
    match v {
        Value::String(s) => *s = f(s),
        Value::Array(a) => a.iter_mut().for_each(|x| walk(x, f)),
        Value::Object(m) => m.values_mut().for_each(|x| walk(x, f)),
        _ => {}
    }
}

/// A text, a number or a list of them, as texts.
pub(crate) fn texts(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().flat_map(texts).collect(),
        Value::String(s) => vec![s.clone()],
        Value::Number(n) => vec![n.to_string()],
        _ => Vec::new(),
    }
}

fn pairs(v: &Value) -> Vec<(String, String)> {
    v.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), texts(v).into_iter().next()?))).collect()
}

pub(crate) fn commands(v: &Value) -> Vec<Cmd> {
    match v {
        Value::String(s) if !s.trim().is_empty() => vec![Cmd::Line(s.clone())],
        Value::Array(a) if !a.is_empty() => vec![Cmd::Words(texts(v))],
        // Each with a name; one after the other here.
        Value::Object(m) => m.values().flat_map(commands).collect(),
        _ => Vec::new(),
    }
}

/// One field of `--mount`, which is read as a line of CSV.
fn field(k: &str, v: &str) -> String {
    let f = format!("{k}={v}");
    if f.contains([',', '"']) {
        format!("\"{}\"", f.replace('"', "\"\""))
    } else {
        f
    }
}

pub(crate) fn mount(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(m) => Some(
            m.iter()
                .filter_map(|(k, v)| match v {
                    Value::Bool(true) => Some(k.clone()),
                    Value::Bool(false) => None,
                    v => Some(field(k, &texts(v).into_iter().next()?)),
                })
                .collect::<Vec<_>>()
                .join(","),
        ),
        _ => None,
    }
}

/// Whether a mount brings a folder of this computer, and not a volume of Docker.
fn is_bind(m: &str) -> bool {
    m.split(',').any(|f| f.trim_matches('"') == "type=bind")
}

/// Reads the configuration of a folder.
pub fn read(folder: &Path, file: &Path) -> Result<Plan, String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    plan(folder, file, &text)
}

pub fn plan(folder: &Path, file: &Path, text: &str) -> Result<Plan, String> {
    let mut v = rustide_config::jsonc::parse(text)?;
    if !v.is_object() {
        return Err("{ }?".into());
    }
    let dir = file.parent().unwrap_or(folder);
    let here = folder.to_string_lossy().into_owned();
    let id = folder_id(folder);
    let there = match v["workspaceFolder"].as_str() {
        Some(w) => expand(w, &here, "", &id),
        None => format!("/workspaces/{}", base(&here)),
    };
    let there = format!("/{}", there.trim_matches('/'));
    walk(&mut v, &|s| expand(s, &here, &there, &id));
    let text_of = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    let build = |k: &str| v["build"][k].as_str().map(String::from);

    let dockerfile = build("dockerfile").or_else(|| text_of("dockerFile"));
    let mut read_too: Vec<u8> = Vec::new();
    let source = if !v["dockerComposeFile"].is_null() {
        let files: Vec<PathBuf> = texts(&v["dockerComposeFile"]).iter().map(|f| dir.join(f)).collect();
        for f in &files {
            read_too.extend(std::fs::read(f).unwrap_or_default());
        }
        Source::Compose { files, service: text_of("service").ok_or("service?")?, services: texts(&v["runServices"]) }
    } else if let Some(f) = dockerfile {
        let file = dir.join(f);
        read_too = std::fs::read(&file).unwrap_or_default();
        let context = dir.join(build("context").or_else(|| text_of("context")).unwrap_or_else(|| ".".into()));
        Source::Build { file, context, args: pairs(&v["build"]["args"]), target: build("target") }
    } else {
        Source::Image(text_of("image").ok_or("image?")?)
    };
    let features = features::wanted(&v["features"]);
    read_too.extend(features::own_files(&features, dir));
    if !features.is_empty() {
        read_too.extend(std::fs::read(dir.join("devcontainer-lock.json")).unwrap_or_default());
    }
    let compose = matches!(source, Source::Compose { .. });

    let mut args: Vec<String> = Vec::new();
    let mut reach: Vec<String> = Vec::new();
    let own = match v["workspaceMount"].as_str() {
        // Empty: the image brings the files.
        Some(m) => Some(m.to_string()).filter(|m| !m.is_empty()),
        None => Some([field("type", "bind"), field("source", &here), field("target", &there)].join(",")),
    };
    args.extend(own.into_iter().flat_map(|m| ["--mount".to_string(), m]));
    for m in v["mounts"].as_array().into_iter().flatten().filter_map(mount) {
        if is_bind(&m) {
            reach.push(m.clone());
        }
        args.extend(["--mount".into(), m]);
    }
    for (k, x) in pairs(&v["containerEnv"]) {
        args.extend(["-e".into(), format!("{k}={x}")]);
    }
    // Only for this computer, not for the network.
    for p in texts(&v["forwardPorts"]).into_iter().chain(texts(&v["appPort"])) {
        args.extend(["-p".into(), if p.parse::<u16>().is_ok() { format!("127.0.0.1:{p}:{p}") } else { p }]);
    }
    for (key, flag) in [("capAdd", "--cap-add"), ("securityOpt", "--security-opt")] {
        for x in texts(&v[key]) {
            args.extend([flag.into(), x.clone()]);
            reach.push(format!("{flag} {x}"));
        }
    }
    for (key, flag) in [("privileged", "--privileged"), ("init", "--init")] {
        if v[key] == true {
            args.push(flag.into());
            if key == "privileged" {
                reach.push(flag.into());
            }
        }
    }
    if let Some(u) = text_of("containerUser") {
        args.extend(["-u".into(), u]);
    }
    let run = texts(&v["runArgs"]);
    if !run.is_empty() {
        reach.push(run.join(" "));
        args.extend(run);
    }

    let all = |keys: &[&str]| keys.iter().flat_map(|k| commands(&v[*k])).collect::<Vec<_>>();
    let mut ignored: Vec<String> = ["initializeCommand"]
        .into_iter()
        .filter(|k| match &v[*k] {
            Value::Null => false,
            Value::Object(m) => !m.is_empty(),
            _ => true,
        })
        .map(String::from)
        .collect();
    if compose {
        // These belong to the file of Compose.
        ignored.extend(
            ["mounts", "containerEnv", "forwardPorts", "appPort", "capAdd", "securityOpt", "privileged", "runArgs"]
                .into_iter()
                .filter(|k| !v[*k].is_null())
                .map(String::from),
        );
        (args, reach) = Default::default();
    }
    Ok(Plan {
        title: text_of("name").unwrap_or_else(|| base(&here).to_string()),
        folder: folder.into(),
        file: file.into(),
        hash: hash(&[text.as_bytes(), &read_too]),
        source,
        workspace: there,
        args,
        reach,
        own_command: v["overrideCommand"].as_bool().map_or(compose, |o| !o),
        user: text_of("remoteUser").or_else(|| text_of("containerUser")),
        env: pairs(&v["remoteEnv"]),
        create: all(&["onCreateCommand", "updateContentCommand", "postCreateCommand"]),
        start: all(&["postStartCommand", "postAttachCommand"]),
        stop: v["shutdownAction"] != "none",
        features,
        order: texts(&v["overrideFeatureInstallOrder"]),
        allowed: Vec::new(),
        ignored,
    })
}

/// Which folder a container is for.
pub fn folder_id(folder: &Path) -> String {
    let f = folder.to_string_lossy();
    hash(&[if cfg!(windows) { f.replace('/', "\\").to_lowercase() } else { f.into_owned() }.as_bytes()])
}

/// The name of the container of a folder, one a person recognizes in the list of Docker.
pub fn container_name(folder: &Path) -> String {
    let base: String = base(&folder.to_string_lossy()).chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let base = base.trim_matches('-');
    format!("rustide-{}{}{}", &base[..base.len().min(30)], if base.is_empty() { "" } else { "-" }, &folder_id(folder)[..8])
}

/// The user that an image made for this names in its label.
pub fn label_user(label: &str) -> Option<String> {
    let v: Value = serde_json::from_str(label).ok()?;
    let list = match v {
        Value::Array(a) => a,
        v => vec![v],
    };
    let last = |k: &str| list.iter().rev().find_map(|x| x[k].as_str().map(String::from));
    last("remoteUser").or_else(|| last("containerUser"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(text: &str) -> Plan {
        plan(Path::new("/ana/loja nova"), Path::new("/ana/loja nova/.devcontainer/devcontainer.json"), text).unwrap()
    }

    #[test]
    fn an_image_and_what_it_may_do() {
        let p = p(r#"{
            // comentário
            "name": "Loja", "image": "python:3.13",
            "mounts": ["source=pacotes,target=/p,type=volume", {"type": "bind", "source": "${localWorkspaceFolder}/a,b", "target": "/dados"}],
            "containerEnv": {"A": "1"}, "remoteEnv": {"PATH": "${containerEnv:PATH}:/x", "D": "${localEnv:RUSTIDE_NAO_EXISTE:padrão}"},
            "forwardPorts": [8000, "db:5432"], "privileged": true, "remoteUser": "ana",
            "onCreateCommand": "echo ${containerWorkspaceFolderBasename}", "postCreateCommand": {"a": ["pip", "install", "x"], "b": "true"},
            "features": {"ghcr.io/x/y:1": {}}, "initializeCommand": "del x",
        }"#);
        assert_eq!(p.source, Source::Image("python:3.13".into()));
        assert_eq!(p.workspace, "/workspaces/loja nova");
        assert_eq!(p.args[..2], ["--mount", "type=bind,source=/ana/loja nova,target=/workspaces/loja nova"].map(String::from));
        assert!(p.args.contains(&"127.0.0.1:8000:8000".to_string()) && p.args.contains(&"A=1".to_string()));
        assert_eq!(p.reach, ["type=bind,\"source=/ana/loja nova/a,b\",target=/dados", "--privileged"].map(String::from));
        assert_eq!(p.env, [("PATH", "${containerEnv:PATH}:/x"), ("D", "padrão")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert_eq!(p.create.iter().map(Cmd::text).collect::<Vec<_>>(), ["echo loja nova", "pip install x", "true"]);
        assert_eq!(p.ignored, ["initializeCommand"]);
        assert_eq!((p.features.len(), p.features[0].id.as_str()), (1, "ghcr.io/x/y:1"));
        assert!(p.stop && !p.own_command);
    }

    #[test]
    fn a_dockerfile_and_compose() {
        let b = p(
            r#"{"build": {"dockerfile": "Dockerfile", "context": "..", "args": {"V": 3}, "target": "dev"}, "workspaceFolder": "/app/", "overrideCommand": false}"#,
        );
        let Source::Build { file, context, args, target } = b.source else { panic!() };
        assert!(file.ends_with(".devcontainer/Dockerfile") && context.ends_with("..") && target.as_deref() == Some("dev"));
        assert_eq!((args, b.workspace.as_str(), b.own_command), (vec![("V".into(), "3".into())], "/app", true));

        let c = p(r#"{"dockerComposeFile": "../compose.yml", "service": "app", "workspaceFolder": "/app", "forwardPorts": [80], "shutdownAction": "none"}"#);
        assert!(matches!(&c.source, Source::Compose { service, .. } if service == "app"));
        assert!(c.args.is_empty() && c.own_command && !c.stop);
        assert_eq!(c.ignored, ["forwardPorts"]);
        assert!(plan(Path::new("/a"), Path::new("/a/x"), "{}").is_err() && plan(Path::new("/a"), Path::new("/a/x"), "{").is_err());
    }

    #[test]
    fn names() {
        let n = container_name(Path::new("/ana/Loja Ação"));
        assert!(n.starts_with("rustide-loja-a--o-") && rustide_rpc::container::valid(&n), "{n}");
        assert!(rustide_rpc::container::valid(&container_name(Path::new("/日本"))));
        assert_eq!(hash(&[b"a"]), hash(&[b"a"]));
        assert_ne!(hash(&[b"a", b"b"]), hash(&[b"ab"]));
        assert_eq!(label_user(r#"[{"id": "x"}, {"remoteUser": "vscode"}]"#).as_deref(), Some("vscode"));
    }
}
