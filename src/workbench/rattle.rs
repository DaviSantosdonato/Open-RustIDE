//! Rattle crates: building and proving them with Bazel, as Rattle's reference describes. A
//! crate is a Bazel package whose `BUILD.bazel` has a `rattle_binary` or `rattle_library` rule;
//! its module root holds `MODULE.bazel`. Rattle builds only on Linux, so on Windows the
//! command goes through WSL.

use std::path::{Path, PathBuf};

/// The crate rule for a source file: (module root, Bazel package, rule name, is a binary).
pub fn crate_of(file: &Path) -> Option<(PathBuf, String, String, bool)> {
    let mut dir = file.parent()?;
    let (pkg_dir, name, binary) = loop {
        if let Ok(t) = std::fs::read_to_string(dir.join("BUILD.bazel")) {
            if let Some((name, binary)) = rule(&t) {
                break (dir.to_path_buf(), name, binary);
            }
        }
        dir = dir.parent()?;
    };
    let mut root = pkg_dir.as_path();
    while !root.join("MODULE.bazel").exists() {
        root = root.parent()?;
    }
    let pkg = pkg_dir.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    Some((root.to_path_buf(), pkg, name, binary))
}

/// The first `rattle_binary` / `rattle_library` rule in a BUILD file, and whether it is a binary.
fn rule(build: &str) -> Option<(String, bool)> {
    for kind in ["rattle_binary", "rattle_library"] {
        if let Some(at) = build.find(&format!("{kind}(")) {
            let rest = &build[at..];
            let name = rest.split("name").nth(1)?.split('"').nth(1)?;
            return Some((name.to_string(), kind == "rattle_binary"));
        }
    }
    None
}

/// The terminal line that builds and proves the crate of `file` (and runs it, for a binary).
pub fn command(file: &Path, windows: bool) -> Option<String> {
    let (root, pkg, name, binary) = crate_of(file)?;
    let verb = if binary { "run" } else { "build" };
    let bazel = format!("bazel {verb} //{pkg}:{name}");
    let root = root.to_string_lossy();
    Some(if windows { format!("cd \"{root}\"; wsl {bazel}") } else { format!("cd \"{root}\" && {bazel}") })
}

/// One finding of the Rattle compiler, as it prints them (the same shape as rustc):
/// `error: message` then `  --> file.rt:line:col`. Line and column are 1-based.
#[derive(Debug, PartialEq)]
pub struct Finding {
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub error: bool,
    pub message: String,
}

/// Reads the findings out of a build's output; notes and source excerpts are skipped.
pub fn parse_findings(output: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut head: Option<(bool, String)> = None;
    for line in output.lines() {
        let t = line.trim_end();
        let kind = if t.starts_with("error") {
            Some(true)
        } else if t.starts_with("warning") {
            Some(false)
        } else {
            None
        };
        if let Some(error) = kind {
            // `error: msg` or `error[E0308]: msg`; a summary like "error: aborting" has no location
            // and is dropped when no `-->` follows.
            head = t.split_once(": ").map(|(_, m)| (error, m.to_string()));
            continue;
        }
        let Some(loc) = t.trim_start().strip_prefix("--> ") else { continue };
        let Some((error, message)) = head.take() else { continue };
        let mut parts = loc.rsplitn(3, ':');
        let (Some(c), Some(l), Some(path)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let (Ok(col), Ok(line)) = (c.trim().parse(), l.trim().parse()) else { continue };
        out.push(Finding { path: path.to_string(), line, col, error, message });
    }
    out
}

/// The file a finding names: WSL paths (`/mnt/c/...`) back to Windows ones, relative paths
/// against the module root, then the crate's package folder.
pub fn resolve(path: &str, root: &Path, pkg: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("/mnt/") {
        let mut it = rest.splitn(2, '/');
        if let (Some(drive), Some(tail)) = (it.next(), it.next()) {
            if drive.len() == 1 {
                return PathBuf::from(format!("{}:/{tail}", drive.to_uppercase()));
            }
        }
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    let at_root = root.join(p);
    if at_root.exists() {
        return at_root;
    }
    let in_pkg = root.join(pkg).join(p);
    if in_pkg.exists() {
        return in_pkg;
    }
    let in_src = root.join(pkg).join("src").join(p);
    if in_src.exists() {
        in_src
    } else {
        at_root
    }
}

/// A background `bazel build` of the crate, whose findings go to Problems.
#[derive(Default)]
pub struct Checker {
    rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    root: PathBuf,
    pkg: String,
    /// Files that got findings last time, to clear them on the next run.
    marked: Vec<PathBuf>,
}

impl super::Workbench {
    /// "Rattle: verificar o crate": builds and proves the crate of the active file and shows
    /// what the compiler found in Problems and in the editor.
    pub fn rattle_check(&mut self) {
        let Some(file) = self.active_doc().and_then(|d| d.path.clone()) else { return };
        let Some((root, pkg, name, _)) = crate_of(&file) else {
            self.status(crate::i18n::t("Este arquivo não está num crate Rattle (falta BUILD.bazel com rattle_binary ou rattle_library)"));
            return;
        };
        if self.rattle.rx.is_some() {
            return;
        }
        let dirty: Vec<u64> = self.docs.iter().filter(|(_, d)| d.is_dirty() && d.path.is_some()).map(|(i, _)| *i).collect();
        for id in dirty {
            self.save_doc(id, false);
        }
        self.status(&format!("Rattle: verificando //{pkg}:{name}…"));
        let (tx, rx) = std::sync::mpsc::channel();
        self.rattle = Checker { rx: Some(rx), root: root.clone(), pkg: pkg.clone(), marked: std::mem::take(&mut self.rattle.marked) };
        std::thread::spawn(move || {
            let target = format!("//{pkg}:{name}");
            let mut cmd = if cfg!(windows) {
                let mut c = std::process::Command::new("wsl");
                c.args(["bazel", "build", &target]);
                c
            } else {
                let mut c = std::process::Command::new("bazel");
                c.args(["build", &target]);
                c
            };
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let r = cmd.current_dir(&root).output().map_err(|e| format!("Não deu para rodar o Bazel: {e}")).map(|o| {
                let mut s = String::from_utf8_lossy(&o.stderr).into_owned();
                s.push_str(&String::from_utf8_lossy(&o.stdout));
                s
            });
            let _ = tx.send(r);
        });
    }

    pub fn rattle_tick(&mut self) {
        let Some(r) = self.rattle.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.rattle.rx = None;
        let output = match r {
            Ok(o) => o,
            Err(e) => {
                self.notify(super::Severity::Error, &e);
                return;
            }
        };
        self.log("Rattle", &output);
        for p in std::mem::take(&mut self.rattle.marked) {
            self.set_diagnostics(&p, "rattle", Vec::new());
        }
        let findings = parse_findings(&output);
        let mut by_file: std::collections::BTreeMap<PathBuf, Vec<rustide_lsp::Diagnostic>> = Default::default();
        for f in &findings {
            let (l, c) = (f.line.saturating_sub(1), f.col.saturating_sub(1));
            by_file.entry(resolve(&f.path, &self.rattle.root, &self.rattle.pkg)).or_default().push(rustide_lsp::Diagnostic {
                range: rustide_lsp::Range { start: (l, c), end: (l, c + 1) },
                severity: if f.error { rustide_lsp::Severity::Error } else { rustide_lsp::Severity::Warning },
                message: f.message.clone(),
                source: "rattle".into(),
                code: String::new(),
                raw: serde_json::Value::Null,
            });
        }
        let errors = findings.iter().filter(|f| f.error).count();
        for (p, list) in by_file {
            self.set_diagnostics(&p, "rattle", list);
            self.rattle.marked.push(p);
        }
        if findings.is_empty() && output.contains("ERROR") {
            self.notify(super::Severity::Warning, crate::i18n::t("O Bazel falhou sem erros do Rattle. Veja a saída em Saída › Rattle."));
        } else if errors == 0 {
            self.status(crate::i18n::t("Rattle: crate verificado, nenhum erro"));
        } else {
            self.status(&crate::tf!("Rattle: {errors} erro(s), veja em Problemas", "Rattle: {errors} error(s), see Problems"));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_crate_rule_and_module_root() {
        let dir = std::env::temp_dir().join(format!("rustide-rattle-{}", std::process::id()));
        let src = dir.join("apps").join("hello").join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(dir.join("MODULE.bazel"), "module(name = \"x\")\n").unwrap();
        std::fs::write(
            dir.join("apps/hello/BUILD.bazel"),
            "load(\"@rattle//bazel:rules.bzl\", \"rattle_binary\")\n\nrattle_binary(\n    name = \"hello\",\n)\n",
        )
        .unwrap();
        std::fs::write(src.join("main.rt"), "fn main() {}\n").unwrap();
        let c = command(&src.join("main.rt"), false).unwrap();
        assert!(c.ends_with("&& bazel run //apps/hello:hello"), "{c}");
        assert!(command(&src.join("main.rt"), true).unwrap().contains("; wsl bazel run //apps/hello:hello"));
        std::fs::write(dir.join("apps/hello/BUILD.bazel"), "rattle_library(name = \"lib\", deps = [])\n").unwrap();
        assert!(command(&src.join("main.rt"), false).unwrap().ends_with("bazel build //apps/hello:lib"));
        std::fs::remove_file(dir.join("apps/hello/BUILD.bazel")).unwrap();
        assert_eq!(command(&src.join("main.rt"), false), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_findings_as_the_compiler_prints_them() {
        // From rattle/compiler/borrowck/tests/moves.stderr in the Rattle repository.
        let out = "error: this variable may not have been assigned\n  --> moves.rt:12:68\n   |\n12 | fn f() {}\n   |    ^\n\nwarning: unused\n  --> src/main.rt:3:5\nnote: the move is at moves.rt:17:42\nerror: aborting due to 1 previous error\n";
        let f = parse_findings(out);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0], Finding { path: "moves.rt".into(), line: 12, col: 68, error: true, message: "this variable may not have been assigned".into() });
        assert_eq!((f[1].path.as_str(), f[1].line, f[1].error), ("src/main.rt", 3, false));
    }

    #[test]
    fn resolves_wsl_and_relative_paths() {
        assert_eq!(resolve("/mnt/c/x/a.rt", Path::new("C:/r"), "p"), PathBuf::from("C:/x/a.rt"));
        assert_eq!(resolve("a.rt", Path::new("/nao/existe"), "p"), PathBuf::from("/nao/existe/a.rt"));
    }
}
