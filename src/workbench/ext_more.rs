//! More of what extensions (and language servers) bring to the editor: commands on lines of
//! code (code lens), secrets in the system's vault, and their own source controls.

use super::ext_ui::menu_ui;
use super::style::{self, Palette};
use super::{Action, Workbench};
use crate::workbench::a11y::Named;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

/// The commands over the lines of a document.
pub struct Lenses {
    /// The version they were asked for.
    pub asked: u64,
    pub server: Vec<rustide_lsp::CodeLens>,
    pub ext: Vec<rustide_lsp::CodeLens>,
}

impl Default for Lenses {
    fn default() -> Self {
        Lenses { asked: u64::MAX, server: Vec::new(), ext: Vec::new() }
    }
}

impl Lenses {
    pub fn all(&self) -> impl Iterator<Item = &rustide_lsp::CodeLens> {
        self.server.iter().chain(&self.ext)
    }

    /// Lines came or went above: the commands below follow their lines.
    pub fn shift(&mut self, from: usize, delta: isize) {
        for l in self.server.iter_mut().chain(&mut self.ext).filter(|l| l.line > from) {
            l.line = l.line.saturating_add_signed(delta);
        }
    }
}

/// A source control an extension made (`scm.createSourceControl`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Control {
    pub key: String,
    /// What `scmProvider` is in the `when` of its menus.
    pub id: String,
    pub label: String,
    /// Its message box: (text, hint), when it shows one.
    pub input: Option<(String, String)>,
    /// The button that takes the message.
    pub accept: String,
    pub groups: Vec<Group>,
    pub closed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub id: String,
    pub label: String,
    pub context: String,
    pub resources: Vec<Resource>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resource {
    pub path: PathBuf,
    pub context: String,
    pub tooltip: String,
    pub strike: bool,
    pub faded: bool,
}

fn control(p: &Value) -> Control {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let i = &p["input"];
    Control {
        key: s(&p["key"]),
        id: s(&p["id"]),
        label: s(&p["label"]),
        input: (i["visible"] == true).then(|| (s(&i["value"]), s(&i["placeholder"]))),
        accept: s(&p["accept"]),
        closed: false,
        groups: p["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| Group {
                id: s(&g["id"]),
                label: s(&g["label"]),
                context: s(&g["context"]),
                resources: g["resources"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| Resource {
                        path: s(&r["path"]).into(),
                        context: s(&r["context"]),
                        tooltip: s(&r["tooltip"]),
                        strike: r["strike"] == true,
                        faded: r["faded"] == true,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// A question to the vault: the request it answers, the extension, what to do, the name and
/// the text to keep.
type Ask = (Value, String, String, String, String);
type Answer = (Value, Result<Value, String>);

#[derive(Default)]
pub struct ExtMore {
    pub controls: Vec<Control>,
    vault: Option<(Sender<Ask>, Receiver<Answer>)>,
    waiting: usize,
}

/// Answers for the extensions, one at a time and away from the window: the system may ask the
/// person to open the vault.
fn start_vault() -> (Sender<Ask>, Receiver<Answer>) {
    let (ask, asked) = std::sync::mpsc::channel::<Ask>();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use rustide_ai::keys;
        for (id, ext, op, key, value) in asked {
            let r = match op.as_str() {
                "get" => keys::secret(&ext, &key).map(|v| json!(v)),
                "store" => keys::set_secret(&ext, &key, Some(&value)).map(|_| json!(true)),
                "delete" => keys::set_secret(&ext, &key, None).map(|_| json!(true)),
                _ => keys::secret_names(&ext).map(|v| json!(v)),
            };
            if tx.send((id, r)).is_err() {
                return;
            }
        }
    });
    (ask, rx)
}

impl Workbench {
    // ----- secrets --------------------------------------------------------------------------

    pub fn ext_secret(&mut self, id: &Value, p: &Value) {
        let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
        let (ask, _) = self.ext_more.vault.get_or_insert_with(start_vault);
        if ask.send((id.clone(), s("ext"), s("op"), s("key"), s("value"))).is_ok() {
            self.ext_more.waiting += 1;
        }
    }

    pub fn ext_more_tick(&mut self, ctx: &egui::Context) {
        if let Some((_, rx)) = &self.ext_more.vault {
            while let Ok((id, r)) = rx.try_recv() {
                self.ext_more.waiting = self.ext_more.waiting.saturating_sub(1);
                if let Some(h) = self.ext_host.as_ref().filter(|h| h.alive) {
                    match r {
                        Ok(v) => h.reply(&id, v),
                        Err(e) => h.reply_error(&id, &e),
                    }
                }
            }
        }
        if self.ext_more.waiting > 0 {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            self.ext_more.controls.clear();
        }
        if let Some(id) = self.active_doc_id() {
            self.want_lenses(id);
        }
    }

    // ----- code lens ------------------------------------------------------------------------

    fn want_lenses(&mut self, id: u64) {
        let on = self.settings.bool("editor.codeLens", true);
        let Some(d) = self.docs.get_mut(&id) else { return };
        if !on {
            d.lenses = Lenses::default();
            return;
        }
        let v = d.version();
        if d.lenses.asked == v || d.last_edit.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
            return;
        }
        let (path, lang, synced) = (d.path.clone(), d.language.clone(), d.lsp_version == v);
        let server = path.filter(|_| self.lsp.client(&lang).is_some_and(|c| c.supports("codeLensProvider")));
        if server.is_some() && !synced {
            return;
        }
        d.lenses.asked = v;
        if let (Some(p), Some(c)) = (server, self.lsp.client(&lang)) {
            c.code_lens(&p);
        }
        if self.ext_host.as_ref().is_some_and(|h| h.features.contains("codeLens")) {
            self.ext_at_cursor(id, "provideCodeLens", "codeLens");
        }
    }

    pub fn on_code_lenses(&mut self, path: &Path, lenses: Vec<rustide_lsp::CodeLens>, more: bool) {
        let Some(id) = self.find_doc_by_path(path) else { return };
        let d = self.docs.get_mut(&id).unwrap();
        if d.lenses.asked != d.version() {
            return;
        }
        // Only what the editor can run: the other commands are the server's own.
        let known = |c: &str| c != "editor.action.showReferences" && c != "rust-analyzer.showReferences" && c != "rust-analyzer.debugSingle";
        let new = lenses.into_iter().filter(|l| known(l.command["command"].as_str().unwrap_or("")));
        if !more {
            d.lenses.server.clear();
        }
        d.lenses.server.extend(new);
        d.lenses.server.sort_by_key(|l| l.line);
    }

    pub fn on_ext_lenses(&mut self, id: u64, list: &Value) {
        let Some(d) = self.docs.get_mut(&id) else { return };
        let n = d.ed.model.line_count();
        d.lenses.ext = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| {
                let title: String = l["title"].as_str()?.chars().take(80).collect();
                let line = l["line"].as_u64()? as usize;
                Some(rustide_lsp::CodeLens { line, title, command: json!({"ext": true, "command": l["command"], "arguments": l["arguments"]}) })
            })
            .filter(|l| l.line < n)
            .collect();
        d.lenses.ext.sort_by_key(|l| l.line);
    }

    /// A click on a command over a line.
    pub fn run_lens(&mut self, cmd: &Value) {
        let name = cmd["command"].as_str().unwrap_or("");
        if name == "rust-analyzer.runSingle" {
            match runnable_task(&cmd["arguments"][0]) {
                Some(t) => self.start_task(&t),
                None => self.status(crate::i18n::t("O servidor não disse como rodar isto")),
            }
        } else if cmd["ext"] == true {
            if let Some(h) = self.ext_host.as_mut().filter(|_| !name.is_empty()) {
                h.execute(name, Some(cmd["arguments"].clone()));
            }
        } else if let Some(lang) = self.active_doc().map(|d| d.language.clone()) {
            if let Some(c) = self.lsp.client(&lang) {
                c.execute_command(cmd);
            }
        }
    }

    // ----- source control of extensions -------------------------------------------------------

    pub fn on_ext_scm(&mut self, p: &Value) {
        let key = p["key"].as_str().unwrap_or("");
        let list = &mut self.ext_more.controls;
        if p["remove"] == true {
            list.retain(|c| c.key != key);
            return;
        }
        let mut new = control(p);
        match list.iter_mut().find(|c| c.key == key) {
            Some(c) => {
                new.closed = c.closed;
                *c = new;
            }
            None => list.push(new),
        }
    }
}

/// How to run what rust-analyzer found (a test, a `main`), as a task of the editor.
fn runnable_task(r: &Value) -> Option<Value> {
    let a = &r["args"];
    let words = |k: &str| a[k].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(super::run_more::quoted).collect::<Vec<_>>();
    let mut parts = vec![];
    if r["kind"] == "shell" {
        parts.push(super::run_more::quoted(a["program"].as_str()?));
        parts.extend(words("args"));
    } else {
        parts.push(a["overrideCargo"].as_str().unwrap_or("cargo").to_string());
        parts.extend(words("cargoArgs"));
        let exe = words("executableArgs");
        if parts.len() < 2 {
            return None;
        }
        if !exe.is_empty() {
            parts.push("--".into());
            parts.extend(exe);
        }
    }
    let cwd = a["cwd"].as_str().or(a["workspaceRoot"].as_str())?;
    let command = parts.join(" ");
    Some(json!({"label": r["label"].as_str().unwrap_or(&command), "command": command, "cwd": cwd}))
}

/// The commands of a line, after its text. Gives back the one clicked and where they end.
pub fn lens_ui(ui: &mut egui::Ui, id: u64, lenses: &[&rustide_lsp::CodeLens], at: egui::Pos2, row: Rect, size: f32, pal: &Palette) -> (Option<Action>, f32) {
    let (mut x, mut chosen) = (at.x, None);
    for (k, l) in lenses.iter().enumerate() {
        let g = ui.painter().layout_no_wrap(l.title.clone(), FontId::proportional(size), Color32::PLACEHOLDER);
        let r = Rect::from_min_size(pos2(x, row.min.y), vec2(g.size().x + 8.0, row.height()));
        x = r.max.x + 6.0;
        if !row.contains_rect(r) {
            break;
        }
        let resp = ui.interact(r, egui::Id::new(("lens", id, l.line, k)), Sense::click()).named(&l.title);
        let color = if resp.hovered() { pal.link } else { pal.inlay_fg };
        ui.painter().galley(pos2(r.min.x + 4.0, r.center().y - g.size().y / 2.0), g, color);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            chosen = Some(Action::Run("_lens.run".into(), Some(l.command.clone())));
        }
    }
    (chosen, x)
}

/// The source controls of extensions, in the Source Control view.
pub fn controls_ui(wb: &mut Workbench, ui: &mut egui::Ui) {
    let pal = wb.pal.clone();
    for c in wb.ext_more.controls.clone() {
        ui.add_space(6.0);
        let provider = |k: &str| (k == "scmProvider").then(|| c.id.clone());
        let this = json!([{"$scm": {"key": c.key}}]);
        let mut open = !c.closed;
        let head = super::sidebar::section_header(ui, &pal, &c.label, &mut open);
        head.context_menu(|ui| ext_items(wb, ui, "scm/title", &provider, &this));
        if let Some(own) = wb.ext_more.controls.iter_mut().find(|x| x.key == c.key) {
            own.closed = !open;
        }
        if !open {
            continue;
        }
        if let Some((text, hint)) = &c.input {
            let mut text = text.clone();
            egui::Frame::NONE.inner_margin(egui::Margin { left: 12, right: 12, top: 6, bottom: 6 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let te = ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .id(egui::Id::new(("ext-scm-input", &c.key)))
                        .hint_text(RichText::new(hint).color(pal.desc))
                        .margin(egui::Margin::symmetric(7, 5))
                        .desired_rows(1)
                        .desired_width(f32::INFINITY),
                );
                if te.changed() {
                    if let Some(own) = wb.ext_more.controls.iter_mut().find(|x| x.key == c.key) {
                        own.input = Some((text.clone(), hint.clone()));
                    }
                    if let Some(h) = &wb.ext_host {
                        h.notify("scmInput", json!({"key": c.key, "value": text}));
                    }
                }
                if !c.accept.is_empty() && style::button(ui, &c.accept, true, Some(ui.available_width())).clicked() {
                    if let Some(h) = wb.ext_host.as_mut() {
                        h.request("scmAccept", json!({"key": c.key}), "cmd:scm");
                    }
                }
            });
        }
        for g in &c.groups {
            let at = json!([{"$scm": {"key": c.key, "group": g.id}}]);
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), style::LIST_ROW_HEIGHT), Sense::click());
            super::a11y::name(&resp, egui::WidgetType::Label, g.label.clone());
            ui.painter().text(pos2(r.min.x + 26.0, r.center().y), Align2::LEFT_CENTER, &g.label, FontId::proportional(style::UI_FONT), pal.sidebar_fg);
            style::count(ui.painter(), pos2(r.max.x - 10.0, r.center().y), &g.resources.len().to_string(), pal.count_bg, pal.count_fg);
            let keys = |k: &str| match k {
                "scmResourceGroup" => Some(g.id.clone()),
                "scmResourceGroupState" => Some(g.context.clone()),
                k => provider(k),
            };
            resp.context_menu(|ui| ext_items(wb, ui, "scm/resourceGroup/context", &keys, &at));
            for f in &g.resources {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), style::LIST_ROW_HEIGHT), Sense::click());
                let name = f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                super::a11y::name(&resp, egui::WidgetType::Button, f.path.display().to_string());
                if resp.hovered() {
                    style::row_fill(ui.painter(), r, pal.list_hover);
                }
                super::icons::file_icon(ui.painter(), pos2(r.min.x + 31.0, r.center().y), &name, 16.0);
                let color = if f.faded || f.strike { pal.desc } else { pal.sidebar_fg };
                let nr = ui.painter().text(pos2(r.min.x + 44.0, r.center().y), Align2::LEFT_CENTER, &name, FontId::proportional(style::UI_FONT), color);
                if f.strike {
                    ui.painter().hline(nr.x_range(), nr.center().y, Stroke::new(1.0_f32, color));
                }
                let target = json!({"key": c.key, "group": g.id, "path": f.path});
                if resp.clicked() {
                    if let Some(h) = wb.ext_host.as_mut() {
                        h.request("scmOpen", target.clone(), "cmd:scm");
                    }
                }
                let keys = |k: &str| if k == "scmResourceState" { Some(f.context.clone()) } else { keys(k) };
                resp.context_menu(|ui| ext_items(wb, ui, "scm/resourceState/context", &keys, &json!([{"$scm": target}])));
                resp.on_hover_text(if f.tooltip.is_empty() { f.path.display().to_string() } else { f.tooltip.clone() });
            }
        }
    }
}

fn ext_items(wb: &mut Workbench, ui: &mut egui::Ui, menu: &str, keys: &dyn Fn(&str) -> Option<String>, args: &Value) {
    let entries = wb.ext_menu(ui.ctx(), menu, keys);
    if entries.is_empty() {
        ui.weak(crate::i18n::t("Nada para mostrar aqui."));
    }
    if let Some(c) = menu_ui(ui, &entries) {
        wb.actions.push(Action::Run(c, Some(args.clone())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_of_rust_analyzer_becomes_a_task() {
        let r = json!({"label": "test a::b", "kind": "cargo", "args": {"cwd": "/p", "cargoArgs": ["test", "--package", "x"], "executableArgs": ["a::b", "--exact"]}});
        let t = runnable_task(&r).unwrap();
        assert_eq!(t["command"], "cargo test --package x -- a::b --exact");
        assert_eq!(t["cwd"], "/p");
        assert!(runnable_task(&json!({"kind": "cargo", "args": {"cwd": "/p"}})).is_none());
    }

    #[test]
    fn lenses_follow_their_lines() {
        let l = |line| rustide_lsp::CodeLens { line, title: "Run".into(), command: Value::Null };
        let mut all = Lenses { asked: 1, server: vec![l(1), l(5)], ext: vec![l(9)] };
        all.shift(3, 2);
        assert_eq!(all.all().map(|x| x.line).collect::<Vec<_>>(), [1, 7, 11]);
    }
}
