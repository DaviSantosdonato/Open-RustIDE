//! Conversations with the coding assistants the person already has: Claude Code
//! (`claude -p` with `stream-json` on both ends, the protocol of its Agent SDK) and Codex
//! (`codex app-server`, the protocol of its editor extension). They run as they were installed,
//! with their own sign-in; no key or token passes through here.
//!
//! [`Agent`] owns the process. What it says is turned into [`Event`]s, the same for both, by
//! `claude::Session` and `codex::Session`, which do no input or output and are tested apart.
#![forbid(unsafe_code)]

mod claude;
mod codex;
mod process;

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Provider {
    #[default]
    Claude,
    Codex,
}

impl Provider {
    pub const ALL: [Provider; 2] = [Provider::Claude, Provider::Codex];

    pub fn id(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        }
    }

    pub fn from_id(s: &str) -> Option<Provider> {
        Provider::ALL.into_iter().find(|p| p.id() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
        }
    }
}

/// What the assistant may do without asking.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Asks before changing a file or running a command.
    #[default]
    Ask,
    /// Changes files of the folder on its own; still asks for what goes beyond that.
    Edit,
    /// Reads and answers; changes nothing.
    Plan,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Ask, Mode::Edit, Mode::Plan];

    pub fn id(self) -> &'static str {
        match self {
            Mode::Ask => "ask",
            Mode::Edit => "edit",
            Mode::Plan => "plan",
        }
    }

    pub fn from_id(s: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.id() == s)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub provider: Provider,
    pub program: PathBuf,
    pub cwd: PathBuf,
    /// None: the one the person chose in the assistant itself.
    pub model: Option<String>,
    pub mode: Mode,
    /// The session to go on with.
    pub resume: Option<String>,
    /// The Rattle tools (this app's own MCP server), for folders with Rattle code.
    pub rattle: Option<PathBuf>,
    /// A folder of the app's own, for the file that tells Claude Code about them.
    pub data: PathBuf,
    /// Instead of a conversation: short answers under this system prompt, with no tools and
    /// nothing saved. Claude Code only.
    pub bare: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Read,
    Edit,
    Run,
    Search,
    Web,
    Task,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Ok,
    Failed,
}

/// Something the assistant does. Comes again, with the same id, when it changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub id: String,
    pub kind: Kind,
    /// The assistant's own name for the tool.
    pub name: String,
    /// The file, command or search.
    pub subject: String,
    /// Lines starting with `+`, `-` or a space.
    pub diff: String,
    pub output: String,
    pub status: Status,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub id: String,
    pub text: String,
    /// Label and explanation.
    pub options: Vec<(String, String)>,
    pub many: bool,
}

/// The assistant waits for the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: String,
    pub tool: Tool,
    pub reason: String,
    /// Not a permission but questions to answer.
    pub questions: Vec<Question>,
    /// "Allow for this conversation" means something here.
    pub remember: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Allow,
    /// And do not ask again about the same in this conversation.
    AllowAlways,
    Deny,
    /// One text per question, in order.
    Reply(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// Not signed in, or the sign-in expired.
    Login,
    /// The assistant's own words.
    Said(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Models(Vec<Model>),
    /// The model in use.
    Using(String),
    /// The configured model is not available to this account; this other one is used.
    Switched {
        from: String,
        to: String,
    },
    /// The session's id, to go on with it later.
    Session(String),
    /// More of the text `id`.
    Text {
        id: String,
        more: String,
    },
    /// The whole text `id`.
    TextDone {
        id: String,
        text: String,
    },
    Thinking,
    Tool(Tool),
    Ask(Ask),
    /// The question was answered elsewhere or no longer matters.
    AskGone(String),
    /// The turn ended.
    Done(Option<Failure>),
    Log(String),
    /// The process ended, with the last lines it wrote to stderr.
    Exited(String),
}

/// What each protocol implements: messages in, messages and events out.
trait Session: Send {
    /// First messages to write.
    fn start(&mut self) -> Vec<Value>;
    fn receive(&mut self, m: &Value, out: &mut Vec<Value>) -> Vec<Event>;
    fn send(&mut self, text: &str) -> Vec<Value>;
    fn answer(&mut self, id: &str, a: &Answer) -> Vec<Value>;
    fn stop(&mut self) -> Vec<Value>;
    fn set_mode(&mut self, m: Mode) -> Vec<Value>;
    fn set_model(&mut self, m: Option<String>) -> Vec<Value>;
}

pub struct Agent {
    pub provider: Provider,
    process: process::Process,
    session: Box<dyn Session>,
    exited: bool,
}

impl Agent {
    /// Starts the assistant. `wake` runs on another thread whenever there is something to poll.
    pub fn start(o: &Options, wake: impl Fn() + Send + Sync + 'static) -> std::io::Result<Agent> {
        if let Some(exe) = o.rattle.as_ref().filter(|_| o.provider == Provider::Claude) {
            std::fs::create_dir_all(&o.data)?;
            std::fs::write(claude::rattle_file(o), claude::rattle_config(exe))?;
        }
        let (args, session): (Vec<String>, Box<dyn Session>) = match o.provider {
            Provider::Claude => (claude::args(o), Box::new(claude::Session::default())),
            Provider::Codex => (vec!["app-server".into()], Box::new(codex::Session::new(o))),
        };
        let process = process::Process::spawn(&o.program, &args, &o.cwd, wake)?;
        let mut a = Agent { provider: o.provider, process, session, exited: false };
        let first = a.session.start();
        a.write(first);
        Ok(a)
    }

    fn write(&mut self, list: Vec<Value>) {
        for v in list {
            self.process.send(&v);
        }
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        while let Ok(m) = self.process.rx.try_recv() {
            match m {
                process::Said::Line(v) => {
                    let mut out = Vec::new();
                    events.extend(self.session.receive(&v, &mut out));
                    self.write(out);
                }
                process::Said::Log(l) => events.push(Event::Log(l)),
                process::Said::End(tail) if !self.exited => {
                    self.exited = true;
                    events.push(Event::Exited(tail));
                }
                process::Said::End(_) => {}
            }
        }
        events
    }

    pub fn alive(&self) -> bool {
        !self.exited
    }

    pub fn send(&mut self, text: &str) {
        let v = self.session.send(text);
        self.write(v);
    }

    pub fn answer(&mut self, id: &str, a: &Answer) {
        let v = self.session.answer(id, a);
        self.write(v);
    }

    /// Asks it to stop what it is doing; the conversation goes on.
    pub fn stop(&mut self) {
        let v = self.session.stop();
        self.write(v);
    }

    pub fn set_mode(&mut self, m: Mode) {
        let v = self.session.set_mode(m);
        self.write(v);
    }

    pub fn set_model(&mut self, m: Option<String>) {
        let v = self.session.set_model(m);
        self.write(v);
    }
}

/// Where the assistant is installed: `configured`, the PATH, or the folders its installers use
/// (programs opened from the desktop often get a shorter PATH than the terminal's).
pub fn find(p: Provider, configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        return rustide_rpc::which(configured.trim());
    }
    if let Some(f) = rustide_rpc::which(p.id()) {
        return Some(f);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let mut dirs = vec![home.join(".local").join("bin"), home.join(".claude").join("local"), home.join(".npm-global").join("bin")];
    if cfg!(windows) {
        dirs.extend(std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm")));
    } else {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    let names: &[&str] = if cfg!(windows) { &[".exe", ".cmd"] } else { &[""] };
    dirs.iter().flat_map(|d| names.iter().map(move |e| d.join(format!("{}{e}", p.id())))).find(|f| f.is_file())
}

/// `-` and `+` lines for replacing `old` with `new`.
fn replaced(old: &str, new: &str) -> String {
    let mut s = String::new();
    for (mark, text) in [('-', old), ('+', new)] {
        for l in text.lines() {
            s.push(mark);
            s.push_str(l);
            s.push('\n');
        }
    }
    s
}

/// Long outputs are cut: the conversation shows them, it does not store them.
fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}\n…", &s[..i]),
        None => s.to_string(),
    }
}

fn short_path(p: &str, cwd: &Path) -> String {
    Path::new(p).strip_prefix(cwd).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_helpers() {
        assert_eq!(replaced("a\nb", "c"), "-a\n-b\n+c\n");
        assert_eq!(clip("ação", 2), "aç\n…");
        assert_eq!(clip("ok", 2), "ok");
        for p in Provider::ALL {
            assert_eq!(Provider::from_id(p.id()), Some(p));
        }
        for m in Mode::ALL {
            assert_eq!(Mode::from_id(m.id()), Some(m));
        }
        assert!(find(Provider::Claude, "nao-existe-mesmo").is_none(), "a wrong path must not fall back in silence");
    }
}
