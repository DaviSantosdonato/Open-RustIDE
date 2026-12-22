//! Folders of another computer, by SSH: choosing one, the questions of `ssh`, the news of the copy
//! and the files that changed on both sides. Connections are in `rustide_rpc::ssh` and the copy
//! in `rustide_remote`.

use super::a11y::Named;
use super::quick_input::PickItem;
use super::{style, Action, Dialog, Severity, Workbench};
use eframe::egui::{self, vec2, RichText, Stroke};
use rustide_remote::{Event, Mirror, Options};
use rustide_rpc::container;
use rustide_rpc::remote::{Host, Place};
use rustide_rpc::ssh::{self, ask};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Once;
use std::time::{Duration, Instant};

struct Opening {
    text: String,
    bytes: (u64, u64),
}

struct Asking {
    question: ask::Question,
    typed: String,
}

/// A computer, and the folder looked at with the ones inside it.
type Found = (String, std::io::Result<(String, Vec<String>)>);

pub struct Remote {
    ctx: egui::Context,
    mirror: Option<Mirror>,
    /// The copy can be shown.
    ready: bool,
    opening: Option<Opening>,
    rx: Option<Receiver<Found>>,
    asking: Option<Asking>,
    /// Changed on both sides; `true`: deleted there.
    pub conflicts: BTreeMap<PathBuf, bool>,
    /// Saved here and on the way; the language server hears of it when it gets there.
    waiting: Vec<(PathBuf, String, Instant)>,
    /// Open to be read: they stay only in the other computer, like the libraries of a language.
    pub only_there: HashSet<PathBuf>,
    /// Why there is no connection.
    pub offline: Option<String>,
    /// The picture being prepared: since when, and how far it is.
    shot: Option<(Instant, u8, bool)>,
}

impl Remote {
    pub fn start(ctx: &egui::Context) -> Remote {
        let data = rustide_config::paths::user_data_dir();
        let _ = std::fs::create_dir_all(&data);
        let data = std::fs::canonicalize(&data).map(|p| rustide_git::strip_unc(&p)).unwrap_or(data);
        ssh::set_root(&data.join("ssh"));
        ssh::window_thread();
        Remote {
            ctx: ctx.clone(),
            mirror: None,
            ready: false,
            opening: None,
            rx: None,
            asking: None,
            conflicts: Default::default(),
            waiting: Vec::new(),
            only_there: Default::default(),
            offline: None,
            shot: None,
        }
    }

    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
    }

    /// What `ssh` is asking now.
    #[cfg(test)]
    pub fn question(&self) -> Option<&str> {
        self.asking.as_ref().map(|a| a.question.text.as_str())
    }

    pub fn poke(&self) {
        if let Some(m) = &self.mirror {
            m.poke();
        }
    }

    /// A file was saved: it goes to the other computer now. `false` when it is not of there, or
    /// there is no connection.
    pub fn saved(&mut self, path: &Path, lang: &str) -> bool {
        let Some(m) = self.mirror.as_ref().filter(|m| path.starts_with(&m.root)) else { return false };
        m.poke();
        if m.online() && !self.conflicts.contains_key(path) {
            self.waiting.push((path.into(), lang.into(), Instant::now()));
            return true;
        }
        false
    }
}

/// How a person knows it: a container goes by its own name.
fn shown(host: &str) -> &str {
    container::of(host).unwrap_or(host)
}

/// The corner of the status bar: where the window is, and how the connection goes.
pub fn corner(wb: &Workbench, at: &Place) -> (String, String) {
    let h = match &at.host {
        Host::Wsl(d) => return (format!("$(remote) WSL: {d}"), crate::tf!("Esta pasta fica no {d} do WSL", "This folder is in {d} on WSL")),
        Host::Container(n) => return super::containers::corner(wb, n, &at.path),
        Host::Ssh(h) => h,
    };
    let (kind, h) = match container::of(h) {
        Some(n) => (crate::i18n::t("Contêiner"), n),
        None => ("SSH", h.as_str()),
    };
    match (&wb.ssh.offline, wb.ssh.conflicts.len()) {
        (Some(why), _) => (
            format!("$(remote) {kind}: {h} $(debug-disconnect)"),
            crate::tf!(
                "Sem conexão com {h}. O que você salvar vai para lá quando ela voltar.\n{why}",
                "No connection to {h}. What you save goes there when it is back.\n{why}"
            ),
        ),
        (None, 0) => (format!("$(remote) {kind}: {h}"), crate::tf!("Esta pasta fica em {h}: {}", "This folder is on {h}: {}", at.path)),
        (None, n) => {
            (format!("$(remote) {kind}: {h} $(warning) {n}"), crate::tf!("Arquivos que mudaram aqui e em {h}: {n}", "Files changed here and on {h}: {n}"))
        }
    }
}

impl Workbench {
    /// What `ssh` uses. Only the person's own settings count: a folder does not choose programs.
    fn ssh_setup(&mut self) {
        self.container_setup();
        let own = |k: &str| self.settings.user.values.get(k).and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from));
        ssh::set_program(own("remote.SSH.path"), own("remote.SSH.configFile"));
        static ASK: Once = Once::new();
        let ctx = self.ssh.ctx.clone();
        ASK.call_once(|| {
            // The tests are another program: the editor itself is beside them.
            let own = |p: PathBuf| {
                if cfg!(test) {
                    p.ancestors().find(|d| d.ends_with("debug")).map(|d| d.join("open-rustide").with_extension(std::env::consts::EXE_EXTENSION))
                } else {
                    Some(p)
                }
            };
            if let Some(exe) = std::env::current_exe().ok().and_then(own) {
                if let Err(e) = ask::start(exe, move || ctx.request_repaint()) {
                    eprintln!("ssh: {e}");
                }
            }
        });
    }

    pub fn ssh_command(&mut self, cmd: &str, args: Option<&Value>) -> bool {
        let arg = |k: &str| args.and_then(|a| a[k].as_str()).map(String::from);
        match cmd {
            "remote-ssh.openFolder" => match (arg("host"), arg("path")) {
                (Some(h), p) => self.ssh_look(h, p),
                (None, _) => self.ssh_hosts(),
            },
            "_ssh.address" => {
                let title = crate::i18n::t("Endereço do computador, como ana@exemplo.com").into();
                self.dialog = Some(Dialog::Input { title, value: String::new(), action: "sshAddress".into(), target: PathBuf::new() });
            }
            "_ssh.open" => {
                if let (Some(h), Some(p)) = (arg("host"), arg("path")) {
                    self.replace_folder(ssh::to_local(&h, &p));
                }
            }
            "remote-ssh.reconnect" => match &self.ssh.mirror {
                Some(m) => {
                    m.reconnect();
                    let h = shown(&m.host).to_string();
                    self.status(&crate::tf!("Conectando em {h}...", "Connecting to {h}..."));
                }
                None => self.status(crate::i18n::t("Nenhuma pasta de outro computador está aberta")),
            },
            "remote-ssh.openConfig" => {
                self.ssh_setup();
                let Some(f) = ssh::config_file() else { return true };
                if f.exists() {
                    self.open_path(&f, None, false);
                } else {
                    self.notify(
                        Severity::Info,
                        &crate::tf!(
                            "O SSH ainda não tem arquivo de configuração ({}). Para abrir uma pasta, basta digitar o endereço.",
                            "SSH has no configuration file yet ({}). To open a folder, just type the address.",
                            f.display()
                        ),
                    );
                }
            }
            _ => return false,
        }
        true
    }

    fn ssh_hosts(&mut self) {
        self.ssh_setup();
        let mut names = ssh::hosts();
        for f in &self.recent {
            if let Some(Place { host: Host::Ssh(h), .. }) = ssh::place(f) {
                if !names.contains(&h) && container::of(&h).is_none() {
                    names.push(h);
                }
            }
        }
        let item = |n: String| PickItem { detail: String::new(), action: Action::Run("remote-ssh.openFolder".into(), Some(json!({ "host": n }))), label: n };
        let mut items: Vec<PickItem> = names.into_iter().map(item).collect();
        items.push(PickItem {
            label: crate::i18n::t("Digitar o endereço...").into(),
            detail: "ana@exemplo.com".into(),
            action: Action::Run("_ssh.address".into(), None),
        });
        self.open_picker(crate::i18n::t("Escolha o computador"), items);
    }

    /// The address typed by the person.
    pub fn ssh_address(&mut self, text: &str) {
        match ssh::typed(text) {
            Some(h) => self.ssh_look(h, None),
            None => self.notify(
                Severity::Error,
                crate::i18n::t("Não entendi o endereço. Use usuário@computador, como ana@exemplo.com, ou ana@exemplo.com:2222 com outra porta."),
            ),
        }
    }

    /// Connects and lists a folder, the home of the person first.
    pub fn ssh_look(&mut self, host: String, path: Option<String>) {
        if !ssh::valid(&host) {
            return;
        }
        self.ssh_setup();
        self.ssh.opening = Some(Opening { text: crate::tf!("Conectando em {}...", "Connecting to {}...", shown(&host)), bytes: (0, 0) });
        let (tx, rx) = channel();
        let ctx = self.ssh.ctx.clone();
        std::thread::spawn(move || {
            // Of a container, the folder its programs start in.
            let first = || if container::of(&host).is_some() { Ok(".".into()) } else { ssh::home(&host) };
            let r = path.map_or_else(first, Ok).and_then(|p| ssh::folders(&host, &p));
            let _ = tx.send((host, r));
            ctx.request_repaint();
        });
        self.ssh.rx = Some(rx);
    }

    fn ssh_found(&mut self, (host, found): Found) {
        self.ssh.opening = None;
        let (path, inside) = match found {
            Ok(f) => f,
            Err(e) => return self.ssh_failed(&host, &e.to_string()),
        };
        let go = |cmd: &str, p: String| Action::Run(cmd.into(), Some(json!({ "host": host, "path": p })));
        let join = |n: &str| format!("{}/{n}", path.trim_end_matches('/'));
        let mut items = vec![PickItem { label: crate::i18n::t("Abrir esta pasta").into(), detail: path.clone(), action: go("_ssh.open", path.clone()) }];
        if let Some((up, _)) = path.rsplit_once('/').filter(|_| path != "/") {
            items.push(PickItem {
                label: "..".into(),
                detail: String::new(),
                action: go("remote-ssh.openFolder", if up.is_empty() { "/".into() } else { up.into() }),
            });
        }
        items.extend(inside.iter().map(|n| PickItem { label: n.clone(), detail: String::new(), action: go("remote-ssh.openFolder", join(n)) }));
        self.open_picker(&crate::tf!("Escolha a pasta em {}: {path}", "Choose the folder on {}: {path}", shown(&host)), items);
    }

    fn ssh_failed(&mut self, host: &str, why: &str) {
        let host = shown(host);
        self.log("SSH", &format!("{host}: {why}"));
        self.notify(Severity::Error, &crate::tf!("Não deu para conectar em {host}: {}", "Couldn't connect to {host}: {}", plain(why)));
    }

    /// Whether this folder can be shown now. One of another computer starts being copied, and is
    /// opened when that ends.
    pub fn ssh_ready(&mut self, folder: &Path) -> bool {
        let Some(at) = ssh::place(folder) else {
            self.ssh_leave();
            return true;
        };
        let host = at.host.name().to_string();
        if self.ssh.mirror.as_ref().is_some_and(|m| m.host == host && m.path == at.path) {
            return self.ssh.ready;
        }
        self.ssh_leave();
        self.ssh_setup();
        let mb = self.settings.get("remote.SSH.maxFileSizeMB").as_f64().unwrap_or(5.0).clamp(0.1, 200.0);
        let skip = self.settings.get("remote.SSH.exclude").as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect();
        let opt = Options { skip, max_file: (mb * 1e6) as u64, ..Default::default() };
        let ctx = self.ssh.ctx.clone();
        self.ssh.mirror = Mirror::start(&host, &at.path, opt, move || ctx.request_repaint());
        self.ssh.opening = Some(Opening { text: crate::tf!("Abrindo {} em {}...", "Opening {} on {}...", at.path, shown(&host)), bytes: (0, 0) });
        false
    }

    /// Lets the other computer go.
    pub fn ssh_leave(&mut self) {
        let Some(m) = self.ssh.mirror.take() else { return };
        ssh::close(&m.host);
        let s = &mut self.ssh;
        (s.ready, s.opening, s.asking, s.offline) = (false, None, None, None);
        s.conflicts.clear();
        s.waiting.clear();
        s.only_there.clear();
    }

    pub fn ssh_tick(&mut self, ctx: &egui::Context) {
        if let Some(f) = self.ssh.rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.ssh.rx = None;
            self.ssh_found(f);
        }
        if self.ssh.asking.is_none() {
            self.ssh.asking = ask::next().map(|question| Asking { question, typed: String::new() });
        }
        let Some(m) = &self.ssh.mirror else { return };
        let (host, root) = (m.host.clone(), m.root.clone());
        let held: HashSet<PathBuf> = self.docs.values().filter(|d| d.is_dirty()).filter_map(|d| d.path.clone()).filter(|p| p.starts_with(&root)).collect();
        m.hold(held);
        let news: Vec<Event> = m.rx.try_iter().collect();
        let host = shown(&host);
        for e in news {
            self.ssh_news(e, host, &root);
        }
        // Not there after a while: the server hears of it anyway.
        let late: Vec<_> = self.ssh.waiting.iter().filter(|w| w.2.elapsed() > Duration::from_secs(8)).cloned().collect();
        for (p, lang, _) in late {
            self.ssh.waiting.retain(|w| w.0 != p);
            self.lsp.saved(&p, &lang);
        }
        if !self.ssh.waiting.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn ssh_news(&mut self, e: Event, host: &str, root: &Path) {
        let short = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
        match e {
            Event::Progress(done, all) => {
                if let Some(o) = &mut self.ssh.opening {
                    o.bytes = (done, all);
                }
            }
            Event::Ready { files, large, names } => {
                self.log("SSH", &format!("{host}: {files} arquivos copiados, {large} grandes demais, {names} com nomes ou links que não vêm"));
                if large + names > 0 {
                    self.notify(
                        Severity::Info,
                        &crate::tf!(
                            "Ficaram só em {host}: {large} arquivos grandes e {names} links ou nomes que este sistema não aceita. As pastas que as ferramentas enchem também não vêm.",
                            "Left only on {host}: {large} large files and {names} links or names this system doesn't take. Folders filled by tools don't come either."
                        ),
                    );
                }
                self.ssh_show(root);
            }
            Event::Synced { down, up } => {
                for p in &up {
                    self.ssh.conflicts.remove(p);
                    if let Some(i) = self.ssh.waiting.iter().position(|w| w.0 == *p) {
                        let (p, lang, _) = self.ssh.waiting.remove(i);
                        self.lsp.saved(&p, &lang);
                    }
                }
                for p in &down {
                    self.ssh.conflicts.remove(p);
                }
                self.scm.request_refresh();
            }
            Event::Git => self.scm.request_refresh(),
            Event::Conflict { path, gone } => {
                let f = short(&path);
                self.ssh.waiting.retain(|w| w.0 != path);
                self.ssh.conflicts.insert(path, gone);
                self.notify(
                    Severity::Warning,
                    &if gone {
                        crate::tf!(
                            "{f} foi apagado em {host}, e você mudou aqui. Abra o arquivo para escolher.",
                            "{f} was deleted on {host}, and you changed it here. Open the file to choose."
                        )
                    } else {
                        crate::tf!(
                            "{f} mudou aqui e em {host}. Nada foi perdido: abra o arquivo para escolher.",
                            "{f} changed here and on {host}. Nothing was lost: open the file to choose."
                        )
                    },
                );
            }
            Event::Left(p) => self.notify(
                Severity::Warning,
                &crate::tf!(
                    "{} fica só neste computador: pastas com esse nome não são copiadas.",
                    "{} stays only on this computer: folders with that name aren't copied.",
                    short(&p)
                ),
            ),
            Event::Refused(p, why) => self.notify(Severity::Error, &crate::tf!("{host} não aceitou {}: {why}", "{host} didn't accept {}: {why}", short(&p))),
            Event::Online => {
                if self.ssh.offline.take().is_some() && self.ssh.ready {
                    self.scm.open(root, &self.settings);
                    self.lsp.failed.clear();
                    self.notify(Severity::Info, &crate::tf!("Conectado em {host}", "Connected to {host}"));
                }
            }
            Event::Offline { why, wait } => {
                self.log("SSH", &format!("{host}: {why}"));
                // The one from last time is as good as it was then.
                let copy = std::fs::read_dir(root).is_ok_and(|mut d| d.next().is_some());
                if !self.ssh.ready && !copy {
                    self.ssh_leave();
                    self.ssh_failed(host, &why);
                    return;
                }
                self.ssh.offline = Some(plain(&why));
                self.notify(
                    Severity::Warning,
                    &crate::tf!(
                        "Sem conexão com {host}: {}. O que você salvar fica aqui e vai para lá quando ela voltar.",
                        "No connection to {host}: {}. What you save stays here and goes there when it is back.",
                        plain(&why)
                    ),
                );
                if wait {
                    self.status(crate::i18n::t("Para tentar de novo, use \"SSH: conectar de novo\""));
                }
                self.ssh_show(root);
            }
            Event::TooLarge(n, bytes) => {
                self.ssh_leave();
                self.notify(
                    Severity::Error,
                    &crate::tf!(
                        "Esta pasta é grande demais para copiar ({n} arquivos, {} MB). Abra uma pasta dentro dela, ou deixe pastas de fora em \"remote.SSH.exclude\".",
                        "This folder is too large to copy ({n} files, {} MB). Open a folder inside it, or leave folders out with \"remote.SSH.exclude\".",
                        bytes / 1_000_000
                    ),
                );
            }
        }
    }

    /// The pictures of the documents, with a real server: `RUSTIDE_SSH=computer:/folder`, which has
    /// `contas.py` and its tests. Without the folder, it stops at the question about the password.
    pub fn ssh_scene(&mut self, conflict: bool) {
        let at = std::env::var("RUSTIDE_SSH").unwrap_or_default();
        let (host, path) = at.split_once(':').unwrap_or((&at, ""));
        self.ssh.shot = Some((Instant::now(), 0, conflict));
        if path.is_empty() {
            self.ssh_look(host.into(), None);
        } else {
            self.open_folder(ssh::to_local(host, path));
        }
    }

    /// Whether the picture has to wait.
    pub fn ssh_scene_tick(&mut self) -> bool {
        let Some((since, step, conflict)) = self.ssh.shot else { return false };
        if self.ssh.asking.is_some() || since.elapsed() > Duration::from_secs(40) {
            return false;
        }
        let Some(file) = self.folder.as_ref().filter(|_| self.ssh.ready).map(|f| f.join("contas.py")) else { return true };
        let next = match step {
            0 => {
                self.open_path(&file, None, false);
                self.view = super::View::Scm;
                if !conflict {
                    self.run_in_terminal("python3 -m unittest", None);
                }
                1
            }
            1 if conflict => {
                let Some(at) = ssh::place(&file) else { return false };
                let host = at.host.name().to_string();
                let line = format!("sed -i 's/0.1/0.15/' {}", ssh::quote(&at.path));
                let _ = std::thread::spawn(move || ssh::stream(&host, &line, &[])).join();
                if let Some(id) = self.find_doc_by_path(&file) {
                    let text = self.docs[&id].ed.model.text().replace("0.1", "0.2");
                    if let Some(d) = self.docs.get_mut(&id) {
                        d.ed.set_text(&text);
                    }
                    self.save_doc(id, false);
                }
                2
            }
            1 => 2,
            _ => step,
        };
        self.ssh.shot = Some((if next == step { since } else { Instant::now() }, next, conflict));
        next != step || since.elapsed() < Duration::from_secs(5)
    }

    fn ssh_show(&mut self, root: &Path) {
        self.ssh.opening = None;
        if !std::mem::replace(&mut self.ssh.ready, true) {
            self.open_folder(root.to_path_buf());
        }
    }

    fn ssh_diff(&mut self, path: &Path) {
        let Some(t) = self.ssh.mirror.as_ref().and_then(|m| m.theirs(path)) else {
            self.status(crate::i18n::t("A versão de lá é grande demais para mostrar"));
            return;
        };
        let read = |p: &Path| rustide_files::read_text(p).map(|t| t.0).unwrap_or_default();
        let host = self.ssh.mirror.as_ref().map(|m| shown(&m.host).to_string()).unwrap_or_default();
        self.open_diff(path, &read(&t), &read(path), &host, crate::i18n::t("Este computador"));
    }

    fn ssh_solve(&mut self, path: &Path, mine: bool) {
        let gone = self.ssh.conflicts.remove(path).unwrap_or(false);
        // The choice is between the versions saved: the text open follows.
        if let Some(id) = self.find_doc_by_path(path) {
            if mine {
                self.save_doc(id, false);
            } else if let Some(d) = self.docs.get_mut(&id) {
                d.ed.model.mark_saved();
                d.disk_mtime = None;
            }
            if !mine && gone {
                self.docs.remove(&id);
                for g in &mut self.groups {
                    g.tabs.retain(|t| !matches!(t, super::Tab::Doc(d) if *d == id));
                    g.active = g.active.min(g.tabs.len().saturating_sub(1));
                }
            }
        }
        if let Some(m) = &self.ssh.mirror {
            m.solve(path, mine);
        }
    }
}

/// The messages of `ssh` people meet most, said plainly.
fn plain(why: &str) -> String {
    let has = |s: &str| why.contains(s);
    let t = if has("IDENTIFICATION HAS CHANGED") || has("Host key verification failed") {
        crate::i18n::t("a identificação dele não foi confirmada, ou não é a mesma da última vez")
    } else if has("No such container") {
        crate::i18n::t("esse contêiner não existe mais")
    } else if has("is not running") {
        crate::i18n::t("o contêiner está parado")
    } else if has("Docker daemon") || has("docker API") {
        crate::i18n::t("o Docker está desligado")
    } else if has("Permission denied") || has("Too many authentication") {
        crate::i18n::t("a senha ou a chave não foi aceita")
    } else if has("Could not resolve") {
        crate::i18n::t("esse endereço não existe")
    } else if has("refused") {
        crate::i18n::t("ele não recebe conexões SSH nessa porta")
    } else if has("timed out") || has("not responding") {
        crate::i18n::t("ele não respondeu")
    } else if has("No such file") || has("can't cd") {
        crate::i18n::t("a pasta não existe mais")
    } else {
        return why.lines().last().unwrap_or("").to_string();
    };
    t.to_string()
}

pub fn card(wb: &Workbench, ctx: &egui::Context, id: &str, at: egui::Align2, off: egui::Vec2, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::window(&ctx.style())
        .fill(wb.pal.widget_bg)
        .stroke(Stroke::new(1.0_f32, wb.pal.widget_border))
        .corner_radius(style::RADIUS_LARGE)
        .inner_margin(16);
    egui::Window::new(id).title_bar(false).resizable(false).collapsible(false).anchor(at, off).fixed_size(vec2(width, 0.0)).frame(frame).show(ctx, add);
}

/// The questions, the wait and the choice between two versions, over the window.
pub fn show(wb: &mut Workbench, ctx: &egui::Context) {
    if let Some(a) = wb.ssh.asking.take() {
        ask_card(wb, ctx, a);
        return;
    }
    if let Some(o) = &wb.ssh.opening {
        let (text, (done, all)) = (o.text.clone(), o.bytes);
        let mut stop = false;
        card(wb, ctx, "ssh-opening", egui::Align2::CENTER_CENTER, vec2(0.0, -60.0), 380.0, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(&text).color(wb.pal.fg));
            });
            if all > 0 {
                ui.add_space(8.0);
                ui.add(egui::ProgressBar::new(done as f32 / all as f32).desired_height(4.0).fill(wb.pal.accent));
                let mb = |n: u64| format!("{:.1}", n as f64 / 1e6);
                ui.label(RichText::new(crate::tf!("{} de {} MB", "{} of {} MB", mb(done), mb(all))).color(wb.pal.desc).size(12.0));
            }
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                stop = style::button(ui, crate::i18n::t("Cancelar"), false, None).named(crate::i18n::t("Cancelar")).clicked();
            });
        });
        if stop {
            wb.ssh.rx = None;
            wb.ssh.opening = None;
            wb.ssh_leave();
        }
        return;
    }
    let Some(path) = wb.active_doc_id().and_then(|id| wb.docs.get(&id)).and_then(|d| d.path.clone()) else { return };
    let Some(gone) = wb.ssh.conflicts.get(&path).copied() else { return };
    let host = wb.ssh.mirror.as_ref().map(|m| shown(&m.host).to_string()).unwrap_or_default();
    let mut pick = None;
    // In the middle: messages show up at the right.
    card(wb, ctx, "ssh-conflict", egui::Align2::CENTER_BOTTOM, vec2(0.0, -44.0), 520.0, |ui| {
        let title = if gone {
            crate::tf!("Este arquivo foi apagado em {host}, e você mudou aqui", "This file was deleted on {host}, and you changed it here")
        } else {
            crate::tf!("Este arquivo mudou aqui e em {host}", "This file changed here and on {host}")
        };
        ui.label(RichText::new(title).font(style::semibold(13.0)).color(wb.pal.fg));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let (mine, theirs) = if gone { ("Gravar de novo lá", "Apagar aqui também") } else { ("Ficar com a minha", "Ficar com a de lá") };
            let buttons = [(!gone).then_some(("Ver a diferença", 0, true)), Some((mine, 1, gone)), Some((theirs, 2, false))];
            for (label, n, main) in buttons.into_iter().flatten() {
                let label = crate::i18n::t(label);
                if style::button(ui, label, main, None).named(label).clicked() {
                    pick = Some(n);
                }
            }
        });
    });
    match pick {
        Some(0) => wb.ssh_diff(&path),
        Some(n) => wb.ssh_solve(&path, n == 1),
        None => {}
    }
}

fn ask_card(wb: &mut Workbench, ctx: &egui::Context, mut a: Asking) {
    let (trust, host, text) = (a.question.is_trust(), a.question.host.clone(), a.question.text.trim().to_string());
    let lower = text.to_lowercase();
    let title = if trust {
        crate::tf!("Primeira conexão com {host}", "First connection to {host}")
    } else if lower.contains("passphrase") {
        crate::i18n::t("Frase da sua chave SSH").to_string()
    } else if lower.contains("password") {
        crate::tf!("Senha de {host}", "Password for {host}")
    } else {
        host
    };
    let mut answer: Option<Option<String>> = None;
    let (enter, esc) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    card(wb, ctx, "ssh-ask", egui::Align2::CENTER_CENTER, vec2(0.0, -60.0), 460.0, |ui| {
        let pal = &wb.pal;
        ui.label(RichText::new(&title).font(style::semibold(14.0)).color(pal.fg));
        ui.add_space(4.0);
        if trust {
            ui.label(
                RichText::new(crate::i18n::t("Este computador ainda não o conhece. Se você souber a identificação dele, confira se é esta:")).color(pal.desc),
            );
            ui.add_space(4.0);
            let print = text.lines().find_map(|l| l.split_once("fingerprint is ")).map_or(text.as_str(), |x| x.1).trim_end_matches('.');
            ui.label(RichText::new(print).monospace().color(pal.fg));
        } else {
            ui.label(RichText::new(&text).color(pal.desc).size(12.0));
            if a.question.again {
                ui.label(RichText::new(crate::i18n::t("Não foi aceita. Tente de novo.")).color(pal.error).size(12.0));
            }
            ui.add_space(4.0);
            let te = ui.add(egui::TextEdit::singleline(&mut a.typed).password(true).desired_width(f32::INFINITY));
            super::a11y::text_field(&te, &title, "");
            te.request_focus();
            ui.label(RichText::new(crate::i18n::t("Fica só na memória, até você fechar a pasta.")).color(pal.desc).size(12.0));
        }
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let yes = crate::i18n::t(if trust { "Confiar e conectar" } else { "Conectar" });
            if style::button(ui, yes, true, None).named(yes).clicked() || (enter && !trust) {
                answer = Some(Some(if trust { "yes".into() } else { std::mem::take(&mut a.typed) }));
            }
            if style::button(ui, crate::i18n::t("Cancelar"), false, None).named(crate::i18n::t("Cancelar")).clicked() || esc {
                answer = Some(None);
            }
        });
    });
    match answer {
        Some(r) => {
            if r.is_none() {
                ask::cancel(&a.question.host);
            }
            a.question.answer(r);
        }
        None => wb.ssh.asking = Some(a),
    }
}
