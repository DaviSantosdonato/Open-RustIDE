//! Containers of Docker or Podman. Programs run there by `docker exec`, through the same
//! connections of [`super::ssh`]: a container is a computer whose name begins with [`MARK`].
//!
//! A folder gets there in one of two ways. One of this computer that the container also sees
//! ([`open`]): the files are the same on both sides and only the programs run there. Or one that
//! exists only inside it, copied like the folders of another computer.

use super::ssh::{quote, Line};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

/// No address of `ssh` begins like this.
pub const MARK: &str = "docker%";

/// How programs are started in a container.
#[derive(Clone, Debug, Default)]
pub struct Access {
    pub user: Option<String>,
    pub env: Vec<(String, String)>,
}

/// A folder of this computer that a container sees too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    pub name: String,
    pub here: PathBuf,
    pub there: String,
}

#[derive(Default)]
struct Setup {
    program: Option<PathBuf>,
    access: HashMap<String, Access>,
    open: Option<Open>,
}

static SETUP: LazyLock<RwLock<Setup>> = LazyLock::new(Default::default);

pub fn set_program(p: Option<PathBuf>) {
    SETUP.write().unwrap().program = p;
}

/// The program that talks to the containers: the one chosen by the person, Docker or Podman.
pub fn program() -> Option<PathBuf> {
    let own = SETUP.read().unwrap().program.clone();
    own.map(|p| super::resolve_program(&p.to_string_lossy())).or_else(|| ["docker", "podman"].into_iter().find_map(super::which))
}

pub fn set_access(name: &str, access: Access) {
    SETUP.write().unwrap().access.insert(name.into(), access);
}

/// The folder that is open in a container, if there is one.
pub fn open() -> Option<Open> {
    SETUP.read().unwrap().open.clone()
}

pub fn set_open(o: Option<Open>) {
    SETUP.write().unwrap().open = o;
}

/// A name Docker gives to a container, that can also name a folder.
pub fn valid(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric()) && !name.ends_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// The name of its connection.
pub fn link(name: &str) -> String {
    format!("{MARK}{name}")
}

/// The container a connection goes to; `None` for another computer.
pub fn of(host: &str) -> Option<&str> {
    host.strip_prefix(MARK)
}

/// The rest of `path` after `base`, both of the same system.
fn inside<'a>(base: &str, path: &'a str, fold: bool) -> Option<&'a str> {
    let head = path.get(..base.len())?;
    let same = if fold { head.replace('/', "\\").eq_ignore_ascii_case(&base.replace('/', "\\")) } else { head == base };
    let rest = &path[base.len()..];
    (same && (rest.is_empty() || rest.starts_with(['/', '\\']))).then_some(rest)
}

/// The container and the path there of what is in the folder open in one.
pub fn place(p: &Path) -> Option<(String, String)> {
    let s = SETUP.read().unwrap();
    let o = s.open.as_ref()?;
    let text = p.to_string_lossy();
    let rest = inside(&o.here.to_string_lossy(), text.strip_prefix(r"\\?\").unwrap_or(&text), cfg!(windows))?;
    let rest = if cfg!(windows) { rest.replace('\\', "/") } else { rest.to_string() };
    Some((o.name.clone(), format!("{}{}", o.there, rest.trim_end_matches('/'))))
}

/// The file of this computer that a path of the container is, when both see it.
pub fn to_local(name: &str, path: &str) -> Option<PathBuf> {
    let s = SETUP.read().unwrap();
    let o = s.open.as_ref().filter(|o| o.name == name)?;
    let mut out = o.here.clone();
    inside(&o.there, path, false)?.split('/').filter(|s| !s.is_empty()).for_each(|s| out.push(s));
    Some(out)
}

/// `docker exec` with a script for `sh`. What the image puts on the PATH comes before what the
/// profile does: on Debian the profile alone would throw it away.
pub(crate) fn line(name: &str, terminal: bool, login: bool, script: &str) -> Line {
    let access = SETUP.read().unwrap().access.get(name).cloned().unwrap_or_default();
    let mut args: Vec<String> = vec!["exec".into(), if terminal { "-it" } else { "-i" }.into()];
    if let Some(u) = &access.user {
        args.extend(["-u".into(), u.clone()]);
    }
    // Only the names: the values go in the variables of `docker` itself, out of the list of programs.
    access.env.iter().for_each(|(k, _)| args.extend(["-e".into(), k.clone()]));
    args.push(name.into());
    args.extend(if login {
        let all = format!("PATH=\"$RUSTIDE_PATH:$PATH\"; unset RUSTIDE_PATH; export PATH; {script}");
        ["sh", "-c", "RUSTIDE_PATH=\"$PATH\" exec sh -lc \"$1\"", "sh", &all].map(String::from).to_vec()
    } else {
        ["sh", "-c", script].map(String::from).to_vec()
    });
    Line { program: program().unwrap_or_else(|| "docker".into()), args, env: access.env }
}

/// The shell of the person there, for a terminal. `docker exec` does not say which one it is.
pub(crate) fn shell(path: &str) -> String {
    format!(
        "cd {} 2>/dev/null; export TERM=xterm-256color COLORTERM=truecolor TERM_PROGRAM=open-rustide; \
         S=${{SHELL:-$(getent passwd \"$(id -u)\" 2>/dev/null | cut -d: -f7)}}; command -v \"$S\" >/dev/null || S=sh; exec \"$S\"",
        quote(path)
    )
}

/// Whether this is Docker saying that there is no way in, and not the program that ran.
pub(crate) fn refused(err: &[u8]) -> bool {
    let t = String::from_utf8_lossy(err);
    ["Error response from daemon", "No such container", "Cannot connect to the Docker daemon", "failed to connect to the docker API", "error during connect"]
        .iter()
        .any(|w| t.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{self, Host};
    use serde_json::json;

    #[test]
    fn the_same_folder_on_both_sides() {
        let here = if cfg!(windows) { r"C:\Ana\loja nova" } else { "/ana/loja nova" };
        set_open(Some(Open { name: "loja".into(), here: here.into(), there: "/workspaces/loja nova".into() }));
        let file = Path::new(here).join("src").join("a.py");
        let at = remote::place(&file).unwrap();
        assert_eq!((at.host.clone(), at.path.as_str()), (Host::Container("loja".into()), "/workspaces/loja nova/src/a.py"));
        assert_eq!(at.host.local(&at.path), file);
        assert_eq!(remote::place(Path::new(here)).unwrap().path, "/workspaces/loja nova");
        assert!(remote::place(Path::new(&format!("{here} 2/a.py"))).is_none());
        // Git is the one of this computer.
        assert!(remote::git_place(&file).is_none());

        let line = format!("python3 \"{}\" --em=/etc", file.display());
        assert_eq!(remote::localize(&line, &at.host), "python3 \"/workspaces/loja nova/src/a.py\" --em=/etc");
        assert_eq!(remote::localize(here, &at.host), "/workspaces/loja nova");
        assert_eq!(remote::localize(&format!("{here}2"), &at.host), format!("{here}2"));

        let mut m = json!({"uri": crate::path_to_uri(&file), "text": here, "cwd": here});
        remote::outbound(&mut m, &at.host);
        assert_eq!(m, json!({"uri": "file:///workspaces/loja%20nova/src/a.py", "text": here, "cwd": "/workspaces/loja nova"}));
        remote::inbound(&mut m, &at.host);
        assert_eq!(crate::uri_to_path(m["uri"].as_str().unwrap()), file);
        set_open(None);
        assert!(remote::place(&file).is_none());
    }

    #[test]
    fn programs_keep_the_path_of_the_image() {
        set_access("com-conta", Access { user: Some("ana".into()), env: vec![("SEGREDO".into(), "xyz".into())] });
        let l = line("com-conta", false, true, "true");
        assert_eq!(l.args[..7], ["exec", "-i", "-u", "ana", "-e", "SEGREDO", "com-conta"].map(String::from));
        assert!(!l.args.join(" ").contains("xyz") && l.args.last().unwrap().starts_with("PATH=\"$RUSTIDE_PATH:$PATH\""));
        assert_eq!(l.env, [("SEGREDO".to_string(), "xyz".to_string())]);
        assert!(valid("artex-db_1.2") && !valid("-x") && !valid("a b") && !valid(""));
    }
}
