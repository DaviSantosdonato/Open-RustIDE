// The value types and enums of the `vscode` API: plain classes with no link to the editor.
// `host.js` adds the parts that talk to it. Extensions often subclass these when they load
// (`class X extends vscode.CodeLens`), so every class of the stable API is here.
'use strict';

const path = require('path');

let onError = () => {};

class Disposable {
  constructor(fn) {
    this._fn = fn;
  }
  static from(...items) {
    return new Disposable(() => items.forEach((i) => i && i.dispose && i.dispose()));
  }
  dispose() {
    const fn = this._fn;
    this._fn = undefined;
    if (fn) fn();
  }
}

class EventEmitter {
  constructor() {
    this._listeners = new Set();
    this.event = (listener, thisArg, disposables) => {
      const l = thisArg ? listener.bind(thisArg) : (e) => listener(e);
      this._listeners.add(l);
      const d = new Disposable(() => this._listeners.delete(l));
      if (Array.isArray(disposables)) disposables.push(d);
      else if (disposables && typeof disposables.add === 'function') disposables.add(d);
      return d;
    };
  }
  fire(data) {
    for (const l of [...this._listeners]) {
      try {
        const r = l(data);
        if (r && typeof r.then === 'function') r.then(undefined, onError);
      } catch (e) {
        onError(e);
      }
    }
  }
  dispose() {
    this._listeners.clear();
  }
}

// ---- cancellation --------------------------------------------------------------------------

const neverEvent = () => new Disposable(() => {});
const CancellationTokenNone = Object.freeze({ isCancellationRequested: false, onCancellationRequested: neverEvent });

class CancellationTokenSource {
  constructor(parent) {
    const emitter = (this._emitter = new EventEmitter());
    let cancelled = false;
    this.token = {
      get isCancellationRequested() {
        return cancelled;
      },
      onCancellationRequested: (l, t, d) => {
        if (!cancelled) return emitter.event(l, t, d);
        const timer = setTimeout(() => l.call(t), 0);
        return new Disposable(() => clearTimeout(timer));
      },
    };
    this._cancel = () => {
      if (cancelled) return;
      cancelled = true;
      emitter.fire(undefined);
      emitter.dispose();
    };
    if (parent) this._parent = parent.onCancellationRequested(() => this.cancel());
  }
  cancel() {
    this._cancel();
  }
  dispose(cancel) {
    if (cancel) this.cancel();
    if (this._parent) this._parent.dispose();
    this._emitter.dispose();
  }
}

class CancellationError extends Error {
  constructor() {
    super('Canceled');
    this.name = 'Canceled';
  }
}

// ---- Uri -----------------------------------------------------------------------------------

const encodePart = (s, keepSlash) => {
  const e = encodeURIComponent(s).replace(/[!'()*]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase());
  return keepSlash ? e.replace(/%2F/g, '/') : e;
};
const decodePart = (s) => {
  try {
    return decodeURIComponent(s);
  } catch (_) {
    return s;
  }
};

class Uri {
  constructor(scheme, authority, p, query, fragment) {
    this.scheme = scheme || 'file';
    this.authority = authority || '';
    this.path = p || '';
    this.query = query || '';
    this.fragment = fragment || '';
    if (this.scheme === 'file' && !this.path.startsWith('/')) this.path = '/' + this.path;
  }
  get fsPath() {
    let p = this.path;
    if (this.authority && p.length > 1 && this.scheme === 'file') p = `//${this.authority}${p}`;
    else if (/^\/[A-Za-z]:/.test(p)) p = p.slice(1);
    return process.platform === 'win32' ? p.replace(/\//g, '\\') : p;
  }
  static file(p) {
    p = String(p);
    if (process.platform === 'win32') p = p.replace(/\\/g, '/');
    let authority = '';
    if (p.startsWith('//')) {
      const i = p.indexOf('/', 2);
      authority = i < 0 ? p.slice(2) : p.slice(2, i);
      p = i < 0 ? '/' : p.slice(i);
    }
    return new Uri('file', authority, p.startsWith('/') ? p : '/' + p, '', '');
  }
  static parse(s, strict) {
    const m = /^(([^:/?#]+?):)?(\/\/([^/?#]*))?([^?#]*)(\?([^#]*))?(#(.*))?/.exec(String(s));
    if (strict && !m[2]) throw new Error(`[UriError]: Scheme is missing: ${s}`);
    return new Uri(m[2] || 'file', decodePart(m[4] || ''), decodePart(m[5] || ''), decodePart(m[7] || ''), decodePart(m[9] || ''));
  }
  static from(c) {
    return new Uri(c.scheme, c.authority, c.path, c.query, c.fragment);
  }
  static joinPath(base, ...parts) {
    if (!base.path) throw new Error('[UriError]: cannot call joinPath on URI without path');
    return base.with({ path: path.posix.join(base.path, ...parts) });
  }
  static isUri(x) {
    return x instanceof Uri || Boolean(x && typeof x.scheme === 'string' && typeof x.fsPath === 'string' && typeof x.with === 'function');
  }
  static revive(d) {
    return !d || d instanceof Uri ? d : Uri.from(d);
  }
  with(c) {
    const v = (k) => (c[k] === undefined ? this[k] : c[k] || '');
    return new Uri(v('scheme'), v('authority'), v('path'), v('query'), v('fragment'));
  }
  toString(skipEncoding) {
    const enc = skipEncoding ? (s) => s : encodePart;
    let out = this.scheme + ':';
    if (this.authority || this.scheme === 'file') out += '//';
    if (this.authority) out += enc(this.authority.toLowerCase()).replace(/%3A/g, ':').replace(/%40/g, '@');
    const drive = /^\/([A-Z]):/.exec(this.path);
    out += enc(drive ? `/${drive[1].toLowerCase()}:${this.path.slice(3)}` : this.path, true);
    if (this.query) out += '?' + enc(this.query);
    if (this.fragment) out += '#' + enc(this.fragment);
    return out;
  }
  toJSON() {
    return { $mid: 1, scheme: this.scheme, authority: this.authority, path: this.path, query: this.query, fragment: this.fragment, fsPath: this.fsPath, external: this.toString() };
  }
}

// ---- positions and ranges ------------------------------------------------------------------
// Positions use UTF-16 columns, like JavaScript strings and the editor's LSP code.

class Position {
  constructor(line, character) {
    if (line < 0) throw new Error('illegal argument: line must be non-negative');
    if (character < 0) throw new Error('illegal argument: character must be non-negative');
    this.line = line;
    this.character = character;
  }
  static Min(...ps) {
    return ps.reduce((a, b) => (b.isBefore(a) ? b : a));
  }
  static Max(...ps) {
    return ps.reduce((a, b) => (b.isAfter(a) ? b : a));
  }
  isBefore(o) {
    return this.line < o.line || (this.line === o.line && this.character < o.character);
  }
  isBeforeOrEqual(o) {
    return this.isBefore(o) || this.isEqual(o);
  }
  isAfter(o) {
    return !this.isBeforeOrEqual(o);
  }
  isAfterOrEqual(o) {
    return !this.isBefore(o);
  }
  isEqual(o) {
    return this.line === o.line && this.character === o.character;
  }
  compareTo(o) {
    return this.isBefore(o) ? -1 : this.isEqual(o) ? 0 : 1;
  }
  translate(dl = 0, dc = 0) {
    if (dl !== null && typeof dl === 'object') return new Position(this.line + (dl.lineDelta || 0), this.character + (dl.characterDelta || 0));
    return new Position(this.line + dl, this.character + dc);
  }
  with(line = this.line, character = this.character) {
    if (line !== null && typeof line === 'object') return new Position(line.line ?? this.line, line.character ?? this.character);
    return new Position(line, character);
  }
}

class Range {
  constructor(a, b, c, d) {
    if (typeof a === 'number') {
      a = new Position(a, b);
      b = new Position(c, d);
    }
    if (!a || !b) throw new Error('Invalid arguments');
    if (!(a instanceof Position)) a = new Position(a.line, a.character);
    if (!(b instanceof Position)) b = new Position(b.line, b.character);
    [this.start, this.end] = a.isBeforeOrEqual(b) ? [a, b] : [b, a];
  }
  get isEmpty() {
    return this.start.isEqual(this.end);
  }
  get isSingleLine() {
    return this.start.line === this.end.line;
  }
  isEqual(o) {
    return this.start.isEqual(o.start) && this.end.isEqual(o.end);
  }
  contains(p) {
    if (p.start) return this.contains(p.start) && this.contains(p.end);
    return !this.start.isAfter(p) && !this.end.isBefore(p);
  }
  intersection(o) {
    const a = Position.Max(o.start, this.start);
    const b = Position.Min(o.end, this.end);
    return a.isAfter(b) ? undefined : new Range(a, b);
  }
  union(o) {
    return new Range(Position.Min(o.start, this.start), Position.Max(o.end, this.end));
  }
  with(start = this.start, end = this.end) {
    if (start && !(start instanceof Position)) return new Range(start.start || this.start, start.end || this.end);
    return new Range(start, end);
  }
  toJSON() {
    return [this.start, this.end];
  }
}

class Selection extends Range {
  constructor(anchor, active, c, d) {
    if (typeof anchor === 'number') {
      anchor = new Position(anchor, active);
      active = new Position(c, d);
    }
    super(anchor, active);
    this.anchor = anchor;
    this.active = active;
  }
  get isReversed() {
    return this.active.isBefore(this.anchor);
  }
}

// ---- edits ---------------------------------------------------------------------------------

class TextEdit {
  constructor(range, newText) {
    this.range = range;
    this.newText = newText || '';
  }
  static isTextEdit(x) {
    return x instanceof TextEdit || Boolean(x && x.range && typeof x.newText === 'string');
  }
  static replace(range, text) {
    return new TextEdit(range, text);
  }
  static insert(pos, text) {
    return new TextEdit(new Range(pos, pos), text);
  }
  static delete(range) {
    return new TextEdit(range, '');
  }
  static setEndOfLine(eol) {
    const e = new TextEdit(new Range(0, 0, 0, 0), '');
    e.newEol = eol;
    return e;
  }
}

class SnippetTextEdit {
  constructor(range, snippet) {
    this.range = range;
    this.snippet = snippet;
  }
  static replace(range, snippet) {
    return new SnippetTextEdit(range, snippet);
  }
  static insert(pos, snippet) {
    return new SnippetTextEdit(new Range(pos, pos), snippet);
  }
}

class WorkspaceEdit {
  constructor() {
    this._edits = []; // { uri, range, newText }
    this._files = []; // { type: 'create' | 'delete' | 'rename', uri, to, options, contents }
  }
  replace(uri, range, text) {
    this._edits.push({ uri, range, newText: text });
  }
  insert(uri, pos, text) {
    this.replace(uri, new Range(pos, pos), text);
  }
  delete(uri, range) {
    this.replace(uri, range, '');
  }
  has(uri) {
    return this._edits.some((e) => e.uri.toString() === uri.toString());
  }
  get(uri) {
    return this._edits.filter((e) => e.uri.toString() === uri.toString()).map((e) => new TextEdit(e.range, e.newText));
  }
  set(uri, edits) {
    this._edits = this._edits.filter((e) => e.uri.toString() !== uri.toString());
    for (let e of edits || []) {
      if (Array.isArray(e)) e = e[0]; // [edit, metadata]
      if (e.newEol !== undefined && !e.newText) continue;
      this.replace(uri, e.range, e.snippet ? plainSnippet(e.snippet) : e.newText);
    }
  }
  entries() {
    const by = new Map();
    for (const e of this._edits) {
      const k = e.uri.toString();
      if (!by.has(k)) by.set(k, [e.uri, []]);
      by.get(k)[1].push(new TextEdit(e.range, e.newText));
    }
    return [...by.values()];
  }
  createFile(uri, options = {}) {
    this._files.push({ type: 'create', uri, options, contents: options.contents });
  }
  deleteFile(uri, options = {}) {
    this._files.push({ type: 'delete', uri, options });
  }
  renameFile(uri, to, options = {}) {
    this._files.push({ type: 'rename', uri, to, options });
  }
  get size() {
    return this.entries().length + this._files.length;
  }
}

class SnippetString {
  constructor(value = '') {
    this.value = value;
    this._tabstop = 1;
  }
  static isSnippetString(x) {
    return x instanceof SnippetString || Boolean(x && typeof x.value === 'string' && typeof x.appendTabstop === 'function');
  }
  appendText(t) {
    this.value += String(t).replace(/[$}\\]/g, '\\$&');
    return this;
  }
  appendTabstop(n = this._tabstop++) {
    this.value += '$' + n;
    return this;
  }
  _nested(v) {
    if (typeof v !== 'function') return String(v).replace(/[$}\\]/g, '\\$&');
    const s = new SnippetString();
    s._tabstop = this._tabstop;
    v(s);
    this._tabstop = s._tabstop;
    return s.value;
  }
  appendPlaceholder(v, n = this._tabstop++) {
    this.value += '${' + n + ':' + this._nested(v) + '}';
    return this;
  }
  appendChoice(values, n = this._tabstop++) {
    this.value += '${' + n + '|' + values.map((s) => String(s).replace(/[|\\,]/g, '\\$&')).join(',') + '|}';
    return this;
  }
  appendVariable(name, def) {
    this.value += '${' + name + (def === undefined ? '' : ':' + this._nested(def)) + '}';
    return this;
  }
}

/// The text a snippet inserts, without its placeholders' markers.
function plainSnippet(s) {
  const v = typeof s === 'string' ? s : s.value;
  return v.replace(/\$\{\d+:([^}]*)\}/g, '$1').replace(/\$\{\d+\}|(?<!\\)\$\d+/g, '').replace(/\\([$}\\])/g, '$1');
}

class MarkdownString {
  constructor(value = '', supportThemeIcons = false) {
    this.value = value;
    this.isTrusted = undefined;
    this.supportThemeIcons = supportThemeIcons;
    this.supportHtml = undefined;
    this.baseUri = undefined;
  }
  static isMarkdownString(x) {
    return x instanceof MarkdownString || Boolean(x && typeof x.value === 'string' && typeof x.appendMarkdown === 'function');
  }
  appendText(t) {
    this.value += String(t).replace(/[\\`*_{}[\]()#+\-!~]/g, '\\$&').replace(/\n/g, '\n\n');
    return this;
  }
  appendMarkdown(t) {
    this.value += t;
    return this;
  }
  appendCodeblock(code, lang = '') {
    this.value += '\n```' + lang + '\n' + code + '\n```\n';
    return this;
  }
}

// ---- small value classes -------------------------------------------------------------------
// `cls('A', ['x', 'y'])` makes a class whose constructor stores its arguments in those fields.

function cls(name, fields, extra) {
  const c = {
    [name]: class {
      constructor(...args) {
        fields.forEach((f, i) => (this[f] = args[i]));
        if (extra) extra.call(this, ...args);
      }
    },
  }[name];
  return c;
}
const list = (field) =>
  function () {
    this[field] = this[field] || [];
  };

const Hover = cls('Hover', ['contents', 'range'], function (contents) {
  this.contents = Array.isArray(contents) ? contents : [contents];
});
class VerboseHover extends Hover {
  constructor(contents, range, canIncreaseVerbosity, canDecreaseVerbosity) {
    super(contents, range);
    Object.assign(this, { canIncreaseVerbosity, canDecreaseVerbosity });
  }
}
const CompletionItem = cls('CompletionItem', ['label', 'kind']);
const CompletionList = cls('CompletionList', ['items', 'isIncomplete'], function (items, incomplete) {
  this.items = items || [];
  this.isIncomplete = Boolean(incomplete);
});
const InlineCompletionItem = cls('InlineCompletionItem', ['insertText', 'range', 'command']);
const InlineCompletionList = cls('InlineCompletionList', ['items'], list('items'));
const DocumentSymbol = cls('DocumentSymbol', ['name', 'detail', 'kind', 'range', 'selectionRange'], function () {
  this.children = [];
});
class Location {
  constructor(uri, rangeOrPos) {
    this.uri = uri;
    this.range = rangeOrPos instanceof Position ? new Range(rangeOrPos, rangeOrPos) : rangeOrPos;
  }
}
class SymbolInformation {
  constructor(name, kind, containerNameOrRange, locationOrUri, containerName) {
    this.name = name;
    this.kind = kind;
    if (containerNameOrRange instanceof Range) {
      this.containerName = containerName || '';
      this.location = new Location(locationOrUri, containerNameOrRange);
    } else {
      this.containerName = containerNameOrRange || '';
      this.location = locationOrUri;
    }
  }
}
class CodeActionKind {
  constructor(value) {
    this.value = value;
  }
  append(...parts) {
    return new this.constructor([this.value, ...parts].filter(Boolean).join('.'));
  }
  contains(other) {
    return this.value === '' || other.value === this.value || other.value.startsWith(this.value + '.');
  }
  intersects(other) {
    return this.contains(other) || other.contains(this);
  }
}
for (const [k, v] of Object.entries({
  Empty: '', QuickFix: 'quickfix', Refactor: 'refactor', RefactorExtract: 'refactor.extract', RefactorInline: 'refactor.inline', RefactorMove: 'refactor.move',
  RefactorRewrite: 'refactor.rewrite', Source: 'source', SourceOrganizeImports: 'source.organizeImports', SourceFixAll: 'source.fixAll', Notebook: 'notebook',
})) {
  CodeActionKind[k] = new CodeActionKind(v);
}
class DocumentDropOrPasteEditKind extends CodeActionKind {}
for (const [k, v] of Object.entries({ Empty: '', Text: 'text', TextUpdateImports: 'text.updateImports' })) {
  DocumentDropOrPasteEditKind[k] = new DocumentDropOrPasteEditKind(v);
}
const CodeAction = cls('CodeAction', ['title', 'kind']);
class CodeLens {
  constructor(range, command) {
    this.range = range;
    this.command = command;
  }
  get isResolved() {
    return Boolean(this.command);
  }
}
const Diagnostic = cls('Diagnostic', ['range', 'message', 'severity'], function (r, m, severity) {
  this.severity = severity === undefined ? 0 : severity;
});
const DiagnosticRelatedInformation = cls('DiagnosticRelatedInformation', ['location', 'message']);
const ParameterInformation = cls('ParameterInformation', ['label', 'documentation']);
const SignatureInformation = cls('SignatureInformation', ['label', 'documentation'], function () {
  this.parameters = [];
});
const SignatureHelp = cls('SignatureHelp', [], function () {
  Object.assign(this, { signatures: [], activeSignature: 0, activeParameter: 0 });
});
const DocumentHighlight = cls('DocumentHighlight', ['range', 'kind'], function (r, kind) {
  this.kind = kind === undefined ? 0 : kind;
});
const InlayHint = cls('InlayHint', ['position', 'label', 'kind']);
const InlayHintLabelPart = cls('InlayHintLabelPart', ['value']);
const DocumentLink = cls('DocumentLink', ['range', 'target']);
const DocumentDropEdit = cls('DocumentDropEdit', ['insertText', 'title', 'kind']);
const DocumentPasteEdit = cls('DocumentPasteEdit', ['insertText', 'title', 'kind']);
const FoldingRange = cls('FoldingRange', ['start', 'end', 'kind']);
const SelectionRange = cls('SelectionRange', ['range', 'parent']);
const LinkedEditingRanges = cls('LinkedEditingRanges', ['ranges', 'wordPattern']);
const Color = cls('Color', ['red', 'green', 'blue', 'alpha']);
const ColorInformation = cls('ColorInformation', ['range', 'color']);
const ColorPresentation = cls('ColorPresentation', ['label']);
const EvaluatableExpression = cls('EvaluatableExpression', ['range', 'expression']);
const InlineValueText = cls('InlineValueText', ['range', 'text']);
const InlineValueVariableLookup = cls('InlineValueVariableLookup', ['range', 'variableName', 'caseSensitiveLookup']);
const InlineValueEvaluatableExpression = cls('InlineValueEvaluatableExpression', ['range', 'expression']);
const CallHierarchyItem = cls('CallHierarchyItem', ['kind', 'name', 'detail', 'uri', 'range', 'selectionRange']);
const CallHierarchyIncomingCall = cls('CallHierarchyIncomingCall', ['from', 'fromRanges']);
const CallHierarchyOutgoingCall = cls('CallHierarchyOutgoingCall', ['to', 'fromRanges']);
const TypeHierarchyItem = cls('TypeHierarchyItem', ['kind', 'name', 'detail', 'uri', 'range', 'selectionRange']);
const ThemeColor = cls('ThemeColor', ['id']);
const ThemeIcon = cls('ThemeIcon', ['id', 'color']);
ThemeIcon.File = new ThemeIcon('file');
ThemeIcon.Folder = new ThemeIcon('folder');
const FileDecoration = cls('FileDecoration', ['badge', 'tooltip', 'color']);
class RelativePattern {
  constructor(base, pattern) {
    this.baseUri = typeof base === 'string' ? Uri.file(base) : base.uri || base;
    this.base = this.baseUri.fsPath;
    this.pattern = pattern;
  }
}
const TreeItemCollapsibleState = { None: 0, Collapsed: 1, Expanded: 2 };
class TreeItem {
  constructor(label, collapsibleState) {
    if (Uri.isUri(label)) this.resourceUri = label;
    else this.label = label;
    this.collapsibleState = collapsibleState || TreeItemCollapsibleState.None;
  }
}
class DataTransferItem {
  constructor(value) {
    this.value = value;
  }
  asString() {
    return Promise.resolve(typeof this.value === 'string' ? this.value : JSON.stringify(this.value));
  }
  asFile() {
    return undefined;
  }
}
class DataTransfer {
  constructor() {
    this._items = new Map();
  }
  get(mime) {
    return this._items.get(mime.toLowerCase());
  }
  set(mime, item) {
    this._items.set(mime.toLowerCase(), item);
  }
  forEach(cb, thisArg) {
    for (const [m, i] of this._items) cb.call(thisArg, i, m, this);
  }
  [Symbol.iterator]() {
    return this._items[Symbol.iterator]();
  }
}

// Semantic tokens: the encoding is five numbers a token, relative to the one before.
const SemanticTokensLegend = cls('SemanticTokensLegend', ['tokenTypes', 'tokenModifiers'], list('tokenModifiers'));
const SemanticTokens = cls('SemanticTokens', ['data', 'resultId']);
const SemanticTokensEdit = cls('SemanticTokensEdit', ['start', 'deleteCount', 'data']);
const SemanticTokensEdits = cls('SemanticTokensEdits', ['edits', 'resultId']);
class SemanticTokensBuilder {
  constructor(legend) {
    this._legend = legend;
    this._tokens = [];
  }
  push(a, b, c, d, e) {
    if (typeof a === 'number') {
      this._tokens.push([a, b, c, d, e || 0]);
      return;
    }
    const type = this._legend.tokenTypes.indexOf(b);
    if (type < 0) throw new Error(`'${b}' is not in the provided legend`);
    let mods = 0;
    for (const m of c || []) mods |= 1 << this._legend.tokenModifiers.indexOf(m);
    this._tokens.push([a.start.line, a.start.character, a.end.character - a.start.character, type, mods]);
  }
  build(resultId) {
    const data = [];
    let line = 0;
    let char = 0;
    for (const [l, c, n, t, m] of this._tokens.sort((x, y) => x[0] - y[0] || x[1] - y[1])) {
      data.push(l - line, l === line ? c - char : c, n, t, m);
      [line, char] = [l, c];
    }
    return new SemanticTokens(new Uint32Array(data), resultId);
  }
}

// Errors of `workspace.fs`.
class FileSystemError extends Error {
  constructor(messageOrUri, code = 'Unknown') {
    super(Uri.isUri(messageOrUri) ? messageOrUri.toString(true) : messageOrUri || code);
    this.code = code;
    this.name = `${code} (FileSystemError)`;
  }
}
for (const code of ['FileExists', 'FileNotFound', 'FileNotADirectory', 'FileIsADirectory', 'NoPermissions', 'Unavailable']) {
  FileSystemError[code] = (m) => new FileSystemError(m, code);
}

// Tasks.
class ShellExecution {
  constructor(commandOrLine, argsOrOptions, options) {
    if (Array.isArray(argsOrOptions)) {
      this.command = commandOrLine;
      this.args = argsOrOptions;
      this.options = options;
    } else {
      this.commandLine = commandOrLine;
      this.options = argsOrOptions;
    }
  }
}
class ProcessExecution {
  constructor(program, argsOrOptions, options) {
    this.process = program;
    this.args = Array.isArray(argsOrOptions) ? argsOrOptions : [];
    this.options = Array.isArray(argsOrOptions) ? options : argsOrOptions;
  }
}
const CustomExecution = cls('CustomExecution', ['callback']);
const TaskGroup = cls('TaskGroup', ['id', 'label']);
TaskGroup.Clean = new TaskGroup('clean', 'Clean');
TaskGroup.Build = new TaskGroup('build', 'Build');
TaskGroup.Rebuild = new TaskGroup('rebuild', 'Rebuild');
TaskGroup.Test = new TaskGroup('test', 'Test');
class Task {
  constructor(definition, scope, name, source, execution, problemMatchers) {
    // An older form has no scope: (definition, name, source, ...).
    if (typeof scope === 'string') [scope, name, source, execution, problemMatchers] = [undefined, scope, name, source, execution];
    Object.assign(this, { definition, scope, name, source, execution, problemMatchers: [].concat(problemMatchers || []) });
    Object.assign(this, { isBackground: false, presentationOptions: {}, runOptions: {}, group: undefined, detail: undefined });
  }
}

// Debugging.
class Breakpoint {
  constructor(enabled = true, condition, hitCondition, logMessage) {
    Object.assign(this, { id: String(Breakpoint._n = (Breakpoint._n || 0) + 1), enabled, condition, hitCondition, logMessage });
  }
}
class SourceBreakpoint extends Breakpoint {
  constructor(location, enabled, condition, hitCondition, logMessage) {
    super(enabled, condition, hitCondition, logMessage);
    this.location = location;
  }
}
class FunctionBreakpoint extends Breakpoint {
  constructor(functionName, enabled, condition, hitCondition, logMessage) {
    super(enabled, condition, hitCondition, logMessage);
    this.functionName = functionName;
  }
}
const DebugAdapterExecutable = cls('DebugAdapterExecutable', ['command', 'args', 'options'], list('args'));
const DebugAdapterServer = cls('DebugAdapterServer', ['port', 'host']);
const DebugAdapterNamedPipeServer = cls('DebugAdapterNamedPipeServer', ['path']);
const DebugAdapterInlineImplementation = cls('DebugAdapterInlineImplementation', ['implementation']);

// Notebooks, tests, chat and tabs: values only, so extensions that name them still load.
const NotebookRange = cls('NotebookRange', ['start', 'end']);
const NotebookCellData = cls('NotebookCellData', ['kind', 'value', 'languageId']);
const NotebookData = cls('NotebookData', ['cells']);
const NotebookCellOutput = cls('NotebookCellOutput', ['items', 'metadata']);
const NotebookCellOutputItem = cls('NotebookCellOutputItem', ['data', 'mime']);
NotebookCellOutputItem.text = (v, mime = 'text/plain') => new NotebookCellOutputItem(Buffer.from(v), mime);
NotebookCellOutputItem.json = (v, mime = 'text/x-json') => NotebookCellOutputItem.text(JSON.stringify(v, undefined, '\t'), mime);
NotebookCellOutputItem.stdout = (v) => NotebookCellOutputItem.text(v, 'application/vnd.code.notebook.stdout');
NotebookCellOutputItem.stderr = (v) => NotebookCellOutputItem.text(v, 'application/vnd.code.notebook.stderr');
NotebookCellOutputItem.error = (e) => NotebookCellOutputItem.json({ name: e.name, message: e.message, stack: e.stack }, 'application/vnd.code.notebook.error');
const NotebookEdit = cls('NotebookEdit', ['range', 'newCells']);
const NotebookCellStatusBarItem = cls('NotebookCellStatusBarItem', ['text', 'alignment']);
const TestMessage = cls('TestMessage', ['message']);
TestMessage.diff = (message, expected, actual) => Object.assign(new TestMessage(message), { expectedOutput: expected, actualOutput: actual });
const TestRunRequest = cls('TestRunRequest', ['include', 'exclude', 'profile', 'continuous']);
const TestTag = cls('TestTag', ['id']);
const TestCoverageCount = cls('TestCoverageCount', ['covered', 'total']);
const FileCoverage = cls('FileCoverage', ['uri', 'statementCoverage', 'branchCoverage', 'declarationCoverage']);
const StatementCoverage = cls('StatementCoverage', ['executed', 'location', 'branches'], list('branches'));
const BranchCoverage = cls('BranchCoverage', ['executed', 'location', 'label']);
const DeclarationCoverage = cls('DeclarationCoverage', ['name', 'executed', 'location']);
const TabInputText = cls('TabInputText', ['uri']);
const TabInputTextDiff = cls('TabInputTextDiff', ['original', 'modified']);
const TabInputCustom = cls('TabInputCustom', ['uri', 'viewType']);
const TabInputWebview = cls('TabInputWebview', ['viewType']);
const TabInputNotebook = cls('TabInputNotebook', ['uri', 'notebookType']);
const TabInputNotebookDiff = cls('TabInputNotebookDiff', ['original', 'modified', 'notebookType']);
const TabInputTerminal = cls('TabInputTerminal', []);
const TerminalLink = cls('TerminalLink', ['startIndex', 'length', 'tooltip']);
const TerminalProfile = cls('TerminalProfile', ['options']);
const QuickInputButtons = { Back: { iconPath: new ThemeIcon('arrow-left'), tooltip: 'Back' } };
const TelemetryTrustedValue = cls('TelemetryTrustedValue', ['value']);
const McpStdioServerDefinition = cls('McpStdioServerDefinition', ['label', 'command', 'args', 'env', 'version']);
const McpHttpServerDefinition = cls('McpHttpServerDefinition', ['label', 'uri', 'headers', 'version']);

// ---- enums ---------------------------------------------------------------------------------

// Counting from `first`, both ways like TypeScript's enums.
function count(first, names) {
  const e = {};
  names.split(' ').forEach((n, i) => {
    e[n] = first + i;
    e[first + i] = n;
  });
  return e;
}
const enums = {
  CallHierarchyDirection: count(1, 'IncomingCalls OutgoingCalls'),
  CodeActionTriggerKind: count(1, 'Invoke Automatic'),
  ColorThemeKind: count(1, 'Light Dark HighContrast HighContrastLight'),
  CommentMode: count(0, 'Editing Preview'),
  CommentThreadCollapsibleState: count(0, 'Collapsed Expanded'),
  CommentThreadState: count(0, 'Unresolved Resolved'),
  CompletionItemKind: count(0, 'Text Method Function Constructor Field Variable Class Interface Module Property Unit Value Enum Keyword Snippet Color File Reference Folder EnumMember Constant Struct Event Operator TypeParameter User Issue'),
  CompletionItemTag: count(1, 'Deprecated'),
  CompletionTriggerKind: count(0, 'Invoke TriggerCharacter TriggerForIncompleteCompletions'),
  ConfigurationTarget: count(1, 'Global Workspace WorkspaceFolder'),
  DebugConfigurationProviderTriggerKind: count(1, 'Initial Dynamic'),
  DebugConsoleMode: count(0, 'Separate MergeWithParent'),
  DecorationRangeBehavior: count(0, 'OpenOpen ClosedClosed OpenClosed ClosedOpen'),
  DiagnosticSeverity: count(0, 'Error Warning Information Hint'),
  DiagnosticTag: count(1, 'Unnecessary Deprecated'),
  DocumentHighlightKind: count(0, 'Text Read Write'),
  EndOfLine: count(1, 'LF CRLF'),
  EnvironmentVariableMutatorType: count(1, 'Replace Append Prepend'),
  ExtensionKind: count(1, 'UI Workspace'),
  ExtensionMode: count(1, 'Production Development Test'),
  FileChangeType: count(1, 'Changed Created Deleted'),
  FilePermission: { Readonly: 1, 1: 'Readonly' },
  FileType: { Unknown: 0, File: 1, Directory: 2, SymbolicLink: 64, 0: 'Unknown', 1: 'File', 2: 'Directory', 64: 'SymbolicLink' },
  FoldingRangeKind: count(1, 'Comment Imports Region'),
  IndentAction: count(0, 'None Indent IndentOutdent Outdent'),
  InlayHintKind: count(1, 'Type Parameter'),
  InlineCompletionTriggerKind: count(0, 'Invoke Automatic'),
  InputBoxValidationSeverity: count(1, 'Info Warning Error'),
  LanguageStatusSeverity: count(0, 'Information Warning Error'),
  LogLevel: count(0, 'Off Trace Debug Info Warning Error'),
  NotebookCellExecutionState: count(1, 'Idle Pending Executing'),
  NotebookCellKind: count(1, 'Markup Code'),
  NotebookCellStatusBarAlignment: count(1, 'Left Right'),
  NotebookControllerAffinity: count(1, 'Default Preferred'),
  NotebookEditorRevealType: count(0, 'Default InCenter InCenterIfOutsideViewport AtTop'),
  OverviewRulerLane: { Left: 1, Center: 2, Right: 4, Full: 7 },
  ProgressLocation: { SourceControl: 1, Window: 10, Notification: 15 },
  QuickPickItemKind: { Separator: -1, Default: 0, '-1': 'Separator', 0: 'Default' },
  ShellQuoting: count(1, 'Escape Strong Weak'),
  SignatureHelpTriggerKind: count(1, 'Invoke TriggerCharacter ContentChange'),
  StatusBarAlignment: count(1, 'Left Right'),
  SymbolKind: count(0, 'File Module Namespace Package Class Method Property Field Constructor Enum Interface Function Variable Constant String Number Boolean Array Object Key Null EnumMember Struct Event Operator TypeParameter'),
  SymbolTag: count(1, 'Deprecated'),
  SyntaxTokenType: count(0, 'Other Comment String RegEx'),
  TaskPanelKind: count(1, 'Shared Dedicated New'),
  TaskRevealKind: count(1, 'Always Silent Never'),
  TaskScope: count(1, 'Global Workspace'),
  TerminalExitReason: count(0, 'Unknown Shutdown Process User Extension'),
  TerminalLocation: count(1, 'Panel Editor'),
  TerminalShellExecutionCommandLineConfidence: count(0, 'Low Medium High'),
  TestRunProfileKind: count(1, 'Run Debug Coverage'),
  TextDocumentChangeReason: count(1, 'Undo Redo'),
  TextDocumentSaveReason: count(1, 'Manual AfterDelay FocusOut'),
  TextEditorCursorStyle: count(1, 'Line Block Underline LineThin BlockOutline UnderlineThin'),
  TextEditorLineNumbersStyle: count(0, 'Off On Relative Interval'),
  TextEditorRevealType: count(0, 'Default InCenter InCenterIfOutsideViewport AtTop'),
  TextEditorSelectionChangeKind: count(1, 'Keyboard Mouse Command'),
  TreeItemCheckboxState: count(0, 'Unchecked Checked'),
  TreeItemCollapsibleState,
  UIKind: count(1, 'Desktop Web'),
  ViewColumn: { Active: -1, Beside: -2, One: 1, Two: 2, Three: 3, Four: 4, Five: 5, Six: 6, Seven: 7, Eight: 8, Nine: 9 },
  HoverVerbosityAction: count(0, 'Increase Decrease'),
};

module.exports = {
  setErrorHandler: (f) => (onError = f),
  CancellationTokenNone,
  plainSnippet,
  // Everything below is the API itself.
  types: {
    ...enums,
    BranchCoverage, Breakpoint, CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, CancellationError, CancellationTokenSource, CodeAction, CodeActionKind,
    CodeLens, Color, ColorInformation, ColorPresentation, CompletionItem, CompletionList, CustomExecution, DataTransfer, DataTransferItem, DebugAdapterExecutable,
    DebugAdapterInlineImplementation, DebugAdapterNamedPipeServer, DebugAdapterServer, DeclarationCoverage, Diagnostic, DiagnosticRelatedInformation, Disposable, DocumentDropEdit, DocumentDropOrPasteEditKind,
    DocumentHighlight, DocumentLink, DocumentPasteEdit, DocumentSymbol, EvaluatableExpression, EventEmitter, FileCoverage, FileDecoration, FileSystemError, FoldingRange,
    FunctionBreakpoint, Hover, InlayHint, InlayHintLabelPart, InlineCompletionItem, InlineCompletionList, InlineValueEvaluatableExpression, InlineValueText,
    InlineValueVariableLookup, LinkedEditingRanges, Location, MarkdownString, McpHttpServerDefinition, McpStdioServerDefinition, NotebookCellData, NotebookCellOutput,
    NotebookCellOutputItem, NotebookCellStatusBarItem, NotebookData, NotebookEdit, NotebookRange, ParameterInformation, Position, ProcessExecution, QuickInputButtons, Range,
    RelativePattern, Selection, SelectionRange, SemanticTokens, SemanticTokensBuilder, SemanticTokensEdit, SemanticTokensEdits, SemanticTokensLegend, ShellExecution, SignatureHelp,
    SignatureInformation, SnippetString, SnippetTextEdit, SourceBreakpoint, StatementCoverage, SymbolInformation, TabInputCustom, TabInputNotebook, TabInputNotebookDiff,
    TabInputTerminal, TabInputText, TabInputTextDiff, TabInputWebview, Task, TaskGroup, TelemetryTrustedValue, TerminalLink, TerminalProfile, TestCoverageCount,
    TestMessage, TestRunRequest, TestTag, TextEdit, ThemeColor, ThemeIcon, TreeItem, TypeHierarchyItem, Uri, VerboseHover, WorkspaceEdit,
  },
};
