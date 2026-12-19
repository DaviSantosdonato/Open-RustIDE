//! Updates from inside the editor: once a day (setting `update.check`) it asks GitHub for a
//! newer release; if there is one it offers to install it. Installing downloads the new
//! executable, checks its SHA-256, runs it with `--install` and closes this one; the new copy
//! waits for this one to close, replaces it and opens again.

use super::{Action, Dialog, Severity, Workbench};
use rustide_update::Release;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

pub enum Msg {
    Checked { result: Result<Option<Release>, String>, manual: bool },
    Downloaded(Result<PathBuf, String>),
}

#[derive(Default)]
pub struct Updater {
    pub available: Option<Release>,
    started: bool,
    busy: bool,
    rx: Option<Receiver<Msg>>,
}

const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn stamp_file() -> PathBuf {
    rustide_config::paths::user_data_dir().join("update-check")
}

/// A day since the last automatic check.
fn due() -> bool {
    std::fs::metadata(stamp_file()).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|age| age > Duration::from_secs(24 * 3600))
}

impl Workbench {
    pub fn update_tick(&mut self) {
        if !self.updater.started {
            self.updater.started = true;
            if self.screenshot.is_none() && self.settings.bool("update.check", true) && due() {
                self.check_updates(false);
            }
        }
        let msgs: Vec<Msg> = self.updater.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for m in msgs {
            self.updater.busy = false;
            self.on_update(m);
        }
    }

    /// Asks GitHub for a newer version; `manual` reports "up to date" and errors too.
    pub fn check_updates(&mut self, manual: bool) {
        if self.updater.busy {
            return;
        }
        if manual {
            self.status(crate::i18n::t("Procurando atualizações…"));
        }
        let (tx, rx) = channel();
        self.updater.rx = Some(rx);
        self.updater.busy = true;
        std::thread::spawn(move || {
            let result = rustide_update::check(rustide_update::RELEASES_URL, CURRENT);
            if result.is_ok() {
                if let Some(d) = stamp_file().parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(stamp_file(), CURRENT);
            }
            let _ = tx.send(Msg::Checked { result, manual });
        });
    }

    fn on_update(&mut self, m: Msg) {
        match m {
            Msg::Checked { result: Ok(Some(r)), .. } => {
                self.log("Open RustIDE", &format!("Versão nova: {} ({})", r.version, r.page));
                let title = crate::tf!("Open RustIDE {} disponível", "Open RustIDE {} is available", r.version);
                self.updater.available = Some(r);
                if self.dialog.is_none() {
                    self.dialog = Some(Dialog::Confirm {
                        title,
                        detail: crate::tf!(
                            "Você usa a {CURRENT}. Baixar e instalar agora? O editor fecha, atualiza e abre de novo.",
                            "You're on {CURRENT}. Download and install now? The editor closes, updates and opens again."
                        ),
                        action: "_update.install".into(),
                        target: PathBuf::new(),
                    });
                } else {
                    self.notify(
                        Severity::Info,
                        &crate::tf!("{title}. Use \"Open RustIDE: instalar atualização\".", "{title}. Use \"Open RustIDE: Install Update\"."),
                    );
                }
            }
            Msg::Checked { result: Ok(None), manual } => {
                if manual {
                    self.notify(Severity::Info, &crate::tf!("Você já está na versão mais recente ({CURRENT}).", "You're on the latest version ({CURRENT})."));
                }
            }
            Msg::Checked { result: Err(e), manual } => {
                self.log("Open RustIDE", &e);
                if manual {
                    self.notify(Severity::Warning, &e);
                }
            }
            Msg::Downloaded(Ok(exe)) => match std::process::Command::new(&exe).arg("--install").spawn() {
                Ok(_) => {
                    self.save_session();
                    self.actions.push(Action::Run("workbench.action.quit".into(), None));
                }
                Err(e) => self.notify(Severity::Error, &crate::tf!("Não deu para abrir o instalador: {e}", "Couldn't open the installer: {e}")),
            },
            Msg::Downloaded(Err(e)) => self.notify(Severity::Error, &e),
        }
    }

    /// Downloads and installs the version found by the last check.
    pub fn install_update(&mut self) {
        let Some(r) = self.updater.available.clone() else {
            self.check_updates(true);
            return;
        };
        if self.docs.values().any(|d| d.is_dirty()) {
            self.notify(Severity::Warning, crate::i18n::t("Salve os arquivos alterados antes de atualizar."));
            return;
        }
        if self.updater.busy {
            return;
        }
        self.status(&crate::tf!("Baixando o Open RustIDE {}…", "Downloading Open RustIDE {}…", r.version));
        let name = format!("open-rustide-{}{}", r.version, if cfg!(windows) { ".exe" } else { "" });
        let dest = rustide_config::paths::user_data_dir().join("updates").join(name);
        let (tx, rx) = channel();
        self.updater.rx = Some(rx);
        self.updater.busy = true;
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Downloaded(rustide_update::download(&r, &dest).map(|_| dest)));
        });
    }

    /// Copies the running executable into the install folder with shortcuts, opens the installed
    /// copy and closes this one.
    pub fn install_here(&mut self) {
        if crate::install::is_installed() {
            self.notify(
                Severity::Info,
                &crate::tf!("O Open RustIDE já está instalado em {}.", "Open RustIDE is already installed in {}.", crate::install::install_dir().display()),
            );
            return;
        }
        if self.docs.values().any(|d| d.is_dirty()) {
            self.notify(Severity::Warning, crate::i18n::t("Salve os arquivos alterados antes de instalar."));
            return;
        }
        match crate::install::install(crate::install::Options { shortcuts: true, launch: true }) {
            Ok(_) => {
                self.save_session();
                self.actions.push(Action::Run("workbench.action.quit".into(), None));
            }
            Err(e) => self.notify(Severity::Error, &e),
        }
    }
}
