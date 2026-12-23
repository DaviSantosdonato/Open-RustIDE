//! Containers for developing: finds or makes the one of a folder, starts it, runs the commands of
//! its configuration and stops it at the end. Only containers with the label of the editor are
//! ever changed. How programs run inside them is in `rustide_rpc::container`.
#![forbid(unsafe_code)]

pub mod features;
mod plan;

pub use plan::{container_name, find, folder_id, plan, read, Cmd, Plan, Source};

use features::Extra;
use rustide_rpc::container::{self, Access};
use rustide_rpc::{no_console_window, ssh};
use serde_json::Value;
use std::io::{self, BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

const FOLDER: &str = "rustide.folder";
const CONFIG: &str = "rustide.config";
/// What the features change in how it runs.
const EXTRA: &str = "rustide.features";
/// In the container: its commands of creation already ran.
const DONE: &str = "/tmp/.rustide-criado";
/// Keeps it alive, and ends at once when asked.
const WAIT: &str = "trap 'exit 0' TERM INT; while :; do sleep 86400 & wait $!; done";

#[derive(Debug)]
pub enum Error {
    /// Neither Docker nor Podman.
    Missing,
    /// It is installed and not running.
    Off,
    Stopped,
    /// The folder of the project is not where the configuration says.
    NoFolder(String),
    /// One of the features could not be brought: its name and why.
    Feature(String, String),
    /// The features ask for more access to this computer than the person agreed to.
    Reach(Vec<String>),
    Said(String),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        if e.kind() == io::ErrorKind::NotFound {
            Error::Missing
        } else {
            Error::Said(e.to_string())
        }
    }
}

fn docker(args: &[&str]) -> Result<Command, Error> {
    let mut c = Command::new(container::program().ok_or(Error::Missing)?);
    c.args(args).env("BUILDKIT_PROGRESS", "plain").env("DOCKER_CLI_HINTS", "false");
    no_console_window(&mut c);
    Ok(c)
}

/// What Docker said, as one of the troubles that have a way out.
fn trouble(text: &str) -> Error {
    let off = [
        "Cannot connect to the Docker daemon",
        "failed to connect to the docker API",
        "error during connect",
        "docker daemon is not running",
        "Cannot connect to Podman",
    ];
    if off.iter().any(|w| text.contains(w)) {
        return Error::Off;
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("Run 'docker")).collect();
    Error::Said(lines[lines.len().saturating_sub(4)..].join("\n"))
}

/// Runs `docker` to the end and gives what it printed.
fn ask(args: &[&str]) -> Result<String, Error> {
    let o = rustide_rpc::remote::feed(&mut docker(args)?, &[])?;
    if o.code == 0 {
        Ok(String::from_utf8_lossy(&o.out).trim().to_string())
    } else {
        Err(trouble(&String::from_utf8_lossy(&o.err)))
    }
}

/// Runs a command telling each line, until it ends or `stop`. An error has its last lines.
fn follow(mut c: Command, say: &dyn Fn(&str), stop: &AtomicBool) -> Result<(), Error> {
    let (pipe, write) = io::pipe()?;
    c.stdin(Stdio::null()).stdout(write.try_clone()?).stderr(write);
    let mut child = c.spawn()?;
    // It holds the writing end of the pipe.
    drop(c);
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        let (mut r, mut buf) = (BufReader::new(pipe), Vec::new());
        while matches!(r.read_until(b'\n', &mut buf), Ok(1..)) {
            // A bar that draws itself again is one line, the last one.
            let l = String::from_utf8_lossy(&buf);
            let l = l.trim_end_matches(['\n', '\r']).rsplit('\r').next().unwrap_or_default();
            if tx.send(l.to_string()).is_err() {
                break;
            }
            buf.clear();
        }
    });
    let mut last: Vec<String> = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Stopped);
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(l) if l.trim().is_empty() => {}
            Ok(l) => {
                say(&l);
                last.push(l);
                if last.len() > 30 {
                    last.remove(0);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if child.wait()?.success() {
        Ok(())
    } else {
        Err(trouble(&last.join("\n")))
    }
}

/// The containers running now: name and image.
pub fn running() -> Result<Vec<(String, String)>, Error> {
    let t = ask(&["ps", "--format", "{{.Names}}\t{{.Image}}"])?;
    let mut v: Vec<(String, String)> = t.lines().filter_map(|l| l.split_once('\t')).map(|(a, b)| (a.trim().into(), b.trim().into())).collect();
    v.retain(|(n, _)| container::valid(n));
    v.sort();
    Ok(v)
}

/// Docker Desktop can be started from here.
pub fn can_start() -> bool {
    (cfg!(windows) || cfg!(target_os = "macos")) && container::program().is_some_and(|p| p.file_stem().is_some_and(|n| n.eq_ignore_ascii_case("docker")))
}

/// Starts Docker Desktop and waits for it.
pub fn start_docker() -> Result<(), Error> {
    ask(&["desktop", "start", "--timeout", "180"])?;
    ask(&["info", "--format", "ok"]).map(|_| ())
}

/// The container of a folder, ready to be used.
#[derive(Clone, Debug)]
pub struct Up {
    pub name: String,
    pub workspace: String,
    /// It was not running before: who opened it is who stops it.
    pub started: bool,
    /// It was made with a configuration that changed since.
    pub outdated: bool,
    /// The commands of the configuration that failed, and how.
    pub failed: Vec<(String, String)>,
    /// What stops it.
    pub halt: Vec<String>,
}

fn state(name: &str) -> Option<String> {
    ask(&["inspect", "-f", "{{.State.Status}}", name]).ok()
}

fn compose(p: &Plan) -> Vec<String> {
    let Source::Compose { files, .. } = &p.source else { return Vec::new() };
    let mut a: Vec<String> = vec!["compose".into(), "-p".into(), container_name(&p.folder)];
    files.iter().for_each(|f| a.extend(["-f".into(), f.to_string_lossy().into_owned()]));
    a
}

fn with<'a>(a: &'a [String], more: &[&'a str]) -> Vec<&'a str> {
    a.iter().map(String::as_str).chain(more.iter().copied()).collect()
}

/// Whether the container of this folder is there already, running or not.
pub fn made(p: &Plan) -> bool {
    match &p.source {
        Source::Compose { service, .. } => ask(&with(&compose(p), &["ps", "-aq", service])).is_ok_and(|s| !s.is_empty()),
        _ => state(&container_name(&p.folder)).is_some(),
    }
}

/// What an image says of itself.
fn about(image: &str) -> Result<Value, Error> {
    let t = ask(&["image", "inspect", "-f", "{{json .Config}}", image])?;
    serde_json::from_str(&t).map_err(|e| Error::Said(e.to_string()))
}

/// The same, bringing it first when it is not here.
fn pulled(image: &str, say: &dyn Fn(&str), stop: &AtomicBool) -> Result<Value, Error> {
    about(image).or_else(|_| {
        follow(docker(&["pull", image])?, say, stop)?;
        about(image)
    })
}

fn tag(p: &Plan) -> String {
    format!("{}:{}-f", container_name(&p.folder), &p.hash[..8])
}

/// Only what the person agreed to.
fn agreed(p: &Plan, e: Extra) -> Result<Extra, Error> {
    if e.reach.iter().all(|r| p.allowed.contains(r)) {
        Ok(e)
    } else {
        Err(Error::Reach(e.reach))
    }
}

/// The image of the project with its features: makes it over the one that `base` gives, unless it
/// is here already. `base` also tells the user of the service, when there is one.
fn furnished(p: &Plan, say: &dyn Fn(&str), stop: &AtomicBool, base: &dyn Fn() -> Result<(String, Option<String>), Error>) -> Result<Extra, Error> {
    let tag = tag(p);
    if let Some(e) = about(&tag).ok().and_then(|v| Extra::read(v["Labels"][EXTRA].as_str()?)) {
        return agreed(p, e);
    }
    let dir = std::env::temp_dir().join(format!("open-rustide-{}-{}", container_name(&p.folder), std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let r = (|| {
        std::fs::create_dir_all(&dir)?;
        let here = p.folder.to_string_lossy();
        let id = folder_id(&p.folder);
        let ask = features::Ask { list: &p.features, order: &p.order, config: p.file.parent().unwrap_or(&p.folder), here: &here, there: &p.workspace, id: &id };
        let halted = || stop.load(Ordering::Relaxed);
        let set = features::prepare(&ask, &dir, say, &halted).map_err(|(id, why)| if halted() { Error::Stopped } else { Error::Feature(id, why) })?;
        let extra = agreed(p, set.extra.clone())?;
        let (image, service) = base()?;
        let v = pulled(&image, say, stop)?;
        let user = v["User"].as_str().unwrap_or_default().to_string();
        let person = p.user.clone().or_else(|| plan::label_user(v["Labels"]["devcontainer.metadata"].as_str()?)).or(service).unwrap_or_else(|| user.clone());
        let file = set.write(&image, &user, &person)?;
        let mut c = docker(&["build", "-t", &tag, "--label", &format!("{EXTRA}={}", extra.label()), "-f"])?;
        c.arg(file).arg(&dir);
        follow(c, say, stop)?;
        Ok(extra)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// The line of the shell that starts what the features left to start, and then the rest.
fn starting(extra: &Extra, then: &str) -> String {
    extra.entrypoints.iter().map(|e| format!("{e}\n")).collect::<String>() + then
}

/// What the image runs by itself.
fn own_line(v: &Value) -> Vec<String> {
    plan::texts(&v["Entrypoint"]).into_iter().chain(plan::texts(&v["Cmd"])).collect()
}

/// The file that changes the service of the folder for the one with the features.
fn compose_extra(p: &Plan, service: &str, say: &dyn Fn(&str), stop: &AtomicBool) -> Result<std::path::PathBuf, Error> {
    let base = compose(p);
    let all: Value = serde_json::from_str(&ask(&with(&base, &["config", "--format", "json"]))?).map_err(|e| Error::Said(e.to_string()))?;
    let own = &all["services"][service];
    if own.is_null() {
        return Err(Error::Said(format!("{service}?")));
    }
    let image = own["image"].as_str().map_or_else(|| format!("{}-{service}", container_name(&p.folder)), String::from);
    let extra = furnished(p, say, stop, &|| {
        if !own["build"].is_null() {
            follow(docker(&with(&base, &["build", service]))?, say, stop)?;
        }
        Ok((image.clone(), own["user"].as_str().map(String::from)))
    })?;
    let mut s = extra.service.clone();
    s.insert("image".into(), tag(p).into());
    s.insert("pull_policy".into(), "never".into());
    // Compose reads `$` as a variable; what came from its own file is already written its way.
    let own_way = |l: Vec<String>| l.into_iter().map(|t| t.replace('$', "$$")).collect::<Vec<_>>();
    if !extra.entrypoints.is_empty() {
        let v = about(&tag(p))?;
        let (first, line) = (plan::texts(&own["entrypoint"]), plan::texts(&own["command"]));
        let mut cmd = if first.is_empty() { own_way(plan::texts(&v["Entrypoint"])) } else { first.clone() };
        cmd.extend(if !line.is_empty() || !first.is_empty() { line } else { own_way(plan::texts(&v["Cmd"])) });
        let script = starting(&extra, if cmd.is_empty() { WAIT } else { "exec \"$@\"" });
        s.insert("entrypoint".into(), own_way(vec!["/bin/sh".into(), "-c".into(), script, "-".into()]).into());
        s.insert("command".into(), cmd.into());
    }
    let text = |v: &mut Value| {
        if let Value::Array(a) = v {
            for x in a.iter_mut().filter_map(|x| x.as_object_mut()).flat_map(|m| m.values_mut()) {
                if let Value::String(t) = x {
                    *t = t.replace('$', "$$");
                }
            }
        }
    };
    s.get_mut("volumes").map(text);
    // Volumes with a name have to be told at the top too.
    let named =
        extra.service.get("volumes").and_then(|v| v.as_array()).into_iter().flatten().filter(|v| v["type"] == "volume").filter_map(|v| v["source"].as_str());
    let volumes: serde_json::Map<String, Value> = named.map(|n| (n.to_string(), serde_json::json!({ "name": n }))).collect();
    let mut out = serde_json::json!({ "services": { service: s } });
    if !volumes.is_empty() {
        out["volumes"] = volumes.into();
    }
    let file = std::env::temp_dir().join(format!("open-rustide-{}.json", container_name(&p.folder)));
    std::fs::write(&file, out.to_string())?;
    Ok(file)
}

fn create(p: &Plan, name: &str, say: &dyn Fn(&str), stop: &AtomicBool) -> Result<(), Error> {
    let image = match &p.source {
        Source::Image(i) => i.clone(),
        Source::Build { file, context, args, target } => {
            let tag = format!("{name}:{}", &p.hash[..8]);
            let mut c = docker(&["build", "-t", &tag, "-f"])?;
            c.arg(file);
            for (k, v) in args {
                c.args(["--build-arg", &format!("{k}={v}")]);
            }
            if let Some(t) = target {
                c.args(["--target", t]);
            }
            c.arg(context);
            follow(c, say, stop)?;
            tag
        }
        Source::Compose { .. } => return Ok(()),
    };
    let (image, extra) = if p.features.is_empty() {
        (image, Extra::default())
    } else {
        let extra = furnished(p, say, stop, &|| Ok((image.clone(), None)))?;
        (tag(p), extra)
    };
    let folder = format!("{FOLDER}={}", folder_id(&p.folder));
    let config = format!("{CONFIG}={}", p.hash);
    let mut c = docker(&["run", "-d", "--name", name, "--label", &folder, "--label", &config])?;
    c.args(&p.args).args(&extra.args);
    if !p.own_command {
        c.args(["--entrypoint", "/bin/sh", &image, "-c", &starting(&extra, WAIT)]);
    } else if extra.entrypoints.is_empty() {
        c.arg(&image);
    } else {
        c.args(["--entrypoint", "/bin/sh", &image, "-c", &starting(&extra, "exec \"$@\""), "-"]).args(own_line(&about(&image)?));
    }
    follow(c, say, stop).inspect_err(|_| {
        // Half made, it would fail in the same way next time. The name is only ours.
        let _ = remove_named(name);
    })
}

/// Deletes a container, if it is one of ours.
fn remove_named(name: &str) -> Result<(), Error> {
    if ask(&["inspect", "-f", &format!("{{{{index .Config.Labels \"{FOLDER}\"}}}}"), name])?.is_empty() {
        return Err(Error::Said(format!("{name}?")));
    }
    ask(&["rm", "-f", name])?;
    remove_images(name);
    Ok(())
}

/// The images built only for the container of a folder, which have its name. Those of others stay.
fn remove_images(name: &str) {
    for tag in ask(&["images", "--format", "{{.Tag}}", name]).unwrap_or_default().lines().filter(|t| *t != "<none>") {
        let _ = ask(&["rmi", &format!("{name}:{tag}")]);
    }
}

/// Deletes the container of the folder, so that the next [`up`] makes another. The folder and the
/// volumes stay.
pub fn remove(p: &Plan) -> Result<(), Error> {
    match &p.source {
        Source::Compose { .. } => ask(&with(&compose(p), &["down"])).map(|_| remove_images(&container_name(&p.folder))),
        _ => remove_named(&container_name(&p.folder)),
    }
}

/// Makes the container of the folder when there is none, starts it and runs its commands.
pub fn up(p: &Plan, say: &dyn Fn(&str), stop: &AtomicBool) -> Result<Up, Error> {
    let (name, started, outdated, halt);
    if let Source::Compose { service, services, .. } = &p.source {
        let base = compose(p);
        let find = |all: &[&str]| -> Result<Option<String>, Error> {
            let id = ask(&with(&base, &[&["ps", "-q"], all, &[service.as_str()]].concat()))?;
            let Some(id) = id.lines().next() else { return Ok(None) };
            Ok(Some(ask(&["inspect", "-f", "{{.Name}}", id])?.trim_start_matches('/').to_string()))
        };
        let was = find(&[])?;
        let more = if p.features.is_empty() { None } else { Some(compose_extra(p, service, say, stop)?.to_string_lossy().into_owned()) };
        let mut args = with(&base, &[]);
        args.extend(more.iter().flat_map(|f| ["-f", f.as_str()]));
        args.extend(["up", "-d"]);
        // Without a list, all of them.
        if !services.is_empty() {
            args.extend(services.iter().map(String::as_str).chain([service.as_str()]));
        }
        follow(docker(&args)?, say, stop)?;
        name = find(&[])?.ok_or_else(|| Error::Said(ask(&with(&base, &["logs", "--tail", "4", service])).unwrap_or_default()))?;
        (started, outdated) = (was.is_none(), false);
        halt = with(&base, &["stop", "-t", "2"]).into_iter().map(String::from).collect();
    } else {
        name = container_name(&p.folder);
        let mut now = state(&name);
        if now.is_none() {
            // Only absent, and not Docker that does not answer.
            ask(&["info", "--format", "ok"])?;
            create(p, &name, say, stop)?;
            outdated = false;
        } else {
            outdated = ask(&["inspect", "-f", &format!("{{{{index .Config.Labels \"{CONFIG}\"}}}}"), &name])? != p.hash;
            if now.as_deref() != Some("running") {
                ask(&["start", &name])?;
            }
        }
        started = now.take().as_deref() != Some("running");
        // One whose own command ends right away cannot be used.
        if state(&name).as_deref() != Some("running") {
            return Err(Error::Said(ask(&["logs", "--tail", "4", &name]).unwrap_or_default()));
        }
        halt = ["stop", "-t", "2", &name].map(String::from).to_vec();
    }

    let user = p.user.clone().or_else(|| plan::label_user(&ask(&["inspect", "-f", "{{index .Config.Labels \"devcontainer.metadata\"}}", &name]).ok()?));
    container::set_access(&name, Access { user, env: there(&name, &p.env)? });
    let link = container::link(&name);
    let run = |script: &str| ssh::stream(&link, script, &[]).map_err(|e| trouble(&e.to_string()));
    if run(&format!("cd {}", ssh::quote(&p.workspace)))?.code != 0 {
        return Err(Error::NoFolder(p.workspace.clone()));
    }
    // What the features run goes before what the project runs.
    let extra = if p.features.is_empty() { None } else { Extra::read(&ask(&["inspect", "-f", &format!("{{{{index .Config.Labels \"{EXTRA}\"}}}}"), &name])?) };
    let extra = extra.unwrap_or_default();
    let mut failed = Vec::new();
    let mut each = |list: &[Cmd]| -> Result<bool, Error> {
        for c in list {
            say(&format!("$ {}", c.text()));
            let words: Vec<&str> = match c {
                Cmd::Line(l) => vec!["sh", "-c", l],
                Cmd::Words(w) => w.iter().map(String::as_str).collect(),
            };
            match follow(ssh::command(&link, &p.workspace, true, &[], &words), say, stop) {
                Ok(()) => {}
                Err(Error::Said(e)) => {
                    failed.push((c.text(), e));
                    return Ok(false);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    };
    let fresh = run(&format!("test -e {DONE}"))?.code != 0;
    let mut good = true;
    if fresh {
        good = each(&[&extra.create[..], &p.create].concat())?;
        if good {
            run(&format!(": > {DONE}"))?;
        }
    }
    if good && (started || fresh) {
        each(&[&extra.start[..], &p.start].concat())?;
    }
    Ok(Up { name, workspace: p.workspace.clone(), started, outdated, failed, halt })
}

/// Puts the variables of the container in the ones of the configuration.
fn there(name: &str, env: &[(String, String)]) -> Result<Vec<(String, String)>, Error> {
    const HEAD: &str = "${containerEnv:";
    if !env.iter().any(|(_, v)| v.contains(HEAD)) {
        return Ok(env.to_vec());
    }
    let has = ask(&["exec", name, "env"])?;
    let value = |k: &str| has.lines().find_map(|l| l.split_once('=').filter(|x| x.0 == k)).map(|x| x.1.to_string());
    Ok(env
        .iter()
        .map(|(k, v)| {
            let mut v = v.clone();
            while let Some((a, rest)) = v.split_once(HEAD) {
                let Some((name, b)) = rest.split_once('}') else { break };
                let (name, or) = name.split_once(':').unwrap_or((name, ""));
                v = format!("{a}{}{b}", value(name).unwrap_or_else(|| or.into()));
            }
            (k.clone(), v)
        })
        .collect())
}

/// Stops it without waiting: the editor may be closing.
pub fn halt(args: &[String]) {
    if let Ok(mut c) = docker(&with(args, &[])) {
        let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

/// Images to start with, by what is in the folder. All of them are official ones of Docker Hub.
pub fn images(folder: &Path) -> Vec<(&'static str, &'static str)> {
    let all = [
        ("Python", "python:3.13", &["requirements.txt", "pyproject.toml", "setup.py"][..]),
        ("Rust", "rust:1", &["Cargo.toml"]),
        ("Node.js", "node:24", &["package.json"]),
        ("Go", "golang:1", &["go.mod"]),
        ("Java", "eclipse-temurin:21", &["pom.xml", "build.gradle", "build.gradle.kts"]),
        ("Ubuntu", "ubuntu:24.04", &[]),
    ];
    let (mut fit, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, _, files)| files.iter().any(|f| folder.join(f).is_file()));
    fit.extend(rest);
    fit.into_iter().map(|(n, i, _)| (n, i)).collect()
}

/// Writes the first configuration of a folder.
pub fn write_first(folder: &Path, name: &str, image: &str) -> io::Result<()> {
    let dir = folder.join(".devcontainer");
    std::fs::create_dir_all(&dir)?;
    let v = serde_json::json!({ "name": name, "image": image });
    std::fs::write(dir.join("devcontainer.json"), format!("{}\n", serde_json::to_string_pretty(&v)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_docker_says() {
        assert!(matches!(trouble("failed to connect to the docker API at npipe:////./pipe/docker"), Error::Off));
        assert!(matches!(trouble("a\nb\nc\nd\ne\nRun 'docker run --help' for more"), Error::Said(t) if t == "b\nc\nd\ne"));
    }

    #[test]
    #[ignore = "needs Docker installed and not running"]
    fn docker_that_is_off() {
        let r = running();
        assert!(matches!(r, Err(Error::Off)), "{r:?}");
    }

    #[test]
    fn the_first_configuration_opens() {
        let d = std::env::temp_dir().join(format!("rustide-container-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("go.mod"), "module x").unwrap();
        assert_eq!(images(&d)[0], ("Go", "golang:1"));
        assert!(find(&d).is_none());
        write_first(&d, "Go", "golang:1").unwrap();
        let p = read(&d, &find(&d).unwrap()).unwrap();
        assert_eq!(p.source, Source::Image("golang:1".into()));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
