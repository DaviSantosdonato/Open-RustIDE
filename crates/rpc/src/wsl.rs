//! Folders inside WSL (`\\wsl.localhost\Ubuntu\home\ana\projeto`). Their files are read through
//! Windows; programs for them run inside Linux through `wsl.exe`, which sees Linux paths.
//! Nothing here applies to other folders: [`place`] says which ones are inside WSL.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const HOST: &str = r"\\wsl.localhost\";

/// Where a folder or file is, as Linux sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub distro: String,
    pub path: String,
}

/// A path written the one way used here, `\\wsl.localhost\...`, whatever way it came.
pub fn plain(p: &str) -> Option<String> {
    let s = p.replace('/', "\\");
    let lower = s.to_ascii_lowercase();
    for host in [r"\\?\unc\wsl.localhost\", r"\\?\unc\wsl$\", r"\\wsl.localhost\", r"\\wsl$\"] {
        if lower.starts_with(host) {
            return Some(format!("{HOST}{}", &s[host.len()..]));
        }
    }
    None
}

/// The distribution and Linux path of a folder or file inside WSL.
pub fn place(p: &Path) -> Option<Place> {
    let s = plain(&p.to_string_lossy())?;
    let (distro, rest) = s[HOST.len()..].split_once('\\').unwrap_or((&s[HOST.len()..], ""));
    let path = format!("/{}", rest.trim_matches('\\').replace('\\', "/"));
    (!distro.is_empty()).then(|| Place { distro: distro.into(), path })
}

/// How Windows sees a Linux path.
pub fn to_windows(distro: &str, linux: &str) -> PathBuf {
    if let Some(rest) = linux.strip_prefix("/mnt/") {
        let (drive, rest) = rest.split_once('/').unwrap_or((rest, ""));
        if drive.len() == 1 && drive.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return PathBuf::from(format!("{}:\\{}", drive.to_uppercase(), rest.replace('/', "\\")));
        }
    }
    PathBuf::from(format!("{HOST}{distro}{}", linux.replace('/', "\\")))
}

/// A text for a program inside `distro`: the Windows paths of the distribution in it, also in the
/// middle of a command line, become Linux ones.
pub fn localize(text: &str, distro: &str) -> String {
    let heads = [format!("{HOST}{distro}"), format!(r"\\wsl$\{distro}")];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'text: while !rest.is_empty() {
        for h in &heads {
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
            out.push_str(if path.is_empty() { "/" } else { "" });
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

/// Arguments of `wsl.exe` to run a program in a folder. With `login`, the person's profile is
/// read first: that is where rustup and others put themselves on the PATH.
pub fn args(at: &Place, login: bool, env: &[(&str, &str)], program: &[&str]) -> Vec<String> {
    let mut a: Vec<String> = ["-d", &at.distro, "--cd", &at.path, "--exec"].map(String::from).into();
    if !env.is_empty() {
        a.push("env".into());
        a.extend(env.iter().map(|(k, v)| format!("{k}={v}")));
    }
    if login {
        a.extend(["sh", "-lc", "exec \"$@\"", "sh"].map(String::from));
    }
    a.extend(program.iter().map(|s| s.to_string()));
    a
}

/// `wsl.exe` with these arguments, without a window.
pub fn wsl(args: &[String]) -> Command {
    let exe = std::env::var_os("SystemRoot").map(|r| Path::new(&r).join("System32").join("wsl.exe")).filter(|p| p.is_file());
    let mut c = Command::new(exe.unwrap_or_else(|| "wsl.exe".into()));
    // Its own messages come in UTF-16 otherwise.
    c.args(args).env("WSL_UTF8", "1");
    super::no_console_window(&mut c);
    c
}

/// Whether a program is found inside the distribution.
pub fn has(at: &Place, program: &str) -> bool {
    let find = ["sh", "-lc", "command -v \"$1\"", "sh", program];
    wsl(&args(at, false, &[], &find)).stdin(std::process::Stdio::null()).output().is_ok_and(|o| o.status.success())
}

/// The home folder of the distribution's user, as Windows sees it.
pub fn home(distro: &str) -> Option<PathBuf> {
    let at = Place { distro: distro.into(), path: "/".into() };
    let out = wsl(&args(&at, false, &[], &["sh", "-c", "printf %s \"$HOME\""])).stdin(std::process::Stdio::null()).output().ok()?;
    let h = String::from_utf8_lossy(&out.stdout).into_owned();
    (out.status.success() && h.starts_with('/')).then(|| to_windows(distro, &h))
}

/// The distributions of this computer, without the internal ones of Docker.
pub fn distros() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    match wsl(&["--list".into(), "--quiet".into()]).stdin(std::process::Stdio::null()).output() {
        Ok(o) if o.status.success() => names(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

fn names(out: &str) -> Vec<String> {
    let out = out.replace('\0', "");
    out.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).filter(|l| !l.is_empty() && !l.starts_with("docker-desktop")).map(String::from).collect()
}

/// Texts of files and messages: never touched, even when they look like a path.
const TEXTS: [&str; 8] = ["text", "newText", "value", "contents", "message", "output", "result", "label"];
/// Where paths, and not addresses, come.
const PATHS: [&str; 6] = ["path", "cwd", "program", "workspaceRoot", "rootPath", "symbolFilePath"];

/// A message for a server inside `distro`: Windows paths and addresses become Linux ones.
pub fn outbound(v: &mut Value, distro: &str) {
    walk(v, "", &|key, s| {
        if TEXTS.contains(&key) {
            return None;
        }
        if s.starts_with("file:") {
            let at = place(&super::uri_to_path(s)).filter(|p| p.distro.eq_ignore_ascii_case(distro))?;
            return Some(super::linux_uri(&at.path));
        }
        s.contains(r"\\").then(|| localize(s, distro))
    });
}

/// A message from a server inside `distro`: Linux paths and addresses become Windows ones.
pub fn inbound(v: &mut Value, distro: &str) {
    walk(v, "", &|key, s| {
        if s.starts_with("file:///") && !TEXTS.contains(&key) && !s.contains(char::is_whitespace) {
            return Some(super::path_to_uri(&to_windows(distro, &super::uri_text(s))));
        }
        (PATHS.contains(&key) && s.starts_with('/')).then(|| to_windows(distro, s).to_string_lossy().into_owned())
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
    fn paths_go_and_come_back() {
        let p = |s: &str| place(Path::new(s)).map(|p| (p.distro, p.path));
        let want = Some(("Ubuntu".to_string(), "/home/ana/a b".to_string()));
        for s in [
            r"\\wsl.localhost\Ubuntu\home\ana\a b",
            r"\\wsl$\Ubuntu\home\ana\a b\",
            r"\\?\UNC\wsl.localhost\Ubuntu\home/ana/a b",
            "//WSL.localhost/Ubuntu/home/ana/a b",
        ] {
            assert_eq!(p(s), want, "{s}");
        }
        assert_eq!(p(r"\\wsl.localhost\Ubuntu"), Some(("Ubuntu".into(), "/".into())));
        for s in [r"C:\a", r"\\servidor\pasta", "/home/ana", r"\\wsl.localhost\"] {
            assert_eq!(p(s), None, "{s}");
        }
        assert_eq!(to_windows("Ubuntu", "/home/ana"), PathBuf::from(r"\\wsl.localhost\Ubuntu\home\ana"));
        assert_eq!(to_windows("Ubuntu", "/mnt/c/a/b"), PathBuf::from(r"C:\a\b"));
        assert_eq!(to_windows("Ubuntu", "/mnt/dados/b"), PathBuf::from(r"\\wsl.localhost\Ubuntu\mnt\dados\b"));
    }

    #[test]
    fn command_lines_get_linux_paths() {
        let l = |s: &str| localize(s, "Ubuntu");
        assert_eq!(l(r"\\wsl.localhost\Ubuntu\home\a b/target"), "/home/a b/target");
        assert_eq!(l(r#"python3 "\\wsl.localhost\Ubuntu\home\a b\x.py" 'a\nb'"#), r#"python3 "/home/a b/x.py" 'a\nb'"#);
        assert_eq!(l(r"ls --in=\\wsl$\ubuntu\etc fim\n"), r"ls --in=/etc fim\n");
        assert_eq!(l(r"\\wsl.localhost\Ubuntu-24.04\etc"), r"\\wsl.localhost\Ubuntu-24.04\etc");
        assert_eq!(l("cópia"), "cópia");
    }

    #[test]
    fn distributions_without_the_ones_of_docker() {
        assert_eq!(names("docker-desktop\r\nUbuntu\r\n\r\ndocker-desktop-data\r\nDebian\r\n"), ["Ubuntu", "Debian"]);
        assert_eq!(names("U\0b\0u\0n\0t\0u\0\r\0\n\0"), ["Ubuntu"]);
    }

    /// On Windows, where these paths mean something.
    #[test]
    #[cfg(windows)]
    fn messages_are_translated_and_texts_are_not() {
        use serde_json::json;
        let win = r"\\wsl.localhost\Ubuntu\home\a b\x.rs";
        let mut m = json!({"uri": crate::path_to_uri(Path::new(win)), "text": win, "args": ["--at", win], "n": 1});
        outbound(&mut m, "Ubuntu");
        assert_eq!(m, json!({"uri": "file:///home/a%20b/x.rs", "text": win, "args": ["--at", "/home/a b/x.rs"], "n": 1}));

        let mut m = json!({"changes": {"file:///home/a%20b/x.rs": [{"newText": "file:///x"}]}, "source": {"path": "/home/a b/x.rs"}, "name": "/home"});
        inbound(&mut m, "Ubuntu");
        assert_eq!(m["source"]["path"], win);
        assert_eq!(m["name"], "/home");
        let (uri, edits) = m["changes"].as_object().unwrap().iter().next().unwrap();
        assert_eq!(crate::uri_to_path(uri), Path::new(win));
        assert_eq!(edits[0]["newText"], "file:///x");
    }
}
