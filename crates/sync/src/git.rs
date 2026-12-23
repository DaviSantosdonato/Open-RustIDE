//! The shared file in a Git repository, on a branch of its own. It uses the system's `git` with
//! the sign-in it already has, and no working copy: the file goes in and out as an object.

use crate::{Error, Store, FILE};
use rustide_rpc::{end_tree, no_console_window, which};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const BRANCH: &str = "refs/heads/open-rustide";

pub struct Repo<'a> {
    git: PathBuf,
    dir: PathBuf,
    url: String,
    asked: bool,
    stop: &'a AtomicBool,
    /// The commit read, which the next one follows.
    head: Option<String>,
}

struct Said {
    ok: bool,
    out: String,
    err: String,
}

/// What is wrong with an address, before anything is sent to it.
pub fn valid(url: &str) -> bool {
    let url = url.trim();
    let user = url.split_once("://").and_then(|(_, r)| r.split('/').next()?.rsplit_once('@')).map(|(u, _)| u);
    !url.is_empty() && !url.starts_with('-') && !url.contains("::") && !url.contains(char::is_whitespace) && !user.is_some_and(is_secret)
}

/// A password or key inside the address: it would be saved as plain text.
pub fn has_secret(url: &str) -> bool {
    url.split_once("://").and_then(|(_, r)| r.split('/').next()?.rsplit_once('@')).is_some_and(|(u, _)| is_secret(u))
}

fn is_secret(user: &str) -> bool {
    user.contains(':') || user.len() >= 30 || ["ghp_", "github_pat_", "glpat-"].iter().any(|p| user.starts_with(p))
}

/// The address anyone would use to read the repository, for the services where it is known.
fn open_address(url: &str) -> Option<String> {
    if let Some((scheme, rest)) = url.split_once("://").filter(|(s, _)| s.starts_with("http")) {
        let (host, path) = rest.split_once('/')?;
        return Some(format!("{scheme}://{}/{path}", host.rsplit_once('@').map_or(host, |(_, h)| h)));
    }
    let rest = url.strip_prefix("ssh://").unwrap_or(url);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let (host, path) = rest.split_once([':', '/'])?;
    ["github.com", "gitlab.com", "bitbucket.org", "codeberg.org"].contains(&host).then(|| format!("https://{host}/{path}"))
}

impl<'a> Repo<'a> {
    pub fn open(dir: &Path, url: &str, asked: bool, check: bool, stop: &'a AtomicBool) -> Result<Repo<'a>, Error> {
        let git = which("git").ok_or(Error::NoGit)?;
        let repo = Repo { git, dir: dir.into(), url: url.trim().into(), asked, stop, head: None };
        if !valid(url) {
            return Err(Error::Refused(url.into()));
        }
        if check {
            repo.refuse_public()?;
        }
        if !dir.join("HEAD").is_file() {
            std::fs::create_dir_all(dir).map_err(|e| Error::Said(e.to_string()))?;
            repo.must(&["init", "-q", "--bare", "."], None)?;
        }
        Ok(repo)
    }

    /// A repository that answers someone who did not sign in is open to everyone.
    fn refuse_public(&self) -> Result<(), Error> {
        let Some(open) = open_address(&self.url) else { return Ok(()) };
        std::fs::create_dir_all(&self.dir).map_err(|e| Error::Said(e.to_string()))?;
        let r = self.run(&["-c", "credential.helper=", "-c", "http.extraHeader=", "ls-remote", "--", &open], None, false)?;
        if r.ok {
            Err(Error::Public)
        } else {
            Ok(())
        }
    }

    fn run(&self, args: &[&str], input: Option<&str>, may_ask: bool) -> Result<Said, Error> {
        let mut c = Command::new(&self.git);
        // The commits carry no name and no address of the person.
        c.args(["-c", "user.name=Open RustIDE", "-c", "user.email=sync@open-rustide.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]);
        c.args(args).current_dir(&self.dir).env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0");
        for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY"] {
            c.env_remove(k);
        }
        if !may_ask {
            c.env("GCM_INTERACTIVE", "never").env("GIT_ASKPASS", "").env("SSH_ASKPASS", "");
        }
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        no_console_window(&mut c);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let mut child = c.spawn().map_err(|e| Error::Said(e.to_string()))?;
        let read = |p: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut v = Vec::new();
                if let Some(mut p) = p {
                    let _ = p.by_ref().take(crate::MAX_ALL).read_to_end(&mut v);
                }
                String::from_utf8_lossy(&v).into_owned()
            })
        };
        let out = read(child.stdout.take().map(|p| Box::new(p) as _));
        let err = read(child.stderr.take().map(|p| Box::new(p) as _));
        if let (Some(mut i), text) = (child.stdin.take(), input.unwrap_or_default().to_string()) {
            std::thread::spawn(move || i.write_all(text.as_bytes()));
        }
        // Someone signing in takes a while; a line that hangs does not get to.
        let until = Instant::now() + Duration::from_secs(if may_ask { 300 } else { 60 });
        loop {
            match child.try_wait() {
                Ok(Some(s)) => {
                    let text = |t: std::thread::JoinHandle<String>| t.join().unwrap_or_default();
                    return Ok(Said { ok: s.success(), out: text(out), err: text(err) });
                }
                Ok(None) if self.stop.load(Ordering::Relaxed) => {
                    end_tree(child, cfg!(unix));
                    return Err(Error::Stopped);
                }
                Ok(None) if Instant::now() > until => {
                    end_tree(child, cfg!(unix));
                    return Err(Error::Said("timeout".into()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(15)),
                Err(e) => return Err(Error::Said(e.to_string())),
            }
        }
    }

    fn must(&self, args: &[&str], input: Option<&str>) -> Result<String, Error> {
        let r = self.run(args, input, self.asked)?;
        if r.ok {
            return Ok(r.out);
        }
        Err(self.why(&r.err))
    }

    fn why(&self, err: &str) -> Error {
        let last = err.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("git").to_string();
        let shut = [
            "Authentication failed",
            "could not read Username",
            "could not read Password",
            "Permission denied",
            "Repository not found",
            "not appear to be a git repository",
            " 403",
            " 401",
            "terminal prompts disabled",
        ];
        match err.lines().find(|l| shut.iter().any(|s| l.contains(s))) {
            Some(l) => Error::Refused(l.trim().into()),
            None => Error::Said(last),
        }
    }
}

impl Store for Repo<'_> {
    fn read(&mut self) -> Result<Option<String>, Error> {
        let list = self.must(&["ls-remote", "--", &self.url, BRANCH], None)?;
        self.head = list.split_whitespace().next().map(String::from);
        let Some(head) = &self.head else { return Ok(None) };
        if !self.run(&["cat-file", "-e", &format!("{head}^{{commit}}")], None, false)?.ok {
            self.must(&["fetch", "-q", "--no-tags", "--depth", "1", "--", &self.url, BRANCH], None)?;
            // The branch can have moved between the two questions.
            self.head = Some(self.must(&["rev-parse", "FETCH_HEAD"], None)?.trim().to_string());
        }
        let head = self.head.clone().unwrap_or_default();
        let r = self.run(&["cat-file", "blob", &format!("{head}:{FILE}")], None, false)?;
        Ok(r.ok.then_some(r.out))
    }

    fn write(&mut self, text: &str) -> Result<bool, Error> {
        let blob = self.must(&["hash-object", "-w", "--stdin"], Some(text))?;
        let tree = self.must(&["mktree"], Some(&format!("100644 blob {}\t{FILE}\n", blob.trim())))?;
        let mut args = vec!["commit-tree", tree.trim(), "-m", "Open RustIDE"];
        if let Some(h) = &self.head {
            args.extend(["-p", h]);
        }
        let commit = self.must(&args, None)?;
        // Without force: it only goes in if nobody wrote in the meantime.
        let r = self.run(&["push", "-q", "--", &self.url, &format!("{}:{BRANCH}", commit.trim())], None, self.asked)?;
        if r.ok {
            return Ok(true);
        }
        if ["rejected", "cannot lock ref", "non-fast-forward", "fetch first"].iter().any(|s| r.err.contains(s)) && !r.err.contains("hook declined") {
            return Ok(false);
        }
        Err(self.why(&r.err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for u in ["https://github.com/a/b.git", "git@github.com:a/b.git", "ssh://git@host:22/a", "C:/pasta/repo.git", "https://davi@bitbucket.org/a/b"] {
            assert!(valid(u), "{u}");
        }
        for u in ["", "--upload-pack=x", "ext::sh -c x", "https://eu:senha@github.com/a/b", "https://ghp_abc@github.com/a/b"] {
            assert!(!valid(u), "{u}");
        }
        assert!(has_secret("https://eu:senha@github.com/a/b") && !has_secret("git@github.com:a/b.git"));
        let open = |u| open_address(u).unwrap_or_default();
        assert_eq!(open("git@github.com:a/b.git"), "https://github.com/a/b.git");
        assert_eq!(open("ssh://git@gitlab.com/a/b"), "https://gitlab.com/a/b");
        assert_eq!(open("https://davi@github.com/a/b"), "https://github.com/a/b");
        assert_eq!((open("git@meu-servidor:a/b"), open("C:/pasta/repo.git")), (String::new(), String::new()));
    }

    /// Asks GitHub, only to read: `cargo test -p rustide-sync -- --ignored`.
    #[test]
    #[ignore]
    fn a_public_repository_is_refused() {
        let dir = std::env::temp_dir().join(format!("rustide-sync-publico-{}", std::process::id()));
        let stop = AtomicBool::new(false);
        let open = |url| Repo::open(&dir, url, false, true, &stop);
        for url in ["https://github.com/OpenWorld-lab/Open-RustIDE.git", "git@github.com:OpenWorld-lab/Open-RustIDE.git"] {
            assert_eq!(open(url).err(), Some(Error::Public), "{url}");
        }
        // One that does not exist answers like a private one: it passes here and does not let in.
        let r = open("https://github.com/OpenWorld-lab/nao-existe-este-repositorio.git").and_then(|mut r| r.read());
        assert!(matches!(r, Err(Error::Refused(_))), "{r:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
