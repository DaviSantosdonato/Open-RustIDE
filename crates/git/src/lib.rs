//! Git, driven through the `git` executable exactly like VS Code's built-in git extension
//! (`extensions/git/src/git.ts`): status is `git status -z -uall` with
//! `GIT_OPTIONAL_LOCKS=0`, parsed from the NUL-separated porcelain v1 records.
#![forbid(unsafe_code)]

use rustide_rpc::wsl;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Ignored,
    Conflict,
    TypeChanged,
}

impl Status {
    pub fn letter(self) -> &'static str {
        match self {
            Status::Modified => "M",
            Status::Added => "A",
            Status::Deleted => "D",
            Status::Renamed => "R",
            Status::Copied => "C",
            Status::Untracked => "U",
            Status::Ignored => "I",
            Status::Conflict => "!",
            Status::TypeChanged => "T",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Change {
    pub path: PathBuf,
    pub original: Option<PathBuf>,
    pub status: Status,
}

#[derive(Clone, Debug, Default)]
pub struct RepoStatus {
    pub branch: String,
    pub ahead: usize,
    pub behind: usize,
    pub staged: Vec<Change>,
    pub changes: Vec<Change>,
    pub merge: Vec<Change>,
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub message: String,
}

pub struct Repository {
    pub root: PathBuf,
    pub git: PathBuf,
}

fn code(c: char) -> Option<Status> {
    Some(match c {
        'M' => Status::Modified,
        'A' => Status::Added,
        'D' => Status::Deleted,
        'R' => Status::Renamed,
        'C' => Status::Copied,
        'T' => Status::TypeChanged,
        '?' => Status::Untracked,
        '!' => Status::Ignored,
        _ => return None,
    })
}

/// Parses `git status -z` output (porcelain v1, NUL separated; renames carry the
/// original path as the next record).
pub fn parse_status(root: &Path, out: &str) -> RepoStatus {
    let mut st = RepoStatus::default();
    let mut recs = out.split('\0').filter(|s| !s.is_empty());
    while let Some(r) = recs.next() {
        if r.len() < 4 {
            continue;
        }
        let x = r.chars().next().unwrap();
        let y = r.chars().nth(1).unwrap();
        let path = root.join(&r[3..]);
        let original = if x == 'R' || x == 'C' { recs.next().map(|o| root.join(o)) } else { None };
        let conflict = matches!((x, y), ('D', 'D') | ('A', 'U') | ('U', 'D') | ('U', 'A') | ('D', 'U') | ('A', 'A') | ('U', 'U'));
        if conflict {
            st.merge.push(Change { path, original, status: Status::Conflict });
            continue;
        }
        if x == '?' {
            st.changes.push(Change { path, original, status: Status::Untracked });
            continue;
        }
        if let Some(s) = code(x) {
            st.staged.push(Change { path: path.clone(), original: original.clone(), status: s });
        }
        if let Some(s) = code(y) {
            st.changes.push(Change { path, original, status: s });
        }
    }
    st
}

/// Git in a folder; for one inside WSL, the Git of its Linux.
fn command(git: &Path, dir: &Path, args: &[&str]) -> Command {
    let env = [("GIT_OPTIONAL_LOCKS", "0"), ("LC_ALL", "C")];
    if let Some(at) = wsl::place(dir) {
        let program: Vec<&str> = std::iter::once("git").chain(args.iter().copied()).collect();
        return wsl::wsl(&wsl::args(&at, false, &env, &program));
    }
    let mut c = Command::new(git);
    c.args(args).current_dir(dir).envs(env);
    rustide_rpc::no_console_window(&mut c);
    c
}

/// Makes a repository in the folder.
pub fn init(dir: &Path) -> Result<(), String> {
    let git = rustide_rpc::which("git").unwrap_or_else(|| "git".into());
    let out = command(&git, dir, &["init"]).output().map_err(|e| e.to_string())?;
    out.status.success().then_some(()).ok_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_string())
}

impl Repository {
    /// Finds the repository containing `dir` (`git rev-parse --show-toplevel`).
    pub fn open(dir: &Path, git_path: Option<&str>) -> Option<Repository> {
        let git = match git_path {
            Some(p) if !p.is_empty() => PathBuf::from(p),
            _ if wsl::place(dir).is_some() => "git".into(),
            _ => rustide_rpc::which("git")?,
        };
        let out = command(&git, dir, &["rev-parse", "--show-toplevel"]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let root = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let root = match wsl::place(dir) {
            Some(at) => wsl::to_windows(&at.distro, &root),
            None => PathBuf::from(root),
        };
        let root = std::fs::canonicalize(&root).map(|p| strip_unc(&p)).unwrap_or(root);
        Some(Repository { root, git })
    }

    pub fn run(&self, args: &[&str]) -> Result<String, String> {
        let out = command(&self.git, &self.root, args).output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    /// Like `run`, feeding `input` on stdin.
    fn run_stdin(&self, args: &[&str], input: &str) -> Result<String, String> {
        use std::io::Write;
        let mut c = command(&self.git, &self.root, args);
        c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut child = c.spawn().map_err(|e| e.to_string())?;
        let mut stdin = child.stdin.take().ok_or("sem stdin")?;
        let data = input.as_bytes().to_vec();
        // Written from another thread so a large file cannot deadlock against stdout.
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let _ = writer.join();
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    /// Who last changed each line (`git blame --line-porcelain`). With `contents`, blames that
    /// text instead of the file on disk, so unsaved edits show as not committed yet.
    pub fn blame(&self, path: &Path, contents: Option<&str>) -> Result<Vec<BlameLine>, String> {
        let r = self.rel(path);
        let out = match contents {
            Some(t) => self.run_stdin(&["blame", "--line-porcelain", "--contents", "-", "--", &r], t)?,
            None => self.run(&["blame", "--line-porcelain", "--", &r])?,
        };
        Ok(parse_blame(&out))
    }

    pub fn stash_push(&self, message: &str) -> Result<String, String> {
        let mut args = vec!["stash", "push", "--include-untracked"];
        if !message.trim().is_empty() {
            args.extend(["-m", message.trim()]);
        }
        self.run(&args)
    }

    /// Stashes as (index, description), newest first.
    pub fn stash_list(&self) -> Vec<(usize, String)> {
        self.run(&["stash", "list", "--format=%gs"]).map(|s| s.lines().enumerate().map(|(i, l)| (i, l.to_string())).collect()).unwrap_or_default()
    }

    /// `pop`, `apply` or `drop` on stash `index`.
    pub fn stash(&self, op: &str, index: usize) -> Result<String, String> {
        if !matches!(op, "pop" | "apply" | "drop") {
            return Err(format!("operação de stash desconhecida: {op}"));
        }
        let r = format!("stash@{{{index}}}");
        self.run(&["stash", op, &r])
    }

    pub fn merge(&self, branch: &str) -> Result<String, String> {
        self.run(&["merge", "--no-edit", branch])
    }

    pub fn merge_abort(&self) -> Result<String, String> {
        self.run(&["merge", "--abort"])
    }

    pub fn status(&self) -> Result<RepoStatus, String> {
        let out = self.run(&["status", "-z", "-uall"])?;
        let mut st = parse_status(&self.root, &out);
        st.branch = self.run(&["rev-parse", "--abbrev-ref", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_else(|_| "(no branch)".into());
        if let Ok(ab) = self.run(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]) {
            let mut it = ab.split_whitespace();
            st.ahead = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            st.behind = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        }
        Ok(st)
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }

    pub fn stage(&self, paths: &[PathBuf]) -> Result<(), String> {
        let rels: Vec<String> = paths.iter().map(|p| self.rel(p)).collect();
        let mut args = vec!["add", "-A", "--"];
        args.extend(rels.iter().map(String::as_str));
        self.run(&args).map(|_| ())
    }

    pub fn unstage(&self, paths: &[PathBuf]) -> Result<(), String> {
        let rels: Vec<String> = paths.iter().map(|p| self.rel(p)).collect();
        let mut args = vec!["reset", "-q", "HEAD", "--"];
        args.extend(rels.iter().map(String::as_str));
        self.run(&args).map(|_| ())
    }

    /// Discard changes: tracked files are checked out, untracked ones deleted.
    pub fn discard(&self, change: &Change) -> Result<(), String> {
        if change.status == Status::Untracked {
            return std::fs::remove_file(&change.path).map_err(|e| e.to_string());
        }
        let r = self.rel(&change.path);
        self.run(&["checkout", "-q", "--", &r]).map(|_| ())
    }

    pub fn commit(&self, message: &str, all: bool) -> Result<String, String> {
        let mut args = vec!["commit", "--quiet", "-m", message];
        if all {
            args.insert(1, "--all");
        }
        self.run(&args)
    }

    /// The file's content at HEAD (for the gutter diff), `None` if new.
    pub fn show_head(&self, path: &Path) -> Option<String> {
        let spec = format!("HEAD:{}", self.rel(path));
        self.run(&["show", &spec]).ok()
    }

    /// The file as staged in the index (`git show :path`).
    pub fn show_index(&self, path: &Path) -> Option<String> {
        let spec = format!(":{}", self.rel(path));
        self.run(&["show", &spec]).ok()
    }

    /// One end of a merge in a file with conflicts: 1 the common ancestor, 2 the version here, 3
    /// the one coming in. `None` when that end does not have the file.
    pub fn show_stage(&self, stage: u8, path: &Path) -> Option<String> {
        self.run(&["show", &format!(":{stage}:{}", self.rel(path))]).ok()
    }

    fn state_file(&self, name: &str) -> Option<PathBuf> {
        let p = self.run(&["rev-parse", "--git-path", name]).ok()?;
        Some(self.root.join(p.trim()))
    }

    /// What is under way: a `merge`, a `rebase`, a `cherry-pick` or a `revert`.
    pub fn in_progress(&self) -> Option<&'static str> {
        [("rebase-merge", "rebase"), ("rebase-apply", "rebase"), ("MERGE_HEAD", "merge"), ("CHERRY_PICK_HEAD", "cherry-pick"), ("REVERT_HEAD", "revert")]
            .into_iter()
            .find(|(f, _)| self.state_file(f).is_some_and(|p| p.exists()))
            .map(|x| x.1)
    }

    /// The message git wrote for the commit that ends the merge.
    pub fn merge_message(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.state_file("MERGE_MSG")?).ok()?;
        let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
        Some(lines.join("\n").trim().to_string()).filter(|m| !m.is_empty())
    }

    pub fn diff(&self, path: &Path, staged: bool) -> String {
        let r = self.rel(path);
        let mut args = vec!["diff", "--no-color"];
        if staged {
            args.push("--cached");
        }
        args.push("--");
        args.push(&r);
        self.run(&args).unwrap_or_default()
    }

    pub fn log(&self, n: usize) -> Vec<Commit> {
        let count = format!("-n{n}");
        parse_log(&self.run(&["log", &count, "--pretty=format:%h%x1f%an%x1f%ar%x1f%s%x1e"]).unwrap_or_default())
    }

    /// The last `n` commits that touched `path`, following renames. `date` holds the Unix time.
    pub fn file_log(&self, path: &Path, n: usize) -> Vec<Commit> {
        let count = format!("-n{n}");
        let r = self.rel(path);
        parse_log(&self.run(&["log", &count, "--follow", "--pretty=format:%h%x1f%an%x1f%at%x1f%s%x1e", "--", &r]).unwrap_or_default())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlameLine {
    pub hash: String,
    pub author: String,
    /// Unix time of the commit.
    pub time: i64,
    pub summary: String,
    /// The line has no commit yet (edited in the buffer or not committed).
    pub uncommitted: bool,
}

pub fn parse_blame(out: &str) -> Vec<BlameLine> {
    let mut lines = Vec::new();
    let mut cur = BlameLine { hash: String::new(), author: String::new(), time: 0, summary: String::new(), uncommitted: false };
    for l in out.lines() {
        if l.starts_with('\t') {
            lines.push(cur.clone());
            continue;
        }
        let (k, v) = l.split_once(' ').unwrap_or((l, ""));
        match k {
            "author" => cur.author = v.to_string(),
            "author-time" => cur.time = v.parse().unwrap_or(0),
            "summary" => cur.summary = v.to_string(),
            _ if k.len() == 40 || k.len() == 64 => {
                cur.hash = k[..8].to_string();
                cur.uncommitted = k.bytes().all(|b| b == b'0');
            }
            _ => {}
        }
    }
    lines
}

fn parse_log(out: &str) -> Vec<Commit> {
    out.split('\x1e')
        .filter_map(|r| {
            let f: Vec<&str> = r.trim().split('\x1f').collect();
            (f.len() == 4).then(|| Commit { hash: f[0].into(), author: f[1].into(), date: f[2].into(), message: f[3].into() })
        })
        .collect()
}

impl Repository {
    pub fn branches(&self) -> Vec<String> {
        self.run(&["branch", "--format=%(refname:short)"]).map(|s| s.lines().map(String::from).collect()).unwrap_or_default()
    }

    pub fn checkout(&self, branch: &str) -> Result<(), String> {
        self.run(&["checkout", "-q", branch]).map(|_| ())
    }

    pub fn create_branch(&self, name: &str) -> Result<(), String> {
        self.run(&["checkout", "-q", "-b", name]).map(|_| ())
    }

    pub fn pull(&self) -> Result<String, String> {
        self.run(&["pull", "--no-rebase"])
    }
    /// Pushes; a branch that is only here yet is published on the first remote.
    pub fn push(&self) -> Result<String, String> {
        if self.run(&["rev-parse", "--abbrev-ref", "@{upstream}"]).is_ok() {
            return self.run(&["push"]);
        }
        let remotes = self.run(&["remote"])?;
        let remote = remotes.lines().find(|r| *r == "origin").or(remotes.lines().next()).ok_or("no remote")?;
        self.run(&["push", "-u", remote, "HEAD"])
    }

    /// Pushes over what is there, but only if nobody else pushed since the last fetch.
    pub fn push_force(&self) -> Result<String, String> {
        self.run(&["push", "--force-with-lease"])
    }

    pub fn add_remote(&self, name: &str, url: &str) -> Result<String, String> {
        self.run(&["remote", "add", "--", name, url])
    }

    pub fn last_message(&self) -> String {
        self.run(&["log", "-1", "--pretty=%B"]).map(|m| m.trim().to_string()).unwrap_or_default()
    }

    /// Redoes the last commit with what is staged (or everything) and, if given, a new message.
    pub fn amend(&self, message: &str, all: bool) -> Result<String, String> {
        let mut args = vec!["commit", "--quiet", "--amend"];
        if all {
            args.push("--all");
        }
        args.extend(if message.is_empty() { vec!["--no-edit"] } else { vec!["-m", message] });
        self.run(&args)
    }

    /// Takes the last commit back; its changes stay, staged.
    pub fn undo_commit(&self) -> Result<String, String> {
        if self.run(&["rev-parse", "--verify", "-q", "HEAD~1"]).is_ok() {
            self.run(&["reset", "--soft", "HEAD~1"])
        } else {
            self.run(&["update-ref", "-d", "HEAD"])
        }
    }

    pub fn delete_branch(&self, name: &str, force: bool) -> Result<String, String> {
        self.run(&["branch", if force { "-D" } else { "-d" }, "--", name])
    }

    pub fn rename_branch(&self, name: &str) -> Result<String, String> {
        self.run(&["branch", "-m", "--", name])
    }

    /// Branches of the remotes that have no branch of the same name here.
    pub fn remote_branches(&self) -> Vec<String> {
        let here = self.branches();
        self.run(&["branch", "-r", "--format=%(refname:short) %(symref)"])
            .unwrap_or_default()
            .lines()
            // `origin/HEAD` only points at another one.
            .filter_map(|l| l.strip_suffix(' ').or((!l.contains(' ')).then_some(l)))
            .filter(|b| b.split_once('/').is_some_and(|(_, n)| !here.iter().any(|h| h == n)))
            .map(String::from)
            .collect()
    }

    pub fn checkout_remote(&self, branch: &str) -> Result<String, String> {
        self.run(&["checkout", "-q", "--track", branch])
    }

    /// `op`: rebase onto a branch, or `--continue` / `--abort` of the one under way.
    pub fn rebase(&self, op: &str) -> Result<String, String> {
        if op.starts_with('-') && !["--continue", "--abort", "--skip"].contains(&op) {
            return Err(format!("invalid branch: {op}"));
        }
        // The message of each commit stays as it is: no editor opens.
        self.run(&["-c", "core.editor=true", "rebase", op])
    }

    pub fn tags(&self) -> Vec<String> {
        self.run(&["tag", "--sort=-creatordate"]).map(|s| s.lines().map(String::from).collect()).unwrap_or_default()
    }

    pub fn create_tag(&self, name: &str) -> Result<String, String> {
        self.run(&["tag", "--", name])
    }

    pub fn delete_tag(&self, name: &str) -> Result<String, String> {
        self.run(&["tag", "-d", "--", name])
    }

    pub fn push_tags(&self) -> Result<String, String> {
        self.run(&["push", "--tags"])
    }

    pub fn cherry_pick(&self, hash: &str) -> Result<String, String> {
        self.run(&["cherry-pick", hash])
    }

    /// A new commit that does the opposite of `hash`.
    pub fn revert(&self, hash: &str) -> Result<String, String> {
        self.run(&["revert", "--no-edit", hash])
    }

    /// The files a commit changed, against its first parent.
    pub fn commit_files(&self, hash: &str) -> Vec<(Status, PathBuf)> {
        let out = self.run(&["show", "-m", "--first-parent", "--no-renames", "--name-status", "--format=", "-z", hash]).unwrap_or_default();
        let parts: Vec<&str> = out.split('\0').map(|p| p.trim_start_matches('\n')).filter(|p| !p.is_empty()).collect();
        parts
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                let status = match c[0] {
                    "A" => Status::Added,
                    "D" => Status::Deleted,
                    _ => Status::Modified,
                };
                (status, self.root.join(c[1]))
            })
            .collect()
    }

    /// A file as it was in `rev` (`abc123`, `abc123~1`).
    pub fn show_at(&self, rev: &str, path: &Path) -> Option<String> {
        self.run(&["show", &format!("{rev}:{}", self.rel(path))]).ok()
    }

    /// Makes `content` the staged version of a file git already follows; the file on disk stays.
    pub fn stage_content(&self, path: &Path, content: &str) -> Result<String, String> {
        let r = self.rel(path);
        let entry = self.run(&["ls-files", "-s", "--", &r])?;
        let mode = entry.split(' ').next().filter(|m| !m.is_empty()).ok_or("not in the index")?.to_string();
        let hash = self.run_stdin(&["hash-object", "-w", "--stdin"], content)?;
        self.run(&["update-index", "--cacheinfo", &format!("{mode},{},{r}", hash.trim())])
    }
    pub fn fetch(&self) -> Result<String, String> {
        self.run(&["fetch", "--all", "--prune"])
    }
}

/// Clones `url` into a new folder inside `parent` and returns it.
pub fn clone(git: &Path, url: &str, parent: &Path) -> Result<PathBuf, String> {
    let name = url.trim_end_matches('/').rsplit(['/', ':', '\\']).next().unwrap_or("").trim_end_matches(".git").to_string();
    if name.is_empty() || name.starts_with('.') {
        return Err(format!("invalid address: {url}"));
    }
    let dir = parent.join(&name);
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    // Without a terminal to ask in, a private address fails instead of waiting forever.
    let mut c = command(git, parent, &["-c", "core.askPass=true", "clone", "--recurse-submodules", "--", url, &name]);
    c.env("GIT_TERMINAL_PROMPT", "0").stdin(std::process::Stdio::null());
    let out = c.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(dir)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn strip_unc(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(inside) = wsl::plain(&s) {
        return PathBuf::from(inside);
    }
    match s.strip_prefix(r"\\?\") {
        Some(r) => PathBuf::from(r),
        None => p.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stash, blame of unsaved text and merge against a real temporary repository.
    #[test]
    fn stash_blame_and_merge_in_a_real_repo() {
        let Some(git) = rustide_rpc::which("git") else { return };
        let dir = std::env::temp_dir().join(format!("rustide-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |args: &[&str]| {
            let mut c = Command::new(&git);
            c.args(args)
                .current_dir(&dir)
                .env("GIT_AUTHOR_NAME", "Ana")
                .env("GIT_AUTHOR_EMAIL", "a@x")
                .env("GIT_COMMITTER_NAME", "Ana")
                .env("GIT_COMMITTER_EMAIL", "a@x");
            assert!(c.output().unwrap().status.success(), "git {args:?}");
        };
        sh(&["init", "-q", "-b", "main"]);
        sh(&["config", "user.name", "Ana"]);
        sh(&["config", "user.email", "a@x"]);
        sh(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("a.txt"), "um\ndois\n").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-q", "-m", "primeiro"]);
        let r = Repository::open(&dir, None).unwrap();
        let f = r.root.join("a.txt");

        let b = r.blame(&f, Some("um\nnovo\ndois\n")).unwrap();
        assert_eq!(b.len(), 3);
        assert_eq!((b[0].author.as_str(), b[0].summary.as_str()), ("Ana", "primeiro"));
        assert!(b[1].uncommitted && !b[2].uncommitted);

        std::fs::write(&f, "um\ndois\ntres\n").unwrap();
        r.stash_push("teste").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap().replace("\r\n", "\n"), "um\ndois\n");
        let list = r.stash_list();
        assert_eq!(list.len(), 1);
        assert!(list[0].1.contains("teste"));
        r.stash("pop", 0).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("tres"));
        assert!(r.stash_list().is_empty());
        assert!(r.stash("rm -rf", 0).is_err());

        sh(&["commit", "-q", "-am", "tres"]);
        sh(&["checkout", "-q", "-b", "outra"]);
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        sh(&["add", "."]);
        sh(&["commit", "-q", "-m", "b"]);
        sh(&["checkout", "-q", "main"]);
        r.merge("outra").unwrap();
        assert!(r.root.join("b.txt").exists());

        // A commit's files, taking it back, redoing it, branches and tags.
        let last = r.log(1)[0].hash.clone();
        assert_eq!(r.commit_files(&last), vec![(Status::Added, r.root.join("b.txt"))]);
        assert_eq!(r.show_at(&last, &r.root.join("b.txt")).unwrap().trim(), "b");
        assert!(r.show_at(&format!("{last}~1"), &r.root.join("b.txt")).is_none());
        r.undo_commit().unwrap();
        assert_eq!(r.status().unwrap().staged.len(), 1);
        r.commit("b de novo", false).unwrap();
        r.amend("b outra vez", false).unwrap();
        assert_eq!(r.last_message(), "b outra vez");
        let made = r.log(1)[0].hash.clone();
        r.revert(&made).unwrap();
        assert!(!r.root.join("b.txt").exists());
        assert!(r.delete_branch("outra", false).is_err(), "its commit is nowhere else");
        r.delete_branch("outra", true).unwrap();
        r.rename_branch("principal").unwrap();
        assert_eq!(r.branches(), ["principal"]);
        r.create_tag("v1").unwrap();
        assert_eq!(r.tags(), ["v1"]);
        r.delete_tag("v1").unwrap();

        // Staging a text that is not the one on disk.
        std::fs::write(&f, "UM\ndois\nTRES\n").unwrap();
        r.stage_content(&f, "UM\ndois\ntres\n").unwrap();
        assert_eq!(r.show_index(&f).unwrap(), "UM\ndois\ntres\n");
        let st = r.status().unwrap();
        assert_eq!((st.staged.len(), st.changes.len()), (1, 1));
        sh(&["commit", "-q", "-m", "um"]);
        sh(&["checkout", "-q", "--", "."]);

        // Rebase, a clone, its remote branches and publishing a new one.
        r.create_branch("lado").unwrap();
        std::fs::write(dir.join("c.txt"), "c\n").unwrap();
        r.stage(&[r.root.join("c.txt")]).unwrap();
        r.commit("c", false).unwrap();
        r.checkout("principal").unwrap();
        std::fs::write(dir.join("d.txt"), "d\n").unwrap();
        r.stage(&[r.root.join("d.txt")]).unwrap();
        r.commit("d", false).unwrap();
        r.checkout("lado").unwrap();
        r.rebase("principal").unwrap();
        assert!(r.root.join("d.txt").exists() && r.root.join("c.txt").exists());
        assert!(r.rebase("--exec=x").is_err());
        r.checkout("principal").unwrap();
        let copies = std::env::temp_dir().join(format!("rustide-clones-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&copies);
        std::fs::create_dir_all(&copies).unwrap();
        let copy = clone(&git, &r.root.to_string_lossy(), &copies).unwrap();
        assert!(clone(&git, &r.root.to_string_lossy(), &copies).is_err(), "the folder is taken");
        let c = Repository::open(&copy, None).unwrap();
        assert_eq!(c.remote_branches(), ["origin/lado"]);
        c.checkout_remote("origin/lado").unwrap();
        c.create_branch("nova").unwrap();
        c.push().unwrap();
        assert!(r.branches().contains(&"nova".to_string()));
        let _ = std::fs::remove_dir_all(&copies);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blame_porcelain() {
        let out = "aaaaaaaabbbbbbbbccccccccddddddddeeeeeeee 1 1 1\nauthor Ana\nauthor-time 1700000000\nsummary Primeiro\nfilename a.rs\n\tfn a() {}\n0000000000000000000000000000000000000000 2 2 1\nauthor Not Committed Yet\nauthor-time 1800000000\nsummary Version of a.rs from a.rs\nfilename a.rs\n\tlet x = 1;\n";
        let b = parse_blame(out);
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].author.as_str(), b[0].time, b[0].summary.as_str(), b[0].uncommitted), ("Ana", 1_700_000_000, "Primeiro", false));
        assert!(b[1].uncommitted);
        assert_eq!(b[0].hash, "aaaaaaaa");
    }
    #[test]
    fn porcelain() {
        let root = Path::new("/r");
        let st = parse_status(root, "M  a.rs\0 M b.rs\0R  new.rs\0old.rs\0?? c.txt\0UU d.rs\0");
        assert_eq!(st.staged.len(), 2);
        assert_eq!(st.staged[1].status, Status::Renamed);
        assert_eq!(st.staged[1].original.as_deref(), Some(root.join("old.rs").as_path()));
        assert_eq!(st.changes.len(), 2);
        assert_eq!(st.changes[1].status, Status::Untracked);
        assert_eq!(st.merge.len(), 1);
    }

    /// The ends of a conflict, what is under way and the message git left, in a merge and a rebase.
    #[test]
    fn a_conflict_seen_from_both_ends() {
        let Some(git) = rustide_rpc::which("git") else { return };
        let dir = std::env::temp_dir().join(format!("rustide-git-conflito-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |args: &[&str]| Command::new(&git).args(args).current_dir(&dir).env("GIT_EDITOR", "true").output().unwrap().status.success();
        sh(&["init", "-q", "-b", "main"]);
        for (k, v) in [("user.name", "Ana"), ("user.email", "a@x"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
            sh(&["config", k, v]);
        }
        let file = dir.join("a.txt");
        let save = |t: &str| {
            std::fs::write(&file, t).unwrap();
            assert!(sh(&["add", "."]) && sh(&["commit", "-qm", t.trim()]));
        };
        save("base\n");
        sh(&["checkout", "-qb", "outra"]);
        save("deles\n");
        sh(&["checkout", "-q", "main"]);
        save("nosso\n");
        let r = Repository { root: dir.clone(), git: git.clone() };
        assert_eq!((r.in_progress(), r.show_stage(1, &file)), (None, None));
        assert!(!sh(&["merge", "outra"]));
        assert_eq!([1, 2, 3].map(|n| r.show_stage(n, &file).unwrap()), ["base\n", "nosso\n", "deles\n"]);
        assert_eq!(r.in_progress(), Some("merge"));
        assert_eq!(r.merge_message().unwrap().lines().next(), Some("Merge branch 'outra'"));
        assert!(sh(&["merge", "--abort"]));
        assert!(!sh(&["rebase", "outra"]));
        assert_eq!(r.in_progress(), Some("rebase"));
        assert!(sh(&["rebase", "--abort"]));
        assert_eq!(r.in_progress(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
