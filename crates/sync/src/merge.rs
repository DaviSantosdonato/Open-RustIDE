//! Joins what changed here with what changed on the other computers since the last time they
//! were equal: key by key in objects, entry by entry in the shortcuts.

use rustide_config::{defaults, jsonc};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Files by their path under `User`, with `/`.
pub type Files = BTreeMap<String, String>;

/// Something that changed in different ways on both sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub file: String,
    /// The key in the file; empty for the whole file.
    pub key: String,
    pub here: String,
    pub there: String,
}

/// Which side wins a conflict, once the person said it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Here,
    There,
}

/// Settings about this computer, not about the person: programs, addresses and the screen.
const MACHINE: &[&str] = &[
    "ai.claude.path",
    "ai.codex.path",
    "ai.openllms.path",
    "ai.openworld.url",
    "debug.adapters",
    "dev.containers.dockerPath",
    "extensions.registry.url",
    "git.path",
    "lsp.servers",
    "remote.SSH.configFile",
    "remote.SSH.path",
    "settingsSync.ignoredSettings",
    "window.zoomLevel",
];

/// Which settings stay on this computer.
pub struct Ignored {
    known: BTreeSet<&'static str>,
    more: Vec<String>,
}

impl Ignored {
    /// `more`: what the person added; with `-` in front, one that goes anyway.
    pub fn new(more: Vec<String>) -> Ignored {
        Ignored { known: defaults::registry().iter().map(|d| d.key).collect(), more }
    }

    pub fn has(&self, key: &str) -> bool {
        if self.more.iter().any(|m| m.strip_prefix('-') == Some(key)) {
            return false;
        }
        if MACHINE.contains(&key) || self.more.iter().any(|m| m == key) {
            return true;
        }
        if self.known.contains(key) {
            return false;
        }
        // Settings of extensions: their names tell the ones with a password or a path.
        let last = key.rsplit('.').next().unwrap_or(key).to_lowercase().replace(['_', '-'], "");
        ["password", "passwd", "secret", "apikey", "credential", "privatekey"].iter().any(|w| last.contains(w))
            || ["token", "tokens", "path", "paths", "executable"].iter().any(|w| last.ends_with(w))
            || key.split('.').any(|p| p == "env")
    }

    /// The same for a key at the top of the file, which can be a block with others inside.
    fn top(&self, key: &str, v: &Value) -> bool {
        if self.has(key) {
            return true;
        }
        let block = key.starts_with('[');
        match v {
            Value::Object(m) if block || !self.known.contains(key) => {
                m.iter().any(|(k, v)| if block { self.top(k, v) } else { self.top(&format!("{key}.{k}"), v) })
            }
            _ => false,
        }
    }
}

fn is_object_file(file: &str) -> bool {
    file.ends_with("settings.json") || file.contains("snippets/")
}

fn object(t: Option<&str>) -> Result<Map<String, Value>, String> {
    match t.map(jsonc::parse).transpose()? {
        None => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m),
        Some(_) => Err("{ }".into()),
    }
}

fn same_text(a: Option<&str>, b: Option<&str>) -> bool {
    let plain = |t: &str| t.replace("\r\n", "\n").trim_end().to_string();
    a.map(plain) == b.map(plain)
}

pub struct Merge<'a> {
    pub ignored: &'a Ignored,
    pub prefer: Option<Side>,
    pub conflicts: Vec<Conflict>,
}

impl Merge<'_> {
    /// The new text of one file: for this computer and for the place both share.
    pub fn file(&mut self, file: &str, base: Option<&str>, here: Option<&str>, there: Option<&str>) -> Result<(Option<String>, Option<String>), String> {
        let settings = file.ends_with("settings.json");
        if file.contains("keybindings") {
            return self.list(base, here, there);
        }
        if is_object_file(file) {
            match self.object(file, settings, base, here, there) {
                // A snippet with a mistake in it still goes, as text.
                Err(_) if !settings => {}
                r => return r,
            }
        }
        let own = |t: Option<&str>| t.map(String::from);
        let pick = if same_text(here, there) {
            return Ok((own(here), own(there)));
        } else if same_text(here, base) || here.is_none() && !same_text(there, base) {
            there
        } else if same_text(there, base) || there.is_none() {
            here
        } else {
            let show = |t: Option<&str>| t.unwrap_or_default().chars().take(200).collect();
            match self.choose(file, "", show(here), show(there)) {
                Side::Here => here,
                Side::There => there,
            }
        };
        Ok((own(pick), own(pick)))
    }

    fn choose(&mut self, file: &str, key: &str, here: String, there: String) -> Side {
        self.conflicts.push(Conflict { file: file.into(), key: key.into(), here, there });
        self.prefer.unwrap_or(Side::Here)
    }

    fn object(
        &mut self,
        file: &str,
        settings: bool,
        base: Option<&str>,
        here: Option<&str>,
        there: Option<&str>,
    ) -> Result<(Option<String>, Option<String>), String> {
        let ignored = self.ignored;
        let stays = |k: &str, v: &Value| settings && ignored.top(k, v);
        let split = |m: Map<String, Value>| -> (Map<String, Value>, Map<String, Value>) { m.into_iter().partition(|(k, v)| !stays(k, v)) };
        let (l, own) = split(object(here)?);
        let (r, theirs) = split(object(there)?);
        let (b, _) = split(object(base).unwrap_or_default());
        let own_text = |t: Option<&str>| t.map(String::from);
        let (had, l, r) = (base.map(|_| &b), here.map(|_| &l), there.map(|_| &r));
        // One side's text with its own private keys changed for the other side's.
        let moved = |t: &str, out: &Map<String, Value>, add: &Map<String, Value>| {
            let mut t = t.to_string();
            for (k, v) in out.iter().filter(|(k, _)| !add.contains_key(*k)).map(|(k, _)| (k, None)).chain(add.iter().map(|(k, v)| (k, Some(v)))) {
                t = jsonc::set_key(&t, k, v).ok_or("{ }")?;
            }
            Ok::<String, String>(t)
        };
        if l == r {
            return Ok((own_text(here), own_text(there)));
        }
        // Deleting loses to a change made on the other side.
        if l == had || (l.is_none() && r != had) {
            let mine = match there {
                Some(t) => Some(moved(t, &theirs, &own)?),
                None if own.is_empty() || file.starts_with("profiles/") => None,
                None => Some(moved("{\n}\n", &Map::new(), &own)?),
            };
            return Ok((mine, own_text(there)));
        }
        if r == had || r.is_none() {
            let shared = match here {
                Some(t) => Some(moved(t, &own, &theirs)?),
                None => None,
            };
            return Ok((own_text(here), shared));
        }
        let (Some(l), Some(r), Some(here)) = (l, r, here) else { return Ok((own_text(here), own_text(there))) };
        let joined = self.map(file, "", &b, l, r);
        let mut text = here.to_string();
        for k in l.keys().filter(|k| !joined.contains_key(*k)) {
            text = jsonc::set_key(&text, k, None).ok_or("{ }")?;
        }
        for (k, v) in joined.iter().filter(|(k, v)| l.get(*k) != Some(v)) {
            text = jsonc::set_key(&text, k, Some(v)).ok_or("{ }")?;
        }
        let shared = moved(&text, &own, &theirs)?;
        Ok((Some(text), Some(shared)))
    }

    fn map(&mut self, file: &str, prefix: &str, b: &Map<String, Value>, l: &Map<String, Value>, r: &Map<String, Value>) -> Map<String, Value> {
        let mut out = Map::new();
        for k in l.keys().chain(r.keys().filter(|k| !l.contains_key(*k))) {
            let (vb, vl, vr) = (b.get(k), l.get(k), r.get(k));
            let v = if vl == vr || vr == vb {
                vl
            } else if vl == vb {
                vr
            } else {
                let path = if prefix.is_empty() { k.clone() } else { format!("{prefix} > {k}") };
                match (vl, vr) {
                    (Some(Value::Object(a)), Some(Value::Object(c))) => {
                        let old = vb.and_then(|v| v.as_object()).cloned().unwrap_or_default();
                        out.insert(k.clone(), Value::Object(self.map(file, &path, &old, a, c)));
                        continue;
                    }
                    (Some(a), Some(c)) => match self.choose(file, &path, a.to_string(), c.to_string()) {
                        Side::Here => vl,
                        Side::There => vr,
                    },
                    // Changed on one side and taken out on the other: the change stays.
                    _ => vl.or(vr),
                }
            };
            if let Some(v) = v {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }

    /// Shortcuts: each entry stands by itself, so both sides' changes always fit.
    fn list(&mut self, base: Option<&str>, here: Option<&str>, there: Option<&str>) -> Result<(Option<String>, Option<String>), String> {
        let read = |t: Option<&str>| match t.map(jsonc::parse).transpose()? {
            None => Ok(None),
            Some(Value::Array(a)) => Ok(Some(a)),
            // An empty file.
            Some(Value::Object(m)) if m.is_empty() => Ok(Some(Vec::new())),
            Some(_) => Err("[ ]".to_string()),
        };
        let (b, l, r) = (read(base).unwrap_or_default(), read(here)?, read(there)?);
        let own = |t: Option<&str>| t.map(String::from);
        if l == r {
            return Ok((own(here), own(there)));
        }
        if l == b || l.is_none() {
            return Ok((own(there), own(there)));
        }
        if r == b || r.is_none() {
            return Ok((own(here), own(here)));
        }
        let (b, l, r) = (b.unwrap_or_default(), l.unwrap_or_default(), r.unwrap_or_default());
        let mut all: Vec<Value> = l.iter().filter(|x| !b.contains(x) || r.contains(x)).cloned().collect();
        all.extend(r.iter().filter(|x| !b.contains(x) && !l.contains(x)).cloned());
        let text = serde_json::to_string_pretty(&Value::Array(all)).unwrap_or_default() + "\n";
        Ok((Some(text.clone()), Some(text)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn join(file: &str, b: Option<&str>, l: Option<&str>, r: Option<&str>, prefer: Option<Side>) -> (Option<String>, Option<String>, Vec<Conflict>) {
        let ignored = Ignored::new(vec!["minha.opcao".into(), "-git.path".into()]);
        let mut m = Merge { ignored: &ignored, prefer, conflicts: Vec::new() };
        let (a, c) = m.file(file, b, l, r).unwrap();
        (a, c, m.conflicts)
    }

    #[test]
    fn both_sides_change_different_settings() {
        let base = "{\n  // letra\n  \"editor.fontSize\": 14,\n  \"editor.tabSize\": 4\n}\n";
        let here = base.replace("14", "16").replace("{\n  // letra", "{\n  \"ai.claude.path\": \"C:/claude.exe\",\n  // letra");
        let there = "{\n  \"editor.fontSize\": 14,\n  \"editor.wordWrap\": \"on\",\n  \"ai.claude.path\": \"/usr/bin/claude\"\n}\n";
        let (a, c, conflicts) = join("settings.json", Some(base), Some(&here), Some(there), None);
        let (a, c) = (a.unwrap(), c.unwrap());
        assert!(conflicts.is_empty() && a.contains("// letra"), "{a}");
        let (av, cv) = (jsonc::parse(&a).unwrap(), jsonc::parse(&c).unwrap());
        for v in [&av, &cv] {
            assert_eq!((&v["editor.fontSize"], &v["editor.wordWrap"], v.get("editor.tabSize")), (&16.into(), &"on".into(), None));
        }
        // Each one keeps its own path, and this one's never leaves.
        assert_eq!((&av["ai.claude.path"], &cv["ai.claude.path"]), (&"C:/claude.exe".into(), &"/usr/bin/claude".into()));
        // The next time nothing is left to do, on either side.
        let again = join("settings.json", Some(&c), Some(&a), Some(&c), None);
        assert_eq!((again.0.unwrap(), again.1.unwrap()), (a, c));
    }

    #[test]
    fn the_same_setting_changed_twice_waits_for_the_person() {
        let ask = |p| join("settings.json", Some("{\"a.x\":1}"), Some("{\"a.x\":2}"), Some("{\"a.x\":3}"), p);
        assert_eq!(ask(None).2, [Conflict { file: "settings.json".into(), key: "a.x".into(), here: "2".into(), there: "3".into() }]);
        assert_eq!(ask(Some(Side::Here)).1.unwrap(), "{\"a.x\":2}");
        assert_eq!(ask(Some(Side::There)).0.unwrap(), "{\"a.x\":3}");
        // Inside a block, only what differs.
        let (a, _, c) = join("settings.json", Some("{}"), Some("{\"[rust]\":{\"a\":1}}"), Some("{\"[rust]\":{\"b\":2}}"), None);
        assert!(c.is_empty());
        assert_eq!(jsonc::parse(&a.unwrap()).unwrap()["[rust]"], serde_json::json!({ "a": 1, "b": 2 }));
    }

    #[test]
    fn a_new_computer_takes_what_is_there() {
        let there = "{\n  \"editor.fontSize\": 18\n}\n";
        for here in [None, Some("{}"), Some("{\"git.path\":\"x\"}")] {
            let (a, c, conflicts) = join("settings.json", None, here, Some(there), None);
            assert!(conflicts.is_empty());
            assert_eq!(jsonc::parse(&a.unwrap()).unwrap()["editor.fontSize"], 18);
            assert!(c.unwrap().contains("18"));
        }
        // And the first one sends what it has, but not what is only its own.
        let (a, c, _) = join("settings.json", None, Some("{\"minha.opcao\":1,\"editor.tabSize\":2}"), None, None);
        assert_eq!((a.unwrap().as_str(), c.unwrap().as_str()), ("{\"minha.opcao\":1,\"editor.tabSize\":2}", "{\"editor.tabSize\":2}"));
    }

    #[test]
    fn what_stays_on_this_computer() {
        let i = Ignored::new(vec!["minha.opcao".into(), "-git.path".into()]);
        for k in ["ai.codex.path", "minha.opcao", "x.apiKey", "x.githubToken", "x.pythonPath", "terminal.integrated.env.windows", "x.client_secret"] {
            assert!(i.has(k), "{k}");
        }
        for k in ["git.path", "editor.fontSize", "editor.semanticTokenColorCustomizations", "editor.wordWrap"] {
            assert!(!i.has(k), "{k}");
        }
        assert!(i.top("x", &serde_json::json!({ "a": { "apiKey": "1" } })) && i.top("[rust]", &serde_json::json!({ "x.token": "1" })));
        assert!(!i.top("files.exclude", &serde_json::json!({ "path": true })));
    }

    #[test]
    fn shortcuts_and_snippets() {
        let (a, c, _) = join(
            "keybindings.json",
            Some("[{\"key\":\"a\"},{\"key\":\"b\"}]"),
            Some("[{\"key\":\"a\"},{\"key\":\"c\"}]"),
            Some("[{\"key\":\"a\"},{\"key\":\"b\"},{\"key\":\"d\"}]"),
            None,
        );
        assert_eq!(a, c);
        assert_eq!(jsonc::parse(&a.unwrap()).unwrap(), serde_json::json!([{ "key": "a" }, { "key": "c" }, { "key": "d" }]));
        let (a, _, c) = join("snippets/rust.json", None, Some("{\"um\":{\"body\":\"1\"}}"), Some("{\"dois\":{\"body\":\"2\"}}"), None);
        assert!(c.is_empty() && a.unwrap().contains("dois"));
        // Broken: as text, and the person chooses.
        assert_eq!(join("snippets/rust.json", None, Some("{ x"), Some("{}"), None).2.len(), 1);
        // Taken out on one side and not touched on the other; and touched.
        assert_eq!(join("snippets/rust.json", Some("{}"), Some("{}"), None, None).0, None);
        assert_eq!(join("snippets/rust.json", Some("{}"), Some("{\"a\":1}"), None, None).1.as_deref(), Some("{\"a\":1}"));
        assert_eq!(join("snippets/rust.json", Some("{}"), None, Some("{}"), None).1, None);
    }

    #[test]
    fn a_settings_file_with_a_mistake_stops_it() {
        let ignored = Ignored::new(Vec::new());
        let mut m = Merge { ignored: &ignored, prefer: None, conflicts: Vec::new() };
        assert!(m.file("settings.json", None, Some("{ \"a\": "), Some("{}")).is_err());
    }
}
