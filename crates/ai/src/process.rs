//! A child process that speaks one JSON message per line.

use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Said {
    Line(Value),
    Log(String),
    End(String),
}

pub struct Process {
    child: Option<Child>,
    /// Written by a thread, so a slow reader never holds the window. Dropping it closes stdin.
    tx: Option<Sender<Value>>,
    pub rx: Receiver<Said>,
}

impl Process {
    pub fn spawn(program: &Path, args: &[String], cwd: &Path, wake: impl Fn() + Send + Sync + 'static) -> std::io::Result<Process> {
        // `cmd.exe` does not work in a network folder: it would quietly start in Windows' own.
        if rustide_rpc::wsl::place(cwd).is_some() && program.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat")) {
            return Err(std::io::Error::other("the npm version does not run in a WSL folder; install the .exe version, or use a provider with a key"));
        }
        let mut c = Command::new(program);
        c.args(args).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // npm installs a script that needs `node`, usually beside it.
        if let Some(dir) = program.parent().filter(|d| d.is_absolute()) {
            let old = std::env::var_os("PATH").unwrap_or_default();
            let dirs = std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&old));
            // At the end of the list, so it does not change which programs the assistant finds.
            let mut dirs: Vec<_> = dirs.collect();
            dirs.rotate_left(1);
            if let Ok(p) = std::env::join_paths(dirs) {
                c.env("PATH", p);
            }
        }
        rustide_rpc::no_console_window(&mut c);
        let mut child = c.spawn()?;
        let (mut stdin, stdout, stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let (say, rx) = channel();
        let (tx, lines) = channel::<Value>();
        std::thread::spawn(move || {
            for v in lines {
                let mut b = v.to_string().into_bytes();
                b.push(b'\n');
                if stdin.write_all(&b).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let tail: Arc<Mutex<VecDeque<String>>> = Default::default();
        let (log, keep) = (say.clone(), tail.clone());
        let errors = std::thread::spawn(move || {
            for l in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let l = String::from_utf8_lossy(&l).trim_end().to_string();
                if l.is_empty() {
                    continue;
                }
                let mut k = keep.lock().unwrap_or_else(|e| e.into_inner());
                if k.len() == 8 {
                    k.pop_front();
                }
                k.push_back(l.clone());
                drop(k);
                let _ = log.send(Said::Log(l));
            }
        });
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
                // Anything that is not a message is a stray print.
                let said = match serde_json::from_slice::<Value>(&l) {
                    Ok(v) if v.is_object() => Said::Line(v),
                    _ if l.iter().all(|b| b.is_ascii_whitespace()) => continue,
                    _ => Said::Log(String::from_utf8_lossy(&l).trim_end().to_string()),
                };
                if say.send(said).is_err() {
                    return;
                }
                wake();
            }
            // Its last words explain why it ended.
            let until = Instant::now() + Duration::from_secs(1);
            while !errors.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            let text = tail.lock().map(|t| t.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default();
            let _ = say.send(Said::End(text));
            wake();
        });
        Ok(Process { child: Some(child), tx: Some(tx), rx })
    }

    pub fn send(&self, v: &Value) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(v.clone());
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(child) = self.child.take() {
            end_tree(child, false);
        }
    }
}

/// Ends a program and what it started. `group`: it leads a process group of its own (not Windows).
pub fn end_tree(mut child: Child, group: bool) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    // The program may be a script that started the real one: end both. The request goes out
    // before this returns, so it also works when the app is closing.
    let pid = child.id().to_string();
    let mut end = if cfg!(windows) {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &pid]);
        c
    } else {
        let mut c = Command::new("kill");
        c.args(["-TERM", "--", &if group { format!("-{pid}") } else { pid }]);
        c
    };
    rustide_rpc::no_console_window(&mut end);
    let asked = end.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    std::thread::spawn(move || {
        if let Ok(mut a) = asked {
            let _ = a.wait();
        }
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}
