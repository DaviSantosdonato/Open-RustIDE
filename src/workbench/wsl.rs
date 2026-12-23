//! Folders inside WSL: choosing one, the menu of all the places a folder can be in, the corner of the status bar that says where the window is,
//! and what changes for terminals and debuggers there. Paths and processes are in `rustide_rpc::wsl`.

use super::quick_input::PickItem;
use super::{Action, Severity, Workbench};
use rustide_rpc::remote::{self, Host, Place};
use rustide_rpc::{ssh, wsl};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

pub enum Found {
    Distros(Vec<String>),
    /// The home folder of a distribution, where the dialog starts.
    Home(String, Option<PathBuf>),
}

/// The shell, its arguments and its variables.
pub type Shell = (String, Vec<String>, Vec<(String, String)>);

impl Workbench {
    /// Where the open folder is, when it is inside WSL or in another computer.
    pub fn far_place(&self) -> Option<Place> {
        self.folder.as_deref().and_then(remote::place)
    }

    pub fn wsl_command(&mut self, cmd: &str, args: Option<&Value>) -> bool {
        match cmd {
            "workbench.action.remote.showMenu" => {
                let mut items = Vec::new();
                let mut add = |label: &'static str, cmd: &str| {
                    items.push(PickItem { label: crate::i18n::t(label).to_string(), detail: String::new(), action: Action::Run(cmd.into(), None) })
                };
                add("Abrir pasta de outro computador (SSH)...", "remote-ssh.openFolder");
                if cfg!(windows) {
                    add("Abrir pasta no WSL...", "remote-wsl.openFolder");
                }
                let shared = rustide_rpc::container::open().is_some();
                if !shared {
                    add("Reabrir a pasta em um contêiner", "remote-containers.reopenInContainer");
                }
                add("Abrir a pasta de um contêiner que está rodando...", "remote-containers.attachToRunningContainer");
                if shared {
                    add("Novo terminal", "workbench.action.terminal.new");
                    add("Reabrir a pasta neste computador", "remote-containers.reopenLocally");
                    add("Refazer o contêiner", "remote-containers.rebuildContainer");
                    add("Pôr uma ferramenta no contêiner...", "remote-containers.configureContainerFeatures");
                    add("Abrir o devcontainer.json", "remote-containers.openDevContainerFile");
                } else if let Some(at) = self.far_place() {
                    add("Novo terminal", "workbench.action.terminal.new");
                    add("Abrir pasta deste computador...", "workbench.action.files.openFolder");
                    if matches!(at.host, Host::Ssh(_)) {
                        add("Conectar de novo", "remote-ssh.reconnect");
                    }
                    add("Fechar a conexão", "workbench.action.closeFolder");
                }
                add("Abrir o arquivo de configuração do SSH", "remote-ssh.openConfig");
                self.open_picker(crate::i18n::t("Escolha onde abrir uma pasta"), items);
            }
            "remote-wsl.openFolder" => {
                if !cfg!(windows) {
                    self.notify(Severity::Info, crate::i18n::t("O WSL só existe no Windows."));
                    return true;
                }
                match args.and_then(|a| a.as_str()) {
                    Some(d) => {
                        let d = d.to_string();
                        self.status(&crate::tf!("Abrindo {d}...", "Opening {d}..."));
                        self.wsl_ask(move || {
                            let home = wsl::home(&d);
                            Found::Home(d, home)
                        });
                    }
                    None => self.wsl_ask(|| Found::Distros(wsl::distros())),
                }
            }
            _ => return false,
        }
        true
    }

    /// `wsl.exe` may have to start Linux first: that is waited for elsewhere.
    fn wsl_ask(&mut self, f: impl FnOnce() -> Found + Send + 'static) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        self.wsl_rx = Some(rx);
    }

    pub fn wsl_tick(&mut self) {
        let Some(found) = self.wsl_rx.as_ref().and_then(|r: &Receiver<Found>| r.try_recv().ok()) else { return };
        self.wsl_rx = None;
        match found {
            Found::Distros(d) if d.is_empty() => self.notify(
                Severity::Warning,
                crate::i18n::t("Não há Linux instalado no WSL. Para instalar o Ubuntu, rode \"wsl --install -d Ubuntu\" no terminal e reinicie se for pedido."),
            ),
            Found::Distros(d) if d.len() == 1 => {
                self.wsl_command("remote-wsl.openFolder", Some(&json!(d[0])));
            }
            Found::Distros(d) => {
                let item = |n: String| PickItem { detail: String::new(), action: Action::Run("remote-wsl.openFolder".into(), Some(json!(n))), label: n };
                self.open_picker(crate::i18n::t("Escolha o Linux"), d.into_iter().map(item).collect());
            }
            Found::Home(d, None) => self.notify(
                Severity::Error,
                &crate::tf!("O {d} não abriu. Veja se ele funciona no terminal.", "{d} didn't start. Check that it works in the terminal."),
            ),
            Found::Home(_, Some(home)) => {
                if let Some(f) = rfd::FileDialog::new().set_directory(&home).pick_folder() {
                    self.replace_folder(f);
                }
            }
        }
    }

    /// The shell a new terminal starts with, in this folder or the open one.
    pub fn default_terminal(&self, cwd: Option<&Path>) -> Shell {
        if let Some(at) = cwd.or(self.folder.as_deref()).and_then(remote::place) {
            return shell_in(&at);
        }
        let (shell, args) = rustide_terminal::default_shell(&self.settings.string("terminal.integrated.defaultProfile.windows"));
        (shell, args, Vec::new())
    }
}

/// The person's own shell there, as a login one.
fn shell_in(at: &Place) -> Shell {
    let distro = match &at.host {
        Host::Wsl(d) => d,
        h => {
            let l = ssh::shell(&h.link().unwrap_or_default(), &at.path);
            return (l.program.to_string_lossy().into_owned(), l.args, l.env);
        }
    };
    let args = ["-d", distro, "--cd", &at.path].map(String::from).into();
    // The variables of the terminal only cross to Linux when named here.
    let share = ["COLORTERM", "TERM_PROGRAM"].map(String::from).into_iter().chain(std::env::var("WSLENV").ok().filter(|v| !v.is_empty()));
    ("wsl.exe".into(), args, vec![("WSLENV".into(), share.collect::<Vec<_>>().join(":"))])
}

/// Whether a program is there for this folder: in its own system, or on this computer.
pub fn has_program(folder: &Path, program: &str) -> bool {
    match remote::place(folder) {
        Some(at) => remote::has(&at, program),
        None => rustide_rpc::which(program).is_some() || Path::new(program).exists(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_of_a_wsl_folder_open_in_linux() {
        let at = Place { host: Host::Wsl("Ubuntu".into()), path: "/home/ana/a b".into() };
        let (shell, args, env) = shell_in(&at);
        assert_eq!((shell.as_str(), args.join("|")), ("wsl.exe", "-d|Ubuntu|--cd|/home/ana/a b".to_string()));
        assert!(env[0].1.starts_with("COLORTERM:TERM_PROGRAM"));
    }
}
