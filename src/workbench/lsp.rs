//! Language server management: one client per language id, started on demand from the
//! `lsp.servers` setting, documents synced as they open, change, save and close.

use super::{Action, Severity, Workbench};
use rustide_lsp::{LspClient, LspEvent};
use rustide_text::Position;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Default)]
pub struct LspManager {
    pub clients: HashMap<String, LspClient>,
    pub failed: HashSet<String>,
    root: Option<PathBuf>,
    pub progress: String,
    pub ready: HashSet<String>,
}

/// typescriptreact uses the typescript server, etc.
pub fn server_key(lang: &str) -> &str {
    match lang {
        "typescriptreact" => "typescript",
        "javascriptreact" => "javascript",
        "jsonc" => "json",
        other => other,
    }
}

impl LspManager {
    pub fn set_root(&mut self, root: &Path) {
        if self.root.as_deref() != Some(root) {
            self.shutdown_all();
            self.clients.clear();
            self.failed.clear();
            self.root = Some(root.to_path_buf());
        }
    }

    pub fn shutdown_all(&mut self) {
        for c in self.clients.values_mut() {
            c.shutdown();
        }
    }

    pub fn close(&mut self, p: &Path, lang: &str) {
        if let Some(c) = self.clients.get_mut(server_key(lang)) {
            c.did_close(p);
        }
    }

    pub fn saved(&mut self, p: &Path, lang: &str) {
        if let Some(c) = self.clients.get_mut(server_key(lang)) {
            c.did_save(p);
        }
    }

    pub fn client(&mut self, lang: &str) -> Option<&mut LspClient> {
        self.clients.get_mut(server_key(lang)).filter(|c| c.alive)
    }

    pub fn status_for(&self, lang: &str) -> Option<String> {
        let k = server_key(lang);
        if let Some(c) = self.clients.get(k) {
            return Some(if !c.alive {
                crate::tf!("{} (parado)", "{} (stopped)", c.server_name)
            } else if self.ready.contains(k) {
                c.server_name.clone()
            } else {
                crate::tf!("{} (iniciando)", "{} (starting)", c.server_name)
            });
        }
        None
    }
}

impl Workbench {
    fn ensure_client(&mut self, lang: &str) -> bool {
        let key = server_key(lang).to_string();
        if self.lsp.clients.contains_key(&key) {
            return true;
        }
        if self.lsp.failed.contains(&key) || !self.settings.bool("lsp.enabled", true) {
            return false;
        }
        let Some(root) = self.lsp.root.clone() else { return false };
        let servers = self.settings.get("lsp.servers");
        let Some(cmd) = servers.get(&key).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>()) else {
            self.lsp.failed.insert(key);
            return false;
        };
        if cmd.is_empty() || !super::wsl::has_program(&root, &cmd[0]) {
            self.lsp.failed.insert(key.clone());
            self.log(
                crate::i18n::t("Servidores de linguagem"),
                &crate::tf!(
                    "Sem servidor de linguagem para '{key}': '{}' não está no PATH (indique em \"lsp.servers\").",
                    "No language server for '{key}': '{}' is not on PATH (set it in \"lsp.servers\").",
                    cmd.first().cloned().unwrap_or_default()
                ),
            );
            return false;
        }
        match LspClient::start(&key, &cmd, &root) {
            Ok(c) => {
                self.log(crate::i18n::t("Servidores de linguagem"), &crate::tf!("Iniciando {} para {key}", "Starting {} for {key}", cmd.join(" ")));
                self.lsp.clients.insert(key, c);
                true
            }
            Err(e) => {
                self.lsp.failed.insert(key.clone());
                self.notify(
                    Severity::Warning,
                    &crate::tf!("Não deu para iniciar o servidor de linguagem de {key}: {e}", "Couldn't start the {key} language server: {e}"),
                );
                false
            }
        }
    }

    /// Syncs open documents and turns server events into UI state; called every frame.
    pub fn lsp_tick(&mut self) {
        // Open and change notifications (debounced 150 ms after typing).
        let ids: Vec<u64> = self.docs.keys().copied().collect();
        for id in ids {
            let (path, lang, version, settled) = {
                let d = &self.docs[&id];
                let Some(p) = d.path.clone() else { continue };
                (p, d.language.clone(), d.version(), d.last_edit.map(|t| t.elapsed() > Duration::from_millis(150)).unwrap_or(true))
            };
            if lang == "plaintext" || self.lsp.root.is_none() || !path.starts_with(self.lsp.root.as_ref().unwrap()) {
                continue;
            }
            if !self.ensure_client(&lang) {
                continue;
            }
            let sent = self.docs[&id].lsp_version;
            let c = self.lsp.clients.get_mut(server_key(&lang)).unwrap();
            if !c.is_open(&path) {
                let text = self.docs[&id].ed.model.text();
                c.did_open(&path, &lang, &text);
                self.docs.get_mut(&id).unwrap().lsp_version = version;
            } else if sent != version && settled {
                let text = self.docs[&id].ed.model.text();
                c.did_change(&path, &text);
                self.docs.get_mut(&id).unwrap().lsp_version = version;
            }
        }
        if let Some(id) = self.active_doc_id() {
            self.lsp_live_requests(id);
            self.ext_live_requests(id);
        }
        let mut events = Vec::new();
        for c in self.lsp.clients.values_mut() {
            for e in c.poll() {
                events.push((c.language.clone(), e));
            }
        }
        for (lang, e) in events {
            self.on_lsp_event(&lang, e);
        }
    }

    /// Stores one source's diagnostics for a file (a language server, an extension) and shows
    /// all sources together in the editor and in Problems.
    pub fn set_diagnostics(&mut self, path: &Path, source: &str, list: Vec<rustide_lsp::Diagnostic>) {
        let key = std::fs::canonicalize(path).map(|p| rustide_git::strip_unc(&p)).unwrap_or_else(|_| path.to_path_buf());
        let by_source = self.diag_sources.entry(key.clone()).or_default();
        if list.is_empty() {
            by_source.remove(source);
        } else {
            by_source.insert(source.to_string(), list);
        }
        let mut all: Vec<rustide_lsp::Diagnostic> = by_source.values().flatten().cloned().collect();
        // What a task found and the server already says shows once.
        if by_source.len() > 1 && by_source.contains_key("task") {
            let first = |d: &rustide_lsp::Diagnostic| d.message.lines().next().unwrap_or("").trim().to_string();
            let known: Vec<(usize, String)> =
                by_source.iter().filter(|(k, _)| *k != "task").flat_map(|(_, l)| l).map(|d| (d.range.start.0, first(d))).filter(|k| !k.1.is_empty()).collect();
            all.retain(|d| d.source != "task" || !known.iter().any(|(l, m)| *l == d.range.start.0 && (first(d).starts_with(m) || m.starts_with(&first(d)))));
        }
        if by_source.is_empty() {
            self.diag_sources.remove(&key);
        }
        if let Some(id) = self.find_doc_by_path(&key) {
            self.docs.get_mut(&id).unwrap().diagnostics = all.clone();
        }
        if all.is_empty() {
            self.problems.remove(&key);
        } else {
            self.problems.insert(key, all);
        }
    }

    pub(super) fn on_lsp_event(&mut self, lang: &str, e: LspEvent) {
        // The server's view changed (ready, new diagnostics or hints): ask about the bulb again.
        if matches!(e, LspEvent::Ready { .. } | LspEvent::Diagnostics { .. } | LspEvent::InlayHints { .. } | LspEvent::Refresh) {
            self.bulb_asked = None;
        }
        match e {
            LspEvent::Ready { server } => {
                self.lsp.ready.insert(lang.to_string());
                self.log(crate::i18n::t("Servidores de linguagem"), &crate::tf!("{server} está pronto ({lang})", "{server} is ready ({lang})"));
            }
            LspEvent::Diagnostics { path, diagnostics } => self.set_diagnostics(&path, &format!("lsp:{lang}"), diagnostics),
            LspEvent::Hover { text, .. } => {
                if let Some(h) = &mut self.hover {
                    if !text.trim().is_empty() {
                        if h.text.is_empty() {
                            h.text = text;
                        } else {
                            h.text = format!("{}\n---\n{}", h.text, text);
                        }
                    }
                }
            }
            LspEvent::Completion { path, items } => {
                let Some(id) = self.find_doc_by_path(&path).or(self.active_doc_id()) else { return };
                // Items extensions already gave for this request join the server's, and snippets.
                let mut items = items;
                let lang = self.docs.get(&id).map(|d| d.language.clone()).unwrap_or_default();
                items.extend(self.snippet_items(&lang));
                if let Some((doc, ext)) = self.ext_host.as_ref().and_then(|h| h.completion.clone()) {
                    if doc == id {
                        items.extend(ext);
                    }
                }
                if items.is_empty() {
                    self.completion = None;
                    return;
                }
                let anchor = self.word_prefix_start(id);
                let screen = self.cursor_screen.unwrap_or_default();
                self.completion = Some(super::editor_view::Completion { doc: id, items, selected: 0, anchor, screen, tail: self.completion_tail(id) });
            }
            LspEvent::Definition(locs) | LspEvent::References(locs) => {
                if locs.len() == 1 {
                    let l = &locs[0];
                    let pos = self.lsp_to_pos(&l.path, l.range.start);
                    self.actions.push(Action::Open { path: l.path.clone(), pos: Some(pos), preview: false });
                } else if locs.is_empty() {
                    self.status(crate::i18n::t("Nada encontrado"));
                } else {
                    let items = locs
                        .iter()
                        .map(|l| {
                            let rel = self
                                .folder
                                .as_ref()
                                .and_then(|f| l.path.strip_prefix(f).ok())
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or(l.path.to_string_lossy().into_owned());
                            super::quick_input::PickItem {
                                label: format!("{}:{}", rel, l.range.start.0 + 1),
                                detail: String::new(),
                                action: Action::Open { path: l.path.clone(), pos: Some(Position::new(l.range.start.0, l.range.start.1)), preview: false },
                            }
                        })
                        .collect();
                    self.open_picker(&crate::tf!("{} lugares", "{} locations", locs.len()), items);
                }
            }
            LspEvent::Edits { path, edits } => {
                if let Some(id) = self.find_doc_by_path(&path) {
                    self.apply_lsp_edits(id, &edits);
                    self.formatted(id);
                }
            }
            LspEvent::Peek(locs) => self.open_peek(locs),
            LspEvent::WorkspaceSymbols { query, symbols } => self.on_project_symbols(query, symbols),
            LspEvent::SemanticTokens { path, tokens } => self.on_semantic(&path, tokens),
            LspEvent::ResolvedCompletion { label, detail, doc, extra } => self.on_resolved(label, detail, doc, extra),
            LspEvent::SourceActions(list) => match list.into_iter().next() {
                Some(a) => self.apply_code_action(a, false),
                None => self.status(crate::i18n::t("Nada para mudar aqui")),
            },
            LspEvent::Refresh => {
                for d in self.docs.values_mut() {
                    d.inlay_asked = u64::MAX;
                    d.semantic.asked = u64::MAX;
                    d.lenses.asked = u64::MAX;
                }
            }
            LspEvent::CodeLenses { path, lenses, more } => self.on_code_lenses(&path, lenses, more),
            LspEvent::WorkspaceEdit(files, renames) => {
                let n = self.apply_edit_with_renames(files, renames);
                self.status(&crate::tf!("{n} alterações aplicadas", "{n} changes applied"));
            }
            LspEvent::CodeActions { actions, silent: true, .. } => {
                // Only for the line the cursor is still on; source actions don't light the bulb.
                let Some(key) = self.bulb_asked else { return };
                let now = self.active_doc_id().and_then(|id| self.docs.get(&id).map(|d| (id, d.ed.primary().head.line, d.ed.model.version)));
                if now != Some(key) {
                    return;
                }
                let actions: Vec<_> = actions.into_iter().filter(|a| !a.kind.starts_with("source")).collect();
                self.lightbulb = (!actions.is_empty()).then_some(super::Lightbulb { doc: key.0, line: key.1, version: key.2, actions });
            }
            LspEvent::CodeActions { actions, .. } => self.show_code_actions(actions),
            LspEvent::PrepareRename { path, result } => self.on_prepare_rename(&path, result),
            LspEvent::RenameEdit(files, renames) => self.preview_rename(files, renames),
            LspEvent::ResolvedAction(a) => self.apply_code_action(a, true),
            LspEvent::SignatureHelp(s) => {
                let at = self.active_doc_id().and_then(|id| self.docs.get(&id).map(|d| (id, d.ed.primary().head.line)));
                self.signature = match (s, at) {
                    (Some(s), Some((id, line))) if !s.label.is_empty() => Some((id, line, s)),
                    _ => None,
                };
            }
            LspEvent::InlayHints { path, hints } => {
                let Some(id) = self.find_doc_by_path(&path) else { return };
                let d = self.docs.get_mut(&id).unwrap();
                let n = d.ed.model.line_count();
                let hints = hints
                    .into_iter()
                    .filter(|h| h.line < n)
                    .map(|h| {
                        let text = d.ed.model.line(h.line);
                        let col = rustide_rpc::utf16_to_char(&text, h.col16);
                        let mut label: String = h.label.trim().chars().take(40).collect();
                        if h.pad_left {
                            label.insert(0, ' ');
                        }
                        if h.pad_right {
                            label.push(' ');
                        }
                        (h.line, col, label)
                    })
                    .collect();
                d.set_hints(hints);
            }
            LspEvent::Highlights { path, ranges } => {
                let Some(id) = self.find_doc_by_path(&path) else { return };
                let conv: Vec<(Position, Position)> = ranges.iter().map(|r| (self.lsp_to_pos(&path, r.start), self.lsp_to_pos(&path, r.end))).collect();
                self.docs.get_mut(&id).unwrap().highlights.2 = conv;
            }
            LspEvent::Symbols { path, symbols } => {
                self.symbols_doc = self.find_doc_by_path(&path);
                self.symbols = symbols;
                if self.symbols_picker_pending {
                    self.symbols_picker_pending = false;
                    let items = self
                        .symbols
                        .iter()
                        .map(|s| super::quick_input::PickItem {
                            label: format!("{}{}", "  ".repeat(s.depth), s.name),
                            detail: symbol_kind(s.kind).into(),
                            action: Action::Open { path: path.clone(), pos: Some(Position::new(s.range.start.0, s.range.start.1)), preview: false },
                        })
                        .collect();
                    self.open_picker(crate::i18n::t("Ir para o símbolo"), items);
                }
            }
            LspEvent::Log(l) => self.log(crate::i18n::t("Servidores de linguagem"), &l),
            LspEvent::Progress(p) => {
                // Servers answer hints with nothing while indexing: ask again when work ends.
                if p.is_empty() {
                    for d in self.docs.values_mut() {
                        d.inlay_asked = u64::MAX;
                        d.semantic.asked = u64::MAX;
                        d.highlights.0 = u64::MAX;
                    }
                }
                self.lsp.progress = p;
            }
            LspEvent::Exited(name) => {
                self.log(crate::i18n::t("Servidores de linguagem"), &crate::tf!("{name} parou", "{name} stopped"));
                let was_ready = self.lsp.ready.remove(lang);
                let hint = if name.contains("rust-analyzer") && !was_ready {
                    crate::i18n::t(" Se ele não estiver instalado, rode: rustup component add rust-analyzer")
                } else {
                    ""
                };
                self.notify(
                    Severity::Warning,
                    &crate::tf!(
                        "O servidor de linguagem {name} parou. Detalhes em Saída › Servidores de linguagem.{hint}",
                        "The {name} language server stopped. See Output › Language servers.{hint}"
                    ),
                );
            }
        }
    }

    /// Inlay hints after typing settles, and highlights of the symbol under the cursor.
    fn lsp_live_requests(&mut self, id: u64) {
        let hints_on = self.settings.string("editor.inlayHints.enabled") != "off";
        let Some(d) = self.docs.get(&id) else { return };
        let Some(path) = d.path.clone() else { return };
        let lang = d.language.clone();
        let (ver, s) = (d.version(), d.ed.primary());
        if d.lsp_version != ver || !self.lsp.ready.contains(server_key(&lang)) {
            return;
        }
        let settled = d.last_edit.map(|t| t.elapsed() > Duration::from_millis(400)).unwrap_or(true);
        if settled {
            self.want_semantic(id);
        }
        let Some(d) = self.docs.get(&id) else { return };
        let want_hints = hints_on && settled && d.inlay_asked != ver;
        let want_hl = s.is_empty() && (d.highlights.0 != ver || d.highlights.1 != s.head);
        let last = d.ed.model.line_count().saturating_sub(1);
        let last_len16 = d.ed.model.line(last).encode_utf16().count();
        let col16 = rustide_rpc::char_to_utf16(&d.ed.model.line(s.head.line), s.head.col);
        let Some(c) = self.lsp.client(&lang) else { return };
        if want_hints && c.supports("inlayHintProvider") {
            c.inlay_hints(&path, 0, last, last_len16);
        }
        if want_hl && c.supports("documentHighlightProvider") {
            c.document_highlight(&path, s.head.line, col16);
        }
        let d = self.docs.get_mut(&id).unwrap();
        if !hints_on {
            d.set_hints(Vec::new());
        }
        if want_hints {
            d.inlay_asked = ver;
        }
        if want_hl {
            d.highlights = (ver, s.head, Vec::new());
        }
    }

    /// Applies edits across files, opening the ones not open yet. Returns the number of edits.
    pub fn apply_workspace_edit(&mut self, files: Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)>) -> usize {
        let mut n = 0;
        for (p, edits) in files {
            if self.find_doc_by_path(&p).is_none() {
                self.open_path(&p, None, false);
            }
            if let Some(id) = self.find_doc_by_path(&p) {
                n += edits.len();
                self.apply_lsp_edits(id, &edits);
            }
        }
        n
    }

    /// F2: asks the server whether the symbol can be renamed (and what to suggest), then asks
    /// for the new name. Without that check, it suggests the word under the cursor.
    pub fn start_rename(&mut self) {
        let Some(id) = self.active_doc_id() else { return };
        self.flush_doc_to_lsp(id);
        let Some(d) = self.docs.get(&id) else { return };
        let at = d.ed.primary().head;
        self.rename_at = Some((id, at));
        let lang = d.language.clone();
        let Some((p, _, l, c)) = self.lsp_pos(id) else { return };
        match self.lsp.client(&lang) {
            Some(cl) if cl.supports_prepare_rename() => cl.prepare_rename(&p, l, c),
            Some(cl) if cl.supports("renameProvider") => self.ask_new_name(None),
            _ => {
                if !self.ext_provide("prepareRename", id, &lang, 0, false) {
                    self.status(&crate::tf!("Nenhum servidor de linguagem rodando para {lang}", "No language server running for {lang}"));
                }
            }
        }
    }

    pub fn on_prepare_rename(&mut self, _path: &Path, result: Option<(rustide_lsp::Range, Option<String>)>) {
        let Some((range, placeholder)) = result else {
            self.status(crate::i18n::t("Isto não pode ser renomeado"));
            self.rename_at = None;
            return;
        };
        let text = placeholder.or_else(|| {
            let (id, _) = self.rename_at?;
            let d = self.docs.get(&id)?;
            if range.start.0 == usize::MAX || range.start.0 != range.end.0 {
                return None;
            }
            let line = d.ed.model.line(range.start.0);
            let a = rustide_rpc::utf16_to_char(&line, range.start.1);
            let b = rustide_rpc::utf16_to_char(&line, range.end.1);
            Some(line.chars().skip(a).take(b.saturating_sub(a)).collect())
        });
        self.ask_new_name(text);
    }

    fn ask_new_name(&mut self, suggested: Option<String>) {
        let word = self.active_doc().and_then(|d| d.ed.word_at_cursor()).map(|w| w.2);
        let Some(name) = suggested.filter(|s| !s.is_empty()).or(word) else {
            self.status(crate::i18n::t("Coloque o cursor sobre um nome para renomear"));
            return;
        };
        self.dialog = Some(super::Dialog::Input {
            title: crate::tf!("Renomear '{name}' para", "Rename '{name}' to"),
            value: name,
            action: "lspRename".into(),
            target: PathBuf::new(),
        });
    }

    /// Sends the rename for the position where it was asked.
    pub fn do_rename(&mut self, new_name: &str) {
        let Some((id, at)) = self.rename_at.take() else { return };
        let Some(d) = self.docs.get(&id) else { return };
        let (Some(p), lang) = (d.path.clone(), d.language.clone()) else { return };
        let c16 = rustide_rpc::char_to_utf16(&d.ed.model.line(at.line), at.col);
        match self.lsp.client(&lang) {
            Some(cl) => cl.rename(&p, at.line, c16, new_name),
            None => {
                self.rename_at = Some((id, at));
                self.ext_rename(id, &lang, new_name);
            }
        }
    }

    /// Text edits, then file renames. Edits that name a file by its new path go to the old one,
    /// since the file still has its old name when they are applied.
    pub fn apply_edit_with_renames(&mut self, files: Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)>, renames: Vec<(PathBuf, PathBuf)>) -> usize {
        let n = self.apply_workspace_edit(to_old_paths(files, &renames));
        n + self.apply_file_renames(&renames)
    }

    /// Renames files on disk and keeps open documents pointing at them. Returns how many moved.
    pub fn apply_file_renames(&mut self, renames: &[(PathBuf, PathBuf)]) -> usize {
        let mut n = 0;
        for (a, b) in renames {
            if b.exists() {
                self.notify(
                    super::Severity::Error,
                    &crate::tf!("Não renomeei {}: {} já existe", "Didn't rename {}: {} already exists", a.display(), b.display()),
                );
                continue;
            }
            if let Some(dir) = b.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _moving = rustide_rpc::ssh::moving();
            if let Err(e) = std::fs::rename(a, b) {
                self.notify(super::Severity::Error, &crate::tf!("Não renomeei {}: {e}", "Didn't rename {}: {e}", a.display()));
                continue;
            }
            n += 1;
            rustide_rpc::ssh::renamed(a, b);
            drop(_moving);
            if let Some(id) = self.find_doc_by_path(a) {
                let lang = self.language_for(b);
                let d = self.docs.get_mut(&id).unwrap();
                d.path = Some(b.clone());
                d.set_language(&lang);
            }
        }
        if n > 0 {
            if let Some(t) = &mut self.tree {
                t.refresh();
            }
            self.scm.request_refresh();
        }
        n
    }

    /// Shows what a rename would change, line by line and file by file. Clicking a line marks
    /// or unmarks it; the first row applies what is marked; Esc drops it all.
    pub fn preview_rename(&mut self, files: Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)>, renames: Vec<(PathBuf, PathBuf)>) {
        let files: Vec<_> = files.into_iter().filter(|(_, e)| !e.is_empty()).collect();
        let total: usize = files.iter().map(|(_, e)| e.len()).sum::<usize>() + renames.len();
        if total == 0 {
            self.status(crate::i18n::t("O renomear não mudou nada"));
            return;
        }
        if !self.settings.bool("editor.rename.preview", true) {
            let n = self.apply_edit_with_renames(files, renames);
            self.status(&crate::tf!("{n} alterações aplicadas", "{n} changes applied"));
            return;
        }
        self.pending_rename = files;
        self.pending_file_renames = renames;
        self.rename_skip.clear();
        self.show_rename_preview(0);
    }

    pub fn show_rename_preview(&mut self, selected: usize) {
        let root = self.folder.clone();
        let rel = |p: &Path| root.as_ref().and_then(|r| p.strip_prefix(r).ok()).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let mark = |on: bool| if on { "☑" } else { "☐" };
        let (files, renames) = picked_rename(&self.pending_rename, &self.pending_file_renames, &self.rename_skip);
        let chosen: usize = files.iter().map(|(_, e)| e.len()).sum::<usize>() + renames.len();
        let mut items = vec![super::quick_input::PickItem {
            label: crate::tf!("Aplicar {chosen} alterações", "Apply {chosen} changes"),
            detail: crate::i18n::t("Enter aplica · clique numa linha para marcar ou desmarcar · Esc cancela").into(),
            action: Action::Run("_rename.apply".into(), None),
        }];
        for (fi, (path, edits)) in self.pending_rename.iter().enumerate() {
            let lines = self.file_lines(path);
            for (line, before, after) in rename_preview_lines(&lines, edits) {
                let on = !self.rename_skip.contains(&(fi as i64, line));
                let idx = items.len();
                items.push(super::quick_input::PickItem {
                    label: format!("{} {}:{}   {}", mark(on), rel(path), line + 1, elide(after.trim(), 60)),
                    detail: format!("antes: {}", elide(before.trim(), 48)),
                    action: Action::Run("_rename.toggle".into(), Some(json!([fi, line, idx]))),
                });
            }
        }
        for (i, (a, b)) in self.pending_file_renames.iter().enumerate() {
            let on = !self.rename_skip.contains(&(-1, i));
            let idx = items.len();
            items.push(super::quick_input::PickItem {
                label: crate::tf!("{} Renomear arquivo {} → {}", "{} Rename file {} → {}", mark(on), rel(a), rel(b)),
                detail: String::new(),
                action: Action::Run("_rename.toggle".into(), Some(json!([-1, i, idx]))),
            });
        }
        self.open_picker(crate::i18n::t("Prévia do renomear"), items);
        if let Some(q) = &mut self.quick {
            q.selected = selected;
        }
    }
    /// Text lines of a file, from the open document when there is one.
    fn file_lines(&self, path: &Path) -> Vec<String> {
        match self.find_doc_by_path(path) {
            Some(id) => {
                let m = &self.docs[&id].ed.model;
                (0..m.line_count()).map(|l| m.line(l)).collect()
            }
            None => std::fs::read_to_string(path).map(|t| t.lines().map(String::from).collect()).unwrap_or_default(),
        }
    }

    /// Lists actions in the picker, preferred first.
    pub fn show_code_actions(&mut self, mut actions: Vec<rustide_lsp::CodeAction>) {
        if actions.is_empty() {
            self.status(crate::i18n::t("Nenhuma ação de código aqui"));
            return;
        }
        actions.sort_by_key(|a| !a.preferred);
        let items = actions
            .iter()
            .enumerate()
            .map(|(i, a)| super::quick_input::PickItem {
                label: if a.preferred { format!("★ {}", a.title) } else { a.title.clone() },
                detail: action_kind_label(&a.kind).into(),
                action: Action::Run("editor.action.applyCodeAction".into(), Some(json!(i))),
            })
            .collect();
        self.code_actions = actions;
        self.open_picker(crate::i18n::t("Ações de código"), items);
    }

    /// Asks the server, in the background, whether there are actions on the cursor line once the
    /// cursor has rested there for a moment; the answer lights the bulb in the gutter.
    pub fn lightbulb_tick(&mut self) {
        let Some(id) = self.active_doc_id() else {
            self.lightbulb = None;
            return;
        };
        let Some(d) = self.docs.get(&id) else { return };
        let key = (id, d.ed.primary().head.line, d.ed.model.version);
        if self.lightbulb.as_ref().is_some_and(|b| (b.doc, b.line, b.version) != key) {
            self.lightbulb = None;
        }
        if self.bulb_asked == Some(key) || !self.settings.bool("editor.lightbulb.enabled", true) {
            return;
        }
        match self.bulb_since {
            Some((k, t)) if k == key => {
                if t.elapsed() < std::time::Duration::from_millis(400) {
                    return;
                }
            }
            _ => {
                self.bulb_since = Some((key, std::time::Instant::now()));
                return;
            }
        }
        let lang = d.language.clone();
        let supported = match self.lsp.client(&lang) {
            Some(c) => c.supports("codeActionProvider"),
            None => self.ext_host.as_ref().is_some_and(|h| h.alive),
        };
        if !supported {
            return;
        }
        self.bulb_asked = Some(key);
        self.code_actions_at(id, true);
    }

    /// Asks for quick fixes and refactorings at the selection (Ctrl+.).
    pub fn request_code_actions(&mut self) {
        if let Some(id) = self.active_doc_id() {
            self.code_actions_at(id, false);
        }
    }

    fn code_actions_at(&mut self, id: u64, silent: bool) {
        self.flush_doc_to_lsp(id);
        let Some(d) = self.docs.get(&id) else { return };
        let Some(p) = d.path.clone() else { return };
        let s = d.ed.primary();
        let (a, b) = (s.start(), s.end());
        let c16 = |pos: Position| rustide_rpc::char_to_utf16(&d.ed.model.line(pos.line), pos.col);
        let (start, end) = ((a.line, c16(a)), (b.line, c16(b)));
        let diags: Vec<Value> = d.diagnostics.iter().filter(|x| x.range.start.0 <= b.line && x.range.end.0 >= a.line).map(|x| x.raw.clone()).collect();
        let lang = d.language.clone();
        if let Some(c) = self.lsp.client(&lang) {
            c.code_actions(&p, start, end, Value::Array(diags), silent);
        } else if !self.ext_code_actions(id, start, end, silent) && !silent {
            self.status(&crate::tf!("Nenhum servidor de linguagem rodando para {lang}", "No language server running for {lang}"));
        }
    }

    /// Applies a picked action: its edit, then its command; resolves it first if it came bare.
    pub fn apply_code_action(&mut self, a: rustide_lsp::CodeAction, resolved: bool) {
        let Some(lang) = self.active_doc().map(|d| d.language.clone()) else { return };
        if a.edit.is_empty() && a.renames.is_empty() && a.command.is_none() {
            if !resolved && !a.raw.is_null() {
                if let Some(c) = self.lsp.client(&lang) {
                    c.resolve_code_action(&a.raw);
                }
            }
            return;
        }
        if !a.edit.is_empty() || !a.renames.is_empty() {
            self.apply_edit_with_renames(a.edit.clone(), a.renames.clone());
        }
        if let Some(cmd) = &a.command {
            if cmd["ext"] == true {
                if let (Some(h), Some(name)) = (self.ext_host.as_mut(), cmd["command"].as_str()) {
                    h.execute(name, Some(cmd["arguments"].clone()));
                }
            } else if let Some(c) = self.lsp.client(&lang) {
                c.execute_command(cmd);
            }
        }
    }

    /// Signature help after typing `(` or `,`.
    pub fn request_signature(&mut self, id: u64) {
        self.flush_doc_to_lsp(id);
        if let Some((p, lang, l, c)) = self.lsp_pos(id) {
            if let Some(cl) = self.lsp.client(&lang) {
                if cl.supports("signatureHelpProvider") {
                    cl.signature_help(&p, l, c);
                }
                return;
            }
        }
        self.ext_at_cursor(id, "provideSignature", "signature");
    }

    fn lsp_to_pos(&self, path: &Path, (line, c16): (usize, usize)) -> Position {
        let text = match self.find_doc_by_path(path) {
            Some(id) => self.docs[&id].ed.model.line(line),
            None => std::fs::read_to_string(path).ok().and_then(|t| t.lines().nth(line).map(String::from)).unwrap_or_default(),
        };
        Position::new(line, rustide_rpc::utf16_to_char(&text, c16))
    }

    pub fn apply_lsp_edits(&mut self, id: u64, edits: &[rustide_lsp::TextEdit]) {
        let Some(d) = self.docs.get_mut(&id) else { return };
        let conv = |d: &super::document::Document, (l, c16): (usize, usize)| {
            let line = d.ed.model.line(l);
            d.ed.model.offset_of(Position::new(l, rustide_rpc::utf16_to_char(&line, c16)))
        };
        let ranges: Vec<(usize, usize, String)> =
            edits.iter().map(|e| (conv(d, e.range.start), conv(d, e.range.end), e.new_text.replace("\r\n", "\n"))).collect();
        if !ranges.is_empty() {
            d.ed.replace_ranges(ranges);
            d.changed_from(0);
        }
    }

    fn lsp_pos(&self, id: u64) -> Option<(PathBuf, String, usize, usize)> {
        let d = self.docs.get(&id)?;
        let p = d.path.clone()?;
        let h = d.ed.primary().head;
        let line = d.ed.model.line(h.line);
        Some((p, d.language.clone(), h.line, rustide_rpc::char_to_utf16(&line, h.col)))
    }

    pub fn flush_doc_to_lsp(&mut self, id: u64) {
        let Some(d) = self.docs.get(&id) else { return };
        let (Some(p), lang, v) = (d.path.clone(), d.language.clone(), d.version()) else { return };
        if d.lsp_version == v {
            return;
        }
        let text = d.ed.model.text();
        if let Some(c) = self.lsp.client(&lang) {
            if c.is_open(&p) {
                c.did_change(&p, &text);
                self.docs.get_mut(&id).unwrap().lsp_version = v;
            }
        }
    }

    pub fn request_hover(&mut self, id: u64, pos: Position) {
        self.ext_request_hover(id, pos);
        self.flush_doc_to_lsp(id);
        let Some(d) = self.docs.get(&id) else { return };
        let (Some(p), lang) = (d.path.clone(), d.language.clone()) else { return };
        let line = d.ed.model.line(pos.line);
        let c16 = rustide_rpc::char_to_utf16(&line, pos.col);
        if let Some(c) = self.lsp.client(&lang) {
            c.hover(&p, pos.line, c16);
        }
    }

    pub fn request_completion(&mut self, id: u64) {
        self.ext_request_completion(id);
        self.flush_doc_to_lsp(id);
        if let Some((p, lang, l, c)) = self.lsp_pos(id) {
            if let Some(cl) = self.lsp.client(&lang) {
                cl.completion(&p, l, c);
                return;
            }
        }
        // Without a server: words of the document (VS Code's wordBasedSuggestions).
        let lang = self.docs.get(&id).map(|d| d.language.clone()).unwrap_or_default();
        let snippets = self.snippet_items(&lang);
        let Some(d) = self.docs.get(&id) else { return };
        let anchor = self.word_prefix_start(id);
        let mut words: Vec<String> = d.ed.model.text().split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| w.len() > 2).map(String::from).collect();
        words.sort();
        words.dedup();
        let prefix: String = d.ed.model.line(anchor.line).chars().skip(anchor.col).take(d.ed.primary().head.col - anchor.col).collect();
        let mut items: Vec<rustide_lsp::CompletionItem> = words
            .into_iter()
            .filter(|w| *w != prefix)
            .map(|w| rustide_lsp::CompletionItem {
                label: w.clone(),
                kind: 1,
                detail: String::new(),
                insert_text: w.clone(),
                range: None,
                sort_text: w.clone(),
                filter_text: w,
                ..Default::default()
            })
            .collect();
        items.extend(snippets);
        if prefix.is_empty() || items.is_empty() {
            self.completion = None;
            return;
        }
        let screen = self.cursor_screen.unwrap_or_default();
        self.completion = Some(super::editor_view::Completion { doc: id, items, selected: 0, anchor, screen, tail: self.completion_tail(id) });
    }

    pub fn lsp_request(&mut self, what: &str, extra: Option<String>) {
        let Some(id) = self.active_doc_id() else { return };
        self.flush_doc_to_lsp(id);
        let Some(d) = self.docs.get(&id) else { return };
        let (lang, tab, spaces) = (d.language.clone(), d.ed.options.tab_size, d.ed.options.insert_spaces);
        let at = self.lsp_pos(id);
        let (Some((p, _, l, c)), Some(cl)) = (at, self.lsp.client(&lang)) else {
            // Without a server, extensions may still go to a definition or format the file.
            if matches!(what, "definition" | "typeDefinition" | "implementation" | "format" | "references" | "symbols")
                && self.ext_provide(what, id, &lang, tab, spaces)
            {
                return;
            }
            self.status(&crate::tf!("Nenhum servidor de linguagem rodando para {lang}", "No language server running for {lang}"));
            return;
        };
        match what {
            "definition" => cl.definition(&p, l, c),
            "typeDefinition" | "implementation" => cl.goto(what, &p, l, c),
            "references" => cl.references(&p, l, c),
            "format" => cl.formatting(&p, tab, spaces),
            "rename" => cl.rename(&p, l, c, &extra.unwrap_or_default()),
            "symbols" => cl.document_symbols(&p),
            _ => {}
        }
    }
}

/// For each line a set of edits touches: (line, text before, text after). Edits that span
/// lines show the first line with the new text in place of the rest.
pub fn rename_preview_lines(lines: &[String], edits: &[rustide_lsp::TextEdit]) -> Vec<(usize, String, String)> {
    let mut by_line: std::collections::BTreeMap<usize, Vec<&rustide_lsp::TextEdit>> = Default::default();
    for e in edits {
        by_line.entry(e.range.start.0).or_default().push(e);
    }
    by_line
        .into_iter()
        .filter_map(|(l, mut es)| {
            let before = lines.get(l)?.clone();
            es.sort_by_key(|e| std::cmp::Reverse(e.range.start.1));
            let mut after = before.clone();
            for e in es {
                let a = char_byte(&after, rustide_rpc::utf16_to_char(&after, e.range.start.1));
                let b = if e.range.end.0 == l { char_byte(&after, rustide_rpc::utf16_to_char(&after, e.range.end.1)) } else { after.len() };
                after.replace_range(a..b.max(a), &e.new_text);
            }
            Some((l, before, after))
        })
        .collect()
}

/// Cuts `s` to at most `n` characters, ending with `…` when it was longer.
fn elide(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn char_byte(s: &str, c: usize) -> usize {
    s.char_indices().nth(c).map(|(i, _)| i).unwrap_or(s.len())
}

fn action_kind_label(kind: &str) -> &'static str {
    if kind.starts_with("quickfix") {
        crate::i18n::t("Correção rápida")
    } else if kind.starts_with("refactor") {
        crate::i18n::t("Refatorar")
    } else if kind.starts_with("source") {
        crate::i18n::t("Código-fonte")
    } else {
        ""
    }
}

pub fn symbol_kind(k: u64) -> &'static str {
    match k {
        2 => "module",
        5 => "class",
        6 => "method",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "function",
        13 => "variable",
        14 => "constant",
        23 => "struct",
        _ => "symbol",
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn elide_keeps_short_text_and_cuts_long_text() {
        assert_eq!(elide("abc", 3), "abc");
        assert_eq!(elide("ação longa", 4), "açã…");
    }

    #[test]
    fn preview_applies_every_edit_on_a_line() {
        let lines = vec!["let n = 1;".to_string(), "x(n, n + é_n);".to_string()];
        let e = |l, a, b| rustide_lsp::TextEdit { range: rustide_lsp::Range { start: (l, a), end: (l, b) }, new_text: "conta".into() };
        let out = rename_preview_lines(&lines, &[e(0, 4, 5), e(1, 2, 3), e(1, 5, 6)]);
        assert_eq!(out, vec![(0, "let n = 1;".into(), "let conta = 1;".into()), (1, "x(n, n + é_n);".into(), "x(conta, conta + é_n);".into())]);
    }
}

/// Maps edits that name a file by the path it is being renamed to back to its current path.
pub fn to_old_paths(files: Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)>, renames: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)> {
    files.into_iter().map(|(p, e)| (renames.iter().find(|(_, to)| *to == p).map(|(from, _)| from.clone()).unwrap_or(p), e)).collect()
}

/// Text edits per file, as a workspace edit carries them.
pub type FileEdits = Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)>;

/// What the rename preview will apply: edits on unmarked lines (`(file, line)`) and unmarked file
/// renames (`(-1, index)`) are left out.
pub fn picked_rename(
    files: &[(PathBuf, Vec<rustide_lsp::TextEdit>)],
    renames: &[(PathBuf, PathBuf)],
    skip: &std::collections::BTreeSet<(i64, usize)>,
) -> (FileEdits, Vec<(PathBuf, PathBuf)>) {
    let files = files
        .iter()
        .enumerate()
        .map(|(fi, (p, e))| (p.clone(), e.iter().filter(|x| !skip.contains(&(fi as i64, x.range.start.0))).cloned().collect::<Vec<_>>()))
        .filter(|(_, e)| !e.is_empty())
        .collect();
    let renames = renames.iter().enumerate().filter(|(i, _)| !skip.contains(&(-1, *i))).map(|(_, r)| r.clone()).collect();
    (files, renames)
}

#[cfg(test)]
mod rename_pick_tests {
    use super::*;
    use rustide_lsp::{Range, TextEdit};

    fn edit(line: usize) -> TextEdit {
        TextEdit { range: Range { start: (line, 0), end: (line, 1) }, new_text: "x".into() }
    }

    #[test]
    fn unmarked_lines_and_files_are_left_out() {
        let files = vec![(PathBuf::from("a.rs"), vec![edit(1), edit(4)]), (PathBuf::from("b.rs"), vec![edit(2)])];
        let renames = vec![(PathBuf::from("m.rs"), PathBuf::from("n.rs"))];
        let skip = [(0, 4), (1, 2), (-1, 0)].into_iter().collect();
        let (f, r) = picked_rename(&files, &renames, &skip);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].1.len(), 1);
        assert_eq!(f[0].1[0].range.start.0, 1);
        assert!(r.is_empty());
        let (f, r) = picked_rename(&files, &renames, &Default::default());
        assert_eq!((f.len(), r.len()), (2, 1));
    }

    #[test]
    fn edits_on_the_new_name_go_to_the_old_file() {
        let renames = vec![(PathBuf::from("velho.rs"), PathBuf::from("novo.rs"))];
        let out = to_old_paths(vec![(PathBuf::from("novo.rs"), vec![edit(0)]), (PathBuf::from("outro.rs"), vec![])], &renames);
        assert_eq!(out[0].0, PathBuf::from("velho.rs"));
        assert_eq!(out[1].0, PathBuf::from("outro.rs"));
    }
}
