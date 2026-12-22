//! Source control: the Git repository of the open folder, refreshed on a worker thread
//! (status, branch, log), and the quick-diff hunks of open documents.

use super::document::Document;
use rustide_config::Settings;
use rustide_git::{Commit, RepoStatus, Repository};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub enum ScmMsg {
    Status(Result<RepoStatus, String>, Vec<Commit>, Vec<String>),
    Done(String, Result<String, String>),
}

/// A file and its text in the last commit.
type HeadText = (PathBuf, Option<String>);

#[derive(Default)]
pub struct ScmState {
    pub root: Option<PathBuf>,
    pub git: Option<PathBuf>,
    /// There is no Git where the folder is.
    pub no_git: bool,
    pub status: RepoStatus,
    pub log: Vec<Commit>,
    pub branches: Vec<String>,
    pub message: String,
    pub input_focused: bool,
    pub busy: Option<String>,
    pub error: Option<String>,
    rx: Option<Receiver<ScmMsg>>,
    /// The repository, being looked for; the flag is `no_git`.
    opening: Option<Receiver<(Option<Repository>, bool)>>,
    /// Files whose text in the last commit is wanted, and the ones on the way.
    wanted: Vec<PathBuf>,
    heads: Option<Receiver<Vec<HeadText>>>,
    pending_refresh: bool,
    last_refresh: Option<Instant>,
    last_fetch: Option<Instant>,
    head_reload: bool,
}

impl ScmState {
    pub fn open(&mut self, folder: &Path, settings: &Settings) {
        *self = ScmState::default();
        if !settings.bool("git.enabled", true) {
            return;
        }
        let gp = settings.string("git.path");
        let folder = folder.to_path_buf();
        let look = move || {
            let r = Repository::open(&folder, Some(&gp));
            let no_git = r.is_none()
                && gp.is_empty()
                && rustide_rpc::which("git").is_none()
                && !rustide_rpc::remote::git_place(&folder).is_some_and(|at| rustide_rpc::remote::has(&at, "git"));
            (r, no_git)
        };
        // Starting Git takes tens of milliseconds, and much more on another computer: the window
        // does not wait for it.
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(look()));
        self.opening = Some(rx);
    }

    /// Whether the repository of the folder is still being looked for.
    pub fn opening(&self) -> bool {
        self.opening.is_some()
    }

    /// Waits for the repository, for what needs it right after the folder opens.
    pub fn wait(&mut self) {
        if let Some(found) = self.opening.take().and_then(|r| r.recv().ok()) {
            self.opened(found);
        }
    }

    fn opened(&mut self, (repo, no_git): (Option<Repository>, bool)) {
        self.no_git = no_git;
        if let Some(r) = repo {
            self.root = Some(r.root);
            self.git = Some(r.git);
            self.pending_refresh = true;
            self.head_reload = true;
        }
    }

    /// Takes the repository found and brings the texts of the last commit to the files open.
    pub fn tick(&mut self, docs: &mut std::collections::BTreeMap<u64, Document>) {
        if let Some(found) = self.opening.as_ref().and_then(|r| r.try_recv().ok()) {
            self.opening = None;
            self.opened(found);
        }
        if let Some(list) = self.heads.as_ref().and_then(|r| r.try_recv().ok()) {
            self.heads = None;
            for (path, text) in list {
                for d in docs.values_mut().filter(|d| d.path.as_ref() == Some(&path)) {
                    d.head_text = text.clone();
                    d.hunks_version = 0;
                }
            }
        }
        if self.heads.is_none() && !self.wanted.is_empty() {
            let Some(repo) = self.repo() else { return };
            let paths = std::mem::take(&mut self.wanted);
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                tx.send(
                    paths
                        .into_iter()
                        .map(|p| {
                            let text = head(&repo, &p);
                            (p, text)
                        })
                        .collect(),
                )
            });
            self.heads = Some(rx);
        }
    }

    pub fn repo(&self) -> Option<Repository> {
        Some(Repository { root: self.root.clone()?, git: self.git.clone()? })
    }

    pub fn request_refresh(&mut self) {
        self.pending_refresh = true;
    }

    pub fn take_head_requests(&mut self) -> bool {
        std::mem::take(&mut self.head_reload)
    }

    /// Runs a git operation off the UI thread; the status refreshes when it ends.
    pub fn run_op(&mut self, label: &str, f: impl FnOnce(&Repository) -> Result<String, String> + Send + 'static) {
        let Some(repo) = self.repo() else { return };
        let (tx, rx) = channel();
        let l = label.to_string();
        self.busy = Some(label.to_string());
        std::thread::spawn(move || {
            // What was saved a moment ago is part of it, and what it changes is seen here.
            rustide_rpc::ssh::settle(&repo.root);
            let r = f(&repo);
            rustide_rpc::ssh::settle(&repo.root);
            let _ = tx.send(ScmMsg::Done(l, r));
        });
        self.rx = Some(rx);
    }

    pub fn poll(&mut self, settings: &Settings) -> Vec<String> {
        let mut logs = Vec::new();
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    ScmMsg::Status(st, log, branches) => {
                        match st {
                            Ok(s) => {
                                self.status = s;
                                self.error = None;
                            }
                            Err(e) => self.error = Some(e),
                        }
                        self.log = log;
                        self.branches = branches;
                        self.busy = None;
                        self.head_reload = true;
                    }
                    ScmMsg::Done(label, r) => {
                        match r {
                            Ok(out) => logs.push(format!("> git {label}\n{out}")),
                            Err(e) => {
                                logs.push(format!("> git {label} failed: {e}"));
                                self.error = Some(e);
                            }
                        }
                        self.busy = None;
                        self.pending_refresh = true;
                    }
                }
            }
        }
        // Auto fetch (git.autofetch, every git.autofetchPeriod seconds).
        if settings.bool("git.autofetch", false) && self.root.is_some() {
            let period = Duration::from_secs(settings.get("git.autofetchPeriod").as_u64().unwrap_or(180));
            if self.last_fetch.map(|t| t.elapsed() > period).unwrap_or(true) && self.busy.is_none() {
                self.last_fetch = Some(Instant::now());
                self.run_op("fetch", |r| r.fetch());
            }
        }
        let due = self.last_refresh.map(|t| t.elapsed() > Duration::from_millis(500)).unwrap_or(true);
        if self.pending_refresh && due && self.busy.is_none() {
            if let Some(repo) = self.repo() {
                self.pending_refresh = false;
                self.last_refresh = Some(Instant::now());
                let (tx, rx) = channel();
                self.busy = Some("status".into());
                std::thread::spawn(move || {
                    let st = repo.status();
                    let log = repo.log(50);
                    let br = repo.branches();
                    let _ = tx.send(ScmMsg::Status(st, log, br));
                });
                self.rx = Some(rx);
            }
        }
        logs
    }

    pub fn load_head(&mut self, path: &Path) {
        if let Some(repo) = self.repo() {
            if path.starts_with(&repo.root) && !self.wanted.iter().any(|p| p == path) {
                self.wanted.push(path.into());
            }
        }
    }

    pub fn change_count(&self) -> usize {
        self.status.changes.len() + self.status.staged.len() + self.status.merge.len()
    }

    pub fn status_of(&self, p: &Path) -> Option<rustide_git::Status> {
        self.status.merge.iter().chain(self.status.changes.iter()).chain(self.status.staged.iter()).find(|c| c.path == p).map(|c| c.status)
    }

    /// Whether a folder contains changed files (explorer decorations bubble up).
    pub fn folder_dirty(&self, p: &Path) -> bool {
        self.status.changes.iter().chain(self.status.staged.iter()).any(|c| c.path.starts_with(p))
    }
}

/// The text of a file in the last commit.
fn head(repo: &Repository, path: &Path) -> Option<String> {
    repo.show_head(path).map(|t| t.replace("\r\n", "\n"))
}

/// Quick diff against HEAD (VS Code `quickDiffModel.ts`).
pub fn compute_hunks(d: &mut Document) {
    d.hunks_version = d.version();
    let Some(head) = &d.head_text else {
        d.hunks.clear();
        return;
    };
    let cur = d.ed.model.text();
    let a: Vec<&str> = head.split('\n').collect();
    let b: Vec<&str> = cur.split('\n').collect();
    d.hunks = rustide_text::diff::diff_lines(&a, &b);
}
