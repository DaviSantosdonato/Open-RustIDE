//! Starts the test programs and follows them.

use crate::find::slashes;
use crate::read::{real, unique, Reader};
use crate::{Hit, Kind, Test};
use rustide_rpc::remote;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Starts each line that our reporter for `node --test` writes.
pub const MARK: &str = "\u{1}rustide:";
const NODE_REPORTER: &str = "data:text/javascript,export default async function*(s){for await(const {type:t,data:d} of s){if(t!=='test:start'%26%26t!=='test:pass'%26%26t!=='test:fail'){if(t==='test:stdout'||t==='test:stderr')yield d.message;continue}if(t!=='test:start'%26%26d.details?.type==='suite'%26%26d.details?.error?.failureType==='subtestsFailed')continue;const e=d.details?.error,c=e?.cause;yield '%5Cx01rustide:'+JSON.stringify({type:t,name:d.name,nesting:d.nesting,file:d.file,line:d.line,skip:d.skip!==undefined||d.todo!==undefined,ms:d.details?.duration_ms,message:e?String(c?.stack??c?.message??c??e.message):''})+'%5Cn'}}";
/// Most tests named in one command: Windows limits how long it may be.
const MOST: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub kind: Kind,
    pub dir: PathBuf,
    pub program: String,
    pub args: Vec<String>,
    /// Where vitest leaves its report.
    report: Option<PathBuf>,
}

#[derive(Debug)]
pub enum Event {
    Line(String),
    Hit(Hit),
    /// A program ended; the text says what went wrong other than failed tests.
    End(Result<(), Trouble>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// The program could not be started.
    Start(String),
    /// The code did not compile or load.
    Broken,
    /// It ended with an error and no test failed.
    Code(i32),
    Stopped,
}

/// What a Rust test is compiled into.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    /// The library or a program, with the tests in `src`.
    Unit,
    /// A file in `tests`.
    Test(String),
    /// Shared by the files in `tests`.
    Shared,
}

impl Target {
    pub fn accepts(&self, ran: &Target) -> bool {
        self == ran || (*self == Target::Shared && matches!(ran, Target::Test(_)))
    }
}

/// The target of a file, by its path inside the package.
pub fn target_of(rel: &Path) -> Target {
    let p: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    match p.as_slice() {
        [t, f] if t == "tests" => Target::Test(f.trim_end_matches(".rs").into()),
        [t, _, f] if t == "tests" && f == "mod.rs" => Target::Shared,
        [t, d, ..] if t == "tests" => Target::Test(d.clone()),
        _ => Target::Unit,
    }
}

/// A title as a regular expression, with its placeholders taking anything.
pub fn title_pattern(title: &str) -> String {
    static HOLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\$\{[^}]*\}|\$[A-Za-z_][\w.]*|%[sdifjopc#$]").unwrap());
    let (mut out, mut from) = (String::new(), 0);
    for m in HOLE.find_iter(title) {
        out.push_str(&escape(&title[from..m.start()]));
        out.push_str(".*");
        from = m.end();
    }
    out + &escape(&title[from..])
}

/// Escapes for the regular expressions of Rust, Go and JavaScript alike.
fn escape(s: &str) -> String {
    s.chars().flat_map(|c| if r"\^$.|?*+()[]{}/".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

/// The Python of a project: its virtual environment, or the system's.
pub fn python(dir: &Path) -> String {
    let inside = remote::place(dir);
    let exe = if cfg!(windows) && inside.is_none() { "Scripts/python.exe" } else { "bin/python" };
    for d in dir.ancestors().take(4) {
        for v in [".venv", "venv"] {
            let p = d.join(v).join(exe);
            // A link of Linux does not open from Windows; what is beside it does.
            if p.is_file() || (inside.is_some() && remote::exists(&d.join(v).join("pyvenv.cfg")) && !d.join(v).join("Scripts").is_dir()) {
                return remote::place(&p).map_or_else(|| p.to_string_lossy().into_owned(), |x| x.path);
            }
        }
    }
    if cfg!(windows) && inside.is_none() { "python" } else { "python3" }.into()
}

/// A program of the project's `node_modules`, as `node` opens it.
fn node_script(dir: &Path, script: &str) -> Option<String> {
    let p = dir.ancestors().map(|d| d.join("node_modules").join(script)).find(|p| remote::exists(p))?;
    Some(remote::place(&p).map_or_else(|| p.to_string_lossy().into_owned(), |x| x.path))
}

fn cargo_flags(dir: &Path, tests: &[&Test]) -> Vec<String> {
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
    let mut out = Vec::new();
    for t in unique(tests.iter().map(|t| format!("{:?}", target_of(t.file.strip_prefix(dir).unwrap_or(&t.file))))) {
        match t.strip_prefix("Test(\"").and_then(|t| t.strip_suffix("\")")) {
            Some(name) => out.extend(["--test".into(), name.into()]),
            None if t == "Shared" => out.push("--tests".into()),
            None => {
                if dir.join("src/lib.rs").is_file() || manifest.contains("[lib]") {
                    out.push("--lib".into());
                }
                if dir.join("src/main.rs").is_file() || dir.join("src/bin").is_dir() || manifest.contains("[[bin]]") {
                    out.push("--bins".into());
                }
            }
        }
    }
    out
}

/// The commands that run these tests, given by their place in `all`.
pub fn plan(all: &[Test], pick: &[usize]) -> Vec<Job> {
    let everything = pick.len() == all.len();
    let alone = pick.len() == 1;
    let mut groups: Vec<(Kind, PathBuf, Vec<&Test>)> = Vec::new();
    for t in pick.iter().map(|i| &all[*i]) {
        let dir = if t.kind == Kind::Cargo && everything { &t.root } else { &t.dir };
        match groups.iter_mut().find(|g| g.0 == t.kind && g.1 == *dir) {
            Some(g) => g.2.push(t),
            None => groups.push((t.kind, dir.clone(), vec![t])),
        }
    }
    let mut jobs = Vec::new();
    for (kind, dir, tests) in groups {
        let mut job =
            |program: &str, args: Vec<String>, report: Option<PathBuf>| jobs.push(Job { kind, dir: dir.clone(), program: program.into(), args, report });
        let strs = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Whether every test of a file was asked for.
        let whole = |f: &Path| all.iter().filter(|t| t.file == f).count() == tests.iter().filter(|t| t.file == f).count();
        let rel = |f: &Path| slashes(f.strip_prefix(&dir).unwrap_or(f));
        let mut files: Vec<&Path> = tests.iter().map(|t| t.file.as_path()).collect();
        files.dedup();
        match kind {
            Kind::Cargo => {
                let base = strs(&["test", "--no-fail-fast", "--message-format=json"]);
                if everything {
                    job("cargo", [base, strs(&["--workspace", "--tests"])].concat(), None);
                    continue;
                }
                for some in tests.chunks(MOST) {
                    let names = some.iter().map(|t| t.name.clone());
                    let exact = if alone { strs(&["--", "--include-ignored", "--exact"]) } else { strs(&["--", "--exact"]) };
                    job("cargo", base.iter().cloned().chain(cargo_flags(&dir, some)).chain(exact).chain(names).collect(), None);
                }
            }
            Kind::Pytest => {
                let base = strs(&["-m", "pytest", "-v", "--tb=short", "--color=no", "--rootdir=."]);
                let names = unique(tests.iter().map(|t| if whole(&t.file) { rel(&t.file) } else { t.name.clone() }));
                for some in names.chunks(MOST) {
                    job(&python(&dir), base.iter().chain(some).cloned().collect(), None);
                }
            }
            Kind::Unittest => {
                let module = |t: &Test| rel(&t.file).trim_end_matches(".py").replace('/', ".");
                let names = unique(tests.iter().map(|t| if whole(&t.file) { module(t) } else { t.name.clone() }));
                for some in names.chunks(MOST) {
                    job(&python(&dir), strs(&["-m", "unittest", "-v"]).iter().chain(some).cloned().collect(), None);
                }
            }
            Kind::Go => {
                if everything {
                    job("go", strs(&["test", "-json", "./..."]), None);
                    continue;
                }
                // By package: the same name may be in two.
                for p in unique(files.iter().filter_map(|f| f.parent()).map(rel)) {
                    let names: Vec<&str> = tests.iter().filter(|t| t.file.parent().is_some_and(|x| rel(x) == p)).map(|t| t.name.as_str()).collect();
                    for some in names.chunks(MOST) {
                        job("go", vec!["test".into(), "-json".into(), "-run".into(), format!("^({})$", some.join("|")), format!("./{p}")], None);
                    }
                }
            }
            Kind::Vitest | Kind::Jest | Kind::Node => {
                let (full, part): (Vec<&Path>, Vec<&Path>) = files.iter().partition(|f| whole(f));
                let runs = full.chunks(MOST).map(|c| (c.to_vec(), None)).chain(part.iter().map(|f| {
                    let of: Vec<&&Test> = tests.iter().filter(|t| t.file == *f).collect();
                    (vec![*f], Some(of))
                }));
                for (files, only) in runs {
                    let names = files.iter().map(|f| rel(f));
                    let pattern = |by: &dyn Fn(&Test) -> String| only.as_ref().map(|o| format!("^(?:{})$", unique(o.iter().map(|t| by(t))).join("|")));
                    // Newer versions of vitest put `>` between the groups.
                    let between = if kind == Kind::Vitest { "(?: >)? " } else { " " };
                    let titles = pattern(&|t| t.path.iter().map(|p| title_pattern(p)).collect::<Vec<_>>().join(between));
                    if kind == Kind::Node {
                        // Older versions compare only the title; newer ones, all of it.
                        let short = pattern(&|t| title_pattern(t.title()));
                        let filter = [titles, short].into_iter().flatten().map(|p| format!("--test-name-pattern={p}"));
                        job("node", strs(&["--test", &format!("--test-reporter={NODE_REPORTER}")]).into_iter().chain(filter).chain(names).collect(), None);
                        continue;
                    }
                    let filter = titles.map(|t| vec!["-t".to_string(), t]).unwrap_or_default();
                    if kind == Kind::Jest {
                        let script = node_script(&dir, "jest/bin/jest.js").unwrap_or_else(|| "node_modules/jest/bin/jest.js".into());
                        job(
                            "node",
                            strs(&[&script, "--json", "--testLocationInResults"])
                                .into_iter()
                                .chain(filter)
                                .chain(strs(&["--runTestsByPath"]))
                                .chain(names)
                                .collect(),
                            None,
                        );
                    } else {
                        let script = node_script(&dir, "vitest/vitest.mjs").unwrap_or_else(|| "node_modules/vitest/vitest.mjs".into());
                        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                        let own = format!(".rustide-testes-{}-{}.json", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
                        let place = dir.ancestors().map(|d| d.join("node_modules")).find(|d| remote::exists(d)).unwrap_or_else(|| dir.clone()).join(own);
                        let out = remote::place(&place).map_or_else(|| place.to_string_lossy().into_owned(), |x| x.path);
                        let base = strs(&[&script, "run", "--reporter=json", &format!("--outputFile={out}")]);
                        job("node", base.into_iter().chain(filter).chain(names).collect(), Some(place));
                    }
                }
            }
        }
    }
    jobs
}

/// Ending `wsl.exe` or `ssh` does not end what runs there: the end of its input tells it to stop.
const GUARD: &str =
    "exec 2>&1 3<&0; \"$@\" </dev/null 3<&- & p=$!; (cat <&3 >/dev/null; kill -s TERM -- -$$) 2>/dev/null & w=$!; wait $p; r=$?; kill $w 2>/dev/null; exit $r";

/// Runs one command to the end, telling what happens as it goes.
pub fn run(job: &Job, stop: &AtomicBool, mut tell: impl FnMut(Event)) {
    let mut reader = Reader::new(job.kind, &job.dir);
    let end = follow(job, stop, &mut |l| {
        let (hits, show) = reader.line(l);
        // The text first: the result may point at it.
        show.into_iter().for_each(|s| tell(Event::Line(s)));
        hits.into_iter().for_each(|h| tell(Event::Hit(h)));
    });
    if let Some(p) = &job.report {
        if let Ok(t) = remote::read(p) {
            remote::remove(p);
            reader.line(String::from_utf8_lossy(&t).trim()).0.into_iter().for_each(|h| tell(Event::Hit(h)));
        }
    }
    reader.end().into_iter().for_each(|h| tell(Event::Hit(h)));
    tell(Event::End(match end {
        Ok(_) if reader.broken => Err(Trouble::Broken),
        Ok(0) => Ok(()),
        Ok(_) if reader.any => Ok(()),
        Ok(c) => Err(Trouble::Code(c)),
        Err(t) => Err(t),
    }));
}

/// Runs the program and gives its lines, errors and all, in the order they were written.
fn follow(job: &Job, stop: &AtomicBool, each: &mut dyn FnMut(&str)) -> Result<i32, Trouble> {
    let fail = |e: std::io::Error| Trouble::Start(format!("{}: {e}", job.program));
    rustide_rpc::ssh::settle(&job.dir);
    let env = [("CARGO_TERM_COLOR", "never"), ("NO_COLOR", "1"), ("PYTHONUNBUFFERED", "1"), ("PYTHONIOENCODING", "utf-8")];
    let (pipe, write) = std::io::pipe().map_err(fail)?;
    let mut c = if let Some(at) = remote::place(&job.dir) {
        // By SSH, or in a container, each command already has a session of its own.
        let own: &[&str] = if at.host.link().is_some() { &[] } else { &["setsid", "-w"] };
        let program: Vec<&str> = own.iter().copied().chain(["sh", "-c", GUARD, "sh", &job.program]).chain(job.args.iter().map(String::as_str)).collect();
        let mut c = remote::command(&at, true, &env, &program);
        c.stdin(Stdio::piped());
        c
    } else {
        let mut c = Command::new(&job.program);
        c.args(&job.args).envs(env).current_dir(&job.dir).stdin(Stdio::null());
        c
    };
    // What the editor was started with must not change the tests.
    for v in ["FORCE_COLOR", "NODE_TEST_CONTEXT", "RUST_BACKTRACE"] {
        c.env_remove(v);
    }
    c.stdout(write.try_clone().map_err(fail)?).stderr(write);
    rustide_rpc::no_console_window(&mut c);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut child = c.spawn().map_err(fail)?;
    // It holds the writing end of the pipe.
    drop(c);
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        let mut r = BufReader::new(pipe);
        let mut buf = Vec::new();
        while matches!(r.read_until(b'\n', &mut buf), Ok(1..)) {
            let l = String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r']).to_string();
            if tx.send(l).is_err() {
                return;
            }
            buf.clear();
        }
    });
    let mut ended: Option<(i32, Instant)> = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            rustide_rpc::end_tree(child, true);
            return Err(Trouble::Stopped);
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(l) => each(&l),
            Err(RecvTimeoutError::Disconnected) => return Ok(child.wait().ok().and_then(|s| s.code()).unwrap_or(-1)),
            Err(RecvTimeoutError::Timeout) => match ended {
                // Something it left running may hold the output open.
                Some((code, t)) if t.elapsed() > Duration::from_secs(1) => return Ok(code),
                Some(_) => {}
                None => ended = child.try_wait().ok().flatten().map(|s| (s.code().unwrap_or(-1), Instant::now())),
            },
        }
    }
}

/// The debug configuration of one test, as in `launch.json`. Rust is compiled first, so this is
/// meant for a thread. `None`: this kind has no debugger here.
pub fn debug_launch(t: &Test, stop: &AtomicBool, mut tell: impl FnMut(String)) -> Option<Result<Value, Trouble>> {
    let title = t.title();
    match t.kind {
        Kind::Cargo => {
            let args = ["test", "--no-run", "--message-format=json"].map(String::from).into_iter().chain(cargo_flags(&t.dir, &[t])).collect();
            let job = Job { kind: t.kind, dir: t.dir.clone(), program: "cargo".into(), args, report: None };
            let mut reader = Reader::new(t.kind, &t.dir);
            let end = follow(&job, stop, &mut |l| reader.line(l).1.into_iter().for_each(&mut tell));
            if let Err(e) = end {
                return Some(Err(e));
            }
            let rel = t.file.strip_prefix(&t.dir).unwrap_or(&t.file);
            let roots = match target_of(rel) {
                Target::Test(n) => vec![format!("tests/{n}.rs"), format!("tests/{n}/main.rs")],
                _ if rel.starts_with("src/bin") => vec![slashes(rel)],
                _ => vec!["src/lib.rs".into(), "src/main.rs".into()],
            };
            let exe = roots.iter().find_map(|r| reader.executable(&t.dir.join(r)));
            Some(match exe {
                Some(e) => Ok(
                    json!({"type": "lldb", "request": "launch", "name": title, "program": real(&t.dir, e), "args": [t.name, "--exact", "--include-ignored", "--nocapture"], "cwd": t.dir}),
                ),
                None => Err(Trouble::Broken),
            })
        }
        Kind::Pytest | Kind::Unittest => {
            let (module, args) = if t.kind == Kind::Pytest { ("pytest", vec!["--rootdir=.", "-s", &t.name]) } else { ("unittest", vec!["-v", &t.name]) };
            Some(Ok(
                json!({"type": "debugpy", "request": "launch", "name": title, "module": module, "args": args, "cwd": t.dir, "python": python(&t.dir), "console": "internalConsole"}),
            ))
        }
        _ => None,
    }
}
