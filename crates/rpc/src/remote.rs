//! Folders that are not of this system: inside WSL ([`super::wsl`]), in another computer, by SSH
//! ([`super::ssh`]), or in a container ([`super::container`]). Programs for them run there and see the paths of there; the files are opened
//! here by a path of this computer. Nothing here applies to other folders: [`place`] says which
//! ones are far.

use super::{container, ssh, wsl};
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The system a folder belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Host {
    /// A distribution of WSL.
    Wsl(String),
    /// Another computer, as `ssh` names it (`ana@exemplo.com`, a name of its settings file).
    /// or a container, by the name of its connection.
    Ssh(String),
    /// A container that sees the folder of this computer.
    Container(String),
}

/// Where a folder or file is, as its own system sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub host: Host,
    pub path: String,
}

/// What a program that ran to the end said.
#[derive(Debug, Default)]
pub struct Output {
    pub code: i32,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
}

/// The system and the path of a folder or file that is far; `None` for one of this computer.
pub fn place(p: &Path) -> Option<Place> {
    let shared = || container::place(p).map(|(name, path)| Place { host: Host::Container(name), path });
    wsl::place(p).or_else(shared).or_else(|| ssh::place(p))
}

/// Where the Git of a folder runs. For one that a container sees too it is the one of this
/// computer, which has the account and the keys of the person.
pub fn git_place(p: &Path) -> Option<Place> {
    place(p).filter(|at| !matches!(at.host, Host::Container(_)))
}

impl Host {
    /// How this computer opens a path of there.
    pub fn local(&self, path: &str) -> PathBuf {
        match self {
            Host::Wsl(d) => wsl::to_windows(d, path),
            Host::Ssh(h) => ssh::to_local(h, path),
            Host::Container(n) => container::to_local(n, path).unwrap_or_else(|| ssh::to_local(&container::link(n), path)),
        }
    }

    pub fn is(&self, other: &Host) -> bool {
        match (self, other) {
            (Host::Wsl(a), Host::Wsl(b)) => a.eq_ignore_ascii_case(b),
            (a, b) => a.link() == b.link(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Host::Wsl(n) | Host::Ssh(n) | Host::Container(n) => n,
        }
    }

    /// The name of its connections, in [`ssh`].
    pub fn link(&self) -> Option<String> {
        match self {
            Host::Wsl(_) => None,
            Host::Ssh(h) => Some(h.clone()),
            Host::Container(n) => Some(container::link(n)),
        }
    }

    /// The container, when it is one.
    pub fn container(&self) -> Option<&str> {
        match self {
            Host::Wsl(_) => None,
            Host::Ssh(h) => container::of(h),
            Host::Container(n) => Some(n),
        }
    }

    /// How the paths of there begin when written here, and there.
    fn heads(&self) -> Vec<(String, String)> {
        let both = |p: String, there: &str| [(p.replace('\\', "/"), there.to_string()), (p, there.to_string())];
        match self {
            Host::Wsl(d) => vec![(format!("{}{d}", wsl::HOST), String::new()), (format!(r"\\wsl$\{d}"), String::new())],
            Host::Ssh(h) => ssh::head(h).into_iter().flat_map(|p| both(p, "")).collect(),
            Host::Container(n) => {
                let own = container::open().filter(|o| o.name == *n).map(|o| (o.here.to_string_lossy().into_owned(), o.there));
                let copy = ssh::head(&container::link(n)).map(|p| (p, String::new()));
                own.into_iter().chain(copy).flat_map(|(p, there)| both(p, &there)).collect()
            }
        }
    }
}

/// Cheap answer for texts that surely have no path to change.
fn may_have_path(s: &str, host: &Host) -> bool {
    match host {
        Host::Wsl(_) => s.contains(r"\\"),
        _ => s.contains(['/', '\\']),
    }
}

/// A text for a program in `host`: the paths written the way of this computer in it, also in the
/// middle of a command line, become the ones of there.
pub fn localize(text: &str, host: &Host) -> String {
    let heads = host.heads();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'text: while !rest.is_empty() {
        for (h, there) in &heads {
            let Some(after) = rest.get(..h.len()).filter(|s| s.eq_ignore_ascii_case(h)).map(|_| &rest[h.len()..]) else { continue };
            // Not the head of another name (`Ubuntu` and `Ubuntu-24.04`).
            if !after.is_empty() && !after.starts_with(['\\', '/', '"', '\'', ' ']) {
                continue;
            }
            // Inside quotes, or when it is all the text, spaces are part of the path.
            let quote = out.chars().last().filter(|c| matches!(c, '"' | '\''));
            let end = after.find(|c: char| match quote {
                Some(q) => c == q,
                None => !out.is_empty() && c.is_whitespace() || c == '"' || c == '\'' || c == '\n',
            });
            let (path, next) = after.split_at(end.unwrap_or(after.len()));
            out.push_str(if path.is_empty() && there.is_empty() { "/" } else { there });
            out.push_str(&path.replace('\\', "/"));
            rest = next;
            continue 'text;
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A command that runs a program in a folder of there. With `login`, the person's profile is read
/// first: that is where rustup and others put themselves on the PATH.
pub fn command(at: &Place, login: bool, env: &[(&str, &str)], program: &[&str]) -> Command {
    match &at.host {
        Host::Wsl(d) => wsl::wsl(&wsl::args(d, &at.path, login, env, program)),
        h => ssh::command(&h.link().unwrap_or_default(), &at.path, login, env, program),
    }
}

/// Runs a program to the end in a folder of there. By SSH it goes through a connection that is
/// already open, so it takes a moment and not a second.
pub fn output(at: &Place, env: &[(&str, &str)], program: &[&str], input: &[u8]) -> io::Result<Output> {
    match &at.host {
        Host::Wsl(_) => {
            let mut c = command(at, false, env, program);
            feed(&mut c, input)
        }
        h => ssh::run(&h.link().unwrap_or_default(), &ssh::script(&at.path, env, program), input),
    }
}

/// Runs a command to the end with this on its input.
pub fn feed(c: &mut Command, input: &[u8]) -> io::Result<Output> {
    use io::Write;
    c.stdin(if input.is_empty() { Stdio::null() } else { Stdio::piped() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn()?;
    // Written from another thread so a large input cannot deadlock against the output.
    let writer = child.stdin.take().map(|mut w| {
        let data = input.to_vec();
        std::thread::spawn(move || {
            let _ = w.write_all(&data);
        })
    });
    let o = child.wait_with_output()?;
    if let Some(w) = writer {
        let _ = w.join();
    }
    Ok(Output { code: o.status.code().unwrap_or(-1), out: o.stdout, err: o.stderr })
}

/// Whether a program is found there.
pub fn has(at: &Place, program: &str) -> bool {
    match &at.host {
        Host::Wsl(_) => {
            let find = ["sh", "-lc", "command -v \"$1\"", "sh", program];
            output(at, &[], &find, &[]).is_ok_and(|o| o.code == 0)
        }
        h => ssh::has(&h.link().unwrap_or_default(), program),
    }
}

/// The connection and the path of a file of another computer or of a container.
fn linked(p: &Path) -> Option<(String, String)> {
    place(p).and_then(|at| Some((at.host.link()?, at.path)))
}

/// Whether a file or folder exists. In another computer, that includes what is not copied here.
pub fn exists(p: &Path) -> bool {
    p.exists()
        || match linked(p) {
            Some((h, path)) => ssh::run(&h, &format!("test -e {}", ssh::quote(&path)), &[]).is_ok_and(|o| o.code == 0),
            _ => false,
        }
}

/// Deletes a file here and there.
pub fn remove(p: &Path) {
    let _ = std::fs::remove_file(p);
    if let Some((h, path)) = linked(p) {
        let _ = ssh::run(&h, &format!("rm -f {}", ssh::quote(&path)), &[]);
    }
}

/// The content of a file, in the same way as [`exists`].
pub fn read(p: &Path) -> io::Result<Vec<u8>> {
    match (std::fs::read(p), linked(p)) {
        (Err(e), Some((h, path))) => {
            let o = ssh::run(&h, &format!("cat {}", ssh::quote(&path)), &[])?;
            if o.code == 0 {
                Ok(o.out)
            } else {
                Err(e)
            }
        }
        (r, _) => r,
    }
}

/// Texts of files and messages: never touched, even when they look like a path.
const TEXTS: [&str; 8] = ["text", "newText", "value", "contents", "message", "output", "result", "label"];
/// Where paths, and not addresses, come.
const PATHS: [&str; 6] = ["path", "cwd", "program", "workspaceRoot", "rootPath", "symbolFilePath"];

/// A message for a server in `host`: the paths of this computer and addresses become Linux ones.
pub fn outbound(v: &mut Value, host: &Host) {
    walk(v, "", &|key, s| {
        if TEXTS.contains(&key) {
            return None;
        }
        if s.starts_with("file:") {
            let at = place(&super::uri_to_path(s)).filter(|p| p.host.is(host))?;
            return Some(super::linux_uri(&at.path));
        }
        may_have_path(s, host).then(|| localize(s, host))
    });
}

/// A message from a server in `host`: its paths and addresses become the ones of this computer.
pub fn inbound(v: &mut Value, host: &Host) {
    walk(v, "", &|key, s| {
        if s.starts_with("file:///") && !TEXTS.contains(&key) && !s.contains(char::is_whitespace) {
            return Some(super::path_to_uri(&host.local(&super::uri_text(s))));
        }
        (PATHS.contains(&key) && s.starts_with('/')).then(|| host.local(s).to_string_lossy().into_owned())
    });
}

/// Changes texts and the names of fields (the `changes` of a rename go by address).
fn walk(v: &mut Value, key: &str, f: &impl Fn(&str, &str) -> Option<String>) {
    match v {
        Value::String(s) => {
            if let Some(n) = f(key, s) {
                *s = n;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| walk(x, key, f)),
        Value::Object(m) => {
            let renamed: Vec<(String, String)> = m.keys().filter(|k| k.starts_with("file:")).filter_map(|k| Some((k.clone(), f("", k)?))).collect();
            for (old, new) in renamed {
                if let Some(x) = m.remove(&old) {
                    m.insert(new, x);
                }
            }
            for (k, x) in m.iter_mut() {
                walk(x, k, f);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_get_linux_paths() {
        let l = |s: &str| localize(s, &Host::Wsl("Ubuntu".into()));
        assert_eq!(l(r"\\wsl.localhost\Ubuntu\home\a b/target"), "/home/a b/target");
        assert_eq!(l(r#"python3 "\\wsl.localhost\Ubuntu\home\a b\x.py" 'a\nb'"#), r#"python3 "/home/a b/x.py" 'a\nb'"#);
        assert_eq!(l(r"ls --in=\\wsl$\ubuntu\etc fim\n"), r"ls --in=/etc fim\n");
        assert_eq!(l(r"\\wsl.localhost\Ubuntu-24.04\etc"), r"\\wsl.localhost\Ubuntu-24.04\etc");
        assert_eq!(l("cópia"), "cópia");
    }

    /// On Windows, where these paths mean something.
    #[test]
    #[cfg(windows)]
    fn messages_are_translated_and_texts_are_not() {
        use serde_json::json;
        let ubuntu = Host::Wsl("Ubuntu".into());
        let win = r"\\wsl.localhost\Ubuntu\home\a b\x.rs";
        let mut m = json!({"uri": crate::path_to_uri(Path::new(win)), "text": win, "args": ["--at", win], "n": 1});
        outbound(&mut m, &ubuntu);
        assert_eq!(m, json!({"uri": "file:///home/a%20b/x.rs", "text": win, "args": ["--at", "/home/a b/x.rs"], "n": 1}));

        let mut m = json!({"changes": {"file:///home/a%20b/x.rs": [{"newText": "file:///x"}]}, "source": {"path": "/home/a b/x.rs"}, "name": "/home"});
        inbound(&mut m, &ubuntu);
        assert_eq!(m["source"]["path"], win);
        assert_eq!(m["name"], "/home");
        let (uri, edits) = m["changes"].as_object().unwrap().iter().next().unwrap();
        assert_eq!(crate::uri_to_path(uri), Path::new(win));
        assert_eq!(edits[0]["newText"], "file:///x");
    }
}
