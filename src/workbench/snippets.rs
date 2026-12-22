//! Snippets in completion: from extensions (`contributes.snippets`) and the person's own
//! files in `User/snippets` (`<language>.json` and `*.code-snippets`).

use super::Workbench;
use std::path::PathBuf;

pub fn user_dir() -> PathBuf {
    rustide_config::paths::user_dir().join("snippets")
}

/// Snippets that come with Open RustIDE, for languages with no extension to bring them.
fn builtin(lang: &str) -> Vec<rustide_extensions::Snippet> {
    let text = match lang {
        "rattle" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/snippets/rattle.json")),
        "antt" => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/snippets/antt.json")),
        _ => return Vec::new(),
    };
    rustide_extensions::parse_snippets(text, None)
}

impl Workbench {
    /// Completion items for the snippets of `lang`, read once and kept until extensions or
    /// snippet files change.
    pub fn snippet_items(&mut self, lang: &str) -> Vec<rustide_lsp::CompletionItem> {
        if let Some(v) = self.snippet_cache.get(lang) {
            return v.clone();
        }
        let mut snippets = builtin(lang);
        for e in &self.extensions {
            for (l, f) in &e.snippet_files {
                if l == lang || l == "*" {
                    snippets.extend(rustide_extensions::read_snippets(f, Some(lang)));
                }
            }
        }
        let dir = user_dir();
        snippets.extend(rustide_extensions::read_snippets(&dir.join(format!("{lang}.json")), Some(lang)));
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for f in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "code-snippets")) {
                snippets.extend(rustide_extensions::read_snippets(&f, Some(lang)));
            }
        }
        let items: Vec<rustide_lsp::CompletionItem> = snippets
            .into_iter()
            .flat_map(|s| {
                s.prefixes.into_iter().map(move |p| rustide_lsp::CompletionItem {
                    label: p.clone(),
                    kind: 15,
                    detail: if s.description.is_empty() { s.name.clone() } else { s.description.clone() },
                    insert_text: s.body.clone(),
                    range: None,
                    sort_text: format!("~{p}"),
                    filter_text: p,
                    snippet: true,
                    ..Default::default()
                })
            })
            .collect();
        self.snippet_cache.insert(lang.to_string(), items.clone());
        items
    }

    /// Opens (creating it if needed) the person's snippet file for the active language.
    pub fn open_user_snippets(&mut self) {
        let lang = self.active_doc().map(|d| d.language.clone()).unwrap_or_else(|| "global".into());
        let dir = user_dir();
        let _ = std::fs::create_dir_all(&dir);
        let file = if lang == "global" { dir.join("global.code-snippets") } else { dir.join(format!("{lang}.json")) };
        if !file.exists() {
            let example = "{\n\t// Cada snippet tem um nome, um prefixo para digitar e o corpo que entra no lugar.\n\t// $1, $2 são campos; ${1:texto} já vem preenchido; $0 é onde o cursor termina.\n\t// \"Exemplo\": {\n\t// \t\"prefix\": \"ex\",\n\t// \t\"body\": [\"exemplo(${1:valor});\", \"$0\"],\n\t// \t\"description\": \"Um exemplo\"\n\t// }\n}\n";
            let _ = std::fs::write(&file, example);
        }
        self.open_path(&file, None, false);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn builtin_snippets_parse_and_expand() {
        for lang in ["rattle", "antt"] {
            let s = super::builtin(lang);
            assert!(s.len() >= 5, "{lang}: {}", s.len());
            for x in s {
                let (text, fields) = rustide_text::snippet::expand_fields(&x.body, &|_: &str| None);
                assert!(!text.is_empty() && !fields.is_empty(), "{lang} {}", x.name);
            }
        }
    }
}
