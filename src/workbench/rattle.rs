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
}
