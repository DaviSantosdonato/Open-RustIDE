//! What extensions show and change in the editor: decorations, choice boxes they drive, entries
//! in menus, texts that are not files, and the answers their language features give to it.

use super::document::{Attachment, Decoration, Document};
use super::ext_host::{runnable, ExtHost};
use super::quick_input::{Live, LiveItem, QuickInput};
use super::{Action, Severity, Tab, Workbench};
use eframe::egui::{self, Color32};
use rustide_extensions::theme::{parse_hex, Theme};
use rustide_text::{Position, Selection};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A color as extensions give it: `{"theme": "id"}`, `#rgb[a]`, `rgb()`, `rgba()`,
/// `var(--vscode-id)` or one of the common names.
pub fn css_color(v: &Value, theme: &Theme) -> Option<Color32> {
    let from_theme = |id: &str| theme.color(id).map(super::style::c);
    if let Some(id) = v["theme"].as_str() {
        return from_theme(id);
    }
    let s = v.as_str()?.trim().to_ascii_lowercase();
    if let Some(c) = parse_hex(&s) {
        return Some(super::style::c(c));
    }
    if let Some(inner) = s.strip_prefix("var(--vscode-").and_then(|r| r.strip_suffix(')')) {
        let name = inner.split(',').next().unwrap_or("").trim().to_string();
        return theme.colors.iter().find(|(k, _)| k.to_ascii_lowercase().replace('.', "-") == name).map(|(_, c)| super::style::c(*c));
    }
    if let Some(inner) = s.split_once('(').filter(|(f, _)| f.starts_with("rgb")).and_then(|(_, r)| r.strip_suffix(')')) {
        let n: Vec<f32> = inner
            .split([',', '/', ' '])
            .filter(|p| !p.trim().is_empty())
            .enumerate()
            .filter_map(|(i, p)| {
                let p = p.trim();
                match p.strip_suffix('%') {
                    Some(x) => x.parse::<f32>().ok().map(|x| x * 2.55),
                    None => p.parse::<f32>().ok().map(|x| if i == 3 { x * 255.0 } else { x }),
                }
            })
            .collect();
        let at = |i: usize| n.get(i).copied().unwrap_or(255.0).round().clamp(0.0, 255.0) as u8;
        return (n.len() >= 3).then(|| super::style::c([at(0), at(1), at(2), at(3)]));
    }
    let hex = match s.as_str() {
        "transparent" => return Some(Color32::TRANSPARENT),
        "red" => "#ff0000",
        "green" => "#008000",
        "blue" => "#0000ff",
        "yellow" => "#ffff00",
        "orange" => "#ffa500",
        "white" => "#ffffff",
        "black" => "#000000",
        "gray" | "grey" => "#808080",
        "darkgray" | "darkgrey" => "#a9a9a9",
        "lightgray" | "lightgrey" => "#d3d3d3",
        "cyan" | "aqua" => "#00ffff",
        "magenta" | "fuchsia" => "#ff00ff",
        "purple" => "#800080",
        "pink" => "#ffc0cb",
        "gold" => "#ffd700",
        "lime" => "#00ff00",
        "teal" => "#008080",
        _ => return None,
    };
    parse_hex(hex).map(super::style::c)
}

/// A wire position (UTF-16 columns) inside the document.
fn position(d: &Document, v: &Value) -> Position {
    let n = |k: &str| v[k].as_u64().unwrap_or(0) as usize;
    let line = n("line").min(d.ed.model.line_count().saturating_sub(1));
    Position::new(line, rustide_rpc::utf16_to_char(&d.ed.model.line(line), n("character")))
}

/// Decorations of one type, from the host's message.
pub fn decorations(d: &Document, theme: &Theme, p: &Value) -> Vec<Decoration> {
    let s = &p["style"];
    let attached = |v: &Value| {
        v["text"].as_str().map(|t| Attachment {
            // One line, and never longer than a screen.
            text: t.lines().next().unwrap_or("").chars().take(200).collect(),
            color: css_color(&v["color"], theme),
            background: css_color(&v["background"], theme),
            italic: v["italic"] == true,
        })
    };
    let border = match &s["border"] {
        Value::String(c) if c == "currentColor" => theme.color("editor.foreground").map(super::style::c),
        c => css_color(c, theme),
    };
    let base = Decoration {
        key: p["key"].as_str().unwrap_or("").to_string(),
        background: css_color(&s["background"], theme).filter(|c| *c != Color32::TRANSPARENT),
        color: css_color(&s["color"], theme),
        border: border.filter(|c| *c != Color32::TRANSPARENT),
        ruler: css_color(&s["ruler"], theme),
        underline: s["underline"] == true,
        strike: s["strike"] == true,
        italic: s["italic"] == true,
        opacity: s["opacity"].as_f64().map(|o| o.clamp(0.0, 1.0) as f32),
        whole_line: s["wholeLine"] == true,
        before: attached(&s["before"]),
        after: attached(&s["after"]),
        gutter: s["gutter"].as_str().map(String::from),
        ..Default::default()
    };
    p["ranges"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20_000)
        .map(|r| Decoration {
            start: position(d, &r["range"]["start"]),
            end: position(d, &r["range"]["end"]),
            before: attached(&r["before"]).or_else(|| base.before.clone()),
            after: attached(&r["after"]).or_else(|| base.after.clone()),
            hover: r["hover"].as_str().unwrap_or("").to_string(),
            ..base.clone()
        })
        .collect()
}

/// An entry an extension adds to a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuEntry {
    pub title: String,
    pub command: String,
    pub group: String,
}

/// Draws the entries, with a line between groups. Returns the command picked.
pub fn menu_ui(ui: &mut egui::Ui, entries: &[MenuEntry]) -> Option<String> {
    let mut picked = None;
    for (i, e) in entries.iter().enumerate() {
        if i == 0 || entries[i - 1].group != e.group {
            ui.separator();
        }
        if super::style::menu_item(ui, &e.title, "").clicked() {
            picked = Some(e.command.clone());
            ui.close_menu();
        }
    }
    picked
}

impl Workbench {
    /// How the host knows a document: its path, or a name for texts that are not files.
    pub fn doc_key(&self, id: u64) -> Option<String> {
        let d = self.docs.get(&id)?;
        Some(match (&d.path, &d.uri) {
            (Some(p), _) => p.to_string_lossy().into_owned(),
            (None, Some(u)) => u.clone(),
            (None, None) => format!("untitled:Untitled-{id}"),
        })
    }

    pub fn doc_by_uri(&self, uri: &str) -> Option<u64> {
        if let Some(id) = uri.strip_prefix("untitled:Untitled-").and_then(|n| n.parse().ok()) {
            return self.docs.get(&id).filter(|d| d.path.is_none() && d.uri.is_none()).map(|_| id);
        }
        self.docs.iter().find(|(_, d)| d.path.is_none() && d.uri.as_deref() == Some(uri)).map(|(id, _)| *id)
    }

    /// Entries of extensions for `menu` whose `when` holds; `own` answers the keys that only
    /// the place of the menu knows.
    pub fn ext_menu(&self, ctx: &egui::Context, menu: &str, own: &dyn Fn(&str) -> Option<String>) -> Vec<MenuEntry> {
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            return Vec::new();
        }
        let key = |k: &str| own(k).or_else(|| self.context_key(ctx, k));
        let exts = runnable(self);
        let mut v: Vec<(i64, MenuEntry)> = Vec::new();
        for e in &exts {
            for m in e.menus.iter().filter(|m| m.menu == menu) {
                if !m.when.as_deref().is_none_or(|w| rustide_config::keybindings::eval_when(w, &key)) {
                    continue;
                }
                let Some((_, title)) = e.commands.iter().find(|(c, _)| *c == m.command) else { continue };
                v.push((m.order, MenuEntry { title: title.clone(), command: m.command.clone(), group: m.group.clone() }));
            }
        }
        // `navigation` comes first, then the groups by name.
        v.sort_by(|a, b| (a.1.group != "navigation", &a.1.group, a.0).cmp(&(b.1.group != "navigation", &b.1.group, b.0)));
        v.into_iter().map(|x| x.1).collect()
    }

    /// Commands an extension hides from the palette (`"when": "false"`, or a context not met).
    pub fn ext_hidden_commands(&self, ctx: &egui::Context) -> std::collections::HashSet<String> {
        runnable(self)
            .iter()
            .flat_map(|e| e.menus.clone())
            .filter(|m| m.menu == "commandPalette")
            .filter(|m| m.when.as_deref().is_some_and(|w| !rustide_config::keybindings::eval_when(w, &|k| self.context_key(ctx, k))))
            .map(|m| m.command)
            .collect()
    }

    /// Keys of `when` clauses about the current file, settings (`config.x`) and what
    /// extensions set with `setContext`.
    pub fn ext_context_key(&self, key: &str) -> Option<String> {
        let plain = |v: &Value| match v {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            v => Some(v.to_string()),
        };
        if let Some(v) = self.ext_host.as_ref().and_then(|h| h.context.get(key)) {
            return plain(v);
        }
        if let Some(k) = key.strip_prefix("config.") {
            return plain(&self.settings.get(k));
        }
        let d = self.active_doc_id().and_then(|id| self.docs.get(&id));
        let file = d.and_then(|d| d.path.as_deref());
        match key {
            "editorIsOpen" => d.map(|_| "true".into()),
            "editorHasSelection" => d.filter(|d| !d.ed.primary().is_empty()).map(|_| "true".into()),
            "resourceFilename" => file.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()),
            "resourceExtname" => file.and_then(|p| p.extension()).map(|e| format!(".{}", e.to_string_lossy())),
            "resourcePath" => file.map(|p| p.to_string_lossy().into_owned()),
            "resourceScheme" => d.map(|d| match (&d.path, &d.uri) {
                (Some(_), _) => "file".into(),
                (None, Some(u)) => u.split(':').next().unwrap_or("").into(),
                (None, None) => "untitled".into(),
            }),
            "workspaceFolderCount" => Some(self.folder.iter().count().to_string()),
            "workbenchState" => Some(if self.folder.is_some() { "folder" } else { "empty" }.into()),
            _ => None,
        }
    }

    // ----- questions to extensions -----------------------------------------------------------

    /// Asks `method` about the cursor of a document; the answer comes back named `what:<id>`.
    pub fn ext_at_cursor(&mut self, id: u64, method: &str, what: &str) {
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            return;
        }
        self.ext_sync_docs(true);
        let Some(at) = self.ext_cursor(id) else { return };
        if let Some(h) = self.ext_host.as_mut() {
            h.request(method, at, &format!("{what}:{id}"));
        }
    }

    /// Inlay hints and occurrences of the symbol under the cursor, where no server gives them.
    pub fn ext_live_requests(&mut self, id: u64) {
        let hints_on = self.settings.string("editor.inlayHints.enabled") != "off";
        let Some(d) = self.docs.get(&id) else { return };
        let (ver, s, lang) = (d.version(), d.ed.primary(), d.language.clone());
        let settled = d.last_edit.is_none_or(|t| t.elapsed() > Duration::from_millis(400));
        if !settled || self.lsp.client(&lang).is_some() {
            return;
        }
        self.want_semantic(id);
        let Some(h) = self.ext_host.as_ref().filter(|h| h.alive) else { return };
        let (has_hints, has_marks) = (h.features.contains("inlay"), h.features.contains("highlight"));
        let d = self.docs.get_mut(&id).unwrap();
        let hints = hints_on && has_hints && d.inlay_asked != ver;
        let marks = has_marks && s.is_empty() && (d.highlights.0 != ver || d.highlights.1 != s.head);
        if hints {
            d.inlay_asked = ver;
        }
        if marks {
            d.highlights = (ver, s.head, Vec::new());
        }
        if hints {
            self.ext_at_cursor(id, "provideInlay", "inlay");
        }
        if marks {
            self.ext_at_cursor(id, "provideHighlights", "highlights");
        }
    }

    /// The cursor's column when suggestions are asked for: what their ranges take after it
    /// (a closing quote, the rest of a word) is replaced too.
    pub fn completion_tail(&self, id: u64) -> usize {
        self.docs.get(&id).map(|d| d.ed.primary().head.col).unwrap_or(0)
    }

    pub fn ext_settings_changed(&mut self) {
        let msg = self.ext_settings_json();
        if let Some(h) = self.ext_host.as_ref().filter(|h| h.alive) {
            h.notify("settings", msg);
        }
    }

    /// The effective settings and the layers written by hand.
    pub fn ext_settings_json(&self) -> Value {
        let layer = |l: &rustide_config::settings::Layer| {
            let mut m = l.values.clone();
            for (lang, over) in &l.overrides {
                m.insert(format!("[{lang}]"), Value::Object(over.clone()));
            }
            Value::Object(m)
        };
        json!({"settings": self.settings.all(), "user": layer(&self.settings.user), "workspace": layer(&self.settings.workspace)})
    }

    /// Answers an extension's message: the button picked, or none when it was closed.
    pub fn answer_message(&mut self, reply: Option<Value>, picked: Option<String>) {
        if reply.as_ref().is_some_and(|r| r == super::updates::RESTART) {
            if picked.is_some() {
                self.restart_updated();
            }
            return;
        }
        if reply.as_ref().and_then(|r| r.as_str()).is_some_and(|r| r.starts_with("_container.")) {
            if let (Some(r), Some(_)) = (reply.as_ref().and_then(|r| r.as_str()), &picked) {
                self.container_answer(r);
            }
            return;
        }
        if super::sync::is_answer(reply.as_ref()) {
            if picked.is_some() {
                self.sync_command(super::sync::OPEN);
            }
            return;
        }
        if let (Some(id), Some(h)) = (reply, self.ext_host.as_ref().filter(|h| h.alive)) {
            h.reply(&id, json!(picked));
        }
    }

    // ----- the choice box --------------------------------------------------------------------

    /// Tells the host when the box it opened is gone, whatever closed it.
    pub fn ext_quick_tick(&mut self) {
        let on_screen = self.quick.as_ref().and_then(|q| q.live.as_ref()).map(|l| l.id.clone());
        let Some(h) = self.ext_host.as_mut() else { return };
        if h.quick.is_some() && h.quick != on_screen {
            let id = h.quick.take();
            h.notify("quickHidden", json!({ "id": id }));
        }
    }

    fn ext_quick(&mut self, p: &Value) {
        let id = p["id"].as_str().unwrap_or("").to_string();
        let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
        let opening = self.quick.as_ref().and_then(|q| q.live.as_ref()).is_none_or(|l| l.id != id);
        if opening {
            let mut q = QuickInput::new("");
            q.live = Some(Live { id: id.clone(), input: p["kind"] == "input", ..Default::default() });
            self.quick = Some(q);
        }
        let Some(q) = &mut self.quick else { return };
        q.title = p["title"].as_str().filter(|t| !t.is_empty()).map(String::from);
        if p["setValue"] == true {
            q.text = s("value");
        }
        let l = q.live.as_mut().unwrap();
        l.placeholder = s("placeholder");
        l.prompt = s("prompt");
        l.message = s("message");
        l.password = p["password"] == true;
        l.busy = p["busy"] == true;
        l.many = p["many"] == true;
        l.stays = p["stays"] == true;
        if let Some(items) = p["items"].as_array() {
            l.items = items
                .iter()
                .map(|i| LiveItem {
                    label: i["label"].as_str().unwrap_or("").to_string(),
                    detail: i["detail"].as_str().unwrap_or("").to_string(),
                    picked: i["picked"] == true,
                    separator: i["separator"] == true,
                    always: i["always"] == true,
                })
                .collect();
            q.selected = if l.many { 0 } else { l.items.iter().position(|i| i.picked).unwrap_or(0) };
        }
    }

    // ----- messages of the host about the editor ---------------------------------------------

    /// Requests and notifications this file answers. False when `method` is not one of them.
    pub fn on_ext_ui_message(&mut self, method: &str, p: &Value, id: Option<&Value>) -> bool {
        let path = p["path"].as_str().unwrap_or("").to_string();
        let doc = self.find_doc_by_path(Path::new(&path)).filter(|_| !path.is_empty());
        let mut answer = Value::Null;
        match method {
            "quickOpen" => {
                // One box at a time: the one before is closed.
                if let Some(h) = self.ext_host.as_mut() {
                    if let Some(old) = h.quick.take().filter(|q| Some(q.as_str()) != p["id"].as_str()) {
                        h.notify("quickHidden", json!({ "id": old }));
                    }
                    h.quick = p["id"].as_str().map(String::from);
                }
                self.ext_quick(p);
            }
            "quickUpdate" => {
                if self.ext_host.as_ref().is_some_and(|h| h.quick.as_deref() == p["id"].as_str()) {
                    self.ext_quick(p);
                }
            }
            "quickClose" => {
                let ours = self.ext_host.as_mut().and_then(|h| h.quick.take_if(|q| Some(q.as_str()) == p["id"].as_str())).is_some();
                if ours && self.quick.as_ref().is_some_and(|q| q.live.is_some()) {
                    self.quick = None;
                    self.editor_focus_request = true;
                }
            }
            "decorations" => {
                let key = p["key"].as_str().unwrap_or("").to_string();
                if p["remove"] == true {
                    self.docs.values_mut().for_each(|d| d.set_decorations(&key, Vec::new()));
                } else if let Some(d) = doc.and_then(|id| self.docs.get_mut(&id)) {
                    let list = decorations(d, &self.theme, p);
                    d.set_decorations(&key, list);
                }
            }
            "revealRange" => {
                if let Some(d) = doc.and_then(|id| self.docs.get_mut(&id)) {
                    let line = p["line"].as_u64().unwrap_or(0) as usize;
                    let line = line.min(d.ed.model.line_count().saturating_sub(1));
                    let (first, last) = d.visible;
                    let kind = p["type"].as_u64().unwrap_or(0);
                    let seen = line >= first && line + 1 < last;
                    if kind == 1 || kind == 3 || !seen {
                        let above = if kind == 3 { 0 } else { last.saturating_sub(first) / 2 };
                        let top = d.view_map(None).first_row(line).saturating_sub(above);
                        d.scroll.y = top as f32 * self.line_height;
                        d.reveal = false;
                    }
                }
            }
            "setSelections" => {
                if let Some(d) = doc.and_then(|id| self.docs.get_mut(&id)) {
                    let list: Vec<Selection> = p["selections"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|s| Selection::new(position(d, &s["anchor"]), position(d, &s["active"])))
                        .collect();
                    if !list.is_empty() {
                        d.ed.selections = list;
                    }
                }
            }
            "insertSnippet" => {
                if let Some(d) = doc.and_then(|id| self.docs.get_mut(&id)) {
                    let (a, b) = (position(d, &p["range"]["start"]), position(d, &p["range"]["end"]));
                    super::editor_view::insert_snippet(d, a, b, p["text"].as_str().unwrap_or(""));
                    d.changed_from(a.line.saturating_sub(1));
                    self.ext_sync_docs(true);
                    answer = json!(true);
                }
            }
            "openDocument" => self.ext_open_document(p, &path, doc),
            "newDocument" => {
                let text = p["text"].as_str().unwrap_or("").replace("\r\n", "\n");
                let new = self.new_doc(None, &text, "UTF-8", p["languageId"].as_str().unwrap_or("plaintext"));
                self.ext_sync_docs(true);
                answer = json!(self.doc_key(new));
            }
            "closeEditor" => {
                if let Some(id) = doc {
                    for g in (0..self.groups.len()).rev() {
                        if let Some(t) = self.groups.get(g).and_then(|x| x.tabs.iter().position(|t| *t == Tab::Doc(id))) {
                            self.close_tab(g, t, false);
                        }
                    }
                }
            }
            "virtualChanged" => {
                if let Some(d) = doc.and_then(|id| self.docs.get_mut(&id)) {
                    d.ed.set_text(p["text"].as_str().unwrap_or(""));
                    d.ed.model.mark_saved();
                    d.changed_from(0);
                }
            }
            "setLanguage" => {
                if let Some(d) = doc.and_then(|id| self.docs.get_mut(&id)) {
                    d.set_language(p["languageId"].as_str().unwrap_or("plaintext"));
                }
                self.ext_sync_docs(true);
            }
            "saveAll" => {
                let dirty: Vec<u64> = self.docs.iter().filter(|(_, d)| d.is_dirty() && d.path.is_some()).map(|(id, _)| *id).collect();
                // Every one is tried, even after one that fails.
                let failed = dirty.into_iter().filter(|d| !self.save_doc(*d, false)).count();
                answer = json!(failed == 0);
            }
            "showDiff" => {
                let s = |k: &str| p[k].as_str().unwrap_or("");
                let mut tab = super::diff_view::DiffTab::new(
                    PathBuf::from(&path),
                    s("languageId"),
                    s("left"),
                    s("right"),
                    crate::i18n::t("Antes"),
                    crate::i18n::t("Depois"),
                );
                let n = self.next_doc;
                self.next_doc += 1;
                tab.title = s("title").to_string();
                self.diffs.insert(n, tab);
                self.show_tab(Tab::Diff(n), false);
            }
            "setContext" => {
                if let (Some(h), Some(k)) = (self.ext_host.as_mut(), p["key"].as_str()) {
                    h.context.insert(k.to_string(), p["value"].clone());
                }
            }
            "refreshLenses" => {
                self.docs.values_mut().for_each(|d| d.lenses.asked = u64::MAX);
            }
            "refreshTokens" => {
                self.docs.values_mut().for_each(|d| d.semantic.asked = u64::MAX);
            }
            "scm" => self.on_ext_scm(p),
            "secret" => {
                // Answered when the vault does.
                if let Some(id) = id {
                    self.ext_secret(id, p);
                }
                return true;
            }
            "refreshHints" => {
                self.docs.values_mut().for_each(|d| d.inlay_asked = u64::MAX);
            }
            "openExternal" => {
                let uri = p["uri"].as_str().unwrap_or("").to_string();
                let web = ["http://", "https://", "mailto:"].iter().any(|s| uri.starts_with(s));
                if web {
                    self.actions.push(Action::Run("_extHost.openUrl".into(), Some(json!(uri))));
                } else {
                    self.log(crate::i18n::t("Extensões"), &crate::tf!("Endereço não aberto: {uri}", "Address not opened: {uri}"));
                }
                answer = json!(web);
            }
            "openFolder" => match p["path"].as_str() {
                Some(f) => self.open_folder(PathBuf::from(f)),
                None => self.actions.push(Action::Run("workbench.action.files.openFolder".into(), None)),
            },
            "updateSetting" => {
                let (key, value) = (p["key"].as_str().unwrap_or(""), p["value"].clone());
                let done =
                    if p["workspace"] == true && self.folder.is_some() { self.settings.set_workspace(key, value) } else { self.settings.set_user(key, value) };
                match done {
                    Ok(()) => self.pending_settings_apply = true,
                    Err(e) => self.notify(Severity::Error, &crate::tf!("Não deu para gravar a configuração {key}: {e}", "Couldn't save setting {key}: {e}")),
                }
            }
            // In a folder of another computer, the same is done there.
            "moved" => {
                if let Some(from) = p["from"].as_str() {
                    match p["to"].as_str() {
                        Some(to) => rustide_rpc::ssh::renamed(Path::new(from), Path::new(to)),
                        None => rustide_rpc::ssh::removed(Path::new(from)),
                    }
                }
            }
            "trash" => match self.move_to_trash(Path::new(&path)) {
                Ok(()) => {}
                Err(e) => {
                    if let (Some(h), Some(id)) = (&self.ext_host, id) {
                        h.reply_error(id, &e);
                    }
                    return true;
                }
            },
            _ => return false,
        }
        if let (Some(h), Some(id)) = (&self.ext_host, id) {
            h.reply(id, answer);
        }
        true
    }

    /// Moves something being deleted to a folder of the editor instead of erasing it.
    pub fn move_to_trash(&mut self, path: &Path) -> Result<(), String> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let dir = rustide_config::paths::user_data_dir().join("trash").join(stamp.to_string());
        let name = path.file_name().ok_or("caminho sem nome")?;
        let moving = rustide_rpc::ssh::moving();
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::rename(path, dir.join(name))).map_err(|e| format!("{}: {e}", path.display()))?;
        rustide_rpc::ssh::removed(path);
        drop(moving);
        self.log(crate::i18n::t("Extensões"), &crate::tf!("{} foi para {}", "{} moved to {}", path.display(), dir.display()));
        Ok(())
    }

    fn ext_open_document(&mut self, p: &Value, path: &str, known: Option<u64>) {
        if p["beside"] == true {
            self.group_beside();
        }
        let id = match (known, p["text"].as_str()) {
            (Some(id), _) => Some(id),
            // Text the extension provides: a tab with its name, not a file.
            (None, Some(text)) => {
                let id = self.new_doc(None, &text.replace("\r\n", "\n"), "UTF-8", p["languageId"].as_str().unwrap_or("plaintext"));
                let d = self.docs.get_mut(&id).unwrap();
                d.uri = Some(path.to_string());
                d.untitled = p["title"].as_str().unwrap_or(path).to_string();
                Some(id)
            }
            (None, None) => {
                self.open_path(Path::new(path), None, p["preview"] == true);
                self.find_doc_by_path(Path::new(path)).or(self.active_doc_id())
            }
        };
        if let Some(id) = id {
            self.show_tab(Tab::Doc(id), false);
            if let (Some(d), true) = (self.docs.get_mut(&id), p["selection"].is_object()) {
                d.ed.selections = vec![Selection::new(position(d, &p["selection"]["start"]), position(d, &p["selection"]["end"]))];
                d.reveal = true;
            }
            if p["preserveFocus"] != true {
                self.editor_focus_request = true;
            }
        }
        self.ext_sync_docs(true);
    }
}

/// Characters that open suggestions in `lang`: `.` and `:` everywhere, and what extensions ask.
pub fn suggests_on(host: Option<&ExtHost>, lang: &str, c: char) -> bool {
    c == '.'
        || c == ':'
        || host.is_some_and(|h| h.alive && h.triggers.iter().any(|(langs, chars)| chars.contains(&c) && langs.iter().any(|l| l == lang || l == "*")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_of_extensions() {
        let theme = Theme::default_dark();
        let rgb = |r, g, b, a| Some(crate::workbench::style::c([r, g, b, a]));
        for (v, want) in [
            (json!("#ff8000"), rgb(255, 128, 0, 255)),
            (json!("rgba(255, 0, 0, 0.5)"), rgb(255, 0, 0, 128)),
            (json!("rgb(1 2 3 / 100%)"), rgb(1, 2, 3, 255)),
            (json!("Red"), rgb(255, 0, 0, 255)),
            (json!("nada"), None),
            (Value::Null, None),
        ] {
            assert_eq!(css_color(&v, &theme), want, "{v}");
        }
        let id = theme.colors.keys().next().unwrap().clone();
        let own = css_color(&json!({ "theme": id }), &theme);
        assert!(own.is_some());
        assert_eq!(css_color(&json!(format!("var(--vscode-{})", id.replace('.', "-"))), &theme), own);
    }

    #[test]
    fn decorations_attach_text_and_move_with_the_lines() {
        let mut d = Document::new(1, None, "um\ndois três\nquatro\n", "UTF-8", "plaintext");
        let at = |l: usize, a: usize, b: usize| json!({"range": {"start": {"line": l, "character": a}, "end": {"line": l, "character": b}}});
        let p = json!({"key": "k", "style": {"background": "#ff0000", "after": {"text": " fim"}}, "ranges": [at(1, 0, 4), at(2, 0, 6)]});
        let list = decorations(&d, &Theme::default_dark(), &p);
        d.set_decorations("k", list);
        d.view_map(None);
        // In the middle of a line the text takes columns; at its end it does not.
        assert_eq!(d.inlay, [(1, 4, " fim".to_string())]);
        d.ed.set_cursor(Position::new(0, 2), false);
        d.ed.type_text("\n\n");
        d.changed_from(0);
        d.view_map(None);
        assert_eq!(d.decorations.iter().map(|x| x.start.line).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(d.inlay[0].0, 3);
        d.set_decorations("k", Vec::new());
        assert!(d.inlay.is_empty() && d.decorations.is_empty());
    }
}
