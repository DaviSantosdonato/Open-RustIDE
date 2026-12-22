//! The copy, in this computer, of a folder of another one.
//!
//! For each file there is a record of how it was when both sides were last the same. A side that
//! differs from it changed; when only one did, the other follows. When both did, neither is
//! touched until the person chooses. A write or a deletion there is only made on a file that is
//! still as recorded, and a file missing from the copy is brought again: it is deleted there only
//! when the person deleted it in the editor.
#![forbid(unsafe_code)]

mod mirror;
mod scripts;

pub use mirror::Mirror;

use rustide_rpc::remote::Output;
use rustide_rpc::ssh::{self, Move};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Folders that tools fill by the thousand; they stay only there.
pub const SKIP: [&str; 14] = [
    ".git",
    "node_modules",
    "target",
    "__pycache__",
    ".venv",
    "venv",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".gradle",
    ".terraform",
    ".next",
    ".turbo",
];
/// What the editor itself writes for a moment, beside a file being saved.
const TMP: &str = "rustide-tmp";
const BATCH: u64 = 16_000_000;

#[derive(Clone, Debug)]
pub struct Options {
    /// Names of folders that are not copied, besides [`SKIP`].
    pub skip: Vec<String>,
    /// Larger files are not copied, in bytes.
    pub max_file: u64,
    /// A folder with more than this is not opened.
    pub max_files: usize,
    pub max_total: u64,
}

impl Default for Options {
    fn default() -> Self {
        Options { skip: Vec::new(), max_file: 5_000_000, max_files: 30_000, max_total: 1_000_000_000 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Bytes brought so far, and in all.
    Progress(u64, u64),
    /// The first time both sides are the same: files copied, too large ones and ones with names
    /// this system does not take (links included).
    Ready {
        files: usize,
        large: usize,
        names: usize,
    },
    /// Files that came and went.
    Synced {
        down: Vec<PathBuf>,
        up: Vec<PathBuf>,
    },
    /// A commit, a checkout or the like happened there.
    Git,
    /// Changed on both sides; `gone`: deleted there and changed here.
    Conflict {
        path: PathBuf,
        gone: bool,
    },
    /// Saved here in a folder that is not copied.
    Left(PathBuf),
    /// Something could not be written there.
    Refused(PathBuf, String),
    Online,
    /// No connection. `wait`: it is not tried again until the person asks.
    Offline {
        why: String,
        wait: bool,
    },
    /// Files and bytes of a folder too large to copy.
    TooLarge(usize, u64),
}

/// How the scripts run there.
pub trait Far: Send {
    fn run(&self, script: &str, input: &[u8], large: bool) -> io::Result<Output>;
}

/// By SSH.
pub struct Ssh(pub String);

impl Far for Ssh {
    fn run(&self, script: &str, input: &[u8], large: bool) -> io::Result<Output> {
        if large || input.len() > 1_000_000 {
            ssh::stream(&self.0, script, input)
        } else {
            ssh::run(&self.0, script, input)
        }
    }
}

/// Change of content and size, as this computer tells them.
type Near = (u64, u64);

#[derive(Clone, Debug, PartialEq)]
struct Record {
    far: String,
    mode: String,
    near: Near,
    hash: String,
}

#[derive(Clone, Debug)]
struct FarFile {
    stamp: String,
    mode: String,
    size: u64,
}

#[derive(Clone, Default)]
struct Listing {
    sum: String,
    files: BTreeMap<String, FarFile>,
    dirs: BTreeSet<String>,
    links: usize,
    odd: usize,
    git: String,
}

struct Conflict {
    far: Option<FarFile>,
    /// Their version, kept aside. `None` when it is too large or was deleted there.
    theirs: Option<PathBuf>,
}

struct Put {
    key: String,
    want: String,
    mode: String,
    data: Vec<u8>,
    near: Near,
}

pub struct Engine {
    far: Box<dyn Far>,
    path: String,
    root: PathBuf,
    state: PathBuf,
    opt: Options,
    base: BTreeMap<String, Record>,
    dirs: BTreeSet<String>,
    list: Listing,
    moves: Vec<Move>,
    conflicts: BTreeMap<String, Conflict>,
    /// Files open here with changes not saved: their copy is not replaced.
    pub held: HashSet<PathBuf>,
    /// What was refused, as it was then: tried again when it changes.
    refused: HashMap<String, Near>,
    left: HashSet<String>,
    ready: bool,
    saved: String,
    tell: Box<dyn Fn(Event) + Send>,
}

fn hash(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

fn near(p: &Path) -> Option<Near> {
    let m = std::fs::symlink_metadata(p).ok().filter(|m| m.is_file())?;
    let t = m.modified().ok()?.duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    Some((t, m.len()))
}

/// Whether a path of there can be a file here, and only inside the copy.
fn fits(key: &str) -> bool {
    key.split('/').all(|n| {
        if n.is_empty() || n == "." || n == ".." || n.contains(['\n', '\r', '\t', '\\', '\0']) || n.ends_with(TMP) {
            return false;
        }
        if !cfg!(windows) {
            return true;
        }
        let stem = n.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
        !device && !n.ends_with(['.', ' ']) && !n.contains(['<', '>', ':', '"', '|', '?', '*']) && !n.chars().any(|c| c.is_control())
    })
}

fn parse(out: &[u8]) -> Listing {
    let mut l = Listing::default();
    let Some(end) = out.iter().position(|b| *b == b'\n') else { return l };
    l.sum = String::from_utf8_lossy(&out[..end]).trim().to_string();
    let body = &out[end + 1..];
    let sep = if body.contains(&0) { 0 } else { b'\n' };
    // Two names that differ only in case are one file for Windows and macOS.
    let mut seen: HashSet<String> = HashSet::new();
    let blind = cfg!(any(windows, target_os = "macos"));
    for rec in body.split(|b| *b == sep).filter(|r| !r.is_empty()) {
        let Ok(s) = std::str::from_utf8(rec) else {
            l.odd += 1;
            continue;
        };
        let mut f = s.splitn(6, ' ');
        let (Some(kind), Some(mode), Some(size), Some(m), Some(c)) = (f.next(), f.next(), f.next(), f.next(), f.next()) else { continue };
        let rest = f.next().unwrap_or("");
        if kind == "g" {
            l.git = rest.into();
            continue;
        }
        let Some(key) = rest.strip_prefix("./").filter(|k| !k.is_empty()) else { continue };
        if kind == "l" {
            l.links += 1;
        } else if !fits(key) || (blind && !seen.insert(key.to_lowercase())) {
            l.odd += 1;
        } else if kind == "d" {
            l.dirs.insert(key.into());
        } else if kind == "f" {
            l.files.insert(key.into(), FarFile { stamp: format!("{size} {m} {c}"), mode: mode.into(), size: size.parse().unwrap_or(0) });
        }
    }
    l
}

fn broken(o: &Output) -> io::Error {
    let t = String::from_utf8_lossy(&o.err);
    let kind = if o.code == 66 { io::ErrorKind::NotFound } else { io::ErrorKind::Other };
    io::Error::new(kind, t.lines().last().unwrap_or("").trim().to_string())
}

impl Engine {
    /// `state` is the file where the record of both sides is kept, outside the copy.
    pub fn new(far: Box<dyn Far>, path: &str, root: &Path, state: &Path, opt: Options, tell: Box<dyn Fn(Event) + Send>) -> Engine {
        let mut opt = opt;
        opt.skip.extend(SKIP.map(String::from));
        opt.skip.retain(|s| !s.is_empty() && !s.contains(['/', '\\', '\n']));
        let mut e = Engine {
            far,
            path: path.into(),
            root: root.into(),
            state: state.into(),
            opt,
            base: Default::default(),
            dirs: Default::default(),
            list: Default::default(),
            moves: Vec::new(),
            conflicts: Default::default(),
            held: Default::default(),
            refused: Default::default(),
            left: Default::default(),
            ready: false,
            saved: String::new(),
            tell,
        };
        // Without the copy, the record says nothing: all is brought again.
        if root.is_dir() {
            e.load();
        }
        e
    }

    fn load(&mut self) {
        let v: Value = std::fs::read_to_string(&self.state).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        for (k, r) in v["files"].as_object().into_iter().flatten() {
            let s = |i: usize| r[i].as_str().unwrap_or("").to_string();
            if fits(k) {
                self.base.insert(k.clone(), Record { far: s(0), mode: s(1), near: (r[2].as_u64().unwrap_or(0), r[3].as_u64().unwrap_or(0)), hash: s(4) });
            }
        }
        self.dirs = v["dirs"].as_array().into_iter().flatten().filter_map(|d| d.as_str()).filter(|d| fits(d)).map(String::from).collect();
        for m in v["moves"].as_array().into_iter().flatten() {
            match (m[0].as_str(), m[1].as_str()) {
                (Some(a), None) => self.moves.push(Move::Gone(a.into())),
                (Some(a), Some(b)) => self.moves.push(Move::To(a.into(), b.into())),
                _ => {}
            }
        }
    }

    fn store(&mut self) {
        let files: serde_json::Map<String, Value> = self.base.iter().map(|(k, r)| (k.clone(), json!([r.far, r.mode, r.near.0, r.near.1, r.hash]))).collect();
        let moves: Vec<Value> = self
            .moves
            .iter()
            .map(|m| match m {
                Move::Gone(a) => json!([a.to_string_lossy()]),
                Move::To(a, b) => json!([a.to_string_lossy(), b.to_string_lossy()]),
            })
            .collect();
        let t = json!({ "files": files, "dirs": self.dirs, "moves": moves }).to_string();
        if t == self.saved {
            return;
        }
        let tmp = self.state.with_extension("novo");
        let dir = self.state.parent().map(std::fs::create_dir_all);
        if dir.is_none_or(|r| r.is_ok()) && std::fs::write(&tmp, &t).and_then(|_| std::fs::rename(&tmp, &self.state)).is_ok() {
            self.saved = t;
        }
    }

    fn local(&self, key: &str) -> PathBuf {
        let mut p = self.root.clone();
        key.split('/').for_each(|n| p.push(n));
        p
    }

    fn key(&self, p: &Path) -> Option<String> {
        let r = p.strip_prefix(&self.root).ok()?;
        let parts: Vec<_> = r.components().map(|c| c.as_os_str().to_str()).collect::<Option<_>>()?;
        Some(parts.join("/")).filter(|k| fits(k))
    }

    fn run(&self, script: &str, input: &[u8], large: bool) -> io::Result<Output> {
        let o = self.far.run(script, input, large)?;
        if o.code == 0 {
            Ok(o)
        } else {
            Err(broken(&o))
        }
    }

    /// Looks at both sides and makes them the same. An error is about the connection or the
    /// folder as a whole; what happened up to it stays recorded.
    pub fn pass(&mut self) -> io::Result<()> {
        let r = loop {
            match self.look() {
                Ok(false) => {}
                r => break r.map(|_| ()),
            }
        };
        self.store();
        r
    }

    /// One look; `false` when the person deleted or renamed something in the middle of it.
    fn look(&mut self) -> io::Result<bool> {
        let (mine, others): (Vec<Move>, Vec<Move>) =
            ssh::take_moves().into_iter().partition(|m| matches!(m, Move::Gone(a) | Move::To(a, _) if a.starts_with(&self.root)));
        for m in others {
            match m {
                Move::Gone(a) => ssh::removed(&a),
                Move::To(a, b) => ssh::renamed(&a, &b),
            }
        }
        self.moves.extend(mine);
        if !self.moves.is_empty() {
            self.store();
            self.do_moves()?;
        }

        let last = if self.list.sum.is_empty() { "-" } else { &self.list.sum };
        let o = self.run(&scripts::list(&self.path, &self.opt.skip, last), &[], !self.ready)?;
        if o.out != b"=\n" {
            let new = parse(&o.out);
            if new.sum.is_empty() {
                return Err(io::Error::other("a lista de arquivos não veio"));
            }
            if self.ready && new.git != self.list.git {
                (self.tell)(Event::Git);
            }
            self.list = new;
        }
        let fits = |f: &&FarFile| f.size <= self.opt.max_file;
        let total: u64 = self.list.files.values().filter(fits).map(|f| f.size).sum();
        if !self.ready && (self.list.files.len() > self.opt.max_files || total > self.opt.max_total) {
            (self.tell)(Event::TooLarge(self.list.files.len(), total));
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, "pasta grande demais"));
        }
        std::fs::create_dir_all(&self.root)?;

        let (files, dirs) = self.scan();
        // Whatever the scan did not find because of the person was told by now.
        let told = ssh::moving();
        if ssh::has_moves(&self.root) {
            return Ok(false);
        }
        drop(told);
        self.make_dirs(&dirs)?;
        let mut keys: BTreeSet<String> = self.base.keys().cloned().collect();
        keys.extend(self.list.files.keys().cloned());
        keys.extend(files.keys().cloned());
        let (mut get, mut both, mut put): (Vec<String>, Vec<String>, Vec<Put>) = Default::default();
        for k in keys {
            let far = self.list.files.get(&k).cloned();
            let here = files.get(&k).copied();
            if let Some(c) = self.conflicts.get(&k) {
                if c.far.as_ref().map(|f| &f.stamp) == far.as_ref().map(|f| &f.stamp) {
                    continue;
                }
                self.conflicts.remove(&k);
            }
            let large = far.as_ref().is_some_and(|f| f.size > self.opt.max_file);
            let changed = match (self.base.get(&k), here) {
                (Some(b), Some(n)) if b.near != n => match std::fs::read(self.local(&k)) {
                    Ok(d) if hash(&d) == b.hash => {
                        self.base.get_mut(&k).unwrap().near = n;
                        false
                    }
                    Ok(_) => true,
                    // Being written by someone right now.
                    Err(_) => continue,
                },
                _ => false,
            };
            match (self.base.get(&k), far, here) {
                (None, Some(_), None) if large => {}
                (None, Some(_), None) => get.push(k),
                (None, Some(_), Some(_)) => both.push(k),
                (None, None, Some(n)) => put.extend(self.to_put(k, "-", "-", n)),
                (Some(b), Some(f), Some(n)) => match (f.stamp != b.far, changed) {
                    (false, false) => {}
                    (true, true) => both.push(k),
                    (true, false) if large || self.held.contains(&self.local(&k)) => {}
                    (true, false) => get.push(k),
                    (false, true) => {
                        let (want, mode) = (b.far.clone(), b.mode.clone());
                        put.extend(self.to_put(k, &want, &mode, n));
                    }
                },
                (Some(_), Some(_), None) if large => {}
                (Some(_), Some(_), None) => get.push(k),
                (Some(_), None, Some(_)) if changed || self.held.contains(&self.local(&k)) => self.conflict(k, None, None),
                (Some(b), None, Some(_)) => {
                    let p = self.local(&k);
                    if near(&p) == Some(b.near) && std::fs::remove_file(&p).is_ok() {
                        self.base.remove(&k);
                    }
                }
                (_, None, None) => {
                    self.base.remove(&k);
                }
            }
        }
        let up = self.send(put)?;
        self.compare(both)?;
        let down = self.bring(get, &files)?;
        self.drop_dirs();
        if !self.ready {
            self.ready = true;
            let large = self.list.files.values().filter(|f| f.size > self.opt.max_file).count();
            (self.tell)(Event::Ready { files: self.base.len(), large, names: self.list.odd + self.list.links });
        } else if !up.is_empty() || !down.is_empty() {
            (self.tell)(Event::Synced { down, up });
        }
        Ok(true)
    }

    /// The files and folders of the copy.
    fn scan(&mut self) -> (BTreeMap<String, Near>, BTreeSet<String>) {
        let (mut files, mut dirs) = (BTreeMap::new(), BTreeSet::new());
        let mut it = walkdir::WalkDir::new(&self.root).min_depth(1).into_iter();
        while let Some(e) = it.next() {
            let Ok(e) = e else { continue };
            let Some(k) = self.key(e.path()) else { continue };
            if e.file_type().is_dir() {
                if self.opt.skip.iter().any(|s| e.file_name() == s.as_str()) {
                    it.skip_current_dir();
                    if self.left.insert(k) {
                        (self.tell)(Event::Left(e.path().into()));
                    }
                    continue;
                }
                dirs.insert(k);
            } else if let Some(n) = near(e.path()) {
                files.insert(k, n);
            }
        }
        (files, dirs)
    }

    fn make_dirs(&mut self, here: &BTreeSet<String>) -> io::Result<()> {
        for d in &self.list.dirs {
            if !here.contains(d) {
                std::fs::create_dir_all(self.local(d))?;
            }
            self.dirs.insert(d.clone());
        }
        let new: Vec<String> = here.iter().filter(|d| !self.list.dirs.contains(*d) && !self.dirs.contains(*d)).cloned().collect();
        let ops: Vec<_> = new.iter().map(|d| ("dir", "-".to_string(), "-".to_string(), d.clone(), String::new())).collect();
        for (d, r) in new.iter().zip(self.apply(&ops, &[])?) {
            if r.is_ok() {
                self.dirs.insert(d.clone());
                self.list.dirs.insert(d.clone());
            }
        }
        Ok(())
    }

    /// Folders deleted there go from here once they are empty.
    fn drop_dirs(&mut self) {
        let gone: Vec<String> = self.dirs.iter().rev().filter(|d| !self.list.dirs.contains(*d)).cloned().collect();
        for d in gone {
            let p = self.local(&d);
            if std::fs::remove_dir(&p).is_ok() || !p.exists() {
                self.dirs.remove(&d);
            }
        }
    }

    fn to_put(&self, key: String, want: &str, mode: &str, n: Near) -> Option<Put> {
        if self.refused.get(&key) == Some(&n) {
            return None;
        }
        let p = self.local(&key);
        let data = std::fs::read(&p).ok()?;
        // Changed while it was read: the next look takes it.
        (near(&p) == Some(n)).then(|| Put { key, want: want.into(), mode: mode.into(), data, near: n })
    }

    /// Runs operations there; one answer each. `data` goes with those that have it, by position.
    #[allow(clippy::type_complexity)]
    fn apply(&self, ops: &[(&str, String, String, String, String)], data: &[&[u8]]) -> io::Result<Vec<Result<String, (bool, String)>>> {
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        let mut pack = tar::Builder::new(Vec::new());
        let mut add = |name: &str, d: &[u8]| {
            let mut h = tar::Header::new_ustar();
            h.set_size(d.len() as u64);
            h.set_mode(0o600);
            h.set_entry_type(tar::EntryType::Regular);
            pack.append_data(&mut h, name, d)
        };
        let mut lines = String::new();
        for (i, (op, want, mode, f, to)) in ops.iter().enumerate() {
            let to = if to.is_empty() { String::new() } else { format!("./{to}") };
            lines.push_str(&format!("{i}\t{op}\t{want}\t{mode}\t./{f}\t{to}\n"));
            if let Some(d) = data.get(i) {
                add(&i.to_string(), d)?;
            }
        }
        add("ops", lines.as_bytes())?;
        let o = self.run(&scripts::apply(&self.path), &pack.into_inner()?, false)?;
        let mut out: Vec<Result<String, (bool, String)>> = ops.iter().map(|_| Err((false, String::new()))).collect();
        for l in String::from_utf8_lossy(&o.out).lines() {
            let mut w = l.splitn(3, ' ');
            let (Some(i), Some(what)) = (w.next().and_then(|n| n.parse::<usize>().ok()), w.next()) else { continue };
            let rest = w.next().unwrap_or("").to_string();
            if let Some(slot) = out.get_mut(i) {
                *slot = if what == "ok" { Ok(rest) } else { Err((what == "changed", rest)) };
            }
        }
        Ok(out)
    }

    fn send(&mut self, mut put: Vec<Put>) -> io::Result<Vec<PathBuf>> {
        let mut done = Vec::new();
        while !put.is_empty() {
            let (mut n, mut size) = (0, 0);
            while n < put.len() && (n == 0 || size + put[n].data.len() as u64 <= BATCH) {
                size += put[n].data.len() as u64;
                n += 1;
            }
            let part: Vec<Put> = put.drain(..n).collect();
            let ops: Vec<_> = part.iter().map(|p| ("put", p.want.clone(), p.mode.clone(), p.key.clone(), String::new())).collect();
            let data: Vec<&[u8]> = part.iter().map(|p| &p.data[..]).collect();
            for (p, r) in part.iter().zip(self.apply(&ops, &data)?) {
                match r {
                    Ok(stamp) => {
                        let size = p.data.len() as u64;
                        self.refused.remove(&p.key);
                        self.base.insert(p.key.clone(), Record { far: stamp.clone(), mode: p.mode.clone(), near: p.near, hash: hash(&p.data) });
                        self.list.files.insert(p.key.clone(), FarFile { stamp, mode: p.mode.clone(), size });
                        self.list.sum.clear();
                        done.push(self.local(&p.key));
                    }
                    // Changed there meanwhile: the next look sees both sides.
                    Err((true, _)) => self.list.sum.clear(),
                    Err((false, why)) => {
                        self.refused.insert(p.key.clone(), p.near);
                        (self.tell)(Event::Refused(self.local(&p.key), why));
                    }
                }
            }
        }
        Ok(done)
    }

    /// The content of files of there; what is gone meanwhile does not come.
    fn fetch(&self, keys: &[String]) -> io::Result<HashMap<String, Vec<u8>>> {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        let names: String = keys.iter().map(|k| format!("./{k}\n")).collect();
        let size: u64 = keys.iter().filter_map(|k| self.list.files.get(k)).map(|f| f.size).sum();
        let o = self.run(&scripts::get(&self.path), names.as_bytes(), size > 1_000_000)?;
        let mut out = HashMap::new();
        for e in tar::Archive::new(&o.out[..]).entries()? {
            let mut e = e?;
            if !e.header().entry_type().is_file() {
                continue;
            }
            let k = String::from_utf8_lossy(&e.path_bytes()).trim_start_matches("./").to_string();
            let mut d = Vec::new();
            e.read_to_end(&mut d)?;
            out.insert(k, d);
        }
        Ok(out)
    }

    /// Writes a file of the copy, whole or not at all, if it is still as `was`.
    fn write(&mut self, key: &str, data: &[u8], was: Option<Near>) -> io::Result<bool> {
        let p = self.local(key);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_file_name(format!(".{}.{TMP}", p.file_name().unwrap_or_default().to_string_lossy()));
        std::fs::write(&tmp, data)?;
        if near(&p) != was {
            let _ = std::fs::remove_file(&tmp);
            return Ok(false);
        }
        if let Err(e) = std::fs::rename(&tmp, &p) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(true)
    }

    fn record(&mut self, key: &str, data: &[u8]) {
        if let (Some(f), Some(n)) = (self.list.files.get(key), near(&self.local(key))) {
            self.base.insert(key.into(), Record { far: f.stamp.clone(), mode: f.mode.clone(), near: n, hash: hash(data) });
        }
    }

    fn bring(&mut self, keys: Vec<String>, files: &BTreeMap<String, Near>) -> io::Result<Vec<PathBuf>> {
        let size = |e: &Engine, k: &String| e.list.files.get(k).map_or(0, |f| f.size);
        let total: u64 = keys.iter().map(|k| size(self, k)).sum();
        let (mut done, mut out, mut from) = (0, Vec::new(), 0);
        while from < keys.len() {
            let (mut to, mut sum) = (from, 0);
            while to < keys.len() && (to == from || sum + size(self, &keys[to]) <= BATCH) {
                sum += size(self, &keys[to]);
                to += 1;
            }
            (self.tell)(Event::Progress(done, total));
            let got = self.fetch(&keys[from..to])?;
            for k in &keys[from..to] {
                let Some(d) = got.get(k) else {
                    // Listed and not readable, or gone: looked at again when the list changes.
                    continue;
                };
                if self.write(k, d, files.get(k).copied())? {
                    self.record(k, d);
                    out.push(self.local(k));
                }
            }
            done += sum;
            from = to;
        }
        Ok(out)
    }

    /// Changed on both sides since they were the same: equal contents need nothing.
    fn compare(&mut self, keys: Vec<String>) -> io::Result<()> {
        let small: Vec<String> = keys.iter().filter(|k| self.list.files.get(*k).is_some_and(|f| f.size <= self.opt.max_file)).cloned().collect();
        let got = self.fetch(&small)?;
        for k in keys {
            let far = self.list.files.get(&k).cloned();
            match (got.get(&k), std::fs::read(self.local(&k))) {
                (Some(t), Ok(m)) if *t == m => self.record(&k, t),
                (Some(t), Ok(_)) => self.conflict(k, far, Some(t)),
                (None, Ok(_)) if far.as_ref().is_some_and(|f| f.size > self.opt.max_file) => self.conflict(k, far, None),
                _ => {}
            }
        }
        Ok(())
    }

    fn conflict(&mut self, key: String, far: Option<FarFile>, theirs: Option<&[u8]>) {
        let aside = theirs.and_then(|t| {
            // The name keeps its ending, which says the language.
            let name = key.rsplit('/').next().unwrap_or(&key);
            let p = self.state.with_extension("").join(format!("{}-{name}", &hash(key.as_bytes())[..12]));
            std::fs::create_dir_all(p.parent()?).ok()?;
            std::fs::write(&p, t).ok().map(|_| p)
        });
        let path = self.local(&key);
        let gone = far.is_none();
        self.conflicts.insert(key, Conflict { far, theirs: aside });
        (self.tell)(Event::Conflict { path, gone });
    }

    /// Their version of a file changed on both sides, as a file of this computer.
    pub fn theirs(&self, path: &Path) -> Option<PathBuf> {
        self.conflicts.get(&self.key(path)?)?.theirs.clone()
    }

    /// Ends a conflict with one of the versions; the other is replaced. `false`: there was none,
    /// or there is news about it.
    pub fn solve(&mut self, path: &Path, mine: bool) -> io::Result<bool> {
        let Some(k) = self.key(path) else { return Ok(false) };
        let Some(c) = self.conflicts.get(&k) else { return Ok(false) };
        let (far, theirs) = (c.far.clone(), c.theirs.clone());
        let here = near(path);
        if mine {
            let Some(n) = here else { return Ok(false) };
            self.refused.remove(&k);
            let want = far.as_ref().map_or("-", |f| &f.stamp);
            let mode = far.as_ref().map(|f| f.mode.clone()).or(self.base.get(&k).map(|b| b.mode.clone())).unwrap_or("-".into());
            let put = self.to_put(k.clone(), want, &mode, n);
            self.conflicts.remove(&k);
            let up = self.send(put.into_iter().collect())?;
            self.store();
            if up.is_empty() {
                return Ok(false);
            }
            (self.tell)(Event::Synced { down: Vec::new(), up });
        } else {
            match (far, theirs) {
                (None, _) => {
                    std::fs::remove_file(path)?;
                    self.base.remove(&k);
                }
                (Some(f), Some(t)) => {
                    let d = std::fs::read(t)?;
                    if !self.write(&k, &d, here)? {
                        return Ok(false);
                    }
                    self.list.files.insert(k.clone(), f);
                    self.record(&k, &d);
                }
                (Some(_), None) => return Err(io::ErrorKind::FileTooLarge.into()),
            }
            self.conflicts.remove(&k);
            self.store();
        }
        Ok(true)
    }

    /// Deletions and new names given by the person here, done there.
    fn do_moves(&mut self) -> io::Result<()> {
        while let Some(m) = self.moves.first().cloned() {
            match &m {
                Move::Gone(p) => self.delete(p)?,
                Move::To(a, b) => self.rename(a, b)?,
            }
            self.moves.remove(0);
            self.store();
        }
        Ok(())
    }

    fn delete(&mut self, p: &Path) -> io::Result<()> {
        // Written again since: the usual rules take care of it.
        let Some(k) = self.key(p).filter(|_| !p.exists()) else { return Ok(()) };
        let inside = format!("{k}/");
        let files: Vec<String> = self.base.keys().filter(|f| **f == k || f.starts_with(&inside)).cloned().collect();
        let dirs: Vec<String> = self.dirs.iter().rev().filter(|d| **d == k || d.starts_with(&inside)).cloned().collect();
        let mut ops: Vec<_> = files.iter().map(|f| ("del", self.base[f].far.clone(), "-".to_string(), f.clone(), String::new())).collect();
        ops.extend(dirs.iter().map(|d| ("rmdir", "-".to_string(), "-".to_string(), d.clone(), String::new())));
        let done = self.apply(&ops, &[])?;
        for (f, r) in files.iter().zip(&done) {
            match r {
                Ok(_) => {
                    self.base.remove(f);
                    self.conflicts.remove(f);
                }
                // It changed there after the copy was made: it stays, and comes back.
                Err((true, now)) if now != "-" => (self.tell)(Event::Refused(self.local(f), "mudou no outro computador e não foi apagado".into())),
                Err((_, why)) if !why.is_empty() && why != "-" => (self.tell)(Event::Refused(self.local(f), why.clone())),
                _ => {}
            }
        }
        for (d, r) in dirs.iter().zip(&done[files.len()..]) {
            if r.is_ok() {
                self.dirs.remove(d);
            } else if *d == k {
                (self.tell)(Event::Refused(p.into(), "ainda tem arquivos que ficam só no outro computador; apague pelo terminal".into()));
            }
        }
        self.list.sum.clear();
        Ok(())
    }

    fn rename(&mut self, a: &Path, b: &Path) -> io::Result<()> {
        let (Some(from), Some(to)) = (self.key(a), self.key(b)) else { return Ok(()) };
        let far = self.base.get(&from).map(|r| r.far.clone());
        let dir = self.dirs.contains(&from);
        // Never got there: it goes with its new name.
        if far.is_none() && !dir {
            return Ok(());
        }
        let op = (if dir { "mvdir" } else { "mv" }, far.unwrap_or("-".into()), "-".to_string(), from.clone(), to.clone());
        self.list.sum.clear();
        match self.apply(&[op], &[])?.remove(0) {
            Ok(stamp) if !dir => {
                if let Some(r) = self.base.remove(&from) {
                    self.base.insert(to, Record { far: stamp, ..r });
                }
            }
            Ok(_) => {
                let inside = format!("{from}/");
                let new = |k: &String| if *k == from { to.clone() } else { format!("{to}/{}", &k[inside.len()..]) };
                let is = |k: &String| *k == from || k.starts_with(&inside);
                self.base = std::mem::take(&mut self.base).into_iter().map(|(k, r)| if is(&k) { (new(&k), r) } else { (k, r) }).collect();
                self.dirs = std::mem::take(&mut self.dirs).into_iter().map(|k| if is(&k) { new(&k) } else { k }).collect();
            }
            // Both names stay there, with all that is in them.
            Err((_, why)) => (self.tell)(Event::Refused(b.into(), why)),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
