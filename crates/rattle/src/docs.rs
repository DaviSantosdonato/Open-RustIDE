//! Rattle's own documentation, kept with the program so that an assistant can look things up without
//! the network and without guessing. The files are unchanged copies (see `docs/README.md`).

pub struct Doc {
    pub id: &'static str,
    pub about: &'static str,
    pub text: &'static str,
}

pub const DOCS: &[Doc] = &[
    Doc { id: "rattle", about: "Start here: how to write and prove a Rattle crate, with a whole example to copy.", text: include_str!("../docs/rattle.md") },
    Doc { id: "antt", about: "AnTT, the language of contracts, specs and proofs: syntax, tactics, common errors.", text: include_str!("../docs/antt.md") },
    Doc { id: "errors", about: "What each message or open goal means, and what to write.", text: include_str!("../docs/errors.md") },
    Doc { id: "lemmas", about: "Library lemmas on lists, bits and floats.", text: include_str!("../docs/lemmas.md") },
    Doc { id: "large", about: "Large programs, and fast code under a simple spec.", text: include_str!("../docs/large.md") },
    Doc { id: "guide", about: "The official guide: the language from first programs to proofs.", text: include_str!("../docs/guide.md") },
    Doc { id: "reference", about: "The language reference: every clause, attribute and rule.", text: include_str!("../docs/reference.md") },
    Doc { id: "threat-model", about: "What a verdict guarantees, what is trusted, known holes.", text: include_str!("../docs/threat-model.md") },
];

pub fn find(id: &str) -> Option<&'static Doc> {
    DOCS.iter().find(|d| d.id == id)
}

#[derive(Clone, Debug)]
pub struct Section {
    pub doc: &'static str,
    pub heading: String,
    pub text: String,
}

/// Splits a document at its headings. The rows of a table are sections of their own, with the table's
/// header, since one table may hold forty unrelated answers.
fn sections(doc: &'static Doc) -> Vec<Section> {
    let mut out = Vec::new();
    let (mut heading, mut text) = (doc.id.to_string(), String::new());
    let (mut fenced, mut header) = (false, None::<String>);
    let lines: Vec<&str> = doc.text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("```") {
            fenced = !fenced;
        }
        if !fenced && line.starts_with('#') {
            out.push(Section {
                doc: doc.id,
                heading: std::mem::replace(&mut heading, line.trim_start_matches('#').trim().to_string()),
                text: std::mem::take(&mut text),
            });
            header = None;
        } else if !fenced && line.starts_with('|') {
            if lines.get(i + 1).is_some_and(|n| n.starts_with("|---")) {
                header = Some(line.to_string());
            } else if let (Some(h), false) = (&header, line.starts_with("|---")) {
                let columns = h.matches('|').count().saturating_sub(1);
                out.push(Section { doc: doc.id, heading: heading.clone(), text: format!("{h}\n|{}\n{line}\n", "---|".repeat(columns)) });
            }
        } else {
            text.push_str(line);
            text.push('\n');
        }
    }
    out.push(Section { doc: doc.id, heading, text });
    out.retain(|s| !s.text.trim().is_empty());
    out
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| c.is_whitespace() || "`'\",.;:()[]{}|".contains(c))
        .map(str::to_string)
        .filter(|w| !w.is_empty() && !matches!(w.as_str(), "a" | "an" | "the" | "of" | "to" | "in" | "is" | "how" | "do" | "i" | "for" | "and" | "with" | "it"))
        .collect()
}

/// The sections that say most about the query's words, best first. Rare words count more.
pub fn search(query: &str, limit: usize) -> Vec<Section> {
    let mut wanted = words(query);
    wanted.sort();
    wanted.dedup();
    let all: Vec<(Section, Vec<String>, Vec<String>)> = DOCS
        .iter()
        .flat_map(sections)
        .map(|s| {
            let (h, t) = (words(&s.heading), words(&s.text));
            (s, h, t)
        })
        .collect();
    let mut scored: Vec<(f64, usize)> = Vec::new();
    let near = |w: &String, q: &String| w == q || (q.chars().count() >= 4 && w.contains(q.as_str()));
    let rarity: Vec<f64> = wanted
        .iter()
        .map(|q| {
            let n = all.iter().filter(|(_, h, t)| h.iter().chain(t).any(|w| near(w, q))).count();
            ((all.len() as f64 + 1.0) / (n as f64 + 1.0)).ln()
        })
        .collect();
    for (i, (_, h, t)) in all.iter().enumerate() {
        let mut score = 0.0;
        for (q, rare) in wanted.iter().zip(&rarity) {
            let count = t.iter().filter(|w| near(w, q)).count() as f64;
            // A long section mentions many words; what matters is how much of it is about this one.
            score += rare * (count / (count + 0.5 + t.len() as f64 / 200.0));
            score += rare * if h.iter().any(|w| near(w, q)) { 1.0 } else { 0.0 };
        }
        if score > 0.0 {
            scored.push((score, i));
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(limit).map(|(_, i)| all[i].0.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_what_an_assistant_would_ask() {
        let top = |q: &str| search(q, 3).iter().map(|s| format!("{}#{}\n{}", s.doc, s.heading, s.text)).collect::<Vec<_>>().join("\n");
        assert!(top("loop invariant measure").contains("loop-"));
        assert!(top("unfolding does not unfold here").contains("unfolding"));
        assert!(top("goal is not yet determined omega").contains("not yet determined"));
        assert!(top("known holes").contains("threat-model#"));
        assert!(search("zzzzqqq", 3).is_empty());
        assert!(search("", 3).is_empty());
    }

    #[test]
    fn a_table_row_comes_alone_with_its_header() {
        let s = search("overflow_ closure FnMut call_mut", 1);
        assert_eq!(s[0].text.lines().count(), 3, "{}", s[0].text);
    }
}
