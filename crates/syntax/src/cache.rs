//! Tokens of a document, line by line, kept until an edit changes them.
//!
//! The built-in lexers are fast enough to run while drawing. TextMate grammars are not (their
//! patterns compile on first use), so one thread runs them for every document: `tokens` answers
//! with what is there and `pending` says more is coming. Until then a line shows its colors from
//! before the edit, or the built-in lexer's.

use crate::textmate::{Source, Stack, Tokenizer};
use crate::{tokenize_line, State, Token};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// Lines sent at a time, and lines asked for past the one on screen.
const CHUNK: usize = 1500;
const AHEAD: usize = 120;
/// How long drawing waits for the first answer after an edit, so typing rarely shows old colors.
const PATIENCE: Duration = Duration::from_millis(3);

static GRAMMARS: RwLock<(u64, Vec<Source>)> = RwLock::new((0, Vec::new()));

/// Sets the grammars extensions contribute. Open documents pick them up by themselves.
pub fn set_grammars(sources: Vec<Source>) {
    let mut g = GRAMMARS.write().unwrap_or_else(|e| e.into_inner());
    if g.1 != sources {
        *g = (g.0 + 1, sources);
    }
}

type Line = (Vec<Token>, Option<Stack>);

struct Job {
    grammars: u64,
    language: String,
    start: Option<Stack>,
    lines: Vec<String>,
    /// The document's edit count when asked; the job stops once it moves on.
    edit: u64,
    now: Arc<AtomicU64>,
    answer: Sender<(u64, Vec<Line>)>,
}

fn worker() -> &'static Mutex<Sender<Job>> {
    static WORKER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        let _ = std::thread::Builder::new().name("grammars".into()).stack_size(8 << 20).spawn(move || run(rx));
        Mutex::new(tx)
    })
}

fn run(jobs: Receiver<Job>) {
    let mut version = u64::MAX;
    let mut tokenizer = Tokenizer::new(Vec::new());
    for job in jobs {
        if version != job.grammars {
            let g = GRAMMARS.read().unwrap_or_else(|e| e.into_inner());
            version = g.0;
            tokenizer = Tokenizer::new(g.1.clone());
        }
        if version != job.grammars {
            continue;
        }
        let mut state = job.start;
        let mut ready: Vec<Line> = Vec::new();
        let mut since = Instant::now();
        for l in &job.lines {
            if job.now.load(Ordering::Relaxed) != job.edit {
                ready.clear();
                break;
            }
            match tokenizer.line(&job.language, l, state.as_ref()) {
                Some((spans, next)) => {
                    let mut at = (0, 0);
                    let mut col = |byte: usize| {
                        at = (byte, at.1 + l[at.0..byte].chars().count());
                        at.1
                    };
                    let toks = spans.iter().map(|s| Token { start: col(s.start), end: col(s.end), scope: s.scope }).collect();
                    ready.push((toks, Some(next.clone())));
                    state = Some(next);
                }
                // The grammar's file is missing or broken.
                None => ready.push((Vec::new(), None)),
            }
            if ready.len() >= 64 || since.elapsed() > Duration::from_millis(2) {
                if job.answer.send((job.edit, std::mem::take(&mut ready))).is_err() {
                    break;
                }
                since = Instant::now();
            }
        }
        let _ = job.answer.send((job.edit, ready));
    }
}

struct Grammar {
    version: u64,
    answer: (Sender<Answer>, Receiver<Answer>),
    now: Arc<AtomicU64>,
    /// End states, one per line of `lines`.
    states: Vec<Option<Stack>>,
    /// Lines still to come from the job running.
    waiting: usize,
    behind: bool,
    fallback: Vec<Token>,
}

/// Lines tokenized in the background, with the version of the text they are of.
type Answer = (u64, Vec<Line>);

pub struct TokenCache {
    pub language: String,
    lines: Vec<(Vec<Token>, State)>,
    valid_upto: usize,
    grammar: Option<Grammar>,
    /// Version of the grammars the choice above was made with.
    seen: Option<u64>,
}

impl TokenCache {
    pub fn new(language: &str) -> Self {
        TokenCache { language: language.into(), lines: Vec::new(), valid_upto: 0, grammar: None, seen: None }
    }

    pub fn invalidate_from(&mut self, line: usize) {
        self.valid_upto = self.valid_upto.min(line);
        if let Some(g) = &mut self.grammar {
            g.now.fetch_add(1, Ordering::Relaxed);
            g.waiting = 0;
        }
    }

    pub fn reset(&mut self, language: &str) {
        self.language = language.into();
        self.lines.clear();
        self.valid_upto = 0;
        self.grammar = None;
        self.seen = None;
    }

    /// Whether lines asked for since the last call are still to come from a grammar.
    pub fn pending(&mut self) -> bool {
        self.grammar.as_mut().is_some_and(|g| std::mem::take(&mut g.behind))
    }

    /// Tokens for `line`, from the grammar of the language or its built-in lexer.
    /// `get_line(i)` returns the text of line i.
    pub fn tokens(&mut self, line: usize, line_count: usize, get_line: &dyn Fn(usize) -> String) -> &[Token] {
        let version = GRAMMARS.read().unwrap_or_else(|e| e.into_inner()).0;
        if self.seen != Some(version) {
            self.choose(version);
        }
        self.lines.truncate(line_count);
        self.valid_upto = self.valid_upto.min(line_count);
        if self.grammar.is_some() {
            return self.grammar_tokens(line, line_count, get_line);
        }
        while self.valid_upto <= line && self.valid_upto < line_count {
            let i = self.valid_upto;
            let prev = if i == 0 { State::Normal } else { self.lines[i - 1].1 };
            let entry = tokenize_line(&self.language, &get_line(i), prev);
            if i < self.lines.len() {
                self.lines[i] = entry;
            } else {
                self.lines.push(entry);
            }
            self.valid_upto += 1;
        }
        self.lines.get(line).map(|l| l.0.as_slice()).unwrap_or(&[])
    }

    fn choose(&mut self, version: u64) {
        let language = std::mem::take(&mut self.language);
        self.reset(&language);
        self.seen = Some(version);
        let g = GRAMMARS.read().unwrap_or_else(|e| e.into_inner());
        if g.1.iter().any(|s| s.language.as_deref() == Some(language.as_str())) {
            self.grammar =
                Some(Grammar { version, answer: channel(), now: Default::default(), states: Vec::new(), waiting: 0, behind: false, fallback: Vec::new() });
        }
    }

    fn grammar_tokens(&mut self, line: usize, line_count: usize, get_line: &dyn Fn(usize) -> String) -> &[Token] {
        self.collect(None);
        let g = self.grammar.as_mut().unwrap();
        g.states.truncate(line_count);
        if self.valid_upto <= line && line < line_count && g.waiting == 0 {
            let from = self.valid_upto;
            let to = (line + AHEAD).min(from + CHUNK).min(line_count);
            let start = if from == 0 { None } else { g.states[from - 1].clone() };
            let job = Job {
                grammars: g.version,
                language: self.language.clone(),
                start,
                lines: (from..to).map(get_line).collect(),
                edit: g.now.load(Ordering::Relaxed),
                now: g.now.clone(),
                answer: g.answer.0.clone(),
            };
            if worker().lock().unwrap_or_else(|e| e.into_inner()).send(job).is_ok() {
                g.waiting = to - from;
                self.collect(Some((line, Instant::now() + PATIENCE)));
            }
        }
        let g = self.grammar.as_mut().unwrap();
        g.behind |= self.valid_upto <= line && line < line_count;
        if line < self.lines.len() {
            return &self.lines[line].0;
        }
        g.fallback = if line < line_count { tokenize_line(&self.language, &get_line(line), State::Normal).0 } else { Vec::new() };
        &g.fallback
    }

    /// Takes the lines that are ready, waiting for `line` until the time given.
    fn collect(&mut self, wait: Option<(usize, Instant)>) {
        let Some(g) = self.grammar.as_mut() else { return };
        loop {
            let got = match wait.filter(|w| self.valid_upto <= w.0 && g.waiting > 0) {
                Some((_, until)) => g.answer.1.recv_timeout(until.saturating_duration_since(Instant::now())).ok(),
                None => g.answer.1.try_recv().ok(),
            };
            let Some((edit, lines)) = got else { return };
            if edit != g.now.load(Ordering::Relaxed) {
                continue;
            }
            g.waiting = g.waiting.saturating_sub(lines.len());
            for (toks, state) in lines {
                let i = self.valid_upto;
                self.lines.truncate(self.lines.len().max(i));
                if i < self.lines.len() {
                    self.lines[i].0 = toks;
                } else {
                    self.lines.push((toks, State::Normal));
                }
                if i < g.states.len() {
                    g.states[i] = state;
                } else {
                    g.states.push(state);
                }
                self.valid_upto += 1;
            }
        }
    }
}

/// Whether a scope path is text to the reader (a string or a comment), where brackets are not
/// code. Code embedded in a string (`${...}`) is code again.
pub fn is_text(scope: &str) -> bool {
    scope
        .rsplit(' ')
        .find_map(|s| {
            if s.starts_with("string") || s.starts_with("comment") {
                Some(true)
            } else if s.starts_with("meta.embedded") || s.starts_with("meta.template.expression") || s.starts_with("meta.interpolation") {
                Some(false)
            } else {
                None
            }
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammars_run_apart_and_edits_restart_them() {
        let path = std::env::temp_dir().join(format!("rustide-cache-{}.json", std::process::id()));
        std::fs::write(&path, r##"{"scopeName":"source.c1","patterns":[{"begin":"<","end":">","name":"string.c1"}]}"##).unwrap();
        set_grammars(vec![Source { language: Some("c1".into()), scope: "source.c1".into(), path, inject_to: vec![] }]);
        let mut text: Vec<String> = (0..4000).map(|i| format!("linha {i}")).collect();
        let mut c = TokenCache::new("c1");
        let settle = |c: &mut TokenCache, text: &[String], line: usize| {
            let start = Instant::now();
            loop {
                let t = c.tokens(line, text.len(), &|i| text[i].clone()).to_vec();
                if !c.pending() || start.elapsed() > Duration::from_secs(20) {
                    return t;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        assert_eq!(settle(&mut c, &text, 3999)[0].scope, "source.c1");
        text[10] = "é < a".into();
        c.invalidate_from(10);
        let t = settle(&mut c, &text, 10);
        assert_eq!((t[1].start, t[1].end, t[1].scope), (2, 5, "source.c1 string.c1"), "columns count characters");
        assert_eq!(settle(&mut c, &text, 3999)[0].scope, "source.c1 string.c1", "the open block reaches the end");
        text.truncate(12);
        c.invalidate_from(5);
        assert_eq!(settle(&mut c, &text, 11)[0].scope, "source.c1 string.c1");
        // A language without a grammar keeps the built-in lexer.
        assert_eq!(TokenCache::new("rust").tokens(0, 1, &|_| "fn a() {}".into())[0].scope, "keyword");
        assert!(is_text("a string.x") && !is_text("a string.x meta.template.expression.ts variable"));
    }
}
