//! The engine at work: a thread that looks at both sides every little while, and at once when
//! something is saved.

use super::{Engine, Event, Options, Ssh};
use rustide_rpc::ssh;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Wanted {
    /// Looks asked for and finished, to wait for one that began after now.
    asked: u64,
    done: u64,
    stop: bool,
    /// The person asked for the connection again.
    again: bool,
    held: HashSet<PathBuf>,
    solve: Vec<(PathBuf, bool)>,
    online: bool,
}

#[derive(Default)]
struct Shared {
    wanted: Mutex<Wanted>,
    bell: Condvar,
}

pub struct Mirror {
    pub host: String,
    /// The folder there and its copy here.
    pub path: String,
    pub root: PathBuf,
    pub rx: Receiver<Event>,
    shared: Arc<Shared>,
    aside: Arc<Mutex<Vec<(PathBuf, PathBuf)>>>,
}

const EVERY: Duration = Duration::from_secs(2);

/// Refused by the person or by the computer: trying again by itself would only ask again.
fn for_good(why: &str) -> bool {
    ["Permission denied", "Host key verification failed", "REMOTE HOST IDENTIFICATION", "Too many authentication failures"].iter().any(|w| why.contains(w))
}

impl Mirror {
    /// Starts copying a folder of `host` and keeping both sides the same. `wake` is called when
    /// there is an event to read.
    pub fn start(host: &str, path: &str, opt: Options, wake: impl Fn() + Send + 'static) -> Option<Mirror> {
        let root = ssh::to_local(host, path);
        let at = ssh::place(&root)?;
        let state = ssh::root()?.join(".estado").join(format!("{}.json", super::hash(format!("{host}\n{}", at.path).as_bytes())));
        let (tx, rx) = channel();
        let shared: Arc<Shared> = Default::default();
        let aside: Arc<Mutex<Vec<(PathBuf, PathBuf)>>> = Default::default();
        let tell = move |e: Event| {
            let _ = tx.send(e);
            wake();
        };
        let tell = Arc::new(Mutex::new(tell));
        let say = tell.clone();
        let mut engine = Engine::new(Box::new(Ssh(host.into())), &at.path, &root, &state, opt, Box::new(move |e| say.lock().unwrap()(e)));
        let (sh, side, name) = (shared.clone(), aside.clone(), host.to_string());
        std::thread::Builder::new()
            .name("ssh-mirror".into())
            .spawn(move || {
                let say = |e: Event| tell.lock().unwrap()(e);
                let mut wait = Duration::ZERO;
                let mut fails = 0;
                loop {
                    let (now, solve) = {
                        let mut w = sh.wanted.lock().unwrap();
                        let until = Instant::now() + wait;
                        while !w.stop && !w.again && (w.asked == w.done || (!w.online && fails > 0)) && Instant::now() < until {
                            // Without a connection, who waits for a look does not wait for nothing.
                            if !w.online && fails > 0 && w.asked != w.done {
                                w.done = w.asked;
                                sh.bell.notify_all();
                            }
                            let left = until.saturating_duration_since(Instant::now());
                            w = sh.bell.wait_timeout(w, left).unwrap().0;
                        }
                        if w.stop {
                            return;
                        }
                        w.again = false;
                        engine.held = w.held.clone();
                        (w.asked, std::mem::take(&mut w.solve))
                    };
                    let mut r: io::Result<()> = Ok(());
                    for (p, mine) in solve {
                        r = r.and(engine.solve(&p, mine).map(|_| ()));
                    }
                    let r = r.and_then(|_| engine.pass());
                    *side.lock().unwrap() = engine.conflicts.keys().filter_map(|k| Some((engine.local(k), engine.conflicts[k].theirs.clone()?))).collect();
                    let mut w = sh.wanted.lock().unwrap();
                    let was = w.online;
                    w.online = r.is_ok();
                    match r {
                        Ok(()) => {
                            if !was {
                                say(Event::Online);
                            }
                            (wait, fails) = (EVERY, 0);
                        }
                        Err(e) => {
                            fails += 1;
                            let why = e.to_string();
                            // The folder is not there, or there is no way in: nothing changes by waiting.
                            let stay = for_good(&why) || matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::FileTooLarge);
                            wait = if stay { Duration::from_secs(86_400) } else { Duration::from_secs((fails * 5).min(30)) };
                            if was || fails == 1 {
                                say(Event::Offline { why, wait: stay });
                            }
                        }
                    }
                    w.done = w.done.max(now);
                    sh.bell.notify_all();
                }
            })
            .ok()?;
        let m = Mirror { host: name, path: at.path, root, rx, shared, aside };
        let (sh, root) = (m.shared.clone(), m.root.clone());
        ssh::set_settle(Some(Arc::new(move |p: &Path| {
            if p.starts_with(&root) || root.starts_with(p) {
                settle(&sh);
            }
        })));
        Some(m)
    }

    /// Looks at both sides now.
    pub fn poke(&self) {
        self.shared.wanted.lock().unwrap().asked += 1;
        self.shared.bell.notify_all();
    }

    /// Tries the connection again now.
    pub fn reconnect(&self) {
        self.shared.wanted.lock().unwrap().again = true;
        self.shared.bell.notify_all();
    }

    pub fn online(&self) -> bool {
        self.shared.wanted.lock().unwrap().online
    }

    /// The files open with changes not saved: news from there wait for them.
    pub fn hold(&self, files: HashSet<PathBuf>) {
        self.shared.wanted.lock().unwrap().held = files;
    }

    /// Chooses the version of a file that changed on both sides.
    pub fn solve(&self, path: &Path, mine: bool) {
        self.shared.wanted.lock().unwrap().solve.push((path.into(), mine));
        self.poke();
    }

    /// The version of there of a file that changed on both sides.
    pub fn theirs(&self, path: &Path) -> Option<PathBuf> {
        self.aside.lock().unwrap().iter().find(|(p, _)| p == path).map(|x| x.1.clone())
    }
}

/// Waits for a look that begins after now to end. The window waits less.
fn settle(sh: &Shared) {
    let mut w = sh.wanted.lock().unwrap();
    if !w.online {
        return;
    }
    w.asked += 1;
    let mine = w.asked;
    sh.bell.notify_all();
    let until = Instant::now() + Duration::from_secs(if std::thread::current().name() == Some("main") { 3 } else { 60 });
    while w.done < mine && !w.stop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        w = sh.bell.wait_timeout(w, left).unwrap().0;
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        self.shared.wanted.lock().unwrap().stop = true;
        self.shared.bell.notify_all();
        ssh::set_settle(None);
    }
}
