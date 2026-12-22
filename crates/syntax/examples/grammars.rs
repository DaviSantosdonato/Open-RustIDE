//! Times the grammars of a folder of extensions on a file:
//! `cargo run --release -p rustide-syntax --example grammars -- <extensions> <language> <file> [line]`
//! With a line number, prints its scopes; with `json`, the scopes of every UTF-16 unit.
use rustide_syntax::textmate::{Source, Tokenizer};
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut sources = Vec::new();
    for e in std::fs::read_dir(&a[0]).unwrap().flatten() {
        let dir = e.path();
        let Ok(t) = std::fs::read_to_string(dir.join("package.json")) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
        for g in v["contributes"]["grammars"].as_array().into_iter().flatten() {
            let list = |k: &str| g[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
            sources.push(Source {
                language: g["language"].as_str().map(String::from),
                scope: g["scopeName"].as_str().unwrap_or("").into(),
                path: dir.join(g["path"].as_str().unwrap_or("")),
                inject_to: list("injectTo"),
            });
        }
    }
    let mut t = Tokenizer::new(sources);
    let text = std::fs::read_to_string(&a[2]).unwrap();
    let show: Option<usize> = a.get(3).and_then(|n| n.parse().ok());
    if a.get(3).is_some_and(|x| x == "json") {
        let (mut state, mut out) = (None, Vec::new());
        for l in text.split('\n').map(|l| l.trim_end_matches('\r')) {
            let (spans, next) = t.line(&a[1], l, state.as_ref()).expect("no grammar");
            state = Some(next);
            out.push(spans.iter().flat_map(|s| vec![s.scope; l[s.start..s.end].encode_utf16().count()]).collect::<Vec<_>>());
        }
        println!("{}", serde_json::to_string(&out).unwrap());
        return;
    }
    for pass in 0..2 {
        let (mut state, mut worst, start) = (None, (0, std::time::Duration::ZERO), Instant::now());
        for (i, l) in text.lines().enumerate() {
            let s = Instant::now();
            let (spans, next) = t.line(&a[1], l, state.as_ref()).expect("no grammar");
            state = Some(next);
            if s.elapsed() > worst.1 {
                worst = (i + 1, s.elapsed());
            }
            if pass == 0 && show == Some(i + 1) {
                spans.iter().for_each(|s| println!("{:?}  {}", &l[s.start..s.end], s.scope));
            }
        }
        t.refused.drain(..).for_each(|(p, e)| println!("refused: {e}\n    {p}"));
        println!("{} pass {pass}: {} lines in {:?}, slowest {} {:?}", a[1], text.lines().count(), start.elapsed(), worst.0, worst.1);
    }
}
