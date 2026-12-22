//! Git beyond commit, pull and push: taking a commit back, rebasing, tags, cloning, staging or
//! undoing one change of a file, and solving merge conflicts in the editor.

use super::document::Document;
use super::quick_input::PickItem;
use super::{style, Action, Dialog, Severity, Workbench};
use eframe::egui::{self, pos2, vec2, Color32, FontId, Rect, Sense};
use rustide_text::diff::{diff_lines, Hunk};
use rustide_text::Position;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A conflict the merge left in a file, by the lines of its markers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// `<<<<<<<`
    pub start: usize,
    /// `|||||||`, when git writes the common ancestor too.
    pub base: Option<usize>,
    /// `=======`
    pub mid: usize,
    /// `>>>>>>>`
    pub end: usize,
}

pub fn conflicts<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<Conflict> {
    let mut out = Vec::new();
    let (mut start, mut base, mut mid) = (None, None, None);
    for (i, l) in lines.enumerate() {
        let mark = |m: &str| l.strip_prefix(m).is_some_and(|r| r.is_empty() || r.starts_with(' '));
        if mark("<<<<<<<") {
            (start, base, mid) = (Some(i), None, None);
        } else if start.is_some() && mid.is_none() && mark("|||||||") {
            base = Some(i);
        } else if start.is_some() && mid.is_none() && mark("=======") {
            mid = Some(i);
        } else if mark(">>>>>>>") {
            if let (Some(start), Some(mid)) = (start.take(), mid.take()) {
                out.push(Conflict { start, base, mid, end: i });
            }
        }
    }
    out
}

/// The text with the chosen conflicts solved: `current`, `incoming` or both.
fn solve(text: &str, which: &[Conflict], current: bool, incoming: bool) -> String {
    let keep = |i: usize| {
        which.iter().find(|c| (c.start..=c.end).contains(&i)).is_none_or(|c| {
            let ours = (c.start + 1..c.base.unwrap_or(c.mid)).contains(&i);
            let theirs = (c.mid + 1..c.end).contains(&i);
            ours && current || theirs && incoming
        })
    };
    text.split('\n').enumerate().filter(|(i, _)| keep(*i)).map(|(_, l)| l).collect::<Vec<_>>().join("\n")
}

/// `to` with only the changes of `hunks` (which go from `from` to `to`) put into `from`.
fn with_hunks(from: &str, to: &str, hunks: &[Hunk]) -> String {
    let (mut a, b): (Vec<&str>, Vec<&str>) = (from.split('\n').collect(), to.split('\n').collect());
    for h in hunks.iter().rev() {
        a.splice(h.old_start..h.old_start + h.old_len, b[h.new_start..h.new_start + h.new_len].iter().copied());
    }
    a.join("\n")
}

/// The hunks from `from` to `to` that touch lines `a..=b` of `to`.
fn hunks_at(from: &str, to: &str, (a, b): (usize, usize)) -> Vec<Hunk> {
    let (x, y): (Vec<&str>, Vec<&str>) = (from.split('\n').collect(), to.split('\n').collect());
    let mut v = diff_lines(&x, &y);
    // Lines that went away sit between two lines: either of them reaches the change.
    v.retain(|h| if h.new_len == 0 { a <= h.new_start && h.new_start <= b + 1 } else { a < h.new_start + h.new_len && h.new_start <= b });
    v
}

/// Changes the text of a document as little as it takes, so the cursor and the folds stay.
pub fn change_text(d: &mut Document, new: &str) {
    let old = d.ed.model.text();
    let mut a = old.bytes().zip(new.bytes()).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(a) || !new.is_char_boundary(a) {
        a -= 1;
    }
    let most = old.len().min(new.len()) - a;
    let mut z = old.bytes().rev().zip(new.bytes().rev()).take(most).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(old.len() - z) || !new.is_char_boundary(new.len() - z) {
        z -= 1;
    }
    d.ed.replace_ranges(vec![(a, old.len() - z, new[a..new.len() - z].to_string())]);
}

impl Workbench {
    fn pick_name(&mut self, title: &str, names: Vec<String>, cmd: &str) {
        if names.is_empty() {
            self.status(crate::i18n::t("Nada para escolher"));
            return;
        }
        let items =
            names.into_iter().map(|n| PickItem { label: n.clone(), detail: String::new(), action: Action::Run(cmd.into(), Some(Value::String(n))) }).collect();
        self.open_picker(title, items);
    }

    fn ask(&mut self, title: &str, value: String, action: &str) {
        self.dialog = Some(Dialog::Input { title: title.into(), value, action: format!("git:{action}"), target: PathBuf::new() });
    }

    fn confirm(&mut self, title: String, detail: &str, action: String, target: PathBuf) {
        self.dialog = Some(Dialog::Confirm { title, detail: detail.into(), action: format!("git:{action}"), target });
    }

    /// Lines the command is about: the one in its arguments, or the selection.
    fn target_lines(&self, args: &Option<Value>) -> Option<(u64, usize, usize)> {
        let id = args.as_ref().and_then(|a| a["doc"].as_u64()).or(self.active_doc_id())?;
        let s = self.docs.get(&id)?.ed.primary();
        Some(match args.as_ref().and_then(|a| a["line"].as_u64()) {
            Some(l) => (id, l as usize, l as usize),
            None => (id, s.start().line, s.end().line),
        })
    }

    /// Runs the command if it is one of this module's.
    pub fn git_more_command(&mut self, cmd: &str, args: &Option<Value>) -> bool {
        if self.merge_command(cmd, args) {
            return true;
        }
        let name = args.as_ref().and_then(|a| a.as_str()).map(String::from);
        let current = self.scm.status.branch.clone();
        match cmd {
            "git.more" => {
                let items = super::commands::COMMANDS
                    .iter()
                    .filter(|(id, _)| id.starts_with("git.") && *id != "git.init")
                    .map(|(id, title)| PickItem {
                        label: crate::i18n::t(title).trim_start_matches("Git: ").to_string(),
                        detail: self.keybindings.label_for(id).unwrap_or_default(),
                        action: Action::Run(id.to_string(), None),
                    })
                    .collect();
                self.open_picker("Git", items);
            }
            "git.commitAmend" => {
                let msg = self.scm.message.trim().to_string();
                let all: Vec<PathBuf> =
                    if self.scm.status.staged.is_empty() { self.scm.status.changes.iter().map(|c| c.path.clone()).collect() } else { Vec::new() };
                self.scm.message.clear();
                self.scm.run_op("commit --amend", move |r| {
                    if !all.is_empty() {
                        r.stage(&all)?;
                    }
                    r.amend(&msg, false)
                });
            }
            "git.undoCommit" => {
                // The message comes back to the box, ready to be used again.
                if self.scm.message.trim().is_empty() {
                    self.scm.message = self.scm.repo().map(|r| r.last_message()).unwrap_or_default();
                }
                self.scm.run_op("reset --soft HEAD~1", |r| r.undo_commit());
            }
            "git.pushForce" => self.confirm(
                crate::tf!("Enviar '{current}' por cima do que está no servidor?", "Push '{current}' over what is on the server?"),
                crate::i18n::t("Os commits que só existem lá se perdem. Se alguém enviou algo desde o último fetch, o Git recusa."),
                "pushForce".into(),
                PathBuf::new(),
            ),
            "git.deleteBranch" => match name {
                Some(b) => self.scm.run_op("branch -d", move |r| r.delete_branch(&b, false)),
                None => {
                    let v = self.scm.branches.iter().filter(|b| **b != current).cloned().collect();
                    self.pick_name(crate::i18n::t("Escolha o branch para apagar"), v, cmd);
                }
            },
            "git.renameBranch" => self.ask(crate::i18n::t("Novo nome do branch"), current, "renameBranch"),
            "git.rebase" => match name {
                Some(b) => self.scm.run_op("rebase", move |r| r.rebase(&b)),
                None => {
                    let v = self.scm.branches.iter().filter(|b| **b != current).cloned().collect();
                    self.pick_name(crate::i18n::t("Escolha o branch que serve de base"), v, cmd);
                }
            },
            "git.rebaseContinue" => self.scm.run_op("rebase --continue", |r| r.rebase("--continue")),
            "git.rebaseAbort" => self.scm.run_op("rebase --abort", |r| r.rebase("--abort")),
            "git.createTag" => self.ask(crate::i18n::t("Nome da tag"), String::new(), "createTag"),
            "git.deleteTag" => match name {
                Some(t) => self.scm.run_op("tag -d", move |r| r.delete_tag(&t)),
                None => {
                    let v = self.scm.repo().map(|r| r.tags()).unwrap_or_default();
                    self.pick_name(crate::i18n::t("Escolha a tag para apagar"), v, cmd);
                }
            },
            "git.pushTags" => self.scm.run_op("push --tags", |r| r.push_tags()),
            "git.addRemote" => self.ask(crate::i18n::t("Endereço do repositório remoto (será o origin)"), String::new(), "addRemote"),
            "git.clone" => self.ask(crate::i18n::t("Endereço do repositório para clonar"), String::new(), "clone"),
            "git.cherryPick" => match name {
                Some(h) => self.scm.run_op("cherry-pick", move |r| r.cherry_pick(&h)),
                None => self.ask(crate::i18n::t("Código do commit para trazer"), String::new(), "cherryPick"),
            },
            "git.revertCommit" => {
                if let Some(h) = name {
                    self.scm.run_op("revert", move |r| r.revert(&h));
                }
            }
            "git.checkoutRemote" => {
                if let Some(b) = name {
                    self.scm.run_op("checkout", move |r| r.checkout_remote(&b));
                }
            }
            "git.cleanAll" => {
                let n = self.scm.status.changes.len();
                if n > 0 {
                    self.confirm(
                        crate::tf!("Descartar as alterações de {n} arquivos?", "Discard changes in {n} files?"),
                        crate::i18n::t("Não dá para desfazer. Arquivos novos são apagados."),
                        "discardAll".into(),
                        PathBuf::new(),
                    );
                }
            }
            "git.clean" => {
                if let Some(p) = args.as_ref().and_then(|a| a["path"].as_str()).map(PathBuf::from) {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let new = self.scm.status.changes.iter().any(|c| c.path == p && c.status == rustide_git::Status::Untracked);
                    let detail = if new {
                        crate::i18n::t("O arquivo é novo e será apagado. Não dá para desfazer.")
                    } else {
                        crate::i18n::t("Não dá para desfazer.")
                    };
                    self.confirm(crate::tf!("Descartar as alterações de {name}?", "Discard changes in {name}?"), detail, "discard".into(), p);
                }
            }
            "git.showCommit" => {
                if let (Some(hash), Some(repo)) = (name, self.scm.repo()) {
                    let root = repo.root.clone();
                    let items: Vec<PickItem> = repo
                        .commit_files(&hash)
                        .into_iter()
                        .map(|(s, p)| PickItem {
                            label: format!("{}  {}", s.letter(), p.strip_prefix(&root).unwrap_or(&p).to_string_lossy().replace('\\', "/")),
                            detail: String::new(),
                            action: Action::Run("git.openCommitFile".into(), Some(json!({ "hash": hash, "path": p }))),
                        })
                        .collect();
                    if items.is_empty() {
                        self.status(crate::i18n::t("Este commit não mudou nenhum arquivo"));
                    } else {
                        self.open_picker(&crate::tf!("Arquivos do commit {hash}", "Files of commit {hash}"), items);
                    }
                }
            }
            "git.openCommitFile" => {
                let get = |k: &str| args.as_ref().and_then(|a| a[k].as_str()).map(String::from);
                if let (Some(hash), Some(path), Some(repo)) = (get("hash"), get("path").map(PathBuf::from), self.scm.repo()) {
                    let before = format!("{hash}~1");
                    let (old, new) = (repo.show_at(&before, &path).unwrap_or_default(), repo.show_at(&hash, &path).unwrap_or_default());
                    self.open_diff(&path, &old, &new, &before, &hash);
                }
            }
            "workbench.action.editor.nextChange" | "workbench.action.editor.previousChange" => {
                let next = cmd.ends_with("nextChange");
                if let Some(d) = self.active_doc() {
                    let at = d.ed.primary().head.line;
                    let mut lines = d.hunks.iter().map(|h| h.new_start);
                    let to = if next { lines.clone().find(|l| *l > at).or(lines.next()) } else { lines.clone().rfind(|l| *l < at).or(lines.next_back()) };
                    match to {
                        Some(l) => d.goto(Position::new(l, 0)),
                        None => self.status(crate::i18n::t("Nenhuma alteração neste arquivo")),
                    }
                }
            }
            "git.revertSelectedRanges" => {
                let Some((id, a, b)) = self.target_lines(args) else { return true };
                let Some(d) = self.docs.get_mut(&id) else { return true };
                let (Some(head), now) = (d.head_text.clone(), d.ed.model.text()) else { return true };
                // The changes seen from the text of now to the one of the commit.
                let back: Vec<Hunk> = hunks_at(&head, &now, (a, b))
                    .iter()
                    .map(|h| Hunk { old_start: h.new_start, old_len: h.new_len, new_start: h.old_start, new_len: h.old_len })
                    .collect();
                if back.is_empty() {
                    self.status(crate::i18n::t("Nenhuma alteração nesta linha"));
                    return true;
                }
                change_text(d, &with_hunks(&now, &head, &back));
                d.changed_from(0);
            }
            "git.stageSelectedRanges" => {
                let Some((id, a, b)) = self.target_lines(args) else { return true };
                let Some(d) = self.docs.get(&id) else { return true };
                let (Some(path), now) = (d.path.clone(), d.ed.model.text()) else { return true };
                self.scm.run_op("add -p", move |r| {
                    let index = r.show_index(&path).ok_or("not in the index")?;
                    // The staged text keeps the line endings it has.
                    let crlf = index.contains("\r\n");
                    let index = index.replace("\r\n", "\n");
                    let mut new = with_hunks(&index, &now, &hunks_at(&index, &now, (a, b)));
                    if crlf {
                        new = new.replace('\n', "\r\n");
                    }
                    r.stage_content(&path, &new)
                });
            }
            c if c.starts_with("merge-conflict.") => self.conflict_command(&c["merge-conflict.".len()..], args),
            _ => return false,
        }
        true
    }

    fn conflict_command(&mut self, what: &str, args: &Option<Value>) {
        let Some((id, line, _)) = self.target_lines(args) else { return };
        let Some(d) = self.docs.get_mut(&id) else { return };
        let text = d.ed.model.text();
        let all = conflicts(text.split('\n'));
        if all.is_empty() {
            self.status(crate::i18n::t("Nenhum conflito neste arquivo"));
            return;
        }
        if what == "next" {
            let at = d.ed.primary().head.line;
            let to = all.iter().find(|c| c.start > at).unwrap_or(&all[0]).start;
            d.goto(Position::new(to, 0));
            return;
        }
        let which: Vec<Conflict> = if what.starts_with("accept.all-") { all } else { all.into_iter().filter(|c| (c.start..=c.end).contains(&line)).collect() };
        if which.is_empty() {
            self.status(crate::i18n::t("Coloque o cursor dentro do conflito"));
            return;
        }
        let both = what.ends_with("both");
        let new = solve(&text, &which, both || what.ends_with("current"), both || what.ends_with("incoming"));
        change_text(d, &new);
        d.changed_from(which[0].start);
    }

    /// What the dialogs of this module answered.
    pub fn git_dialog(&mut self, action: &str, target: &Path, value: &str) {
        let v = value.trim().to_string();
        match action {
            "discard" => {
                if let Some(c) = self.scm.status.changes.iter().find(|c| c.path == target).cloned() {
                    self.scm.run_op("checkout", move |r| r.discard(&c).map(|_| String::new()));
                }
            }
            "discardAll" => {
                let list = self.scm.status.changes.clone();
                self.scm.run_op("checkout", move |r| list.iter().try_for_each(|c| r.discard(c)).map(|_| String::new()));
            }
            "stageMarked" => {
                let p = target.to_path_buf();
                self.scm.run_op("add", move |r| r.stage(&[p]).map(|_| String::new()));
            }
            "pushForce" => self.scm.run_op("push --force-with-lease", |r| r.push_force()),
            _ if v.is_empty() => {}
            "renameBranch" => self.scm.run_op("branch -m", move |r| r.rename_branch(&v.replace(' ', "-"))),
            "createTag" => self.scm.run_op("tag", move |r| r.create_tag(&v.replace(' ', "-"))),
            "addRemote" => self.scm.run_op("remote add", move |r| r.add_remote("origin", &v)),
            "cherryPick" => self.scm.run_op("cherry-pick", move |r| r.cherry_pick(&v)),
            "clone" => {
                let mut ask = rfd::FileDialog::new().set_title(crate::i18n::t("Onde guardar o repositório"));
                if let Some(above) = self.folder.as_deref().filter(|f| rustide_rpc::wsl::place(f).is_some()).and_then(|f| f.parent()) {
                    ask = ask.set_directory(above);
                }
                let Some(parent) = ask.pick_folder() else { return };
                // For a folder inside WSL, the Git there is the one used.
                let git = rustide_rpc::which("git").or(rustide_rpc::remote::git_place(&parent).map(|_| "git".into()));
                let Some(git) = git else {
                    self.notify(Severity::Error, crate::i18n::t("O Git não foi encontrado. Instale o Git ou indique o caminho em \"git.path\"."));
                    return;
                };
                let (tx, rx) = std::sync::mpsc::channel();
                self.status(&crate::tf!("Clonando {v}...", "Cloning {v}..."));
                std::thread::spawn(move || {
                    let _ = tx.send(rustide_git::clone(&git, &v, &parent));
                });
                self.more.clone_rx = Some(rx);
            }
            _ => {}
        }
    }

    pub fn clone_tick(&mut self) {
        let Some(r) = self.more.clone_rx.as_ref().and_then(|r| r.try_recv().ok()) else { return };
        self.more.clone_rx = None;
        match r {
            Ok(dir) => {
                self.notify(Severity::Info, &crate::tf!("Repositório clonado em {}", "Repository cloned into {}", dir.display()));
                self.actions.push(Action::Open { path: dir, pos: None, preview: false });
            }
            Err(e) => self.notify(Severity::Error, &crate::tf!("Não deu para clonar: {e}", "Couldn't clone: {e}")),
        }
    }
}

/// Colors of the two sides of a conflict: what is here, what is coming.
pub const CURRENT: Color32 = Color32::from_rgb(0x40, 0xc8, 0xae);
pub const INCOMING: Color32 = Color32::from_rgb(0x40, 0xa6, 0xff);

/// Tint of a line inside a conflict; stronger on its markers.
pub fn conflict_tint(list: &[Conflict], line: usize) -> Option<Color32> {
    let c = list.iter().find(|c| (c.start..=c.end).contains(&line))?;
    let ours = line < c.base.unwrap_or(c.mid);
    if line == c.mid || c.base.is_some_and(|b| (b..c.mid).contains(&line)) {
        return None;
    }
    let mark = line == c.start || line == c.end;
    Some(if ours { CURRENT } else { INCOMING }.gamma_multiply(if mark { 0.28 } else { 0.13 }))
}

/// The choices of a conflict, at the right of its first line.
pub fn conflict_buttons(ui: &mut egui::Ui, id: u64, line: usize, row: Rect, pal: &style::Palette) -> Option<Action> {
    let mut chosen = None;
    let mut x = row.max.x - 10.0;
    let font = FontId::proportional(12.0);
    for (k, (label, cmd)) in [
        (crate::i18n::t("Aceitar as duas"), "merge-conflict.accept.both"),
        (crate::i18n::t("Aceitar a que chega"), "merge-conflict.accept.incoming"),
        (crate::i18n::t("Aceitar a atual"), "merge-conflict.accept.current"),
    ]
    .into_iter()
    .enumerate()
    {
        let g = ui.painter().layout_no_wrap(label.to_string(), font.clone(), pal.link);
        let r = Rect::from_min_max(pos2(x - g.size().x - 12.0, row.min.y), pos2(x, row.max.y));
        x = r.min.x - 2.0;
        let resp = ui.interact(r, egui::Id::new(("conflict", id, line, k)), Sense::click());
        super::a11y::name(&resp, egui::WidgetType::Button, label);
        ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.0)), style::RADIUS_SMALL, if resp.hovered() { pal.surface } else { pal.editor_bg });
        ui.painter().galley(pos2(r.min.x + 6.0, r.center().y - g.size().y / 2.0), g, pal.link);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            chosen = Some(Action::Run(cmd.into(), Some(json!({ "doc": id, "line": line }))));
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    const MERGE: &str = "a\n<<<<<<< HEAD\nnosso\n||||||| base\nantes\n=======\ndeles\n>>>>>>> outra\nb\n<<<<<<< HEAD\nx\n=======\n>>>>>>> outra\n";

    #[test]
    fn conflicts_are_found_and_solved() {
        let all = conflicts(MERGE.split('\n'));
        assert_eq!(all, [Conflict { start: 1, base: Some(3), mid: 5, end: 7 }, Conflict { start: 9, base: None, mid: 11, end: 12 }]);
        assert_eq!(solve(MERGE, &all, true, false), "a\nnosso\nb\nx\n");
        assert_eq!(solve(MERGE, &all, false, true), "a\ndeles\nb\n");
        assert_eq!(solve(MERGE, &all[..1], true, true).lines().take(4).collect::<Vec<_>>(), ["a", "nosso", "deles", "b"]);
        // A title underlined in Markdown is no conflict.
        assert!(conflicts("Título\n=======\n>>>>>>> x".split('\n')).is_empty());
    }

    #[test]
    fn one_change_at_a_time() {
        let (old, new) = ("um\ndois\ntres\nquatro\n", "UM\ndois\ntres\nnovo\nquatro\n");
        let first = hunks_at(old, new, (0, 0));
        assert_eq!(with_hunks(old, new, &first), "UM\ndois\ntres\nquatro\n");
        assert_eq!(with_hunks(old, new, &hunks_at(old, new, (3, 3))), "um\ndois\ntres\nnovo\nquatro\n");
        assert!(hunks_at(old, new, (1, 2)).is_empty());
        // Lines that went away, seen from the line after them.
        assert_eq!(with_hunks(new, old, &hunks_at(new, old, (3, 3))), "UM\ndois\ntres\nquatro\n");
    }

    #[test]
    fn small_changes_keep_the_cursor() {
        let mut d = Document::new(1, None, "ação\nfim\n", "UTF-8", "plaintext");
        d.ed.set_cursor(Position::new(1, 2), false);
        change_text(&mut d, "aço\nfim\n");
        assert_eq!((d.ed.model.text().as_str(), d.ed.primary().head), ("aço\nfim\n", Position::new(1, 2)));
        change_text(&mut d, "aço\nfim\n");
        change_text(&mut d, "");
        assert_eq!(d.ed.model.text(), "");
    }
}
