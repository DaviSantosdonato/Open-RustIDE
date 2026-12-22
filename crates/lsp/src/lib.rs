//! LSP client. In VS Code the language client lives inside each extension
//! (`vscode-languageclient`) and talks to the server; Open RustIDE has one native client that
//! any server can use, chosen per language id by the `lsp.servers` setting.
//!
//! Positions here are LSP positions (line, UTF-16 column); the workbench converts.
#![forbid(unsafe_code)]

use rustide_rpc::{path_to_uri, uri_to_path, Incoming, Process};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    pub start: (usize, usize),
    pub end: (usize, usize),
}

fn range(v: &Value) -> Range {
    let p = |x: &Value| (x["line"].as_u64().unwrap_or(0) as usize, x["character"].as_u64().unwrap_or(0) as usize);
    Range { start: p(&v["start"]), end: p(&v["end"]) }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: Severity,
    pub message: String,
    pub source: String,
    pub code: String,
    /// The diagnostic as the server sent it, handed back when asking for code actions.
    pub raw: Value,
}

#[derive(Clone, Debug, Default)]
pub struct CompletionItem {
    pub label: String,
    pub kind: u64,
    pub detail: String,
    pub insert_text: String,
    /// Replace range from a textEdit, if the server gave one.
    pub range: Option<Range>,
    pub sort_text: String,
    pub filter_text: String,
    /// `insert_text` uses snippet syntax (`$1`, `${1:x}`), expanded when accepted.
    pub snippet: bool,
    /// What it does, in Markdown, once the server told.
    pub doc: String,
    /// Changes elsewhere in the file that come with it, such as an import.
    pub extra: Vec<TextEdit>,
    /// The item as the server sent it, for `completionItem/resolve`.
    pub raw: Value,
}

/// A symbol found by name in the whole project.
#[derive(Clone, Debug)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub container: String,
    pub kind: u64,
    pub at: Location,
}

/// What a piece of text is, by the server's understanding of the code.
/// A command a server offers on a line ("Run test").
#[derive(Clone, Debug, PartialEq)]
pub struct CodeLens {
    pub line: usize,
    pub title: String,
    /// The LSP `Command`.
    pub command: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SemanticToken {
    pub line: usize,
    /// UTF-16 columns.
    pub start16: usize,
    pub len16: usize,
    pub kind: String,
    pub modifiers: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Location {
    pub path: PathBuf,
    pub range: Range,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    pub kind: u64,
    pub range: Range,
    pub depth: usize,
}

/// A quick fix or refactoring offered for a range.
#[derive(Clone, Debug)]
pub struct CodeAction {
    pub title: String,
    pub kind: String,
    pub preferred: bool,
    /// Edits to apply, if the server sent them with the action.
    pub edit: Vec<(PathBuf, Vec<TextEdit>)>,
    /// Files to rename after the edit (old path, new path).
    pub renames: Vec<(PathBuf, PathBuf)>,
    /// A command to run on the server after (or instead of) the edit.
    pub command: Option<Value>,
    /// The raw action, for `codeAction/resolve` when it came without an edit.
    pub raw: Value,
}

#[derive(Clone, Debug)]
pub struct SignatureHelp {
    pub label: String,
    /// Character range of the active parameter inside `label`.
    pub active: Option<(usize, usize)>,
    pub doc: String,
}

#[derive(Clone, Debug)]
pub struct InlayHint {
    pub line: usize,
    pub col16: usize,
    pub label: String,
    pub pad_left: bool,
    pub pad_right: bool,
}

/// Edits of a `WorkspaceEdit` (`changes` and `documentChanges`).
pub fn workspace_edit(r: &Value) -> Vec<(PathBuf, Vec<TextEdit>)> {
    let mut v = Vec::new();
    if let Some(ch) = r["changes"].as_object() {
        for (uri, edits) in ch {
            v.push((uri_to_path(uri), text_edits(edits)));
        }
    }
    if let Some(dc) = r["documentChanges"].as_array() {
        for d in dc {
            if let Some(uri) = d["textDocument"]["uri"].as_str() {
                v.push((uri_to_path(uri), text_edits(&d["edits"])));
            }
        }
    }
    v
}

/// File renames of a `WorkspaceEdit` (`documentChanges` entries with `kind: "rename"`), in order.
pub fn workspace_renames(r: &Value) -> Vec<(PathBuf, PathBuf)> {
    r["documentChanges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["kind"] == "rename")
        .filter_map(|d| Some((uri_to_path(d["oldUri"].as_str()?), uri_to_path(d["newUri"].as_str()?))))
        .collect()
}

/// `prepareRename` answers with a Range, `{range, placeholder}`, `{defaultBehavior}` or null.
pub fn prepare_rename(r: &Value) -> Option<(Range, Option<String>)> {
    if r.is_null() {
        return None;
    }
    if r.get("start").is_some() {
        return Some((range(r), None));
    }
    if r.get("range").is_some() {
        return Some((range(&r["range"]), r["placeholder"].as_str().map(String::from)));
    }
    // `defaultBehavior: true`: the client picks the word under the cursor.
    r["defaultBehavior"].as_bool().filter(|b| *b).map(|_| (Range { start: (usize::MAX, 0), end: (usize::MAX, 0) }, None))
}

fn code_lens(l: &Value) -> Option<CodeLens> {
    let title = l["command"]["title"].as_str().filter(|t| !t.is_empty())?;
    // Marks that only choose between the drawings of a symbol show as boxes here.
    let title = title.replace(['\u{fe0e}', '\u{fe0f}'], "");
    Some(CodeLens { line: l["range"]["start"]["line"].as_u64()? as usize, title, command: l["command"].clone() })
}

fn code_action(a: &Value) -> CodeAction {
    // A bare Command has `command` as a string; a CodeAction has it as an object.
    let command = if a["command"].is_string() { Some(a.clone()) } else { a.get("command").filter(|c| c.is_object()).cloned() };
    CodeAction {
        title: a["title"].as_str().unwrap_or("").to_string(),
        kind: a["kind"].as_str().unwrap_or("").to_string(),
        preferred: a["isPreferred"].as_bool().unwrap_or(false),
        edit: workspace_edit(&a["edit"]),
        renames: workspace_renames(&a["edit"]),
        command,
        raw: a.clone(),
    }
}

/// The signature to show from a server's (or an extension's) `SignatureHelp`.
pub fn signature_help(r: &Value) -> Option<SignatureHelp> {
    let sigs = r["signatures"].as_array()?;
    let s = sigs.get(r["activeSignature"].as_u64().unwrap_or(0) as usize).or(sigs.first())?;
    let label = s["label"].as_str().unwrap_or("").to_string();
    let ap = s["activeParameter"].as_u64().or(r["activeParameter"].as_u64()).unwrap_or(0) as usize;
    let active = s["parameters"].as_array().and_then(|ps| ps.get(ap)).and_then(|p| match &p["label"] {
        Value::String(n) => label.find(n.as_str()).map(|i| {
            let start = label[..i].chars().count();
            (start, start + n.chars().count())
        }),
        Value::Array(a) => {
            // UTF-16 offsets; fine for the ASCII signatures servers send.
            Some((a.first()?.as_u64()? as usize, a.get(1)?.as_u64()? as usize))
        }
        _ => None,
    });
    let doc = parse_markup(&s["documentation"]);
    Some(SignatureHelp { label, active, doc })
}

fn inlay_hints(r: &Value) -> Vec<InlayHint> {
    r.as_array()
        .map(|a| {
            a.iter()
                .map(|h| InlayHint {
                    line: h["position"]["line"].as_u64().unwrap_or(0) as usize,
                    col16: h["position"]["character"].as_u64().unwrap_or(0) as usize,
                    label: match &h["label"] {
                        Value::String(s) => s.clone(),
                        Value::Array(parts) => parts.iter().filter_map(|p| p["value"].as_str()).collect(),
                        _ => String::new(),
                    },
                    pad_left: h["paddingLeft"].as_bool().unwrap_or(false),
                    pad_right: h["paddingRight"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug)]
pub enum LspEvent {
    CodeActions {
        path: PathBuf,
        actions: Vec<CodeAction>,
        /// Asked in the background for the light bulb, not by the person.
        silent: bool,
    },
    /// Result of `textDocument/prepareRename`: where the symbol is and what to suggest;
    /// `None` when nothing here can be renamed.
    PrepareRename {
        path: PathBuf,
        result: Option<(Range, Option<String>)>,
    },
    /// The edits a rename would make, shown before they are applied.
    RenameEdit(Vec<(PathBuf, Vec<TextEdit>)>, Vec<(PathBuf, PathBuf)>),
    /// An action resolved with its edit, ready to apply.
    ResolvedAction(CodeAction),
    /// Actions asked by kind (`source.organizeImports`), to apply without asking.
    SourceActions(Vec<CodeAction>),
    SignatureHelp(Option<SignatureHelp>),
    /// Documentation and extra edits of a completion item, by its label.
    ResolvedCompletion {
        label: String,
        detail: String,
        doc: String,
        extra: Vec<TextEdit>,
    },
    WorkspaceSymbols {
        query: String,
        symbols: Vec<WorkspaceSymbol>,
    },
    SemanticTokens {
        path: PathBuf,
        tokens: Vec<SemanticToken>,
    },
    /// The server learned more: semantic tokens and hints should be asked again.
    Refresh,
    /// Commands shown in the text; `more` adds to the ones already there.
    CodeLenses {
        path: PathBuf,
        lenses: Vec<CodeLens>,
        more: bool,
    },
    /// Where the symbol is defined, to be shown without leaving the file.
    Peek(Vec<Location>),
    InlayHints {
        path: PathBuf,
        hints: Vec<InlayHint>,
    },
    Highlights {
        path: PathBuf,
        ranges: Vec<Range>,
    },
    Ready {
        server: String,
    },
    Diagnostics {
        path: PathBuf,
        diagnostics: Vec<Diagnostic>,
    },
    Hover {
        path: PathBuf,
        text: String,
    },
    Completion {
        path: PathBuf,
        items: Vec<CompletionItem>,
    },
    Definition(Vec<Location>),
    References(Vec<Location>),
    Edits {
        path: PathBuf,
        edits: Vec<TextEdit>,
    },
    WorkspaceEdit(Vec<(PathBuf, Vec<TextEdit>)>, Vec<(PathBuf, PathBuf)>),
    Symbols {
        path: PathBuf,
        symbols: Vec<Symbol>,
    },
    Log(String),
    Progress(String),
    Exited(String),
}

enum Pending {
    Initialize,
    Hover(PathBuf),
    Completion(PathBuf),
    Definition,
    Peek,
    References,
    WorkspaceSymbols(String),
    SemanticTokens(PathBuf),
    CodeLens(PathBuf),
    ResolveLens(PathBuf),
    SourceActions,
    ResolveCompletion(String),
    /// The item to follow from, and whether to its callers.
    PrepareCalls(bool),
    Calls(bool),
    Format(PathBuf),
    Rename,
    Symbols(PathBuf),
    CodeActions(PathBuf, bool),
    PrepareRename(PathBuf),
    Resolve,
    Signature,
    Inlay(PathBuf),
    Highlight(PathBuf),
    Command,
    Shutdown,
}

pub struct LspClient {
    proc: Process,
    pub language: String,
    pub server_name: String,
    next_id: i64,
    pending: HashMap<i64, Pending>,
    initialized: bool,
    queue: Vec<Value>,
    versions: HashMap<PathBuf, i64>,
    pub capabilities: Value,
    pub alive: bool,
}

fn parse_markup(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(parse_markup).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n"),
        Value::Object(o) => {
            if let Some(Value::String(s)) = o.get("value") {
                if let Some(Value::String(lang)) = o.get("language") {
                    return format!("```{lang}\n{s}\n```");
                }
                return s.clone();
            }
            String::new()
        }
        _ => String::new(),
    }
}

fn locations(v: &Value) -> Vec<Location> {
    let one = |l: &Value| -> Option<Location> {
        let uri = l["uri"].as_str().or_else(|| l["targetUri"].as_str())?;
        let r = if l.get("targetSelectionRange").is_some() { &l["targetSelectionRange"] } else { &l["range"] };
        Some(Location { path: uri_to_path(uri), range: range(r) })
    };
    match v {
        Value::Array(a) => a.iter().filter_map(one).collect(),
        Value::Object(_) => one(v).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn text_edits(v: &Value) -> Vec<TextEdit> {
    v.as_array()
        .map(|a| a.iter().map(|e| TextEdit { range: range(&e["range"]), new_text: e["newText"].as_str().unwrap_or("").to_string() }).collect())
        .unwrap_or_default()
}

/// The relative numbers of `textDocument/semanticTokens/full`, with their names.
/// Tokens as they travel (five numbers each, relative to the one before), with their names.
pub fn semantic_tokens(data: &Value, legend: &Value) -> Vec<SemanticToken> {
    let name = |list: &str, i: usize| legend[list][i].as_str().unwrap_or("").to_string();
    let n: Vec<usize> = data.as_array().into_iter().flatten().map(|v| v.as_u64().unwrap_or(0) as usize).collect();
    let (mut line, mut start) = (0, 0);
    n.as_chunks::<5>()
        .0
        .iter()
        .map(|t| {
            start = if t[0] == 0 { start + t[1] } else { t[1] };
            line += t[0];
            let modifiers = (0..32).filter(|b| t[4] >> b & 1 == 1).map(|b| name("tokenModifiers", b)).collect();
            SemanticToken { line, start16: start, len16: t[2], kind: name("tokenTypes", t[3]), modifiers }
        })
        .collect()
}

impl LspClient {
    pub fn start(language: &str, cmd: &[String], root: &Path) -> std::io::Result<LspClient> {
        let proc = Process::spawn(cmd, Some(root))?;
        let mut c = LspClient {
            proc,
            language: language.to_string(),
            server_name: cmd.first().cloned().unwrap_or_default(),
            next_id: 1,
            pending: HashMap::new(),
            initialized: false,
            queue: Vec::new(),
            versions: HashMap::new(),
            capabilities: Value::Null,
            alive: true,
        };
        let root_uri = path_to_uri(root);
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let params = json!({
            // Inside WSL this number means nothing, and servers end when it is not running.
            "processId": if c.proc.distro.is_some() { Value::Null } else { json!(std::process::id()) },
            "clientInfo": {"name": "Open RustIDE", "version": env!("CARGO_PKG_VERSION")},
            "rootUri": root_uri,
            "rootPath": root.to_string_lossy(),
            "workspaceFolders": [{"uri": root_uri, "name": name}],
            "capabilities": {
                "general": {"positionEncodings": ["utf-16"]},
                "textDocument": {
                    "synchronization": {"didSave": true, "dynamicRegistration": false},
                    "hover": {"contentFormat": ["markdown", "plaintext"]},
                    "completion": {"completionItem": {"snippetSupport": true, "documentationFormat": ["markdown", "plaintext"], "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]}}},
                    "definition": {"linkSupport": true},
                    "typeDefinition": {"linkSupport": true},
                    "implementation": {"linkSupport": true},
                    "references": {},
                    "formatting": {},
                    "rangeFormatting": {},
                    "callHierarchy": {},
                    "semanticTokens": {
                        "requests": {"full": true},
                        "tokenTypes": ["namespace", "type", "class", "enum", "interface", "struct", "typeParameter", "parameter", "variable", "property", "enumMember", "event", "function", "method", "macro", "keyword", "modifier", "comment", "string", "number", "regexp", "operator", "decorator"],
                        "tokenModifiers": ["declaration", "definition", "readonly", "static", "deprecated", "abstract", "async", "modification", "documentation", "defaultLibrary"],
                        "formats": ["relative"],
                        "augmentsSyntaxTokens": true
                    },
                    "rename": {"prepareSupport": true},
                    "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
                    "publishDiagnostics": {"relatedInformation": false},
                    "codeAction": {
                        "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"]}},
                        "isPreferredSupport": true,
                        "resolveSupport": {"properties": ["edit"]}
                    },
                    "signatureHelp": {"signatureInformation": {"documentationFormat": ["markdown", "plaintext"], "parameterInformation": {"labelOffsetSupport": true}, "activeParameterSupport": true}},
                    "inlayHint": {},
                    "codeLens": {},
                    "documentHighlight": {}
                },
                "workspace": {"symbol": {}, "semanticTokens": {"refreshSupport": true}, "inlayHint": {"refreshSupport": true}, "codeLens": {"refreshSupport": true}, "configuration": true, "workspaceFolders": true, "applyEdit": true, "executeCommand": {}, "workspaceEdit": {"documentChanges": true, "resourceOperations": ["rename"]}},
                "window": {"workDoneProgress": true},
                // rust-analyzer offers "Run" over tests and `main` to editors that know this command.
                "experimental": {"commands": {"commands": ["rust-analyzer.runSingle"]}}
            }
        });
        c.request_raw("initialize", params, Pending::Initialize);
        Ok(c)
    }

    fn request_raw(&mut self, method: &str, params: Value, p: Pending) {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, p);
        let _ = self.proc.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    fn request(&mut self, method: &str, params: Value, p: Pending) {
        if !self.initialized {
            return;
        }
        self.request_raw(method, params, p);
    }

    fn notify(&mut self, method: &str, params: Value) {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params});
        if self.initialized {
            let _ = self.proc.send(&msg);
        } else {
            self.queue.push(msg);
        }
    }

    pub fn did_open(&mut self, path: &Path, language_id: &str, text: &str) {
        self.versions.insert(path.to_path_buf(), 1);
        self.notify("textDocument/didOpen", json!({"textDocument": {"uri": path_to_uri(path), "languageId": language_id, "version": 1, "text": text}}));
    }

    /// Full-document sync (every server supports it).
    pub fn did_change(&mut self, path: &Path, text: &str) {
        let v = self.versions.entry(path.to_path_buf()).or_insert(1);
        *v += 1;
        let ver = *v;
        self.notify("textDocument/didChange", json!({"textDocument": {"uri": path_to_uri(path), "version": ver}, "contentChanges": [{"text": text}]}));
    }

    pub fn did_save(&mut self, path: &Path) {
        self.notify("textDocument/didSave", json!({"textDocument": {"uri": path_to_uri(path)}}));
    }

    pub fn did_close(&mut self, path: &Path) {
        self.versions.remove(path);
        self.notify("textDocument/didClose", json!({"textDocument": {"uri": path_to_uri(path)}}));
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.versions.contains_key(path)
    }

    fn pos(path: &Path, line: usize, col16: usize) -> Value {
        json!({"textDocument": {"uri": path_to_uri(path)}, "position": {"line": line, "character": col16}})
    }

    pub fn hover(&mut self, path: &Path, line: usize, col16: usize) {
        self.request("textDocument/hover", Self::pos(path, line, col16), Pending::Hover(path.to_path_buf()));
    }
    pub fn completion(&mut self, path: &Path, line: usize, col16: usize) {
        self.request("textDocument/completion", Self::pos(path, line, col16), Pending::Completion(path.to_path_buf()));
    }
    pub fn definition(&mut self, path: &Path, line: usize, col16: usize) {
        self.request("textDocument/definition", Self::pos(path, line, col16), Pending::Definition);
    }
    /// Goes to the type or the implementation of the symbol: `typeDefinition`, `implementation`.
    pub fn goto(&mut self, what: &str, path: &Path, line: usize, col16: usize) {
        self.request(&format!("textDocument/{what}"), Self::pos(path, line, col16), Pending::Definition);
    }
    pub fn references(&mut self, path: &Path, line: usize, col16: usize) {
        let mut p = Self::pos(path, line, col16);
        p["context"] = json!({"includeDeclaration": true});
        self.request("textDocument/references", p, Pending::References);
    }
    pub fn formatting(&mut self, path: &Path, tab_size: usize, insert_spaces: bool) {
        self.request(
            "textDocument/formatting",
            json!({"textDocument": {"uri": path_to_uri(path)}, "options": {"tabSize": tab_size, "insertSpaces": insert_spaces}}),
            Pending::Format(path.to_path_buf()),
        );
    }
    /// Formats only from `start` to `end`, as (line, UTF-16 column).
    pub fn range_formatting(&mut self, path: &Path, start: (usize, usize), end: (usize, usize), tab_size: usize, insert_spaces: bool) {
        self.request(
            "textDocument/rangeFormatting",
            json!({
                "textDocument": {"uri": path_to_uri(path)},
                "range": {"start": {"line": start.0, "character": start.1}, "end": {"line": end.0, "character": end.1}},
                "options": {"tabSize": tab_size, "insertSpaces": insert_spaces}
            }),
            Pending::Format(path.to_path_buf()),
        );
    }
    pub fn peek_definition(&mut self, path: &Path, line: usize, col16: usize) {
        self.request("textDocument/definition", Self::pos(path, line, col16), Pending::Peek);
    }
    pub fn workspace_symbols(&mut self, query: &str) {
        self.request("workspace/symbol", json!({"query": query}), Pending::WorkspaceSymbols(query.to_string()));
    }
    pub fn semantic_tokens(&mut self, path: &Path) {
        self.request("textDocument/semanticTokens/full", json!({"textDocument": {"uri": path_to_uri(path)}}), Pending::SemanticTokens(path.to_path_buf()));
    }
    pub fn code_lens(&mut self, path: &Path) {
        self.request("textDocument/codeLens", json!({"textDocument": {"uri": path_to_uri(path)}}), Pending::CodeLens(path.to_path_buf()));
    }
    pub fn supports_semantic_tokens(&self) -> bool {
        let full = &self.capabilities["semanticTokensProvider"]["full"];
        !(full.is_null() || *full == Value::Bool(false))
    }
    pub fn resolves_completion(&self) -> bool {
        self.capabilities["completionProvider"]["resolveProvider"] == Value::Bool(true)
    }
    pub fn resolve_completion(&mut self, item: &CompletionItem) {
        self.request("completionItem/resolve", item.raw.clone(), Pending::ResolveCompletion(item.label.clone()));
    }
    /// Actions of one kind for the whole file, to apply at once (organize imports, fix all).
    pub fn source_actions(&mut self, path: &Path, kind: &str, last: (usize, usize)) {
        let p = json!({
            "textDocument": {"uri": path_to_uri(path)},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": last.0, "character": last.1}},
            "context": {"diagnostics": [], "only": [kind]}
        });
        self.request("textDocument/codeAction", p, Pending::SourceActions);
    }
    /// Who calls the function at a position, or whom it calls. Answers as `References`.
    pub fn calls(&mut self, path: &Path, line: usize, col16: usize, incoming: bool) {
        self.request("textDocument/prepareCallHierarchy", Self::pos(path, line, col16), Pending::PrepareCalls(incoming));
    }
    pub fn rename(&mut self, path: &Path, line: usize, col16: usize, new_name: &str) {
        let mut p = Self::pos(path, line, col16);
        p["newName"] = json!(new_name);
        self.request("textDocument/rename", p, Pending::Rename);
    }
    /// Asks whether the symbol at a position can be renamed, and its range.
    pub fn prepare_rename(&mut self, path: &Path, line: usize, col16: usize) {
        self.request("textDocument/prepareRename", Self::pos(path, line, col16), Pending::PrepareRename(path.to_path_buf()));
    }
    pub fn document_symbols(&mut self, path: &Path) {
        self.request("textDocument/documentSymbol", json!({"textDocument": {"uri": path_to_uri(path)}}), Pending::Symbols(path.to_path_buf()));
    }

    /// Quick fixes and refactorings for a range, given the diagnostics that touch it.
    pub fn code_actions(&mut self, path: &Path, start: (usize, usize), end: (usize, usize), diagnostics: Value, silent: bool) {
        let p = json!({
            "textDocument": {"uri": path_to_uri(path)},
            "range": {"start": {"line": start.0, "character": start.1}, "end": {"line": end.0, "character": end.1}},
            "context": {"diagnostics": diagnostics}
        });
        self.request("textDocument/codeAction", p, Pending::CodeActions(path.to_path_buf(), silent));
    }
    /// Fills in the edit of an action that came without one.
    pub fn resolve_code_action(&mut self, raw: &Value) {
        self.request("codeAction/resolve", raw.clone(), Pending::Resolve);
    }
    pub fn execute_command(&mut self, cmd: &Value) {
        let p = json!({"command": cmd["command"], "arguments": cmd.get("arguments").cloned().unwrap_or(json!([]))});
        self.request("workspace/executeCommand", p, Pending::Command);
    }
    pub fn signature_help(&mut self, path: &Path, line: usize, col16: usize) {
        self.request("textDocument/signatureHelp", Self::pos(path, line, col16), Pending::Signature);
    }
    /// Hints for lines `first..=last`; `last_len16` is the UTF-16 length of line `last` (the
    /// range must end inside the document, or servers reject it).
    pub fn inlay_hints(&mut self, path: &Path, first: usize, last: usize, last_len16: usize) {
        let p = json!({"textDocument": {"uri": path_to_uri(path)}, "range": {"start": {"line": first, "character": 0}, "end": {"line": last, "character": last_len16}}});
        self.request("textDocument/inlayHint", p, Pending::Inlay(path.to_path_buf()));
    }
    pub fn document_highlight(&mut self, path: &Path, line: usize, col16: usize) {
        self.request("textDocument/documentHighlight", Self::pos(path, line, col16), Pending::Highlight(path.to_path_buf()));
    }
    /// True if the server checks a position before renaming (`renameProvider.prepareProvider`).
    pub fn supports_prepare_rename(&self) -> bool {
        self.capabilities["renameProvider"]["prepareProvider"] == Value::Bool(true)
    }

    /// True if the server said it supports `cap` (a key of its capabilities).
    pub fn supports(&self, cap: &str) -> bool {
        let v = &self.capabilities[cap];
        !(v.is_null() || *v == Value::Bool(false))
    }

    pub fn shutdown(&mut self) {
        if self.initialized {
            self.request_raw("shutdown", Value::Null, Pending::Shutdown);
        }
    }

    /// Drains messages from the server and turns them into events.
    pub fn poll(&mut self) -> Vec<LspEvent> {
        let mut out = Vec::new();
        while let Ok(m) = self.proc.rx.try_recv() {
            match m {
                Incoming::Exited => {
                    self.alive = false;
                    out.push(LspEvent::Exited(self.server_name.clone()));
                }
                Incoming::Stderr(s) => out.push(LspEvent::Log(format!("[{}] {s}", self.server_name))),
                Incoming::Message(v) => self.handle(v, &mut out),
            }
        }
        out
    }

    fn handle(&mut self, v: Value, out: &mut Vec<LspEvent>) {
        let method = v["method"].as_str().map(String::from);
        let id = v.get("id").cloned();
        match (method, id) {
            // Request from the server: answer so it never waits.
            (Some(m), Some(id)) => {
                let result = match m.as_str() {
                    "workspace/applyEdit" => {
                        out.push(LspEvent::WorkspaceEdit(workspace_edit(&v["params"]["edit"]), workspace_renames(&v["params"]["edit"])));
                        json!({"applied": true})
                    }
                    "workspace/configuration" => {
                        let n = v["params"]["items"].as_array().map(|a| a.len()).unwrap_or(0);
                        Value::Array(vec![Value::Null; n])
                    }
                    "workspace/workspaceFolders" => Value::Array(vec![]),
                    "workspace/semanticTokens/refresh" | "workspace/inlayHint/refresh" | "workspace/codeLens/refresh" => {
                        out.push(LspEvent::Refresh);
                        Value::Null
                    }
                    _ => Value::Null,
                };
                let _ = self.proc.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            (Some(m), None) => match m.as_str() {
                "textDocument/publishDiagnostics" => {
                    let p = &v["params"];
                    let path = uri_to_path(p["uri"].as_str().unwrap_or(""));
                    let diagnostics = p["diagnostics"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|d| Diagnostic {
                                    range: range(&d["range"]),
                                    severity: match d["severity"].as_u64() {
                                        Some(2) => Severity::Warning,
                                        Some(3) => Severity::Information,
                                        Some(4) => Severity::Hint,
                                        _ => Severity::Error,
                                    },
                                    message: d["message"].as_str().unwrap_or("").to_string(),
                                    source: d["source"].as_str().unwrap_or("").to_string(),
                                    code: match &d["code"] {
                                        Value::String(s) => s.clone(),
                                        Value::Number(n) => n.to_string(),
                                        _ => String::new(),
                                    },
                                    raw: d.clone(),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    out.push(LspEvent::Diagnostics { path, diagnostics });
                }
                "window/logMessage" | "window/showMessage" => {
                    out.push(LspEvent::Log(format!("[{}] {}", self.server_name, v["params"]["message"].as_str().unwrap_or(""))))
                }
                "$/progress" => {
                    let val = &v["params"]["value"];
                    let t = [val["title"].as_str(), val["message"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" ");
                    if val["kind"] == "end" {
                        out.push(LspEvent::Progress(String::new()));
                    } else if !t.is_empty() {
                        out.push(LspEvent::Progress(t));
                    }
                }
                _ => {}
            },
            (None, Some(id)) => {
                let Some(id) = id.as_i64() else { return };
                let Some(p) = self.pending.remove(&id) else { return };
                let r = &v["result"];
                if let Some(err) = v.get("error") {
                    out.push(LspEvent::Log(format!("[{}] error: {}", self.server_name, err["message"].as_str().unwrap_or(""))));
                    // A save may be waiting for the format; a list, for its rows.
                    match p {
                        Pending::Format(path) => out.push(LspEvent::Edits { path, edits: Vec::new() }),
                        Pending::WorkspaceSymbols(query) => out.push(LspEvent::WorkspaceSymbols { query, symbols: Vec::new() }),
                        _ => {}
                    }
                    return;
                }
                match p {
                    Pending::Initialize => {
                        self.capabilities = r["capabilities"].clone();
                        self.initialized = true;
                        let _ = self.proc.send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
                        for m in std::mem::take(&mut self.queue) {
                            let _ = self.proc.send(&m);
                        }
                        let name = r["serverInfo"]["name"].as_str().unwrap_or(&self.server_name).to_string();
                        out.push(LspEvent::Ready { server: name });
                    }
                    Pending::Hover(path) => {
                        let text = parse_markup(&r["contents"]);
                        out.push(LspEvent::Hover { path, text });
                    }
                    Pending::Completion(path) => {
                        let arr = if r.is_array() { r.clone() } else { r["items"].clone() };
                        let items = arr
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .map(|it| {
                                        let label = it["label"].as_str().unwrap_or("").to_string();
                                        let te = &it["textEdit"];
                                        let (insert_text, range_v) = if te.is_object() {
                                            let rr = if te.get("range").is_some() { &te["range"] } else { &te["replace"] };
                                            (te["newText"].as_str().unwrap_or(&label).to_string(), Some(range(rr)))
                                        } else {
                                            (it["insertText"].as_str().unwrap_or(&label).to_string(), None)
                                        };
                                        CompletionItem {
                                            kind: it["kind"].as_u64().unwrap_or(1),
                                            detail: it["detail"].as_str().unwrap_or("").to_string(),
                                            sort_text: it["sortText"].as_str().unwrap_or(&label).to_string(),
                                            filter_text: it["filterText"].as_str().unwrap_or(&label).to_string(),
                                            insert_text,
                                            range: range_v,
                                            snippet: it["insertTextFormat"].as_u64() == Some(2),
                                            label,
                                            doc: parse_markup(&it["documentation"]),
                                            extra: text_edits(&it["additionalTextEdits"]),
                                            raw: it.clone(),
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        out.push(LspEvent::Completion { path, items });
                    }
                    Pending::Definition => out.push(LspEvent::Definition(locations(r))),
                    Pending::Peek => out.push(LspEvent::Peek(locations(r))),
                    Pending::WorkspaceSymbols(query) => {
                        let symbols = r
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|s| {
                                Some(WorkspaceSymbol {
                                    name: s["name"].as_str()?.to_string(),
                                    container: s["containerName"].as_str().unwrap_or("").to_string(),
                                    kind: s["kind"].as_u64().unwrap_or(0),
                                    at: locations(&s["location"]).pop()?,
                                })
                            })
                            .collect();
                        out.push(LspEvent::WorkspaceSymbols { query, symbols });
                    }
                    Pending::SemanticTokens(path) => {
                        let tokens = semantic_tokens(&r["data"], &self.capabilities["semanticTokensProvider"]["legend"]);
                        out.push(LspEvent::SemanticTokens { path, tokens });
                    }
                    Pending::SourceActions => out.push(LspEvent::SourceActions(r.as_array().into_iter().flatten().map(code_action).collect())),
                    Pending::ResolveCompletion(label) => out.push(LspEvent::ResolvedCompletion {
                        label,
                        detail: r["detail"].as_str().unwrap_or("").to_string(),
                        doc: parse_markup(&r["documentation"]),
                        extra: text_edits(&r["additionalTextEdits"]),
                    }),
                    Pending::PrepareCalls(incoming) => match r.get(0) {
                        Some(item) => {
                            let method = if incoming { "callHierarchy/incomingCalls" } else { "callHierarchy/outgoingCalls" };
                            self.request(method, json!({"item": item}), Pending::Calls(incoming));
                        }
                        None => out.push(LspEvent::References(Vec::new())),
                    },
                    Pending::Calls(incoming) => {
                        let list = r
                            .as_array()
                            .into_iter()
                            .flatten()
                            .flat_map(|c| {
                                // Callers are shown at each call; what is called, where it is defined.
                                let item = &c[if incoming { "from" } else { "to" }];
                                let path = uri_to_path(item["uri"].as_str().unwrap_or(""));
                                let at = |r: &Value| Location { path: path.clone(), range: range(r) };
                                match incoming {
                                    true => c["fromRanges"].as_array().into_iter().flatten().map(at).collect::<Vec<_>>(),
                                    false => vec![at(&item["selectionRange"])],
                                }
                            })
                            .collect();
                        out.push(LspEvent::References(list));
                    }
                    Pending::References => out.push(LspEvent::References(locations(r))),
                    Pending::Format(path) => out.push(LspEvent::Edits { path, edits: text_edits(r) }),
                    Pending::Rename => out.push(LspEvent::RenameEdit(workspace_edit(r), workspace_renames(r))),
                    Pending::PrepareRename(path) => out.push(LspEvent::PrepareRename { path, result: prepare_rename(r) }),
                    Pending::CodeActions(path, silent) => {
                        let actions = r.as_array().map(|a| a.iter().map(code_action).collect()).unwrap_or_default();
                        out.push(LspEvent::CodeActions { path, actions, silent });
                    }
                    Pending::Resolve => out.push(LspEvent::ResolvedAction(code_action(r))),
                    Pending::Signature => out.push(LspEvent::SignatureHelp(signature_help(r))),
                    Pending::CodeLens(path) => {
                        let (ready, open): (Vec<&Value>, Vec<&Value>) = r.as_array().into_iter().flatten().partition(|l| l["command"].is_object());
                        out.push(LspEvent::CodeLenses { path: path.clone(), lenses: ready.into_iter().filter_map(code_lens).collect(), more: false });
                        if self.capabilities["codeLensProvider"]["resolveProvider"] == Value::Bool(true) {
                            for l in open.into_iter().take(200) {
                                self.request("codeLens/resolve", l.clone(), Pending::ResolveLens(path.clone()));
                            }
                        }
                    }
                    Pending::ResolveLens(path) => out.push(LspEvent::CodeLenses { path, lenses: code_lens(r).into_iter().collect(), more: true }),
                    Pending::Inlay(path) => out.push(LspEvent::InlayHints { path, hints: inlay_hints(r) }),
                    Pending::Highlight(path) => {
                        let ranges = r.as_array().map(|a| a.iter().map(|h| range(&h["range"])).collect()).unwrap_or_default();
                        out.push(LspEvent::Highlights { path, ranges });
                    }
                    Pending::Command => {}
                    Pending::Symbols(path) => {
                        let mut symbols = Vec::new();
                        fn walk(a: &Value, d: usize, out: &mut Vec<Symbol>) {
                            for s in a.as_array().into_iter().flatten() {
                                let r = if s.get("selectionRange").is_some() { &s["selectionRange"] } else { &s["location"]["range"] };
                                out.push(Symbol {
                                    name: s["name"].as_str().unwrap_or("").into(),
                                    kind: s["kind"].as_u64().unwrap_or(0),
                                    range: range(r),
                                    depth: d,
                                });
                                walk(&s["children"], d + 1, out);
                            }
                        }
                        walk(r, 0, &mut symbols);
                        out.push(LspEvent::Symbols { path, symbols });
                    }
                    Pending::Shutdown => {
                        let _ = self.proc.send(&json!({"jsonrpc": "2.0", "method": "exit"}));
                    }
                }
            }
            _ => {}
        }
    }
}

/// VS Code's completion item kinds, as short labels for the suggest list.
pub fn completion_kind_label(kind: u64) -> &'static str {
    match kind {
        2 => "method",
        3 => "fn",
        4 => "ctor",
        5 => "field",
        6 => "var",
        7 => "class",
        8 => "interface",
        9 => "module",
        10 => "property",
        13 => "enum",
        14 => "keyword",
        15 => "snippet",
        20 => "member",
        21 => "const",
        22 => "struct",
        _ => "text",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_rename_shapes() {
        let r = json!({"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 9}});
        assert_eq!(prepare_rename(&r).map(|(r, p)| (r.start, r.end, p)), Some(((2, 4), (2, 9), None)));
        let r = json!({"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}}, "placeholder": "abc"});
        assert_eq!(prepare_rename(&r).map(|(r, p)| (r.start, p)), Some(((1, 0), Some("abc".into()))));
        assert_eq!(prepare_rename(&json!({"defaultBehavior": true})).map(|(r, _)| r.start.0), Some(usize::MAX));
        assert!(prepare_rename(&Value::Null).is_none());
    }

    #[test]
    fn parses_signature_help_and_actions() {
        let r =
            json!({"signatures": [{"label": "fn add(a: i32, b: i32) -> i32", "parameters": [{"label": "a: i32"}, {"label": "b: i32"}]}], "activeParameter": 1});
        let s = signature_help(&r).unwrap();
        assert_eq!(&s.label[s.active.unwrap().0..s.active.unwrap().1], "b: i32");
        let a = code_action(
            &json!({"title": "Import", "kind": "quickfix", "isPreferred": true, "edit": {"changes": {"file:///tmp/a.rs": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "use x;\n"}]}}}),
        );
        assert!(a.preferred);
        assert_eq!(a.edit.len(), 1);
        assert!(a.command.is_none());
        let c = code_action(&json!({"title": "Run", "command": "rust-analyzer.run"}));
        assert!(c.command.is_some());
        let h = inlay_hints(&json!([{"position": {"line": 2, "character": 5}, "label": [{"value": ": "}, {"value": "i32"}]}]));
        assert_eq!(h[0].label, ": i32");
    }

    #[test]
    fn semantic_tokens_are_relative() {
        let legend = json!({"tokenTypes": ["type", "function"], "tokenModifiers": ["static", "readonly"]});
        let t = semantic_tokens(&json!([2, 5, 3, 1, 0, 0, 4, 2, 0, 2, 1, 1, 1, 1, 3]), &legend);
        let seen: Vec<_> = t.iter().map(|t| (t.line, t.start16, t.len16, t.kind.as_str(), t.modifiers.join(","))).collect();
        assert_eq!(seen, [(2, 5, 3, "function", "".into()), (2, 9, 2, "type", "readonly".into()), (3, 1, 1, "function", "static,readonly".into())]);
    }

    #[test]
    fn workspace_edit_with_a_file_rename() {
        let r = json!({"documentChanges": [
            {"textDocument": {"uri": "file:///p/src/lib.rs", "version": 1}, "edits": [{"range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 7}}, "newText": "novo"}]},
            {"kind": "rename", "oldUri": "file:///p/src/velho.rs", "newUri": "file:///p/src/novo.rs"}
        ]});
        assert_eq!(workspace_edit(&r).len(), 1);
        let rn = workspace_renames(&r);
        assert_eq!(rn.len(), 1);
        assert!(rn[0].0.ends_with("velho.rs") && rn[0].1.ends_with("novo.rs"));
        assert!(workspace_renames(&json!({"changes": {}})).is_empty());
    }
}
