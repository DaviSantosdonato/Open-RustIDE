//! Rattle in the workbench: checking the active file's crate and putting what the compiler finds in
//! Problems, and connecting AI assistants to the MCP server. The rest is in `crates/rattle`.

pub use rustide_rattle::command;
use rustide_rattle::{crate_at, parse_all, resolve, run};
use std::path::PathBuf;
use std::time::Duration;

/// A background `bazel build` of the crate, whose findings go to Problems.
#[derive(Default)]
pub struct Checker {
    rx: Option<std::sync::mpsc::Receiver<Result<(i32, String), String>>>,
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
        let Some(krate) = crate_at(&file) else {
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
        let args = match run::build(&krate) {
            Ok(a) => a,
            Err(e) => {
                self.notify(super::Severity::Error, &e);
                return;
            }
        };
        self.status(&format!("Rattle: verificando {}…", krate.target()));
        let (tx, rx) = std::sync::mpsc::channel();
        self.rattle = Checker { rx: Some(rx), root: krate.root.clone(), pkg: krate.pkg.clone(), marked: std::mem::take(&mut self.rattle.marked) };
        std::thread::spawn(move || {
            // The first build also proves Rattle's library.
            let out = run::bazel(&krate, &args, Duration::from_secs(6 * 3600), |_| true);
            let _ = tx.send(match out.end {
                run::End::Exit(code) => Ok((code, out.text)),
                run::End::NoTool(e) => Err(format!("Não deu para rodar o Bazel: {e}")),
                run::End::TimedOut | run::End::Canceled => Err("Não deu para rodar o Bazel: passou de 6 horas".into()),
            });
        });
    }

    pub fn rattle_tick(&mut self) {
        let Some(r) = self.rattle.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.rattle.rx = None;
        let (code, output) = match r {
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
        let findings = parse_all(&output);
        let mut by_file: std::collections::BTreeMap<PathBuf, Vec<rustide_lsp::Diagnostic>> = Default::default();
        for f in findings.iter().filter(|f| !f.path.is_empty()) {
            let (l, c) = (f.line.saturating_sub(1), f.col.saturating_sub(1));
            by_file.entry(resolve(&f.path, &self.rattle.root, &self.rattle.pkg)).or_default().push(rustide_lsp::Diagnostic {
                range: rustide_lsp::Range { start: (l, c), end: (l, c + 1) },
                severity: if f.error { rustide_lsp::Severity::Error } else { rustide_lsp::Severity::Warning },
                message: if f.details.is_empty() { f.message.clone() } else { format!("{}\n{}", f.message, f.details.trim_end()) },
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
        if errors == 0 && code != 0 {
            self.notify(super::Severity::Warning, crate::i18n::t("O Bazel falhou sem erros do Rattle. Veja a saída em Saída › Rattle."));
        } else if errors == 0 {
            self.status(crate::i18n::t("Rattle: crate verificado, nenhum erro"));
        } else {
            self.status(&crate::tf!("Rattle: {errors} erro(s), veja em Problemas", "Rattle: {errors} error(s), see Problems"));
        }
    }

    /// "Rattle: conectar uma IA": which assistant gets the MCP server.
    pub fn rattle_connect_picker(&mut self) {
        let t = crate::i18n::t;
        let item = |label: &str, detail: String, to: &str| super::quick_input::PickItem {
            label: label.into(),
            detail,
            action: super::Action::Run("rattle.connectAi".into(), Some(serde_json::json!(to))),
        };
        let exe = server_exe();
        let items = vec![
            item("Claude Code", client_command("claude", &exe), "claude"),
            item("Codex", client_command("codex", &exe), "codex"),
            item(t("Outro: copiar a configuração"), t("Para Cursor, VS Code, Windsurf e outros que leem \"mcpServers\"").into(), "copy"),
        ];
        self.open_picker(t("Conectar o Rattle a qual IA?"), items);
    }

    /// Runs the assistant's own command in the terminal, in sight, or copies the configuration.
    pub fn rattle_connect(&mut self, ctx: &eframe::egui::Context, to: &str) {
        let exe = server_exe();
        if to == "copy" {
            ctx.copy_text(client_config(&exe));
            self.status(crate::i18n::t("Configuração copiada. Cole no arquivo de servidores MCP da sua IA."));
        } else {
            self.run_in_terminal(&client_command(to, &exe), None);
        }
    }
}

fn server_exe() -> String {
    crate::install::exe_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "open-rustide".into())
}

/// The line that adds the server to Claude Code or Codex, for all of the person's projects.
/// PowerShell drops a bare `--` before a script, so it goes quoted. Double quotes on Windows, since
/// the terminal there may also be `cmd`.
fn client_command(client: &str, exe: &str) -> String {
    let scope = if client == "claude" { " --scope user" } else { "" };
    if cfg!(windows) {
        format!("{client} mcp add{scope} rattle \"--\" \"{exe}\" --mcp")
    } else {
        format!("{client} mcp add{scope} rattle -- '{}' --mcp", exe.replace('\'', "'\\''"))
    }
}

fn client_config(exe: &str) -> String {
    serde_json::to_string_pretty(&serde_json::json!({"mcpServers": {"rattle": {"command": exe, "args": ["--mcp"]}}})).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_lines_quote_the_path() {
        let q = if cfg!(windows) { '"' } else { '\'' };
        let c = client_command("claude", "/home/a b/open-rustide");
        assert!(c.starts_with("claude mcp add --scope user rattle ") && c.ends_with(&format!("{q}/home/a b/open-rustide{q} --mcp")), "{c}");
        assert!(client_command("codex", "x").starts_with("codex mcp add rattle "));
        let v: serde_json::Value = serde_json::from_str(&client_config(r"C:\a\b.exe")).unwrap();
        assert_eq!(v["mcpServers"]["rattle"]["command"], r"C:\a\b.exe");
    }
}
