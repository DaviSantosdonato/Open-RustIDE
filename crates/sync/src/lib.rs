//! Keeps the settings, shortcuts, snippets, profiles and extensions of a person's computers
//! equal. The meeting point is one file in a place of the person's own: a folder that some
//! service already copies (OneDrive, Dropbox, a network drive) or a private Git repository.
//! Each computer remembers what the file said the last time they were equal, so it can tell what
//! changed here from what changed there.
#![forbid(unsafe_code)]

pub mod git;
pub mod merge;

pub use merge::{Conflict, Files, Ignored, Side};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// The file both sides share.
pub const FILE: &str = "open-rustide.json";
const VERSION: u64 = 1;
const MAX_FILE: u64 = 1024 * 1024;
const MAX_ALL: u64 = 20 * 1024 * 1024;
/// How many of the states sent from here are remembered.
const KEPT: u64 = 30;

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Folder(PathBuf),
    /// The address of a Git repository.
    Git(String),
}

/// What the person wants to be the same everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    pub settings: bool,
    pub keybindings: bool,
    pub snippets: bool,
    pub profiles: bool,
    pub extensions: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Parts { settings: true, keybindings: true, snippets: true, profiles: true, extensions: true }
    }
}

impl Parts {
    /// Whether a file of the shared document belongs to this computer to change.
    fn has(&self, file: &str) -> bool {
        let inner = match file.strip_prefix("profiles/") {
            Some(p) if self.profiles => p.split_once('/').map_or("", |(_, f)| f),
            Some(_) => return false,
            None => file,
        };
        match inner {
            "settings.json" => self.settings,
            f if f.starts_with("snippets/") => self.snippets,
            f => f == keys_file() && self.keybindings,
        }
    }
}

/// Shortcuts of the Mac have other keys, so they are kept apart.
fn keys_file() -> &'static str {
    if cfg!(target_os = "macos") {
        "keybindings.mac.json"
    } else {
        "keybindings.json"
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// There is no `git` here.
    NoGit,
    /// Anyone can read that repository.
    Public,
    /// The service did not let this computer in; what it said.
    Refused(String),
    /// The folder is not there (a drive that is not plugged in, for example).
    NoFolder(PathBuf),
    /// A file with a mistake: a setting of this computer or the shared one.
    Broken(String),
    /// Written by a newer version of the editor.
    Newer,
    /// Changed in different ways on both sides.
    Conflicts(Vec<Conflict>),
    Stopped,
    Said(String),
}

/// The extensions by their identifier in lower case, with how it is written.
pub type Ids = BTreeMap<String, String>;

pub fn ids<'a>(list: impl IntoIterator<Item = &'a str>) -> Ids {
    list.into_iter().map(|i| (i.to_lowercase(), i.to_string())).collect()
}

/// What the shared file says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub files: Files,
    pub extensions: Option<Ids>,
    /// The last writing of each computer that is in it.
    seen: BTreeMap<String, u64>,
}

/// `namespace.name`, and nothing that could be part of an address or a path.
fn is_id(i: &str) -> bool {
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    i.split_once('.').is_some_and(|(a, b)| plain(a) && b.split('.').all(plain))
}

/// A path the editor itself could have written: nothing in the shared file chooses another one.
fn is_ours(file: &str) -> bool {
    let name = |n: &str| {
        !n.starts_with('.')
            && !n.ends_with(['.', ' '])
            && !n.contains(['/', '\\'])
            && !n.chars().any(char::is_control)
            && rustide_files::ops::validate_name(n).is_ok()
    };
    let inner = match file.strip_prefix("profiles/") {
        Some(p) => match p.split_once('/') {
            Some((n, f)) if name(n) => f,
            _ => return false,
        },
        None => file,
    };
    match inner.strip_prefix("snippets/") {
        Some(s) => name(s) && is_snippet(s),
        None => matches!(inner, "settings.json" | "keybindings.json" | "keybindings.mac.json"),
    }
}

fn is_snippet(name: &str) -> bool {
    name.ends_with(".json") || name.ends_with(".code-snippets")
}

impl Doc {
    pub fn read(text: &str) -> Result<Doc, Error> {
        let broken = || Error::Broken(FILE.into());
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| broken())?;
        let version = v["version"].as_u64().ok_or_else(broken)?;
        if version > VERSION {
            return Err(Error::Newer);
        }
        let files = v["files"].as_object().ok_or_else(broken)?;
        let files = files.iter().filter(|(k, _)| is_ours(k)).filter_map(|(k, t)| Some((k.clone(), t.as_str()?.to_string()))).collect();
        let extensions = v["extensions"].as_array().map(|a| ids(a.iter().filter_map(|i| i.as_str()).filter(|i| is_id(i))));
        let seen = v["seen"].as_object().into_iter().flatten().filter_map(|(k, n)| Some((k.clone(), n.as_u64()?))).collect();
        Ok(Doc { files, extensions, seen })
    }

    pub fn write(&self) -> String {
        let mut v = json!({ "app": "Open RustIDE", "version": VERSION, "files": self.files, "seen": self.seen });
        if let Some(e) = &self.extensions {
            v["extensions"] = json!(e.values().collect::<Vec<_>>());
        }
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    }
}

/// The files of the default profile and of the others, by the names they have in the shared file.
/// One that cannot be read stops it: it would look deleted.
pub fn read_user(user: &Path) -> Result<Files, Error> {
    let mut out = Files::new();
    let said = |p: &Path, e: std::io::Error| Error::Said(format!("{}: {e}", p.display()));
    let dir = |p: &Path| -> Result<Vec<PathBuf>, Error> {
        match std::fs::read_dir(p) {
            Ok(d) => d.map(|e| e.map(|e| e.path()).map_err(|e| said(p, e))).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(said(p, e)),
        }
    };
    let mut one = |root: &Path, prefix: &str| -> Result<(), Error> {
        let mut files = vec![(root.join("settings.json"), "settings.json".to_string()), (root.join("keybindings.json"), keys_file().to_string())];
        for p in dir(&root.join("snippets"))? {
            if let Some(n) = p.file_name().and_then(|n| n.to_str()).filter(|n| is_snippet(n)) {
                files.push((p.clone(), format!("snippets/{n}")));
            }
        }
        for (p, name) in files {
            let name = format!("{prefix}{name}");
            match std::fs::metadata(&p) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(said(&p, e)),
                Ok(m) if !m.is_file() || !is_ours(&name) => continue,
                Ok(m) if m.len() > MAX_FILE => return Err(Error::Said(format!("{}: > 1 MB", p.display()))),
                Ok(_) => {}
            }
            out.insert(name, std::fs::read_to_string(&p).map_err(|e| said(&p, e))?);
        }
        Ok(())
    };
    one(user, "")?;
    for p in dir(&user.join("profiles"))? {
        if let Some(n) = p.file_name().and_then(|n| n.to_str()).filter(|_| p.is_dir()) {
            one(&p, &format!("profiles/{n}/"))?;
        }
    }
    Ok(out)
}

fn on_disk(user: &Path, file: &str) -> PathBuf {
    let mut p = user.to_path_buf();
    file.split('/').for_each(|s| p.push(if s == keys_file() { "keybindings.json" } else { s }));
    p
}

/// What this computer remembers of the place it shares.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub place: Place,
    pub parts: Parts,
    /// A name for this computer that says nothing about it.
    id: String,
    /// How many times it wrote there.
    n: u64,
    /// Extensions that are to be installed here and still are not.
    pub pending: Ids,
    /// When it last worked, in seconds since 1970.
    pub last: u64,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl State {
    pub fn new(place: Place, parts: Parts) -> State {
        use std::hash::{BuildHasher, Hasher};
        let id = format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish());
        State { place, parts, id, n: 0, pending: Ids::new(), last: 0 }
    }

    pub fn load(dir: &Path) -> Option<State> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).ok()?).ok()?;
        let place = match (v["folder"].as_str(), v["git"].as_str()) {
            (Some(f), _) => Place::Folder(f.into()),
            (_, Some(u)) => Place::Git(u.into()),
            _ => return None,
        };
        let on = |k: &str| v["parts"][k] != false;
        Some(State {
            place,
            parts: Parts {
                settings: on("settings"),
                keybindings: on("keybindings"),
                snippets: on("snippets"),
                profiles: on("profiles"),
                extensions: on("extensions"),
            },
            id: v["id"].as_str()?.into(),
            n: v["n"].as_u64()?,
            pending: ids(v["pending"].as_array().into_iter().flatten().filter_map(|i| i.as_str())),
            last: v["last"].as_u64().unwrap_or(0),
        })
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let p = &self.parts;
        let mut v = json!({
            "id": self.id, "n": self.n, "last": self.last, "pending": self.pending.values().collect::<Vec<_>>(),
            "parts": { "settings": p.settings, "keybindings": p.keybindings, "snippets": p.snippets, "profiles": p.profiles, "extensions": p.extensions },
        });
        match &self.place {
            Place::Folder(f) => v["folder"] = json!(f),
            Place::Git(u) => v["git"] = json!(u),
        }
        std::fs::create_dir_all(dir)?;
        rustide_files::ops::write_atomic(&dir.join("state.json"), v.to_string().as_bytes())
    }

    /// Forgets the place. What is there and what is here both stay.
    pub fn forget(dir: &Path) -> std::io::Result<()> {
        for d in ["base", "repo.git"] {
            let _ = std::fs::remove_dir_all(dir.join(d));
        }
        match std::fs::remove_file(dir.join("state.json")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn base_file(&self, dir: &Path, n: u64) -> PathBuf {
        dir.join("base").join(format!("{}-{n}.json", self.id))
    }

    /// The last state both sides had: the newest writing from here that is in the shared file.
    /// When two computers wrote at the same moment and one was lost, it is an older one, and what
    /// was lost goes again.
    fn base(&self, dir: &Path, there: &Doc) -> Doc {
        let m = there.seen.get(&self.id).copied().unwrap_or(0);
        if m > self.n || (m == 0 && self.n > 0) {
            return Doc::default();
        }
        std::fs::read_to_string(self.base_file(dir, m)).ok().and_then(|t| Doc::read(&t).ok()).unwrap_or_default()
    }
}

/// Where the shared file is read and written.
trait Store {
    fn read(&mut self) -> Result<Option<String>, Error>;
    /// False when someone else wrote since the last `read`.
    fn write(&mut self, text: &str) -> Result<bool, Error>;
}

struct Folder(PathBuf);

impl Store for Folder {
    fn read(&mut self) -> Result<Option<String>, Error> {
        if !self.0.is_dir() {
            return Err(Error::NoFolder(self.0.clone()));
        }
        let f = self.0.join(FILE);
        let said = |e: std::io::Error| Error::Said(format!("{}: {e}", f.display()));
        match std::fs::metadata(&f) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(said(e)),
            Ok(m) if m.len() > MAX_ALL => Err(Error::Broken(FILE.into())),
            Ok(_) => std::fs::read_to_string(&f).map(Some).map_err(said),
        }
    }

    fn write(&mut self, text: &str) -> Result<bool, Error> {
        let f = self.0.join(FILE);
        rustide_files::ops::write_atomic(&f, text.as_bytes()).map(|_| true).map_err(|e| Error::Said(format!("{}: {e}", f.display())))
    }
}

/// One round: what it needs to know.
pub struct Job<'a> {
    /// Where `State` lives.
    pub dir: &'a Path,
    /// The `User` folder.
    pub user: &'a Path,
    pub state: State,
    pub installed: Ids,
    pub ignored: Ignored,
    /// The person chose a side for these conflicts, and only these.
    pub answer: Option<(Side, Vec<Conflict>)>,
    /// The person is waiting: a sign-in window may open.
    pub asked: bool,
    /// Look again at whether the repository is private.
    pub check: bool,
    pub stop: &'a AtomicBool,
}

/// What the round found, for `finish` to put in place.
#[derive(Debug)]
pub struct Done {
    pub state: State,
    before: Files,
    after: Files,
    base: Doc,
    old_base: Doc,
    pub install: Ids,
    pub remove: Ids,
    /// Something went from here to there.
    pub sent: bool,
}

impl Done {
    /// Files that change on this computer.
    pub fn changed(&self) -> usize {
        self.before.keys().chain(self.after.keys().filter(|k| !self.before.contains_key(*k))).filter(|k| self.before.get(*k) != self.after.get(*k)).count()
    }
}

/// Reads both sides, joins them and writes the shared file. Nothing of this computer changes
/// until `finish`.
pub fn run(job: Job) -> Result<Done, Error> {
    let mut store: Box<dyn Store + '_> = match &job.state.place {
        Place::Folder(f) => Box::new(Folder(f.clone())),
        Place::Git(url) => Box::new(git::Repo::open(&job.dir.join("repo.git"), url, job.asked, job.check, job.stop)?),
    };
    // Someone else can write in the middle: read again and join again.
    for _ in 0..5 {
        let before = read_user(job.user)?;
        let there = store.read()?.map(|t| Doc::read(&t)).transpose()?;
        let mut done = join(&job, before, there.clone().unwrap_or_default())?;
        done.sent = there.as_ref().is_none_or(|t| (&t.files, &t.extensions) != (&done.base.files, &done.base.extensions));
        if done.sent {
            done.state.n += 1;
            done.base.seen.insert(done.state.id.clone(), done.state.n);
            if !store.write(&done.base.write())? {
                continue;
            }
        }
        done.state.last = now();
        return Ok(done);
    }
    Err(Error::Said("5x".into()))
}

fn join(job: &Job, before: Files, there: Doc) -> Result<Done, Error> {
    let parts = &job.state.parts;
    let base = job.state.base(job.dir, &there);
    let mut m = merge::Merge { ignored: &job.ignored, prefer: job.answer.as_ref().map(|a| a.0), conflicts: Vec::new() };
    let mut after = before.clone();
    let mut doc = there.clone();
    let mut names: Vec<&String> = before.keys().chain(there.files.keys()).chain(base.files.keys()).filter(|f| parts.has(f)).collect();
    names.sort();
    names.dedup();
    for f in names {
        let get = |x: &Files| x.get(f).cloned();
        let (b, l, r) = (get(&base.files), get(&before), get(&there.files));
        let (here, shared) = m.file(f, b.as_deref(), l.as_deref(), r.as_deref()).map_err(|_| Error::Broken(f.clone()))?;
        for (map, v) in [(&mut after, here), (&mut doc.files, shared)] {
            match v {
                Some(t) => map.insert(f.clone(), t),
                None => map.remove(f),
            };
        }
    }
    // A choice is for what the person saw: anything new waits for them again.
    let known = |c: &Conflict| job.answer.as_ref().is_some_and(|a| a.1.contains(c));
    if !m.conflicts.iter().all(known) {
        return Err(Error::Conflicts(m.conflicts));
    }
    let mut state = job.state.clone();
    let (mut install, mut remove) = (Ids::new(), Ids::new());
    if parts.extensions {
        let none = Ids::new();
        state.pending.retain(|k, _| !job.installed.contains_key(k));
        let old = base.extensions.as_ref().unwrap_or(&none);
        let other = there.extensions.as_ref().unwrap_or(&none);
        let have: Ids = job.installed.iter().chain(&state.pending).filter(|(_, v)| is_id(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut all = other.clone();
        for (k, v) in &have {
            if !other.contains_key(k) && old.contains_key(k) {
                remove.insert(k.clone(), v.clone());
            } else if !other.contains_key(k) {
                all.insert(k.clone(), v.clone());
            }
        }
        for (k, v) in other.iter().filter(|(k, _)| !have.contains_key(*k)) {
            if old.contains_key(k) {
                all.remove(k);
            } else {
                install.insert(k.clone(), v.clone());
            }
        }
        state.pending.retain(|k, _| !remove.contains_key(k));
        state.pending.extend(install.clone());
        remove.retain(|k, _| job.installed.contains_key(k));
        doc.extensions = Some(all);
    }
    Ok(Done { state, before, after, base: doc, old_base: base, install, remove, sent: false })
}

/// Puts the result on this computer and remembers it. False when something changed here in the
/// meantime: those files wait for the next round, which comes right away.
pub fn finish(dir: &Path, user: &Path, done: &Done) -> Result<bool, Error> {
    let said = |p: &Path, e: std::io::Error| Error::Said(format!("{}: {e}", p.display()));
    let still = read_user(user)? == done.before;
    let mut base = if still { done.base.clone() } else { done.old_base.clone() };
    if still && done.changed() > 0 {
        backup(dir, &done.before).map_err(|e| said(dir, e))?;
        for (f, t) in &done.after {
            if done.before.get(f) != Some(t) {
                let p = on_disk(user, f);
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d).map_err(|e| said(d, e))?;
                }
                rustide_files::ops::write_atomic(&p, t.as_bytes()).map_err(|e| said(&p, e))?;
            }
        }
        for f in done.before.keys().filter(|f| !done.after.contains_key(*f)) {
            let p = on_disk(user, f);
            std::fs::remove_file(&p).map_err(|e| said(&p, e))?;
            // A profile that is gone leaves no empty folder; one with anything else in it stays.
            for d in p.ancestors().skip(1).take_while(|d| d.starts_with(user.join("profiles")) && *d != user.join("profiles")) {
                let _ = std::fs::remove_dir(d);
            }
        }
    }
    // Only what this computer takes part in: turning a part on later joins both sides.
    base.files.retain(|f, _| done.state.parts.has(f));
    base.extensions = base.extensions.filter(|_| done.state.parts.extensions);
    let n = done.state.n;
    let f = done.state.base_file(dir, n);
    std::fs::create_dir_all(dir.join("base")).map_err(|e| said(dir, e))?;
    rustide_files::ops::write_atomic(&f, base.write().as_bytes()).map_err(|e| said(&f, e))?;
    if n > KEPT {
        let _ = std::fs::remove_file(done.state.base_file(dir, n - KEPT));
    }
    done.state.save(dir).map_err(|e| said(dir, e))?;
    Ok(still)
}

/// The files from before a change that came from another computer, the last ten times.
fn backup(dir: &Path, files: &Files) -> std::io::Result<()> {
    let root = dir.join("backup");
    let to = root.join(now().to_string());
    for (f, t) in files {
        let p = on_disk(&to, f);
        std::fs::create_dir_all(p.parent().unwrap_or(&to))?;
        std::fs::write(p, t)?;
    }
    let mut old: Vec<PathBuf> = std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path()).collect();
    old.sort();
    for d in old.iter().take(old.len().saturating_sub(10)) {
        let _ = std::fs::remove_dir_all(d);
    }
    Ok(())
}

/// Folders of cloud services on this computer: the name and where it is.
pub fn cloud_folders() -> Vec<(&'static str, PathBuf)> {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let mut all = Vec::new();
    for k in ["OneDriveConsumer", "OneDrive", "OneDriveCommercial"] {
        all.extend(var(k).map(|p| ("OneDrive", p)));
    }
    all.push(("Dropbox", home.join("Dropbox")));
    all.push(("Google Drive", home.join("Google Drive")));
    if cfg!(windows) {
        for d in ['G', 'H', 'I'] {
            all.extend(["Meu Drive", "My Drive"].map(|n| ("Google Drive", PathBuf::from(format!("{d}:\\{n}")))));
        }
    }
    if cfg!(target_os = "macos") {
        all.push(("iCloud Drive", home.join("Library/Mobile Documents/com~apple~CloudDocs")));
    }
    let mut out: Vec<(&'static str, PathBuf)> = Vec::new();
    for (n, p) in all {
        if p.is_absolute() && p.is_dir() && !out.iter().any(|(_, o)| *o == p) {
            out.push((n, p));
        }
    }
    out
}

#[cfg(test)]
mod tests;
