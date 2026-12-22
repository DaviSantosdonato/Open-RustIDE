//! TextMate grammars, the ones VS Code extensions bring (`contributes.grammars`). The algorithm
//! follows `vscode-textmate`: a stack of open rules carried from line to line, the leftmost match
//! among the patterns of the top rule, `begin`/`end` and `begin`/`while` blocks, captures that may
//! be tokenized again, and injections. Regular expressions run on `fancy-regex` in Oniguruma mode.
//!
//! A `Tokenizer` belongs to one thread (see `worker`); only the line states leave it.

use fancy_regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A grammar an extension contributes.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// Languages highlighted with it; none for grammars only other grammars include.
    pub language: Option<String>,
    pub scope: String,
    pub path: PathBuf,
    /// Scopes of the grammars this one adds rules to.
    pub inject_to: Vec<String>,
}

/// A run of a line with one scope path, in bytes.
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub scope: &'static str,
}

type RuleId = usize;
type ReId = usize;
/// Capture groups of a match, in bytes.
type Caps = Vec<Option<(usize, usize)>>;

/// Lines longer than this are left without colors (VS Code: `editor.maxTokenizationLineLength`).
const MAX_LINE: usize = 20_000;
const LINE_TIME: Duration = Duration::from_millis(300);
/// Distinct scope paths kept; beyond it, deeper scopes repeat their parent's path.
const MAX_SCOPES: usize = 100_000;

// ----- line state ----------------------------------------------------------------------------

/// The rules open at the end of a line, innermost first.
#[derive(Debug, PartialEq)]
pub struct Frame {
    parent: Option<Stack>,
    rule: RuleId,
    /// Where the rule was entered and the `\G` position to go back to; -1 on other lines.
    enter: i64,
    anchor: i64,
    /// The rule's `begin` ended at the end of its line.
    captured_eol: bool,
    /// `end` or `while` with the back-references to `begin` filled in.
    end: Option<ReId>,
    name: &'static str,
    content: &'static str,
}
pub type Stack = Arc<Frame>;

/// A match: the rule it belongs to, the pattern and where it is.
type Candidate = (Option<RuleId>, ReId, (usize, usize));

impl Drop for Frame {
    // Deep nesting must not free recursively.
    fn drop(&mut self) {
        let mut next = self.parent.take();
        while let Some(f) = next {
            next = Arc::try_unwrap(f).ok().and_then(|mut f| f.parent.take());
        }
    }
}

fn with_content(s: &Stack, content: &'static str, end: Option<ReId>) -> Stack {
    Arc::new(Frame { parent: s.parent.clone(), rule: s.rule, enter: s.enter, anchor: s.anchor, captured_eol: s.captured_eol, end, name: s.name, content })
}

/// The stack as the next line sees it: positions of this line mean nothing there.
fn for_next_line(s: &Stack) -> Stack {
    let mut frames = Vec::new();
    let mut at = Some(s);
    while let Some(f) = at {
        if f.enter < 0 && f.anchor < 0 {
            break;
        }
        frames.push(f);
        at = f.parent.as_ref();
    }
    let mut out = at.cloned();
    for f in frames.into_iter().rev() {
        out = Some(Arc::new(Frame {
            parent: out,
            rule: f.rule,
            enter: -1,
            anchor: -1,
            captured_eol: f.captured_eol,
            end: f.end,
            name: f.name,
            content: f.content,
        }));
    }
    out.unwrap()
}

// ----- rules ---------------------------------------------------------------------------------

/// Named rules in reach: a rule's own `repository` first, then its grammar's.
struct Repo {
    map: &'static Map<String, Value>,
    parent: Option<Rc<Repo>>,
}

#[derive(Clone)]
struct Place {
    /// The grammar the rule is written in (`$self`).
    grammar: &'static Value,
    repo: Option<Rc<Repo>>,
}

enum Kind {
    Match(ReId),
    BeginEnd {
        begin: ReId,
        end: ReId,
        end_refs: bool,
        end_last: bool,
    },
    BeginWhile {
        begin: ReId,
        cond: ReId,
        cond_refs: bool,
    },
    /// Only a list of other rules.
    Group,
}

#[derive(Clone)]
struct Capture {
    name: Option<&'static str>,
    /// Rules the captured text is tokenized with.
    patterns: Option<RuleId>,
}
type Captures = Rc<Vec<Option<Capture>>>;

struct Rule {
    kind: Kind,
    raw: &'static Value,
    place: Place,
    name: Option<&'static str>,
    content: Option<&'static str>,
    /// `begin` (or `match`) captures and `end`/`while` captures, read on first use.
    caps: [Option<Captures>; 2],
    /// The rules to try inside this one, groups flattened; found on first use.
    flat: Option<Rc<Vec<RuleId>>>,
}

struct Pattern {
    source: String,
    has_a: bool,
    has_g: bool,
    has_caret: bool,
    /// One per use of `\A` and `\G`: (allowed `\A`) + 2 * (allowed `\G`).
    compiled: [Option<Option<Rc<Regex>>>; 4],
}

/// What a pattern found on the current line: searched from, then where it matched.
#[derive(Clone, Copy)]
struct Found {
    line: u64,
    variant: usize,
    from: usize,
    at: Option<(usize, usize)>,
}

struct Injection {
    selector: Vec<Selector>,
    /// `L:` wins over the grammar's own rules at the same place.
    left: bool,
    rule: RuleId,
}

struct Grammar {
    root: RuleId,
    scope: &'static str,
    injections: Vec<Injection>,
}

pub struct Tokenizer {
    sources: Vec<Source>,
    raw: HashMap<String, Option<&'static Value>>,
    grammars: HashMap<String, Option<Rc<Grammar>>>,
    /// Rules by the address of their JSON and the grammar being read (`$base` changes with it).
    ids: HashMap<(usize, usize), RuleId>,
    rules: Vec<Rule>,
    res: Vec<Pattern>,
    re_ids: HashMap<String, ReId>,
    found: Vec<Option<Found>>,
    scopes: HashMap<String, &'static str>,
    line: u64,
    base: &'static Value,
    /// Patterns the engine refused, with the reason; their rules never match.
    pub refused: Vec<(String, String)>,
}

static NOTHING: Value = Value::Null;

impl Tokenizer {
    pub fn new(sources: Vec<Source>) -> Self {
        Tokenizer {
            sources,
            raw: HashMap::new(),
            grammars: HashMap::new(),
            ids: HashMap::new(),
            rules: Vec::new(),
            res: Vec::new(),
            re_ids: HashMap::new(),
            found: Vec::new(),
            scopes: HashMap::new(),
            line: 0,
            base: &NOTHING,
            refused: Vec::new(),
        }
    }

    fn intern(&mut self, s: &str) -> &'static str {
        if let Some(k) = self.scopes.get(s) {
            return k;
        }
        let k: &'static str = Box::leak(s.to_string().into_boxed_str());
        self.scopes.insert(s.to_string(), k);
        k
    }

    fn push_scope(&mut self, path: &'static str, name: Option<&str>) -> &'static str {
        match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) if self.scopes.len() < MAX_SCOPES => self.intern(&format!("{path} {n}")),
            _ => path,
        }
    }

    /// The grammar file of a scope. Kept for the life of the program: rules point into it.
    fn raw(&mut self, scope: &str) -> Option<&'static Value> {
        if let Some(v) = self.raw.get(scope) {
            return *v;
        }
        let v = self.sources.iter().rev().find(|s| s.scope == scope).and_then(|s| read_grammar(&s.path)).map(|v| &*Box::leak(Box::new(v)));
        self.raw.insert(scope.to_string(), v);
        v
    }

    fn grammar(&mut self, language: &str) -> Option<Rc<Grammar>> {
        if let Some(g) = self.grammars.get(language) {
            return g.clone();
        }
        let g = self.load(language).map(Rc::new);
        self.grammars.insert(language.to_string(), g.clone());
        g
    }

    fn load(&mut self, language: &str) -> Option<Grammar> {
        let scope = self.sources.iter().rev().find(|s| s.language.as_deref() == Some(language))?.scope.clone();
        let raw = self.raw(&scope)?;
        self.base = raw;
        let root = self.root(raw);
        let mut injections = Vec::new();
        let place = top(raw);
        for (sel, rule) in raw["injections"].as_object().into_iter().flatten() {
            let rule = self.rule(rule, &place);
            self.inject(sel, rule, &mut injections);
        }
        for s in self.sources.clone().iter().filter(|s| s.inject_to.contains(&scope)) {
            if let Some(v) = self.raw(&s.scope) {
                let rule = self.root(v);
                self.inject(v["injectionSelector"].as_str().unwrap_or(&s.scope), rule, &mut injections);
            }
        }
        Some(Grammar { root, scope: self.intern(&scope), injections })
    }

    fn inject(&self, selector: &str, rule: RuleId, out: &mut Vec<Injection>) {
        for part in split_top(selector, ',') {
            let part = part.trim();
            let (left, rest) = match part.get(..2) {
                Some("L:") => (true, &part[2..]),
                Some("R:") | Some("B:") => (false, &part[2..]),
                _ => (false, part),
            };
            out.push(Injection { selector: Selector::parse(rest), left, rule });
        }
    }

    fn root(&mut self, raw: &'static Value) -> RuleId {
        self.rule(raw, &top(raw))
    }

    fn rule(&mut self, raw: &'static Value, place: &Place) -> RuleId {
        let key = (raw as *const Value as usize, self.base as *const Value as usize);
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        let place = match raw["repository"].as_object() {
            Some(map) if !std::ptr::eq(raw, place.grammar) => Place { grammar: place.grammar, repo: Some(Rc::new(Repo { map, parent: place.repo.clone() })) },
            _ => place.clone(),
        };
        let s = |k: &str| raw[k].as_str();
        let kind = if let Some(m) = s("match") {
            Kind::Match(self.re(m))
        } else if let Some(b) = s("begin") {
            let begin = self.re(b);
            match s("while") {
                Some(w) => Kind::BeginWhile { begin, cond: self.re(w), cond_refs: has_refs(w) },
                None => {
                    // Without an `end` the block only closes with its parent.
                    let e = s("end").unwrap_or("(?!)");
                    let last = raw["applyEndPatternLast"] == 1 || raw["applyEndPatternLast"] == true;
                    Kind::BeginEnd { begin, end: self.re(e), end_refs: has_refs(e), end_last: last }
                }
            }
        } else {
            Kind::Group
        };
        let id = self.rules.len();
        self.rules.push(Rule { kind, raw, place, name: s("name"), content: s("contentName"), caps: [None, None], flat: None });
        self.ids.insert(key, id);
        id
    }

    /// The rule an `include` names.
    fn include(&mut self, name: &str, place: &Place) -> Option<RuleId> {
        if name == "$self" {
            return Some(self.root(place.grammar));
        }
        if name == "$base" {
            return Some(self.root(self.base));
        }
        if let Some(key) = name.strip_prefix('#') {
            let mut repo = place.repo.clone();
            while let Some(r) = repo {
                if let Some(v) = r.map.get(key) {
                    let place = Place { grammar: place.grammar, repo: Some(r) };
                    return Some(self.rule(v, &place));
                }
                repo = r.parent.clone();
            }
            return None;
        }
        let (scope, key) = name.split_once('#').map(|(a, b)| (a, Some(b))).unwrap_or((name, None));
        let raw = self.raw(scope)?;
        match key {
            None => Some(self.root(raw)),
            Some(k) => Some(self.rule(raw["repository"].get(k)?, &top(raw))),
        }
    }

    /// The rules to try inside `id`, in order, with groups and includes opened up.
    fn inside(&mut self, id: RuleId) -> Rc<Vec<RuleId>> {
        if let Some(f) = &self.rules[id].flat {
            return f.clone();
        }
        let mut out = Vec::new();
        self.flatten(id, &mut out, &mut Vec::new());
        let mut seen = std::collections::HashSet::new();
        out.retain(|r| seen.insert(*r));
        let f = Rc::new(out);
        self.rules[id].flat = Some(f.clone());
        f
    }

    fn flatten(&mut self, id: RuleId, out: &mut Vec<RuleId>, open: &mut Vec<RuleId>) {
        if open.contains(&id) || open.len() > 200 {
            return;
        }
        open.push(id);
        let (raw, place) = (self.rules[id].raw, self.rules[id].place.clone());
        for p in raw["patterns"].as_array().into_iter().flatten() {
            if p["disabled"] == 1 || p["disabled"] == true {
                continue;
            }
            let child = match p["include"].as_str() {
                Some(name) => self.include(name, &place),
                None => Some(self.rule(p, &place)),
            };
            let Some(c) = child else { continue };
            if matches!(self.rules[c].kind, Kind::Group) {
                self.flatten(c, out, open);
            } else {
                out.push(c);
            }
        }
        open.pop();
    }

    fn captures_of(&mut self, id: RuleId, closing: bool) -> Captures {
        if let Some(c) = &self.rules[id].caps[closing as usize] {
            return c.clone();
        }
        let raw = self.rules[id].raw;
        let own = match (&self.rules[id].kind, closing) {
            (Kind::Match(_), _) => "captures",
            (Kind::BeginWhile { .. }, true) => "whileCaptures",
            (_, true) => "endCaptures",
            (_, false) => "beginCaptures",
        };
        let v = if raw[own].is_null() { &raw["captures"] } else { &raw[own] };
        let place = self.rules[id].place.clone();
        let mut out: Vec<Option<Capture>> = Vec::new();
        let list: Vec<(usize, &'static Value)> = match v {
            Value::Object(o) => o.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect(),
            Value::Array(a) => a.iter().enumerate().collect(),
            _ => Vec::new(),
        };
        for (i, c) in list.into_iter().filter(|c| c.0 < 1000) {
            if out.len() <= i {
                out.resize(i + 1, None);
            }
            let patterns = c["patterns"].is_array().then(|| self.rule(c, &place));
            out[i] = Some(Capture { name: c["name"].as_str(), patterns });
        }
        let out = Rc::new(out);
        self.rules[id].caps[closing as usize] = Some(out.clone());
        out
    }

    // ----- regular expressions ---------------------------------------------------------------

    fn re(&mut self, source: &str) -> ReId {
        if let Some(&i) = self.re_ids.get(source) {
            return i;
        }
        let i = self.res.len();
        self.res.push(Pattern {
            source: source.to_string(),
            has_a: source.contains("\\A"),
            has_g: source.contains("\\G"),
            has_caret: source.contains('^'),
            compiled: Default::default(),
        });
        self.found.push(None);
        self.re_ids.insert(source.to_string(), i);
        i
    }

    fn compiled(&mut self, id: ReId, variant: usize) -> Option<Rc<Regex>> {
        let p = &mut self.res[id];
        if let Some(r) = &p.compiled[variant] {
            return r.clone();
        }
        let src = translate(&p.source, variant & 1 != 0, variant & 2 != 0);
        // The limits keep a hostile or huge pattern from eating the memory; it is skipped instead.
        let r = RegexBuilder::new(&src)
            .oniguruma_mode(true)
            // In Oniguruma `^` and `$` always mean the ends of a line.
            .multi_line(true)
            .max_prog_size(200_000)
            .delegate_size_limit(10_000_000)
            .delegate_dfa_size_limit(20_000_000)
            .backtrack_limit(1_000_000)
            .build();
        let r = match r {
            Ok(r) => Some(Rc::new(r)),
            Err(e) => {
                self.refused.push((src, e.to_string()));
                None
            }
        };
        p.compiled[variant] = Some(r.clone());
        r
    }

    fn variant(&self, id: ReId, ctx: &Ctx, pos: usize) -> usize {
        let p = &self.res[id];
        (p.has_a && ctx.first_line) as usize | ((p.has_g && ctx.anchor == pos as i64) as usize) << 1
    }

    /// The first match of a pattern from `pos` on, remembered while the line is read.
    fn find(&mut self, id: ReId, text: &str, ctx: &Ctx, pos: usize) -> Option<(usize, usize)> {
        let variant = self.variant(id, ctx, pos);
        let at_anchor = variant & 2 != 0;
        if let Some(f) = self.found[id].filter(|f| f.line == self.line && f.variant == variant && f.from <= pos && !at_anchor) {
            match f.at {
                None => return None,
                Some(m) if m.0 >= pos => return Some(m),
                _ => {}
            }
        }
        let at = self.compiled(id, variant).and_then(|r| r.find_from_pos(text, pos).ok().flatten().map(|m| (m.start(), m.end())));
        // In Oniguruma `^` does not hold after the line break that ends the text.
        let at = at.filter(|m| !(self.res[id].has_caret && m.0 == text.len() && text.ends_with('\n')));
        self.found[id] = Some(Found { line: self.line, variant, from: pos, at });
        at
    }

    fn capture(&mut self, id: ReId, text: &str, ctx: &Ctx, pos: usize) -> Caps {
        let variant = self.variant(id, ctx, pos);
        let caps = self.compiled(id, variant).and_then(|r| r.captures_from_pos(text, pos).ok().flatten());
        caps.map(|c| (0..c.len()).map(|i| c.get(i).map(|m| (m.start(), m.end()))).collect()).unwrap_or_default()
    }

    // ----- tokenizing ------------------------------------------------------------------------

    /// Tokenizes a line from the state the one before left (None at the start of the file).
    /// None when the language has no grammar.
    pub fn line(&mut self, language: &str, line: &str, state: Option<&Stack>) -> Option<(Vec<Span>, Stack)> {
        let g = self.grammar(language)?;
        self.base = self.rules[g.root].raw;
        let first_line = state.is_none();
        let stack = state.cloned().unwrap_or_else(|| {
            Arc::new(Frame { parent: None, rule: g.root, enter: -1, anchor: -1, captured_eol: false, end: None, name: g.scope, content: g.scope })
        });
        if line.len() > MAX_LINE {
            return Some((Vec::new(), stack));
        }
        self.line += 1;
        let text = format!("{line}\n");
        let mut out = Out { spans: Vec::new(), at: 0, deadline: Instant::now() + LINE_TIME };
        let stack = self.run(&g, &text, first_line, 0, stack, &mut out, true);
        let n = line.len();
        out.spans.retain_mut(|s| {
            s.end = s.end.min(n);
            s.start < s.end
        });
        Some((out.spans, for_next_line(&stack)))
    }

    #[allow(clippy::too_many_arguments)]
    fn run(&mut self, g: &Rc<Grammar>, text: &str, first_line: bool, mut pos: usize, mut stack: Stack, out: &mut Out, check_while: bool) -> Stack {
        let len = text.len();
        let mut ctx = Ctx { first_line, anchor: -1 };
        if check_while {
            ctx.anchor = if stack.captured_eol { 0 } else { -1 };
            // `while` blocks go on only if every one of them, outermost first, matches here.
            let mut open = Vec::new();
            let mut at = Some(&stack);
            while let Some(f) = at {
                if let Kind::BeginWhile { cond, .. } = self.rules[f.rule].kind {
                    open.push((f.clone(), f.end.unwrap_or(cond)));
                }
                at = f.parent.as_ref();
            }
            for (f, cond) in open.into_iter().rev() {
                match self.find(cond, text, &ctx, pos) {
                    Some((s, e)) => {
                        let caps = self.capture(cond, text, &ctx, pos);
                        out.produce(f.content, s);
                        let rules = self.captures_of(f.rule, true);
                        self.handle(g, text, first_line, &f, &rules, &caps, out);
                        out.produce(f.content, e);
                        ctx.anchor = e as i64;
                        if e > pos {
                            pos = e;
                            ctx.first_line = false;
                        }
                    }
                    None => {
                        if let Some(p) = &f.parent {
                            stack = p.clone();
                        }
                        break;
                    }
                }
            }
        }
        loop {
            if Instant::now() > out.deadline {
                out.produce(stack.content, len);
                return stack;
            }
            let Some((rule, re, (start, end))) = self.next_match(g, text, &ctx, pos, &stack) else {
                out.produce(stack.content, len);
                return stack;
            };
            let caps = self.capture(re, text, &ctx, pos);
            let advanced = end > pos;
            out.produce(stack.content, start);
            match rule {
                // The `end` of the open block.
                None => {
                    let named = with_content(&stack, stack.name, stack.end);
                    let rules = self.captures_of(stack.rule, true);
                    self.handle(g, text, ctx.first_line, &named, &rules, &caps, out);
                    out.produce(named.content, end);
                    ctx.anchor = stack.anchor;
                    // Entered and left without moving: the grammar would loop here forever.
                    let stuck = !advanced && stack.enter == pos as i64;
                    match stack.parent.clone() {
                        Some(p) if !stuck => stack = p,
                        _ => {
                            out.produce(stack.content, len);
                            return stack;
                        }
                    }
                }
                Some(id) => {
                    let name = self.rules[id].name.map(|n| fill_name(n, text, &caps));
                    let scope = self.push_scope(stack.content, name.as_deref());
                    let frame = Frame {
                        parent: Some(stack.clone()),
                        rule: id,
                        enter: pos as i64,
                        anchor: ctx.anchor,
                        captured_eol: end == len,
                        end: None,
                        name: scope,
                        content: scope,
                    };
                    let before = std::mem::replace(&mut stack, Arc::new(frame));
                    let rules = self.captures_of(id, false);
                    self.handle(g, text, ctx.first_line, &stack, &rules, &caps, out);
                    out.produce(stack.content, end);
                    let closing = match self.rules[id].kind {
                        Kind::BeginEnd { end, end_refs, .. } => Some((end, end_refs)),
                        Kind::BeginWhile { cond, cond_refs, .. } => Some((cond, cond_refs)),
                        _ => None,
                    };
                    match closing {
                        Some((close, refs)) => {
                            ctx.anchor = end as i64;
                            let content = self.rules[id].content.map(|n| fill_name(n, text, &caps));
                            let inner = self.push_scope(scope, content.as_deref());
                            let close = refs.then(|| {
                                let src = fill_refs(&self.res[close].source, text, &caps);
                                self.re(&src)
                            });
                            stack = with_content(&stack, inner, close);
                            if !advanced && before.rule == stack.rule && before.enter == stack.enter {
                                out.produce(before.content, len);
                                return before;
                            }
                        }
                        None => {
                            stack = before;
                            if !advanced {
                                stack = stack.parent.clone().unwrap_or(stack);
                                out.produce(stack.content, len);
                                return stack;
                            }
                        }
                    }
                }
            }
            if end > pos {
                pos = end;
                ctx.first_line = false;
            }
        }
    }

    /// The leftmost match from `pos`: the rule it opens (None for the end of the open block), the
    /// pattern and where it matched. The earlier rule wins a tie.
    fn next_match(&mut self, g: &Rc<Grammar>, text: &str, ctx: &Ctx, pos: usize, stack: &Stack) -> Option<(Option<RuleId>, ReId, (usize, usize))> {
        let mut best: Option<(Option<RuleId>, ReId, (usize, usize))> = None;
        let mut end_last = None;
        if let Kind::BeginEnd { end, end_last: last, .. } = self.rules[stack.rule].kind {
            let end = stack.end.unwrap_or(end);
            if last {
                end_last = Some(end);
            } else {
                best = self.find(end, text, ctx, pos).map(|m| (None, end, m));
            }
        }
        let rules = self.inside(stack.rule);
        self.try_rules(&rules, text, ctx, pos, &mut best);
        if let Some(end) = end_last {
            if let Some(m) = self.find(end, text, ctx, pos).filter(|m| best.is_none_or(|b| m.0 < b.2 .0)) {
                best = Some((None, end, m));
            }
        }
        if g.injections.is_empty() {
            return best;
        }
        let mut injected: Option<(bool, Candidate)> = None;
        for i in &g.injections {
            if !i.selector.iter().any(|s| s.matches(stack.content)) {
                continue;
            }
            let rules = if matches!(self.rules[i.rule].kind, Kind::Group) { self.inside(i.rule) } else { Rc::new(vec![i.rule]) };
            let mut b = None;
            self.try_rules(&rules, text, ctx, pos, &mut b);
            if let Some(b) = b.filter(|b| injected.is_none_or(|(_, x)| b.2 .0 < x.2 .0)) {
                injected = Some((i.left, b));
            }
        }
        match (best, injected) {
            (Some(b), Some((left, i))) if i.2 .0 < b.2 .0 || (left && i.2 .0 == b.2 .0) => Some(i),
            (None, Some((_, i))) => Some(i),
            (b, _) => b,
        }
    }

    fn try_rules(&mut self, rules: &[RuleId], text: &str, ctx: &Ctx, pos: usize, best: &mut Option<(Option<RuleId>, ReId, (usize, usize))>) {
        for &id in rules {
            // Nothing can come before the current position.
            if best.is_some_and(|b| b.2 .0 == pos) {
                return;
            }
            let re = match self.rules[id].kind {
                Kind::Match(r) => r,
                Kind::BeginEnd { begin, .. } | Kind::BeginWhile { begin, .. } => begin,
                Kind::Group => continue,
            };
            if let Some(m) = self.find(re, text, ctx, pos).filter(|m| best.is_none_or(|b| m.0 < b.2 .0)) {
                *best = Some((Some(id), re, m));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle(&mut self, g: &Rc<Grammar>, text: &str, first_line: bool, stack: &Stack, rules: &Captures, caps: &Caps, out: &mut Out) {
        let Some(max) = caps.first().copied().flatten().map(|c| c.1) else { return };
        let mut open: Vec<(&'static str, usize)> = Vec::new();
        for (rule, cap) in rules.iter().zip(caps) {
            let (Some(rule), Some((s, e))) = (rule, *cap) else { continue };
            if s == e {
                continue;
            }
            if s > max {
                break;
            }
            while let Some(&(scope, end)) = open.last().filter(|o| o.1 <= s) {
                out.produce(scope, end);
                open.pop();
            }
            let here = open.last().map(|o| o.0).unwrap_or(stack.content);
            out.produce(here, s);
            let name = rule.name.map(|n| fill_name(n, text, caps));
            if let Some(inner) = rule.patterns {
                // From the block's scope, not the outer capture's: grammars count on it.
                let scope = self.push_scope(stack.content, name.as_deref());
                let frame = Frame {
                    parent: Some(stack.clone()),
                    rule: inner,
                    enter: s as i64,
                    anchor: -1,
                    captured_eol: false,
                    end: None,
                    name: scope,
                    content: scope,
                };
                // A shorter text: what the patterns found on the whole line does not hold here.
                self.line += 1;
                self.run(g, &text[..e], first_line && s == 0, s, Arc::new(frame), out, false);
                self.line += 1;
                continue;
            }
            if rule.name.is_some() {
                let scope = self.push_scope(here, name.as_deref());
                open.push((scope, e));
            }
        }
        while let Some((scope, end)) = open.pop() {
            out.produce(scope, end);
        }
    }
}

struct Ctx {
    first_line: bool,
    anchor: i64,
}

struct Out {
    spans: Vec<Span>,
    at: usize,
    deadline: Instant,
}

impl Out {
    fn produce(&mut self, scope: &'static str, end: usize) {
        if end <= self.at {
            return;
        }
        match self.spans.last_mut() {
            Some(l) if l.scope == scope => l.end = end,
            _ => self.spans.push(Span { start: self.at, end, scope }),
        }
        self.at = end;
    }
}

fn top(raw: &'static Value) -> Place {
    Place { grammar: raw, repo: raw["repository"].as_object().map(|map| Rc::new(Repo { map, parent: None })) }
}

// ----- pattern text --------------------------------------------------------------------------

/// Whether an `end`/`while` refers to groups of its `begin` (`\1`).
fn has_refs(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'\\' {
            if b[i + 1].is_ascii_digit() {
                return true;
            }
            i += 1;
        }
        i += 1;
    }
    false
}

/// Fills `\1` of an `end` with the text `begin` captured, taken literally.
fn fill_refs(s: &str, text: &str, caps: &Caps) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut n = None;
        while let Some(d) = it.peek().and_then(|c| c.to_digit(10)) {
            n = Some(n.unwrap_or(0usize).saturating_mul(10) + d as usize);
            it.next();
        }
        match n {
            Some(n) => {
                for c in caps.get(n).copied().flatten().map(|(a, b)| &text[a..b]).unwrap_or("").chars() {
                    if "-\\{}*+?|^$.,[]()# \t\n".contains(c) {
                        out.push('\\');
                    }
                    out.push(if c == '\n' { 'n' } else { c });
                }
            }
            None => {
                out.push('\\');
                out.extend(it.next());
            }
        }
    }
    out
}

/// Fills `$1` and `${1:/downcase}` of a scope name.
fn fill_name(name: &'static str, text: &str, caps: &Caps) -> std::borrow::Cow<'static, str> {
    if !name.contains('$') {
        return name.into();
    }
    let mut out = String::new();
    let mut rest: &str = name;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let braced = rest.starts_with('{');
        let body = if braced { &rest[1..] } else { rest };
        let digits = body.bytes().take_while(|b| b.is_ascii_digit()).count();
        let Ok(n) = body[..digits].parse::<usize>() else {
            out.push('$');
            continue;
        };
        let mut op = "";
        rest = &body[digits..];
        if braced {
            let close = rest.find('}').unwrap_or(rest.len());
            op = &rest[..close];
            rest = rest.get(close + 1..).unwrap_or("");
        }
        // Dots at the start would make an empty scope segment; spaces would split the name.
        let t = caps.get(n).copied().flatten().map(|(a, b)| text[a..b].trim().trim_start_matches('.')).unwrap_or("");
        out.push_str(&match op {
            ":/downcase" => t.to_lowercase(),
            ":/upcase" => t.to_uppercase(),
            _ => t.to_string(),
        });
    }
    out.push_str(rest);
    out.into()
}

/// Rewrites what only makes sense with the position known (`\A`, `\G`) and the few Oniguruma
/// forms the engine does not read.
fn translate(s: &str, allow_a: bool, allow_g: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('A') if !allow_a => out.push_str("(?!)"),
            Some('G') if !allow_g => out.push_str("(?!)"),
            Some('z') => out.push_str(r"$(?!\n)(?<!\n)"),
            // `\x{85 2028}`: several characters in one escape.
            Some('x') if it.peek() == Some(&'{') => {
                it.next();
                let body: String = it.by_ref().take_while(|c| *c != '}').collect();
                for h in body.split_whitespace() {
                    out.push_str(&format!("\\x{{{h}}}"));
                }
            }
            Some(c) => {
                out.push('\\');
                out.push(c);
            }
            None => out.push('\\'),
        }
    }
    // Text here is always valid, so there are no surrogates to match (YAML excludes them).
    out.replace(r"\p{Surrogate}", "")
}

// ----- scope selectors (injections) ----------------------------------------------------------

/// `source.js meta.x -comment`: every scope in this order, and none of the excluded.
#[derive(Debug, Default)]
struct Selector {
    path: Vec<String>,
    not: Vec<Selector>,
    any: Vec<Vec<Selector>>,
}

/// Splits at `sep` outside parentheses.
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut depth, mut from, mut out) = (0i32, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c == sep && depth == 0 => {
                out.push(&s[from..i]);
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

impl Selector {
    /// The alternatives of a selector (`a | b`, `a, b`).
    fn parse(s: &str) -> Vec<Selector> {
        split_top(s, ',').into_iter().flat_map(|p| split_top(p, '|')).filter(|p| !p.trim().is_empty()).map(Self::one).collect()
    }

    fn one(s: &str) -> Selector {
        let mut out = Selector::default();
        let mut negate = false;
        let mut rest = s.trim_start();
        while !rest.is_empty() {
            if let Some(r) = rest.strip_prefix('-') {
                negate = true;
                rest = r.trim_start();
                continue;
            }
            let (token, after) = if rest.starts_with('(') {
                let mut depth = 0;
                let end = rest.char_indices().find(|(_, c)| {
                    depth += match c {
                        '(' => 1,
                        ')' => -1,
                        _ => 0,
                    };
                    depth == 0
                });
                let end = end.map(|e| e.0).unwrap_or(rest.len() - 1);
                (Self::parse(&rest[1..end.max(1)]), &rest[end + 1..])
            } else {
                let end = rest.find([' ', '(']).unwrap_or(rest.len());
                (vec![Selector { path: vec![rest[..end].to_string()], ..Default::default() }], &rest[end..])
            };
            match negate {
                true => out.not.extend(token),
                false if token.len() == 1 && token[0].not.is_empty() && token[0].any.is_empty() => out.path.extend(token.into_iter().flat_map(|t| t.path)),
                false => out.any.push(token),
            }
            negate = false;
            rest = after.trim_start();
        }
        out
    }

    fn matches(&self, scopes: &str) -> bool {
        let mut it = scopes.split(' ');
        self.path.iter().all(|p| *p == "*" || it.any(|s| s.strip_prefix(p.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('.'))))
            && self.any.iter().all(|a| a.iter().any(|s| s.matches(scopes)))
            && !self.not.iter().any(|s| s.matches(scopes))
    }
}

// ----- files ---------------------------------------------------------------------------------

/// Reads a grammar: JSON, or the older XML property list (`.tmLanguage`).
fn read_grammar(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('<') {
        plist(text)
    } else {
        serde_json::from_str(text).ok()
    }
}

fn plist(text: &str) -> Option<Value> {
    /// The next tag and the text before it.
    fn tag<'a>(s: &mut &'a str) -> Option<(&'a str, &'a str)> {
        loop {
            let a = s.find('<')?;
            let before = &s[..a];
            if let Some(rest) = s[a..].strip_prefix("<!--") {
                *s = &rest[rest.find("-->")? + 3..];
                continue;
            }
            let b = a + s[a..].find('>')?;
            let t = &s[a + 1..b];
            *s = &s[b + 1..];
            if !t.starts_with(['?', '!']) {
                return Some((before, t));
            }
        }
    }
    fn unescape(s: &str) -> String {
        s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#10;", "\n").replace("&amp;", "&")
    }
    fn value(t: &str, s: &mut &str, depth: usize) -> Option<Value> {
        if depth > 200 {
            return None;
        }
        Some(match t {
            "dict" => {
                let mut m = Map::new();
                loop {
                    match tag(s)?.1 {
                        "/dict" => return Some(Value::Object(m)),
                        "key" => {
                            let k = unescape(tag(s)?.0);
                            let t = tag(s)?.1;
                            m.insert(k, value(t, s, depth + 1)?);
                        }
                        _ => return None,
                    }
                }
            }
            "array" => {
                let mut a = Vec::new();
                loop {
                    match tag(s)?.1 {
                        "/array" => return Some(Value::Array(a)),
                        t => a.push(value(t, s, depth + 1)?),
                    }
                }
            }
            "dict/" | "dict /" => Value::Object(Map::new()),
            "array/" | "array /" => Value::Array(Vec::new()),
            "true/" | "true /" => Value::Bool(true),
            "false/" | "false /" => Value::Bool(false),
            "string/" | "string /" => Value::String(String::new()),
            "integer" | "real" => serde_json::from_str(tag(s)?.0.trim()).unwrap_or(Value::Null),
            _ => Value::String(unescape(tag(s)?.0)),
        })
    }
    let mut s = text;
    loop {
        let (_, t) = tag(&mut s)?;
        if !t.starts_with("plist") {
            return value(t, &mut s, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokenizer(name: &str, grammars: &[(&str, &str, &str)]) -> Tokenizer {
        let dir = std::env::temp_dir().join(format!("rustide-tm-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sources = grammars.iter().enumerate().map(|(i, (lang, scope, text))| {
            let path = dir.join(format!("{i}.json"));
            std::fs::write(&path, text).unwrap();
            let v = if text.starts_with('<') { Value::Null } else { serde_json::from_str::<Value>(text).unwrap() };
            let inject_to = v["test_to"].as_str().map(|s| vec![s.to_string()]).unwrap_or_default();
            Source { language: (!lang.is_empty()).then(|| lang.to_string()), scope: scope.to_string(), path, inject_to }
        });
        Tokenizer::new(sources.collect())
    }

    /// Tokenizes the lines and returns (text, scope path) of each token.
    fn all(t: &mut Tokenizer, lang: &str, lines: &[&str]) -> Vec<Vec<(String, &'static str)>> {
        let mut st = None;
        lines
            .iter()
            .map(|l| {
                let (spans, s) = t.line(lang, l, st.as_ref()).unwrap();
                st = Some(s);
                spans.iter().map(|s| (l[s.start..s.end].to_string(), s.scope)).collect()
            })
            .collect()
    }

    #[test]
    fn blocks_captures_and_back_references() {
        let g = r##"{"scopeName":"source.t","patterns":[{"include":"#all"}],"repository":{"all":{"patterns":[
            {"name":"string.heredoc.t","contentName":"meta.body.t","begin":"<<(\\w+)","end":"^\\1$","beginCaptures":{"1":{"name":"keyword.${1:/downcase}.t"}}},
            {"match":"(fn)\\s+(\\w+)","captures":{"1":{"name":"storage.t"},"2":{"name":"entity.t"}}},
            {"begin":"/\\*","end":"\\*/","name":"comment.block.t"},
            {"begin":"\\(","end":"\\)","name":"meta.paren.t","patterns":[{"include":"$self"},{"match":"\\G\\w","name":"first.t"}]}]}}}"##;
        let mut t = tokenizer("blocks", &[("t", "source.t", g)]);
        let r = all(&mut t, "t", &["fn go", "a <<EOF b", "EOFx", "EOF", "/* x", "y */ z", "(ab(c)"]);
        assert_eq!(r[0], [("fn".into(), "source.t storage.t"), (" ".into(), "source.t"), ("go".into(), "source.t entity.t")]);
        assert_eq!(r[1][2], ("EOF".into(), "source.t string.heredoc.t keyword.eof.t"));
        assert_eq!(r[2], [("EOFx".into(), "source.t string.heredoc.t meta.body.t")]);
        assert_eq!(r[3], [("EOF".into(), "source.t string.heredoc.t")]);
        assert_eq!(r[5], [("y */".into(), "source.t comment.block.t"), (" z".into(), "source.t")]);
        // `\G` is right after the parenthesis, not anywhere.
        let firsts: Vec<&str> = r[6].iter().filter(|x| x.1.ends_with("first.t")).map(|x| x.0.as_str()).collect();
        assert_eq!(firsts, ["a", "c"]);
    }

    #[test]
    fn while_blocks_other_grammars_and_injections() {
        let md = r##"{"scopeName":"text.m","patterns":[{"begin":"^>","while":"^>","name":"quote.m","patterns":[{"include":"source.i"}]},{"include":"source.missing"}]}"##;
        let i = r##"{"scopeName":"source.i","patterns":[{"match":"\\d+","name":"constant.numeric.i"}]}"##;
        let j = r##"{"scopeName":"todo","test_to":"text.m","injectionSelector":"L:text.m -quote","patterns":[{"match":"TODO","name":"todo.mark"}]}"##;
        let mut t = tokenizer("while", &[("m", "text.m", md), ("", "source.i", i), ("", "todo", j)]);
        let r = all(&mut t, "m", &["> a 12", "> 3 TODO", "4 TODO"]);
        assert_eq!(r[0][1], ("12".into(), "text.m quote.m constant.numeric.i"));
        assert!(r[1].iter().any(|x| x.0 == "3" && x.1.ends_with("numeric.i")));
        assert!(!r[1].iter().any(|x| x.1.ends_with("todo.mark")), "excluded inside the quote");
        assert_eq!(r[2], [("4 ".into(), "text.m"), ("TODO".into(), "text.m todo.mark")]);
        assert!(t.line("nada", "x", None).is_none());
    }

    #[test]
    fn property_lists_empty_matches_and_bad_patterns() {
        let p = r#"<?xml version="1.0"?><!DOCTYPE plist><plist version="1.0"><dict><key>scopeName</key><string>source.p</string><key>patterns</key>
            <array><dict><key>match</key><string>(</string></dict><dict><key>begin</key><string>(?=x)</string><key>end</key><string>(?=x)</string></dict>
            <dict><key>match</key><string>&lt;\w&gt;</string><key>name</key><string>tag.p</string></dict></array></dict></plist>"#;
        let mut t = tokenizer("plist", &[("p", "source.p", p)]);
        let r = all(&mut t, "p", &["<a> é <b>", "xx"]);
        assert_eq!(r[0].iter().filter(|x| x.1 == "source.p tag.p").count(), 2);
        assert_eq!(r[1], [("xx".into(), "source.p")], "rules that never move must not hang");
    }
}
