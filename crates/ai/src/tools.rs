//! What a model reached with a key may do here: read, search and change files, and run commands.
//! [`plan`] looks at a request without touching anything; [`Job::run`] does it.

use crate::*;
use rustide_files::glob::{rel_path, GlobSet};
use rustide_files::search::{gitignore, list_files, search, SearchQuery};
use rustide_rpc::remote;
use serde_json::json;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Characters of a result; the model asks for more when it needs.
const MAX: usize = 30_000;

/// Files whose content does not leave without being asked.
pub fn private(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with(".env")
        || n.ends_with(".pem")
        || n.ends_with(".key")
        || n.contains("secret")
        || n.contains("credential")
        || n.starts_with("id_rsa")
        || n.starts_with("id_ed25519")
}

pub enum Job {
    Read {
        path: PathBuf,
        from: usize,
        count: usize,
    },
    List {
        dir: PathBuf,
        glob: String,
    },
    Search {
        dir: PathBuf,
        q: SearchQuery,
    },
    /// The whole text before (None: no file) and after.
    Write {
        path: PathBuf,
        before: Option<String>,
        after: String,
    },
    Run {
        line: String,
        secs: u64,
    },
}

/// A request of the model, looked at.
pub struct Plan {
    pub tool: Tool,
    pub job: Job,
    /// Within the folder, and nothing there that deserves a question of its own.
    pub plain: bool,
}

/// The tools as told to the model: name, description, parameters. They stay the same during a
/// conversation, whatever the mode is.
pub fn definitions(cwd: &Path) -> Vec<(&'static str, &'static str, Value)> {
    let object = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required});
    let s = |d: &str| json!({"type": "string", "description": d});
    let n = |d: &str| json!({"type": "integer", "description": d});
    vec![
        ("read_file", "Read a text file. Returns numbered lines.", object(json!({"path": s("File path, relative to the project folder"), "offset": n("First line, from 1"), "limit": n("How many lines (default 2000)")}), &["path"])),
        ("list_files", "List files of the project, without the ignored ones.", object(json!({"path": s("Folder (default: the project)"), "glob": s("Only names that match, like **/*.rs")}), &[])),
        ("search", "Search the text of the project's files with a regular expression. Returns file:line: text.", object(json!({"pattern": s("Regular expression"), "path": s("Folder (default: the project)"), "glob": s("Only files that match, like *.rs"), "match_case": {"type": "boolean"}}), &["pattern"])),
        ("edit_file", "Replace a text of a file with another. old_text must be exactly as in the file, without line numbers, and appear once, unless replace_all is true. Read the file first.", object(json!({"path": s("File path"), "old_text": s("Text to replace"), "new_text": s("New text"), "replace_all": {"type": "boolean"}}), &["path", "old_text", "new_text"])),
        ("write_file", "Create a file, or replace all of it. Prefer edit_file for existing files.", object(json!({"path": s("File path"), "content": s("The whole new content")}), &["path", "content"])),
        ("run_command", if cfg!(windows) && remote::place(cwd).is_none() { "Run a PowerShell command in the project folder and return its output. It cannot ask for input." } else { "Run a sh command in the project folder and return its output. It cannot ask for input." }, object(json!({"command": s("The command"), "timeout": n("Seconds before it is ended (default 120, at most 600)")}), &["command"])),
    ]
}

/// `..` and links resolved, also when the end of the path does not exist yet.
fn real(p: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                clean.pop();
            }
            std::path::Component::CurDir => {}
            c => clean.push(c),
        }
    }
    let mut rest = Vec::new();
    let mut at = clean.as_path();
    loop {
        if let Ok(r) = at.canonicalize() {
            return rest.iter().rev().fold(r, |p, n: &std::ffi::OsString| p.join(n));
        }
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else { return clean };
        rest.push(name.to_os_string());
        at = parent;
    }
}

/// Folders whose files make other programs run something.
fn guarded(p: &Path) -> bool {
    p.components().any(|c| [".git", ".vscode", ".claude", ".codex", ".idea", ".husky"].iter().any(|d| c.as_os_str().eq_ignore_ascii_case(d)))
}

fn lines_of(before: &str, after: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let mut s = String::new();
    for h in rustide_text::diff::diff_lines(&a, &b) {
        s.push_str(&replaced(&a[h.old_start..h.old_start + h.old_len].join("\n"), &b[h.new_start..h.new_start + h.new_len].join("\n")));
    }
    clip(&s, 20_000)
}

pub fn plan(id: &str, name: &str, args: &Value, cwd: &Path) -> Result<Plan, String> {
    let s = |k: &str| args[k].as_str().unwrap_or("");
    let need = |k: &str| args[k].as_str().filter(|v| !v.is_empty()).ok_or(format!("missing {k}"));
    let n = |k: &str| args[k].as_u64().map(|v| v as usize);
    let root = real(cwd);
    let place = |p: &str| {
        let full = cwd.join(p);
        let r = real(&full);
        let inside = r.starts_with(&root);
        let hidden = r.file_name().is_some_and(|n| private(&n.to_string_lossy()));
        (full, inside && !hidden, inside && !guarded(r.strip_prefix(&root).unwrap_or(&r)))
    };
    let text = |p: &Path| -> Result<Option<String>, String> {
        match std::fs::read(p) {
            Ok(b) => String::from_utf8(b).map(Some).map_err(|_| "the file is not UTF-8 text".to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    };
    let (kind, subject, job, plain) = match name {
        "read_file" => {
            let (path, plain, _) = place(need("path")?);
            (
                Kind::Read,
                short_path(&path.to_string_lossy(), cwd),
                Job::Read { path, from: n("offset").unwrap_or(1).max(1), count: n("limit").unwrap_or(2000).max(1) },
                plain,
            )
        }
        "list_files" => {
            let (dir, plain, _) = place(s("path"));
            let subject = if s("glob").is_empty() {
                if s("path").is_empty() {
                    "."
                } else {
                    s("path")
                }
            } else {
                s("glob")
            };
            (Kind::Search, subject.into(), Job::List { dir, glob: s("glob").into() }, plain)
        }
        "search" => {
            let (dir, plain, _) = place(s("path"));
            let q = SearchQuery {
                pattern: need("pattern")?.into(),
                regex: true,
                match_case: args["match_case"] == true,
                include: s("glob").into(),
                max_results: 300,
                ..Default::default()
            };
            if rustide_files::search::build(&q).is_none() {
                return Err("the regular expression is not valid".into());
            }
            (Kind::Search, q.pattern.clone(), Job::Search { dir, q }, plain)
        }
        "write_file" => {
            let (path, _, plain) = place(need("path")?);
            let before = text(&path)?;
            let after = args["content"].as_str().ok_or("missing content")?.to_string();
            (Kind::Edit, short_path(&path.to_string_lossy(), cwd), Job::Write { path, before, after }, plain)
        }
        "edit_file" => {
            let (path, _, plain) = place(need("path")?);
            let before = text(&path)?.ok_or("the file does not exist")?;
            // Models write `\n`; the file keeps the ends it has.
            let crlf = before.contains("\r\n");
            let flat = |t: &str| t.replace("\r\n", "\n");
            let (body, old, new) = (flat(&before), flat(need("old_text")?), flat(s("new_text")));
            let found = body.matches(&old).count();
            if found == 0 {
                return Err("old_text was not found in the file; read it again".into());
            }
            if found > 1 && args["replace_all"] != true {
                return Err(format!("old_text appears {found} times; add more context or use replace_all"));
            }
            let after = body.replace(&old, &new);
            let after = if crlf { after.replace('\n', "\r\n") } else { after };
            (Kind::Edit, short_path(&path.to_string_lossy(), cwd), Job::Write { path, before: Some(before), after }, plain)
        }
        "run_command" => {
            let line = need("command")?.to_string();
            (Kind::Run, line.clone(), Job::Run { line, secs: n("timeout").unwrap_or(120).clamp(1, 600) as u64 }, false)
        }
        _ => return Err(format!("there is no tool {name}")),
    };
    let (mut diff, mut changes) = (String::new(), Vec::new());
    if let Job::Write { path, before, after } = &job {
        diff = lines_of(before.as_deref().unwrap_or(""), after);
        changes.push(Change { path: path.clone(), before: before.clone().map_or(Before::Missing, Before::Text) });
    }
    Ok(Plan { tool: Tool { id: id.into(), kind, name: name.into(), subject, diff, output: String::new(), status: Status::Running, changes }, job, plain })
}

/// The end matters most in what a command prints, but its start says what it is.
fn middle_out(s: &str) -> String {
    let n = s.chars().count();
    if n <= MAX {
        return s.to_string();
    }
    let head: String = s.chars().take(MAX / 3).collect();
    let tail: String = s.chars().skip(n - MAX * 2 / 3).collect();
    format!("{head}\n[... {} characters left out ...]\n{tail}", n - MAX)
}

impl Job {
    /// Text for the model, or why it did not work.
    pub fn run(&self, cwd: &Path, stop: &Arc<AtomicBool>) -> Result<String, String> {
        let ignored = |dir: &Path| {
            let git = GlobSet::from_map(&json!({"**/.git": true, "**/node_modules": true, "**/target": true}));
            git.merge(gitignore(if dir.starts_with(cwd) { cwd } else { dir }))
        };
        match self {
            Job::Read { path, from, count } => {
                let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                if rustide_files::looks_binary(&bytes) {
                    return Err("this is not a text file".into());
                }
                let (text, _) = rustide_files::decode(&bytes);
                let total = text.lines().count();
                let mut out = String::new();
                for (i, l) in text.lines().enumerate().skip(from - 1).take(*count) {
                    out.push_str(&format!("{}\t{}\n", i + 1, clip(l, 2000)));
                    if out.len() > MAX * 2 {
                        out.push_str(&format!("[cut here; the file has {total} lines]\n"));
                        break;
                    }
                }
                Ok(if out.is_empty() { format!("[nothing there; the file has {total} lines]") } else { out })
            }
            Job::List { dir, glob } => {
                if !dir.is_dir() {
                    return Err("the folder does not exist".into());
                }
                let only = (!glob.is_empty()).then(|| GlobSet::from_map(&json!({glob.as_str(): true, format!("**/{glob}"): true})));
                let all = list_files(dir, &ignored(dir), 20_000);
                let names: Vec<String> = all
                    .iter()
                    .filter(|p| only.as_ref().is_none_or(|g| g.is_match(&rel_path(dir, p))))
                    .map(|p| short_path(&p.to_string_lossy(), cwd).replace('\\', "/"))
                    .collect();
                let more = names.len().saturating_sub(500);
                let mut out = names.iter().take(500).cloned().collect::<Vec<_>>().join("\n");
                if more > 0 {
                    out.push_str(&format!("\n[and {more} more]"));
                }
                Ok(if out.is_empty() { "[no files]".into() } else { out })
            }
            Job::Search { dir, q } => {
                let mut out = String::new();
                let (_, _, cut) = search(dir, q, &ignored(dir), stop.clone(), |f| {
                    if f.path.file_name().is_some_and(|n| private(&n.to_string_lossy())) {
                        return;
                    }
                    let name = short_path(&f.path.to_string_lossy(), cwd).replace('\\', "/");
                    let mut last = usize::MAX;
                    for m in &f.matches {
                        if m.line != last {
                            out.push_str(&format!("{name}:{}: {}\n", m.line + 1, m.text.trim_end()));
                        }
                        last = m.line;
                    }
                });
                if cut {
                    out.push_str("[more results were left out]\n");
                }
                Ok(if out.is_empty() { "[nothing found]".into() } else { clip(&out, MAX) })
            }
            Job::Write { path, before, after } => {
                let now = match std::fs::read(path) {
                    Ok(b) => Some(b),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(e.to_string()),
                };
                if now.as_deref() != before.as_ref().map(|b| b.as_bytes()) {
                    return Err("the file changed meanwhile; read it again".into());
                }
                if let Some(d) = path.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                std::fs::write(path, after).map_err(|e| e.to_string())?;
                Ok("done".into())
            }
            Job::Run { line, secs } => command(line, *secs, cwd, stop),
        }
    }
}

fn command(line: &str, secs: u64, cwd: &Path, stop: &AtomicBool) -> Result<String, String> {
    rustide_rpc::ssh::settle(cwd);
    let mut c = if let Some(at) = remote::place(cwd) {
        // Ending `wsl.exe` or `ssh` does not end what runs there: the end of its input tells it to stop.
        let guard = "exec 3<&0; sh -c \"$1\" </dev/null 3<&- & p=$!; (cat <&3 >/dev/null; kill -s TERM -- -$$) 2>/dev/null & w=$!; wait $p; r=$?; kill $w 2>/dev/null; exit $r";
        // By SSH, or in a container, each command already has a session of its own.
        let own: &[&str] = if at.host.link().is_some() { &[] } else { &["setsid", "-w"] };
        remote::command(&at, true, &[], &[own, &["sh", "-c", guard, "sh", line]].concat())
    } else if cfg!(windows) {
        let mut c = Command::new("powershell");
        let full = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'; {line}\nexit $LASTEXITCODE");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &full]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", line]);
        c
    };
    if remote::place(cwd).is_some() {
        c.stdin(Stdio::piped());
    } else {
        c.current_dir(cwd).stdin(Stdio::null());
    }
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    rustide_rpc::no_console_window(&mut c);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let out: Arc<Mutex<Vec<u8>>> = Default::default();
    let pipes: [Box<dyn Read + Send>; 2] = [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
    let readers = pipes.map(|mut p| {
        let out = out.clone();
        std::thread::spawn(move || {
            let mut b = [0u8; 8192];
            while let Ok(n @ 1..) = p.read(&mut b) {
                let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
                o.extend_from_slice(&b[..n]);
                // A program that never stops printing does not fill the memory.
                if o.len() > 8_000_000 {
                    o.drain(1_000_000..4_000_000);
                }
            }
        })
    });
    let until = Instant::now() + Duration::from_secs(secs);
    let end = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Err(e) => break Err(e.to_string()),
            Ok(None) if stop.load(Ordering::Relaxed) => break Err("the user stopped it".to_string()),
            Ok(None) if Instant::now() > until => break Err(format!("ended after {secs} seconds")),
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
        }
    };
    if end.is_err() {
        rustide_rpc::end_tree(child, true);
    }
    // Something it left running may hold the output open.
    let until = Instant::now() + Duration::from_secs(1);
    while readers.iter().any(|r| !r.is_finished()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    // What it wrote is seen by who asked.
    rustide_rpc::ssh::settle(cwd);
    let text = middle_out(String::from_utf8_lossy(&out.lock().unwrap_or_else(|e| e.into_inner())).trim_end());
    match end {
        Ok(s) if s.success() => Ok(if text.is_empty() { "[no output]".into() } else { text }),
        Ok(s) => Err(format!("{text}\n[exit code {}]", s.code().unwrap_or(-1)).trim_start().to_string()),
        Err(why) => Err(format!("{text}\n[{why}]").trim_start().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a real Linux: `RUSTIDE_WSL=Ubuntu cargo test -- --ignored wsl`.
    #[test]
    #[ignore]
    fn wsl_commands_run_and_stop_in_linux() {
        let distro = std::env::var("RUSTIDE_WSL").unwrap();
        let d = remote::Host::Wsl(distro).local("/tmp");
        assert_eq!(command("pwd; uname -s; cat", 60, &d, &Default::default()).unwrap(), "/tmp\nLinux");
        assert!(command("exit 3", 60, &d, &Default::default()).unwrap_err().contains("exit code 3"));
        let t = Instant::now();
        assert!(command("echo antes; sleep 4321; echo depois", 2, &d, &Default::default()).unwrap_err().starts_with("antes"));
        assert!(t.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_secs(1));
        let left = command("ps -eo args | grep '[s]leep 4321' || echo nada", 60, &d, &Default::default()).unwrap();
        assert_eq!(left, "nada");
        let p = plan("1", "write_file", &json!({"path": "/tmp/rustide-ia.txt", "content": "oi"}), &d).unwrap();
        assert!(p.plain, "a Linux path of the folder is inside it");
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rustide-tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn go(name: &str, args: Value, d: &Path) -> Result<String, String> {
        plan("1", name, &args, d)?.job.run(d, &Default::default())
    }

    #[test]
    fn files_are_read_searched_and_changed() {
        let d = dir("files");
        std::fs::write(d.join("a.rs"), "fn oi() {}\r\nfn tchau() {}\r\n").unwrap();
        std::fs::write(d.join(".env"), "TOKEN=oi").unwrap();
        assert_eq!(go("read_file", json!({"path": "a.rs", "offset": 2}), &d).unwrap(), "2\tfn tchau() {}\n");
        assert_eq!(go("search", json!({"pattern": "oi"}), &d).unwrap(), "a.rs:1: fn oi() {}\n", "private files are left out");
        assert_eq!(go("list_files", json!({"glob": "*.rs"}), &d).unwrap(), "a.rs");
        let p = plan("1", "edit_file", &json!({"path": "a.rs", "old_text": "{}\nfn tchau", "new_text": "{}\nfn ate"}), &d).unwrap();
        assert_eq!((p.plain, p.tool.diff.as_str()), (true, "-fn tchau() {}\n+fn ate() {}\n"));
        p.job.run(&d, &Default::default()).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("a.rs")).unwrap(), "fn oi() {}\r\nfn ate() {}\r\n", "the line ends stay");
        assert!(p.job.run(&d, &Default::default()).unwrap_err().contains("changed meanwhile"));
        assert!(go("edit_file", json!({"path": "a.rs", "old_text": "fn", "new_text": "x"}), &d).unwrap_err().contains("2 times"));
        go("write_file", json!({"path": "sub/novo.txt", "content": "x"}), &d).unwrap();
        assert!(d.join("sub/novo.txt").is_file());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn what_leaves_the_folder_is_not_plain() {
        let d = dir("limits");
        let plain = |name: &str, path: &str| plan("1", name, &json!({"path": path, "content": "x"}), &d).unwrap().plain;
        assert!(plain("read_file", "a.rs") && plain("write_file", "x/../b.rs"));
        for p in ["../fora.txt", ".env", "x/../../fora.txt"] {
            assert!(!plain("read_file", p), "{p}");
        }
        for p in ["../fora.txt", ".git/hooks/pre-commit", ".vscode/tasks.json", &std::env::temp_dir().join("x").to_string_lossy()] {
            assert!(!plain("write_file", p), "{p}");
        }
        assert!(!plan("1", "run_command", &json!({"command": "ls"}), &d).unwrap().plain);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn commands_end_in_time_and_tell_how_it_went() {
        let d = dir("run");
        assert_eq!(go("run_command", json!({"command": "echo ação"}), &d).unwrap(), "ação");
        assert!(go("run_command", json!({"command": "exit 3"}), &d).unwrap_err().contains("exit code 3"));
        let wait = if cfg!(windows) { "Start-Sleep 30" } else { "sleep 30" };
        let t = Instant::now();
        assert!(go("run_command", json!({"command": wait, "timeout": 1}), &d).unwrap_err().contains("after 1 seconds"));
        assert!(t.elapsed() < Duration::from_secs(15));
        let _ = std::fs::remove_dir_all(d);
    }
}
