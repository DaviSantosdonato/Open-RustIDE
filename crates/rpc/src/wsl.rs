//! Folders inside WSL (`\\wsl.localhost\Ubuntu\home\ana\projeto`). Their files are read through
//! Windows; programs for them run inside Linux through `wsl.exe`, which sees Linux paths.
//! What is common to every far folder is in [`super::remote`].

use super::remote::{Host, Place};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const HOST: &str = r"\\wsl.localhost\";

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
    (!distro.is_empty()).then(|| Place { host: Host::Wsl(distro.into()), path })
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

/// Arguments of `wsl.exe` to run a program in a folder. With `login`, the person's profile is
/// read first: that is where rustup and others put themselves on the PATH.
pub fn args(distro: &str, path: &str, login: bool, env: &[(&str, &str)], program: &[&str]) -> Vec<String> {
    let mut a: Vec<String> = ["-d", distro, "--cd", path, "--exec"].map(String::from).into();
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

/// The home folder of the distribution's user, as Windows sees it.
pub fn home(distro: &str) -> Option<PathBuf> {
    let out = wsl(&args(distro, "/", false, &[], &["sh", "-c", "printf %s \"$HOME\""])).stdin(std::process::Stdio::null()).output().ok()?;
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

/// The distribution for tools that only run on Linux: the default one, or the first after it when
/// the default is one of Docker, which has nothing to work with. Asked once.
pub fn main() -> Option<String> {
    static MAIN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MAIN.get_or_init(|| distros().into_iter().next()).clone()
}

fn names(out: &str) -> Vec<String> {
    let out = out.replace('\0', "");
    out.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).filter(|l| !l.is_empty() && !l.starts_with("docker-desktop")).map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_go_and_come_back() {
        let p = |s: &str| place(Path::new(s)).map(|p| (p.host.name().to_string(), p.path));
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
    fn distributions_without_the_ones_of_docker() {
        assert_eq!(names("docker-desktop\r\nUbuntu\r\n\r\ndocker-desktop-data\r\nDebian\r\n"), ["Ubuntu", "Debian"]);
        assert_eq!(names("U\0b\0u\0n\0t\0u\0\r\0\n\0"), ["Ubuntu"]);
    }
}
