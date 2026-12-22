// Open RustIDE extension host.
//
// Runs extension code (package.json "main") in Node, apart from the editor, and gives it the
// `vscode` API. Talks to the editor over stdin/stdout with `Content-Length` framed JSON, like a
// language server. Values and enums of the API are in `types.js`; this file has the parts that
// reach the editor. Anything of the API not implemented is reported once in the output instead
// of failing silently.
'use strict';

const Module = require('module');
const path = require('path');
const fs = require('fs');
const crypto = require('crypto');
const { types, plainSnippet, CancellationTokenNone, setErrorHandler } = require('./types.js');
const { Disposable, EventEmitter, Uri, Position, Range, Selection, SnippetString, Diagnostic, Location, FileSystemError, FileType, CancellationTokenSource } = types;

// ---- transport -----------------------------------------------------------------------------

let buffer = Buffer.alloc(0);
let nextId = 1;
const pending = new Map();

function send(msg) {
  const body = Buffer.from(JSON.stringify(msg), 'utf8');
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}
function notify(method, params) {
  send({ jsonrpc: '2.0', method, params });
}
function request(method, params) {
  const id = nextId++;
  send({ jsonrpc: '2.0', id, method, params });
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
}
function log(text) {
  notify('log', { text: String(text) });
}
function logError(e) {
  if (e instanceof types.CancellationError) return;
  log(e && e.stack ? e.stack : String(e));
}
setErrorHandler(logError);
const saidOnce = new Set();
function logOnce(text) {
  if (saidOnce.has(text)) return;
  saidOnce.add(text);
  log(text);
}

process.stdin.on('data', (chunk) => {
  buffer = Buffer.concat([buffer, chunk]);
  for (;;) {
    const sep = buffer.indexOf('\r\n\r\n');
    if (sep < 0) return;
    const m = /content-length:\s*(\d+)/i.exec(buffer.slice(0, sep).toString('ascii'));
    if (!m) {
      buffer = buffer.slice(sep + 4);
      continue;
    }
    const len = Number(m[1]);
    if (buffer.length < sep + 4 + len) return;
    const body = buffer.slice(sep + 4, sep + 4 + len).toString('utf8');
    buffer = buffer.slice(sep + 4 + len);
    let msg;
    try {
      msg = JSON.parse(body);
    } catch (e) {
      log(`bad message: ${e}`);
      continue;
    }
    handle(msg).catch(logError);
  }
});
process.stdin.on('end', () => process.exit(0));
// One extension's stray error must not take the others down.
process.on('uncaughtException', logError);
process.on('unhandledRejection', logError);

// Extension code must never print on stdout: that is the protocol channel.
const printed = (a) => a.map((x) => (typeof x === 'string' ? x : x instanceof Error ? x.stack : require('util').inspect(x))).join(' ');
console.log = (...a) => log(printed(a));
console.info = console.debug = console.log;
console.warn = (...a) => log('[aviso] ' + printed(a));
console.error = (...a) => log('[erro] ' + printed(a));

const state = {
  workspaceFolders: [],
  settings: {}, // everything merged: defaults, user, workspace
  user: {},
  workspace: {},
  extensions: new Map(), // lower-case id -> { id, path, main, activationEvents, packageJSON, exports, active }
  trees: new Map(), // view id -> { provider, elements: handle -> { element, item } }
  webviews: new Map(), // id -> { panel, received, disposed }
  webviewBase: 'http://rustide.localhost/', // where the editor serves local files to web views
  commands: new Map(), // command -> handler
  statusSeq: 0,
  storage: null, // folder for what extensions keep between runs
  language: 'pt-br',
  dark: true,
};

// ---- text documents ------------------------------------------------------------------------
// The editor names a document by its path on disk, or `untitled:...` for one not saved yet.

const WIN = process.platform === 'win32';
const isUriText = (p) => /^[a-z][\w+.-]+:/i.test(p);
const keyOf = (p) => (isUriText(p) ? p : WIN ? path.resolve(p).toLowerCase() : path.resolve(p));
const uriOfWire = (p) => (isUriText(p) ? Uri.parse(p) : Uri.file(p));
// The editor compares paths with the drive letter in upper case.
const wirePath = (uri) => (uri.scheme === 'file' ? uri.fsPath.replace(/^[a-z]:/, (d) => d.toUpperCase()) : uri.toString(true));

function wirePos(p) {
  return { line: p.line, character: p.character };
}
function wireRange(r) {
  return { start: wirePos(r.start), end: wirePos(r.end) };
}
function toRange(r) {
  return new Range(r.start.line, r.start.character, r.end.line, r.end.character);
}
function wireEdit(e) {
  return { path: wirePath(e.uri), range: wireRange(e.range), newText: e.newText };
}

const DEFAULT_WORD = /(-?\d*\.\d\w*)|([^`~!@#%^&*()\-=+[{\]}\\|;:'",.<>/?\s]+)/g;
const wordPatterns = new Map(); // language id -> RegExp

class TextDocument {
  constructor(uri, languageId, version, text, eol) {
    this.uri = uri;
    this.languageId = languageId;
    this.isClosed = false;
    this.isDirty = false;
    this.eol = eol || 1;
    this._set(version, text);
  }
  get fileName() {
    return this.uri.scheme === 'file' ? this.uri.fsPath : this.uri.path;
  }
  get isUntitled() {
    return this.uri.scheme === 'untitled';
  }
  get encoding() {
    return 'utf8';
  }
  _set(version, text) {
    this.version = version;
    this._text = text;
    this._lines = text.split('\n');
    this._starts = null;
  }
  get lineCount() {
    return this._lines.length;
  }
  getText(range) {
    if (!range) return this._text;
    return this._text.slice(this.offsetAt(range.start), this.offsetAt(range.end));
  }
  lineAt(l) {
    const line = typeof l === 'number' ? l : l.line;
    if (line < 0 || line >= this._lines.length) throw new Error('Illegal value for `line`');
    const text = this._lines[line];
    const ws = /\S/.exec(text);
    return {
      lineNumber: line,
      text,
      range: new Range(line, 0, line, text.length),
      rangeIncludingLineBreak: line + 1 < this._lines.length ? new Range(line, 0, line + 1, 0) : new Range(line, 0, line, text.length),
      firstNonWhitespaceCharacterIndex: ws ? ws.index : text.length,
      isEmptyOrWhitespace: !ws,
    };
  }
  _lineStarts() {
    if (!this._starts) {
      let at = 0;
      this._starts = this._lines.map((l) => {
        const s = at;
        at += l.length + 1;
        return s;
      });
    }
    return this._starts;
  }
  offsetAt(p) {
    const { line, character } = this.validatePosition(p);
    return this._lineStarts()[line] + character;
  }
  positionAt(offset) {
    const o = Math.max(0, Math.min(Math.floor(offset), this._text.length));
    const starts = this._lineStarts();
    let [a, b] = [0, starts.length - 1];
    while (a < b) {
      const mid = (a + b + 1) >> 1;
      if (starts[mid] <= o) a = mid;
      else b = mid - 1;
    }
    return new Position(a, o - starts[a]);
  }
  validateRange(r) {
    return new Range(this.validatePosition(r.start), this.validatePosition(r.end));
  }
  validatePosition(p) {
    if (p.line < 0) return new Position(0, 0);
    if (p.line >= this._lines.length) return new Position(this._lines.length - 1, this._lines[this._lines.length - 1].length);
    return new Position(p.line, Math.max(0, Math.min(p.character, this._lines[p.line].length)));
  }
  getWordRangeAtPosition(p, re) {
    p = this.validatePosition(p);
    const text = this._lines[p.line];
    const word = re || wordPatterns.get(this.languageId) || DEFAULT_WORD;
    const rx = new RegExp(word.source, word.flags.includes('g') ? word.flags : word.flags + 'g');
    let m;
    while ((m = rx.exec(text))) {
      if (m.index > p.character) return undefined;
      if (m[0].length === 0) rx.lastIndex++;
      else if (p.character <= m.index + m[0].length) return new Range(p.line, m.index, p.line, m.index + m[0].length);
    }
    return undefined;
  }
  save() {
    return request('saveDocument', { path: wirePath(this.uri) }).then(Boolean);
  }
}

// What changed between two texts, as one replacement (what incremental sync needs).
function textChange(doc, next) {
  const old = doc._text;
  let a = 0;
  const max = Math.min(old.length, next.length);
  while (a < max && old.charCodeAt(a) === next.charCodeAt(a)) a++;
  let b = 0;
  while (b < max - a && old.charCodeAt(old.length - 1 - b) === next.charCodeAt(next.length - 1 - b)) b++;
  // Never cut a surrogate pair in half.
  const low = (c) => c >= 0xdc00 && c <= 0xdfff;
  if (a > 0 && (low(old.charCodeAt(a)) || low(next.charCodeAt(a)))) a--;
  if (b > 0 && low(old.charCodeAt(old.length - b))) b--;
  const end = old.length - b;
  return { range: new Range(doc.positionAt(a), doc.positionAt(end)), rangeOffset: a, rangeLength: end - a, text: next.slice(a, next.length - b) };
}

const documents = new Map(); // keyOf(path) -> TextDocument
const docEvents = {
  open: new EventEmitter(),
  close: new EventEmitter(),
  change: new EventEmitter(),
  save: new EventEmitter(),
  active: new EventEmitter(),
  visible: new EventEmitter(),
  selection: new EventEmitter(),
  scroll: new EventEmitter(),
};
const findDoc = (p) => (p ? documents.get(keyOf(p)) : undefined);
let activeEditor;
let visibleEditors = [];

// ---- editors and decorations ---------------------------------------------------------------

class TextEditor {
  constructor(doc) {
    this.document = doc;
    this._selections = [new Selection(0, 0, 0, 0)];
    this.visibleRanges = [new Range(0, 0, 0, 0)];
    this.options = { tabSize: 4, insertSpaces: true, cursorStyle: 1, lineNumbers: 1 };
    this.viewColumn = 1;
  }
  get selection() {
    return this._selections[0];
  }
  set selection(s) {
    this.selections = [s];
  }
  get selections() {
    return this._selections;
  }
  set selections(list) {
    this._selections = list.map((s) => new Selection(s.anchor, s.active));
    notify('setSelections', { path: wirePath(this.document.uri), selections: list.map((s) => ({ anchor: wirePos(s.anchor), active: wirePos(s.active) })) });
  }
  edit(cb) {
    const edits = [];
    const uri = this.document.uri;
    cb({
      replace: (where, text) => edits.push({ uri, range: where instanceof Position ? new Range(where, where) : where, newText: text }),
      insert: (pos, text) => edits.push({ uri, range: new Range(pos, pos), newText: text }),
      delete: (range) => edits.push({ uri, range, newText: '' }),
      setEndOfLine() {},
    });
    return edits.length ? request('applyEdit', { edits: edits.map(wireEdit) }).then(Boolean) : Promise.resolve(true);
  }
  insertSnippet(snippet, where) {
    const at = Array.isArray(where) ? where[0] : where || this.selection;
    const range = at instanceof Position ? new Range(at, at) : at;
    return request('insertSnippet', { path: wirePath(this.document.uri), range: wireRange(range), text: snippet.value }).then(Boolean);
  }
  revealRange(range, type = 0) {
    notify('revealRange', { path: wirePath(this.document.uri), line: range.start.line, type });
  }
  setDecorations(type, ranges) {
    // Kept to be sent again when the theme changes, with the colors for it.
    decorated.set(`${type.key} ${wirePath(this.document.uri)}`, () => this.document.isClosed || this.setDecorations(type, ranges));
    const wire = [];
    for (const r of ranges || []) {
      const range = r.range || r;
      const own = r.renderOptions ? decorationStyle(r.renderOptions) : {};
      wire.push({ range: wireRange(range), hover: text(r.hoverMessage), before: own.before, after: own.after });
    }
    notify('decorations', { path: wirePath(this.document.uri), key: type.key, style: decorationStyle(type._options), ranges: wire });
  }
  show(column) {
    windowApi.showTextDocument(this.document, column);
  }
  hide() {
    notify('closeEditor', { path: wirePath(this.document.uri) });
  }
}

const cssColor = (c) => (c && typeof c === 'object' ? { theme: c.id } : c || undefined);
// What the editor draws of a decoration; the light or dark variant is chosen here.
function decorationStyle(o) {
  const s = { ...o, ...((state.dark ? o.dark : o.light) || {}) };
  const attachment = (a) => {
    if (!a) return undefined;
    const v = { ...a, ...((state.dark ? a.dark : a.light) || {}) };
    if (!v.contentText) return undefined;
    return { text: String(v.contentText), color: cssColor(v.color), background: cssColor(v.backgroundColor), italic: /italic/.test(v.fontStyle || ''), margin: Boolean(v.margin) };
  };
  return {
    background: cssColor(s.backgroundColor),
    color: cssColor(s.color),
    border: s.border || s.borderWidth || s.outline ? cssColor(s.borderColor) || cssColor(s.outlineColor) || (/(#[0-9a-f]{3,8}|rgba?\([^)]*\))/i.exec(s.border || s.outline || '') || [])[1] || 'currentColor' : undefined,
    // `border-width: 0 0 2px 0` is how extensions underline.
    underline: /underline/.test(s.textDecoration || '') || /^0(px)? 0(px)? [1-9]/.test(s.borderWidth || ''),
    strike: /line-through/.test(s.textDecoration || ''),
    italic: /italic/.test(s.fontStyle || ''),
    opacity: s.opacity === undefined ? undefined : Number(s.opacity),
    wholeLine: Boolean(s.isWholeLine),
    ruler: cssColor(s.overviewRulerColor),
    before: attachment(s.before),
    after: attachment(s.after),
    gutter: s.gutterIconPath ? (typeof s.gutterIconPath === 'string' ? s.gutterIconPath : s.gutterIconPath.fsPath) : undefined,
  };
}

let decorationSeq = 0;
const decorated = new Map();
function createTextEditorDecorationType(options = {}) {
  const key = `deco${++decorationSeq}`;
  return {
    key,
    _options: options,
    dispose() {
      for (const k of [...decorated.keys()]) if (k.startsWith(key + ' ')) decorated.delete(k);
      notify('decorations', { key, remove: true });
    },
  };
}

// ---- diagnostics ---------------------------------------------------------------------------

let diagSeq = 0;
const collections = new Set();
const diagEvent = new EventEmitter();
function createDiagnosticCollection(name) {
  const owner = name || `diagnosticos${++diagSeq}`;
  const byUri = new Map(); // uri text -> [uri, list]
  const push = (uri, list) => {
    if (uri.scheme === 'file' || uri.scheme === 'untitled') {
      notify('diagnostics', {
        owner,
        path: wirePath(uri),
        items: list.map((d) => ({
          range: wireRange(d.range),
          message: String(d.message),
          severity: d.severity ?? 0,
          source: d.source || owner,
          code: d.code === undefined || d.code === null ? '' : String(typeof d.code === 'object' ? d.code.value : d.code),
        })),
      });
    }
    diagEvent.fire({ uris: [uri] });
  };
  const col = {
    name: owner,
    set(uri, list) {
      if (!uri) return col.clear();
      const entries = Array.isArray(uri) ? uri : [[uri, list]];
      const merged = new Map();
      for (const [u, l] of entries) {
        const k = u.toString();
        // Several entries for one file add up; `undefined` clears what came before.
        merged.set(k, [u, l ? [...(merged.has(k) ? merged.get(k)[1] : []), ...l] : []]);
      }
      for (const [k, [u, l]] of merged) {
        if (l.length) byUri.set(k, [u, l]);
        else if (!byUri.delete(k)) continue;
        push(u, l);
      }
    },
    delete(uri) {
      if (byUri.delete(uri.toString())) push(uri, []);
    },
    clear() {
      const all = [...byUri.values()];
      byUri.clear();
      for (const [u] of all) push(u, []);
    },
    get: (uri) => (byUri.get(uri.toString()) || [])[1],
    has: (uri) => byUri.has(uri.toString()),
    forEach(cb, thisArg) {
      for (const [u, l] of byUri.values()) cb.call(thisArg, u, l, col);
    },
    [Symbol.iterator]: () => byUri.values(),
    dispose() {
      col.clear();
      collections.delete(col);
    },
  };
  collections.add(col);
  return col;
}
function getDiagnostics(uri) {
  if (uri) return [...collections].flatMap((c) => c.get(uri) || []);
  const all = new Map();
  for (const c of collections) c.forEach((u, l) => all.set(u.toString(), [u, [...(all.has(u.toString()) ? all.get(u.toString())[1] : []), ...l]]));
  return [...all.values()];
}

// ---- language features ---------------------------------------------------------------------

const providers = {};
function selectorScore(selector, doc) {
  const list = Array.isArray(selector) ? selector : [selector];
  let best = 0;
  for (const s of list) {
    if (!s) continue;
    if (typeof s === 'string') {
      best = Math.max(best, s === '*' ? 5 : s === doc.languageId ? 10 : 0);
      continue;
    }
    if (s.language && s.language !== doc.languageId && s.language !== '*') continue;
    if (s.scheme && s.scheme !== doc.uri.scheme && s.scheme !== '*') continue;
    if (s.pattern) {
      const g = globOf(s.pattern);
      const file = doc.uri.fsPath;
      const rel = g.base ? path.relative(g.base, file) : null;
      const hit = g.base ? !rel.startsWith('..') && g.re.test(rel.split(path.sep).join('/')) : g.re.test(file.split(path.sep).join('/')) || globMatches(g, file);
      if (!hit) continue;
    }
    best = Math.max(best, s.language === '*' ? 5 : 10);
  }
  return best;
}
function register(kind, selector, provider, extra) {
  const entry = { selector, provider, extra };
  // The first of a kind: the editor starts asking for it.
  if (!providers[kind]) notify('provider', { kind });
  (providers[kind] = providers[kind] || []).push(entry);
  return new Disposable(() => {
    const i = providers[kind].indexOf(entry);
    if (i >= 0) providers[kind].splice(i, 1);
  });
}
const matchingProviders = (kind, doc) =>
  (providers[kind] || [])
    .map((e) => [selectorScore(e.selector, doc), e])
    .filter((x) => x[0] > 0)
    .sort((a, b) => b[0] - a[0])
    .map((x) => x[1]);

// Calls every matching provider and joins the answers; one failing does not stop the others.
async function askAll(kind, doc, call) {
  const answers = await Promise.all(
    matchingProviders(kind, doc).map(async ({ provider, extra }) => {
      try {
        return await call(provider, extra);
      } catch (e) {
        logError(e);
        return undefined;
      }
    }),
  );
  return answers.filter((a) => a !== undefined && a !== null);
}
// The first provider that has an answer.
async function askFirst(kind, doc, call) {
  for (const { provider, extra } of matchingProviders(kind, doc)) {
    try {
      const r = await call(provider, extra);
      if (r !== undefined && r !== null && !(Array.isArray(r) && r.length === 0)) return r;
    } catch (e) {
      logError(e);
    }
  }
  return undefined;
}
// Features extensions may register that the editor has no place to show yet.
const unseen = (kind, name) => (selector, provider, ...extra) => {
  logOnce(`${name}: registrado, mas o editor ainda não mostra`);
  return register(kind, selector, provider, extra);
};

const languages = {
  registerCompletionItemProvider: (s, p, ...triggers) => {
    const languages = [].concat(s).map((x) => (typeof x === 'string' ? x : (x && x.language) || '*'));
    if (triggers.length) notify('completionTriggers', { languages, characters: triggers.flat() });
    return register('completion', s, p, triggers.flat());
  },
  registerHoverProvider: (s, p) => register('hover', s, p),
  registerDefinitionProvider: (s, p) => register('definition', s, p),
  registerDeclarationProvider: (s, p) => register('declaration', s, p),
  registerTypeDefinitionProvider: (s, p) => register('typeDefinition', s, p),
  registerImplementationProvider: (s, p) => register('implementation', s, p),
  registerReferenceProvider: (s, p) => register('references', s, p),
  registerDocumentSymbolProvider: (s, p) => register('symbols', s, p),
  registerDocumentFormattingEditProvider: (s, p) => register('formatting', s, p),
  registerDocumentRangeFormattingEditProvider: (s, p) => register('rangeFormatting', s, p),
  registerCodeActionsProvider: (s, p, meta) => register('codeAction', s, p, meta),
  registerRenameProvider: (s, p) => register('rename', s, p),
  registerSignatureHelpProvider: (s, p, ...rest) => register('signature', s, p, rest),
  registerDocumentHighlightProvider: (s, p) => register('highlight', s, p),
  registerInlayHintsProvider: (s, p) => {
    if (p.onDidChangeInlayHints) p.onDidChangeInlayHints(() => notify('refreshHints', {}));
    notify('refreshHints', {});
    return register('inlay', s, p);
  },
  registerWorkspaceSymbolProvider: (p) => register('workspaceSymbols', '*', p),
  registerCodeLensProvider: (s, p) => {
    if (p.onDidChangeCodeLenses) p.onDidChangeCodeLenses(() => notify('refreshLenses', {}));
    if (providers.codeLens) notify('refreshLenses', {});
    return register('codeLens', s, p);
  },
  registerFoldingRangeProvider: unseen('folding', 'FoldingRange'),
  registerDocumentLinkProvider: unseen('links', 'DocumentLink'),
  registerColorProvider: unseen('color', 'DocumentColor'),
  registerSelectionRangeProvider: unseen('selectionRange', 'SelectionRange'),
  registerLinkedEditingRangeProvider: unseen('linkedEditing', 'LinkedEditingRange'),
  registerOnTypeFormattingEditProvider: unseen('onTypeFormatting', 'OnTypeFormatting'),
  registerDocumentSemanticTokensProvider: (s, p, legend) => {
    if (p.onDidChangeSemanticTokens) p.onDidChangeSemanticTokens(() => notify('refreshTokens', {}));
    if (providers.semanticTokens) notify('refreshTokens', {});
    return register('semanticTokens', s, p, legend);
  },
  registerDocumentRangeSemanticTokensProvider: unseen('rangeSemanticTokens', 'SemanticTokens'),
  registerCallHierarchyProvider: unseen('callHierarchy', 'CallHierarchy'),
  registerTypeHierarchyProvider: unseen('typeHierarchy', 'TypeHierarchy'),
  registerEvaluatableExpressionProvider: unseen('evaluatable', 'EvaluatableExpression'),
  registerInlineValuesProvider: unseen('inlineValues', 'InlineValues'),
  registerInlineCompletionItemProvider: unseen('inlineCompletion', 'InlineCompletion'),
  registerDocumentDropEditProvider: unseen('drop', 'DocumentDropEdit'),
  registerDocumentPasteEditProvider: unseen('paste', 'DocumentPasteEdit'),
  setLanguageConfiguration(language, config) {
    if (config.wordPattern) wordPatterns.set(language, config.wordPattern);
    return new Disposable(() => wordPatterns.delete(language));
  },
  setTextDocumentLanguage(doc, languageId) {
    return request('setLanguage', { path: wirePath(doc.uri), languageId }).then(() => doc);
  },
  createLanguageStatusItem(id, selector) {
    // Shown as a status bar item while its text has something to say.
    const item = createStatusBarItem(2, 0);
    const v = { id, selector, name: undefined, severity: 0, text: '', detail: '', busy: false, command: undefined, accessibilityInformation: undefined, dispose: () => item.dispose() };
    return new Proxy(v, {
      set(t, k, val) {
        t[k] = val;
        item.text = t.text || '';
        item.tooltip = t.detail || '';
        item.command = t.command;
        if (item.text) item.show();
        else item.hide();
        return true;
      },
    });
  },
  match: (selector, doc) => selectorScore(selector, doc),
  getLanguages: () =>
    Promise.resolve([
      ...new Set(['plaintext', ...[...documents.values()].map((d) => d.languageId), ...[...state.extensions.values()].flatMap((e) => ((e.packageJSON.contributes || {}).languages || []).map((l) => l.id))]),
    ]),
  getDiagnostics,
  onDidChangeDiagnostics: diagEvent.event,
  createDiagnosticCollection,
};

function text(content) {
  if (!content) return '';
  if (Array.isArray(content)) return content.map(text).filter(Boolean).join('\n\n');
  if (typeof content === 'string') return content;
  // Pictures written into the text itself are not drawn.
  if (content.value !== undefined) return content.language ? '```' + content.language + '\n' + content.value + '\n```' : String(content.value).replace(/!\[[^\]]*\]\(data:[^)]*\)\s*/g, '');
  return '';
}
const NONE = CancellationTokenNone;

async function provideCompletion(doc, pos, trigger) {
  const context = trigger ? { triggerKind: 1, triggerCharacter: trigger } : { triggerKind: 0, triggerCharacter: undefined };
  const answers = await askAll('completion', doc, (p, triggers) =>
    trigger && !/[\w$]/.test(trigger) && !(triggers || []).includes(trigger) ? undefined : p.provideCompletionItems(doc, pos, NONE, context),
  );
  const out = [];
  for (const r of answers) {
    for (const it of Array.isArray(r) ? r : r.items || []) {
      const label = typeof it.label === 'string' ? it.label : it.label.label;
      const edit = it.textEdit;
      const insert = edit ? edit.newText : it.insertText === undefined ? label : it.insertText;
      const range = edit ? edit.range : it.range && (it.range.replacing || it.range.inserting ? it.range.inserting || it.range.replacing : it.range);
      out.push({
        label,
        kind: (it.kind ?? 0) + 1,
        detail: it.detail || (typeof it.label === 'object' && (it.label.description || it.label.detail)) || '',
        insertText: typeof insert === 'string' ? insert : insert.value,
        snippet: typeof insert !== 'string',
        range: range ? wireRange(range) : null,
        sortText: it.sortText || label,
        filterText: it.filterText || label,
      });
    }
  }
  return out;
}

const listOf = (r) => (!r ? [] : Array.isArray(r) ? r : [r]);
// Places in the shapes providers use: Location or LocationLink.
function wireLocations(answers) {
  const out = [];
  for (const l of answers.flatMap(listOf)) {
    const uri = l.targetUri || l.uri;
    const range = l.targetSelectionRange || l.targetRange || l.range;
    if (uri && range) out.push({ path: wirePath(uri), range: wireRange(range) });
  }
  return out;
}
const PLACES = { definition: 'provideDefinition', declaration: 'provideDeclaration', typeDefinition: 'provideTypeDefinition', implementation: 'provideImplementation' };
const providePlaces = (kind, doc, pos) => askAll(kind, doc, (p) => p[PLACES[kind]](doc, pos, NONE));
const provideReferences = (doc, pos) => askAll('references', doc, (p) => p.provideReferences(doc, pos, { includeDeclaration: true }, NONE));

// Document symbols as a flat list with depth. Providers answer with DocumentSymbol trees
// (`children`) or flat SymbolInformation (`location`); kinds are 0-based here, 1-based on the wire.
async function provideSymbols(doc) {
  const out = [];
  const walk = (list, depth) => {
    for (const x of list || []) {
      const range = x.selectionRange || x.range || (x.location && x.location.range);
      if (!range) continue;
      out.push({ name: String(x.name), kind: (x.kind ?? 0) + 1, range: wireRange(range), depth });
      walk(x.children, depth + 1);
    }
  };
  for (const r of await askAll('symbols', doc, (p) => p.provideDocumentSymbols(doc, NONE))) walk(r, 0);
  return out;
}

async function provideCodeActions(doc, range, diagnostics, silent) {
  const out = [];
  const context = { diagnostics, only: undefined, triggerKind: silent ? 2 : 1 };
  await askAll('codeAction', doc, async (provider) => {
    for (let a of (await provider.provideCodeActions(doc, range, context, NONE)) || []) {
      // A bare Command (title + command string) or a CodeAction (maybe resolved lazily).
      if (typeof a.command === 'string') {
        out.push({ title: a.title, kind: '', preferred: false, edits: [], command: { command: a.command, arguments: keepArgs(a.arguments) } });
        continue;
      }
      if (a.disabled) continue;
      if (!silent && !a.edit && !a.command && provider.resolveCodeAction) a = (await provider.resolveCodeAction(a, NONE)) || a;
      out.push({
        title: a.title,
        kind: a.kind ? a.kind.value : '',
        preferred: !!a.isPreferred,
        edits: a.edit ? a.edit._edits.map(wireEdit) : [],
        command: a.command ? { command: a.command.command, arguments: keepArgs(a.command.arguments) } : null,
      });
    }
  });
  return out;
}
// Command arguments may be live objects; the editor holds a ticket and hands it back.
const tickets = new Map();
let ticketSeq = 0;
function keepArgs(args) {
  if (!args || !args.length) return [];
  const id = `args${++ticketSeq}`;
  tickets.set(id, args);
  if (tickets.size > 2000) tickets.delete(tickets.keys().next().value);
  return [{ $ticket: id }];
}
function takeArgs(args) {
  return args.length === 1 && args[0] && args[0].$ticket ? tickets.get(args[0].$ticket) || [] : args;
}

async function prepareRename(doc, pos) {
  for (const { provider } of matchingProviders('rename', doc)) {
    try {
      if (!provider.prepareRename) {
        const r = doc.getWordRangeAtPosition(pos);
        return r ? { range: wireRange(r), placeholder: doc.getText(r) } : null;
      }
      const r = await provider.prepareRename(doc, pos, NONE);
      if (!r) return null;
      const range = r instanceof Range ? r : r.range;
      return { range: wireRange(range), placeholder: r.placeholder || doc.getText(range) };
    } catch (e) {
      // Throwing is how a provider says "this can't be renamed".
      return { error: e && e.message ? e.message : String(e) };
    }
  }
  return null;
}
async function provideRename(doc, pos, newName) {
  for (const { provider } of matchingProviders('rename', doc)) {
    try {
      const edit = await provider.provideRenameEdits(doc, pos, newName, NONE);
      if (edit) return edit._edits.map(wireEdit);
    } catch (e) {
      return { error: e && e.message ? e.message : String(e) };
    }
  }
  return [];
}

async function provideFormatting(doc, options) {
  const whole = new Range(0, 0, doc.lineCount - 1, doc.lineAt(doc.lineCount - 1).text.length);
  const edits =
    (await askFirst('formatting', doc, (p) => p.provideDocumentFormattingEdits(doc, options, NONE))) ||
    (await askFirst('rangeFormatting', doc, (p) => p.provideDocumentRangeFormattingEdits(doc, whole, options, NONE))) ||
    [];
  return edits;
}

async function provideHover(doc, pos) {
  const all = await askAll('hover', doc, (p) => p.provideHover(doc, pos, NONE));
  return all.flatMap((h) => h.contents.map(text)).filter(Boolean).join('\n\n');
}

async function provideSignature(doc, pos) {
  const context = { triggerKind: 1, isRetrigger: false, activeSignatureHelp: undefined, triggerCharacter: undefined };
  return askFirst('signature', doc, (p) => p.provideSignatureHelp(doc, pos, NONE, context));
}
// The shape a language server answers with, which the editor already reads.
function wireSignature(h) {
  if (!h || !h.signatures.length) return null;
  return {
    activeSignature: h.activeSignature || 0,
    activeParameter: h.activeParameter || 0,
    signatures: h.signatures.map((s) => ({
      label: s.label,
      documentation: text(s.documentation),
      activeParameter: s.activeParameter,
      parameters: (s.parameters || []).map((p) => ({ label: p.label, documentation: text(p.documentation) })),
    })),
  };
}

async function provideInlay(doc) {
  const whole = new Range(0, 0, doc.lineCount - 1, doc.lineAt(doc.lineCount - 1).text.length);
  const all = await askAll('inlay', doc, (p) => p.provideInlayHints(doc, whole, NONE));
  return all.flat().map((h) => ({
    line: h.position.line,
    character: h.position.character,
    label: typeof h.label === 'string' ? h.label : h.label.map((p) => p.value).join(''),
    padLeft: Boolean(h.paddingLeft),
    padRight: Boolean(h.paddingRight),
  }));
}

// ---- files ---------------------------------------------------------------------------------

// Globs as extensions write them (`**/*.ts`, `src/{a,b}/*.json`), matched on '/' paths.
const globCache = new Map();
function globToRegExp(glob) {
  if (globCache.has(glob)) return globCache.get(glob);
  let re = '';
  let depth = 0;
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i];
    if (c === '*' && glob[i + 1] === '*') {
      re += glob[i + 2] === '/' ? '(?:.*/)?' : '.*';
      i += glob[i + 2] === '/' ? 2 : 1;
    } else if (c === '*') re += '[^/]*';
    else if (c === '?') re += '[^/]';
    else if (c === '{') {
      re += '(?:';
      depth++;
    } else if (c === '}' && depth) {
      re += ')';
      depth--;
    } else if (c === ',' && depth) re += '|';
    else if (c === '[' && glob.indexOf(']', i) > i) {
      const end = glob.indexOf(']', i);
      re += '[' + glob.slice(i + 1, end).replace(/^!/, '^').replace(/\\/g, '\\\\') + ']';
      i = end;
    } else re += c.replace(/[.+^$()|[\]\\{}]/g, '\\$&');
  }
  const rx = new RegExp('^' + re + '$', WIN ? 'i' : '');
  globCache.set(glob, rx);
  return rx;
}

function globOf(pattern) {
  if (!pattern) return null;
  if (typeof pattern === 'string') return { base: null, re: globToRegExp(pattern) };
  const base = pattern.baseUri ? pattern.baseUri.fsPath : pattern.base && pattern.base.fsPath ? pattern.base.fsPath : pattern.base;
  return { base: base ? path.resolve(base) : null, re: globToRegExp(pattern.pattern) };
}

function globMatches(g, file) {
  const roots = g.base ? [g.base] : state.workspaceFolders;
  return roots.some((r) => {
    const rel = path.relative(r, file);
    return rel && !rel.startsWith('..') && !path.isAbsolute(rel) && g.re.test(rel.split(path.sep).join('/'));
  });
}

async function findFiles(include, exclude, maxResults, token = NONE) {
  const inc = globOf(include);
  const exc = exclude === undefined ? globOf('**/{node_modules,.git}/**') : globOf(exclude);
  const out = [];
  const roots = inc && inc.base ? [inc.base] : state.workspaceFolders;
  const walk = async (dir) => {
    let entries;
    try {
      entries = await fs.promises.readdir(dir, { withFileTypes: true });
    } catch (_) {
      return;
    }
    for (const e of entries) {
      if ((maxResults && out.length >= maxResults) || token.isCancellationRequested) return;
      const full = path.join(dir, e.name);
      if (e.isDirectory()) {
        if (e.name === '.git' || e.name === 'node_modules' || (exc && globMatches(exc, path.join(full, 'x')))) continue;
        await walk(full);
      } else if ((!inc || globMatches(inc, full)) && !(exc && globMatches(exc, full))) {
        out.push(Uri.file(full));
      }
    }
  };
  for (const r of roots) await walk(r);
  return out;
}

// Watches files with Node's recursive fs.watch; reports created, changed and deleted files.
// Watchers of one folder share it.
const roots = new Map(); // folder -> { watcher, listeners }
function watchRoot(root, listener) {
  let w = roots.get(root);
  if (!w) {
    w = { listeners: new Set(), watcher: null };
    const watcher = fs.watch(root, { recursive: true }, (_type, name) => {
      if (name) for (const l of [...w.listeners]) l(path.join(root, String(name)));
    });
    watcher.on('error', () => {});
    w.watcher = watcher;
    roots.set(root, w);
  }
  w.listeners.add(listener);
  return () => {
    w.listeners.delete(listener);
    if (!w.listeners.size) {
      w.watcher.close();
      roots.delete(root);
    }
  };
}
function createFileSystemWatcher(pattern, ignoreCreate, ignoreChange, ignoreDelete) {
  const g = globOf(pattern);
  const ev = { create: new EventEmitter(), change: new EventEmitter(), delete: new EventEmitter() };
  const known = new Set();
  const stops = [];
  const onFile = (full) => {
    if (g && !globMatches(g, full)) return;
    const uri = Uri.file(full);
    fs.stat(full, (err, st) => {
      if (err) {
        known.delete(full);
        if (!ignoreDelete) ev.delete.fire(uri);
      } else {
        const seen = known.has(full) || st.birthtimeMs < Date.now() - 2000;
        known.add(full);
        if (st.isDirectory() && seen) return;
        if (seen ? !ignoreChange : !ignoreCreate) (seen ? ev.change : ev.create).fire(uri);
      }
    });
  };
  for (const root of g && g.base ? [g.base] : state.workspaceFolders) {
    try {
      stops.push(watchRoot(root, onFile));
    } catch (e) {
      if (e.code !== 'ENOENT') log(`watcher: ${e && e.message ? e.message : e}`);
    }
  }
  return {
    ignoreCreateEvents: !!ignoreCreate,
    ignoreChangeEvents: !!ignoreChange,
    ignoreDeleteEvents: !!ignoreDelete,
    onDidCreate: ev.create.event,
    onDidChange: ev.change.event,
    onDidDelete: ev.delete.event,
    dispose() {
      stops.splice(0).forEach((s) => s());
    },
  };
}

// `workspace.fs`: the disk, or the provider an extension registered for the scheme.
const fsProviders = new Map(); // scheme -> provider
const contentProviders = new Map(); // scheme -> provider
const FS_ERRORS = { ENOENT: 'FileNotFound', EEXIST: 'FileExists', EPERM: 'NoPermissions', EACCES: 'NoPermissions', ENOTDIR: 'FileNotADirectory', EISDIR: 'FileIsADirectory', ENOTEMPTY: 'FileExists' };
async function disk(uri, call, own) {
  if (uri.scheme !== 'file') {
    const p = fsProviders.get(uri.scheme);
    if (!p) throw FileSystemError.Unavailable(`sem sistema de arquivos para '${uri.scheme}'`);
    return own(p);
  }
  try {
    return await call(uri.fsPath);
  } catch (e) {
    throw FS_ERRORS[e.code] ? new FileSystemError(uri, FS_ERRORS[e.code]) : e;
  }
}
const typeOfEntry = (s) => (s.isDirectory() ? FileType.Directory : s.isFile() ? FileType.File : 0) | (s.isSymbolicLink() ? FileType.SymbolicLink : 0);
const fsApi = {
  stat: (uri) => disk(uri, (p) => fs.promises.stat(p).then((s) => ({ type: typeOfEntry(s), size: s.size, mtime: s.mtimeMs, ctime: s.ctimeMs })), (f) => f.stat(uri)),
  readFile: (uri) => disk(uri, (p) => fs.promises.readFile(p).then((b) => new Uint8Array(b.buffer, b.byteOffset, b.byteLength)), (f) => f.readFile(uri)),
  writeFile: (uri, data) =>
    disk(uri, async (p) => {
      await fs.promises.mkdir(path.dirname(p), { recursive: true });
      await fs.promises.writeFile(p, data);
    }, (f) => f.writeFile(uri, data, { create: true, overwrite: true })),
  readDirectory: (uri) => disk(uri, (p) => fs.promises.readdir(p, { withFileTypes: true }).then((l) => l.map((e) => [e.name, typeOfEntry(e)])), (f) => f.readDirectory(uri)),
  createDirectory: (uri) => disk(uri, (p) => fs.promises.mkdir(p, { recursive: true }).then(() => {}), (f) => f.createDirectory(uri)),
  // With the trash asked for (the default of the API is not to), the editor does it.
  delete: (uri, o = {}) =>
    disk(uri, (p) => (o.useTrash ? request('trash', { path: wirePath(uri) }).then(() => {}) : fs.promises.rm(p, { recursive: Boolean(o.recursive) }).then(() => notify('moved', { from: wirePath(uri) }))), (f) => f.delete(uri, { recursive: Boolean(o.recursive) })),
  rename: (a, b, o = {}) =>
    disk(a, async (p) => {
      if (!o.overwrite && fs.existsSync(b.fsPath)) throw FileSystemError.FileExists(b);
      await fs.promises.rename(p, b.fsPath);
      notify('moved', { from: wirePath(a), to: wirePath(b) });
    }, (f) => f.rename(a, b, { overwrite: Boolean(o.overwrite) })),
  copy: (a, b, o = {}) => disk(a, (p) => fs.promises.cp(p, b.fsPath, { recursive: true, force: Boolean(o.overwrite), errorOnExist: !o.overwrite }), (f) => f.copy(a, b, { overwrite: Boolean(o.overwrite) })),
  isWritableFileSystem: (scheme) => (scheme === 'file' ? true : fsProviders.has(scheme) ? true : undefined),
};

const fileEvents = { create: new EventEmitter(), delete: new EventEmitter(), rename: new EventEmitter() };
async function applyWorkspaceEdit(edit) {
  try {
    for (const f of edit._files) {
      const o = f.options || {};
      if (f.type === 'create') {
        if (fs.existsSync(f.uri.fsPath) && !o.overwrite) {
          if (o.ignoreIfExists) continue;
          return false;
        }
        await fsApi.writeFile(f.uri, f.contents || new Uint8Array());
        fileEvents.create.fire({ files: [f.uri] });
      } else if (f.type === 'delete') {
        if (o.ignoreIfNotExists && !fs.existsSync(f.uri.fsPath)) continue;
        await fsApi.delete(f.uri, { recursive: o.recursive, useTrash: true });
        fileEvents.delete.fire({ files: [f.uri] });
      } else {
        await fsApi.rename(f.uri, f.to, { overwrite: o.overwrite });
        fileEvents.rename.fire({ files: [{ oldUri: f.uri, newUri: f.to }] });
      }
    }
  } catch (e) {
    logError(e);
    return false;
  }
  if (!edit._edits.length) return true;
  return request('applyEdit', { edits: edit._edits.map(wireEdit) }).then(Boolean);
}

async function openTextDocument(target) {
  if (!target || (typeof target === 'object' && !Uri.isUri(target))) {
    const o = target || {};
    const p = await request('newDocument', { text: o.content || '', languageId: o.language || 'plaintext' });
    return findDoc(p) || new TextDocument(uriOfWire(p), o.language || 'plaintext', 1, o.content || '');
  }
  const uri = typeof target === 'string' ? Uri.file(target) : target;
  const known = findDoc(wirePath(uri));
  if (known) return known;
  let content;
  if (contentProviders.has(uri.scheme)) content = String((await contentProviders.get(uri.scheme).provideTextDocumentContent(uri, NONE)) ?? '');
  else content = Buffer.from(await fsApi.readFile(uri)).toString('utf8');
  const doc = new TextDocument(uri, languageOf(uri), 1, content.replace(/^\uFEFF/, '').replace(/\r\n/g, '\n'), content.includes('\r\n') ? 2 : 1);
  // Open for the extension only, until some editor shows it.
  documents.set(keyOf(wirePath(uri)), doc);
  docEvents.open.fire(doc);
  return doc;
}
const LANGUAGE_BY_EXT = { js: 'javascript', mjs: 'javascript', cjs: 'javascript', ts: 'typescript', tsx: 'typescriptreact', jsx: 'javascriptreact', rs: 'rust', py: 'python', md: 'markdown', yml: 'yaml', yaml: 'yaml', htm: 'html', sh: 'shellscript', rb: 'ruby', cs: 'csharp', kt: 'kotlin', ps1: 'powershell', txt: 'plaintext', h: 'c', hpp: 'cpp', cc: 'cpp' };
function languageOf(uri) {
  const base = path.posix.basename(uri.path).toLowerCase();
  for (const e of state.extensions.values()) {
    for (const l of (e.packageJSON.contributes || {}).languages || []) {
      if ((l.filenames || []).some((f) => f.toLowerCase() === base) || (l.extensions || []).some((x) => base.endsWith(x.toLowerCase()))) return l.id;
    }
  }
  const ext = path.posix.extname(base).slice(1);
  return LANGUAGE_BY_EXT[ext] || ext || 'plaintext';
}

// ---- settings ------------------------------------------------------------------------------

const onDidChangeConfiguration = new EventEmitter();
let contributed = {}; // defaults from the `configuration` of every extension
function readContributed() {
  contributed = {};
  for (const e of state.extensions.values()) {
    const c = e.packageJSON.contributes || {};
    for (const part of [].concat(c.configuration || [])) {
      for (const [k, v] of Object.entries(part.properties || {})) {
        const byType = { boolean: false, string: '', array: [], object: {}, number: 0, integer: 0 };
        const type = Array.isArray(v.type) ? null : v.type;
        contributed[k] = v.default !== undefined ? v.default : type in byType ? byType[type] : null;
      }
    }
    Object.assign(contributed, c.configurationDefaults || {});
  }
}
const plainObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);
// The value of `key` in one layer: set directly, or the object its `key.*` settings make.
function layerValue(layer, key) {
  const own = layer[key];
  const prefix = key + '.';
  let tree;
  for (const k of Object.keys(layer)) {
    if (!k.startsWith(prefix)) continue;
    tree = tree || {};
    let at = tree;
    const parts = k.slice(prefix.length).split('.');
    parts.slice(0, -1).forEach((p) => (at = plainObject(at[p]) ? at[p] : (at[p] = {})));
    at[parts[parts.length - 1]] = layer[k];
  }
  if (tree) return plainObject(own) ? { ...own, ...tree } : tree;
  if (own !== undefined) return own;
  // `files.exclude.x`: inside a setting that is an object.
  const cut = key.lastIndexOf('.');
  if (cut > 0) {
    const parent = layer[key.slice(0, cut)];
    if (plainObject(parent) && key.slice(cut + 1) in parent) return parent[key.slice(cut + 1)];
  }
  return undefined;
}
const merge = (a, b) => {
  if (b === undefined) return a;
  if (!plainObject(a) || !plainObject(b)) return b;
  const out = { ...a };
  for (const k of Object.keys(b)) out[k] = merge(a[k], b[k]);
  return out;
};
const copyOf = (v) => (v !== null && typeof v === 'object' ? JSON.parse(JSON.stringify(v)) : v);

function configuration(section, scope) {
  const prefix = section ? section + '.' : '';
  let lang = scope && scope.languageId;
  if (!lang && scope && Uri.isUri(scope)) lang = (findDoc(wirePath(scope)) || {}).languageId;
  if (!lang && scope && scope.uri) lang = (findDoc(wirePath(scope.uri)) || {}).languageId;
  const inLang = (layer) => (lang && plainObject(layer[`[${lang}]`]) ? layer[`[${lang}]`] : {});
  const full = (key) => (key === undefined ? section || '' : prefix + key);
  const read = (key) => {
    const k = full(key);
    return [contributed, state.settings, inLang(contributed), inLang(state.user), inLang(state.workspace)].reduce((acc, layer) => merge(acc, layerValue(layer, k)), undefined);
  };
  const api = {
    get(key, def) {
      const v = read(key);
      return v === undefined || (v === null && def !== undefined) ? def : copyOf(v);
    },
    has: (key) => read(key) !== undefined,
    inspect(key) {
      const k = full(key);
      return {
        key: k,
        defaultValue: copyOf(layerValue(contributed, k)),
        globalValue: copyOf(layerValue(state.user, k)),
        workspaceValue: copyOf(layerValue(state.workspace, k)),
        workspaceFolderValue: undefined,
        globalLanguageValue: copyOf(layerValue(inLang(state.user), k)),
        workspaceLanguageValue: copyOf(layerValue(inLang(state.workspace), k)),
      };
    },
    update(key, value, target) {
      const workspace = target === false || target === 2 || target === 3 || (target === undefined && state.workspaceFolders.length > 0);
      return request('updateSetting', { key: full(key), value: value === undefined ? null : value, remove: value === undefined, workspace }).then(() => undefined);
    },
  };
  // Settings are also readable as properties: `getConfiguration('a').b`.
  const own = section ? read(undefined) : undefined;
  return plainObject(own) ? Object.assign(Object.create(null), copyOf(own), api) : api;
}

// ---- messages, choices and inputs ----------------------------------------------------------

function message(level) {
  return (content, ...items) => {
    let options = {};
    if (items.length && plainObject(items[0]) && !items[0].title) options = items.shift();
    items = items.flat().filter((i) => typeof i === 'string' || (i && i.title));
    const labels = items.map((i) => (typeof i === 'string' ? i : i.title));
    const body = options.detail ? `${content}\n${options.detail}` : String(content);
    if (labels.length === 0) {
      notify('showMessage', { level, text: body });
      return Promise.resolve(undefined);
    }
    return request('showMessage', { level, text: body, items: labels }).then((picked) => items.find((i) => (typeof i === 'string' ? i : i.title) === picked));
  };
}

// One box at the top of the window, as the command palette. `createQuickPick` and
// `createInputBox` drive it; `showQuickPick` and `showInputBox` are made of them.
let quickSeq = 0;
const quicks = new Map(); // id -> handlers for what happens in the box
const noIcons = (s) => String(s ?? '').replace(/\$\([\w~-]+\)\s*/g, '');
function quickBox(kind, fields) {
  const id = `q${++quickSeq}`;
  const ev = { accept: new EventEmitter(), hide: new EventEmitter(), value: new EventEmitter(), active: new EventEmitter(), selection: new EventEmitter(), button: new EventEmitter(), item: new EventEmitter() };
  let open = false;
  let queued = false;
  const state0 = { value: '', placeholder: undefined, title: undefined, step: undefined, totalSteps: undefined, enabled: true, busy: false, ignoreFocusOut: false, buttons: [], ...fields };
  const wire = () => ({
    id,
    kind,
    title: [state0.title, state0.step && state0.totalSteps ? `(${state0.step}/${state0.totalSteps})` : ''].filter(Boolean).join(' '),
    placeholder: state0.placeholder || state0.prompt || '',
    prompt: state0.prompt || '',
    value: state0.value || '',
    password: Boolean(state0.password),
    busy: Boolean(state0.busy),
    stays: Boolean(state0.ignoreFocusOut),
    message: noIcons(state0.validationMessage && state0.validationMessage.message !== undefined ? state0.validationMessage.message : state0.validationMessage),
    many: Boolean(state0.canSelectMany),
    // The list and the text only when the extension changed them: what is typed or marked
    // meanwhile stays.
    setValue: changed.has('value'),
    items: !changed.has('items') && !changed.has('selectedItems') ? undefined : (state0.items || []).map((i, index) => ({
      label: noIcons(i.label),
      detail: [i.description, i.detail].filter(Boolean).map(noIcons).join('  ·  '),
      picked: (state0.selectedItems || []).includes(i) || (state0.canSelectMany && Boolean(i.picked)),
      separator: i.kind === -1,
      always: Boolean(i.alwaysShow),
    })),
  });
  const changed = new Set(['value', 'items']);
  const take = () => {
    const w = wire();
    changed.clear();
    return w;
  };
  const push = () => {
    if (!open || queued) return;
    queued = true;
    setImmediate(() => {
      queued = false;
      if (open) notify('quickUpdate', take());
    });
  };
  const box = {
    show() {
      const was = open;
      open = true;
      quicks.set(id, on);
      if (was) push();
      else {
        changed.add('value').add('items');
        notify('quickOpen', take());
      }
    },
    hide() {
      if (!open) return;
      notify('quickClose', { id });
      on.hidden();
    },
    dispose() {
      box.hide();
      Object.values(ev).forEach((e) => e.dispose());
    },
    onDidAccept: ev.accept.event,
    onDidHide: ev.hide.event,
    onDidChangeValue: ev.value.event,
    onDidChangeActive: ev.active.event,
    onDidChangeSelection: ev.selection.event,
    onDidTriggerButton: ev.button.event,
    onDidTriggerItemButton: ev.item.event,
  };
  const on = {
    hidden() {
      if (!open) return;
      open = false;
      quicks.delete(id);
      ev.hide.fire({ reason: 1 });
    },
    value(v) {
      state0.value = v;
      ev.value.fire(v);
    },
    accept({ value, indexes }) {
      if (value !== undefined) state0.value = value;
      state0.selectedItems = (indexes || []).map((i) => state0.items[i]).filter(Boolean);
      state0.activeItems = state0.selectedItems.slice(0, 1);
      if (kind === 'pick') ev.selection.fire(state0.selectedItems);
      ev.accept.fire({ inBackground: false });
    },
  };
  return new Proxy(box, {
    get: (t, k) => (k in t ? t[k] : state0[k]),
    set(t, k, v) {
      state0[k] = v;
      changed.add(k);
      push();
      return true;
    },
    has: (t, k) => k in t || k in state0,
  });
}
const createQuickPick = () => quickBox('pick', { items: [], activeItems: [], selectedItems: [], canSelectMany: false, matchOnDescription: false, matchOnDetail: false, keepScrollPosition: false });
const createInputBox = () => quickBox('input', { password: false, prompt: undefined, validationMessage: undefined, valueSelection: undefined });

function untilHidden(box, token, onAccept) {
  return new Promise((resolve) => {
    let result;
    box.onDidAccept(() => onAccept((r) => ((result = r), box.hide())));
    box.onDidHide(() => {
      resolve(result);
      box.dispose();
    });
    if (token) token.onCancellationRequested(() => box.hide());
    box.show();
  });
}
async function showQuickPick(items, options = {}, token) {
  const waiting = items && typeof items.then === 'function';
  const box = createQuickPick();
  let list = [];
  const fill = (l) => {
    list = l || [];
    box.items = list.map((i) => (typeof i === 'string' ? { label: i } : i));
    box.selectedItems = options.canPickMany ? box.items.filter((i) => i.picked) : [];
  };
  Object.assign(box, { title: options.title, placeholder: options.placeHolder, canSelectMany: Boolean(options.canPickMany), busy: Boolean(waiting) });
  if (waiting) {
    items.then((l) => {
      fill(l);
      box.busy = false;
    }, (e) => {
      logError(e);
      box.hide();
    });
  } else fill(items);
  const back = (i) => list[box.items.indexOf(i)];
  return untilHidden(box, token, (done) => {
    if (options.canPickMany) done(box.selectedItems.map(back));
    else if (box.selectedItems.length) done(back(box.selectedItems[0]));
  });
}
function showInputBox(options = {}, token) {
  const box = createInputBox();
  Object.assign(box, { title: options.title, prompt: options.prompt, placeholder: options.placeHolder, value: options.value || '', password: options.password });
  let asked = 0;
  const check = async (v) => {
    if (!options.validateInput) return true;
    const mine = ++asked;
    const r = await options.validateInput(v);
    if (mine === asked) box.validationMessage = r || undefined;
    return !r || (r.severity !== undefined && r.severity < 3);
  };
  box.onDidChangeValue(check);
  if (options.value) check(options.value);
  return untilHidden(box, token, async (done) => {
    const v = box.value;
    if (await check(v)) done(v);
  });
}

let progressSeq = 0;
async function withProgress(options, task) {
  const id = `p${++progressSeq}`;
  const source = new CancellationTokenSource();
  const location = typeof options.location === 'object' ? 10 : options.location;
  let percent = 0;
  let known = false;
  let said = '';
  const show = () => notify('progress', { id, title: noIcons(options.title), message: noIcons(said), percent: known ? Math.min(100, percent) : null, notification: location === 15, cancellable: Boolean(options.cancellable) });
  progresses.set(id, source);
  show();
  try {
    return await task(
      {
        report(v) {
          if (v && v.message !== undefined) said = v.message;
          if (v && v.increment) {
            percent += v.increment;
            known = true;
          }
          show();
        },
      },
      source.token,
    );
  } finally {
    progresses.delete(id);
    notify('progress', { id, done: true });
  }
}
const progresses = new Map();

// ---- terminals and tasks -------------------------------------------------------------------
// Terminals in the editor's panel; the editor owns the shell, the extension can write to it.

let terminalSeq = 0;
const terminals = new Map();
const terminalEvents = { open: new EventEmitter(), close: new EventEmitter(), active: new EventEmitter(), state: new EventEmitter() };
let activeTerminal;
function createTerminal(nameOrOptions, shellPath, shellArgs) {
  const opts = typeof nameOrOptions === 'object' && nameOrOptions ? nameOrOptions : { name: nameOrOptions, shellPath, shellArgs };
  const id = `t${++terminalSeq}`;
  if (opts.pty) logOnce('Terminal com Pseudoterminal: ainda não suportado');
  const cwd = opts.cwd ? (typeof opts.cwd === 'string' ? opts.cwd : opts.cwd.fsPath) : undefined;
  const env = opts.env ? Object.fromEntries(Object.entries(opts.env).filter(([, v]) => typeof v === 'string')) : undefined;
  notify('terminalCreate', { id, name: opts.name || '', cwd, shell: opts.shellPath, args: [].concat(opts.shellArgs || []), env });
  const t = {
    name: opts.name || '',
    processId: Promise.resolve(undefined),
    creationOptions: opts,
    exitStatus: undefined,
    state: { isInteractedWith: false, shell: undefined },
    shellIntegration: undefined,
    sendText(text, addNewLine = true) {
      notify('terminalSend', { id, text: String(text) + (addNewLine ? '\r' : '') });
    },
    show(preserveFocus) {
      activeTerminal = t;
      notify('terminalShow', { id, preserveFocus: Boolean(preserveFocus) });
    },
    hide() {
      notify('terminalHide', { id });
    },
    dispose() {
      notify('terminalClose', { id });
      closedTerminal(id);
    },
  };
  terminals.set(id, t);
  activeTerminal = t;
  setImmediate(() => terminalEvents.open.fire(t));
  return t;
}
function closedTerminal(id, code) {
  const t = terminals.get(id);
  if (!t) return;
  terminals.delete(id);
  t.exitStatus = { code, reason: 0 };
  if (activeTerminal === t) activeTerminal = [...terminals.values()].pop();
  terminalEvents.close.fire(t);
}

const taskProviders = new Map(); // type -> provider
const taskEvents = { start: new EventEmitter(), end: new EventEmitter(), startProcess: new EventEmitter(), endProcess: new EventEmitter() };
const taskExecutions = new Set();
const quote = (a) => (typeof a === 'object' ? a.value : /[\s"]/.test(a) ? `"${a.replace(/"/g, WIN ? '""' : '\\"')}"` : a);
const tasksApi = {
  registerTaskProvider(type, provider) {
    taskProviders.set(type, provider);
    return new Disposable(() => taskProviders.delete(type));
  },
  async fetchTasks(filter = {}) {
    const out = [];
    for (const [type, p] of taskProviders) {
      if (filter.type && filter.type !== type) continue;
      try {
        out.push(...((await p.provideTasks(NONE)) || []));
      } catch (e) {
        logError(e);
      }
    }
    return out;
  },
  async executeTask(task) {
    const x = task.execution;
    if (!x || (!x.process && !x.commandLine && !x.command)) throw new Error('só tarefas de shell ou de processo são suportadas');
    const line = x.commandLine || [quote(x.process || x.command), ...(x.args || []).map(quote)].join(' ');
    const o = x.options || {};
    const t = createTerminal({ name: task.name, cwd: o.cwd || state.workspaceFolders[0], env: o.env });
    // It ends when its terminal closes: the shell stays open so the output can be read.
    t.sendText(line);
    t.show(true);
    const execution = { task, terminate: () => t.dispose() };
    taskExecutions.add(execution);
    taskEvents.start.fire({ execution });
    const d = terminalEvents.close.event((closed) => {
      if (closed !== t) return;
      d.dispose();
      taskExecutions.delete(execution);
      taskEvents.end.fire({ execution });
    });
    return execution;
  },
  get taskExecutions() {
    return [...taskExecutions];
  },
  onDidStartTask: taskEvents.start.event,
  onDidEndTask: taskEvents.end.event,
  onDidStartTaskProcess: taskEvents.startProcess.event,
  onDidEndTaskProcess: taskEvents.endProcess.event,
};

// ---- tree views ----------------------------------------------------------------------------
// The editor draws the tree in the side bar and asks for children by handle; elements stay
// here, so their commands run with their own arguments.

let treeSeq = 0;
function registerTree(view, provider) {
  const entry = { provider, elements: new Map(), selection: new EventEmitter(), selected: [] };
  state.trees.set(view, entry);
  notify('treeView', { view });
  let sub;
  if (provider && provider.onDidChangeTreeData) {
    sub = provider.onDidChangeTreeData((element) => {
      // One element: only its children are asked for again.
      const handle = element ? [...entry.elements].filter(([, e]) => e.element === element).map(([h]) => h).pop() : undefined;
      notify('treeChanged', { view, handle });
    });
  }
  return new Disposable(() => {
    if (sub) sub.dispose();
    if (state.trees.get(view) !== entry) return;
    state.trees.delete(view);
    notify('treeView', { view, remove: true });
  });
}
function createTreeView(view, opts = {}) {
  const d = registerTree(view, opts.treeDataProvider);
  const entry = state.trees.get(view);
  const ev = () => new EventEmitter().event;
  const shown = { title: undefined, message: undefined, description: undefined, badge: undefined };
  const api = {
    visible: true,
    get selection() {
      return entry.selected;
    },
    onDidChangeVisibility: ev(),
    onDidChangeSelection: entry.selection.event,
    onDidExpandElement: ev(),
    onDidCollapseElement: ev(),
    onDidChangeCheckboxState: ev(),
    reveal: async () => {},
    dispose: () => d.dispose(),
  };
  return new Proxy(api, {
    get: (t, k) => (k in shown ? shown[k] : t[k]),
    set(t, k, v) {
      shown[k] = v;
      const badge = shown.badge ? String(shown.badge.value) : '';
      notify('treeInfo', { view, title: shown.title, message: text(shown.message), description: shown.description || '', badge });
      return true;
    },
  });
}
async function treeChildren(view, parent) {
  const t = state.trees.get(view);
  if (!t) return [];
  const element = parent ? (t.elements.get(parent) || {}).element : undefined;
  const kids = (await t.provider.getChildren(element)) || [];
  const out = [];
  for (const k of kids) {
    const item = await t.provider.getTreeItem(k);
    const handle = `${view}/${++treeSeq}`;
    t.elements.set(handle, { element: k, item });
    const label = typeof item.label === 'object' && item.label ? item.label.label : item.label;
    const fallback = item.resourceUri ? path.basename(item.resourceUri.fsPath) : '';
    out.push({
      handle,
      label: noIcons(label || fallback),
      description: item.description === true ? fallback : typeof item.description === 'string' ? item.description : '',
      tooltip: text(item.tooltip),
      collapsible: (item.collapsibleState || 0) !== 0,
      expanded: item.collapsibleState === 2,
      command: Boolean(item.command),
      context: item.contextValue || '',
      file: item.resourceUri ? item.resourceUri.fsPath : '',
      folder: Boolean(item.iconPath && item.iconPath.id === 'folder'),
    });
  }
  return out;
}
function treeElement(handle) {
  for (const t of state.trees.values()) {
    const e = t.elements.get(handle);
    if (e) return { tree: t, ...e };
  }
  return undefined;
}
async function treeClick(handle) {
  const e = treeElement(handle);
  if (!e) return undefined;
  e.tree.selected = [e.element];
  e.tree.selection.fire({ selection: [e.element] });
  const c = e.item.command;
  return c && commands.executeCommand(c.command, ...(c.arguments || []));
}

// ---- webview panels ------------------------------------------------------------------------
// The editor shows the page in a native web view inside a tab; messages go both ways as JSON.

let webviewSeq = 0;
function createWebviewPanel(viewType, title, showOptions, options = {}, sideView = null) {
  const id = `wv${++webviewSeq}`;
  const received = new EventEmitter();
  const disposed = new EventEmitter();
  const viewState = new EventEmitter();
  let html = '';
  let alive = true;
  const webview = {
    options,
    cspSource: state.webviewBase,
    get html() {
      return html;
    },
    set html(v) {
      html = String(v);
      notify('webviewHtml', { id, html });
    },
    asWebviewUri(uri) {
      return Uri.parse(state.webviewBase + encodeURIComponent(uri.fsPath));
    },
    postMessage(msg) {
      if (!alive) return Promise.resolve(false);
      notify('webviewPost', { id, msg });
      return Promise.resolve(true);
    },
    onDidReceiveMessage: received.event,
  };
  const panel = {
    viewType,
    webview,
    options,
    visible: true,
    active: true,
    viewColumn: 1,
    iconPath: undefined,
    get title() {
      return title;
    },
    set title(v) {
      title = String(v);
      notify('webviewTitle', { id, title });
    },
    reveal() {
      notify('webviewReveal', { id });
    },
    dispose() {
      if (!alive) return;
      alive = false;
      state.webviews.delete(id);
      notify('webviewDispose', { id });
      disposed.fire();
    },
    onDidDispose: disposed.event,
    onDidChangeViewState: viewState.event,
  };
  state.webviews.set(id, { panel, received, disposed });
  notify('webviewCreate', { id, title: String(title), viewType, view: sideView, roots: (options.localResourceRoots || []).map((r) => r.fsPath) });
  return panel;
}

// A web view in the side bar (`contributes.views` entry with "type": "webview"): the editor gives
// it a section; the provider fills it once, as soon as it is registered.
function registerWebviewView(viewId, provider, opts = {}) {
  const panel = createWebviewPanel(viewId, viewId, null, (opts && opts.webviewOptions) || {}, viewId);
  const view = {
    viewType: viewId,
    webview: panel.webview,
    title: undefined,
    description: undefined,
    badge: undefined,
    visible: true,
    onDidDispose: panel.onDidDispose,
    onDidChangeVisibility: new EventEmitter().event,
    show() {
      panel.reveal();
    },
  };
  Promise.resolve()
    .then(() => provider.resolveWebviewView(view, { state: undefined }, NONE))
    .catch(logError);
  return new Disposable(() => panel.dispose());
}

// Custom editors: a web view that shows a file (`contributes.customEditors`), such as a PDF.
const customEditors = new Map(); // view type -> { provider, options }
function registerCustomEditorProvider(viewType, provider, options = {}) {
  customEditors.set(viewType, { provider, options });
  return new Disposable(() => customEditors.delete(viewType));
}
async function openCustomEditor(viewType, file) {
  const c = customEditors.get(viewType);
  if (!c) throw new Error(`editor não registrado: ${viewType}`);
  const uri = Uri.file(file);
  const document = c.provider.openCustomDocument
    ? await c.provider.openCustomDocument(uri, { backupId: undefined, untitledDocumentData: undefined }, NONE)
    : await openTextDocument(uri);
  const panel = createWebviewPanel(viewType, path.basename(file), 1, (c.options.webviewOptions || {}));
  panel.onDidDispose(() => document && document.dispose && document.dispose());
  if (c.provider.resolveCustomEditor) await c.provider.resolveCustomEditor(document, panel, NONE);
  else await c.provider.resolveCustomTextEditor(document, panel, NONE);
}

// ---- status bar and output -----------------------------------------------------------------

function createStatusBarItem(a, b, c) {
  // (alignment, priority) or (id, alignment, priority).
  const named = typeof a === 'string';
  const id = `sb${++state.statusSeq}`;
  const item = {
    id: named ? a : id,
    alignment: (named ? b : a) || 1,
    priority: named ? c : b,
    name: undefined,
    text: '',
    tooltip: '',
    color: undefined,
    backgroundColor: undefined,
    command: undefined,
    accessibilityInformation: undefined,
    _visible: false,
  };
  const push = () => {
    if (queued) return;
    queued = true;
    setImmediate(() => {
      queued = false;
      if (gone) return;
      const cmd = item.command;
      const args = cmd && typeof cmd === 'object' ? keepArgs(cmd.arguments) : [];
      notify('statusBar', { id, text: String(item.text || ''), tooltip: text(item.tooltip), command: typeof cmd === 'string' ? cmd : cmd && cmd.command, args, right: item.alignment === 2, priority: Number(item.priority) || 0, visible: item._visible });
    });
  };
  let queued = false;
  let gone = false;
  const show = (v) => () => {
    item._visible = v;
    push();
  };
  item.show = show(true);
  item.hide = show(false);
  item.dispose = () => {
    gone = true;
    notify('statusBar', { id, remove: true });
  };
  return new Proxy(item, {
    set(t, k, v) {
      if (t[k] !== v || typeof v === 'object') {
        t[k] = v;
        push();
      }
      return true;
    },
  });
}

function createOutputChannel(name, options) {
  // Text comes in pieces; the editor gets whole lines, and what is left after a moment.
  let rest = '';
  let timer;
  const flush = () => {
    timer = undefined;
    if (rest) notify('output', { channel: name, text: rest });
    rest = '';
  };
  const append = (t) => {
    rest += String(t);
    const cut = rest.lastIndexOf('\n');
    if (cut >= 0) {
      notify('output', { channel: name, text: rest.slice(0, cut) || ' ' });
      rest = rest.slice(cut + 1);
    }
    clearTimeout(timer);
    timer = rest ? setTimeout(flush, 200) : undefined;
  };
  const appendLine = (t) => append(String(t) + '\n');
  const level = (l) => (m, ...args) => appendLine(`[${l}] ${printed([m, ...args])}`);
  const channel = {
    name,
    append,
    appendLine,
    clear: () => notify('output', { channel: name, clear: true }),
    replace(t) {
      channel.clear();
      append(t);
    },
    show: () => notify('output', { channel: name, text: '', show: true }),
    hide() {},
    dispose: flush,
  };
  if (options && options.log) {
    Object.assign(channel, { logLevel: 3, onDidChangeLogLevel: new EventEmitter().event, trace() {}, debug() {}, info: level('info'), warn: level('aviso'), error: level('erro') });
  }
  return channel;
}

// ---- commands ------------------------------------------------------------------------------

const locationsOf = (answers) => answers.flatMap(listOf);
const docOf = (uri) => openTextDocument(uri);
const formatOptions = (o) => o || (activeEditor ? activeEditor.options : { tabSize: 4, insertSpaces: true });
// Commands VS Code itself answers.
const builtins = {
  setContext: (key, value) => notify('setContext', { key, value: value === undefined ? null : value }),
  'vscode.open': async (uri, options) => {
    if (typeof uri === 'string') uri = Uri.parse(uri);
    if (/^(https?|mailto)$/.test(uri.scheme)) return void env.openExternal(uri);
    const o = plainObject(options) ? options : {};
    await windowApi.showTextDocument(uri, o);
  },
  'vscode.openWith': (uri, viewType) => (customEditors.has(viewType) ? openCustomEditor(viewType, uri.fsPath) : builtins['vscode.open'](uri)),
  'vscode.openFolder': (uri) => request('openFolder', { path: uri ? wirePath(uri) : null }),
  'vscode.diff': async (left, right, title) => {
    const [a, b] = await Promise.all([docOf(left), docOf(right)]);
    notify('showDiff', { left: a.getText(), right: b.getText(), path: wirePath(right), languageId: b.languageId, title: title || `${path.basename(left.path)} ↔ ${path.basename(right.path)}` });
  },
  'vscode.executeDocumentSymbolProvider': async (uri) => (await askAll('symbols', await docOf(uri), async (p) => p.provideDocumentSymbols(await docOf(uri), NONE))).flat(),
  'vscode.executeWorkspaceSymbolProvider': async (query) => {
    const all = await Promise.all((providers.workspaceSymbols || []).map((e) => Promise.resolve(e.provider.provideWorkspaceSymbols(query, NONE)).catch(logError)));
    return all.flatMap(listOf);
  },
  'vscode.executeHoverProvider': async (uri, pos) => {
    const d = await docOf(uri);
    return askAll('hover', d, (p) => p.provideHover(d, pos, NONE));
  },
  'vscode.executeReferenceProvider': async (uri, pos) => locationsOf(await provideReferences(await docOf(uri), pos)),
  'vscode.executeDocumentHighlights': async (uri, pos) => {
    const d = await docOf(uri);
    return askFirst('highlight', d, (p) => p.provideDocumentHighlights(d, pos, NONE));
  },
  'vscode.executeSignatureHelpProvider': async (uri, pos) => provideSignature(await docOf(uri), pos),
  'vscode.executeFormatDocumentProvider': async (uri, options) => provideFormatting(await docOf(uri), formatOptions(options)),
  'vscode.executeCompletionItemProvider': async (uri, pos, trigger) => {
    const d = await docOf(uri);
    const all = await askAll('completion', d, (p) => p.provideCompletionItems(d, pos, NONE, { triggerKind: trigger ? 1 : 0, triggerCharacter: trigger }));
    return new types.CompletionList(all.flatMap((r) => (Array.isArray(r) ? r : r.items || [])));
  },
  'vscode.executeCodeActionProvider': async (uri, range, kind) => {
    const d = await docOf(uri);
    const only = kind ? new types.CodeActionKind(kind) : undefined;
    const context = { diagnostics: getDiagnostics(uri).filter((x) => x.range.intersection(range)), only, triggerKind: 1 };
    return (await askAll('codeAction', d, (p) => p.provideCodeActions(d, range, context, NONE))).flat();
  },
  'vscode.executeInlayHintProvider': async (uri, range) => {
    const d = await docOf(uri);
    return (await askAll('inlay', d, (p) => p.provideInlayHints(d, range, NONE))).flat();
  },
  'vscode.executeCodeLensProvider': async (uri) => {
    const d = await docOf(uri);
    return (await askAll('codeLens', d, (p) => p.provideCodeLenses(d, NONE))).flat();
  },
  'vscode.executeFoldingRangeProvider': async (uri) => {
    const d = await docOf(uri);
    return (await askAll('folding', d, (p) => p.provideFoldingRanges(d, {}, NONE))).flat();
  },
  'vscode.executeLinkProvider': async (uri) => {
    const d = await docOf(uri);
    return (await askAll('links', d, (p) => p.provideDocumentLinks(d, NONE))).flat();
  },
};
for (const [name, kind] of Object.entries({ Definition: 'definition', Declaration: 'declaration', TypeDefinition: 'typeDefinition', Implementation: 'implementation' })) {
  builtins[`vscode.execute${name}Provider`] = async (uri, pos) => locationsOf(await providePlaces(kind, await docOf(uri), pos));
}

const jsonSafe = (v) => {
  try {
    return JSON.parse(JSON.stringify(v === undefined ? null : v));
  } catch (_) {
    return null;
  }
};
const commands = {
  registerCommand(id, handler, thisArg) {
    if (state.commands.has(id)) throw new Error(`command '${id}' already exists`);
    const h = thisArg ? handler.bind(thisArg) : handler;
    state.commands.set(id, h);
    notify('registerCommand', { command: id });
    return new Disposable(() => {
      if (state.commands.get(id) !== h) return;
      state.commands.delete(id);
      notify('registerCommand', { command: id, remove: true });
    });
  },
  registerTextEditorCommand(id, handler, thisArg) {
    return commands.registerCommand(id, async (...args) => {
      const editor = activeEditor;
      if (!editor) return undefined;
      const edits = [];
      const uri = editor.document.uri;
      const builder = {
        replace: (where, text) => edits.push({ uri, range: where instanceof Position ? new Range(where, where) : where, newText: text }),
        insert: (pos, text) => edits.push({ uri, range: new Range(pos, pos), newText: text }),
        delete: (range) => edits.push({ uri, range, newText: '' }),
        setEndOfLine() {},
      };
      const r = await handler.call(thisArg, editor, builder, ...args);
      if (edits.length) await request('applyEdit', { edits: edits.map(wireEdit) });
      return r;
    });
  },
  async executeCommand(id, ...args) {
    if (!state.commands.has(id)) {
      if (Object.prototype.hasOwnProperty.call(builtins, id)) return builtins[id](...args);
      await activateFor(`onCommand:${id}`);
    }
    if (state.commands.has(id)) return state.commands.get(id)(...args);
    return request('executeCommand', { command: id, args: args.map((a) => (Uri.isUri(a) && a.scheme === 'file' ? a.fsPath : jsonSafe(a))) });
  },
  getCommands(filterInternal) {
    return Promise.resolve([...state.commands.keys(), ...Object.keys(builtins), ...(state.editorCommands || [])].filter((c) => !filterInternal || !c.startsWith('_')));
  },
};

// ---- the namespaces ------------------------------------------------------------------------

const never = new EventEmitter().event;
const windowState = { focused: true, active: true };
const windowStateEvent = new EventEmitter();
const themeEvent = new EventEmitter();
const uriHandlers = new Map();

async function showTextDocument(target, columnOrOptions, preserveFocus) {
  const o = plainObject(columnOrOptions) ? columnOrOptions : { viewColumn: columnOrOptions, preserveFocus };
  const doc = target instanceof TextDocument ? target : await openTextDocument(target);
  const p = wirePath(doc.uri);
  const params = { path: p, beside: o.viewColumn === -2, preview: Boolean(o.preview), preserveFocus: Boolean(o.preserveFocus) };
  if (o.selection) params.selection = wireRange(o.selection);
  // Text that is not on disk goes along, for a tab of its own.
  if (doc.uri.scheme !== 'file' && doc.uri.scheme !== 'untitled') Object.assign(params, { text: doc.getText(), languageId: doc.languageId, title: path.posix.basename(doc.uri.path) || doc.uri.toString(true) });
  await request('openDocument', params);
  const shown = [activeEditor, ...visibleEditors].find((e) => e && e.document.uri.toString() === doc.uri.toString());
  if (shown) return shown;
  const e = new TextEditor(findDoc(p) || doc);
  if (o.selection) e._selections = [new Selection(o.selection.start, o.selection.end)];
  return e;
}

const windowApi = {
  showInformationMessage: message('info'),
  showWarningMessage: message('warning'),
  showErrorMessage: message('error'),
  createStatusBarItem,
  createOutputChannel,
  createTextEditorDecorationType,
  createQuickPick,
  createInputBox,
  showQuickPick,
  showInputBox,
  withProgress,
  withScmProgress: (task) => withProgress({ location: 1 }, (p) => task({ report: (n) => p.report({ message: String(n) }) })),
  registerTreeDataProvider: registerTree,
  createTreeView,
  createWebviewPanel,
  registerWebviewViewProvider: registerWebviewView,
  registerWebviewPanelSerializer: () => new Disposable(() => {}), // panels are not restored between runs
  registerCustomEditorProvider,
  registerUriHandler(handler) {
    logOnce('registerUriHandler: registrado, mas links open-rustide:// ainda não chegam ao editor');
    uriHandlers.set(handler, handler);
    return new Disposable(() => uriHandlers.delete(handler));
  },
  registerFileDecorationProvider() {
    logOnce('registerFileDecorationProvider: registrado, mas o editor ainda não mostra');
    return new Disposable(() => {});
  },
  registerTerminalLinkProvider() {
    logOnce('registerTerminalLinkProvider: registrado, mas o editor ainda não usa');
    return new Disposable(() => {});
  },
  registerTerminalProfileProvider() {
    logOnce('registerTerminalProfileProvider: registrado, mas o editor ainda não usa');
    return new Disposable(() => {});
  },
  setStatusBarMessage(content, hideAfter) {
    const item = createStatusBarItem(1, -1000);
    item.text = noIcons(content);
    item.show();
    const d = new Disposable(() => item.dispose());
    if (typeof hideAfter === 'number') setTimeout(() => d.dispose(), hideAfter);
    else if (hideAfter && typeof hideAfter.then === 'function') hideAfter.then(() => d.dispose(), () => d.dispose());
    return d;
  },
  createTerminal,
  get terminals() {
    return [...terminals.values()];
  },
  get activeTerminal() {
    return activeTerminal;
  },
  onDidOpenTerminal: terminalEvents.open.event,
  onDidCloseTerminal: terminalEvents.close.event,
  onDidChangeActiveTerminal: terminalEvents.active.event,
  onDidChangeTerminalState: terminalEvents.state.event,
  onDidChangeTerminalShellIntegration: never,
  onDidStartTerminalShellExecution: never,
  onDidEndTerminalShellExecution: never,
  showOpenDialog(opts = {}) {
    return request('openDialog', {
      folders: !!opts.canSelectFolders && !opts.canSelectFiles,
      many: !!opts.canSelectMany,
      title: opts.title || opts.openLabel || '',
      filters: opts.filters || {},
      start: opts.defaultUri ? opts.defaultUri.fsPath : undefined,
    }).then((r) => (r ? r.map((p) => Uri.file(p)) : undefined));
  },
  showSaveDialog(opts = {}) {
    return request('saveDialog', { title: opts.title || opts.saveLabel || '', filters: opts.filters || {}, start: opts.defaultUri ? opts.defaultUri.fsPath : undefined }).then((p) => (p ? Uri.file(p) : undefined));
  },
  async showWorkspaceFolderPick(opts = {}) {
    const all = workspace.workspaceFolders || [];
    if (all.length < 2) return all[0];
    const picked = await showQuickPick(all.map((f) => ({ label: f.name, description: f.uri.fsPath, folder: f })), opts);
    return picked && picked.folder;
  },
  get activeTextEditor() {
    return activeEditor;
  },
  get visibleTextEditors() {
    return visibleEditors;
  },
  get state() {
    return windowState;
  },
  get activeColorTheme() {
    return { kind: state.dark ? 2 : 1 };
  },
  tabGroups: {
    get all() {
      return [windowApi.tabGroups.activeTabGroup];
    },
    get activeTabGroup() {
      const group = { isActive: true, viewColumn: 1, tabs: [], activeTab: undefined };
      group.tabs = [...documents.values()].map((d) => ({ label: path.basename(d.fileName), group, input: new types.TabInputText(d.uri), isActive: Boolean(activeEditor && activeEditor.document === d), isDirty: d.isDirty, isPinned: false, isPreview: false }));
      group.activeTab = group.tabs.find((t) => t.isActive);
      return group;
    },
    onDidChangeTabs: never,
    onDidChangeTabGroups: never,
    async close(tabs) {
      for (const t of [].concat(tabs)) if (t.input && t.input.uri) notify('closeEditor', { path: wirePath(t.input.uri) });
      return true;
    },
  },
  activeNotebookEditor: undefined,
  visibleNotebookEditors: [],
  onDidChangeActiveNotebookEditor: never,
  onDidChangeVisibleNotebookEditors: never,
  onDidChangeNotebookEditorSelection: never,
  onDidChangeNotebookEditorVisibleRanges: never,
  onDidChangeWindowState: windowStateEvent.event,
  onDidChangeActiveColorTheme: themeEvent.event,
  onDidChangeActiveTextEditor: docEvents.active.event,
  onDidChangeVisibleTextEditors: docEvents.visible.event,
  onDidChangeTextEditorSelection: docEvents.selection.event,
  onDidChangeTextEditorVisibleRanges: docEvents.scroll.event,
  onDidChangeTextEditorOptions: never,
  onDidChangeTextEditorViewColumn: never,
  showTextDocument,
};

const folderOf = (p, index) => ({ uri: Uri.file(p), name: path.basename(p), index });
const workspace = {
  get workspaceFolders() {
    return state.workspaceFolders.length ? state.workspaceFolders.map(folderOf) : undefined;
  },
  get rootPath() {
    return state.workspaceFolders[0];
  },
  get name() {
    return state.workspaceFolders[0] ? path.basename(state.workspaceFolders[0]) : undefined;
  },
  workspaceFile: undefined,
  isTrusted: true,
  onDidGrantWorkspaceTrust: never,
  getConfiguration: configuration,
  findFiles,
  createFileSystemWatcher,
  getWorkspaceFolder(uri) {
    const k = uri && uri.scheme === 'file' ? keyOf(uri.fsPath) : null;
    const i = state.workspaceFolders.findIndex((r) => k && (k === keyOf(r) || k.startsWith(keyOf(r) + path.sep)));
    return i < 0 ? undefined : folderOf(state.workspaceFolders[i], i);
  },
  isAgentManaged: false,
  updateWorkspaceFolders() {
    logOnce('updateWorkspaceFolders: o editor abre uma pasta de cada vez');
    return false;
  },
  onDidChangeConfiguration: onDidChangeConfiguration.event,
  onDidOpenTextDocument: docEvents.open.event,
  onDidCloseTextDocument: docEvents.close.event,
  onDidChangeTextDocument: docEvents.change.event,
  onDidSaveTextDocument: docEvents.save.event,
  // Changes made while saving are not waited for; the listener is told so in the output.
  onWillSaveTextDocument(l, t, d) {
    logOnce('onWillSaveTextDocument: o editor salva sem esperar por extensões');
    return never(l, t, d);
  },
  onDidChangeWorkspaceFolders: never,
  onDidCreateFiles: fileEvents.create.event,
  onDidDeleteFiles: fileEvents.delete.event,
  onDidRenameFiles: fileEvents.rename.event,
  onWillCreateFiles: never,
  onWillDeleteFiles: never,
  onWillRenameFiles: never,
  notebookDocuments: [],
  onDidOpenNotebookDocument: never,
  onDidCloseNotebookDocument: never,
  onDidChangeNotebookDocument: never,
  onDidSaveNotebookDocument: never,
  onWillSaveNotebookDocument: never,
  registerNotebookSerializer: () => new Disposable(() => {}),
  get textDocuments() {
    return [...documents.values()];
  },
  openTextDocument,
  applyEdit: applyWorkspaceEdit,
  saveAll: () => request('saveAll', {}).then(Boolean),
  save: (uri) => request('saveDocument', { path: wirePath(uri) }).then((ok) => (ok ? uri : undefined)),
  asRelativePath(p) {
    const f = typeof p === 'string' ? p : p.fsPath;
    for (const root of state.workspaceFolders) {
      const rel = path.relative(root, f);
      if (rel && !rel.startsWith('..') && !path.isAbsolute(rel)) return rel.replace(/\\/g, '/');
    }
    return f.replace(/\\/g, '/');
  },
  registerTextDocumentContentProvider(scheme, provider) {
    contentProviders.set(scheme, provider);
    const sub =
      provider.onDidChange &&
      provider.onDidChange(async (uri) => {
        const doc = findDoc(wirePath(uri));
        if (!doc) return;
        const next = String((await provider.provideTextDocumentContent(uri, NONE)) ?? '').replace(/\r\n/g, '\n');
        const change = textChange(doc, next);
        doc._set(doc.version + 1, next);
        notify('virtualChanged', { path: wirePath(uri), text: next });
        docEvents.change.fire({ document: doc, contentChanges: [change], reason: undefined });
      });
    return new Disposable(() => {
      contentProviders.delete(scheme);
      if (sub) sub.dispose();
    });
  },
  registerFileSystemProvider(scheme, provider) {
    fsProviders.set(scheme, provider);
    return new Disposable(() => fsProviders.delete(scheme));
  },
  registerTaskProvider: (type, provider) => tasksApi.registerTaskProvider(type, provider),
  fs: fsApi,
};

const env = {
  appName: 'Open RustIDE',
  appRoot: __dirname,
  appHost: 'desktop',
  get language() {
    return state.language;
  },
  machineId: 'open-rustide',
  sessionId: crypto.randomUUID(),
  uriScheme: 'open-rustide',
  uiKind: 1,
  isNewAppInstall: false,
  isTelemetryEnabled: false,
  onDidChangeTelemetryEnabled: never,
  createTelemetryLogger: () => ({ isUsageEnabled: false, isErrorsEnabled: false, onDidChangeEnableStates: never, logUsage() {}, logError() {}, dispose() {} }),
  logLevel: 3,
  onDidChangeLogLevel: never,
  remoteName: undefined,
  shell: process.env.SHELL || process.env.ComSpec || '',
  onDidChangeShell: never,
  asExternalUri: (uri) => Promise.resolve(uri),
  clipboard: {
    readText: () => request('clipboardRead', {}),
    writeText: (t) => {
      notify('clipboardWrite', { text: String(t) });
      return Promise.resolve();
    },
  },
  openExternal: (uri) => request('openExternal', { uri: typeof uri === 'string' ? uri : uri.toString() }).then(Boolean),
};

const extensionEvent = new EventEmitter();
const extensionsApi = {
  getExtension(id) {
    const e = state.extensions.get(String(id).toLowerCase());
    return e && extensionObject(e);
  },
  get all() {
    return [...state.extensions.values()].map(extensionObject);
  },
  get allAcrossExtensionHosts() {
    return extensionsApi.all;
  },
  onDidChange: extensionEvent.event,
};
function extensionObject(e) {
  return {
    id: e.id,
    extensionUri: Uri.file(e.path),
    extensionPath: e.path,
    extensionKind: 1,
    packageJSON: e.packageJSON,
    get isActive() {
      return Boolean(e.active);
    },
    get exports() {
      return e.exports;
    },
    activate: () => activate(e.id),
  };
}

const debugApi = {
  activeDebugSession: undefined,
  activeDebugConsole: { append: (t) => notify('output', { channel: 'Debug', text: String(t) }), appendLine: (t) => notify('output', { channel: 'Debug', text: String(t) }) },
  activeStackItem: undefined,
  breakpoints: [],
  registerDebugConfigurationProvider: () => new Disposable(() => {}),
  registerDebugAdapterDescriptorFactory() {
    logOnce('debug.registerDebugAdapterDescriptorFactory: depuradores de extensões ainda não são usados');
    return new Disposable(() => {});
  },
  registerDebugAdapterTrackerFactory: () => new Disposable(() => {}),
  startDebugging() {
    logOnce('debug.startDebugging: ainda não suportado; use Rodar e depurar do editor');
    return Promise.resolve(false);
  },
  stopDebugging: () => request('executeCommand', { command: 'workbench.action.debug.stop', args: [] }),
  addBreakpoints() {},
  removeBreakpoints() {},
  asDebugSourceUri: (s) => Uri.file(s.path || ''),
  onDidChangeActiveDebugSession: never,
  onDidStartDebugSession: never,
  onDidReceiveDebugSessionCustomEvent: never,
  onDidTerminateDebugSession: never,
  onDidChangeBreakpoints: never,
  onDidChangeActiveStackItem: never,
};
// Source control of extensions: the editor shows a copy of it, sent again after any change.
let scmSeq = 0;
const controls = new Map(); // key -> { control, groups, input }
const scmApi = {
  inputBox: { value: '', placeholder: '', enabled: true, visible: true },
  createSourceControl(id, label, rootUri) {
    const key = `scm${++scmSeq}`;
    const groups = [];
    let queued = false;
    const push = () => {
      if (queued) return;
      queued = true;
      setImmediate(() => {
        queued = false;
        if (!controls.has(key)) return;
        notify('scm', {
          key, id, label,
          input: { value: String(input.value || ''), placeholder: String(input.placeholder || ''), visible: input.visible !== false, enabled: input.enabled !== false },
          accept: control.acceptInputCommand ? control.acceptInputCommand.title || 'OK' : '',
          groups: groups
            .filter((g) => g.resourceStates.length || !g.hideWhenEmpty)
            .map((g) => ({
              id: g.id,
              label: String(g.label || ''),
              context: g.contextValue || '',
              resources: g.resourceStates.slice(0, 2000).map((r) => {
                const d = r.decorations || {};
                return { path: wirePath(r.resourceUri), context: r.contextValue || '', tooltip: text(d.tooltip), strike: Boolean(d.strikeThrough), faded: Boolean(d.faded) };
              }),
            })),
        });
      });
    };
    const watched = (o) => new Proxy(o, { set: (t, k, v) => ((t[k] = v), push(), true) });
    const input = { value: '', placeholder: '', enabled: true, visible: true };
    const control = {
      id, label, rootUri, count: undefined, inputBox: watched(input), statusBarCommands: undefined, quickDiffProvider: undefined, commitTemplate: undefined, acceptInputCommand: undefined,
      createResourceGroup(gid, glabel) {
        const g = watched({
          id: gid, label: glabel, resourceStates: [], hideWhenEmpty: false, contextValue: undefined,
          dispose() {
            const i = groups.indexOf(g);
            if (i >= 0) groups.splice(i, 1);
            push();
          },
        });
        groups.push(g);
        push();
        return g;
      },
      dispose() {
        if (controls.delete(key)) notify('scm', { key, remove: true });
      },
    };
    const api = watched(control);
    controls.set(key, { control: api, groups, input });
    scmApi.inputBox = control.inputBox;
    push();
    return api;
  },
};
// What a menu or a click in that view is about: a file, a group or the whole source control.
function scmTarget(at) {
  const c = controls.get(at.key);
  if (!c) return undefined;
  if (at.group === undefined || at.group === null) return c.control;
  const g = c.groups.find((x) => x.id === at.group);
  return g && at.path ? g.resourceStates.find((r) => wirePath(r.resourceUri) === at.path) : g;
}
const authenticationApi = {
  registerAuthenticationProvider() {
    logOnce('authentication.registerAuthenticationProvider: contas ainda não são suportadas');
    return new Disposable(() => {});
  },
  async getSession(provider, _scopes, options = {}) {
    if (options.createIfNone || options.forceNewSession) throw new Error(`Entrar com '${provider}' ainda não é suportado no Open RustIDE.`);
    return undefined;
  },
  getAccounts: async () => [],
  onDidChangeSessions: never,
};
// Areas with no counterpart in the editor: they load, register and stay quiet.
function quietArea(name, extra) {
  return new Proxy(extra || {}, {
    get(t, k) {
      if (k in t || typeof k === 'symbol' || k === 'then') return t[k];
      if (/^onDid|^onWill/.test(String(k))) return never;
      if (/^(register|create)/.test(String(k))) {
        return () => {
          logOnce(`${name}.${String(k)}: ainda não suportado`);
          return quietArea(`${name}.${String(k)}`, { dispose() {} });
        };
      }
      return undefined;
    },
  });
}

const bundles = new Map(); // extension path -> translated strings
function translate(bundle, args) {
  const first = args[0];
  let [message, values] = plainObject(first) ? [first.message, first.args || []] : [first, args.slice(1)];
  if (values.length === 1 && plainObject(values[0])) values = values[0];
  const key = plainObject(first) && first.comment && first.comment.length ? `${message}/${[].concat(first.comment).join('')}` : message;
  const said = (bundle && (bundle[key] || bundle[message])) || message;
  return String(said).replace(/\{(\w+)\}/g, (whole, k) => (values[k] === undefined ? whole : String(values[k])));
}
function l10nOf(e) {
  if (e && !bundles.has(e.path)) {
    let bundle;
    const dir = e.packageJSON.l10n;
    if (dir) {
      for (const l of [state.language, state.language.split('-')[0]]) {
        try {
          bundle = bundle || JSON.parse(fs.readFileSync(path.join(e.path, dir, `bundle.l10n.${l}.json`), 'utf8'));
        } catch (_) {}
      }
    }
    bundles.set(e.path, bundle);
  }
  const bundle = e && bundles.get(e.path);
  return { t: (...args) => translate(bundle, args), bundle, uri: undefined };
}

const areas = {
  commands, window: windowApi, workspace, languages, env, extensions: extensionsApi, tasks: tasksApi, debug: debugApi, scm: scmApi, authentication: authenticationApi,
  notebooks: quietArea('notebooks'), tests: quietArea('tests'), comments: quietArea('comments'), chat: quietArea('chat'), lm: quietArea('lm', { tools: [], selectChatModels: async () => [] }),
};

// Unknown parts of the API are reported once and come back undefined; an unknown `register...` or
// event gives something to dispose of, so the rest of the extension still works.
function guard(obj, name) {
  return new Proxy(obj, {
    get(t, k) {
      if (k in t || typeof k === 'symbol' || k === 'then' || k === 'default' || k === '__esModule') return t[k];
      if (/^onDid|^onWill/.test(k)) return never;
      logOnce(`API ainda não suportada: ${name}.${k}`);
      return /^register[A-Z]/.test(k) ? () => new Disposable(() => {}) : undefined;
    },
  });
}
const guarded = Object.fromEntries(Object.entries(areas).map(([k, v]) => [k, guard(v, `vscode.${k}`)]));
const apis = new Map(); // extension path -> its `vscode`
function apiFor(e) {
  const k = e ? e.path : '';
  if (!apis.has(k)) apis.set(k, guard({ version: '1.107.0', ...types, ...guarded, l10n: l10nOf(e) }, 'vscode'));
  return apis.get(k);
}

const originalLoad = Module._load;
Module._load = function (name, parent, isMain) {
  if (name === 'vscode') {
    const file = parent && parent.filename ? keyOf(parent.filename) : '';
    return apiFor([...state.extensions.values()].find((e) => file.startsWith(keyOf(e.path) + path.sep)));
  }
  return originalLoad.call(this, name, parent, isMain);
};

// ---- activation ----------------------------------------------------------------------------

// What an extension keeps between runs: one JSON file each for all folders and for this one.
class Memento {
  constructor(file) {
    this._file = file;
    this._v = {};
    if (file) {
      try {
        this._v = JSON.parse(fs.readFileSync(file, 'utf8'));
      } catch (_) {}
    }
  }
  get(k, d) {
    const v = Object.prototype.hasOwnProperty.call(this._v, k) ? this._v[k] : undefined;
    return v === undefined ? d : v;
  }
  update(k, v) {
    if (v === undefined) delete this._v[k];
    else this._v[k] = v;
    if (!this._file) return Promise.resolve();
    this._writing = this._writing || Promise.resolve().then(() => this.flush());
    return this._writing;
  }
  flush() {
    this._writing = undefined;
    if (!this._file) return;
    fs.mkdirSync(path.dirname(this._file), { recursive: true });
    const tmp = `${this._file}.${process.pid}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify(this._v));
    fs.renameSync(tmp, this._file);
  }
  keys() {
    return Object.keys(this._v);
  }
  setKeysForSync() {}
}

function secretsOf(e) {
  const kept = new Map();
  const changed = new EventEmitter();
  // The editor keeps them in the system's vault. Without one they last until the editor closes.
  const vault = (op, key, value) =>
    request('secret', { ext: e.id, op, key, value }).catch((err) => {
      logOnce(`${e.id}: o cofre de senhas do sistema não abriu (${err.message}); os segredos valem só até fechar o editor`);
      if (op === 'store') kept.set(key, value);
      return undefined;
    });
  return {
    get: async (k) => (kept.has(k) ? kept.get(k) : (await vault('get', k)) || undefined),
    keys: async () => [...new Set([...kept.keys(), ...((await vault('keys', '')) || [])])],
    store: async (k, v) => {
      kept.delete(k);
      await vault('store', k, String(v));
      changed.fire({ key: k });
    },
    delete: async (k) => {
      kept.delete(k);
      await vault('delete', k);
      changed.fire({ key: k });
    },
    onDidChange: changed.event,
  };
}

async function activate(id) {
  const e = state.extensions.get(String(id).toLowerCase());
  if (!e) throw new Error(`extensão desconhecida: ${id}`);
  if (e.active) return e.exports;
  if (e.activating) return e.activating;
  e.activating = (async () => {
    // What it needs first; one that is not installed is only told.
    for (const d of e.packageJSON.extensionDependencies || []) {
      if (state.extensions.has(d.toLowerCase())) await activate(d).catch(() => {});
      else log(`${e.id} depende de ${d}, que não está instalada`);
    }
    const base = state.storage || path.join(require('os').tmpdir(), 'open-rustide-ext');
    const folder = state.workspaceFolders[0] ? crypto.createHash('md5').update(keyOf(state.workspaceFolders[0])).digest('hex') : 'sem-pasta';
    const own = e.id.toLowerCase();
    const [global, local, logs] = [path.join(base, 'global', own), path.join(base, 'workspace', folder, own), path.join(base, 'logs', own)];
    for (const d of [global, local, logs]) fs.mkdirSync(d, { recursive: true });
    const keep = (dir) => (state.storage ? new Memento(path.join(dir, 'state.json')) : new Memento());
    const variables = { persistent: true, description: undefined, replace() {}, append() {}, prepend() {}, get() {}, forEach() {}, delete() {}, clear() {}, getScoped: () => variables, [Symbol.iterator]: () => [][Symbol.iterator]() };
    const context = {
      subscriptions: [],
      extension: extensionObject(e),
      extensionPath: e.path,
      extensionUri: Uri.file(e.path),
      globalState: keep(global),
      workspaceState: keep(local),
      secrets: secretsOf(e),
      storagePath: local,
      storageUri: Uri.file(local),
      globalStoragePath: global,
      globalStorageUri: Uri.file(global),
      logPath: logs,
      logUri: Uri.file(logs),
      extensionMode: 1,
      asAbsolutePath: (p) => path.join(e.path, p),
      environmentVariableCollection: variables,
      languageModelAccessInformation: { onDidChange: never, canSendRequest: () => undefined },
    };
    e.context = context;
    try {
      const mod = require(path.resolve(e.path, e.main));
      e.module = mod;
      const start = mod && (mod.activate || (mod.default && mod.default.activate));
      const r = typeof start === 'function' ? await start.call(mod, context) : undefined;
      e.exports = r === undefined ? mod : r;
      e.active = true;
      notify('activated', { id: e.id });
      return e.exports;
    } catch (err) {
      e.failed = true;
      notify('activated', { id: e.id, error: err && err.stack ? err.stack : String(err) });
      throw err;
    } finally {
      e.activating = undefined;
    }
  })();
  return e.activating;
}

// Events that newer extensions leave out of `activationEvents` because VS Code deduces them.
function impliedEvents(pkg) {
  const c = pkg.contributes || {};
  return [
    ...[].concat(c.commands || []).map((x) => `onCommand:${x.command}`),
    ...Object.values(c.views || {}).flat().map((v) => `onView:${v.id}`),
    ...(c.customEditors || []).map((x) => `onCustomEditor:${x.viewType}`),
    ...(c.languages || []).filter((l) => l.configuration || l.extensions).map((l) => `onLanguage:${l.id}`),
    ...(c.taskDefinitions || []).map((x) => `onTaskType:${x.type}`),
  ];
}
function matching(event) {
  return [...state.extensions.values()].filter((e) => !e.active && !e.failed && e.main && e.activationEvents.some((a) => a === event || a === '*' || (a === 'onLanguage' && event.startsWith('onLanguage:'))));
}
async function activateFor(event) {
  await Promise.all(matching(event).map((e) => activate(e.id).catch(() => {})));
}
async function activateByContents() {
  for (const e of state.extensions.values()) {
    for (const a of e.activationEvents) {
      if (e.active || !a.startsWith('workspaceContains:')) continue;
      const pattern = a.slice('workspaceContains:'.length);
      const plain = !/[*?{[]/.test(pattern);
      const hit = plain ? state.workspaceFolders.some((f) => fs.existsSync(path.join(f, pattern))) : (await findFiles(pattern, undefined, 1)).length > 0;
      if (hit) await activate(e.id).catch(() => {});
    }
  }
}

// ---- messages from the editor --------------------------------------------------------------

const posOf = (p) => new Position(p.line, p.character);
const lang = (id) => `onLanguage:${id}`;
const onDoc = (fallback, call) => async (p) => {
  const doc = findDoc(p.path);
  return doc ? call(doc, p) : fallback;
};

const handlers = {
  async init(params, reply) {
    state.workspaceFolders = params.workspaceFolders || [];
    state.settings = params.settings || {};
    state.user = params.user || {};
    state.workspace = params.workspace || {};
    state.storage = params.storage || null;
    state.language = params.language || 'pt-br';
    state.dark = params.dark !== false;
    state.editorCommands = params.commands || [];
    if (params.webviewBase) state.webviewBase = params.webviewBase;
    for (const e of params.extensions || []) {
      let packageJSON = {};
      try {
        packageJSON = JSON.parse(fs.readFileSync(path.join(e.path, 'package.json'), 'utf8'));
      } catch (_) {}
      const activationEvents = [...new Set([...(e.activationEvents || []), ...impliedEvents(packageJSON)])];
      state.extensions.set(e.id.toLowerCase(), { ...e, packageJSON, activationEvents, active: false });
    }
    readContributed();
    reply({ pid: process.pid, node: process.version });
    await activateFor('*');
    await activateFor('onStartupFinished');
    // Views are always on screen here, so extensions waiting for one start now.
    for (const e of [...state.extensions.values()]) {
      const ev = e.activationEvents.find((a) => a.startsWith('onView:'));
      if (ev) await activateFor(ev);
    }
    await activateByContents();
    return reply.done;
  },
  activate: (p) => activateFor(p.event).then(() => null),
  async executeCommand(p) {
    if (!state.commands.has(p.command)) await activateFor(`onCommand:${p.command}`);
    const h = state.commands.get(p.command);
    if (!h) throw Object.assign(new Error(`comando não registrado: ${p.command}`), { code: -32601 });
    const args = takeArgs(p.args || []).map((a) => {
      // Files and tree rows come from the editor's menus as plain descriptions.
      if (a && a.$file) return Uri.file(a.$file);
      if (a && a.$tree) return (treeElement(a.$tree) || {}).element;
      if (a && a.$scm) return scmTarget(a.$scm);
      return a;
    });
    return jsonSafe(await h(...args));
  },
  async didOpen(p) {
    const uri = uriOfWire(p.path);
    const k = keyOf(p.path);
    let doc = documents.get(k);
    if (doc && !doc.isClosed) doc._set(p.version, p.text);
    else {
      doc = new TextDocument(uri, p.languageId, p.version, p.text, p.eol);
      documents.set(k, doc);
    }
    doc.languageId = p.languageId;
    doc.isDirty = Boolean(p.dirty);
    docEvents.open.fire(doc);
    await activateFor(lang(p.languageId));
  },
  didChange(p) {
    const doc = findDoc(p.path);
    if (!doc) return;
    const change = textChange(doc, p.text);
    doc._set(p.version, p.text);
    doc.isDirty = p.dirty === undefined ? true : p.dirty;
    docEvents.change.fire({ document: doc, contentChanges: change.rangeLength || change.text ? [change] : [], reason: undefined });
  },
  async didChangeLanguage(p) {
    const doc = findDoc(p.path);
    if (!doc) return;
    docEvents.close.fire(doc);
    doc.languageId = p.languageId;
    docEvents.open.fire(doc);
    await activateFor(lang(p.languageId));
  },
  didClose(p) {
    const doc = findDoc(p.path);
    if (!doc) return;
    documents.delete(keyOf(p.path));
    doc.isClosed = true;
    docEvents.close.fire(doc);
  },
  didSave(p) {
    const doc = findDoc(p.path);
    if (!doc) return;
    doc.isDirty = false;
    docEvents.save.fire(doc);
  },
  activeEditor(p) {
    const doc = findDoc(p.path);
    const changed = !activeEditor || !doc || activeEditor.document !== doc;
    if (changed) activeEditor = doc ? new TextEditor(doc) : undefined;
    if (activeEditor) {
      const wire = p.selections || [p.selection];
      const before = activeEditor._selections;
      const next = wire.map((s) => new Selection(posOf(s.anchor), posOf(s.active)));
      activeEditor._selections = next;
      if (p.options) Object.assign(activeEditor.options, p.options);
      if (p.visible) {
        const old = activeEditor.visibleRanges[0];
        const seen = new Range(Math.min(p.visible[0], doc.lineCount - 1), 0, Math.min(p.visible[1], doc.lineCount - 1), 0);
        if (!old || !old.isEqual(seen)) {
          activeEditor.visibleRanges = [seen];
          if (!changed) docEvents.scroll.fire({ textEditor: activeEditor, visibleRanges: activeEditor.visibleRanges });
        }
      }
      if (!changed && (before.length !== next.length || before.some((s, i) => !s.anchor.isEqual(next[i].anchor) || !s.active.isEqual(next[i].active)))) {
        docEvents.selection.fire({ textEditor: activeEditor, selections: next, kind: p.kind });
      }
    }
    const others = (p.others || []).map(findDoc).filter((d) => d && d !== doc);
    const visible = [activeEditor, ...others.map((d) => visibleEditors.find((e) => e.document === d) || new TextEditor(d))].filter(Boolean);
    const moved = visible.length !== visibleEditors.length || visible.some((e, i) => e !== visibleEditors[i]);
    visibleEditors = visible;
    if (moved) docEvents.visible.fire(visible);
    if (changed) docEvents.active.fire(activeEditor);
  },
  provideCompletion: onDoc([], (d, p) => provideCompletion(d, posOf(p), p.trigger)),
  provideDefinition: onDoc([], async (d, p) => wireLocations(await providePlaces('definition', d, posOf(p)))),
  provideDeclaration: onDoc([], async (d, p) => wireLocations(await providePlaces('declaration', d, posOf(p)))),
  provideTypeDefinition: onDoc([], async (d, p) => wireLocations(await providePlaces('typeDefinition', d, posOf(p)))),
  provideImplementation: onDoc([], async (d, p) => wireLocations(await providePlaces('implementation', d, posOf(p)))),
  provideReferences: onDoc([], async (d, p) => wireLocations(await provideReferences(d, posOf(p)))),
  provideFormatting: onDoc([], async (d, p) => (await provideFormatting(d, { tabSize: p.tabSize, insertSpaces: p.insertSpaces })).map((e) => ({ range: wireRange(e.range), newText: e.newText }))),
  provideCodeActions: onDoc([], (d, p) => {
    const diags = (p.diagnostics || []).map((x) => {
      const range = toRange(x.range);
      // The extension's own object when it is one of its own: it may carry more fields.
      const own = getDiagnostics(d.uri).find((o) => o.message === x.message && o.range.isEqual(range));
      return own || Object.assign(new Diagnostic(range, x.message || '', x.severity ?? 0), { source: x.source || '', code: x.code ?? '' });
    });
    return provideCodeActions(d, toRange(p.range), diags, !!p.silent);
  }),
  prepareRename: onDoc(null, (d, p) => prepareRename(d, posOf(p))),
  provideRename: onDoc([], (d, p) => provideRename(d, posOf(p), p.newName)),
  provideSymbols: onDoc([], provideSymbols),
  provideHover: onDoc('', (d, p) => provideHover(d, posOf(p))),
  provideSignature: onDoc(null, async (d, p) => wireSignature(await provideSignature(d, posOf(p)))),
  provideHighlights: onDoc([], async (d, p) => ((await askFirst('highlight', d, (x) => x.provideDocumentHighlights(d, posOf(p), NONE))) || []).map((h) => ({ range: wireRange(h.range) }))),
  provideInlay: onDoc([], provideInlay),
  provideCodeLens: onDoc([], async (d) => {
    const out = [];
    await Promise.all(
      matchingProviders('codeLens', d).map(async ({ provider }) => {
        try {
          for (let l of listOf(await provider.provideCodeLenses(d, NONE)).slice(0, 500)) {
            if (!l.command && provider.resolveCodeLens) l = (await provider.resolveCodeLens(l, NONE)) || l;
            const c = l.command;
            if (c && c.title) out.push({ line: l.range.start.line, title: noIcons(c.title), command: c.command || '', arguments: keepArgs(c.arguments) });
          }
        } catch (e) {
          logError(e);
        }
      }),
    );
    return out;
  }),
  provideSemanticTokens: onDoc(null, async (d) => {
    for (const { provider, extra: legend } of matchingProviders('semanticTokens', d)) {
      const r = await provider.provideDocumentSemanticTokens(d, NONE);
      if (r && r.data) return { data: Array.from(r.data), legend: { tokenTypes: [...legend.tokenTypes], tokenModifiers: [...(legend.tokenModifiers || [])] } };
    }
    return null;
  }),
  scmOpen(p) {
    const r = scmTarget(p);
    if (!r) return undefined;
    const c = r.command;
    return c ? commands.executeCommand(c.command, ...(c.arguments || [])) : windowApi.showTextDocument(r.resourceUri);
  },
  scmInput(p) {
    const c = controls.get(p.key);
    if (c) c.input.value = p.value;
  },
  scmAccept(p) {
    const c = scmTarget({ key: p.key });
    const cmd = c && c.acceptInputCommand;
    return cmd && commands.executeCommand(cmd.command, ...(cmd.arguments || []));
  },
  async provideWorkspaceSymbols(p) {
    const all = await builtins['vscode.executeWorkspaceSymbolProvider'](p.query);
    return all.filter((s) => s.location && s.location.range).slice(0, 300).map((s) => ({ name: s.name, container: s.containerName || '', kind: s.kind + 1, path: wirePath(s.location.uri), range: wireRange(s.location.range) }));
  },
  async openCustom(p) {
    await activateFor(`onCustomEditor:${p.viewType}`);
    await openCustomEditor(p.viewType, p.path);
  },
  quickValue(p) {
    const q = quicks.get(p.id);
    if (q) q.value(p.value);
  },
  quickAccept(p) {
    const q = quicks.get(p.id);
    if (q) q.accept(p);
  },
  quickHidden(p) {
    const q = quicks.get(p.id);
    if (q) q.hidden();
  },
  cancelProgress(p) {
    const s = progresses.get(p.id);
    if (s) s.cancel();
  },
  terminalClosed: (p) => closedTerminal(p.id, p.code),
  webviewMessage(p) {
    const w = state.webviews.get(p.id);
    if (w) w.received.fire(p.msg);
  },
  webviewClosed(p) {
    const w = state.webviews.get(p.id);
    if (w) w.panel.dispose();
  },
  treeChildren: (p) => treeChildren(p.view, p.parent || null),
  treeClick: (p) => treeClick(p.handle).then(() => null),
  windowState(p) {
    if (windowState.focused === p.focused) return;
    windowState.focused = windowState.active = p.focused;
    windowStateEvent.fire({ ...windowState });
  },
  theme(p) {
    state.dark = p.dark;
    for (const again of [...decorated.values()]) again();
    themeEvent.fire({ kind: p.dark ? 2 : 1 });
  },
  settings(p) {
    const before = state.settings;
    state.settings = p.settings || {};
    state.user = p.user || {};
    state.workspace = p.workspace || {};
    const keys = new Set([...Object.keys(before), ...Object.keys(state.settings)]);
    const changed = [...keys].filter((k) => JSON.stringify(before[k]) !== JSON.stringify(state.settings[k]));
    if (!changed.length) return;
    onDidChangeConfiguration.fire({ affectsConfiguration: (s) => changed.some((k) => k === s || k.startsWith(s + '.') || s.startsWith(k + '.') || k.startsWith('[')) });
  },
  async shutdown(_, reply) {
    for (const e of state.extensions.values()) {
      if (e.active && e.module && typeof e.module.deactivate === 'function') {
        try {
          // One that hangs does not hold the others.
          await Promise.race([e.module.deactivate(), new Promise((r) => setTimeout(r, 2000))]);
        } catch (_) {}
      }
      for (const s of (e.context && e.context.subscriptions) || []) {
        try {
          s.dispose();
        } catch (_) {}
      }
      if (e.context) for (const m of [e.context.globalState, e.context.workspaceState]) if (m._writing) m.flush();
    }
    reply(null);
    process.exit(0);
  },
};

async function handle(msg) {
  if (msg.id !== undefined && msg.method === undefined) {
    const p = pending.get(msg.id);
    if (p) {
      pending.delete(msg.id);
      if (msg.error) p.reject(new Error(msg.error.message || 'erro'));
      else p.resolve(msg.result);
    }
    return;
  }
  let answered = msg.id === undefined;
  const reply = (result, error) => {
    if (answered) return;
    answered = true;
    send({ jsonrpc: '2.0', id: msg.id, result: error ? undefined : result === undefined ? null : result, error });
  };
  const h = Object.prototype.hasOwnProperty.call(handlers, msg.method) && handlers[msg.method];
  if (!h) return reply(undefined, { code: -32601, message: `método desconhecido: ${msg.method}` });
  try {
    reply(await h(msg.params || {}, reply));
  } catch (e) {
    if (msg.id === undefined) logError(e);
    reply(undefined, { code: (e && e.code) || -32000, message: e && e.message ? e.message : String(e) });
  }
}
