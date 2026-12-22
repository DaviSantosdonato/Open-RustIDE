//! Takes back what one answer of the assistant changed in files. Each file is copied when the
//! change is announced; since the assistant may be faster than that, the copy is checked against
//! what it says the file held.

use rustide_ai::{Before, Kind, Status, Tool};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Larger files are left out.
const MAX: u64 = 10 * 1024 * 1024;

/// What there is at a path.
#[derive(Clone, Debug, PartialEq)]
enum Disk {
    Missing,
    Bytes(Vec<u8>),
    Unreadable,
}

fn read(p: &Path) -> Disk {
    match std::fs::metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::Missing,
        Ok(m) if m.is_file() && m.len() <= MAX => std::fs::read(p).map(Disk::Bytes).unwrap_or(Disk::Unreadable),
        _ => Disk::Unreadable,
    }
}

fn write(p: &Path, d: &Disk) -> std::io::Result<()> {
    let _moving = rustide_rpc::ssh::moving();
    match d {
        Disk::Missing => std::fs::remove_file(p).inspect(|_| rustide_rpc::ssh::removed(p)),
        Disk::Bytes(b) => {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(p, b)
        }
        Disk::Unreadable => Err(std::io::ErrorKind::Unsupported.into()),
    }
}

/// The text without byte order mark and with `\n` ends.
fn plain(b: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(b).ok()?;
    Some(s.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

/// The text a unified diff started from, given the one it led to.
fn reverse(patch: &str, after: &str) -> Option<String> {
    let mut lines: Vec<&str> = after.split('\n').collect();
    let mut hunks: Vec<(usize, Vec<&str>, Vec<&str>)> = Vec::new();
    for l in patch.lines() {
        if let Some(h) = l.strip_prefix("@@ ") {
            let new = h.split(' ').find_map(|p| p.strip_prefix('+'))?;
            let (start, count) = new.split_once(',').unwrap_or((new, "1"));
            let (start, count): (usize, usize) = (start.parse().ok()?, count.parse().ok()?);
            // An empty side is told by the line before it.
            hunks.push((if count == 0 { start } else { start.checked_sub(1)? }, Vec::new(), Vec::new()));
        } else if let Some((_, old, new)) = hunks.last_mut() {
            match l.chars().next() {
                Some('-') => old.push(&l[1..]),
                Some('+') => new.push(&l[1..]),
                Some(' ') => {
                    old.push(&l[1..]);
                    new.push(&l[1..]);
                }
                None => {
                    old.push("");
                    new.push("");
                }
                // "No newline at end of file": which side it is about would have to be guessed.
                _ => return None,
            }
        }
    }
    if hunks.is_empty() {
        return None;
    }
    for (at, old, new) in hunks.into_iter().rev() {
        if lines.get(at..at + new.len())? != new.as_slice() {
            return None;
        }
        lines.splice(at..at + new.len(), old);
    }
    Some(lines.join("\n"))
}

/// What the file held before: the copy when it is good, or put together from what is told.
fn decide(copy: &Disk, told: &Before, after: &Disk) -> Option<Disk> {
    let after_text = if let Disk::Bytes(b) = after { plain(b) } else { None };
    let text = match told {
        Before::Text(t) => Some(t.replace("\r\n", "\n")),
        Before::Patch(p) => after_text.as_deref().and_then(|a| reverse(p, a)),
        Before::Missing if matches!(copy, Disk::Missing) || copy == after => return Some(Disk::Missing),
        _ => None,
    };
    let Some(text) = text else {
        // A copy that differs from the result was made in time.
        return (copy != after && *copy != Disk::Unreadable).then(|| copy.clone());
    };
    if matches!(copy, Disk::Bytes(b) if plain(b).as_deref() == Some(text.trim_start_matches('\u{feff}'))) {
        return Some(copy.clone());
    }
    let Disk::Bytes(b) = after else { return Some(Disk::Bytes(text.into_bytes())) };
    // As the file is now: same ends of line and mark.
    let now = std::str::from_utf8(b).ok()?;
    let text = if now.contains("\r\n") { text.replace('\n', "\r\n") } else { text };
    let mark = if now.starts_with('\u{feff}') && !text.starts_with('\u{feff}') { "\u{feff}" } else { "" };
    Some(Disk::Bytes(format!("{mark}{text}").into_bytes()))
}

#[derive(Debug)]
struct Saved {
    path: PathBuf,
    before: Disk,
    after: Disk,
    undone: bool,
}

/// What one answer changed.
#[derive(Debug, Default)]
pub struct Turn {
    files: Vec<Saved>,
    /// Changed, but what they held is not known.
    pub lost: Vec<PathBuf>,
    pub added: usize,
    pub removed: usize,
    copies: HashMap<String, Vec<Disk>>,
}

impl Turn {
    /// A made-up one, for screenshots.
    pub fn example(path: PathBuf) -> Turn {
        let files = vec![Saved { path, before: Disk::Missing, after: Disk::Unreadable, undone: false }];
        Turn { files, added: 2, removed: 1, ..Default::default() }
    }

    /// Follows the changes as they are told.
    pub fn see(&mut self, t: &Tool) {
        if t.kind != Kind::Edit || t.changes.is_empty() {
            return;
        }
        if t.status == Status::Running {
            self.copies.entry(t.id.clone()).or_insert_with(|| t.changes.iter().map(|c| read(&c.path)).collect());
            return;
        }
        let copies = self.copies.remove(&t.id).unwrap_or_default();
        if t.status == Status::Failed {
            return;
        }
        self.added += t.diff.lines().filter(|l| l.starts_with('+')).count();
        self.removed += t.diff.lines().filter(|l| l.starts_with('-')).count();
        for (i, c) in t.changes.iter().enumerate() {
            let after = read(&c.path);
            if let Some(s) = self.files.iter_mut().find(|s| s.path == c.path) {
                s.after = after;
                continue;
            }
            if self.lost.contains(&c.path) {
                continue;
            }
            match decide(copies.get(i).unwrap_or(&Disk::Unreadable), &c.before, &after).filter(|_| after != Disk::Unreadable) {
                Some(before) => self.files.push(Saved { path: c.path.clone(), before, after, undone: false }),
                None => self.lost.push(c.path.clone()),
            }
        }
    }

    /// The answer ended: what is there now is its result (a formatter may have run after an edit).
    pub fn finish(&mut self) {
        self.copies.clear();
        for s in &mut self.files {
            s.after = read(&s.path);
        }
        self.files.retain(|s| s.before != s.after && s.after != Disk::Unreadable);
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.lost.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|s| s.path.as_path())
    }

    /// Everything was taken back; the button puts it again.
    pub fn undone(&self) -> bool {
        !self.files.is_empty() && self.files.iter().all(|s| s.undone)
    }

    /// Takes the changes back, or makes them again. A file that is no longer as the answer (or the
    /// undo) left it stays as it is. Returns the ones that changed and the ones that did not.
    pub fn toggle(&mut self, busy: impl Fn(&Path) -> bool) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let undo = !self.undone();
        let (mut done, mut kept) = (Vec::new(), Vec::new());
        for s in self.files.iter_mut().filter(|s| s.undone != undo) {
            let (from, to) = if undo { (&s.after, &s.before) } else { (&s.before, &s.after) };
            if !busy(&s.path) && read(&s.path) == *from && write(&s.path, to).is_ok() {
                s.undone = undo;
                done.push(s.path.clone());
            } else {
                kept.push(s.path.clone());
            }
        }
        (done, kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustide_ai::Change;

    fn bytes(s: &str) -> Disk {
        Disk::Bytes(s.as_bytes().to_vec())
    }

    fn edit(id: &str, path: &Path, before: Before, status: Status) -> Tool {
        let changes = vec![Change { path: path.into(), before }];
        Tool { id: id.into(), kind: Kind::Edit, name: String::new(), subject: String::new(), diff: "-a\n+b\n".into(), output: String::new(), status, changes }
    }

    #[test]
    fn a_patch_is_read_backwards() {
        let p = "@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -5 +5,2 @@\n-e\n+E\n+F\n";
        assert_eq!(reverse(p, "a\nB\nc\nd\nE\nF\n").unwrap(), "a\nb\nc\nd\ne\n");
        assert_eq!(reverse("@@ -2 +1,0 @@\n-b\n", "a\nc\n").unwrap(), "a\nb\nc\n");
        assert!(reverse(p, "outro\ntexto\n").is_none());
        assert!(reverse("@@ -1 +1 @@\n-a\n+b\n\\ No newline at end of file\n", "b").is_none());
    }

    #[test]
    fn a_late_copy_does_not_pass_for_the_old_text() {
        let after = bytes("novo\r\nfim\r\n");
        // The assistant tells the text with other line ends; the copy keeps the real ones.
        assert_eq!(decide(&bytes("velho\r\nfim\r\n"), &Before::Text("velho\nfim\n".into()), &after), Some(bytes("velho\r\nfim\r\n")));
        assert_eq!(decide(&after, &Before::Text("velho\nfim\n".into()), &after), Some(bytes("velho\r\nfim\r\n")), "put together again");
        assert_eq!(decide(&after, &Before::Patch("@@ -1 +1 @@\n-velho\n+novo\n".into()), &after), Some(bytes("velho\r\nfim\r\n")));
        assert_eq!(decide(&after, &Before::Missing, &after), Some(Disk::Missing));
        assert_eq!(decide(&after, &Before::Unknown, &after), None, "nothing is made up");
        assert_eq!(decide(&bytes("x"), &Before::Unknown, &after), Some(bytes("x")));
    }

    #[test]
    fn an_answer_is_undone_and_redone_but_never_over_other_work() {
        let dir = std::env::temp_dir().join(format!("rustide-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, new, theirs) = (dir.join("a.txt"), dir.join("novo.txt"), dir.join("b.txt"));
        let get = |p: &Path| std::fs::read_to_string(p).ok();
        std::fs::write(&a, "1").unwrap();
        std::fs::write(&theirs, "x").unwrap();
        let mut t = Turn::default();
        for (id, p, text) in [("1", &a, "2"), ("2", &a, "3"), ("3", &new, "oi"), ("4", &theirs, "y")] {
            t.see(&edit(id, p, Before::Unknown, Status::Running));
            std::fs::write(p, text).unwrap();
            t.see(&edit(id, p, Before::Unknown, Status::Ok));
        }
        t.finish();
        std::fs::write(&theirs, "meu").unwrap();
        let (done, kept) = t.toggle(|_| false);
        assert_eq!((done.len(), kept.as_slice()), (2, &[theirs.clone()][..]));
        assert_eq!((get(&a), get(&new), get(&theirs)), (Some("1".into()), None, Some("meu".into())));
        std::fs::write(&theirs, "y").unwrap();
        assert!(!t.undone());
        assert_eq!(t.toggle(|_| false).0, std::slice::from_ref(&theirs));
        assert!(t.undone());
        assert_eq!(t.toggle(|p| p == a).1, std::slice::from_ref(&a), "unsaved in the editor");
        assert_eq!((get(&a), get(&new)), (Some("1".into()), Some("oi".into())));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
