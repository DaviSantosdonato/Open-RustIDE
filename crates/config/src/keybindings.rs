//! Keybindings: VS Code's notation (`ctrl+shift+p`, chords like `ctrl+k ctrl+s`),
//! the default table, user overrides from keybindings.json (a `-command` entry removes a
//! default) and `when` clauses over context keys (`editorTextFocus && !inputFocus`).

use crate::jsonc;
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub key: String,
}

impl KeyCombo {
    pub fn parse(s: &str) -> Option<KeyCombo> {
        let mut k = KeyCombo::default();
        for part in s.trim().to_lowercase().split('+') {
            match part {
                "ctrl" => k.ctrl = true,
                "shift" => k.shift = true,
                "alt" => k.alt = true,
                "cmd" | "meta" | "win" => k.meta = true,
                "" => k.key = "+".into(),
                p => k.key = p.to_string(),
            }
        }
        if k.key.is_empty() {
            None
        } else {
            Some(k)
        }
    }

    pub fn label(&self) -> String {
        let mut v = Vec::new();
        if self.ctrl {
            v.push("Ctrl".to_string());
        }
        if self.shift {
            v.push("Shift".to_string());
        }
        if self.alt {
            v.push("Alt".to_string());
        }
        if self.meta {
            v.push(if cfg!(target_os = "macos") { "Cmd".into() } else { "Win".into() });
        }
        let mut key = self.key.clone();
        if let Some(f) = key.get(..1) {
            key = f.to_uppercase() + &key[1..];
        }
        v.push(key);
        v.join("+")
    }
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub keys: Vec<KeyCombo>,
    pub command: String,
    pub when: Option<String>,
    pub args: Option<serde_json::Value>,
    pub source: &'static str,
}

/// Evaluates a `when` clause: `a && b`, `a || b`, `!a`, `key == value`, `key != value`.
pub fn eval_when(expr: &str, ctx: &dyn Fn(&str) -> Option<String>) -> bool {
    let toks = when_tokens(expr);
    let mut p = When { toks: &toks, at: 0, ctx };
    toks.is_empty() || p.any()
}

/// Splits a `when` clause: operators, parentheses, `/patterns/` and words (quotes removed).
fn when_tokens(expr: &str) -> Vec<String> {
    let c: Vec<char> = expr.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        if c[i].is_whitespace() {
            i += 1;
        } else if ["&&", "||", "==", "!=", "=~", "<=", ">="].contains(&two.as_str()) {
            i += if c.get(i + 2) == Some(&'=') { 3 } else { 2 };
            out.push(two);
        } else if "()!<>".contains(c[i]) {
            out.push(c[i].to_string());
            i += 1;
        } else if c[i] == '\'' || (c[i] == '/' && out.last().is_some_and(|t| t == "=~")) {
            let q = c[i];
            let mut word = String::from(if q == '/' { "/" } else { "'" });
            i += 1;
            while i < c.len() && c[i] != q {
                if q == '/' && c[i] == '\\' && i + 1 < c.len() {
                    word.push(c[i]);
                    i += 1;
                }
                word.push(c[i]);
                i += 1;
            }
            i += 1;
            // Pattern flags; only `i` matters here.
            while q == '/' && i < c.len() && c[i].is_ascii_lowercase() {
                if c[i] == 'i' {
                    word.insert_str(1, "(?i)");
                }
                i += 1;
            }
            out.push(word);
        } else {
            let from = i;
            while i < c.len() && !c[i].is_whitespace() && !"()!<>=&|".contains(c[i]) {
                i += 1;
            }
            i = i.max(from + 1);
            out.push(c[from..i].iter().collect());
        }
    }
    out
}

struct When<'a> {
    toks: &'a [String],
    at: usize,
    ctx: &'a dyn Fn(&str) -> Option<String>,
}

impl When<'_> {
    fn eat(&mut self, t: &str) -> bool {
        let yes = self.toks.get(self.at).is_some_and(|x| x == t);
        self.at += yes as usize;
        yes
    }

    fn next(&mut self) -> String {
        self.at += 1;
        self.toks.get(self.at - 1).cloned().unwrap_or_default()
    }

    fn any(&mut self) -> bool {
        let mut v = self.all();
        while self.eat("||") {
            v |= self.all();
        }
        v
    }

    fn all(&mut self) -> bool {
        let mut v = self.term();
        while self.eat("&&") {
            v &= self.term();
        }
        v
    }

    fn term(&mut self) -> bool {
        if self.eat("!") {
            return !self.term();
        }
        if self.eat("(") {
            let v = self.any();
            self.eat(")");
            return v;
        }
        let key = self.next();
        let value = (self.ctx)(&key);
        let op = self.toks.get(self.at).cloned().unwrap_or_default();
        if !matches!(op.as_str(), "==" | "!=" | "=~" | "<" | ">" | "<=" | ">=" | "in" | "not") {
            return key == "true" || value.is_some_and(|v| v != "false" && !v.is_empty());
        }
        self.at += 1;
        let deny = op == "not" && self.eat("in");
        let right = self.next();
        let left = value.unwrap_or_default();
        let word = right.trim_start_matches('\'');
        match op.as_str() {
            "==" => left == word || (word == "false" && left.is_empty()),
            "!=" => left != word,
            "=~" => right.strip_prefix('/').and_then(|r| regex::Regex::new(&r.replace("\\/", "/")).ok()).is_some_and(|r| r.is_match(&left)),
            // Lists and objects come as JSON text.
            "in" | "not" => {
                let there = match serde_json::from_str::<serde_json::Value>(&(self.ctx)(word).unwrap_or_default()) {
                    Ok(serde_json::Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(&left)),
                    Ok(serde_json::Value::Object(o)) => o.contains_key(&left),
                    _ => false,
                };
                there != deny
            }
            _ => {
                let (Ok(a), Ok(b)) = (left.parse::<f64>(), word.parse::<f64>()) else { return false };
                match op.as_str() {
                    "<" => a < b,
                    ">" => a > b,
                    "<=" => a <= b,
                    _ => a >= b,
                }
            }
        }
    }
}

/// VS Code's default Windows/Linux bindings for the commands Open RustIDE implements
/// (macOS uses cmd where VS Code does).
pub const DEFAULTS: &[(&str, &str, Option<&str>)] = &[
    ("ctrl+shift+p", "workbench.action.showCommands", None),
    ("f1", "workbench.action.showCommands", None),
    ("ctrl+p", "workbench.action.quickOpen", None),
    ("ctrl+g", "workbench.action.gotoLine", None),
    ("ctrl+shift+o", "workbench.action.gotoSymbol", None),
    ("ctrl+n", "workbench.action.files.newUntitledFile", None),
    ("ctrl+o", "workbench.action.files.openFile", None),
    ("ctrl+k ctrl+o", "workbench.action.files.openFolder", None),
    ("ctrl+s", "workbench.action.files.save", None),
    ("ctrl+shift+s", "workbench.action.files.saveAs", None),
    ("ctrl+k s", "workbench.action.files.saveAll", None),
    ("ctrl+w", "workbench.action.closeActiveEditor", None),
    ("ctrl+f4", "workbench.action.closeActiveEditor", None),
    ("ctrl+shift+t", "workbench.action.reopenClosedEditor", None),
    ("alt+left", "workbench.action.navigateBack", None),
    ("alt+right", "workbench.action.navigateForward", None),
    ("ctrl+tab", "workbench.action.nextEditor", None),
    ("ctrl+pagedown", "workbench.action.nextEditor", None),
    ("ctrl+shift+tab", "workbench.action.previousEditor", None),
    ("ctrl+pageup", "workbench.action.previousEditor", None),
    ("ctrl+\\", "workbench.action.splitEditor", None),
    ("ctrl+k ctrl+\\", "workbench.action.splitEditorDown", None),
    ("ctrl+1", "workbench.action.focusFirstEditorGroup", None),
    ("ctrl+2", "workbench.action.focusSecondEditorGroup", None),
    ("ctrl+3", "workbench.action.focusThirdEditorGroup", None),
    ("ctrl+shift+5", "workbench.action.terminal.split", Some("terminalFocus")),
    ("ctrl+f", "workbench.action.terminal.focusFind", Some("terminalFocus")),
    ("ctrl+shift+f5", "workbench.action.debug.restart", None),
    ("ctrl+f10", "editor.debug.action.runToCursor", Some("editorTextFocus")),
    ("ctrl+k shift+enter", "workbench.action.pinEditor", None),
    ("alt+left", "workbench.action.terminal.focusPreviousPane", Some("terminalFocus")),
    ("alt+right", "workbench.action.terminal.focusNextPane", Some("terminalFocus")),
    ("ctrl+alt+i", "workbench.action.chat.toggle", None),
    ("ctrl+i", "inlineChat.start", Some("editorTextFocus")),
    ("alt+\\", "editor.action.inlineSuggest.trigger", Some("editorTextFocus")),
    ("ctrl+b", "workbench.action.toggleSidebarVisibility", None),
    ("ctrl+j", "workbench.action.togglePanel", None),
    ("ctrl+`", "workbench.action.terminal.toggleTerminal", None),
    ("ctrl+shift+`", "workbench.action.terminal.new", None),
    ("ctrl+shift+e", "workbench.view.explorer", None),
    ("ctrl+shift+f", "workbench.view.search", None),
    ("ctrl+shift+g", "workbench.view.scm", None),
    ("ctrl+shift+d", "workbench.view.debug", None),
    ("ctrl+shift+x", "workbench.view.extensions", None),
    ("ctrl+; a", "testing.runAll", None),
    ("ctrl+; c", "testing.runAtCursor", None),
    ("ctrl+; f", "testing.runCurrentFile", None),
    ("ctrl+; e", "testing.reRunFailTests", None),
    ("ctrl+; l", "testing.reRunLastRun", None),
    ("ctrl+; ctrl+c", "testing.debugAtCursor", None),
    ("ctrl+; ctrl+x", "testing.cancelRun", None),
    ("ctrl+; ctrl+r", "testing.refreshTests", None),
    ("ctrl+; ctrl+o", "testing.showMostRecentOutput", None),
    ("ctrl+shift+m", "workbench.actions.view.problems", None),
    ("ctrl+shift+u", "workbench.action.output.toggleOutput", None),
    ("ctrl+,", "workbench.action.openSettings", None),
    ("ctrl+k ctrl+s", "workbench.action.openGlobalKeybindings", None),
    ("ctrl+k ctrl+t", "workbench.action.selectTheme", None),
    ("ctrl+=", "workbench.action.zoomIn", None),
    ("ctrl+-", "workbench.action.zoomOut", None),
    ("ctrl+numpad0", "workbench.action.zoomReset", None),
    ("ctrl+f", "actions.find", None),
    ("ctrl+h", "editor.action.startFindReplaceAction", None),
    ("f3", "editor.action.nextMatchFindAction", None),
    ("enter", "editor.action.nextMatchFindAction", Some("findInputFocussed")),
    ("shift+f3", "editor.action.previousMatchFindAction", None),
    ("escape", "closeFindWidget", Some("findWidgetVisible")),
    ("ctrl+z", "undo", Some("editorTextFocus")),
    ("ctrl+y", "redo", Some("editorTextFocus")),
    ("ctrl+shift+z", "redo", Some("editorTextFocus")),
    ("ctrl+a", "editor.action.selectAll", Some("editorTextFocus")),
    ("ctrl+l", "expandLineSelection", Some("editorTextFocus")),
    ("ctrl+d", "editor.action.addSelectionToNextFindMatch", Some("editorTextFocus")),
    ("ctrl+alt+up", "editor.action.insertCursorAbove", Some("editorTextFocus")),
    ("ctrl+alt+down", "editor.action.insertCursorBelow", Some("editorTextFocus")),
    ("alt+up", "editor.action.moveLinesUpAction", Some("editorTextFocus")),
    ("alt+down", "editor.action.moveLinesDownAction", Some("editorTextFocus")),
    ("shift+alt+up", "editor.action.copyLinesUpAction", Some("editorTextFocus")),
    ("shift+alt+down", "editor.action.copyLinesDownAction", Some("editorTextFocus")),
    ("ctrl+shift+k", "editor.action.deleteLines", Some("editorTextFocus")),
    ("ctrl+/", "editor.action.commentLine", Some("editorTextFocus")),
    ("ctrl+]", "editor.action.indentLines", Some("editorTextFocus")),
    ("ctrl+[", "editor.action.outdentLines", Some("editorTextFocus")),
    ("shift+tab", "outdent", Some("editorTextFocus")),
    ("ctrl+space", "editor.action.triggerSuggest", Some("editorTextFocus")),
    ("ctrl+k ctrl+i", "editor.action.showHover", Some("editorTextFocus")),
    ("f12", "editor.action.revealDefinition", Some("editorTextFocus")),
    ("shift+f12", "editor.action.goToReferences", Some("editorTextFocus")),
    ("ctrl+f12", "editor.action.goToImplementation", Some("editorTextFocus")),
    ("f2", "editor.action.rename", Some("editorTextFocus")),
    ("shift+alt+f", "editor.action.formatDocument", Some("editorTextFocus")),
    ("ctrl+.", "editor.action.quickFix", Some("editorTextFocus")),
    ("ctrl+shift+space", "editor.action.triggerParameterHints", Some("editorTextFocus")),
    ("f8", "editor.action.marker.next", None),
    ("shift+f8", "editor.action.marker.prev", None),
    ("f5", "workbench.action.debug.start", Some("!inDebugMode")),
    ("f5", "workbench.action.debug.continue", Some("inDebugMode")),
    ("shift+f5", "workbench.action.debug.stop", Some("inDebugMode")),
    ("f9", "editor.debug.action.toggleBreakpoint", Some("editorTextFocus")),
    ("f10", "workbench.action.debug.stepOver", Some("inDebugMode")),
    ("f11", "workbench.action.debug.stepInto", Some("inDebugMode")),
    ("shift+f11", "workbench.action.debug.stepOut", Some("inDebugMode")),
    ("alt+z", "editor.action.toggleWordWrap", None),
    ("ctrl+k z", "workbench.action.toggleZenMode", None),
    ("ctrl+r", "workbench.action.openRecent", None),
    ("ctrl+shift+[", "editor.fold", Some("editorTextFocus")),
    ("ctrl+shift+]", "editor.unfold", Some("editorTextFocus")),
    ("ctrl+k ctrl+l", "editor.toggleFold", Some("editorTextFocus")),
    ("ctrl+k ctrl+0", "editor.foldAll", Some("editorTextFocus")),
    ("ctrl+k ctrl+j", "editor.unfoldAll", Some("editorTextFocus")),
    ("ctrl+shift+l", "editor.action.selectHighlights", Some("editorTextFocus")),
    ("ctrl+f2", "editor.action.selectHighlights", Some("editorTextFocus")),
    ("ctrl+k ctrl+d", "editor.action.moveSelectionToNextFindMatch", Some("editorTextFocus")),
    ("shift+alt+i", "editor.action.insertCursorAtEndOfEachLineSelected", Some("editorTextFocus")),
    ("ctrl+u", "cursorUndo", Some("editorTextFocus")),
    ("ctrl+shift+\\", "editor.action.jumpToBracket", Some("editorTextFocus")),
    ("shift+alt+right", "editor.action.smartSelect.expand", Some("editorTextFocus")),
    ("shift+alt+left", "editor.action.smartSelect.shrink", Some("editorTextFocus")),
    ("shift+alt+a", "editor.action.blockComment", Some("editorTextFocus")),
    ("ctrl+enter", "editor.action.insertLineAfter", Some("editorTextFocus")),
    ("ctrl+shift+enter", "editor.action.insertLineBefore", Some("editorTextFocus")),
    ("ctrl+t", "workbench.action.showAllSymbols", None),
    ("alt+f3", "workbench.action.editor.nextChange", Some("editorTextFocus")),
    ("shift+alt+f3", "workbench.action.editor.previousChange", Some("editorTextFocus")),
    ("ctrl+k ctrl+f", "editor.action.formatSelection", Some("editorTextFocus")),
    ("shift+alt+o", "editor.action.organizeImports", Some("editorTextFocus")),
    ("alt+f12", "editor.action.peekDefinition", Some("editorTextFocus")),
    ("shift+alt+h", "references-view.showIncomingCalls", Some("editorTextFocus")),
    ("ctrl+k ctrl+q", "workbench.action.navigateToLastEditLocation", None),
    ("ctrl+k d", "workbench.files.action.compareWithSaved", None),
    ("ctrl+k c", "workbench.files.action.compareWithClipboard", None),
    ("shift+alt+c", "copyFilePath", None),
    ("ctrl+k ctrl+shift+c", "copyRelativeFilePath", None),
    ("ctrl+k ctrl+shift+s", "workbench.action.files.saveWithoutFormatting", None),
    ("ctrl+k ctrl+1", "editor.foldLevel1", Some("editorTextFocus")),
    ("ctrl+k ctrl+2", "editor.foldLevel2", Some("editorTextFocus")),
    ("ctrl+k ctrl+3", "editor.foldLevel3", Some("editorTextFocus")),
    ("ctrl+k ctrl+4", "editor.foldLevel4", Some("editorTextFocus")),
    ("ctrl+k ctrl+5", "editor.foldLevel5", Some("editorTextFocus")),
    ("ctrl+enter", "git.commit", Some("scmInputFocus")),
];

pub struct Keybindings {
    pub bindings: Vec<Binding>,
    pub errors: Vec<String>,
}

fn parse_keys(s: &str) -> Option<Vec<KeyCombo>> {
    let v: Option<Vec<KeyCombo>> = s.split_whitespace().map(KeyCombo::parse).collect();
    v.filter(|v| !v.is_empty())
}

impl Keybindings {
    pub fn load(user_file: &Path) -> Self {
        let mut bindings: Vec<Binding> = DEFAULTS
            .iter()
            .filter_map(|(k, c, w)| {
                let mut keys = parse_keys(k)?;
                if cfg!(target_os = "macos") {
                    for kc in &mut keys {
                        if kc.ctrl {
                            kc.ctrl = false;
                            kc.meta = true;
                        }
                    }
                }
                Some(Binding { keys, command: c.to_string(), when: w.map(String::from), args: None, source: "default" })
            })
            .collect();
        let mut errors = Vec::new();
        if let Ok(text) = std::fs::read_to_string(user_file) {
            match jsonc::parse(&text) {
                Ok(serde_json::Value::Array(items)) => {
                    for it in items {
                        let key = it["key"].as_str().unwrap_or_default();
                        let cmd = it["command"].as_str().unwrap_or_default();
                        let when = it["when"].as_str().map(String::from);
                        let Some(keys) = parse_keys(key) else { continue };
                        if let Some(removed) = cmd.strip_prefix('-') {
                            bindings.retain(|b| !(b.command == removed && b.keys == keys));
                        } else if !cmd.is_empty() {
                            bindings.push(Binding { keys, command: cmd.into(), when, args: it.get("args").cloned(), source: "user" });
                        }
                    }
                }
                Ok(_) => errors.push("keybindings.json must be an array".into()),
                Err(e) => errors.push(format!("keybindings.json: {e}")),
            }
        }
        Keybindings { bindings, errors }
    }

    /// Resolves the pressed keys. User bindings win because later entries are checked first.
    /// Returns `Some(Ok(cmd))`, `Some(Err(()))` when `pressed` is the start of a chord, or `None`.
    pub fn resolve(&self, pressed: &[KeyCombo], ctx: &dyn Fn(&str) -> Option<String>) -> Option<Result<(String, Option<serde_json::Value>), ()>> {
        let mut partial = false;
        for b in self.bindings.iter().rev() {
            if b.keys.len() < pressed.len() || b.keys[..pressed.len()] != *pressed {
                continue;
            }
            if let Some(w) = &b.when {
                if !eval_when(w, ctx) {
                    continue;
                }
            }
            if b.keys.len() == pressed.len() {
                return Some(Ok((b.command.clone(), b.args.clone())));
            }
            partial = true;
        }
        if partial {
            Some(Err(()))
        } else {
            None
        }
    }

    /// Adds bindings extensions contribute: after the defaults, before the person's own, so
    /// `keybindings.json` still wins.
    pub fn add_contributed(&mut self, list: &[(String, String, Option<String>)]) {
        let at = self.bindings.iter().position(|b| b.source == "user").unwrap_or(self.bindings.len());
        let new: Vec<Binding> = list
            .iter()
            .filter(|(_, c, _)| !c.is_empty() && !c.starts_with('-'))
            .filter_map(|(k, c, w)| Some(Binding { keys: parse_keys(k)?, command: c.clone(), when: w.clone(), args: None, source: "extension" }))
            .collect();
        self.bindings.splice(at..at, new);
    }

    pub fn label_for(&self, command: &str) -> Option<String> {
        self.bindings.iter().rev().find(|b| b.command == command).map(|b| b.keys.iter().map(|k| k.label()).collect::<Vec<_>>().join(" "))
    }

    pub fn commands(&self) -> HashSet<String> {
        self.bindings.iter().map(|b| b.command.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contributed_bindings_sit_between_defaults_and_user() {
        let dir = std::env::temp_dir().join(format!("rustide-kb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("keybindings.json");
        std::fs::write(&f, r#"[{"key":"ctrl+alt+k","command":"meu.comando"}]"#).unwrap();
        let mut k = Keybindings::load(&f);
        k.add_contributed(&[("ctrl+alt+k".into(), "ext.comando".into(), None), ("ctrl+alt+j".into(), "ext.outro".into(), None)]);
        let none = |_: &str| None;
        let press = |s: &str| parse_keys(s).unwrap();
        assert_eq!(k.resolve(&press("ctrl+alt+k"), &none), Some(Ok(("meu.comando".into(), None))));
        assert_eq!(k.resolve(&press("ctrl+alt+j"), &none), Some(Ok(("ext.outro".into(), None))));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn chords_and_when() {
        let kb = Keybindings::load(Path::new("does-not-exist.json"));
        let ctx = |k: &str| if k == "editorTextFocus" { Some("true".to_string()) } else { None };
        let mut ctrl_k = KeyCombo::parse("ctrl+k").unwrap();
        if cfg!(target_os = "macos") {
            ctrl_k.ctrl = false;
            ctrl_k.meta = true;
        }
        assert_eq!(kb.resolve(&[ctrl_k.clone()], &ctx), Some(Err(())));
        let f5 = KeyCombo::parse("f5").unwrap();
        assert_eq!(kb.resolve(&[f5], &ctx).unwrap().unwrap().0, "workbench.action.debug.start");
        assert!(eval_when("a && !b", &|k: &str| if k == "a" { Some("true".into()) } else { None }));
        let ctx = |k: &str| match k {
            "a" => Some("true".to_string()),
            "lang" => Some("rust".into()),
            "file" => Some("x.test.ts".into()),
            "n" => Some("3".into()),
            "list" => Some("[\"rust\",\"go\"]".into()),
            _ => None,
        };
        for (expr, want) in [
            ("", true),
            ("(a || b) && !(b || c)", true),
            ("!a || (b && a)", false),
            ("lang == rust && lang != 'go'", true),
            (r"file =~ /\.test\.(js|ts)$/", true),
            (r"file =~ /^X/i && a", true),
            (r"file =~ /a\/b/", false),
            ("n > 2 && n <= 3", true),
            ("lang in list && lang not in list", false),
            ("b == false && false", false),
        ] {
            assert_eq!(eval_when(expr, &ctx), want, "{expr}");
        }
    }
}
