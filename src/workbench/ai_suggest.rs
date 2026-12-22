//! Code suggestions written ahead of the cursor, and commit messages. Both ask for a short
//! answer in a conversation of its own, with no tools and nothing saved: to the service chosen
//! in the chat or, when that is an installed assistant, to Claude Code.

use super::{Severity, Workbench};
use rustide_ai::{private, Agent, Event, Failure, Options, Provider};
use rustide_text::Position;
use std::time::{Duration, Instant};

const PROMPT: &str = "You complete code. Reply only with the text to insert at <CURSOR>, no fences, no explanation. \
Do not repeat text that is already before or after <CURSOR>. If nothing fits, reply with nothing.";
const COMMIT_PROMPT: &str = "You write git commit messages. Reply only with the message, no fences, no explanation: \
a subject line of up to 72 characters and, only if needed, a blank line and a short body. \
Use the language of the recent commits shown.";
/// What was asked stays in the process's memory: it starts over after this many.
const REQUESTS: usize = 15;
/// A process that is not used is closed; the next request takes a second more.
const IDLE: Duration = Duration::from_secs(300);
const BEFORE: usize = 6000;
const AFTER: usize = 2000;
/// Changes sent for a commit message.
const DIFF: usize = 40_000;

/// A suggestion waiting for the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Ghost {
    pub doc: u64,
    pub version: u64,
    pub at: Position,
    pub text: String,
}

#[derive(Default)]
pub struct Suggest {
    agent: Option<Agent>,
    used: usize,
    asked_at: Option<Instant>,
    /// Asked and not answered yet, and whether the answer still matters.
    waiting: Option<(u64, u64, Position)>,
    dropped: bool,
    pub ghost: Option<Ghost>,
    /// To ask when the current answer ends or the typing rests.
    next: Option<(u64, u64, Position, Instant)>,
    seen: (u64, u64),
    /// An automatic request failed: no more of them until one asked by hand works.
    off: bool,
    by_hand: bool,
    commit: Option<Agent>,
}

impl Suggest {
    pub fn writing_commit(&self) -> bool {
        self.commit.is_some()
    }

    pub fn stop(&mut self) {
        self.agent = None;
        self.commit = None;
    }
}

/// The last `max` bytes or the first ones, on a character boundary.
pub fn tail(s: &str, max: usize) -> &str {
    let mut i = s.len().saturating_sub(max);
    while !s.is_char_boundary(i) {
        i += 1;
    }
    &s[i..]
}

pub fn head(s: &str, max: usize) -> &str {
    let mut i = s.len().min(max);
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    &s[..i]
}

/// The answer as text to insert: no fences, none of what is already around the cursor.
pub fn tidy(answer: &str, before: &str, after: &str) -> String {
    let mut s = answer.replace("\r\n", "\n");
    if let Some(rest) = s.trim_start().strip_prefix("```") {
        let inner = rest.split_once('\n').map(|(_, b)| b).unwrap_or("");
        s = inner.trim_end().strip_suffix("```").unwrap_or(inner).trim_end_matches('\n').to_string();
    }
    s = s.replace("<CURSOR>", "");
    // The start of the line, when it was written again.
    let line = before.rsplit('\n').next().unwrap_or("");
    if !line.trim().is_empty() {
        if let Some(r) = s.strip_prefix(line).or_else(|| s.strip_prefix(line.trim_start())) {
            s = r.to_string();
        }
    } else if let Some(r) = s.strip_prefix(line) {
        s = r.to_string();
    }
    // The end of the line, too.
    let rest = after.split('\n').next().unwrap_or("").trim_end();
    if !rest.trim().is_empty() {
        if let Some(r) = s.strip_suffix(rest) {
            s = r.to_string();
        }
    }
    let s = s.trim_end();
    s.lines().take(40).collect::<Vec<_>>().join("\n")
}

impl Workbench {
    /// A conversation with no tools. `quick` is the model of Claude Code for small things; without
    /// it, the one chosen for the chat.
    pub fn bare_agent(&mut self, prompt: &str, quick: Option<&str>) -> Result<Agent, String> {
        self.chat.load();
        let prefs = &self.chat.prefs;
        let own = |p: Provider| prefs.model.get(p.id()).cloned();
        let o = match prefs.provider {
            p @ Provider::Api(_) => {
                let model = own(p).ok_or_else(|| crate::i18n::t("Escolha um modelo na página de provedores.").to_string())?;
                Options { provider: p, model: Some(model), url: prefs.urls.get(p.id()).cloned().unwrap_or_default(), ..Default::default() }
            }
            _ => {
                let program = self
                    .assistant_program(Provider::Claude)
                    .ok_or_else(|| crate::i18n::t("Isto usa o Claude Code, que não foi encontrado, ou um provedor com a sua chave.").to_string())?;
                Options { program, model: quick.map(String::from).or_else(|| own(Provider::Claude)), ..Default::default() }
            }
        };
        // Away from the project: what the folder configures does not run here.
        let cwd = rustide_config::paths::user_data_dir();
        let _ = std::fs::create_dir_all(&cwd);
        let o = Options { cwd, bare: Some(prompt.into()), ..o };
        let ctx = self.chat.ctx.clone();
        Agent::start(&o, move || ctx.request_repaint()).map_err(|e| e.to_string())
    }

    /// The suggestion to draw in a document, while it still fits.
    pub fn ghost(&self, id: u64) -> Option<&Ghost> {
        let g = self.suggest.ghost.as_ref().filter(|g| g.doc == id)?;
        let d = self.docs.get(&id)?;
        let s = d.ed.primary();
        (d.version() == g.version && s.is_empty() && s.head == g.at && d.ed.selections.len() == 1 && self.completion.is_none()).then_some(g)
    }

    /// Writes the suggestion into the text.
    pub fn ghost_accept(&mut self, id: u64) -> bool {
        let Some(g) = self.ghost(id).cloned() else { return false };
        self.suggest.ghost = None;
        if let Some(d) = self.docs.get_mut(&id) {
            super::editor_view::insert_at_cursor(d, &g.text);
        }
        true
    }

    /// "Suggest code here".
    pub fn suggest_now(&mut self) {
        if self.settings.user.values.get("ai.inlineSuggestions").and_then(|v| v.as_str()) == Some("off") {
            self.status(crate::i18n::t("As sugestões da IA estão desligadas nas configurações (ai.inlineSuggestions)."));
            return;
        }
        let Some(id) = self.active_doc_id() else { return };
        let Some(d) = self.docs.get(&id) else { return };
        self.completion = None;
        self.suggest.ghost = None;
        self.suggest.by_hand = true;
        self.suggest.next = Some((id, d.version(), d.ed.primary().head, Instant::now()));
        self.status(crate::i18n::t("Pedindo uma sugestão..."));
    }

    fn suggest_ask(&mut self, id: u64, version: u64, at: Position) {
        let Some(d) = self.docs.get(&id).filter(|d| d.version() == version && d.ed.primary().head == at) else { return };
        let last = d.ed.model.line_count().saturating_sub(1);
        let before = d.ed.model.text_in(Position::new(0, 0), at);
        let after = d.ed.model.text_in(at, Position::new(last, d.ed.model.line_len_chars(last)));
        let ask = format!("File: {} ({})\n\n{}<CURSOR>{}", d.title(), d.language, tail(&before, BEFORE), head(&after, AFTER));
        if self.suggest.used >= REQUESTS || self.suggest.agent.as_ref().is_some_and(|a| !a.alive()) {
            self.suggest.agent = None;
        }
        if self.suggest.agent.is_none() {
            self.suggest.used = 0;
            match self.bare_agent(PROMPT, Some("haiku")) {
                Ok(a) => self.suggest.agent = Some(a),
                Err(e) => return self.suggest_failed(&e),
            }
        }
        self.suggest.used += 1;
        self.suggest.asked_at = Some(Instant::now());
        self.suggest.dropped = false;
        self.suggest.waiting = Some((id, version, at));
        if let Some(a) = &mut self.suggest.agent {
            a.send(&ask);
        }
    }

    fn suggest_failed(&mut self, why: &str) {
        self.suggest.waiting = None;
        self.suggest.agent = None;
        self.log("Chat", why);
        // Someone typing is not interrupted by an error they did not ask for.
        if std::mem::take(&mut self.suggest.by_hand) {
            self.notify(Severity::Error, &crate::tf!("Não deu para sugerir: {why}", "Couldn't suggest: {why}"));
        } else {
            self.suggest.off = true;
        }
    }

    pub fn suggest_tick(&mut self) {
        self.ghost_follow();
        self.suggest_auto();
        let events = self.suggest.agent.as_mut().map(|a| a.poll()).unwrap_or_default();
        for e in events {
            match e {
                Event::TextDone { text, .. } if !self.suggest.dropped => self.suggest_answer(&text),
                Event::Done(fail) => {
                    let dropped = std::mem::take(&mut self.suggest.dropped);
                    self.suggest.waiting = None;
                    match fail.filter(|_| !dropped) {
                        Some(Failure::Login) => {
                            let t = crate::i18n::t("A IA não aceitou a sua conta ou chave. Abra o chat para entrar.");
                            self.suggest_failed(t);
                        }
                        Some(Failure::Said(s)) => self.suggest_failed(&s),
                        None if self.suggest.by_hand && !dropped => {
                            self.suggest.by_hand = false;
                            self.suggest.off = false;
                            if self.suggest.ghost.is_none() {
                                self.status(crate::i18n::t("A IA não sugeriu nada aqui."));
                            }
                        }
                        None => {}
                    }
                }
                Event::Exited(tail) => {
                    if self.suggest.waiting.is_some() {
                        self.suggest_failed(&tail);
                    } else {
                        self.suggest.agent = None;
                    }
                }
                _ => {}
            }
        }
        // The text moved on: the answer on its way is of no use.
        if let Some((id, v, at)) = self.suggest.waiting.filter(|_| !self.suggest.dropped) {
            if self.docs.get(&id).is_none_or(|d| d.version() != v || d.ed.primary().head != at) {
                self.suggest.dropped = true;
                if let Some(a) = &mut self.suggest.agent {
                    a.stop();
                }
            }
        }
        if let Some((id, v, at, _)) = self.suggest.next.filter(|n| self.suggest.waiting.is_none() && n.3 <= Instant::now()) {
            self.suggest.next = None;
            self.suggest_ask(id, v, at);
        }
        if self.suggest.waiting.is_none() && self.suggest.asked_at.is_some_and(|t| t.elapsed() > IDLE) {
            self.suggest.agent = None;
            self.suggest.asked_at = None;
        }
        self.commit_tick();
    }

    fn suggest_answer(&mut self, text: &str) {
        let Some((id, version, at)) = self.suggest.waiting else { return };
        let Some(d) = self.docs.get(&id) else { return };
        let before = d.ed.model.text_in(Position::new(at.line, 0), at);
        let after = d.ed.model.text_in(at, Position::new(at.line, d.ed.model.line_len_chars(at.line)));
        let text = tidy(text, &before, &after);
        if !text.trim().is_empty() {
            self.suggest.ghost = Some(Ghost { doc: id, version, at, text });
            if self.suggest.by_hand {
                self.status(crate::i18n::t("Sugestão da IA: Tab aceita, Esc descarta."));
            }
        }
    }

    /// Typing what the suggestion says keeps the rest of it; anything else ends it.
    fn ghost_follow(&mut self) {
        let Some(g) = &mut self.suggest.ghost else { return };
        let Some(d) = self.docs.get(&g.doc) else {
            self.suggest.ghost = None;
            return;
        };
        let (v, now) = (d.version(), d.ed.primary().head);
        if v == g.version && now == g.at {
            return;
        }
        let typed = (v != g.version && now.line == g.at.line && now.col > g.at.col).then(|| d.ed.model.text_in(g.at, now));
        match typed.and_then(|t| g.text.strip_prefix(t.as_str()).map(String::from)).filter(|r| !r.is_empty()) {
            Some(rest) => (g.version, g.at, g.text) = (v, now, rest),
            None => self.suggest.ghost = None,
        }
    }

    /// With `ai.inlineSuggestions` on `auto`, asks when the typing rests.
    fn suggest_auto(&mut self) {
        // Only the person's own settings count: a folder cannot turn on sending its code.
        if self.suggest.off || self.settings.user.values.get("ai.inlineSuggestions").and_then(|v| v.as_str()) != Some("auto") {
            return;
        }
        let Some(id) = self.active_doc_id() else { return };
        let Some(d) = self.docs.get(&id) else { return };
        let now = (id, d.version());
        if now == self.suggest.seen {
            return;
        }
        // Opening a file is not typing.
        let typed = self.suggest.seen.0 == id && d.last_edit.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        self.suggest.seen = now;
        self.suggest.next = None;
        if typed && self.suggest.ghost.is_none() && d.path.is_some() && !private(&d.title()) {
            self.suggest.next = Some((id, now.1, d.ed.primary().head, Instant::now() + Duration::from_millis(600)));
        }
    }

    /// Writes a commit message from the changes.
    pub fn commit_message(&mut self) {
        if self.suggest.commit.is_some() {
            return;
        }
        let Some(repo) = self.scm.repo() else { return };
        let staged = !self.scm.status.staged.is_empty();
        let args: &[&str] = if staged { &["diff", "--cached", "--no-color"] } else { &["diff", "HEAD", "--no-color"] };
        // Before the first commit there is no HEAD.
        let diff = repo.run(args).or_else(|_| repo.run(&["diff", "--no-color"])).unwrap_or_default();
        let list = if staged { &self.scm.status.staged } else { &self.scm.status.changes };
        if list.is_empty() {
            self.status(crate::i18n::t("Não há mudanças para descrever."));
            return;
        }
        let files: String = list.iter().take(200).map(|c| format!("{} {}\n", c.status.letter(), c.path.display())).collect();
        let recent: String = repo.log(5).iter().map(|c| format!("{}\n", c.message.lines().next().unwrap_or(""))).collect();
        match self.bare_agent(COMMIT_PROMPT, Some("haiku")) {
            Ok(mut a) => {
                a.send(&format!("Recent commits:\n{recent}\nFiles:\n{files}\nChanges:\n{}", head(&diff, DIFF)));
                self.suggest.commit = Some(a);
            }
            Err(e) => self.notify(Severity::Error, &e),
        }
    }

    fn commit_tick(&mut self) {
        let events = self.suggest.commit.as_mut().map(|a| a.poll()).unwrap_or_default();
        for e in events {
            let why = match e {
                Event::TextDone { text, .. } => {
                    self.scm.message = tidy(&text, "", "").trim().to_string();
                    continue;
                }
                Event::Done(None) => {
                    self.suggest.commit = None;
                    return;
                }
                Event::Done(Some(Failure::Login)) => crate::i18n::t("A IA não aceitou a sua conta ou chave. Abra o chat para entrar.").to_string(),
                Event::Done(Some(Failure::Said(s))) | Event::Exited(s) => s,
                _ => continue,
            };
            self.suggest.commit = None;
            self.notify(Severity::Error, &crate::tf!("Não deu para escrever a mensagem: {why}", "Couldn't write the message: {why}"));
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_become_only_what_is_missing() {
        assert_eq!(tidy("```rust\na + b\n```", "    ", ""), "a + b");
        assert_eq!(tidy("let x = 1;", "    let x", ""), " = 1;", "the start of the line is not repeated");
        assert_eq!(tidy("a, b)", "f(", ")"), "a, b", "nor its end");
        assert_eq!(tidy("    if a {\n        b\n    }\n", "    ", ""), "if a {\n        b\n    }");
        assert_eq!(tidy("  \n", "x", ""), "");
        assert_eq!(tail("ação", 3), "ão");
        assert_eq!(head("ação", 2), "a");
        assert!(private(".env.local") && private("server.pem") && !private("main.rs"));
    }
}
