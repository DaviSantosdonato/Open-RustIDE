//! What VS Code does beyond the basics in the editor and with a language server: symbols of the
//! whole project, semantic colors, imports that come with a suggestion, peek, formatting before
//! saving, comparing files.

use super::a11y::Named;
use super::document::Document;
use super::icons::Icon;
use super::outline::Kind;
use super::{style, Action, Tab, Workbench};
use eframe::egui::{self, pos2, vec2, FontId, Key, Rect, Sense, Stroke};
use rustide_lsp::CompletionItem;
use rustide_syntax::TokenCache;
use rustide_text::{Case, Position};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// How long a save waits for the formatter before going ahead without it.
const FORMAT_WAIT: Duration = Duration::from_millis(2500);

/// A symbol of the project: name, where it lives, kind, file and position.
#[derive(Clone)]
pub struct ProjectSymbol {
    pub name: String,
    pub kind: Kind,
    pub path: PathBuf,
    pub pos: Position,
}

/// The definition of a symbol, shown under the cursor.
pub struct Peek {
    pub path: PathBuf,
    pub pos: Position,
    lines: Vec<String>,
    tokens: TokenCache,
    at: egui::Pos2,
    fresh: bool,
}

#[derive(Default)]
pub struct More {
    /// Documents to save once their formatting arrives.
    saves: Vec<(u64, Instant)>,
    asked: Option<String>,
    /// The question `from_server` answers.
    answered: Option<String>,
    from_server: Vec<ProjectSymbol>,
    scanned: Option<Vec<ProjectSymbol>>,
    scan_rx: Option<Receiver<Vec<ProjectSymbol>>>,
    /// The completion item whose details were asked for.
    resolving: Option<String>,
    /// An item accepted before the server told its extra edits: document, label, line.
    accepted: Option<(u64, String, usize)>,
    pub peek: Option<Peek>,
    pub clone_rx: Option<Receiver<Result<PathBuf, String>>>,
    last_edit: Option<(PathBuf, Position)>,
    versions: std::collections::HashMap<u64, u64>,
    /// Where a column selection with the mouse began.
    pub column: Option<Position>,
}

/// Semantic colors of a document, kept by line with the text each line had.
pub struct Semantic {
    pub asked: u64,
    count: usize,
    lines: std::collections::HashMap<usize, SemanticLine>,
}

impl Default for Semantic {
    fn default() -> Self {
        Semantic { asked: u64::MAX, count: 0, lines: Default::default() }
    }
}

struct SemanticLine {
    text: u64,
    /// Char columns and the scope the theme colors.
    spans: Vec<(usize, usize, &'static str)>,
}

fn hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// The TextMate scope VS Code gives a semantic token when the theme has no rule of its own.
fn scope_of(kind: &str, modifiers: &[String]) -> Option<&'static str> {
    let has = |m: &str| modifiers.iter().any(|x| x == m);
    Some(match kind {
        "namespace" => "entity.name.namespace",
        "type" | "builtinType" | "typeAlias" | "union" => "entity.name.type",
        "struct" => "entity.name.type.struct",
        "class" => "entity.name.type.class",
        "interface" => "entity.name.type.interface",
        "enum" => "entity.name.type.enum",
        "typeParameter" => "entity.name.type.parameter",
        "function" => "entity.name.function",
        "method" => "entity.name.function.member",
        "macro" => "entity.name.function.preprocessor",
        "decorator" => "entity.name.function.decorator",
        "variable" if has("readonly") && has("static") => "variable.other.constant",
        "variable" => "variable.other.readwrite",
        "const" | "static" => "variable.other.constant",
        "parameter" => "variable.parameter",
        "property" => "variable.other.property",
        "enumMember" => "variable.other.enummember",
        // The grammar already colors the rest, and more finely.
        _ => return None,
    })
}

impl More {
    #[cfg(test)]
    pub fn found(&self, name: &str) -> bool {
        self.from_server.iter().any(|s| s.name == name)
    }
}

impl Semantic {
    /// Lines it colors.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    fn set(&mut self, doc: &rustide_text::TextModel, tokens: Vec<rustide_lsp::SemanticToken>) {
        self.count = doc.line_count();
        self.lines.clear();
        let mut line: Option<(usize, String)> = None;
        for t in tokens.into_iter().filter(|t| t.line < doc.line_count()) {
            if line.as_ref().is_none_or(|l| l.0 != t.line) {
                line = Some((t.line, doc.line(t.line)));
            }
            let (Some((_, text)), Some(scope)) = (&line, scope_of(&t.kind, &t.modifiers)) else { continue };
            let a = rustide_rpc::utf16_to_char(text, t.start16);
            let b = rustide_rpc::utf16_to_char(text, t.start16 + t.len16);
            self.lines.entry(t.line).or_insert_with(|| SemanticLine { text: hash(text), spans: Vec::new() }).spans.push((a, b, scope));
        }
    }

    /// Colors of a line, while its text is still the one the server saw; lines pushed up or down
    /// by an edit above keep theirs.
    pub fn spans(&self, line: usize, count: usize, text: &str) -> &[(usize, usize, &'static str)] {
        if self.lines.is_empty() {
            return &[];
        }
        let moved = (line + self.count).checked_sub(count);
        let h = hash(text);
        [Some(line), moved].into_iter().flatten().filter_map(|l| self.lines.get(&l)).find(|l| l.text == h).map(|l| l.spans.as_slice()).unwrap_or(&[])
    }
}

impl Workbench {
    /// Runs the command if it is one of this module's.
    pub fn more_command(&mut self, ctx: &egui::Context, cmd: &str, args: &Option<Value>) -> bool {
        match cmd {
            "editor.action.selectHighlights" => self.with_doc(|d| d.ed.select_all_occurrences()),
            "editor.action.moveSelectionToNextFindMatch" => self.with_doc(|d| d.ed.skip_occurrence()),
            "editor.action.insertCursorAtEndOfEachLineSelected" => self.with_doc(|d| d.ed.cursors_at_line_ends()),
            "cursorUndo" => self.with_doc(|d| d.ed.undo_cursor()),
            "editor.action.jumpToBracket" => self.with_doc(|d| d.ed.jump_to_bracket()),
            "editor.action.selectToBracket" => self.with_doc(|d| d.ed.select_to_bracket()),
            "editor.action.smartSelect.expand" => self.with_doc(|d| d.ed.grow_selection()),
            "editor.action.smartSelect.shrink" => self.with_doc(|d| d.ed.shrink_selection()),
            "editor.action.blockComment" => self.with_doc(|d| d.ed.toggle_block_comment()),
            "editor.action.joinLines" => self.with_doc(|d| d.ed.join_lines()),
            "editor.action.sortLinesAscending" => self.with_doc(|d| d.ed.sort_lines(false)),
            "editor.action.sortLinesDescending" => self.with_doc(|d| d.ed.sort_lines(true)),
            "editor.action.removeDuplicateLines" => self.with_doc(|d| d.ed.unique_lines()),
            "editor.action.reverseLines" => self.with_doc(|d| {
                d.ed.map_lines(|mut l| {
                    l.reverse();
                    l
                })
            }),
            "editor.action.insertLineBefore" => self.with_doc(|d| d.ed.insert_line(true)),
            "editor.action.insertLineAfter" => self.with_doc(|d| d.ed.insert_line(false)),
            "deleteAllRight" => self.with_doc(|d| d.ed.delete_to_line_end(true)),
            "deleteAllLeft" => self.with_doc(|d| d.ed.delete_to_line_end(false)),
            "editor.action.transpose" => self.with_doc(|d| d.ed.transpose()),
            "editor.action.transformToUppercase" => self.with_doc(|d| d.ed.transform_case(Case::Upper)),
            "editor.action.transformToLowercase" => self.with_doc(|d| d.ed.transform_case(Case::Lower)),
            "editor.action.transformToTitlecase" => self.with_doc(|d| d.ed.transform_case(Case::Title)),
            "editor.action.transformToSnakecase" => self.with_doc(|d| d.ed.transform_case(Case::Snake)),
            "editor.action.transformToCamelcase" => self.with_doc(|d| d.ed.transform_case(Case::Camel)),
            "editor.action.transformToKebabcase" => self.with_doc(|d| d.ed.transform_case(Case::Kebab)),
            c if c.starts_with("editor.foldLevel") => {
                let level: usize = c["editor.foldLevel".len()..].parse().unwrap_or(1);
                self.with_doc(|d| d.fold_level(level));
            }
            "workbench.action.showAllSymbols" => self.open_quick("#"),
            "editor.action.formatSelection" => self.format_selection(),
            "editor.action.organizeImports" | "editor.action.fixAll" => {
                let kind = if cmd.ends_with("fixAll") { "source.fixAll" } else { "source.organizeImports" };
                self.source_action(kind);
            }
            "editor.action.peekDefinition" | "references-view.showIncomingCalls" | "references-view.showOutgoingCalls" => self.ask_at_cursor(cmd),
            "workbench.action.files.saveWithoutFormatting" => {
                if let Some(id) = self.active_doc_id() {
                    self.save_doc(id, false);
                }
            }
            "workbench.action.navigateToLastEditLocation" => match self.more.last_edit.clone() {
                Some((path, pos)) => self.actions.push(Action::Open { path, pos: Some(pos), preview: false }),
                None => self.status(crate::i18n::t("Nada foi editado ainda")),
            },
            "workbench.files.action.compareWithSaved" => {
                let Some(d) = self.active_doc_id().and_then(|id| self.docs.get(&id)) else { return true };
                let (Some(path), now) = (d.path.clone(), d.ed.model.text()) else { return true };
                let disk = rustide_files::read_text(&path).map(|t| t.0).unwrap_or_default();
                self.open_diff(&path, &disk, &now, crate::i18n::t("Salvo no disco"), crate::i18n::t("No editor"));
            }
            "workbench.files.action.compareWithClipboard" => {
                let clip = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
                let Some(d) = self.active_doc_id().and_then(|id| self.docs.get(&id)) else { return true };
                let (path, now) = (d.path.clone().unwrap_or_else(|| d.title().into()), d.ed.model.text());
                self.open_diff(&path, &clip, &now, crate::i18n::t("Área de transferência"), crate::i18n::t("No editor"));
            }
            "workbench.files.action.compareFileWith" => {
                let Some(d) = self.active_doc_id().and_then(|id| self.docs.get(&id)) else { return true };
                let (Some(path), now) = (d.path.clone(), d.ed.model.text()) else { return true };
                let other = rfd::FileDialog::new().set_directory(path.parent().unwrap_or(Path::new("."))).pick_file();
                if let Some((o, Ok((text, _)))) = other.map(|o| (o.clone(), rustide_files::read_text(&o))) {
                    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.open_diff(&path, &text, &now, &name(&o), &name(&path));
                }
            }
            "copyFilePath" | "copyRelativeFilePath" => {
                if let Some(p) = self.active_doc().and_then(|d| d.path.clone()) {
                    let rel = self.folder.as_ref().filter(|_| cmd == "copyRelativeFilePath").and_then(|f| p.strip_prefix(f).ok().map(Path::to_path_buf));
                    ctx.copy_text(rel.unwrap_or(p).to_string_lossy().into_owned());
                    self.status(crate::i18n::t("Caminho copiado"));
                }
            }
            "workbench.action.closeEditorsToTheRight" => {
                let at = |k: &str| args.as_ref().and_then(|a| a[k].as_u64()).map(|v| v as usize);
                let g = at("group").unwrap_or(self.active_group);
                let keep = at("keep").unwrap_or(self.groups[g].active);
                for t in (keep + 1..self.groups[g].tabs.len()).rev() {
                    if self.groups[g].is_pinned(t) {
                        continue;
                    }
                    self.close_tab(g, t, false);
                    if self.dialog.is_some() {
                        break;
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Asks for the formatting and saves when it arrives. False when nothing formats this file.
    pub fn format_then_save(&mut self, id: u64) -> bool {
        let Some(d) = self.docs.get(&id).filter(|d| d.path.is_some()) else { return false };
        let lang = d.language.clone();
        if !self.settings.bool_for("editor.formatOnSave", Some(&lang), false) {
            return false;
        }
        let server = self.lsp.client(&lang).is_some_and(|c| c.supports("documentFormattingProvider"));
        if !server && !self.ext_host.as_ref().is_some_and(|h| h.alive) {
            return false;
        }
        self.more.saves.retain(|s| s.0 != id);
        self.more.saves.push((id, Instant::now()));
        self.lsp_request("format", None);
        true
    }

    /// The formatting of a document arrived (or there was nothing to format).
    pub fn formatted(&mut self, id: u64) {
        let n = self.more.saves.len();
        self.more.saves.retain(|s| s.0 != id);
        if self.more.saves.len() < n {
            self.save_doc(id, false);
        }
    }

    pub fn more_tick(&mut self) {
        let late: Vec<u64> = self.more.saves.iter().filter(|s| s.1.elapsed() > FORMAT_WAIT).map(|s| s.0).collect();
        for id in late {
            self.status(crate::i18n::t("O formatador demorou; salvei sem formatar"));
            self.formatted(id);
        }
        if let Some(list) = self.more.scan_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.more.scanned = Some(list);
            self.more.scan_rx = None;
        }
        // Where the last edit was, for Go to Last Edit Location, and the way back of the cursors.
        if let Some(id) = self.active_doc_id() {
            if let Some(d) = self.docs.get_mut(&id) {
                d.ed.track_cursors();
                let v = d.version();
                if self.more.versions.insert(id, v).is_some_and(|before| before != v) {
                    if let Some(p) = &d.path {
                        self.more.last_edit = Some((p.clone(), d.ed.primary().head));
                    }
                }
            }
        }
    }

    // ----- symbols of the project ----------------------------------------------------------

    /// Symbols for the `#` box. Asks the language servers for `query` and, once per opening,
    /// scans the declarations of the folder's files, which works for every known language.
    pub fn project_symbols(&mut self, query: &str) -> Vec<ProjectSymbol> {
        if self.more.asked.as_deref() != Some(query) {
            if self.more.asked.is_none() {
                self.scan_project();
            }
            self.more.asked = Some(query.to_string());
            for c in self.lsp.clients.values_mut().filter(|c| c.alive && c.supports("workspaceSymbolProvider")) {
                c.workspace_symbols(query);
            }
            if let Some(h) = self.ext_host.as_mut().filter(|h| h.alive && h.features.contains("workspaceSymbols")) {
                h.request("provideWorkspaceSymbols", serde_json::json!({"query": query}), &format!("workspaceSymbols:{query}"));
            }
        }
        let mut list = self.more.from_server.clone();
        for s in self.more.scanned.iter().flatten() {
            if !list.iter().any(|l| l.name == s.name && l.path == s.path && l.pos.line == s.pos.line) {
                list.push(s.clone());
            }
        }
        list
    }

    pub fn project_symbols_pending(&self) -> bool {
        self.more.scan_rx.is_some()
    }

    /// A new box: what was found for the last one may be out of date.
    pub fn forget_project_symbols(&mut self) {
        self.more.asked = None;
        self.more.answered = None;
        self.more.from_server.clear();
        self.more.scanned = None;
        self.more.scan_rx = None;
    }

    fn scan_project(&mut self) {
        let Some(root) = self.folder.clone() else { return };
        let exclude = rustide_files::glob::GlobSet::from_map(&self.settings.get("files.exclude"))
            .merge(rustide_files::glob::GlobSet::from_map(&self.settings.get("search.exclude")))
            .merge(rustide_files::search::gitignore(&root));
        let (tx, rx) = std::sync::mpsc::channel();
        self.more.scan_rx = Some(rx);
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for path in rustide_files::search::list_files(&root, &exclude, 20_000) {
                let lang = rustide_files::language_for(&path);
                let small = std::fs::metadata(&path).is_ok_and(|m| m.len() < 1_000_000);
                if lang == "plaintext" || lang == "markdown" || !small {
                    continue;
                }
                let Ok((text, _)) = rustide_files::read_text(&path) else { continue };
                for s in super::outline::scan(lang, text.lines(), 4) {
                    out.push(ProjectSymbol { name: s.name, kind: s.kind, path: path.clone(), pos: Position::new(s.line, 0) });
                }
            }
            let _ = tx.send(out);
        });
    }

    pub fn on_project_symbols(&mut self, query: String, symbols: Vec<rustide_lsp::WorkspaceSymbol>) {
        // Only for what is typed now.
        if self.more.asked.as_ref() != Some(&query) {
            return;
        }
        // Servers and extensions answer on their own; what is left of an older question goes.
        if self.more.answered.as_ref() != Some(&query) {
            self.more.from_server.clear();
            self.more.answered = Some(query);
        }
        let new = symbols.into_iter().map(|s| ProjectSymbol {
            name: s.name,
            kind: Kind::from_lsp(s.kind),
            path: s.at.path,
            pos: Position::new(s.at.range.start.0, s.at.range.start.1),
        });
        self.more.from_server.extend(new);
    }

    // ----- language server -----------------------------------------------------------------

    fn no_server(&mut self) {
        self.status(crate::i18n::t("O servidor de linguagem deste arquivo não faz isso, ou não está rodando"));
    }

    /// Text of a range, as (line, UTF-16 column).
    fn at16(d: &Document, p: Position) -> (usize, usize) {
        (p.line, rustide_rpc::char_to_utf16(&d.ed.model.line(p.line), p.col))
    }

    fn format_selection(&mut self) {
        let Some(id) = self.active_doc_id() else { return };
        self.flush_doc_to_lsp(id);
        let d = &self.docs[&id];
        let s = d.ed.primary();
        let (a, b) = if s.is_empty() {
            (Position::new(s.head.line, 0), Position::new(s.head.line, d.ed.model.line_len_chars(s.head.line)))
        } else {
            (s.start(), s.end())
        };
        let (a, b, o) = (Self::at16(d, a), Self::at16(d, b), d.ed.options.clone());
        let (Some(path), lang) = (d.path.clone(), d.language.clone()) else { return };
        match self.lsp.client(&lang).filter(|c| c.supports("documentRangeFormattingProvider")) {
            Some(c) => c.range_formatting(&path, a, b, o.tab_size, o.insert_spaces),
            None => self.no_server(),
        }
    }

    fn source_action(&mut self, kind: &str) {
        let Some(id) = self.active_doc_id() else { return };
        self.flush_doc_to_lsp(id);
        let d = &self.docs[&id];
        let last = d.ed.model.line_count().saturating_sub(1);
        let end = Self::at16(d, Position::new(last, d.ed.model.line_len_chars(last)));
        let (Some(path), lang) = (d.path.clone(), d.language.clone()) else { return };
        match self.lsp.client(&lang).filter(|c| c.supports("codeActionProvider")) {
            Some(c) => c.source_actions(&path, kind, end),
            None => self.no_server(),
        }
    }

    fn ask_at_cursor(&mut self, cmd: &str) {
        let Some(id) = self.active_doc_id() else { return };
        self.flush_doc_to_lsp(id);
        let d = &self.docs[&id];
        let (l, c) = Self::at16(d, d.ed.primary().head);
        let (Some(path), lang) = (d.path.clone(), d.language.clone()) else { return };
        let need = if cmd.ends_with("peekDefinition") { "definitionProvider" } else { "callHierarchyProvider" };
        match self.lsp.client(&lang).filter(|c| c.supports(need)) {
            Some(cl) if need == "definitionProvider" => cl.peek_definition(&path, l, c),
            Some(cl) => cl.calls(&path, l, c, cmd.ends_with("IncomingCalls")),
            None => self.no_server(),
        }
    }

    pub fn want_semantic(&mut self, id: u64) {
        let on = self.settings.get("editor.semanticHighlighting.enabled") != Value::Bool(false);
        let Some(d) = self.docs.get_mut(&id) else { return };
        if !on {
            d.semantic = Semantic::default();
            return;
        }
        let (Some(path), lang, v) = (d.path.clone(), d.language.clone(), d.version()) else { return };
        if d.semantic.asked == v {
            return;
        }
        if let Some(c) = self.lsp.client(&lang).filter(|c| c.supports_semantic_tokens()) {
            c.semantic_tokens(&path);
        } else if self.ext_host.as_ref().is_some_and(|h| h.alive && h.features.contains("semanticTokens")) {
            self.ext_at_cursor(id, "provideSemanticTokens", "semantic");
        } else {
            return;
        }
        self.docs.get_mut(&id).unwrap().semantic.asked = v;
    }

    pub fn on_semantic(&mut self, path: &Path, tokens: Vec<rustide_lsp::SemanticToken>) {
        let Some(id) = self.find_doc_by_path(path) else { return };
        let d = self.docs.get_mut(&id).unwrap();
        // An answer about an older text would color the wrong words; a new one is on its way.
        if d.semantic.asked == d.version() {
            let Document { semantic, ed, .. } = d;
            semantic.set(&ed.model, tokens);
        }
    }

    // ----- suggestions ----------------------------------------------------------------------

    /// Asks for the documentation and the extra edits of the marked suggestion.
    pub fn resolve_suggestion(&mut self, id: u64, item: &CompletionItem) {
        if item.raw.is_null() || !item.doc.is_empty() || self.more.resolving.as_ref() == Some(&item.label) {
            return;
        }
        let Some(lang) = self.docs.get(&id).map(|d| d.language.clone()) else { return };
        if let Some(c) = self.lsp.client(&lang).filter(|c| c.resolves_completion()) {
            self.more.resolving = Some(item.label.clone());
            c.resolve_completion(item);
        }
    }

    /// After a suggestion went in: its extra edits, now or when the server tells them.
    pub fn suggestion_accepted(&mut self, id: u64, item: &CompletionItem, line: usize) {
        if !item.extra.is_empty() {
            self.apply_extra(id, &item.extra, line);
            return;
        }
        let Some(lang) = self.docs.get(&id).map(|d| d.language.clone()) else { return };
        if item.raw.is_null() || !item.doc.is_empty() {
            return;
        }
        if let Some(c) = self.lsp.client(&lang).filter(|c| c.resolves_completion()) {
            c.resolve_completion(item);
            self.more.accepted = Some((id, item.label.clone(), line));
        }
    }

    pub fn on_resolved(&mut self, label: String, detail: String, doc: String, extra: Vec<rustide_lsp::TextEdit>) {
        if let Some((id, _, line)) = self.more.accepted.take_if(|a| a.1 == label) {
            self.apply_extra(id, &extra, line);
            return;
        }
        self.more.resolving = None;
        for i in self.completion.iter_mut().flat_map(|c| &mut c.items).filter(|i| i.label == label && !i.raw.is_null()) {
            // An empty answer is an answer: it is not asked again.
            i.doc = if doc.is_empty() { " ".into() } else { doc.clone() };
            i.extra = extra.clone();
            if !detail.is_empty() {
                i.detail = detail.clone();
            }
        }
    }

    /// Edits above the line being typed (imports). The cursor stays on its text.
    fn apply_extra(&mut self, id: u64, extra: &[rustide_lsp::TextEdit], line: usize) {
        let edits: Vec<_> = extra.iter().filter(|e| e.range.end.0 < line || e.range.end.0 == line && e.range.end.1 == 0).cloned().collect();
        let Some(d) = self.docs.get(&id) else { return };
        if edits.is_empty() {
            return;
        }
        let len = |d: &Document| d.ed.model.offset_of(Position::new(usize::MAX, usize::MAX));
        let end = len(d);
        let from_end: Vec<(usize, usize)> =
            d.ed.selections.iter().map(|s| (end - d.ed.model.offset_of(s.anchor), end - d.ed.model.offset_of(s.head))).collect();
        self.apply_lsp_edits(id, &edits);
        let d = self.docs.get_mut(&id).unwrap();
        let end = len(d);
        let at = |o: usize| d.ed.model.position_of(end.saturating_sub(o));
        d.ed.selections = from_end.into_iter().map(|(a, h)| rustide_text::Selection::new(at(a), at(h))).collect();
    }

    // ----- comparing and peeking -------------------------------------------------------------

    /// Shows two texts side by side. One tab per file: opening again refreshes it.
    pub fn open_diff(&mut self, path: &Path, old: &str, new: &str, left: &str, right: &str) {
        let lang = self.language_for(path);
        let id = match self.diffs.iter().find(|(_, d)| d.path == path).map(|(k, _)| *k) {
            Some(k) => k,
            None => {
                self.next_doc += 1;
                self.next_doc - 1
            }
        };
        self.diffs.insert(id, super::diff_view::DiffTab::new(path.to_path_buf(), &lang, old, new, left, right));
        self.show_tab(Tab::Diff(id), false);
    }

    pub fn open_peek(&mut self, locs: Vec<rustide_lsp::Location>) {
        let Some(l) = locs.first() else {
            self.status(crate::i18n::t("Nada encontrado"));
            return;
        };
        let text = match self.find_doc_by_path(&l.path) {
            Some(id) => self.docs[&id].ed.model.text(),
            None => rustide_files::read_text(&l.path).map(|t| t.0).unwrap_or_default(),
        };
        self.more.peek = Some(Peek {
            pos: Position::new(l.range.start.0, l.range.start.1),
            path: l.path.clone(),
            lines: text.lines().map(String::from).collect(),
            tokens: TokenCache::new(&self.language_for(&l.path)),
            at: self.cursor_screen.unwrap_or(pos2(300.0, 120.0)),
            fresh: true,
        });
    }
}

/// The definition under the cursor, in a box: Enter or a double click goes there, Esc closes.
pub fn peek_widget(wb: &mut Workbench, ctx: &egui::Context) {
    let Some(mut p) = wb.more.peek.take() else { return };
    let (pal, lh) = (wb.pal.clone(), wb.line_height);
    let font = FontId::monospace(wb.font_size);
    let screen = ctx.screen_rect();
    let w = 760.0f32.min(screen.width() - 40.0);
    let rows = 14.0;
    let below = p.at.y + lh + rows * lh + 50.0 < screen.max.y;
    let at = pos2(p.at.x.min(screen.max.x - w - 20.0), if below { p.at.y + lh * 0.3 } else { (p.at.y - (rows + 1.0) * lh - 50.0).max(40.0) });
    let (mut close, mut go) = (false, false);
    let area = egui::Area::new(egui::Id::new("peek")).fixed_pos(at).order(egui::Order::Foreground).show(ctx, |ui| {
        let frame = egui::Frame::NONE.fill(pal.editor_bg).stroke(Stroke::new(1.0_f32, pal.focus)).corner_radius(style::RADIUS_LARGE);
        frame.shadow(ui.style().visuals.popup_shadow).show(ui, |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (head, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
            let name = p.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let t = ui.painter().text(
                pos2(head.min.x + 12.0, head.center().y),
                egui::Align2::LEFT_CENTER,
                format!("{name}:{}", p.pos.line + 1),
                style::semibold(13.0),
                pal.fg,
            );
            let dir = p.path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let clip = ui.painter().with_clip_rect(Rect::from_min_max(head.min, pos2(head.max.x - 70.0, head.max.y)));
            clip.text(pos2(t.max.x + 8.0, head.center().y), egui::Align2::LEFT_CENTER, dir, FontId::proportional(12.0), pal.desc);
            for (k, icon, tip) in [(0, Icon::Close, crate::i18n::t("Fechar")), (1, Icon::GoToFile, crate::i18n::t("Abrir arquivo"))] {
                let b = Rect::from_center_size(pos2(head.max.x - 18.0 - k as f32 * 26.0, head.center().y), vec2(22.0, 22.0));
                let r = ui.interact(b, ui.id().with(("peek", k)), Sense::click()).on_hover_text(tip).named(tip);
                style::tool_button(ui.painter(), b, &r, icon, &pal);
                if r.clicked() {
                    (close, go) = (true, k == 1);
                }
            }
            let scroll = egui::ScrollArea::vertical().max_height(rows * lh).auto_shrink([false, true]);
            let scroll = if p.fresh { scroll.vertical_scroll_offset(p.pos.line.saturating_sub(2) as f32 * lh) } else { scroll };
            scroll.show_rows(ui, lh, p.lines.len().max(1), |ui, range| {
                for l in range.start..range.end.min(p.lines.len()) {
                    let (r, resp) = ui.allocate_exact_size(vec2(w, lh), Sense::click());
                    if l == p.pos.line {
                        ui.painter().rect_filled(r, 0.0, pal.line_highlight);
                    }
                    ui.painter().text(pos2(r.min.x + 46.0, r.center().y), egui::Align2::RIGHT_CENTER, (l + 1).to_string(), font.clone(), pal.line_num);
                    let Peek { lines, tokens, .. } = &mut p;
                    let toks = tokens.tokens(l, lines.len(), &|i| lines[i].clone()).to_vec();
                    let text = lines[l].replace('\t', " ");
                    let chars: Vec<char> = text.chars().collect();
                    let mut colors = vec![pal.editor_fg; chars.len()];
                    for t in toks {
                        let c = wb.theme.token_style(t.scope).and_then(|r| r.foreground.map(style::c)).unwrap_or(pal.editor_fg);
                        let (a, b) = (t.start.min(colors.len()), t.end.min(colors.len()));
                        colors[a..b.max(a)].fill(c);
                    }
                    let mut job = egui::text::LayoutJob::default();
                    let mut i = 0;
                    while i < chars.len() {
                        let j = (i..chars.len()).find(|&j| colors[j] != colors[i]).unwrap_or(chars.len());
                        job.append(&chars[i..j].iter().collect::<String>(), 0.0, egui::TextFormat::simple(font.clone(), colors[i]));
                        i = j;
                    }
                    let g = ui.fonts(|f| f.layout_job(job));
                    ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).galley(pos2(r.min.x + 60.0, r.center().y - g.size().y / 2.0), g, pal.editor_fg);
                    if resp.double_clicked() {
                        p.pos.line = l;
                        (close, go) = (true, true);
                    }
                }
            });
            ui.add_space(6.0);
        });
    });
    let outside =
        !p.fresh && ctx.input(|i| i.pointer.any_pressed()) && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|m| !area.response.rect.contains(m));
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) || outside {
        close = true;
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
        (close, go) = (true, true);
    }
    if go {
        wb.actions.push(Action::Open { path: p.path.clone(), pos: Some(p.pos), preview: false });
    }
    p.fresh = false;
    if !close {
        wb.more.peek = Some(p);
    } else {
        wb.editor_focus_request = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_colors_follow_their_line() {
        let model = rustide_text::TextModel::new("let é = f(x);\nfim\n");
        let token = |line, start16, len16, kind: &str| rustide_lsp::SemanticToken { line, start16, len16, kind: kind.into(), modifiers: vec![] };
        let mut s = Semantic::default();
        s.set(&model, vec![token(0, 4, 1, "variable"), token(0, 8, 1, "function"), token(0, 0, 3, "keyword"), token(99, 0, 1, "type")]);
        let want = [(4, 5, "variable.other.readwrite"), (8, 9, "entity.name.function")];
        assert_eq!(s.spans(0, 3, "let é = f(x);"), want);
        // Two lines came in above: the same text is found where it went.
        assert_eq!(s.spans(2, 5, "let é = f(x);"), want);
        // Edited: the grammar alone colors it until the server answers.
        assert!(s.spans(0, 3, "let é = g(x);").is_empty());
    }
}
