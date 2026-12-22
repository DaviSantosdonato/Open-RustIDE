//! Small projects tested by the real tools. What is not installed is left out, except on GitHub,
//! where all of these are.

use rustide_testing::{run, scan, Board, Event, Kind, State, Trouble};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rustide-testing-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (f, text) in files {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

fn installed(program: &str) -> bool {
    let ok = std::process::Command::new(program).arg(if program == "go" { "version" } else { "--version" }).output().is_ok_and(|o| o.status.success());
    assert!(ok || std::env::var_os("GITHUB_ACTIONS").is_none(), "{program} is missing");
    ok
}

fn board(d: &Path) -> Board {
    let mut b = Board::default();
    b.replace(scan(d, &Default::default(), &AtomicBool::new(false)));
    b
}

fn go(b: &mut Board, pick: &[usize]) -> Vec<Result<(), Trouble>> {
    let mut ends = Vec::new();
    let mut said = String::new();
    for j in b.start(pick) {
        run(&j, &AtomicBool::new(false), |e| match e {
            Event::Hit(h) => {
                b.take(h);
            }
            Event::Line(l) => said += &format!("{l}\n"),
            Event::End(r) => ends.push(r),
        });
    }
    b.finish();
    println!("{said}\n{ends:?}");
    ends
}

fn all(b: &Board) -> Vec<usize> {
    (0..b.items.len()).collect()
}

fn named(b: &Board, title: &str) -> usize {
    b.items.iter().position(|i| i.test.title() == title).unwrap_or_else(|| panic!("no {title}"))
}

/// Title, state, line of the failure and what it says must contain.
fn check(b: &Board, want: &[(&str, State, Option<usize>, &str)]) {
    let got: Vec<_> = b.items.iter().map(|i| (i.test.title(), i.result.state, i.result.at.as_ref().map(|a| a.1), i.result.brief.as_str())).collect();
    println!("{got:#?}");
    assert_eq!(got.iter().map(|g| (g.0, g.1, g.2)).collect::<Vec<_>>(), want.iter().map(|w| (w.0, w.1, w.2)).collect::<Vec<_>>());
    for (g, w) in got.iter().zip(want) {
        assert!(g.3.contains(w.3), "{:?} does not say {:?}", g.3, w.3);
    }
}

const LIB: &str = "pub mod dentro;\npub fn soma(a: i32, b: i32) -> i32 { a + b }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn passa() { println!(\"oi\"); assert_eq!(super::soma(1, 2), 3); }\n    #[test]\n    fn falha() {\n        assert_eq!(super::soma(1, 2), 4, \"conta errada\");\n    }\n    #[test]\n    #[ignore = \"lento\"]\n    fn pulado() {}\n    #[test]\n    #[should_panic]\n    fn estoura() { panic!(\"x\") }\n}\n";

#[test]
fn cargo_workspace() {
    let d = folder(
        "cargo",
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"um\", \"dois\"]\nresolver = \"2\"\n"),
            ("um/Cargo.toml", "[package]\nname = \"um-x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            ("um/src/lib.rs", LIB),
            ("um/src/dentro.rs", "#[test]\nfn igual() { panic!(\"em um\") }\n"),
            ("um/tests/geral.rs", "#[test]\nfn fora() { assert_eq!(um_x::soma(2, 2), 4); }\n"),
            ("dois/Cargo.toml", "[package]\nname = \"dois\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            ("dois/src/main.rs", "mod dentro;\nfn main() {}\n"),
            ("dois/src/dentro.rs", "#[test]\nfn igual() {}\n"),
        ],
    );
    let mut b = board(&d);
    let every = all(&b);
    assert_eq!(go(&mut b, &every), [Ok(())]);
    use State::*;
    check(
        &b,
        &[
            ("igual", Passed, None, ""),
            ("igual", Failed, Some(1), "em um"),
            ("passa", Passed, None, ""),
            ("falha", Failed, Some(8), "conta errada"),
            ("pulado", Skipped, None, ""),
            ("estoura", Passed, None, ""),
            ("fora", Passed, None, ""),
        ],
    );
    // One alone, even the one left out; the others keep what they had.
    let one = named(&b, "pulado");
    go(&mut b, &[one]);
    assert_eq!(b.items[one].result.state, Passed);
    assert_eq!(b.count().failed, 2);
    let some = [named(&b, "fora"), named(&b, "falha")];
    go(&mut b, &some);
    assert_eq!(some.map(|i| b.items[i].result.state), [Passed, Failed]);
    // The debugger gets the executable of the right target.
    let v = rustide_testing::debug_launch(&b.items[one].test, &AtomicBool::new(false), |_| {}).unwrap().unwrap();
    assert!(Path::new(v["program"].as_str().unwrap()).is_file(), "{v}");
    // Code that does not compile says so.
    std::fs::write(d.join("dois/src/main.rs"), "mod dentro;\nfn main() { x }\n").unwrap();
    let first = named(&b, "igual");
    assert_eq!(go(&mut b, &[first]), [Err(Trouble::Broken)]);
    assert_eq!(b.items[first].result.state, Unknown);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn stopping_ends_the_program() {
    let d = folder(
        "parar",
        &[
            ("Cargo.toml", "[package]\nname = \"parar\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n"),
            ("src/lib.rs", "#[test]\nfn dorme() { std::thread::sleep(std::time::Duration::from_secs(60)) }\n"),
        ],
    );
    let mut b = board(&d);
    let jobs = b.start(&[0]);
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let (s, t) = (stop.clone(), std::time::Instant::now());
    let mut end = None;
    run(&jobs[0], &stop, |e| match e {
        Event::Line(l) if l.starts_with("running") => s.store(true, std::sync::atomic::Ordering::Relaxed),
        Event::End(r) => end = Some(r),
        _ => {}
    });
    assert_eq!(end, Some(Err(Trouble::Stopped)));
    assert!(t.elapsed().as_secs() < 50);
    // Nothing keeps the executable open.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::fs::remove_dir_all(&d).is_err() {
        assert!(std::time::Instant::now() < until, "the test still runs");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

const PY: &str = "import unittest\nclass Conta(unittest.TestCase):\n    def test_passa(self):\n        \"\"\"Doc aqui\"\"\"\n        self.assertEqual(1 + 1, 2)\n    def test_falha(self):\n        self.assertEqual(1 + 1, 3, \"conta errada\")\n    @unittest.skip(\"depois\")\n    def test_pula(self): pass\n";

#[test]
fn python_unittest() {
    let python = rustide_testing::python(Path::new("/"));
    if !installed(&python) {
        return;
    }
    let d = folder("unittest", &[("tests/test_a.py", PY)]);
    let mut b = board(&d);
    let every = all(&b);
    assert_eq!(go(&mut b, &every), [Ok(())]);
    check(&b, &[("test_passa", State::Passed, None, ""), ("test_falha", State::Failed, Some(6), "conta errada"), ("test_pula", State::Skipped, None, "")]);
    go(&mut b, &[1]);
    assert_eq!(b.items[1].result.state, State::Failed);
    let _ = std::fs::remove_dir_all(&d);
}

fn js(import: &str) -> String {
    format!("{import}\ndescribe('conta (nova)', () => {{\n  it('soma um', () => {{}});\n  it('falha', () => {{ throw new Error('conta errada'); }});\n  it.skip('pula', () => {{}});\n}});\nit('falha', () => {{}});\n")
}

fn check_js(d: &Path, kind: Kind) {
    let mut b = board(d);
    b.items.retain(|i| i.test.kind == kind);
    let every = all(&b);
    assert_eq!(go(&mut b, &every), [Ok(())]);
    let want = [
        ("soma um", State::Passed, None, ""),
        ("falha", State::Failed, Some(3), "conta errada"),
        ("pula", State::Skipped, None, ""),
        ("falha", State::Passed, None, ""),
    ];
    check(&b, &want);
    // Only one, without touching the others.
    let mut b = board(d);
    b.items.retain(|i| i.test.kind == kind);
    go(&mut b, &[1]);
    assert_eq!(b.items.iter().map(|i| i.result.state).take(3).collect::<Vec<_>>(), [State::Unknown, State::Failed, State::Unknown]);
}

#[test]
fn node_tests() {
    if !installed("node") {
        return;
    }
    let d = folder("node", &[("package.json", "{\"name\": \"x\"}"), ("test/a.test.mjs", &js("import { describe, it } from 'node:test';"))]);
    check_js(&d, Kind::Node);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn go_tests() {
    if !installed("go") {
        return;
    }
    let src = "package conta\n\nimport \"testing\"\n\nfunc TestPassa(t *testing.T) {}\n\nfunc TestFalha(t *testing.T) {\n\tt.Run(\"dentro\", func(t *testing.T) {\n\t\tt.Errorf(\"conta errada\")\n\t})\n}\n\nfunc TestPula(t *testing.T) { t.Skip(\"depois\") }\n";
    let d = folder("go", &[("go.mod", "module exemplo.org/loja\n\ngo 1.20\n"), ("conta/conta_test.go", src)]);
    let mut b = board(&d);
    let every = all(&b);
    assert_eq!(go(&mut b, &every), [Ok(())]);
    check(&b, &[("TestPassa", State::Passed, None, ""), ("TestFalha", State::Failed, Some(8), "conta errada"), ("TestPula", State::Skipped, None, "")]);
    go(&mut b, &[1]);
    assert_eq!(b.items[1].result.state, State::Failed);
    let _ = std::fs::remove_dir_all(&d);
}

/// `RUSTIDE_JS`: a folder whose `node_modules` has vitest and jest.
/// `RUSTIDE_PYTEST`: a virtual environment with pytest.
#[test]
#[ignore]
fn vitest_and_jest() {
    let base = PathBuf::from(std::env::var("RUSTIDE_JS").unwrap());
    for (kind, dep, import) in [(Kind::Vitest, "vitest", "import { describe, it } from 'vitest';"), (Kind::Jest, "jest", "")] {
        let d = base.join(format!("p-{dep}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("package.json"), format!("{{\"devDependencies\": {{\"{dep}\": \"*\"}}}}")).unwrap();
        std::fs::write(d.join("a.test.js"), js(import)).unwrap();
        check_js(&d, kind);
    }
}

#[test]
#[ignore]
fn pytest() {
    let venv = PathBuf::from(std::env::var("RUSTIDE_PYTEST").unwrap());
    let d = venv.join("projeto");
    std::fs::create_dir_all(d.join("tests")).unwrap();
    std::fs::write(d.join("pytest.ini"), "[pytest]\n").unwrap();
    std::fs::write(d.join("tests/test_a.py"), PY).unwrap();
    std::fs::write(
        d.join("test_b.py"),
        "import pytest\n@pytest.mark.parametrize(\"n\", [1, 2, 1])\ndef test_varios(n):\n    assert n == 1\nclass TestX:\n    def test_ok(self): pass\n",
    )
    .unwrap();
    let mut b = board(&d);
    let every = all(&b);
    assert_eq!(go(&mut b, &every), [Ok(())]);
    let want = [
        ("test_varios", State::Failed, Some(3), "assert 2 == 1"),
        ("test_ok", State::Passed, None, ""),
        ("test_passa", State::Passed, None, ""),
        ("test_falha", State::Failed, Some(6), "conta errada"),
        ("test_pula", State::Skipped, None, ""),
    ];
    check(&b, &want);
    go(&mut b, &[1]);
    assert_eq!((b.items[1].result.state, b.items[0].result.state), (State::Passed, State::Failed));
}
