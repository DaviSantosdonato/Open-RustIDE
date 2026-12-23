//! Settings of the person's computers kept equal (VS Code's Settings Sync, without an account):
//! the box where it is turned on, when it runs, and what changes here when something arrives. The
//! joining and the place are in `rustide_sync`.

use super::a11y::Named;
use super::{icons, style, Action, Severity, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Rect, RichText, Sense};
use rustide_config::paths;
use rustide_extensions::registry::{self, Listing};
use rustide_sync::{self as sync, Conflict, Done, Error, Ids, Ignored, Job, Parts, Place, Side, State};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Marks the notifications whose button opens the box.
pub const OPEN: &str = "_sync.open";
const NEW_REPOSITORY: &str = "https://github.com/new?name=open-rustide-config&visibility=private";
/// How often this computer looks for changes of its own.
const LOOK: Duration = Duration::from_secs(2);

struct Running {
    rx: Receiver<Result<Done, Error>>,
    stop: Arc<AtomicBool>,
    /// The person asked for it and waits for an answer.
    asked: bool,
}

#[derive(Default)]
pub struct Sync {
    loaded: bool,
    state: Option<State>,
    /// Not on yet: the first round decides.
    joining: bool,
    pub open: bool,
    parts: Parts,
    url: String,
    error: String,
    conflicts: Vec<Conflict>,
    job: Option<Running>,
    /// Arrived while a file of these is being edited.
    waiting: Option<(Done, bool)>,
    due: Option<Instant>,
    looked: Option<Instant>,
    print: u64,
    /// The repository was confirmed private in this session.
    checked: bool,
    /// The last failure told, to tell it once.
    told: String,
    /// Extensions already looked for in this session.
    sought: BTreeSet<String>,
    found: Option<Receiver<Vec<Listing>>>,
    places: Vec<(&'static str, PathBuf)>,
}

impl Drop for Sync {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn dir() -> PathBuf {
    paths::user_data_dir().join("sync")
}

fn user() -> PathBuf {
    paths::user_data_dir().join("User")
}

/// Whether a file is one of the person's settings. A folder can go by more than one name (a link,
/// a short name on Windows).
fn is_own(p: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.into());
    let user = user();
    p.starts_with(&user) || real(p).starts_with(real(&user))
}

/// Changes when a file of the profiles does.
fn fingerprint(ids: &Ids) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut look = |dir: &Path| {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        all.sort();
        for p in all {
            if let Ok(m) = p.metadata().map(|m| m.is_file().then(|| (m.len(), m.modified().ok()))) {
                (&p, m).hash(&mut h);
            }
        }
    };
    let user = user();
    look(&user);
    look(&user.join("snippets"));
    for p in paths::profiles() {
        let d = paths::profiles_dir().join(p);
        look(&d);
        look(&d.join("snippets"));
    }
    ids.keys().for_each(|i| i.hash(&mut h));
    h.finish()
}

fn why(e: &Error) -> String {
    use crate::i18n::t;
    match e {
        Error::NoGit => t("O Git não foi encontrado neste computador. Instale o Git ou use uma pasta.").into(),
        Error::Public => t("Este repositório é público: qualquer pessoa leria as suas configurações. Deixe ele privado ou escolha outro.").into(),
        Error::Refused(m) => crate::tf!(
            "O repositório não deixou entrar. Confira o endereço e se este computador já entra nele pelo Git. ({m})",
            "The repository didn't let this computer in. Check the address and that Git can already sign in to it here. ({m})"
        ),
        Error::NoFolder(p) => crate::tf!("A pasta {} não está disponível agora.", "The folder {} isn't available now.", p.display()),
        Error::Broken(f) => {
            crate::tf!("O arquivo {f} tem um erro. Corrija para a sincronização continuar.", "The file {f} has a mistake. Fix it for the sync to go on.")
        }
        Error::Newer => t("Outro computador usa uma versão mais nova do Open RustIDE. Atualize este para continuar.").into(),
        Error::Conflicts(_) => t("As mesmas opções mudaram neste computador e em outro.").into(),
        Error::Stopped => String::new(),
        Error::Said(m) => crate::tf!("Não deu para sincronizar: {m}", "Couldn't sync: {m}"),
    }
}

/// How long ago, in words.
fn ago(secs: u64) -> String {
    match secs {
        0..=59 => crate::i18n::t("agora há pouco").into(),
        60..=3599 => crate::tf!("há {} min", "{} min ago", secs / 60),
        3600..=86_399 => crate::tf!("há {} h", "{} h ago", secs / 3600),
        _ => crate::tf!("há {} dias", "{} days ago", secs / 86_400),
    }
}

impl Workbench {
    pub fn sync_on(&self) -> bool {
        self.sync.state.is_some() && !self.sync.joining
    }

    pub fn sync_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "workbench.userDataSync.actions.turnOn" | "workbench.userDataSync.actions.configure" | OPEN => {
                self.sync_load();
                self.sync.open = true;
                self.sync.error.clear();
                self.sync.places = sync::cloud_folders();
                self.modal.tab = None;
            }
            "workbench.userDataSync.actions.syncNow" => {
                self.sync_load();
                if self.sync_on() {
                    self.sync_run(true, None);
                } else {
                    self.sync_command(OPEN);
                }
            }
            "workbench.userDataSync.actions.turnOff" => {
                self.sync_load();
                if self.sync.state.is_some() {
                    self.sync_off();
                    self.status(crate::i18n::t("Sincronização desligada. Nada foi apagado."));
                }
            }
            "workbench.userDataSync.actions.openSyncBackupsFolder" => {
                let d = dir().join("backup");
                if d.is_dir() {
                    super::commands::reveal_in_os(&d);
                } else {
                    self.status(crate::i18n::t("Ainda não há cópias: elas são feitas quando chega uma mudança de outro computador."));
                }
            }
            _ => return false,
        }
        true
    }

    fn sync_load(&mut self) {
        if !self.sync.loaded && self.screenshot.is_none() {
            self.sync.loaded = true;
            self.sync.state = State::load(&dir());
            if let Some(s) = &self.sync.state {
                self.sync.parts = s.parts;
                self.sync.due = Some(Instant::now() + Duration::from_secs(3));
            }
        }
    }

    fn sync_off(&mut self) {
        if let Some(j) = &self.sync.job {
            j.stop.store(true, Ordering::Relaxed);
        }
        if let Err(e) = State::forget(&dir()) {
            self.notify(Severity::Error, &e.to_string());
        }
        let mut was = std::mem::take(&mut self.sync);
        let new = &mut self.sync;
        (new.loaded, new.open, new.parts) = (true, was.open, was.parts);
        (new.places, new.url) = (std::mem::take(&mut was.places), std::mem::take(&mut was.url));
    }

    /// Turns it on in that place, once the first round works.
    pub fn sync_join(&mut self, place: Place) {
        if let Place::Git(u) = &place {
            if !sync::git::valid(u) {
                self.sync.error = if sync::git::has_secret(u) {
                    crate::i18n::t("O endereço tem uma senha ou chave dentro. Use o endereço sem ela: o Git deste computador cuida da entrada.").into()
                } else {
                    crate::i18n::t("Este endereço não serve. Exemplo: https://github.com/voce/open-rustide-config.git").into()
                };
                return;
            }
        }
        if let Place::Folder(f) = &place {
            if let Err(e) = std::fs::create_dir_all(f) {
                self.sync.error = format!("{}: {e}", f.display());
                return;
            }
        }
        self.sync.state = Some(State::new(place, self.sync.parts));
        self.sync.joining = true;
        self.sync.checked = false;
        self.sync_run(true, None);
    }

    fn sync_ids(&self) -> Ids {
        let root = paths::extensions_dir();
        sync::ids(self.extensions.iter().filter(|e| e.path.starts_with(&root)).map(|e| e.id.as_str()))
    }

    /// A file of the person's settings is open with changes not saved.
    fn sync_editing(&self) -> bool {
        self.docs.values().any(|d| d.is_dirty() && d.path.as_deref().is_some_and(is_own))
    }

    fn sync_run(&mut self, asked: bool, side: Option<Side>) {
        let Some(state) = self.sync.state.clone().filter(|_| self.sync.job.is_none() && self.sync.waiting.is_none()) else { return };
        let more = self.settings.user.values.get("settingsSync.ignoredSettings").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let ignored = more.iter().filter_map(|v| v.as_str()).map(String::from).collect();
        let installed = self.sync_ids();
        self.sync.print = fingerprint(&installed);
        self.sync.due = None;
        self.sync.error.clear();
        let conflicts = std::mem::take(&mut self.sync.conflicts);
        let answer = side.map(|s| (s, conflicts));
        let check = !self.sync.checked;
        let (tx, rx) = channel();
        let stop: Arc<AtomicBool> = Default::default();
        let (end, ctx) = (stop.clone(), self.ssh.ctx().clone());
        std::thread::spawn(move || {
            let (dir, user) = (dir(), user());
            let job = Job { dir: &dir, user: &user, state, installed, ignored: Ignored::new(ignored), answer, asked, check, stop: &end };
            let _ = tx.send(sync::run(job));
            ctx.request_repaint();
        });
        self.sync.job = Some(Running { rx, stop, asked });
    }

    pub fn sync_tick(&mut self) {
        if self.screenshot.is_some() {
            return;
        }
        self.sync_load();
        if let Some(r) = self.sync.job.as_ref().and_then(|j| j.rx.try_recv().ok()) {
            let asked = self.sync.job.take().is_some_and(|j| j.asked);
            match r {
                Ok(d) => self.sync.waiting = Some((d, asked)),
                Err(e) => self.sync_failed(e, asked),
            }
        }
        if self.sync.waiting.is_some() && !self.sync_editing() {
            if let Some((d, asked)) = self.sync.waiting.take() {
                self.sync_done(d, asked);
            }
        }
        if let Some(list) = self.sync.found.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.sync.found = None;
            self.market_enqueue(list);
        }
        if !self.sync_on() || self.sync.job.is_some() || !self.sync.conflicts.is_empty() {
            return;
        }
        if self.sync.looked.is_none_or(|t| t.elapsed() >= LOOK) {
            self.sync.looked = Some(Instant::now());
            let print = fingerprint(&self.sync_ids());
            if print != self.sync.print {
                // Not in the middle of a series of changes.
                self.sync.print = print;
                self.sync.due = Some(Instant::now() + LOOK);
            }
        }
        if self.sync.due.is_some_and(|t| t <= Instant::now()) && !self.sync_editing() {
            self.sync_run(false, None);
        }
    }

    /// When to ask the place again: a folder is right here, a repository is on the network.
    fn sync_again(&mut self) {
        let wait = match self.sync.state.as_ref().map(|s| &s.place) {
            Some(Place::Git(_)) => 300,
            _ => 20,
        };
        self.sync.due = Some(Instant::now() + Duration::from_secs(wait));
    }

    fn sync_failed(&mut self, e: Error, asked: bool) {
        let text = why(&e);
        if let Error::Conflicts(c) = &e {
            self.sync.conflicts = c.clone();
        } else if self.sync.joining {
            // It was never on.
            self.sync.state = None;
            self.sync.joining = false;
        } else {
            self.sync_again();
        }
        if text.is_empty() {
            return;
        }
        self.sync.error = text.clone();
        if self.sync.told != text {
            self.sync.told = text.clone();
            self.log(crate::i18n::t("Sincronização"), &text);
            // Being offline goes away by itself; the rest waits for the person.
            let passes = matches!(e, Error::Said(_) | Error::NoFolder(_));
            if !self.sync.open && (asked || !passes) {
                self.notify(Severity::Warning, &text);
                if let Some(n) = self.notifications.last_mut() {
                    n.buttons = vec![crate::i18n::t(if matches!(e, Error::Conflicts(_)) { "Escolher" } else { "Ver" }).to_string()];
                    n.reply = Some(json!(OPEN));
                }
            }
        }
    }

    fn sync_done(&mut self, done: Done, asked: bool) {
        // Turned off while it ran.
        if self.sync.state.is_none() {
            return;
        }
        let changed = done.changed();
        let still = match sync::finish(&dir(), &user(), &done) {
            Ok(s) => s,
            Err(e) => return self.sync_failed(e, asked),
        };
        let first = std::mem::take(&mut self.sync.joining);
        self.sync.checked = true;
        self.sync.told.clear();
        // What the person turned on or off in the meantime counts.
        let parts = self.sync.state.as_ref().map_or(done.state.parts, |s| s.parts);
        let mut state = done.state.clone();
        state.parts = parts;
        self.sync.state = Some(state);
        self.sync_again();
        if !still || parts != done.state.parts {
            self.sync.due = Some(Instant::now());
        }
        if still && changed > 0 {
            self.sync_reload();
            self.log(
                crate::i18n::t("Sincronização"),
                &crate::tf!("Arquivos atualizados neste computador: {changed}", "Files updated on this computer: {changed}"),
            );
        }
        self.sync_remove(&done.remove);
        self.sync_seek();
        self.sync.print = fingerprint(&self.sync_ids());
        if asked && !self.sync.open {
            self.status(crate::i18n::t(if first { "Sincronização ligada" } else { "Configurações sincronizadas" }));
        }
    }

    /// The files of the profiles changed on disk.
    fn sync_reload(&mut self) {
        self.reload_profile();
        let open: Vec<PathBuf> = self.docs.values().filter_map(|d| d.path.clone()).filter(|p| is_own(p) && p.exists()).collect();
        open.iter().for_each(|p| self.reload_from_disk(p));
    }

    fn sync_remove(&mut self, ids: &Ids) {
        let root = paths::extensions_dir();
        let gone: Vec<_> = self.extensions.iter().filter(|e| e.path.starts_with(&root) && ids.contains_key(&e.id.to_lowercase())).cloned().collect();
        for e in &gone {
            let text = match rustide_extensions::uninstall(e, &root) {
                Ok(()) => crate::tf!("{} desinstalada, como no outro computador.", "{} uninstalled, as on the other computer.", e.display_name),
                Err(m) => crate::tf!("Não deu para desinstalar: {m}", "Couldn't uninstall: {m}"),
            };
            self.log(crate::i18n::t("Sincronização"), &text);
        }
        if !gone.is_empty() {
            self.restart_ext_host();
        }
    }

    /// Looks in the registry for the extensions that are missing here, once each session.
    fn sync_seek(&mut self) {
        let Some(s) = self.sync.state.as_ref().filter(|_| self.sync.found.is_none()) else { return };
        let ids: Vec<(String, String)> = s.pending.iter().filter(|(k, _)| !self.sync.sought.contains(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if ids.is_empty() {
            return;
        }
        self.sync.sought.extend(ids.iter().map(|(k, _)| k.clone()));
        let names = ids.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>().join(", ");
        self.log(crate::i18n::t("Sincronização"), &crate::tf!("Extensões a instalar: {names}", "Extensions to install: {names}"));
        let base = self.registry_url();
        let (tx, rx) = channel();
        self.sync.found = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(ids.iter().filter_map(|(_, id)| registry::latest(&base, id).ok().flatten()).collect());
        });
    }

    /// The pictures of the documents: made up, nothing of the person's.
    pub fn sync_scene(&mut self, scene: &str) {
        self.sync.open = true;
        let home = PathBuf::from(if cfg!(windows) { "C:\\Users\\Ana" } else { "/home/ana" });
        self.sync.places = vec![("OneDrive", home.join("OneDrive")), ("Google Drive", home.join("Google Drive"))];
        if scene != "sincronizar" {
            let mut s = State::new(Place::Folder(home.join("OneDrive").join("Open RustIDE")), Parts::default());
            s.last = now();
            self.sync.state = Some(s);
        }
        if scene == "sincronizar-escolha" {
            let c = |key: &str, here: &str, there: &str| Conflict { file: "settings.json".into(), key: key.into(), here: here.into(), there: there.into() };
            self.sync.conflicts = vec![c("editor.fontSize", "16", "14"), c("workbench.colorTheme", "\"Light 2026\"", "\"Dark 2026\"")];
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

enum Do {
    Join(Place),
    PickFolder,
    Run(Option<Side>),
    Command(&'static str),
    Stop,
    Parts,
    Url(&'static str),
    Close,
}

/// A place to choose: its icon, name and where it is.
fn place_row(ui: &mut egui::Ui, pal: &style::Palette, icon: &str, name: &str, detail: &str, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), if on { Sense::click() } else { Sense::hover() });
    let resp = resp.named(name);
    let p = ui.painter().with_clip_rect(r);
    let line = if resp.has_focus() { pal.focus } else { pal.widget_border };
    let fill = if on && (resp.hovered() || resp.has_focus()) { pal.list_hover } else { egui::Color32::TRANSPARENT };
    p.rect(r, style::RADIUS_SMALL, fill, egui::Stroke::new(1.0_f32, line), egui::StrokeKind::Inside);
    icons::paint_named(&p, Rect::from_center_size(pos2(r.min.x + 20.0, r.center().y), vec2(16.0, 16.0)), icon, pal.icon_fg);
    let t =
        p.text(pos2(r.min.x + 38.0, r.center().y), Align2::LEFT_CENTER, name, egui::FontId::proportional(style::UI_FONT), if on { pal.fg } else { pal.desc });
    p.text(pos2(t.max.x + 10.0, r.center().y), Align2::LEFT_CENTER, detail, egui::FontId::proportional(style::SMALL_FONT), pal.desc);
    ui.add_space(6.0);
    resp.clicked()
}

/// The box: where to keep it, how it is going, or the choice between two versions.
pub fn show(wb: &mut Workbench, ctx: &egui::Context) {
    if !wb.sync.open {
        return;
    }
    let t = crate::i18n::t;
    let pal = wb.pal.clone();
    let busy = wb.sync.job.is_some();
    let on = wb.sync_on() || (wb.sync.state.is_some() && !wb.sync.conflicts.is_empty());
    let (mut parts, mut url) = (wb.sync.parts, wb.sync.url.clone());
    let mut act = None;
    let title = |ui: &mut egui::Ui, text: &str| {
        ui.label(RichText::new(text).font(style::semibold(14.0)).color(pal.fg));
        ui.add_space(4.0);
    };
    let small = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).size(12.0).color(pal.desc));
    let head = |ui: &mut egui::Ui, text: &str| {
        ui.add_space(12.0);
        ui.label(RichText::new(text).font(style::semibold(style::UI_FONT)).color(pal.fg));
        ui.add_space(4.0);
    };
    super::ssh::card(wb, ctx, "sync-box", Align2::CENTER_CENTER, vec2(0.0, -20.0), 520.0, |ui| {
        ui.set_width(520.0);
        if !wb.sync.conflicts.is_empty() {
            title(ui, t("As mesmas opções mudaram nos dois lados"));
            small(ui, t("O resto é juntado sozinho. Nada muda antes de você escolher; o que for trocado aqui fica em uma cópia."));
            ui.add_space(10.0);
            let row = |ui: &mut egui::Ui, cells: [&str; 3], head: bool| {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                let p = ui.painter();
                for (text, at, w) in [(cells[0], 0.0, 250.0), (cells[1], 260.0, 125.0), (cells[2], 395.0, 125.0)] {
                    let cell = Rect::from_min_size(pos2(r.min.x + at, r.min.y), vec2(w, 24.0));
                    let color = if head { pal.desc } else { pal.fg };
                    p.with_clip_rect(cell.intersect(ui.clip_rect())).text(
                        cell.left_center(),
                        Align2::LEFT_CENTER,
                        text.lines().next().unwrap_or_default(),
                        egui::FontId::proportional(style::SMALL_FONT),
                        color,
                    );
                }
                p.hline(r.x_range(), r.max.y - 0.5, egui::Stroke::new(1.0_f32, pal.widget_border));
                resp.named(cells.join(", ")).on_hover_text(cells.join("\n"));
            };
            ui.spacing_mut().item_spacing.y = 0.0;
            row(ui, ["", t("Este computador"), t("O outro")], true);
            let list = |ui: &mut egui::Ui| {
                for c in &wb.sync.conflicts {
                    row(ui, [if c.key.is_empty() { &c.file } else { &c.key }, &c.here, &c.there], false);
                }
            };
            let all = wb.sync.conflicts.len() as f32 * 24.0;
            egui::ScrollArea::vertical().min_scrolled_height(all.min(240.0)).max_height(240.0).show(ui, list);
        } else if on {
            title(ui, t("Sincronização ligada"));
            if let Some(s) = &wb.sync.state {
                let at = match &s.place {
                    Place::Folder(f) => f.display().to_string(),
                    Place::Git(u) => u.clone(),
                };
                small(ui, &at);
                let when = if s.last == 0 { String::new() } else { crate::tf!("Última vez: {}", "Last time: {}", ago(now().saturating_sub(s.last))) };
                small(ui, if busy { t("Sincronizando...") } else { &when });
                if parts.extensions && !s.pending.is_empty() {
                    small(
                        ui,
                        &crate::tf!("Ainda sem instalar aqui: {}", "Not installed here yet: {}", s.pending.values().cloned().collect::<Vec<_>>().join(", ")),
                    );
                }
            }
            small(ui, t("No outro computador, abra esta mesma tela e escolha o mesmo lugar."));
        } else {
            title(ui, t("Sincronizar entre os seus computadores"));
            small(ui, t("O editor guarda as suas escolhas em um lugar seu, e cada computador que usar o mesmo lugar fica igual. Nada passa por servidores do Open RustIDE."));
        }
        if wb.sync.conflicts.is_empty() {
            head(ui, t("O que vai"));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for (v, name) in [
                    (&mut parts.settings, "Configurações"),
                    (&mut parts.keybindings, "Atalhos"),
                    (&mut parts.snippets, "Snippets"),
                    (&mut parts.profiles, "Perfis"),
                    (&mut parts.extensions, "Extensões"),
                ] {
                    style::checkbox(ui, &pal, v, t(name));
                }
            });
            ui.add_space(4.0);
            small(ui, t("Ficam só neste computador: chaves da IA, senhas, caminhos de programas e o zoom. Extensões que faltarem são baixadas do registro e instaladas."));
        }
        if !on {
            head(ui, t("Onde guardar"));
            for (name, p) in &wb.sync.places {
                if place_row(ui, &pal, "cloud", name, &p.display().to_string(), !busy) {
                    act = Some(Do::Join(Place::Folder(p.join("Open RustIDE"))));
                }
            }
            if place_row(ui, &pal, "folder", t("Outra pasta..."), t("que apareça nos dois computadores"), !busy) {
                act = Some(Do::PickFolder);
            }
            ui.add_space(4.0);
            small(ui, t("Ou um repositório privado do Git:"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let use_it = t("Usar");
                let te = style::input(ui, &mut url, t("Endereço do repositório"), egui::Id::new("sync-url"), 440.0, &mut []);
                let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (style::button(ui, use_it, false, Some(70.0)).clicked() || enter) && !busy {
                    act = Some(Do::Join(Place::Git(url.trim().to_string())));
                }
            });
            if ui.link(RichText::new(t("Criar um repositório privado no GitHub")).size(12.0)).clicked() {
                act = Some(Do::Url(NEW_REPOSITORY));
            }
        }
        if !wb.sync.error.is_empty() && wb.sync.conflicts.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new(&wb.sync.error).size(12.0).color(pal.error));
        }
        ui.add_space(14.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !wb.sync.conflicts.is_empty() {
                if style::button(ui, t("Usar as do outro"), true, None).clicked() {
                    act = Some(Do::Run(Some(Side::There)));
                }
                if style::button(ui, t("Usar as deste computador"), false, None).clicked() {
                    act = Some(Do::Run(Some(Side::Here)));
                }
                if style::button(ui, t("Agora não"), false, None).clicked() {
                    act = Some(Do::Close);
                }
                return;
            }
            if busy && !on {
                if style::button(ui, t("Cancelar"), false, None).clicked() {
                    act = Some(Do::Stop);
                }
                small(ui, t("Conectando..."));
                ui.spinner();
                return;
            }
            if style::button(ui, t("Fechar"), false, None).clicked() {
                act = Some(Do::Close);
            }
            if on {
                if style::button(ui, t("Sincronizar agora"), true, None).clicked() && !busy {
                    act = Some(Do::Run(None));
                }
                if style::button(ui, t("Desligar"), false, None).clicked() {
                    act = Some(Do::Command("workbench.userDataSync.actions.turnOff"));
                }
            }
        });
    });
    if act.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        act = Some(Do::Close);
    }
    if parts != wb.sync.parts {
        act = Some(Do::Parts);
    }
    (wb.sync.parts, wb.sync.url) = (parts, url);
    match act {
        None => {}
        Some(Do::Join(p)) => wb.sync_join(p),
        Some(Do::PickFolder) => {
            if let Some(f) = rfd::FileDialog::new().set_title(t("Pasta que aparece nos dois computadores")).pick_folder() {
                wb.sync_join(Place::Folder(f));
            }
        }
        Some(Do::Run(side)) => wb.sync_run(true, side),
        Some(Do::Command(c)) => wb.actions.push(Action::Run(c.into(), None)),
        Some(Do::Stop) => {
            if let Some(j) = &wb.sync.job {
                j.stop.store(true, Ordering::Relaxed);
            }
        }
        Some(Do::Parts) => {
            if let Some(s) = wb.sync.state.as_mut().filter(|_| on) {
                s.parts = parts;
                let _ = s.save(&dir());
                wb.sync.due = Some(Instant::now());
            }
        }
        Some(Do::Url(u)) => ctx.open_url(egui::OpenUrl::new_tab(u)),
        Some(Do::Close) => {
            wb.sync.open = false;
            // Without the first choice it was never on.
            if wb.sync.joining && wb.sync.job.is_none() {
                wb.sync_off();
            }
            wb.editor_focus_request = true;
        }
    }
}

/// The answer to one of its notifications.
pub fn is_answer(reply: Option<&Value>) -> bool {
    reply.is_some_and(|r| r == OPEN)
}
