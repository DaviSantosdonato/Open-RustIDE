//! Running Bazel: with a time limit, a way to cancel, and the difference between "Rattle refused
//! this" and "Bazel isn't here".

use crate::Crate;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// Bazel's exit status.
    Exit(i32),
    TimedOut,
    Canceled,
    /// Neither Bazel nor WSL could be started; the text says why.
    NoTool(String),
}

#[derive(Clone, Debug)]
pub struct Output {
    pub end: End,
    /// Standard error and then standard output.
    pub text: String,
    pub took: Duration,
    pub command: String,
}

/// `bazel build` of the crate: the only step that gives a verdict.
pub fn build(c: &Crate) -> Result<Vec<String>, String> {
    Ok(vec!["build".into(), "--color=no".into(), "--curses=no".into(), c.safe_target()?])
}

/// `bazel run TARGET.dev`: rechecks only what changed, and prints the open goals. No verdict.
pub fn trial(c: &Crate, only: Option<&str>) -> Result<Vec<String>, String> {
    let mut args = vec!["run".into(), "--color=no".into(), "--curses=no".into(), format!("{}.dev", c.safe_target()?)];
    if let Some(p) = only {
        if !crate::is_plain(p) {
            return Err(format!("`only` must be the start of a function's name, got `{p}`"));
        }
        args.extend(["--".into(), "--only".into(), p.into()]);
    }
    Ok(args)
}

/// Runs Bazel in the crate's module. `tick` is called a few times a second with the elapsed time and
/// stops the run by returning false.
pub fn bazel(c: &Crate, args: &[String], limit: Duration, mut tick: impl FnMut(Duration) -> bool) -> Output {
    let start = Instant::now();
    let shown = format!("{}bazel {}", if cfg!(windows) { "wsl " } else { "" }, args.join(" "));
    let done = |end: End, text: String| Output { end, text, took: start.elapsed(), command: shown.clone() };

    let mut cmd = if cfg!(windows) {
        let Some(distro) = crate::distro(&c.root) else {
            return done(End::NoTool("no Linux in WSL (install one with `wsl --install -d Ubuntu`)".into()), String::new());
        };
        // `wsl --cd` takes a folder of Windows too. A folder inside WSL goes by its own name there.
        let at = rustide_rpc::wsl::place(&c.root).map_or_else(|| c.root.to_string_lossy().into_owned(), |p| p.path);
        // Killing `wsl` may leave Bazel running inside, so the limit also holds there.
        let limit = limit.as_secs().max(1).to_string();
        rustide_rpc::wsl::wsl(&rustide_rpc::wsl::args(&distro, &at, true, &[], &["timeout", "-s", "INT", &limit, "bazel"]))
    } else {
        Command::new("bazel")
    };
    // Its input must not be ours: under MCP, that is where the client's messages come from.
    if !cfg!(windows) {
        cmd.current_dir(&c.root);
    }
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return done(End::NoTool(e.to_string()), String::new()),
    };
    let err = drain(child.stderr.take());
    let out = drain(child.stdout.take());
    let end = loop {
        match child.try_wait() {
            Ok(Some(s)) => break End::Exit(s.code().unwrap_or(-1)),
            Ok(None) => {}
            Err(e) => break End::NoTool(e.to_string()),
        }
        let stop = if start.elapsed() >= limit + Duration::from_secs(if cfg!(windows) { 5 } else { 0 }) {
            Some(End::TimedOut)
        } else if !tick(start.elapsed()) {
            Some(End::Canceled)
        } else {
            None
        };
        if let Some(end) = stop {
            interrupt(&mut child);
            break end;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    // After an interruption, something that Bazel started may still hold the pipes: don't wait for it.
    let wait = if matches!(end, End::Exit(_)) { Duration::from_secs(30) } else { Duration::from_secs(1) };
    let mut text = err.recv_timeout(wait).unwrap_or_default();
    text.push_str(&out.recv_timeout(wait).unwrap_or_default());
    let end = match end {
        End::Exit(124) if cfg!(windows) => End::TimedOut,
        // The shell there does not say what it looked for.
        End::Exit(127) if cfg!(windows) => End::NoTool(format!("bazel: not found in {}", crate::distro(&c.root).unwrap_or_default())),
        End::Exit(code) if code != 0 && is_missing(code, &text) => End::NoTool(text.trim().to_string()),
        e => e,
    };
    done(end, text)
}

/// Whether the failure is of the shell or of WSL itself, and not of Bazel.
fn is_missing(code: i32, text: &str) -> bool {
    let t = text.to_lowercase();
    matches!(code, 126 | 127)
        || t.contains("bazel: not found")
        || t.contains("bazel: command not found")
        || t.contains("'bazel': no such file")
        || t.contains("wsl/service/")
        || t.contains("wsl --install")
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut bytes);
        }
        let _ = tx.send(String::from_utf8_lossy(&bytes).replace('\0', ""));
    });
    rx
}

/// Asks Bazel to stop as Ctrl+C does, so that it also stops its build, and then kills it.
fn interrupt(child: &mut Child) {
    if cfg!(unix) {
        let _ = Command::new("kill").args(["-INT", &child.id().to_string()]).status();
        for _ in 0..50 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_refuse_words_a_shell_would_read() {
        let c = Crate { root: ".".into(), pkg: "a/b".into(), name: "n".into(), binary: false, rule: String::new() };
        assert_eq!(build(&c).unwrap().last().unwrap(), "//a/b:n");
        assert!(trial(&c, Some("impl-Ring-")).unwrap().ends_with(&["--only".into(), "impl-Ring-".into()]));
        for bad in ["x; rm -rf ~", "$(id)", "--output=x", "", "a b"] {
            assert!(trial(&c, Some(bad)).is_err(), "{bad}");
        }
        assert!(build(&Crate { pkg: "a b".into(), ..c }).is_err());
    }

    /// The Linux that answers is a real one, and saying that Bazel isn't there is not a refusal.
    #[test]
    #[ignore = "needs WSL with a Linux without Bazel"]
    fn wsl_without_bazel() {
        let root = std::env::temp_dir();
        let c = Crate { root, pkg: "a".into(), name: "n".into(), binary: false, rule: String::new() };
        let out = bazel(&c, &build(&c).unwrap(), Duration::from_secs(60), |_| true);
        assert!(matches!(&out.end, End::NoTool(e) if e.starts_with("bazel: not found in ") && !e.contains("docker")), "{out:?}");
    }

    #[test]
    fn a_missing_bazel_is_not_a_refusal() {
        assert!(is_missing(127, ""));
        assert!(is_missing(1, "Error code: Wsl/Service/WSL_E_DEFAULT_DISTRO_NOT_FOUND"));
        assert!(!is_missing(1, "ERROR: Build did NOT complete successfully"));
    }
}
