//! Interface language. The interface is written in Brazilian Portuguese; with
//! `"workbench.language": "en"` the texts found in `i18n/en.tsv` are shown in English.
//! Texts are looked up as written and also in capitals (section headers are drawn in capitals).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// `format!` with the Portuguese and the English template: picks by the interface language.
#[macro_export]
macro_rules! tf {
    ($pt:literal, $en:literal $(, $a:expr)* $(,)?) => {
        if $crate::i18n::is_english() { format!($en $(, $a)*) } else { format!($pt $(, $a)*) }
    };
}

/// Tests that switch the language or read labels hold this, so they don't see each other's language.
#[cfg(test)]
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

fn unescape(s: &str) -> String {
    s.replace("\\\\", "\u{0}").replace("\\\"", "\"").replace('\u{0}', "\\")
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        for line in include_str!("i18n/en.tsv").lines() {
            let Some((pt, en)) = line.split_once('\t') else { continue };
            let (pt, en) = (unescape(pt), unescape(en));
            let up = (pt.to_uppercase(), en.to_uppercase());
            m.insert(&*Box::leak(pt.into_boxed_str()), &*Box::leak(en.into_boxed_str()));
            m.entry(&*Box::leak(up.0.into_boxed_str())).or_insert(&*Box::leak(up.1.into_boxed_str()));
        }
        m
    })
}

/// The text in the interface language.
pub fn t(s: &'static str) -> &'static str {
    if !is_english() {
        return s;
    }
    table().get(s).copied().unwrap_or(s)
}

/// Like [`t`] for text built at run time.
pub fn tr(s: &str) -> String {
    if !is_english() {
        return s.to_string();
    }
    table().get(s).map(|e| e.to_string()).unwrap_or_else(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_settings_have_english() {
        let settings = rustide_config::defaults::registry();
        let all = settings.iter().map(|d| d.description).chain(crate::workbench::commands::COMMANDS.iter().map(|c| c.1));
        let missing: Vec<&str> = all.filter(|s| !table().contains_key(s)).collect();
        assert!(missing.is_empty(), "no line in en.tsv for:\n{}", missing.join("\n"));
    }

    #[test]
    fn table_is_well_formed_and_lookups_follow_the_setting() {
        let _l = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for (i, line) in include_str!("i18n/en.tsv").lines().enumerate() {
            let cols: Vec<_> = line.split('\t').collect();
            assert!(cols.len() == 2 && !cols[1].trim().is_empty(), "line {} of en.tsv: {line:?}", i + 1);
        }
        set_english(true);
        assert_eq!(t("Arquivo"), "File");
        assert_eq!(t("EXPLORADOR"), "EXPLORER");
        assert_eq!(t("Dividir à direita (Ctrl+\\)"), "Split Right (Ctrl+\\)");
        assert_eq!(t("texto sem tradução"), "texto sem tradução");
        set_english(false);
        assert_eq!(t("Arquivo"), "Arquivo");
    }
}
