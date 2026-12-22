//! Extension host: runs extension code (`package.json` "main") in Node, in its own process,
//! with `extension-host/host.js` giving it the `vscode` API. The editor and the host talk over
//! stdin/stdout with the same framing as language servers.
//!
//! Only extensions installed in Open RustIDE's own folder run code by default
//! (`extensions.runCode`): the VS Code folder is scanned for themes and languages, not run.

use super::{Action, Severity, Workbench};
use rustide_rpc::{Incoming, Process};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const HOST_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/extension-host/host.js"));
const TYPES_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/extension-host/types.js"));

/// Puts the host's files in `dir`; returns the script to run.
fn write_host(dir: &std::path::Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("types.js"), TYPES_JS)?;
    let script = dir.join("host.js");
    std::fs::write(&script, HOST_JS)?;
    Ok(script)
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusItem {
    pub id: String,
    pub text: String,
    pub tooltip: String,
    pub command: Option<String>,
    pub args: Value,
    pub right: bool,
    /// Higher ones are closer to the edge.
    pub priority: f64,
}

/// Work an extension shows as in progress (`window.withProgress`).
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub id: String,
    pub text: String,
    pub cancellable: bool,
}

/// A row of an extension's tree view; the element itself stays in the host.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeNode {
    pub handle: String,
    pub label: String,
    pub description: String,
    pub tooltip: String,
    pub collapsible: bool,
    pub command: bool,
    /// `contextValue`, for the `viewItem` of menus.
    pub context: String,
    /// The file the row stands for; its icon is the file's.
    pub file: Option<PathBuf>,
}

/// A tree view an extension registered (`registerTreeDataProvider` / `createTreeView`).
#[derive(Debug, Default)]
pub struct TreeView {
    pub id: String,
    pub title: String,
    /// Text above the rows, and what goes beside the title.
    pub message: String,
    pub description: String,
    pub open: bool,
    /// Children by parent handle ("" for the roots), as the host answered.
    pub children: HashMap<String, Vec<TreeNode>>,
    pub expanded: HashSet<String>,
    requested: HashSet<String>,
}

impl TreeView {
    /// The visible rows, depth first: (depth, node). Parents whose children are not here yet
    /// are listed in `missing` so they get asked for.
    pub fn rows(&self, missing: &mut Vec<String>) -> Vec<(usize, TreeNode)> {
        fn walk(t: &TreeView, parent: &str, depth: usize, out: &mut Vec<(usize, TreeNode)>, missing: &mut Vec<String>) {
            let Some(kids) = t.children.get(parent) else {
                if !t.requested.contains(parent) {
                    missing.push(parent.to_string());
                }
                return;
            };
            for k in kids {
                out.push((depth, k.clone()));
                if k.collapsible && t.expanded.contains(&k.handle) {
                    walk(t, &k.handle, depth + 1, out, missing);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, "", 0, &mut out, missing);
        out
    }
}

pub struct ExtHost {
    proc: Process,
    next_id: i64,
    /// Our requests waiting for an answer: id -> command name.
    pending: HashMap<i64, String>,
    pub registered: HashSet<String>,
    pub status_items: Vec<StatusItem>,
    pub trees: Vec<TreeView>,
    /// Documents the host knows.
    docs: HashMap<u64, Sent>,
    /// Last active editor sent.
    active: Value,
    focused: bool,
    pub dark: bool,
    pub progress: Vec<Progress>,
    /// What extensions set for `when` clauses (`setContext`).
    pub context: HashMap<String, Value>,
    /// Kinds of language features extensions registered: `inlay`, `highlight`...
    pub features: HashSet<String>,
    /// Characters that open suggestions: (languages, characters).
    pub triggers: Vec<(Vec<String>, Vec<char>)>,
    /// The choice box of an extension that is on screen.
    pub quick: Option<String>,
    /// Completion items extensions gave for the last request: (doc, items).
    pub completion: Option<(u64, Vec<rustide_lsp::CompletionItem>)>,
    pub alive: bool,
    pub node: String,
}

/// What the host was last told about a document.
struct Sent {
    key: String,
    language: String,
    version: u64,
    dirty: bool,
    at: Instant,
}

impl ExtHost {
    fn send(&self, v: Value) {
        let _ = self.proc.send(&v);
    }

    pub fn request(&mut self, method: &str, params: Value, what: &str) {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, what.to_string());
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    pub fn execute(&mut self, command: &str, args: Option<Value>) {
        let args = match args {
            Some(Value::Array(a)) => Value::Array(a),
            Some(v) => json!([v]),
            None => json!([]),
        };
        self.request("executeCommand", json!({"command": command, "args": args}), &format!("cmd:{command}"));
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn reply(&self, id: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    pub fn reply_error(&self, id: &Value, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": message}}));
    }

    pub fn shutdown(&mut self) {
        self.send(json!({"jsonrpc": "2.0", "method": "shutdown", "params": {}}));
        self.alive = false;
    }
}

/// Extensions whose code may run under the current `extensions.runCode` setting.
pub fn runnable(wb: &Workbench) -> Vec<rustide_extensions::Extension> {
    let mode = wb.settings.string("extensions.runCode");
    if mode == "off" {
        return Vec::new();
    }
    let own = rustide_config::paths::extensions_dir();
    let off = wb.settings.get("extensions.disabled");
    let off = |id: &str| off.as_array().is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(id))));
    wb.extensions
        .iter()
        .filter(|e| !off(&e.id) && e.main.as_ref().is_some_and(|m| m.exists()) && (mode == "all" || e.path.starts_with(&own)))
        .cloned()
        .collect()
}

impl Workbench {
    /// Starts the host once there are extensions with code to run; then routes its messages.
    pub fn ext_host_tick(&mut self, focused: bool) {
        if self.ext_host.is_none() && !self.ext_host_tried {
            self.ext_host_tried = true;
            self.start_ext_host();
        }
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            return;
        }
        self.ext_sync_docs(false);
        self.ext_quick_tick();
        let Some(h) = self.ext_host.as_mut() else { return };
        if h.focused != focused {
            h.focused = focused;
            h.notify("windowState", json!({ "focused": focused }));
        }
        let mut msgs = Vec::new();
        while let Ok(m) = h.proc.rx.try_recv() {
            msgs.push(m);
        }
        for m in msgs {
            match m {
                Incoming::Exited => {
                    if let Some(h) = self.ext_host.as_mut() {
                        h.alive = false;
                        h.status_items.clear();
                        h.progress.clear();
                        h.quick = None;
                    }
                    if self.quick.as_ref().is_some_and(|q| q.live.is_some()) {
                        self.quick = None;
                    }
                    self.log(crate::i18n::t("Extensões"), crate::i18n::t("O processo das extensões terminou."));
                }
                Incoming::Stderr(s) => self.log(crate::i18n::t("Extensões"), &s),
                Incoming::Message(v) => self.on_ext_message(v),
            }
        }
    }

    fn start_ext_host(&mut self) {
        let exts = runnable(self);
        self.ext_running = exts.iter().map(|e| e.id.clone()).collect();
        if exts.is_empty() {
            return;
        }
        let Some(node) = rustide_rpc::which("node") else {
            self.log(
                crate::i18n::t("Extensões"),
                crate::i18n::t("Node.js não encontrado: as extensões com código não vão rodar. Instale o Node.js para usá-las."),
            );
            return;
        };
        let dir = rustide_config::paths::user_data_dir().join("extension-host");
        let Ok(script) = write_host(&dir) else {
            self.log(crate::i18n::t("Extensões"), crate::i18n::t("Não deu para preparar o processo das extensões."));
            return;
        };
        let cmd = vec![node.to_string_lossy().into_owned(), script.to_string_lossy().into_owned()];
        let proc = match Process::spawn(&cmd, self.folder.as_deref()) {
            Ok(p) => p,
            Err(e) => {
                self.notify(Severity::Warning, &crate::tf!("Não deu para iniciar as extensões: {e}", "Couldn't start extensions: {e}"));
                return;
            }
        };
        let mut h = ExtHost {
            proc,
            next_id: 1,
            pending: HashMap::new(),
            registered: HashSet::new(),
            status_items: Vec::new(),
            trees: Vec::new(),
            docs: HashMap::new(),
            active: Value::Null,
            focused: true,
            dark: self.theme.dark,
            progress: Vec::new(),
            context: HashMap::new(),
            features: HashSet::new(),
            triggers: Vec::new(),
            quick: None,
            completion: None,
            alive: true,
            node: node.to_string_lossy().into_owned(),
        };
        let list: Vec<Value> = exts.iter().map(|e| json!({"id": e.id, "path": e.path, "main": e.main, "activationEvents": e.activation_events})).collect();
        let folders: Vec<PathBuf> = self.folder.iter().cloned().collect();
        let mut init = self.ext_settings_json();
        init["workspaceFolders"] = json!(folders);
        init["extensions"] = json!(list);
        init["webviewBase"] = json!(super::webview::BASE);
        init["storage"] = json!(rustide_config::paths::user_data_dir().join("extension-storage"));
        init["dark"] = json!(self.theme.dark);
        init["language"] = json!(if crate::i18n::is_english() { "en" } else { "pt-br" });
        init["commands"] = super::commands::COMMANDS.iter().map(|(id, _)| *id).collect();
        h.request("init", init, "init");
        let names: Vec<String> = exts.iter().map(|e| e.display_name.clone()).collect();
        self.log(
            crate::i18n::t("Extensões"),
            &crate::tf!("Rodando {} extensão(ões) com código: {}", "Running {} extension(s) with code: {}", names.len(), names.join(", ")),
        );
        self.ext_host = Some(h);
    }

    /// Sends opened, changed and closed documents and the active editor to the host. Typing is
    /// sent at most every 300 ms per document unless `now` asks for it right away.
    pub fn ext_sync_docs(&mut self, now: bool) {
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            return;
        }
        let active_id = self.active_doc_id();
        let keys: HashMap<u64, String> = self.docs.keys().filter_map(|id| Some((*id, self.doc_key(*id)?))).collect();
        let Some(h) = self.ext_host.as_mut() else { return };
        // Closed, or saved with another name.
        let gone: Vec<u64> = h.docs.iter().filter(|(id, sent)| keys.get(id) != Some(&sent.key)).map(|(id, _)| *id).collect();
        for id in gone {
            if let Some(sent) = h.docs.remove(&id) {
                h.notify("didClose", json!({ "path": sent.key }));
            }
        }
        for (id, d) in &self.docs {
            let Some(key) = keys.get(id) else { continue };
            let (version, dirty) = (d.version(), d.is_dirty());
            let new = Sent { key: key.clone(), language: d.language.clone(), version, dirty, at: Instant::now() };
            match h.docs.get_mut(id) {
                None => {
                    let eol = if d.ed.model.eol.label() == "CRLF" { 2 } else { 1 };
                    h.notify(
                        "didOpen",
                        json!({"path": key, "languageId": d.language, "version": version, "text": d.ed.model.text(), "eol": eol, "dirty": dirty}),
                    );
                    h.docs.insert(*id, new);
                }
                Some(sent) => {
                    let relabel = sent.language != d.language;
                    let change = (sent.version != version || sent.dirty != dirty) && (now || relabel || sent.at.elapsed() > Duration::from_millis(300));
                    if change {
                        *sent = new;
                        h.notify("didChange", json!({"path": key, "version": version, "text": d.ed.model.text(), "dirty": dirty}));
                    } else if relabel {
                        sent.language = new.language;
                    }
                    if relabel {
                        h.notify("didChangeLanguage", json!({"path": key, "languageId": d.language}));
                    }
                }
            }
        }
        let active = match active_id.and_then(|id| self.docs.get(&id).zip(keys.get(&id))) {
            Some((d, key)) => {
                let at = |p: rustide_text::Position| json!({"line": p.line, "character": rustide_rpc::char_to_utf16(&d.ed.model.line(p.line), p.col)});
                let selections: Vec<Value> = d.ed.selections.iter().map(|s| json!({"anchor": at(s.anchor), "active": at(s.head)})).collect();
                let others: Vec<&String> = self
                    .groups
                    .iter()
                    .filter_map(|g| match g.active_tab() {
                        Some(super::Tab::Doc(id)) if Some(*id) != active_id => keys.get(id),
                        _ => None,
                    })
                    .collect();
                json!({
                    "path": key, "selections": selections, "visible": [d.visible.0, d.visible.1], "others": others,
                    "options": {"tabSize": d.ed.options.tab_size, "insertSpaces": d.ed.options.insert_spaces},
                })
            }
            None => json!({ "path": null, "selections": [] }),
        };
        if active != h.active {
            h.notify("activeEditor", active.clone());
            h.active = active;
        }
    }

    /// Asks extensions for completion items at the cursor; they join the language server's.
    pub fn ext_request_completion(&mut self, id: u64) {
        self.ext_sync_docs(true);
        let Some(mut pos) = self.ext_cursor(id) else { return };
        // The character that asked for it, when it is not part of a word.
        let head = self.docs[&id].ed.primary().head;
        let before = head.col.checked_sub(1).and_then(|c| self.docs[&id].ed.model.line(head.line).chars().nth(c));
        if let Some(c) = before.filter(|c| super::ext_ui::suggests_on(self.ext_host.as_ref(), &self.docs[&id].language, *c)) {
            pos["trigger"] = json!(c.to_string());
        }
        if let Some(h) = self.ext_host.as_mut().filter(|h| h.alive) {
            h.completion = None;
            h.request("provideCompletion", pos, &format!("completion:{id}"));
        }
    }

    pub fn ext_request_hover(&mut self, id: u64, at: rustide_text::Position) {
        self.ext_sync_docs(true);
        let Some(p) = self.doc_key(id) else { return };
        let d = &self.docs[&id];
        let c = rustide_rpc::char_to_utf16(&d.ed.model.line(at.line), at.col);
        if let Some(h) = self.ext_host.as_mut().filter(|h| h.alive) {
            h.request("provideHover", json!({"path": p, "line": at.line, "character": c}), &format!("hover:{id}"));
        }
    }

    /// Asks extensions for a definition or a formatting of the document. False when the host
    /// is not running, so the caller can say nothing can answer.
    pub fn ext_provide(&mut self, what: &str, id: u64, lang: &str, tab: usize, spaces: bool) -> bool {
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            return false;
        }
        self.ext_sync_docs(true);
        let Some(mut params) = self.ext_cursor(id) else { return false };
        let h = self.ext_host.as_mut().unwrap();
        match what {
            "typeDefinition" => h.request("provideTypeDefinition", params, &format!("definition:{lang}")),
            "implementation" => h.request("provideImplementation", params, &format!("definition:{lang}")),
            "definition" => h.request("provideDefinition", params, &format!("definition:{lang}")),
            "prepareRename" => h.request("prepareRename", params, &format!("prepareRename:{lang}")),
            "references" => h.request("provideReferences", params, &format!("references:{lang}")),
            "symbols" => {
                let path = params["path"].clone();
                h.request("provideSymbols", json!({ "path": path }), &format!("symbols:{}", path.as_str().unwrap_or("")))
            }
            _ => {
                params["tabSize"] = json!(tab);
                params["insertSpaces"] = json!(spaces);
                h.request("provideFormatting", params, &format!("format:{id}"));
            }
        }
        true
    }

    /// Rename through an extension (when no language server is running).
    pub fn ext_rename(&mut self, id: u64, lang: &str, new_name: &str) {
        let Some((_, at)) = self.rename_at.take() else { return };
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            self.status(&crate::tf!("Nenhum servidor de linguagem rodando para {lang}", "No language server running for {lang}"));
            return;
        }
        self.ext_sync_docs(true);
        let Some(p) = self.doc_key(id) else { return };
        let d = &self.docs[&id];
        let c16 = rustide_rpc::char_to_utf16(&d.ed.model.line(at.line), at.col);
        let params = json!({"path": p, "line": at.line, "character": c16, "newName": new_name});
        self.ext_host.as_mut().unwrap().request("provideRename", params, "rename");
    }

    /// Code actions from extensions for a range (when no language server is running).
    pub fn ext_code_actions(&mut self, id: u64, start: (usize, usize), end: (usize, usize), silent: bool) -> bool {
        if !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            return false;
        }
        self.ext_sync_docs(true);
        let Some(p) = self.doc_key(id) else { return false };
        let d = &self.docs[&id];
        let wire = |(l, c): (usize, usize)| json!({"line": l, "character": c});
        let diags: Vec<Value> = d
            .diagnostics
            .iter()
            .filter(|x| x.range.start.0 <= end.0 && x.range.end.0 >= start.0)
            .map(|x| {
                let sev = match x.severity {
                    rustide_lsp::Severity::Error => 0,
                    rustide_lsp::Severity::Warning => 1,
                    rustide_lsp::Severity::Information => 2,
                    rustide_lsp::Severity::Hint => 3,
                };
                json!({"range": {"start": wire(x.range.start), "end": wire(x.range.end)}, "message": x.message, "severity": sev, "source": x.source})
            })
            .collect();
        let params = json!({"path": p, "range": {"start": wire(start), "end": wire(end)}, "diagnostics": diags, "silent": silent});
        self.ext_host.as_mut().unwrap().request("provideCodeActions", params, &format!("codeActions:{silent}:{p}"));
        true
    }

    fn ext_range(v: &Value) -> rustide_lsp::Range {
        let pos = |v: &Value| (v["line"].as_u64().unwrap_or(0) as usize, v["character"].as_u64().unwrap_or(0) as usize);
        rustide_lsp::Range { start: pos(&v["start"]), end: pos(&v["end"]) }
    }

    pub fn ext_cursor(&self, id: u64) -> Option<Value> {
        let d = self.docs.get(&id)?;
        let p = self.doc_key(id)?;
        let h = d.ed.primary().head;
        Some(json!({"path": p, "line": h.line, "character": rustide_rpc::char_to_utf16(&d.ed.model.line(h.line), h.col)}))
    }

    /// Edits an extension asked for, in UTF-16 columns like the language server's.
    fn ext_apply_edits(&mut self, edits: &Value) -> usize {
        let files = Self::ext_files(edits);
        self.apply_workspace_edit(files)
    }

    /// Wire edits (`[{path, range, newText}]`) grouped by file.
    fn ext_files(edits: &Value) -> Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)> {
        let mut files: Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)> = Vec::new();
        for e in edits.as_array().into_iter().flatten() {
            let Some(p) = e["path"].as_str().map(PathBuf::from) else { continue };
            let pos = |v: &Value| (v["line"].as_u64().unwrap_or(0) as usize, v["character"].as_u64().unwrap_or(0) as usize);
            let edit = rustide_lsp::TextEdit {
                range: rustide_lsp::Range { start: pos(&e["range"]["start"]), end: pos(&e["range"]["end"]) },
                new_text: e["newText"].as_str().unwrap_or("").to_string(),
            };
            match files.iter_mut().find(|(f, _)| *f == p) {
                Some((_, v)) => v.push(edit),
                None => files.push((p, vec![edit])),
            }
        }
        files
    }

    fn ext_completion_items(v: &Value) -> Vec<rustide_lsp::CompletionItem> {
        v.as_array()
            .into_iter()
            .flatten()
            .map(|i| {
                let s = |k: &str| i[k].as_str().unwrap_or("").to_string();
                rustide_lsp::CompletionItem {
                    label: s("label"),
                    kind: i["kind"].as_u64().unwrap_or(1),
                    detail: s("detail"),
                    insert_text: s("insertText"),
                    range: i["range"].is_object().then(|| Self::ext_range(&i["range"])),
                    sort_text: s("sortText"),
                    filter_text: s("filterText"),
                    snippet: i["snippet"] == true,
                    ..Default::default()
                }
            })
            .filter(|i| !i.label.is_empty())
            .collect()
    }

    /// Rescans extensions and starts the host again, after an install or uninstall.
    pub fn restart_ext_host(&mut self) {
        if let Some(h) = self.ext_host.as_mut() {
            h.shutdown();
        }
        self.ext_host = None;
        self.ext_host_tried = false;
        self.extensions = rustide_extensions::scan(&rustide_extensions::default_dirs());
        self.publish_grammars();
        self.snippet_cache.clear();
        self.keybindings = super::load_keybindings(&self.extensions);
    }

    /// Asks for a `.vsix` file and installs it (Extensions › Install from VSIX...).
    pub fn install_vsix_dialog(&mut self) {
        let Some(file) =
            rfd::FileDialog::new().set_title(crate::i18n::t("Instalar extensão")).add_filter(crate::i18n::t("Pacote de extensão"), &["vsix"]).pick_file()
        else {
            return;
        };
        self.install_vsix(&file);
    }

    pub fn install_vsix(&mut self, file: &std::path::Path) {
        let root = rustide_config::paths::extensions_dir();
        let _ = std::fs::create_dir_all(&root);
        match rustide_extensions::install_vsix(file, &root) {
            Ok(e) => {
                self.restart_ext_host();
                self.selected_extension = Some(e.id.clone());
                self.notify(Severity::Info, &format!("{} {} instalada.", e.display_name, e.version));
            }
            Err(err) => self.notify(Severity::Error, &crate::tf!("Não deu para instalar a extensão: {err}", "Couldn't install the extension: {err}")),
        }
    }

    pub fn uninstall_extension(&mut self, id: &str) {
        let Some(e) = self.extensions.iter().find(|x| x.id == id).cloned() else { return };
        let ok = rfd::MessageDialog::new()
            .set_title(crate::i18n::t("Desinstalar extensão"))
            .set_description(crate::tf!(
                "Desinstalar {}? A pasta {} será apagada.",
                "Uninstall {}? The folder {} will be deleted.",
                e.display_name,
                e.path.display()
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if ok != rfd::MessageDialogResult::Yes {
            return;
        }
        match rustide_extensions::uninstall(&e, &rustide_config::paths::extensions_dir()) {
            Ok(()) => {
                self.restart_ext_host();
                self.notify(Severity::Info, &crate::tf!("{} desinstalada.", "{} uninstalled.", e.display_name));
            }
            Err(err) => self.notify(Severity::Error, &crate::tf!("Não deu para desinstalar: {err}", "Couldn't uninstall: {err}")),
        }
    }

    /// True if a command belongs to an extension that can run (registered or contributed).
    pub fn is_ext_command(&self, cmd: &str) -> bool {
        let Some(h) = self.ext_host.as_ref().filter(|h| h.alive) else { return false };
        h.registered.contains(cmd) || runnable(self).iter().any(|e| e.commands.iter().any(|(c, _)| c == cmd))
    }

    /// Asks the host for the children of `parent` ("" for the roots) of a tree view.
    pub fn ext_tree_children(&mut self, view: &str, parent: &str) {
        let Some(h) = self.ext_host.as_mut().filter(|h| h.alive) else { return };
        let Some(t) = h.trees.iter_mut().find(|t| t.id == view) else { return };
        if !t.requested.insert(parent.to_string()) {
            return;
        }
        let params = json!({"view": view, "parent": if parent.is_empty() { Value::Null } else { json!(parent) }});
        h.request("treeChildren", params, &format!("tree:{view}\u{1}{parent}"));
    }

    /// A click on a tree row: runs the row's command in the host.
    pub fn ext_tree_click(&mut self, handle: &str) {
        if let Some(h) = self.ext_host.as_ref().filter(|h| h.alive) {
            h.notify("treeClick", json!({ "handle": handle }));
        }
    }

    fn on_ext_message(&mut self, v: Value) {
        let method = v["method"].as_str().unwrap_or("").to_string();
        let p = &v["params"];
        let id = v.get("id").cloned();
        match (method.as_str(), id) {
            // Answers to our requests.
            ("", Some(id)) => {
                let what = id.as_i64().and_then(|i| self.ext_host.as_mut().and_then(|h| h.pending.remove(&i))).unwrap_or_default();
                if let Some(err) = v.get("error") {
                    let msg = err["message"].as_str().unwrap_or("erro").to_string();
                    self.log(crate::i18n::t("Extensões"), &format!("{what}: {msg}"));
                    // A feature that fails while typing only goes to the log.
                    if let Some(what) = what.strip_prefix("cmd:") {
                        self.notify(Severity::Error, &crate::tf!("O comando '{what}' falhou: {msg}", "Command '{what}' failed: {msg}"));
                    }
                } else if let Some((view, parent)) = what.strip_prefix("tree:").and_then(|s| s.split_once('\u{1}')) {
                    let nodes: Vec<TreeNode> = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|n| TreeNode {
                            handle: n["handle"].as_str().unwrap_or("").to_string(),
                            label: n["label"].as_str().unwrap_or("").to_string(),
                            description: n["description"].as_str().unwrap_or("").to_string(),
                            tooltip: n["tooltip"].as_str().unwrap_or("").to_string(),
                            collapsible: n["collapsible"] == true,
                            command: n["command"] == true,
                            context: n["context"].as_str().unwrap_or("").to_string(),
                            file: n["file"].as_str().map(PathBuf::from),
                        })
                        .collect();
                    let expanded: Vec<String> = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|n| n["expanded"] == true)
                        .filter_map(|n| n["handle"].as_str().map(String::from))
                        .collect();
                    if let Some(t) = self.ext_host.as_mut().and_then(|h| h.trees.iter_mut().find(|t| t.id == view)) {
                        t.children.insert(parent.to_string(), nodes);
                        t.expanded.extend(expanded);
                    }
                } else if let Some(doc) = what.strip_prefix("completion:").and_then(|s| s.parse::<u64>().ok()) {
                    let items = Self::ext_completion_items(&v["result"]);
                    if items.is_empty() {
                        return;
                    }
                    if let Some(h) = self.ext_host.as_mut() {
                        h.completion = Some((doc, items.clone()));
                    }
                    match &mut self.completion {
                        Some(c) if c.doc == doc => c.items.extend(items),
                        _ => {
                            let anchor = self.word_prefix_start(doc);
                            let screen = self.cursor_screen.unwrap_or_default();
                            self.completion = Some(super::editor_view::Completion { doc, items, selected: 0, anchor, screen, tail: self.completion_tail(doc) });
                        }
                    }
                } else if let Some(rest) = what.strip_prefix("codeActions:") {
                    let (silent, path) = rest.split_once(':').unwrap_or(("false", ""));
                    let actions: Vec<rustide_lsp::CodeAction> = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|a| rustide_lsp::CodeAction {
                            title: a["title"].as_str().unwrap_or("").to_string(),
                            kind: a["kind"].as_str().unwrap_or("").to_string(),
                            preferred: a["preferred"] == true,
                            edit: Self::ext_files(&a["edits"]),
                            renames: Vec::new(),
                            // Marked so applying runs it in the extension host, not a server.
                            command: a["command"]
                                .is_object()
                                .then(|| json!({"ext": true, "command": a["command"]["command"], "arguments": a["command"]["arguments"]})),
                            raw: Value::Null,
                        })
                        .collect();
                    let lang = self.active_doc().map(|d| d.language.clone()).unwrap_or_default();
                    self.on_lsp_event(&lang, rustide_lsp::LspEvent::CodeActions { path: PathBuf::from(path), actions, silent: silent == "true" });
                } else if what.starts_with("prepareRename:") {
                    let r = &v["result"];
                    if let Some(e) = r["error"].as_str() {
                        self.status(e);
                        self.rename_at = None;
                    } else if r.is_null() {
                        self.on_prepare_rename(std::path::Path::new(""), None);
                    } else {
                        let placeholder = r["placeholder"].as_str().map(String::from);
                        self.on_prepare_rename(std::path::Path::new(""), Some((Self::ext_range(&r["range"]), placeholder)));
                    }
                } else if what == "rename" {
                    if let Some(e) = v["result"]["error"].as_str() {
                        self.status(e);
                    } else {
                        let files = Self::ext_files(&v["result"]);
                        self.preview_rename(files, Vec::new());
                    }
                } else if let Some(lang) = what.strip_prefix("definition:") {
                    let locs: Vec<rustide_lsp::Location> = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| Some(rustide_lsp::Location { path: PathBuf::from(l["path"].as_str()?), range: Self::ext_range(&l["range"]) }))
                        .collect();
                    if locs.is_empty() {
                        self.status(crate::i18n::t("Nenhuma definição encontrada"));
                    } else {
                        self.on_lsp_event(lang, rustide_lsp::LspEvent::Definition(locs));
                    }
                } else if let Some(lang) = what.strip_prefix("references:") {
                    let locs: Vec<rustide_lsp::Location> = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| Some(rustide_lsp::Location { path: PathBuf::from(l["path"].as_str()?), range: Self::ext_range(&l["range"]) }))
                        .collect();
                    if locs.is_empty() {
                        self.status(crate::i18n::t("Nenhuma referência encontrada"));
                    } else {
                        self.on_lsp_event(lang, rustide_lsp::LspEvent::References(locs));
                    }
                } else if let Some(path) = what.strip_prefix("symbols:") {
                    let symbols: Vec<rustide_lsp::Symbol> = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|x| rustide_lsp::Symbol {
                            name: x["name"].as_str().unwrap_or("").to_string(),
                            kind: x["kind"].as_u64().unwrap_or(13),
                            range: Self::ext_range(&x["range"]),
                            depth: x["depth"].as_u64().unwrap_or(0) as usize,
                        })
                        .collect();
                    self.on_lsp_event("", rustide_lsp::LspEvent::Symbols { path: PathBuf::from(path), symbols });
                } else if let Some(doc) = what.strip_prefix("format:").and_then(|s| s.parse::<u64>().ok()) {
                    let edits: Vec<rustide_lsp::TextEdit> = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|e| rustide_lsp::TextEdit { range: Self::ext_range(&e["range"]), new_text: e["newText"].as_str().unwrap_or("").to_string() })
                        .collect();
                    if edits.is_empty() {
                        self.status(crate::i18n::t("Nada a formatar"));
                    } else {
                        self.apply_lsp_edits(doc, &edits);
                    }
                    self.formatted(doc);
                } else if let Some(doc) = what.strip_prefix("hover:").and_then(|s| s.parse::<u64>().ok()) {
                    let text = v["result"].as_str().unwrap_or("").trim().to_string();
                    if let Some(h) = self.hover.as_mut().filter(|h| h.doc == doc && !text.is_empty()) {
                        h.text = if h.text.is_empty() { text } else { format!("{}\n---\n{text}", h.text) };
                    }
                } else if what.starts_with("signature:") {
                    self.on_lsp_event("", rustide_lsp::LspEvent::SignatureHelp(rustide_lsp::signature_help(&v["result"])));
                } else if let Some(doc) = what.strip_prefix("inlay:").and_then(|s| s.parse::<u64>().ok()) {
                    let Some(path) = self.doc_key(doc).map(PathBuf::from) else { return };
                    let hints = v["result"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|h| rustide_lsp::InlayHint {
                            line: h["line"].as_u64().unwrap_or(0) as usize,
                            col16: h["character"].as_u64().unwrap_or(0) as usize,
                            label: h["label"].as_str().unwrap_or("").to_string(),
                            pad_left: h["padLeft"] == true,
                            pad_right: h["padRight"] == true,
                        })
                        .collect();
                    self.on_lsp_event("", rustide_lsp::LspEvent::InlayHints { path, hints });
                } else if let Some(doc) = what.strip_prefix("highlights:").and_then(|s| s.parse::<u64>().ok()) {
                    let Some(path) = self.doc_key(doc).map(PathBuf::from) else { return };
                    let ranges = v["result"].as_array().into_iter().flatten().map(|h| Self::ext_range(&h["range"])).collect();
                    self.on_lsp_event("", rustide_lsp::LspEvent::Highlights { path, ranges });
                } else if let Some(doc) = what.strip_prefix("codeLens:").and_then(|s| s.parse::<u64>().ok()) {
                    self.on_ext_lenses(doc, &v["result"]);
                } else if let Some(doc) = what.strip_prefix("semantic:").and_then(|s| s.parse::<u64>().ok()) {
                    let Some(path) = self.docs.get(&doc).and_then(|d| d.path.clone()) else { return };
                    let r = &v["result"];
                    self.on_semantic(&path, rustide_lsp::semantic_tokens(&r["data"], &r["legend"]));
                } else if let Some(query) = what.strip_prefix("workspaceSymbols:") {
                    let symbols = v["result"].as_array().into_iter().flatten().filter_map(|s| {
                        let at = rustide_lsp::Location { path: PathBuf::from(s["path"].as_str()?), range: Self::ext_range(&s["range"]) };
                        Some(rustide_lsp::WorkspaceSymbol {
                            name: s["name"].as_str()?.to_string(),
                            kind: s["kind"].as_u64().unwrap_or(13),
                            container: s["container"].as_str().unwrap_or("").to_string(),
                            at,
                        })
                    });
                    self.on_project_symbols(query.to_string(), symbols.collect());
                } else if what == "init" {
                    let node = self.ext_host.as_ref().map(|h| h.node.clone()).unwrap_or_default();
                    self.log(
                        crate::i18n::t("Extensões"),
                        &crate::tf!(
                            "Processo das extensões pronto (Node {} em {node}).",
                            "Extension process ready (Node {} at {node}).",
                            v["result"]["node"].as_str().unwrap_or("?")
                        ),
                    );
                }
            }
            // Requests from extensions.
            ("executeCommand", Some(id)) => {
                let cmd = p["command"].as_str().unwrap_or("").to_string();
                let args = p["args"].as_array().and_then(|a| a.first().cloned());
                self.actions.push(Action::Run(cmd, args));
                if let Some(h) = &self.ext_host {
                    h.reply(&id, Value::Null);
                }
            }
            ("showMessage", Some(id)) => {
                let items: Vec<String> = p["items"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                self.notify(message_severity(p), p["text"].as_str().unwrap_or(""));
                if let Some(n) = self.notifications.last_mut() {
                    n.buttons = items;
                    n.reply = Some(id);
                }
            }
            ("applyEdit", Some(id)) => {
                let n = self.ext_apply_edits(&p["edits"]);
                if let Some(h) = &self.ext_host {
                    h.reply(&id, json!(n > 0));
                }
            }
            ("saveDocument", Some(id)) => {
                let doc = p["path"].as_str().and_then(|s| self.find_doc_by_path(std::path::Path::new(s)));
                let ok = doc.is_some_and(|d| self.save_doc(d, false));
                if let Some(h) = &self.ext_host {
                    h.reply(&id, json!(ok));
                }
            }
            ("clipboardRead", Some(id)) => {
                let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
                if let Some(h) = &self.ext_host {
                    h.reply(&id, json!(text));
                }
            }
            ("openDialog" | "saveDialog", Some(id)) => {
                let mut d = rfd::FileDialog::new();
                if let Some(t) = p["title"].as_str().filter(|t| !t.is_empty()) {
                    d = d.set_title(t);
                }
                if let Some(start) = p["start"].as_str() {
                    let s = PathBuf::from(start);
                    d = if s.is_dir() { d.set_directory(&s) } else { d.set_directory(s.parent().unwrap_or(&s)) };
                } else if let Some(f) = &self.folder {
                    d = d.set_directory(f);
                }
                for (name, exts) in p["filters"].as_object().into_iter().flatten() {
                    let exts: Vec<String> = exts.as_array().into_iter().flatten().filter_map(|e| e.as_str().map(String::from)).collect();
                    d = d.add_filter(name, &exts);
                }
                let answer = if method == "saveDialog" {
                    json!(d.save_file())
                } else if p["folders"] == true {
                    json!(if p["many"] == true { d.pick_folders() } else { d.pick_folder().map(|f| vec![f]) })
                } else {
                    json!(if p["many"] == true { d.pick_files() } else { d.pick_file().map(|f| vec![f]) })
                };
                if let Some(h) = &self.ext_host {
                    h.reply(&id, answer);
                }
            }
            (_, Some(id)) => {
                let p = p.clone();
                if self.on_ext_ui_message(&method, &p, Some(&id)) {
                    return;
                }
                if let Some(h) = &self.ext_host {
                    h.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("não suportado: {method}")}}));
                }
            }
            // Notifications.
            ("showMessage", None) => {
                self.notify(message_severity(p), p["text"].as_str().unwrap_or(""));
            }
            ("clipboardWrite", None) => {
                if let Some(t) = p["text"].as_str() {
                    ctx_copy_text(t);
                }
            }
            ("terminalCreate", None) => {
                let cwd = p["cwd"].as_str().map(PathBuf::from);
                let before = self.terminals.len();
                let env: Vec<(String, String)> =
                    p["env"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
                let args: Vec<String> = p["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
                match p["shell"].as_str().filter(|s| !s.is_empty()) {
                    Some(shell) => self.new_terminal_with(shell, &args, &env, cwd),
                    None => {
                        let (shell, args) = rustide_terminal::default_shell(&self.settings.string("terminal.integrated.defaultProfile.windows"));
                        self.new_terminal_with(&shell, &args, &env, cwd)
                    }
                }
                if self.terminals.len() > before {
                    let t = self.terminals.last_mut().unwrap();
                    t.ext_id = p["id"].as_str().map(String::from);
                    if let Some(n) = p["name"].as_str().filter(|n| !n.is_empty()) {
                        t.title = n.to_string();
                    }
                }
            }
            ("terminalSend", None) => {
                let id = p["id"].as_str();
                if let Some(t) = self.terminals.iter().find(|t| t.ext_id.as_deref() == id) {
                    t.term.write(p["text"].as_str().unwrap_or("").as_bytes());
                }
            }
            ("terminalShow", None) => {
                let id = p["id"].as_str();
                if let Some(i) = self.terminals.iter().position(|t| t.ext_id.as_deref() == id) {
                    self.active_terminal = i;
                    self.panel_visible = true;
                    self.panel_view = super::PanelView::Terminal;
                }
            }
            ("terminalHide", None) => {
                let id = p["id"].as_str();
                if self.panel_view == super::PanelView::Terminal && self.terminals.get(self.active_terminal).is_some_and(|t| t.ext_id.as_deref() == id) {
                    self.panel_visible = false;
                }
            }
            ("terminalClose", None) => {
                let id = p["id"].as_str();
                if let Some(i) = self.terminals.iter().position(|t| t.ext_id.as_deref() == id) {
                    self.remove_terminal(i);
                }
            }
            ("registerCommand", None) => {
                if let (Some(h), Some(c)) = (self.ext_host.as_mut(), p["command"].as_str()) {
                    if p["remove"] == true {
                        h.registered.remove(c);
                    } else {
                        h.registered.insert(c.to_string());
                    }
                }
            }
            ("statusBar", None) => {
                let Some(h) = self.ext_host.as_mut() else { return };
                let sid = p["id"].as_str().unwrap_or("").to_string();
                h.status_items.retain(|s| s.id != sid);
                if p["remove"] != true && p["visible"] == true {
                    h.status_items.push(StatusItem {
                        id: sid,
                        text: p["text"].as_str().unwrap_or("").trim().to_string(),
                        tooltip: p["tooltip"].as_str().unwrap_or("").to_string(),
                        command: p["command"].as_str().map(String::from),
                        args: p["args"].clone(),
                        right: p["right"] == true,
                        priority: p["priority"].as_f64().unwrap_or(0.0),
                    });
                    h.status_items.sort_by(|a, b| b.priority.total_cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
                }
            }
            ("output", None) => {
                let ch = p["channel"].as_str().unwrap_or(crate::i18n::t("Extensões")).to_string();
                let text = p["text"].as_str().unwrap_or("");
                if p["clear"] == true {
                    self.output.retain(|(c, _)| *c != ch);
                }
                if p["show"] == true {
                    self.output_channel = ch.clone();
                    self.panel_visible = true;
                    self.panel_view = super::PanelView::Output;
                }
                if !text.is_empty() {
                    self.log(&ch, text.trim_end());
                }
            }
            ("diagnostics", None) => {
                let Some(path) = p["path"].as_str().map(PathBuf::from) else { return };
                let list = p["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|d| rustide_lsp::Diagnostic {
                        range: Self::ext_range(&d["range"]),
                        severity: match d["severity"].as_u64() {
                            Some(0) => rustide_lsp::Severity::Error,
                            Some(1) => rustide_lsp::Severity::Warning,
                            Some(2) => rustide_lsp::Severity::Information,
                            _ => rustide_lsp::Severity::Hint,
                        },
                        message: d["message"].as_str().unwrap_or("").to_string(),
                        source: d["source"].as_str().unwrap_or("").to_string(),
                        code: d["code"].as_str().unwrap_or("").to_string(),
                        raw: d.clone(),
                    })
                    .collect();
                self.set_diagnostics(&path, &format!("ext:{}", p["owner"].as_str().unwrap_or("")), list);
            }
            ("treeView", None) => {
                let view = p["view"].as_str().unwrap_or("").to_string();
                let title =
                    runnable(self).iter().flat_map(|e| e.views.iter()).find(|(id, _)| *id == view).map(|(_, n)| n.clone()).unwrap_or_else(|| view.clone());
                let Some(h) = self.ext_host.as_mut() else { return };
                h.trees.retain(|t| t.id != view);
                if p["remove"] != true {
                    h.trees.push(TreeView { id: view, title, open: true, ..Default::default() });
                }
            }
            (m @ ("webviewCreate" | "webviewHtml" | "webviewPost" | "webviewTitle" | "webviewReveal" | "webviewDispose"), None) => {
                let m = m.to_string();
                let p = p.clone();
                self.on_webview_message(&m, &p);
            }
            ("treeChanged", None) => {
                let view = p["view"].as_str().unwrap_or("");
                if let Some(t) = self.ext_host.as_mut().and_then(|h| h.trees.iter_mut().find(|t| t.id == view)) {
                    // One row's children, or all of them.
                    match p["handle"].as_str() {
                        Some(row) => {
                            t.requested.remove(row);
                            t.children.remove(row);
                        }
                        None => {
                            t.children.clear();
                            t.requested.clear();
                        }
                    }
                }
            }
            ("treeInfo", None) => {
                let view = p["view"].as_str().unwrap_or("");
                if let Some(t) = self.ext_host.as_mut().and_then(|h| h.trees.iter_mut().find(|t| t.id == view)) {
                    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
                    if !s("title").is_empty() {
                        t.title = s("title");
                    }
                    t.message = s("message");
                    let badge = p["badge"].as_str().filter(|n| !n.is_empty() && *n != "0").map(|n| format!("({n})")).unwrap_or_default();
                    t.description = [s("description"), badge].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" ");
                }
            }
            ("progress", None) => {
                let Some(h) = self.ext_host.as_mut() else { return };
                let s = |k: &str| p[k].as_str().unwrap_or("");
                let (id, done) = (s("id").to_string(), p["done"] == true);
                let mut text = [s("title"), s("message")].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(": ");
                if let Some(n) = p["percent"].as_f64() {
                    text.push_str(&format!(" {n:.0}%"));
                }
                let new = Progress { id: id.clone(), text, cancellable: p["cancellable"] == true };
                match h.progress.iter().position(|x| x.id == id) {
                    Some(i) if done => {
                        h.progress.remove(i);
                    }
                    Some(i) => h.progress[i] = new,
                    None if !done => h.progress.push(new),
                    None => {}
                }
            }
            ("completionTriggers", None) => {
                let list = |k: &str| p[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>();
                let chars = list("characters").iter().filter_map(|c| c.chars().next()).collect();
                if let Some(h) = self.ext_host.as_mut() {
                    h.triggers.push((list("languages"), chars));
                }
            }
            ("provider", None) => {
                let kind = p["kind"].as_str().unwrap_or("").to_string();
                if let Some(h) = self.ext_host.as_mut() {
                    h.features.insert(kind);
                }
                self.docs.values_mut().for_each(|d| {
                    d.inlay_asked = u64::MAX;
                    d.semantic.asked = u64::MAX;
                    d.lenses.asked = u64::MAX;
                });
            }
            ("activated", None) => {
                let ext = p["id"].as_str().unwrap_or("?");
                match p["error"].as_str() {
                    Some(err) => {
                        self.log(crate::i18n::t("Extensões"), &crate::tf!("{ext} falhou ao ativar:\n{err}", "{ext} failed to activate:\n{err}"));
                        self.notify(
                            Severity::Error,
                            &crate::tf!(
                                "A extensão {ext} falhou ao ativar. Detalhes em Saída › Extensões.",
                                "Extension {ext} failed to activate. See Output › Extensions."
                            ),
                        );
                    }
                    None => self.log(crate::i18n::t("Extensões"), &crate::tf!("{ext} ativada", "{ext} activated")),
                }
            }
            ("log", None) => self.log(crate::i18n::t("Extensões"), p["text"].as_str().unwrap_or("")),
            (m, None) => {
                let p = p.clone();
                if !self.on_ext_ui_message(m, &p, None) {
                    self.log(
                        crate::i18n::t("Extensões"),
                        &crate::tf!("Mensagem não suportada do processo das extensões: {m}", "Unsupported message from the extension process: {m}"),
                    );
                }
            }
        }
    }
}

fn message_severity(p: &Value) -> Severity {
    match p["level"].as_str() {
        Some("error") => Severity::Error,
        Some("warning") => Severity::Warning,
        _ => Severity::Info,
    }
}

/// Puts text on the system clipboard for an extension (`env.clipboard.writeText`).
fn ctx_copy_text(text: &str) {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = c.set_text(text.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Starts the host with one extension and returns it, or None without Node.
    fn start(name: &str, code: &str) -> Option<(Process, PathBuf)> {
        let node = rustide_rpc::which("node")?;
        let dir = std::env::temp_dir().join(format!("rustide-exthost-{name}-{}", std::process::id()));
        let ext = dir.join("ext");
        std::fs::create_dir_all(&ext).unwrap();
        write_host(&dir).unwrap();
        std::fs::write(ext.join("main.js"), code).unwrap();
        let cmd = vec![node.to_string_lossy().into_owned(), dir.join("host.js").to_string_lossy().into_owned()];
        let p = Process::spawn(&cmd, None).unwrap();
        p.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "init", "params": {"workspaceFolders": [], "settings": {},
            "extensions": [{"id": "t.t", "path": ext, "main": ext.join("main.js"), "activationEvents": ["onStartupFinished"]}]}}))
            .unwrap();
        Some((p, dir))
    }

    /// Waits for the first message that `pick` accepts.
    fn wait(p: &Process, mut pick: impl FnMut(&Value) -> bool) -> Option<Value> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            match p.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Incoming::Message(m)) if pick(&m) => return Some(m),
                Ok(Incoming::Message(m)) => eprintln!("host: {m}"),
                Ok(Incoming::Stderr(s)) => eprintln!("host stderr: {s}"),
                Ok(Incoming::Exited) => {
                    eprintln!("host exited");
                    return None;
                }
                Err(_) => {}
            }
        }
        None
    }

    /// Documents, completion, hover and an edit an extension asks for, through the real host.
    #[test]
    fn host_documents_providers_and_edits() {
        let code = r#"
const vscode = require('vscode');
exports.activate = (c) => {
  vscode.languages.registerCompletionItemProvider('rust', { provideCompletionItems: (doc, pos) => [new vscode.CompletionItem('println_ext', vscode.CompletionItemKind.Function), { label: doc.lineAt(pos.line).text.trim() }] });
  vscode.languages.registerHoverProvider({ language: 'rust' }, { provideHover: (doc, pos) => new vscode.Hover(new vscode.MarkdownString('palavra: ' + doc.getText(doc.getWordRangeAtPosition(pos)))) });
  vscode.languages.registerDefinitionProvider('rust', { provideDefinition: (doc) => new vscode.Location(doc.uri, new vscode.Position(0, 3)) });
  vscode.languages.registerDocumentFormattingEditProvider('rust', { provideDocumentFormattingEdits: (doc, o) => [vscode.TextEdit.replace(doc.lineAt(1).range, ' '.repeat(o.tabSize) + 'let total = 2;')] });
  const diags = vscode.languages.createDiagnosticCollection('verif');
  vscode.workspace.onDidOpenTextDocument((doc) => diags.set(doc.uri, [new vscode.Diagnostic(new vscode.Range(1, 8, 1, 13), 'nome curto', vscode.DiagnosticSeverity.Warning)]));
  vscode.commands.registerCommand('t.edit', () => vscode.window.activeTextEditor.edit((b) => b.insert(new vscode.Position(0, 0), '// ' + vscode.window.activeTextEditor.document.lineCount + '\n')));
};
"#;
        let Some((mut p, dir)) = start("docs", code) else { return };
        let path = dir.join("a.rs");
        assert!(wait(&p, |m| m["method"] == "registerCommand").is_some(), "the extension never activated");
        p.send(&json!({"jsonrpc": "2.0", "method": "didOpen", "params": {"path": path, "languageId": "rust", "version": 1, "text": "fn main() {\n    let total = 1;\n}"}})).unwrap();
        let diag = wait(&p, |m| m["method"] == "diagnostics").expect("no diagnostics");
        assert_eq!(diag["params"]["owner"], "verif");
        assert_eq!(diag["params"]["items"][0]["message"], "nome curto");
        assert_eq!(diag["params"]["items"][0]["severity"], 1);
        assert_eq!(diag["params"]["items"][0]["range"]["start"], json!({"line": 1, "character": 8}));
        p.send(&json!({"jsonrpc": "2.0", "id": 5, "method": "provideDefinition", "params": {"path": path, "line": 1, "character": 8}})).unwrap();
        let def = wait(&p, |m| m["id"] == 5).expect("no definition");
        assert_eq!(def["result"][0]["range"]["start"], json!({"line": 0, "character": 3}));
        assert!(def["result"][0]["path"].as_str().unwrap().ends_with("a.rs"));
        p.send(&json!({"jsonrpc": "2.0", "id": 6, "method": "provideFormatting", "params": {"path": path, "line": 0, "character": 0, "tabSize": 2, "insertSpaces": true}})).unwrap();
        let fmt = wait(&p, |m| m["id"] == 6).expect("no formatting");
        assert_eq!(fmt["result"][0]["newText"], "  let total = 2;");
        p.send(&json!({"jsonrpc": "2.0", "method": "activeEditor", "params": {"path": path, "selection": {"anchor": {"line": 1, "character": 8}, "active": {"line": 1, "character": 8}}}})).unwrap();
        p.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "provideCompletion", "params": {"path": path, "line": 1, "character": 8}})).unwrap();
        let c = wait(&p, |m| m["id"] == 2).expect("no completion answer");
        let labels: Vec<&str> = c["result"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str()).collect();
        assert_eq!(labels, ["println_ext", "let total = 1;"]);
        assert_eq!(c["result"][0]["kind"], 3, "function kind in LSP numbering");
        p.send(&json!({"jsonrpc": "2.0", "id": 3, "method": "provideHover", "params": {"path": path, "line": 1, "character": 10}})).unwrap();
        assert_eq!(wait(&p, |m| m["id"] == 3).expect("no hover")["result"], "palavra: total");
        p.send(&json!({"jsonrpc": "2.0", "id": 4, "method": "executeCommand", "params": {"command": "t.edit", "args": []}})).unwrap();
        let e = wait(&p, |m| m["method"] == "applyEdit").expect("no edit request");
        assert_eq!(e["params"]["edits"][0]["newText"], "// 3\n");
        assert_eq!(e["params"]["edits"][0]["range"]["start"], json!({"line": 0, "character": 0}));
        p.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Code actions (with an edit and with a command) and rename from an extension.
    #[test]
    fn host_code_actions_and_rename() {
        let code = r#"
const vscode = require('vscode');
exports.activate = (c) => {
  vscode.languages.registerCodeActionsProvider('rust', { provideCodeActions: (doc, range, ctx) => {
    const fix = new vscode.CodeAction('Trocar por total_geral', vscode.CodeActionKind.QuickFix);
    fix.isPreferred = true;
    fix.edit = new vscode.WorkspaceEdit();
    fix.edit.replace(doc.uri, ctx.diagnostics[0].range, 'total_geral');
    return [fix, { title: 'Contar', command: 't.contar', arguments: [1] }];
  } });
  vscode.languages.registerRenameProvider('rust', { provideRenameEdits: (doc, pos, name) => {
    const e = new vscode.WorkspaceEdit();
    e.replace(doc.uri, doc.getWordRangeAtPosition(pos), name);
    return e;
  } });
  vscode.commands.registerCommand('t.pronto', () => 1);
};
"#;
        let Some((mut p, dir)) = start("actions", code) else { return };
        let path = dir.join("b.rs");
        assert!(wait(&p, |m| m["method"] == "registerCommand").is_some(), "the extension never activated");
        p.send(&json!({"jsonrpc": "2.0", "method": "didOpen", "params": {"path": path, "languageId": "rust", "version": 1, "text": "fn main() {\n    let total = 1;\n}"}})).unwrap();
        let r = json!({"start": {"line": 1, "character": 8}, "end": {"line": 1, "character": 13}});
        p.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "provideCodeActions", "params": {"path": path, "range": r, "diagnostics": [{"range": r, "message": "nome", "severity": 1}]}})).unwrap();
        let a = wait(&p, |m| m["id"] == 7).expect("no code actions")["result"].clone();
        assert_eq!(a[0]["title"], "Trocar por total_geral");
        assert_eq!((a[0]["kind"].as_str(), a[0]["preferred"].as_bool()), (Some("quickfix"), Some(true)));
        assert_eq!(a[0]["edits"][0]["newText"], "total_geral");
        assert_eq!(a[0]["edits"][0]["range"]["start"], json!({"line": 1, "character": 8}));
        assert_eq!(a[1]["command"], json!({"command": "t.contar", "arguments": a[1]["command"]["arguments"]}));
        assert!(a[1]["command"]["arguments"][0]["$ticket"].is_string(), "live arguments stay in the host");
        p.send(&json!({"jsonrpc": "2.0", "id": 8, "method": "prepareRename", "params": {"path": path, "line": 1, "character": 10}})).unwrap();
        let pr = wait(&p, |m| m["id"] == 8).expect("no prepareRename")["result"].clone();
        assert_eq!((pr["placeholder"].as_str(), pr["range"]["end"].clone()), (Some("total"), json!({"line": 1, "character": 13})));
        p.send(&json!({"jsonrpc": "2.0", "id": 9, "method": "provideRename", "params": {"path": path, "line": 1, "character": 10, "newName": "soma"}}))
            .unwrap();
        let rn = wait(&p, |m| m["id"] == 9).expect("no rename")["result"].clone();
        assert_eq!(rn[0]["newText"], "soma");
        assert!(rn[0]["path"].as_str().unwrap().ends_with("b.rs"));
        p.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs the real host in Node with a tiny extension: it activates, registers a command,
    /// and the command's result comes back. Skipped where Node is not installed.
    #[test]
    fn host_runs_an_extension_command() {
        let code = "const vscode = require('vscode');\nexports.activate = (c) => { c.subscriptions.push(vscode.commands.registerCommand('t.soma', (a, b) => a + b)); };\n";
        let Some((mut p, dir)) = start("cmd", code) else { return };
        let registered = wait(&p, |m| m["method"] == "registerCommand").is_some();
        if registered {
            p.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "executeCommand", "params": {"command": "t.soma", "args": [2, 3]}})).unwrap();
        }
        let answer = registered.then(|| wait(&p, |m| m["id"] == 2)).flatten().map(|m| m["result"].clone());
        p.kill();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(registered, "the extension never registered its command");
        assert_eq!(answer, Some(json!(5)));
    }

    /// A tree view through the real host: roots, children by handle, and a row's command.
    #[test]
    fn host_tree_view() {
        let code = r#"
const vscode = require('vscode');
exports.activate = () => {
  const data = { raiz: ['folha'], solta: [] };
  vscode.commands.registerCommand('t.abrir', (nome) => vscode.window.showInformationMessage('abriu ' + nome));
  vscode.window.createTreeView('t.arvore', { treeDataProvider: {
    getChildren: (e) => (e ? data[e] : ['raiz', 'solta']),
    getTreeItem: (e) => {
      const it = new vscode.TreeItem(e, data[e] && data[e].length ? vscode.TreeItemCollapsibleState.Collapsed : vscode.TreeItemCollapsibleState.None);
      it.description = 'desc ' + e;
      if (e === 'folha') it.command = { command: 't.abrir', title: 'Abrir', arguments: [e] };
      return it;
    },
  } });
};
"#;
        let Some((p, dir)) = start("tree", code) else { return };
        assert!(wait(&p, |m| m["method"] == "treeView" && m["params"]["view"] == "t.arvore").is_some(), "no tree view");
        p.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "treeChildren", "params": {"view": "t.arvore", "parent": null}})).unwrap();
        let roots = wait(&p, |m| m["id"] == 7).expect("roots");
        let roots = roots["result"].as_array().unwrap().clone();
        assert_eq!(roots.iter().map(|r| r["label"].as_str().unwrap()).collect::<Vec<_>>(), ["raiz", "solta"]);
        assert_eq!((roots[0]["collapsible"].clone(), roots[1]["collapsible"].clone()), (json!(true), json!(false)));
        assert_eq!(roots[0]["description"], "desc raiz");
        p.send(&json!({"jsonrpc": "2.0", "id": 8, "method": "treeChildren", "params": {"view": "t.arvore", "parent": roots[0]["handle"]}})).unwrap();
        let kids = wait(&p, |m| m["id"] == 8).expect("children");
        let leaf = kids["result"][0].clone();
        assert_eq!((leaf["label"].as_str(), leaf["command"].as_bool()), (Some("folha"), Some(true)));
        p.send(&json!({"jsonrpc": "2.0", "method": "treeClick", "params": {"handle": leaf["handle"]}})).unwrap();
        let msg = wait(&p, |m| m["method"] == "showMessage").expect("the command ran");
        assert_eq!(msg["params"]["text"], "abriu folha");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tree_rows_follow_expansion_and_ask_for_missing_children() {
        let node = |h: &str, c: bool| TreeNode {
            handle: h.into(),
            label: h.into(),
            description: String::new(),
            tooltip: String::new(),
            collapsible: c,
            command: false,
            context: String::new(),
            file: None,
        };
        let mut t = TreeView { id: "v".into(), open: true, ..Default::default() };
        let mut missing = Vec::new();
        assert!(t.rows(&mut missing).is_empty());
        assert_eq!(missing, [""]);
        t.children.insert(String::new(), vec![node("a", true), node("b", false)]);
        let mut missing = Vec::new();
        assert_eq!(t.rows(&mut missing).len(), 2);
        assert!(missing.is_empty(), "collapsed rows are not asked for");
        t.expanded.insert("a".into());
        let mut missing = Vec::new();
        t.rows(&mut missing);
        assert_eq!(missing, ["a"]);
        t.children.insert("a".into(), vec![node("a1", false)]);
        let rows: Vec<_> = t.rows(&mut Vec::new()).into_iter().map(|(d, n)| (d, n.handle)).collect();
        assert_eq!(rows, [(0, "a".to_string()), (1, "a1".to_string()), (0, "b".to_string())]);
    }

    /// A web view panel through the real host: create, html, page message in, reply out, close.
    #[test]
    fn host_webview_panel() {
        let code = r#"
const vscode = require('vscode');
exports.activate = () => {
  const p = vscode.window.createWebviewPanel('t.p', 'Painel', 1, { localResourceRoots: [vscode.Uri.file(__dirname)] });
  p.webview.html = '<p>' + p.webview.asWebviewUri(vscode.Uri.file('C:/x/a.css')).toString() + '</p>';
  p.webview.onDidReceiveMessage((m) => p.webview.postMessage({ eco: m.n + 1 }));
  p.onDidDispose(() => vscode.window.setStatusBarMessage('fechou'));
};
"#;
        let Some((p, dir)) = start("webview", code) else { return };
        let created = wait(&p, |m| m["method"] == "webviewCreate").expect("panel");
        let id = created["params"]["id"].clone();
        assert_eq!(created["params"]["title"], crate::i18n::t("Painel"));
        assert_eq!(created["params"]["roots"].as_array().map(|a| a.len()), Some(1));
        let html = wait(&p, |m| m["method"] == "webviewHtml").expect("html");
        // The file's path, percent-encoded after the base the editor serves local files from.
        let page = html["params"]["html"].as_str().unwrap();
        let url = page.trim_start_matches("<p>").trim_end_matches("</p>");
        let path = url.strip_prefix("http://rustide.localhost/").unwrap_or_else(|| panic!("{page}"));
        assert!(crate::workbench::webview::percent_decode(path).ends_with("a.css"), "{page}");
        p.send(&json!({"jsonrpc": "2.0", "method": "webviewMessage", "params": {"id": id, "msg": {"n": 41}}})).unwrap();
        let post = wait(&p, |m| m["method"] == "webviewPost").expect("reply");
        assert_eq!(post["params"]["msg"]["eco"], 42);
        p.send(&json!({"jsonrpc": "2.0", "method": "webviewClosed", "params": {"id": id}})).unwrap();
        assert!(wait(&p, |m| m["method"] == "statusBar" && m["params"]["text"] == "fechou").is_some(), "onDidDispose did not fire");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A side bar web view through the real host: the provider is asked to fill the view.
    #[test]
    fn host_webview_view_in_the_side_bar() {
        let code = r#"
const vscode = require('vscode');
exports.activate = () => {
  vscode.window.registerWebviewViewProvider('t.lado', {
    resolveWebviewView(v) {
      v.webview.html = '<p>lado</p>';
      v.webview.onDidReceiveMessage((m) => v.webview.postMessage({ eco: m }));
    },
  });
};
"#;
        let Some((p, dir)) = start("webviewview", code) else { return };
        let created = wait(&p, |m| m["method"] == "webviewCreate").expect("view");
        assert_eq!(created["params"]["view"], "t.lado");
        let id = created["params"]["id"].clone();
        let html = wait(&p, |m| m["method"] == "webviewHtml").expect("html");
        assert_eq!(html["params"]["html"], "<p>lado</p>");
        p.send(&json!({"jsonrpc": "2.0", "method": "webviewMessage", "params": {"id": id, "msg": 7}})).unwrap();
        let post = wait(&p, |m| m["method"] == "webviewPost").expect("reply");
        assert_eq!(post["params"]["msg"]["eco"], 7);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// References, document symbols, finding and watching files, and terminals, through the host.
    #[test]
    fn host_references_symbols_files_and_terminals() {
        let Some(node) = rustide_rpc::which("node") else { return };
        let dir = std::env::temp_dir().join(format!("rustide-exthost-mais-{}", std::process::id()));
        let ext = dir.join("ext");
        let ws = dir.join("ws");
        std::fs::create_dir_all(ext.clone()).unwrap();
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(ws.join("node_modules").join("x")).unwrap();
        std::fs::write(ws.join("src").join("a.rs"), "").unwrap();
        std::fs::write(ws.join("src").join("b.txt"), "").unwrap();
        std::fs::write(ws.join("node_modules").join("x").join("c.rs"), "").unwrap();
        let code = r#"
const vscode = require('vscode');
exports.activate = async () => {
  vscode.languages.registerReferenceProvider('rust', { provideReferences: (doc) => [new vscode.Location(doc.uri, new vscode.Range(2, 1, 2, 4))] });
  vscode.languages.registerDocumentSymbolProvider('rust', { provideDocumentSymbols: () => {
    const f = new vscode.DocumentSymbol('main', '', vscode.SymbolKind.Function, new vscode.Range(0, 0, 3, 1), new vscode.Range(0, 3, 0, 7));
    f.children.push(new vscode.DocumentSymbol('total', '', vscode.SymbolKind.Variable, new vscode.Range(1, 4, 1, 18), new vscode.Range(1, 8, 1, 13)));
    return [f];
  } });
  const found = await vscode.workspace.findFiles('**/*.rs');
  vscode.window.showInformationMessage('achados: ' + found.map((u) => vscode.workspace.asRelativePath(u)).join(','));
  const w = vscode.workspace.createFileSystemWatcher('**/*.md');
  w.onDidCreate((u) => vscode.window.showInformationMessage('criado: ' + require('path').basename(u.fsPath)));
  const t = vscode.window.createTerminal({ name: 'Tarefas' });
  t.sendText('echo oi');
  vscode.window.showInformationMessage('pronto');
};
"#;
        std::fs::write(ext.join("main.js"), code).unwrap();
        write_host(&dir).unwrap();
        let cmd = vec![node.to_string_lossy().into_owned(), dir.join("host.js").to_string_lossy().into_owned()];
        let p = Process::spawn(&cmd, None).unwrap();
        p.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "init", "params": {"workspaceFolders": [ws], "settings": {},
            "extensions": [{"id": "t.t", "path": ext, "main": ext.join("main.js"), "activationEvents": ["onStartupFinished"]}]}}))
            .unwrap();
        let found = wait(&p, |m| m["method"] == "showMessage" && m["params"]["text"].as_str().is_some_and(|t| t.starts_with("achados"))).expect("findFiles");
        assert_eq!(found["params"]["text"], "achados: src/a.rs", "node_modules is left out and only .rs matches");
        let term = wait(&p, |m| m["method"] == "terminalCreate").expect("terminal");
        assert_eq!(term["params"]["name"], "Tarefas");
        let send = wait(&p, |m| m["method"] == "terminalSend").expect("sendText");
        assert_eq!(send["params"]["text"], "echo oi\r");
        assert_eq!(send["params"]["id"], term["params"]["id"]);
        assert!(wait(&p, |m| m["params"]["text"] == "pronto").is_some());
        std::fs::write(ws.join("src").join("novo.md"), "# oi").unwrap();
        let created = wait(&p, |m| m["params"]["text"].as_str().is_some_and(|t| t.starts_with("criado"))).expect("watcher");
        assert_eq!(created["params"]["text"], "criado: novo.md");

        let path = ws.join("src").join("a.rs");
        p.send(&json!({"jsonrpc": "2.0", "method": "didOpen", "params": {"path": path, "languageId": "rust", "version": 1, "text": "fn main() {\n    let total = 1;\n}\n"}})).unwrap();
        p.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "provideReferences", "params": {"path": path, "line": 1, "character": 9}})).unwrap();
        let refs = wait(&p, |m| m["id"] == 7).expect("references");
        assert_eq!(refs["result"][0]["range"]["start"], json!({"line": 2, "character": 1}));
        p.send(&json!({"jsonrpc": "2.0", "id": 8, "method": "provideSymbols", "params": {"path": path}})).unwrap();
        let syms = wait(&p, |m| m["id"] == 8).expect("symbols");
        let flat: Vec<(String, u64, u64)> = syms["result"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (x["name"].as_str().unwrap().to_string(), x["kind"].as_u64().unwrap(), x["depth"].as_u64().unwrap()))
            .collect();
        assert_eq!(flat, [("main".to_string(), 12, 0), ("total".to_string(), 13, 1)], "LSP kinds (function 12, variable 13) and depth");
        let mut p = p;
        p.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
