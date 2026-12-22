//! Folders in another computer, by SSH. The `ssh` of the system makes every connection, so its
//! settings file, keys, agent and known computers count as they do in a terminal.
//!
//! The files of a folder are copied to this computer (crate `rustide-remote` keeps both sides the
//! same) under [`root`], in the path they have there: `<root>/ana@exemplo.com/home/ana/loja`.
//! That path alone says which computer and folder it is ([`place`]).

use super::container;
use super::remote::{Host, Output, Place};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Setup {
    root: Option<PathBuf>,
    /// The program and the settings file to use instead of the usual ones.
    program: Option<PathBuf>,
    config: Option<PathBuf>,
    window: Option<ThreadId>,
}

static SETUP: LazyLock<RwLock<Setup>> = LazyLock::new(Default::default);

/// Where the copies are. Until this is set, no folder is taken as one of another computer.
pub fn set_root(root: &Path) {
    SETUP.write().unwrap().root = Some(root.to_path_buf());
}

pub fn root() -> Option<PathBuf> {
    SETUP.read().unwrap().root.clone()
}

pub fn set_program(program: Option<PathBuf>, config: Option<PathBuf>) {
    let mut s = SETUP.write().unwrap();
    (s.program, s.config) = (program, config);
}

/// The settings file of `ssh` in use.
pub fn config_file() -> Option<PathBuf> {
    let own = SETUP.read().unwrap().config.clone();
    own.or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| Path::new(&h).join(".ssh").join("config")))
}

/// Tells which thread draws the window. It never waits for a connection to be made: the questions
/// of `ssh` are answered in that same window.
pub fn window_thread() {
    SETUP.write().unwrap().window = Some(std::thread::current().id());
}

fn in_window() -> bool {
    SETUP.read().unwrap().window == Some(std::thread::current().id())
}

/// A name `ssh` accepts and that can also name a folder.
pub fn valid(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with(['-', '.', '@', ':'])
        && !host.ends_with(['.', '@', ':'])
        && host.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | ':' | '[' | ']' | '%'))
}

/// What a person types, `ssh ana@exemplo.com -p 2222` included, as the name used here.
pub fn typed(text: &str) -> Option<String> {
    let mut words = text.split_whitespace().peekable();
    words.next_if(|w| *w == "ssh");
    let (mut host, mut port) = (None, None);
    while let Some(w) = words.next() {
        match w {
            "-p" => port = Some(words.next()?.to_string()),
            _ if w.starts_with("-p") => port = Some(w[2..].to_string()),
            _ if w.starts_with('-') || host.is_some() => return None,
            _ => host = Some(w.strip_prefix("ssh://").unwrap_or(w).trim_end_matches('/').to_string()),
        }
    }
    let mut host = host?;
    if let Some(p) = port {
        p.parse::<u16>().ok()?;
        host = format!("{host}:{p}");
    }
    valid(&host).then_some(host)
}

/// The destination and the port in a name.
fn target(host: &str) -> (String, Option<&str>) {
    let (name, port) = match host.rsplit_once(':') {
        Some((n, p)) if p.parse::<u16>().is_ok() && (!n.contains(':') || n.ends_with(']')) => (n, Some(p)),
        _ => (host, None),
    };
    (name.replace(['[', ']'], ""), port)
}

/// `:` cannot be in the name of a folder of Windows, and `+` is never in one of these names.
fn folder_name(host: &str) -> String {
    host.replace(':', "+")
}

fn text(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn same(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\"))
    } else {
        a == b
    }
}

/// The computer and the path there of a folder or file that was copied from it.
pub fn place(p: &Path) -> Option<Place> {
    let setup = SETUP.read().unwrap();
    let (root, p) = (text(setup.root.as_ref()?), text(p));
    let rest = p.get(root.len()..).filter(|_| same(&p[..root.len()], &root))?;
    let sep: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let rest = rest.strip_prefix(sep)?;
    let (host, path) = rest.split_once(sep).unwrap_or((rest, ""));
    let host = host.replace('+', ":");
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path.to_string() };
    valid(&host).then(|| Place { host: Host::Ssh(host), path: format!("/{}", path.trim_matches('/')) })
}

pub fn to_local(host: &str, path: &str) -> PathBuf {
    let mut out = root().unwrap_or_default().join(folder_name(host));
    path.split('/').filter(|s| !s.is_empty()).for_each(|s| out.push(s));
    out
}

/// How every path of this computer begins here.
pub(crate) fn head(host: &str) -> Option<String> {
    root().map(|r| text(&r.join(folder_name(host))))
}

/// One word of a command line of there.
pub fn quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-=:,+@%".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

pub fn script(path: &str, env: &[(&str, &str)], program: &[&str]) -> String {
    format!("cd {} && {}", quote(path), words(env, program))
}

fn words(env: &[(&str, &str)], program: &[&str]) -> String {
    let mut w: Vec<String> = Vec::new();
    if !env.is_empty() {
        w.push("env".into());
        w.extend(env.iter().map(|(k, v)| format!("{k}={}", quote(v))));
    }
    w.extend(program.iter().map(|p| quote(p)));
    w.join(" ")
}

/// The program, its arguments and its variables for a connection that runs `script`.
pub struct Line {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

fn line(host: &str, terminal: bool, login: bool, script: &str) -> Line {
    if let Some(name) = container::of(host) {
        return container::line(name, terminal, login, script);
    }
    let setup = SETUP.read().unwrap();
    let program = setup.program.clone().unwrap_or_else(|| {
        // The one of Windows talks to its own agent; another may come first on the PATH.
        let own = std::env::var_os("SystemRoot").map(|r| Path::new(&r).join("System32").join("OpenSSH").join("ssh.exe"));
        own.filter(|p| p.is_file()).unwrap_or_else(|| super::resolve_program("ssh"))
    });
    let mut args: Vec<String> = Vec::new();
    if let Some(f) = &setup.config {
        args.extend(["-F".into(), f.to_string_lossy().into_owned()]);
    }
    args.push(if terminal { "-t" } else { "-T" }.into());
    let mut options = vec!["ConnectTimeout=20", "ServerAliveInterval=15", "ServerAliveCountMax=3", "RemoteCommand=none", "LogLevel=ERROR"];
    if !terminal {
        // The ports the person forwards belong to one connection, the one of the terminal.
        options.extend(["ClearAllForwardings=yes", "Compression=yes"]);
    }
    let env = ask::env(host);
    if env.is_empty() {
        options.push("BatchMode=yes");
    }
    options.iter().for_each(|o| args.extend(["-o".into(), o.to_string()]));
    let (name, port) = target(host);
    if let Some(p) = port {
        args.extend(["-p".into(), p.into()]);
    }
    // The shell of the person may not be a common one: `sh` reads the script.
    args.extend(["--".into(), name, format!("exec sh {} {}", if login { "-lc" } else { "-c" }, format_args!("'{}'", script.replace('\'', r"'\''")))]);
    Line { program, args, env }
}

/// The person's own shell in a folder of there, for a terminal.
pub fn shell(host: &str, path: &str) -> Line {
    if container::of(host).is_some() {
        return line(host, true, false, &container::shell(path));
    }
    let script = format!("cd {} 2>/dev/null; export COLORTERM=truecolor TERM_PROGRAM=open-rustide; exec \"${{SHELL:-sh}}\" -l", quote(path));
    line(host, true, false, &script)
}

fn connection(host: &str, login: bool, script: &str) -> Command {
    let l = line(host, false, login, script);
    let mut c = Command::new(l.program);
    c.args(l.args).envs(l.env);
    super::no_console_window(&mut c);
    c
}

/// A command with a connection of its own, for what runs for long.
pub fn command(host: &str, path: &str, login: bool, env: &[(&str, &str)], program: &[&str]) -> Command {
    connection(host, login, &format!("cd {} && exec {}", quote(path), words(env, program)))
}

/// Like [`run`], in a connection of its own: for what is large.
pub fn stream(host: &str, script: &str, input: &[u8]) -> io::Result<Output> {
    if in_window() {
        return Err(io::ErrorKind::NotConnected.into());
    }
    let o = super::remote::feed(&mut connection(host, false, script), input)?;
    // What `ssh` itself answers when it does not connect.
    if o.code == 255 || (o.code != 0 && container::of(host).is_some() && container::refused(&o.err)) {
        Err(io::Error::new(io::ErrorKind::NotConnected, reason(&o.err)))
    } else {
        Ok(o)
    }
}

/// Reads one script and its input a line each, runs it and says how it went, over and over. The
/// end of the input ends it, and what it kept goes with it.
const SERVER: &str = r#"umask 077
T=$(mktemp -d "${TMPDIR:-/tmp}/rustide.XXXXXX") || exit 1
trap 'rm -rf "$T"' EXIT
trap 'exit 1' HUP INT TERM
echo; echo rustide-pronto
while IFS= read -r s && IFS= read -r i; do
  printf %s "$s" | base64 -d >"$T/s"
  printf %s "$i" | base64 -d >"$T/i"
  (umask 022; exec sh "$T/s") <"$T/i" >"$T/o" 2>"$T/e"
  r=$?
  echo "$r" $(wc -c <"$T/o") $(wc -c <"$T/e")
  cat "$T/o" "$T/e"
done"#;

struct Link {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    rx: Receiver<io::Result<Output>>,
    used: Instant,
}

impl Drop for Link {
    fn drop(&mut self) {
        // The end of its input lets it clean up there; one that does not answer is ended.
        self.stdin = None;
        if let Some(mut c) = self.child.take() {
            std::thread::spawn(move || {
                let until = Instant::now() + Duration::from_secs(3);
                while Instant::now() < until {
                    if matches!(c.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }
}

/// The last lines `ssh` wrote are why it ended.
fn reason(err: &[u8]) -> String {
    let t = String::from_utf8_lossy(err);
    let lines: Vec<&str> = t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('@')).collect();
    lines[lines.len().saturating_sub(4)..].join("\n")
}

impl Link {
    fn open(host: &str) -> io::Result<Link> {
        // The variables of the login shell, PATH among them, stay for all that runs.
        let mut c = connection(host, true, SERVER);
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn()?;
        let (stdin, stdout, mut stderr) = (child.stdin.take(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let said: Arc<Mutex<Vec<u8>>> = Default::default();
        let keep = said.clone();
        let errors = std::thread::spawn(move || {
            let mut b = [0u8; 2048];
            while let Ok(n @ 1..) = stderr.read(&mut b) {
                let mut k = keep.lock().unwrap();
                k.extend_from_slice(&b[..n]);
                let extra = k.len().saturating_sub(16_000);
                k.drain(..extra);
            }
        });
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let e = loop {
                match answer(&mut r) {
                    Ok(o) => {
                        if tx.send(Ok(o)).is_err() {
                            return;
                        }
                    }
                    Err(e) => break e,
                }
            };
            let _ = errors.join();
            let why = reason(&said.lock().unwrap());
            let _ = tx.send(Err(io::Error::new(io::ErrorKind::NotConnected, if why.is_empty() { e.to_string() } else { why })));
        });
        let link = Link { child: Some(child), stdin, rx, used: Instant::now() };
        // Someone may be reading a question of `ssh`; it gives up by itself when nobody answers.
        link.rx.recv().unwrap_or_else(|_| Err(io::ErrorKind::NotConnected.into()))?;
        Ok(link)
    }

    fn run(&mut self, script: &str, input: &[u8], wait: Duration) -> io::Result<Output> {
        let mut l = base64(script.as_bytes());
        l.push('\n');
        l.push_str(&base64(input));
        l.push('\n');
        let w = self.stdin.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        if w.write_all(l.as_bytes()).and_then(|_| w.flush()).is_err() {
            // Why it ended comes from the reader.
            return self.rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| Err(io::ErrorKind::NotConnected.into()));
        }
        let r = match self.rx.recv_timeout(wait) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => Err(io::ErrorKind::TimedOut.into()),
            Err(RecvTimeoutError::Disconnected) => Err(io::ErrorKind::NotConnected.into()),
        };
        self.used = Instant::now();
        r
    }
}

/// One answer of [`SERVER`]; the first is the line that says it is ready, after whatever the
/// profile of the person prints.
fn answer(r: &mut impl BufRead) -> io::Result<Output> {
    loop {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if l.trim() == "rustide-pronto" {
            return Ok(Output::default());
        }
        let n: Vec<i64> = l.split_whitespace().map_while(|w| w.parse().ok()).collect();
        if let [code, out, err] = n[..] {
            let take = |r: &mut dyn BufRead, n: i64| {
                let mut b = Vec::new();
                r.take(n.max(0) as u64).read_to_end(&mut b)?;
                if b.len() as i64 == n {
                    Ok(b)
                } else {
                    Err(io::Error::from(io::ErrorKind::UnexpectedEof))
                }
            };
            return Ok(Output { code: code as i32, out: take(r, out)?, err: take(r, err)? });
        }
    }
}

#[derive(Default)]
struct Pool {
    /// Grows when the computer is let go: connections in use then are not kept.
    turn: u64,
    /// Connections made, in use or not.
    open: usize,
    idle: Vec<Link>,
    /// Programs already looked for there.
    programs: HashMap<String, (bool, Instant)>,
}

static POOLS: LazyLock<Mutex<HashMap<String, Pool>>> = LazyLock::new(Default::default);

/// Whether there is a connection ready to use.
pub fn connected(host: &str) -> bool {
    POOLS.lock().unwrap().get(host).is_some_and(|p| !p.idle.is_empty())
}

/// Closes the connections with a computer and forgets the passwords typed for it.
pub fn close(host: &str) {
    if let Some(p) = POOLS.lock().unwrap().get_mut(host) {
        p.turn += 1;
        p.open = 0;
        p.idle.clear();
        p.programs.clear();
    }
    ask::forget(host);
}

/// Runs a script there to the end, in a connection that stays open for the next ones. The window
/// only uses one that is already open, and does not wait long for it.
pub fn run(host: &str, script: &str, input: &[u8]) -> io::Result<Output> {
    let window = in_window();
    let until = Instant::now() + Duration::from_secs(4);
    let (turn, idle) = loop {
        let mut pools = POOLS.lock().unwrap();
        let p = pools.entry(host.to_string()).or_default();
        let link = p.idle.pop();
        if link.is_some() || !window || p.open == 0 || Instant::now() > until {
            break (p.turn, link);
        }
        // All of them are busy for a moment.
        drop(pools);
        std::thread::sleep(Duration::from_millis(5));
    };
    // Counted while it lasts, whatever way it ends.
    let gone = || {
        if let Some(p) = POOLS.lock().unwrap().get_mut(host).filter(|p| p.turn == turn) {
            p.open = p.open.saturating_sub(1);
        }
    };
    let open = || {
        let l = Link::open(host)?;
        if let Some(p) = POOLS.lock().unwrap().get_mut(host).filter(|p| p.turn == turn) {
            p.open += 1;
        }
        Ok::<_, io::Error>(l)
    };
    let mut link = match idle {
        Some(mut l) if !window && l.used.elapsed() > Duration::from_secs(20) => match l.run("", &[], Duration::from_secs(10)) {
            Ok(_) => l,
            // The network changed or this computer slept.
            Err(_) => {
                gone();
                open()?
            }
        },
        Some(l) => l,
        None if window => return Err(io::ErrorKind::NotConnected.into()),
        None => open()?,
    };
    let r = link.run(script, input, if window { Duration::from_secs(5) } else { Duration::from_secs(900) });
    if r.is_ok() {
        let mut pools = POOLS.lock().unwrap();
        let p = pools.entry(host.to_string()).or_default();
        if p.turn == turn && p.idle.len() < 3 {
            p.idle.push(link);
            return r;
        }
    }
    gone();
    r
}

/// Whether a program is on the PATH there. A yes is remembered, a no for a while.
pub fn has(host: &str, program: &str) -> bool {
    if let Some((yes, at)) = POOLS.lock().unwrap().get(host).and_then(|p| p.programs.get(program)) {
        if *yes || at.elapsed() < Duration::from_secs(30) {
            return *yes;
        }
    }
    let Ok(o) = run(host, &format!("command -v {} >/dev/null", quote(program)), &[]) else {
        // Nobody answered: trying it tells more than saying that it is not there.
        return true;
    };
    let yes = o.code == 0;
    if let Some(p) = POOLS.lock().unwrap().get_mut(host) {
        p.programs.insert(program.into(), (yes, Instant::now()));
    }
    yes
}

/// The home folder of the person there. Makes the connection when there is none.
pub fn home(host: &str) -> io::Result<String> {
    let o = run(host, "printf %s \"$HOME\"", &[])?;
    let h = String::from_utf8_lossy(&o.out).into_owned();
    if h.starts_with('/') {
        Ok(h)
    } else {
        Err(io::Error::other(reason(&o.err)))
    }
}

/// The path of a folder of there without links in the way, and the folders inside it, hidden
/// ones last.
pub fn folders(host: &str, path: &str) -> io::Result<(String, Vec<String>)> {
    let list = "pwd -P | tr '\\n' '\\0'; for d in * .*; do case $d in .|..) ;; *) [ -d \"$d\" ] && printf '%s\\0' \"$d\";; esac; done; true";
    let o = run(host, &format!("cd {} && {{ {list}; }}", quote(path)), &[])?;
    if o.code != 0 {
        return Err(io::Error::other(reason(&o.err)));
    }
    let t = String::from_utf8_lossy(&o.out);
    let mut names = t.split('\0').filter(|s| !s.is_empty()).map(String::from);
    let real = names.next().filter(|p| p.starts_with('/')).ok_or_else(|| io::Error::other(reason(&o.err)))?;
    Ok((real, names.collect()))
}

/// The computers named in the settings file of `ssh`, with the files it includes.
pub fn hosts() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(f) = config_file() {
        read_hosts(&f, &mut out, 0);
    }
    out
}

fn read_hosts(file: &Path, out: &mut Vec<String>, depth: u8) {
    let Ok(t) = std::fs::read_to_string(file) else { return };
    for l in t.lines() {
        let l = l.trim();
        let Some((key, rest)) = l.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
        let words = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=').split_whitespace().map(|w| w.trim_matches('"'));
        if key.eq_ignore_ascii_case("host") {
            for w in words.take_while(|w| !w.starts_with('#')) {
                if !w.contains(['*', '?', '!']) && valid(w) && !out.iter().any(|h| h == w) {
                    out.push(w.to_string());
                }
            }
        } else if key.eq_ignore_ascii_case("include") && depth < 4 {
            for w in words {
                let base = file.parent().unwrap_or(Path::new(""));
                let p = match w.strip_prefix("~/") {
                    Some(r) => base.parent().unwrap_or(base).join(r),
                    None => base.join(w),
                };
                // `config.d/*`, the only pattern in common use.
                if p.file_name().is_some_and(|n| n == "*") {
                    let mut all: Vec<PathBuf> = std::fs::read_dir(p.parent().unwrap_or(base)).into_iter().flatten().flatten().map(|e| e.path()).collect();
                    all.sort();
                    all.iter().for_each(|f| read_hosts(f, out, depth + 1));
                } else {
                    read_hosts(&p, out, depth + 1);
                }
            }
        }
    }
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

// ----- what the copies and the rest of the editor tell each other --------------------------

/// Something the person did to a file here that has to happen there too. A file that is only
/// missing from the copy is never deleted there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Move {
    Gone(PathBuf),
    To(PathBuf, PathBuf),
}

type Settle = Arc<dyn Fn(&Path) + Send + Sync>;
static MOVES: Mutex<Vec<Move>> = Mutex::new(Vec::new());
static SETTLE: Mutex<Option<Settle>> = Mutex::new(None);

/// Held while a file is deleted or gets a new name here and that is told with [`removed`] or
/// [`renamed`], so that the copy never sees one without the other.
pub fn moving() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether something was done to the files of this folder and not taken yet.
pub fn has_moves(root: &Path) -> bool {
    MOVES.lock().unwrap().iter().any(|m| matches!(m, Move::Gone(a) | Move::To(a, _) if a.starts_with(root)))
}

/// A file or folder was deleted here by the person.
pub fn removed(p: &Path) {
    if place(p).is_some() {
        MOVES.lock().unwrap().push(Move::Gone(p.to_path_buf()));
    }
}

pub fn renamed(from: &Path, to: &Path) {
    match (place(from), place(to)) {
        (Some(a), Some(b)) if a.host == b.host => MOVES.lock().unwrap().push(Move::To(from.to_path_buf(), to.to_path_buf())),
        (Some(_), _) => removed(from),
        _ => {}
    }
}

pub fn take_moves() -> Vec<Move> {
    std::mem::take(&mut MOVES.lock().unwrap())
}

/// How to wait until both sides are the same.
pub fn set_settle(f: Option<Settle>) {
    *SETTLE.lock().unwrap() = f;
}

/// Before a program of there reads the files, and after it changed them: waits until both sides
/// are the same. Returns at once for other folders.
pub fn settle(dir: &Path) {
    if place(dir).is_some() {
        let f = SETTLE.lock().unwrap().clone();
        if let Some(f) = f {
            f(dir);
        }
    }
}

// ----- the questions of ssh ------------------------------------------------------------------

/// `ssh` asks for passwords, and whether to trust a computer it never saw, through a program:
/// this same one, started with [`ask::VAR`], which brings the question to the window.
pub mod ask {
    use super::*;
    use serde_json::{json, Value};

    /// Port, secret, connection and computer.
    pub const VAR: &str = "RUSTIDE_SSH_ASK";

    pub struct Question {
        pub host: String,
        pub text: String,
        /// The answer given before was not accepted.
        pub again: bool,
        reply: Sender<Option<String>>,
    }

    impl Question {
        /// A yes or no about the identity of the computer; the others are secrets.
        pub fn is_trust(&self) -> bool {
            self.text.contains("(yes/no")
        }

        /// `None` gives up on the connection.
        pub fn answer(self, a: Option<String>) {
            if let Some(a) = a.as_ref().filter(|_| kept(&self.text)) {
                SECRETS.lock().unwrap().insert((self.host.clone(), self.text.clone()), a.clone());
            }
            let _ = self.reply.send(a);
        }
    }

    /// Codes that work only once are asked every time.
    fn kept(text: &str) -> bool {
        let t = text.to_lowercase();
        t.contains("password") || t.contains("passphrase")
    }

    struct Asker {
        exe: PathBuf,
        port: u16,
        token: String,
    }

    static ASKER: RwLock<Option<Asker>> = RwLock::new(None);
    static QUESTIONS: Mutex<VecDeque<Question>> = Mutex::new(VecDeque::new());
    /// Only in memory, until the computer is let go or the editor closes.
    static SECRETS: LazyLock<Mutex<HashMap<(String, String), String>>> = LazyLock::new(Default::default);
    /// Which connections already got the answer that was kept.
    static USED: LazyLock<Mutex<HashSet<(String, String)>>> = LazyLock::new(Default::default);

    /// Starts taking questions; `exe` is the program that carries them. `wake` is called when
    /// there is one to show.
    pub fn start(exe: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> io::Result<()> {
        use std::hash::{BuildHasher, Hasher};
        let l = TcpListener::bind(("127.0.0.1", 0))?;
        let port = l.local_addr()?.port();
        // Each state has keys of its own, from the system's source of random numbers.
        let token: String = (0..4).map(|_| format!("{:016x}", std::hash::RandomState::new().build_hasher().finish())).collect();
        *ASKER.write().unwrap() = Some(Asker { exe, port, token: token.clone() });
        let wake = Arc::new(wake);
        std::thread::Builder::new().name("ssh-ask".into()).spawn(move || {
            for s in l.incoming().flatten() {
                let (token, wake) = (token.clone(), wake.clone());
                std::thread::spawn(move || {
                    let _ = take(s, &token, &*wake);
                });
            }
        })?;
        Ok(())
    }

    fn take(mut s: TcpStream, token: &str, wake: &(impl Fn() + ?Sized)) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut l = String::new();
        BufReader::new((&s).take(100_000)).read_line(&mut l)?;
        let v: Value = serde_json::from_str(&l).unwrap_or(Value::Null);
        let field = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        if field("token") != token {
            return Ok(());
        }
        let (host, text) = (field("host"), field("text"));
        // Each connection gets the kept answer once: asked again, it was wrong.
        let again = !USED.lock().unwrap().insert((field("connection"), text.clone()));
        let key = (host.clone(), text.clone());
        let known = if again { SECRETS.lock().unwrap().remove(&key).and(None) } else { SECRETS.lock().unwrap().get(&key).cloned() };
        let answer = known.or_else(|| {
            let (reply, rx) = channel();
            QUESTIONS.lock().unwrap().push_back(Question { host, text, again, reply });
            wake();
            rx.recv().ok().flatten()
        });
        writeln!(s, "{}", json!({ "answer": answer }))
    }

    /// The next question to show, if there is one. One already answered meanwhile, for another
    /// connection, does not come again.
    pub fn next() -> Option<Question> {
        loop {
            let q = QUESTIONS.lock().unwrap().pop_front()?;
            let known = SECRETS.lock().unwrap().get(&(q.host.clone(), q.text.clone())).cloned();
            match known.filter(|_| !q.again) {
                Some(a) => q.answer(Some(a)),
                None => return Some(q),
            }
        }
    }

    /// Gives up on what is waiting for this computer.
    pub fn cancel(host: &str) {
        QUESTIONS.lock().unwrap().retain(|q| q.host != host);
    }

    pub(super) fn forget(host: &str) {
        SECRETS.lock().unwrap().retain(|k, _| k.0 != host);
        cancel(host);
    }

    pub(super) fn env(host: &str) -> Vec<(String, String)> {
        static N: AtomicU64 = AtomicU64::new(1);
        let a = ASKER.read().unwrap();
        let Some(a) = a.as_ref() else { return Vec::new() };
        let mut v = vec![
            ("SSH_ASKPASS".to_string(), a.exe.to_string_lossy().into_owned()),
            ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
            (VAR.into(), format!("{} {} {} {host}", a.port, a.token, N.fetch_add(1, Ordering::Relaxed))),
        ];
        // Versions before 8.4 only ask through a program where there is a screen.
        if std::env::var_os("DISPLAY").is_none() && !cfg!(windows) {
            v.push(("DISPLAY".into(), ":0".into()));
        }
        v
    }

    /// The other end: takes the question of `ssh` to the window and prints the answer. Gives the
    /// exit code, or `None` when this program was not started for that.
    pub fn helper() -> Option<i32> {
        let var = std::env::var(VAR).ok()?;
        let text = std::env::args().nth(1)?;
        let mut w = var.splitn(4, ' ');
        let (port, token, connection, host) = (w.next()?.parse::<u16>().ok()?, w.next()?, w.next()?, w.next()?);
        let ask = || -> io::Result<Option<String>> {
            let mut s = TcpStream::connect(("127.0.0.1", port))?;
            writeln!(s, "{}", json!({"token": token, "connection": connection, "host": host, "text": text}))?;
            let mut l = String::new();
            BufReader::new(s).read_line(&mut l)?;
            Ok(serde_json::from_str::<Value>(&l).ok().and_then(|v| v["answer"].as_str().map(String::from)))
        };
        Some(match ask() {
            Ok(Some(a)) => i32::from(writeln!(io::stdout(), "{a}").is_err()),
            _ => 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_people_type() {
        for (t, want) in [
            ("ana@exemplo.com", Some("ana@exemplo.com")),
            (" ssh ana@exemplo.com -p 2222 ", Some("ana@exemplo.com:2222")),
            ("ssh -p22 casa", Some("casa:22")),
            ("ssh://ana@casa/", Some("ana@casa")),
            ("ana@[::1]:22", Some("ana@[::1]:22")),
            ("-oProxyCommand=x", None),
            ("casa; rm x", None),
            ("casa -p porta", None),
            ("../casa", None),
            ("", None),
        ] {
            assert_eq!(typed(t).as_deref(), want, "{t}");
        }
        assert_eq!(target("ana@casa:22"), ("ana@casa".into(), Some("22")));
        assert_eq!(target("[::1]:22"), ("::1".into(), Some("22")));
        assert_eq!(target("fe80::1"), ("fe80::1".into(), None));
    }

    #[test]
    fn the_path_of_a_copy_says_where_it_is() {
        let root = std::env::temp_dir().join("rustide-ssh-lugar");
        set_root(&root);
        let host = Host::Ssh("ana@casa:22".into());
        let p = host.local("/home/ana/a b/x.rs");
        assert!(p.starts_with(root.join("ana@casa+22")));
        assert_eq!(place(&p), Some(Place { host: host.clone(), path: "/home/ana/a b/x.rs".into() }));
        assert_eq!(place(&root.join("casa")).unwrap().path, "/");
        for other in [root.clone(), root.join("-x"), std::env::temp_dir(), root.with_file_name("rustide-ssh-lugar2").join("a")] {
            assert_eq!(place(&other), None, "{}", other.display());
        }
        let l = super::super::remote::localize(&format!("python3 \"{}\"", p.display()), &host);
        assert_eq!(l, "python3 \"/home/ana/a b/x.rs\"");
        let mut m = serde_json::json!({"uri": crate::path_to_uri(&p), "args": ["--at", p.to_string_lossy()]});
        super::super::remote::outbound(&mut m, &host);
        assert_eq!(m, serde_json::json!({"uri": "file:///home/ana/a%20b/x.rs", "args": ["--at", "/home/ana/a b/x.rs"]}));
        super::super::remote::inbound(&mut m, &host);
        assert_eq!(crate::uri_to_path(m["uri"].as_str().unwrap()), p);
    }

    #[test]
    fn words_reach_the_other_shell_whole() {
        assert_eq!(script("/a b", &[("X", "1 2")], &["echo", "d'água", ""]), r"cd '/a b' && env X='1 2' echo 'd'\''água' ''");
        assert_eq!(base64(b""), "");
        assert_eq!((base64(b"a"), base64(b"ab"), base64(b"abc")), ("YQ==".into(), "YWI=".into(), "YWJj".into()));
    }

    #[test]
    fn answers_are_read_after_what_the_profile_prints() {
        let mut r = io::Cursor::new(b"Bem-vinda, 3 avisos\n\nrustide-pronto\n0 5 2\nola\n1no2 0 0\n".to_vec());
        assert_eq!(answer(&mut r).unwrap().code, 0);
        let o = answer(&mut r).unwrap();
        assert_eq!((o.code, &o.out[..], &o.err[..]), (0, &b"ola\n1"[..], &b"no"[..]));
        assert_eq!(answer(&mut r).unwrap().code, 2);
        assert!(answer(&mut r).is_err());
    }

    #[test]
    fn computers_of_the_settings_file() {
        let d = std::env::temp_dir().join(format!("rustide-ssh-config-{}", std::process::id()));
        std::fs::create_dir_all(d.join("conf.d")).unwrap();
        std::fs::write(d.join("config"), "# eu\nInclude conf.d/*\nHost casa trabalho\n  HostName 1.2.3.4\nHost *\n  User ana\nhost=nuvem\nHost !x a?b\n")
            .unwrap();
        std::fs::write(d.join("conf.d").join("a"), "Host escola\n").unwrap();
        let mut out = Vec::new();
        read_hosts(&d.join("config"), &mut out, 0);
        assert_eq!(out, ["escola", "casa", "trabalho", "nuvem"]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
