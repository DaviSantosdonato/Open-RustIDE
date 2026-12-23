//! Rattle crates: finding, building and proving them with Bazel, as Rattle's reference describes.
//! A crate is a Bazel package whose `BUILD.bazel` has a `rattle_binary` or `rattle_library` rule;
//! its module root holds `MODULE.bazel`. Rattle builds only on x86-64 Linux, so on Windows the
//! commands go through WSL. [`mcp`] serves all of this to AI assistants.
#![forbid(unsafe_code)]

pub mod contracts;
pub mod docs;
pub mod mcp;
pub mod run;

use std::path::{Path, PathBuf};

/// A crate, as its `BUILD.bazel` declares it.
#[derive(Clone, Debug, PartialEq)]
pub struct Crate {
    /// The folder with `MODULE.bazel`.
    pub root: PathBuf,
    /// The Bazel package: the crate's folder below `root`, with `/`.
    pub pkg: String,
    pub name: String,
    pub binary: bool,
    /// The rule's text in `BUILD.bazel`, without comments.
    pub rule: String,
}

impl Crate {
    pub fn dir(&self) -> PathBuf {
        if self.pkg.is_empty() {
            self.root.clone()
        } else {
            self.root.join(&self.pkg)
        }
    }

    pub fn target(&self) -> String {
        format!("//{}:{}", self.pkg, self.name)
    }

    /// The target, if it is safe to put in a command line. `wsl` hands its arguments to a shell, and
    /// the names come from the project's folders and files, which someone else may have written.
    pub fn safe_target(&self) -> Result<String, String> {
        let t = self.target();
        if is_plain(&t[2..]) {
            Ok(t)
        } else {
            Err(format!("Nome de pacote ou de crate com caracteres não aceitos: {t}"))
        }
    }

    /// What in the rule makes a passing build say less than "everything is proved".
    pub fn exceptions(&self) -> Vec<Exception> {
        let attr = |name: &str| {
            let re = regex::Regex::new(&format!(r"(?s)\b{name}\s*=\s*(\[.*?\]|[^,\)]+)")).unwrap();
            re.captures(&self.rule).map(|c| c[1].split_whitespace().collect::<Vec<_>>().join(" "))
        };
        let mut out = Vec::new();
        if let Some(v) = attr("proved").filter(|v| v != "True") {
            // Anything but a plain `True` may be `False` once Bazel evaluates it.
            out.push(Exception { attribute: "proved", value: v, skips_all: true });
        }
        for name in ["unproved", "unproved_tests", "axioms"] {
            if let Some(v) = attr(name).filter(|v| v.replace(' ', "") != "[]") {
                out.push(Exception { attribute: name, value: v, skips_all: false });
            }
        }
        out
    }
}

/// An attribute that weakens what a verdict claims.
#[derive(Clone, Debug, PartialEq)]
pub struct Exception {
    pub attribute: &'static str,
    pub value: String,
    /// No proof is checked at all.
    pub skips_all: bool,
}

/// Whether every character is a plain part of a Bazel label, with no meaning to a shell.
pub fn is_plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_-./+@=:".contains(c))
}

/// The crate of a source file or of a folder inside a crate.
pub fn crate_at(path: &Path) -> Option<Crate> {
    let mut dir = if path.is_dir() { path } else { path.parent()? };
    let (pkg_dir, name, binary, rule) = loop {
        let build = ["BUILD.bazel", "BUILD"].iter().find_map(|f| std::fs::read_to_string(dir.join(f)).ok());
        if let Some((name, binary, rule)) = build.and_then(|t| find_rule(&t)) {
            break (dir, name, binary, rule);
        }
        dir = dir.parent()?;
    };
    let mut root = pkg_dir;
    while !root.join("MODULE.bazel").exists() {
        root = root.parent()?;
    }
    let pkg = pkg_dir.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    Some(Crate { root: root.to_path_buf(), pkg, name, binary, rule })
}

/// The crates below a folder: the ones an assistant can work on.
pub fn crates_below(dir: &Path) -> Vec<Crate> {
    let skip = |n: &str| n.starts_with("bazel-") || matches!(n, ".git" | "target" | "node_modules");
    walkdir::WalkDir::new(dir)
        .max_depth(8)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !(e.file_type().is_dir() && skip(&e.file_name().to_string_lossy())))
        .flatten()
        .filter(|e| e.file_type().is_file() && matches!(e.file_name().to_str(), Some("BUILD.bazel" | "BUILD")))
        .filter(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| find_rule(&t).is_some()))
        .filter_map(|e| crate_at(e.path().parent()?))
        .take(200)
        .collect()
}

/// A BUILD file's text without `#` comments; strings are left alone.
fn without_comments(build: &str) -> String {
    let mut out = String::with_capacity(build.len());
    let (mut quote, mut comment, mut escaped) = (None, false, false);
    for c in build.chars() {
        if c == '\n' {
            comment = false;
        } else if comment {
            continue;
        } else if let Some(q) = quote {
            if !escaped && c == q {
                quote = None;
            }
        } else if c == '#' {
            comment = true;
            continue;
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        }
        escaped = c == '\\' && !escaped;
        out.push(c);
    }
    out
}

/// The first `rattle_binary` / `rattle_library` rule: its name, whether it is a binary, its text.
fn find_rule(build: &str) -> Option<(String, bool, String)> {
    let build = without_comments(build);
    for kind in ["rattle_binary", "rattle_library"] {
        let Some(at) = build.find(&format!("{kind}(")) else { continue };
        let rest = &build[at..];
        let (mut depth, mut quoted, mut end) = (0, false, rest.len());
        for (i, c) in rest.char_indices() {
            match c {
                '"' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => {
                    depth -= 1;
                    if depth == 0 {
                        end = i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let rule = &rest[..end];
        let name = regex::Regex::new(r#"\bname\s*=\s*"([^"]+)""#).unwrap().captures(rule)?[1].to_string();
        return Some((name, kind == "rattle_binary", rule.to_string()));
    }
    None
}

/// The Linux of a module on Windows: where it is, or the main one of WSL.
pub(crate) fn distro(root: &Path) -> Option<String> {
    rustide_rpc::wsl::place(root).map(|p| p.host.name().to_string()).or_else(rustide_rpc::wsl::main)
}

/// The terminal line that builds and proves the crate of `file` (and runs it, for a binary).
pub fn command(file: &Path, windows: bool) -> Option<String> {
    let c = crate_at(file)?;
    let verb = if c.binary { "run" } else { "build" };
    let bazel = format!("bazel {verb} {}", c.safe_target().ok()?);
    let root = c.root.to_string_lossy();
    // As a login, which is what puts the person's own programs on the PATH.
    let distro = if windows { distro(&c.root) } else { None };
    let distro = distro.filter(|d| is_plain(d)).map(|d| format!("-d {d} ")).unwrap_or_default();
    Some(if windows { format!("cd \"{root}\"; wsl {distro}sh -lc \"{bazel}\"") } else { format!("cd \"{root}\" && {bazel}") })
}

/// One finding of the Rattle compiler, as it prints them (the same shape as rustc):
/// `error: message`, then `  --> file.rt:line:col`. Line and column are 1-based.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finding {
    /// Empty when the compiler gave no place.
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub error: bool,
    pub message: String,
    /// The indented lines under the excerpt: open goals, what is known, and text to paste.
    pub details: String,
}

impl Finding {
    /// The open goals in the details: (name, statement). The prover prints each as
    /// `goal NAME, line N : STATEMENT`.
    pub fn goals(&self) -> Vec<(String, String)> {
        self.details
            .lines()
            .filter_map(|l| l.strip_prefix("goal ")?.split_once(" : "))
            .map(|(name, claim)| (name.split(',').next().unwrap_or(name).trim().to_string(), claim.trim().to_string()))
            .collect()
    }
}

/// Reads the findings that have a place out of a build's output.
pub fn parse_findings(output: &str) -> Vec<Finding> {
    parse_all(output).into_iter().filter(|f| !f.path.is_empty()).collect()
}

/// Reads all the findings out of a build's output, also the ones with no place, such as an error of
/// the whole crate. Summaries ("aborting due to…") are left out.
pub fn parse_all(output: &str) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    let mut open = false; // Whether the last finding still takes lines.
    for line in output.lines() {
        let t = line.trim_end();
        let kind = if t.starts_with("error: ") || t.starts_with("error[") {
            Some(true)
        } else if t.starts_with("warning: ") || t.starts_with("warning[") {
            Some(false)
        } else {
            None
        };
        if let Some(error) = kind {
            let message = t.split_once(": ").map(|(_, m)| m.to_string()).unwrap_or_default();
            open = !message.is_empty() && !message.starts_with("aborting") && !message.starts_with("found ");
            if open {
                out.push(Finding { error, message, ..Default::default() });
            }
            continue;
        }
        // Bazel's own lines end a finding.
        if t.starts_with("ERROR:") || t.starts_with("INFO:") || t.starts_with("Target ") || t.starts_with("WARNING:") || t.starts_with("note: ") {
            open = false;
        }
        let Some(f) = out.last_mut().filter(|_| open) else { continue };
        if let (true, Some(loc)) = (f.path.is_empty(), t.trim_start().strip_prefix("--> ")) {
            let mut parts = loc.rsplitn(3, ':');
            if let (Some(c), Some(l), Some(path)) = (parts.next(), parts.next(), parts.next()) {
                if let (Ok(col), Ok(line)) = (c.trim().parse(), l.trim().parse()) {
                    (f.path, f.line, f.col) = (path.to_string(), line, col);
                }
            }
        } else if let Some(d) = t.strip_prefix("    ") {
            // The excerpt's own lines are `   |` and `12 | code`.
            let excerpt = d.trim_start().split_once('|').is_some_and(|(n, _)| n.trim().chars().all(|c| c.is_ascii_digit()) && f.details.is_empty());
            if !excerpt {
                f.details.push_str(d);
                f.details.push('\n');
            }
        }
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
    let candidates = [root.join(p), root.join(pkg).join(p), root.join(pkg).join("src").join(p)];
    candidates.iter().find(|c| c.exists()).unwrap_or(&candidates[0]).clone()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A module with the crate `apps/hello`, in its own temporary folder.
    pub fn sample(tag: &str, build: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustide-rattle-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("apps/hello/src")).unwrap();
        std::fs::write(dir.join("MODULE.bazel"), "module(name = \"x\")\n").unwrap();
        std::fs::write(dir.join("apps/hello/BUILD.bazel"), build).unwrap();
        std::fs::write(dir.join("apps/hello/src/main.rt"), "fn main() {}\n").unwrap();
        dir
    }

    #[test]
    fn finds_the_crate_rule_and_module_root() {
        let dir = sample("rule", "load(\"@rattle//bazel:rules.bzl\", \"rattle_binary\")\n\nrattle_binary(\n    name = \"hello\",\n)\n");
        let main = dir.join("apps/hello/src/main.rt");
        let c = command(&main, false).unwrap();
        assert!(c.ends_with("&& bazel run //apps/hello:hello"), "{c}");
        let w = command(&main, true).unwrap();
        assert!(w.contains("; wsl ") && w.ends_with("sh -lc \"bazel run //apps/hello:hello\"") && !w.contains("docker-desktop"), "{w}");
        assert_eq!(crate_at(&dir.join("apps/hello")).unwrap().pkg, "apps/hello");
        assert_eq!(crates_below(&dir).len(), 1);
        std::fs::write(dir.join("apps/hello/BUILD.bazel"), "rattle_library(name = \"lib\", deps = [])\n").unwrap();
        assert!(command(&main, false).unwrap().ends_with("bazel build //apps/hello:lib"));
        // A name that a shell would run is refused.
        std::fs::write(dir.join("apps/hello/BUILD.bazel"), "rattle_library(name = \"a$(calc)\")\n").unwrap();
        assert_eq!(command(&main, false), None);
        std::fs::remove_file(dir.join("apps/hello/BUILD.bazel")).unwrap();
        assert_eq!(command(&main, false), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exceptions_come_from_the_rule_and_not_from_comments() {
        let of = |build: &str| {
            let (name, binary, rule) = find_rule(build).unwrap();
            Crate { root: PathBuf::new(), pkg: String::new(), name, binary, rule }.exceptions()
        };
        assert_eq!(of("rattle_library(\n  # proved = False\n  name = \"a\", proved = True, axioms = [])\nother(proved = False)"), vec![]);
        let e = of("rattle_library(name = \"a\", proved = False, axioms = [\"Prim.Axiom.lem\",\n \"b\"])");
        assert!(e[0].skips_all);
        assert_eq!((e[1].attribute, e[1].value.as_str()), ("axioms", "[\"Prim.Axiom.lem\", \"b\"]"));
    }

    #[test]
    fn reads_findings_as_the_compiler_prints_them() {
        // From rattle/compiler/borrowck/tests/moves.stderr in the Rattle repository.
        let out = "error: this variable may not have been assigned\n  --> moves.rt:12:68\n   |\n12 | fn f() {}\n   |    ^\n\nwarning: unused\n  --> src/main.rt:3:5\nnote: the move is at moves.rt:17:42\nerror: aborting due to 1 previous error\n";
        let f = parse_findings(out);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].path.as_str(), f[0].line, f[0].col, f[0].error), ("moves.rt", 12, 68, true));
        assert_eq!((f[0].message.as_str(), f[0].details.as_str()), ("this variable may not have been assigned", ""));
        assert_eq!((f[1].path.as_str(), f[1].line, f[1].error), ("src/main.rt", 3, false));
    }

    #[test]
    fn keeps_the_open_goals_and_what_to_paste() {
        // The shape that compiler/cli/rattle/src/sources.rt and proof-terms/src/terms/text.rt print.
        let out = "INFO: Analyzed target\nerror: `max` has goals that its tactic doesn't prove\n  --> src/lib.rt:3:8\n   |\n 3 | pub fn max(x: u8) -> u8\n   |        ^^^\n      known.requires : x < 3\n    goal returns, line 5 : ⟦result ≡ specs.larger x y⟧\n    answer each goal in proofs/, like this:\n      pub max-returns {𝓁} : max-returns-goal {𝓁}\n\nerror: the program uses `f`, which no crate defines\n\nERROR: Build did NOT complete successfully\n";
        let f = parse_all(out);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].goals(), vec![("returns".to_string(), "⟦result ≡ specs.larger x y⟧".to_string())]);
        assert!(f[0].details.starts_with("  known.requires : x < 3\n"), "{}", f[0].details);
        assert!(f[0].details.ends_with("pub max-returns {𝓁} : max-returns-goal {𝓁}\n"));
        assert_eq!((f[1].path.as_str(), f[1].line), ("", 0));
        assert_eq!(parse_findings(out).len(), 1);
    }

    #[test]
    fn resolves_wsl_and_relative_paths() {
        assert_eq!(resolve("/mnt/c/x/a.rt", Path::new("C:/r"), "p"), PathBuf::from("C:/x/a.rt"));
        assert_eq!(resolve("a.rt", Path::new("/nao/existe"), "p"), PathBuf::from("/nao/existe/a.rt"));
    }
}
