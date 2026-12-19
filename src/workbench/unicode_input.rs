//! Unicode input for Rattle and AnTT: `\to` followed by a space or punctuation becomes `→`,
//! `\N` becomes `ℕ`, `\lambda` becomes `λ`. Names are letters only, so `\n` in a string is
//! left alone unless it is a known name.

use rustide_text::editor::EditorState;
use rustide_text::model::{Position, Selection};

/// The languages that get the abbreviations.
pub fn applies(language: &str) -> bool {
    matches!(language, "rattle" | "antt")
}

const TABLE: &[(&str, &str)] = &[
    ("to", "→"),
    ("r", "→"),
    ("l", "←"),
    ("lr", "↔"),
    ("R", "⇒"),
    ("mapsto", "↦"),
    ("equiv", "≡"),
    ("ne", "≠"),
    ("neq", "≠"),
    ("le", "≤"),
    ("ge", "≥"),
    ("and", "∧"),
    ("or", "∨"),
    ("not", "¬"),
    ("all", "∀"),
    ("forall", "∀"),
    ("ex", "∃"),
    ("exists", "∃"),
    ("comp", "∘"),
    ("circ", "∘"),
    ("x", "×"),
    ("times", "×"),
    ("in", "∈"),
    ("sub", "⊆"),
    ("top", "⊤"),
    ("bot", "⊥"),
    ("vdash", "⊢"),
    ("lq", "«"),
    ("rq", "»"),
    ("langle", "⟨"),
    ("rangle", "⟩"),
    ("N", "ℕ"),
    ("Z", "ℤ"),
    ("I", "𝕀"),
    ("F", "𝔽"),
    ("lambda", "λ"),
    ("Pi", "Π"),
    ("Sigma", "Σ"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("phi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
];

/// For the text before the cursor, the number of chars to replace and the symbol.
pub fn expand(before: &str) -> Option<(usize, &'static str)> {
    let slash = before.rfind('\\')?;
    let name = &before[slash + 1..];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    TABLE.iter().find(|(n, _)| *n == name).map(|(_, s)| (name.chars().count() + 1, *s))
}

/// Replaces a finished `\name` before the single caret. Called before a space or punctuation
/// is typed; returns whether it replaced something.
pub fn apply(ed: &mut EditorState) -> bool {
    if ed.selections.len() != 1 || !ed.selections[0].is_empty() {
        return false;
    }
    let p = ed.selections[0].start();
    let before: String = ed.model.line(p.line).chars().take(p.col).collect();
    let Some((n, sym)) = expand(&before) else { return false };
    let start = Position::new(p.line, p.col - n);
    let (a, b) = (ed.model.offset_of(start), ed.model.offset_of(p));
    ed.replace_ranges(vec![(a, b, sym.to_string())]);
    ed.selections = vec![Selection::caret(Position::new(p.line, start.col + sym.chars().count()))];
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_names_expand_and_others_stay() {
        assert_eq!(expand("f : ℕ \\to"), Some((3, "→")));
        assert_eq!(expand("\\N"), Some((2, "ℕ")));
        assert_eq!(expand("x \\lambda"), Some((7, "λ")));
        assert_eq!(expand("\"a\\q"), None);
        assert_eq!(expand("\\to x"), None);
        assert_eq!(expand("sem barra"), None);
        assert!(applies("antt") && applies("rattle") && !applies("rust"));
    }

    #[test]
    fn replaces_before_the_caret() {
        let mut ed = EditorState::new(rustide_text::TextModel::new("abbrev f : \\N \\to"));
        let end = ed.model.line(0).chars().count();
        ed.selections = vec![Selection::caret(Position::new(0, end))];
        assert!(apply(&mut ed));
        ed.type_text(" ");
        assert_eq!(ed.model.line(0), "abbrev f : \\N → ");
        assert_eq!(ed.primary().start(), Position::new(0, 16));
    }
}
