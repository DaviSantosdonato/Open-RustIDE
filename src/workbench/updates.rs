//! Updates from inside the editor. Every push to `main` becomes a release
//! (`.gitlab-ci.yml` on GitLab, `.github/workflows/release.yml` on GitHub); the editor asks both
//! places for a newer one when it opens and every minute (setting `update.check`).
//!
//! With `update.auto` on, the new executable is downloaded in the background, checked against its
//! SHA-256 and put in the place of the running one, so the next time the editor opens it is the
//! new version. Off, or where the file can't be replaced, it offers to install: that runs the new
//! executable with `--install`, which waits for this one to close, replaces it and opens again.

use super::{Action, Dialog, Severity, Workbench};
use rustide_update::Release;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub enum Msg {
    Checked {
        result: Result<Option<Release>, String>,
        manual: bool,
        /// The version whose files were looked at, if one was.
        looked: Option<String>,
    },
    Downloaded(Result<PathBuf, String>),
    /// The new version is already in this executable's place.
    Swapped {
        release: Release,
        result: Result<(), Trouble>,
    },
}

/// Why the new version isn't in place.
pub enum Trouble {
    /// The download failed; the next check tries again.
    Later(String),
    /// This executable can't be replaced by itself, so the person is asked.
    Ask(String),
}

#[derive(Default)]
pub struct Updater {
    pub available: Option<Release>,
    /// When the places were last asked.
    asked: Option<Instant>,
    /// The version already in place, waiting for a restart.
    pub ready: Option<String>,
    busy: bool,
    /// The newest version already looked at closely, and when.
    looked: Option<(String, Instant)>,
    /// The last failure written to the log, so being offline doesn't fill it.
    failure: String,
    /// To redraw when an answer arrives.
    ctx: Option<eframe::egui::Context>,
    rx: Option<Receiver<Msg>>,
}

const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// How often they are asked while the editor stays open.
const EVERY: Duration = Duration::from_secs(60);
/// How long a version that could not be used (no file for this system yet, a download that failed)
/// waits before it is tried again.
const AGAIN: Duration = Duration::from_secs(10 * 60);
/// Marks the notification whose button restarts into the new version.
pub const RESTART: &str = "_update.restart";

/// Downloads the release and puts it in the place of the running executable.
fn fetch_and_swap(r: &Release) -> Result<(), Trouble> {
    let exe = crate::install::exe_path().ok_or_else(|| Trouble::Ask("Não deu para achar o executável".into()))?;
    let dest = rustide_config::paths::user_data_dir().join("updates").join(format!("open-rustide-{}-{}", r.version, std::process::id()));
    rustide_update::download(r, &dest).map_err(Trouble::Later)?;
    let done = rustide_update::swap_in(&dest, &exe);
    let _ = std::fs::remove_file(&dest);
    done.map_err(Trouble::Ask)?;
    crate::install::note_version(&r.version);
    Ok(())
}

impl Workbench {
    pub fn update_tick(&mut self, ctx: &eframe::egui::Context) {
        if self.updater.asked.is_none_or(|t| t.elapsed() >= EVERY) {
            if self.updater.asked.is_none() {
                if let Some(exe) = crate::install::exe_path().filter(|_| crate::install::updates_itself()) {
                    rustide_update::remove_leftovers(&exe);
                }
            }
            self.updater.asked = Some(Instant::now());
            self.updater.ctx = Some(ctx.clone());
            if self.screenshot.is_none() && self.settings.bool("update.check", true) && crate::install::updates_itself() {
                self.check_updates(false);
                // An idle editor doesn't redraw: this wakes it for the next check.
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(EVERY + Duration::from_secs(1));
                    ctx.request_repaint();
                });
            }
        }
        let msgs: Vec<Msg> = self.updater.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for m in msgs {
            self.updater.busy = false;
            self.on_update(m);
        }
    }

    /// Asks GitLab and GitHub for a newer version; `manual` reports "up to date" and errors too.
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
        let have = self.updater.ready.clone().unwrap_or_else(|| CURRENT.into());
        let ctx = self.updater.ctx.clone();
        let skip = self.updater.looked.as_ref().filter(|(_, t)| !manual && t.elapsed() < AGAIN).map(|(v, _)| v.clone());
        std::thread::spawn(move || {
            let places = rustide_update::sources();
            let (looked, result) = match rustide_update::newest(&places) {
                Ok((v, _)) if !rustide_update::is_newer(&v, &have) || skip.as_ref() == Some(&v) => (None, Ok(None)),
                Ok((v, place)) => {
                    let found = rustide_update::release(place, &v);
                    (Some(v), found)
                }
                Err(e) => (None, Err(e)),
            };
            let _ = tx.send(Msg::Checked { result, manual, looked });
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn on_update(&mut self, m: Msg) {
        if let Msg::Checked { looked: Some(v), .. } = &m {
            self.updater.looked = Some((v.clone(), Instant::now()));
        }
        match m {
            Msg::Checked { result: Ok(Some(r)), manual, .. } => {
                // Offered already: asking once is enough.
                if !manual && self.updater.available.as_ref() == Some(&r) {
                    return;
                }
                self.log("Open RustIDE", &format!("Versão nova: {} ({})", r.version, r.page));
                if self.settings.bool("update.auto", true) && crate::install::updates_itself() {
                    self.swap_update(r);
                    return;
                }
                self.offer_update(r);
            }
            Msg::Swapped { release, result: Ok(()) } => {
                let text = crate::tf!(
                    "O Open RustIDE {} já está instalado. Ele vale na próxima vez que você abrir o editor.",
                    "Open RustIDE {} is installed. It takes effect the next time you open the editor.",
                    release.version
                );
                self.updater.ready = Some(release.version);
                self.notify(Severity::Info, &text);
                if let Some(n) = self.notifications.last_mut() {
                    n.buttons = vec![crate::i18n::t("Reiniciar agora").to_string()];
                    n.reply = Some(serde_json::json!(RESTART));
                }
            }
            Msg::Swapped { result: Err(Trouble::Later(e)), .. } => self.log("Open RustIDE", &e),
            Msg::Swapped { release, result: Err(Trouble::Ask(e)) } => {
                self.log("Open RustIDE", &e);
                if self.updater.available.as_ref() != Some(&release) {
                    self.offer_update(release);
                }
            }
            Msg::Checked { result: Ok(None), manual, .. } => {
                self.updater.failure.clear();
                if manual {
                    self.notify(Severity::Info, &crate::tf!("Você já está na versão mais recente ({CURRENT}).", "You're on the latest version ({CURRENT})."));
                }
            }
            Msg::Checked { result: Err(e), manual, .. } => {
                if self.updater.failure != e {
                    self.log("Open RustIDE", &e);
                    self.updater.failure = e.clone();
                }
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

    /// Asks before installing.
    fn offer_update(&mut self, r: Release) {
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
            self.notify(Severity::Info, &crate::tf!("{title}. Use \"Open RustIDE: instalar atualização\".", "{title}. Use \"Open RustIDE: Install Update\"."));
        }
    }

    /// Downloads the version in the background and leaves it in this executable's place.
    fn swap_update(&mut self, r: Release) {
        let (tx, rx) = channel();
        self.updater.rx = Some(rx);
        self.updater.busy = true;
        let ctx = self.updater.ctx.clone();
        std::thread::spawn(move || {
            let result = fetch_and_swap(&r);
            let _ = tx.send(Msg::Swapped { release: r, result });
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Closes this version and opens the one already in its place.
    pub fn restart_updated(&mut self) {
        if self.docs.values().any(|d| d.is_dirty()) {
            self.notify(Severity::Warning, crate::i18n::t("Salve os arquivos alterados antes de atualizar."));
            return;
        }
        self.save_session();
        match crate::install::exe_path().map(|exe| std::process::Command::new(exe).spawn()) {
            Some(Ok(_)) => self.actions.push(Action::Run("workbench.action.quit".into(), None)),
            _ => self.notify(Severity::Error, crate::i18n::t("Não deu para reabrir; feche e abra o editor.")),
        }
    }

    /// Downloads and installs the version found by the last check.
    pub fn install_update(&mut self) {
        if self.updater.ready.is_some() {
            self.restart_updated();
            return;
        }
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
