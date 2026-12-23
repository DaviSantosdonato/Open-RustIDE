//! Folders in containers: the question before anything runs, the wait, and what changes when the
//! folder goes in and out of one. The configuration and Docker are in `rustide_container`; how
//! programs run inside, in `rustide_rpc::container`.

use super::a11y::Named;
use super::quick_input::PickItem;
use super::{style, Action, Dialog, Severity, Workbench};
use eframe::egui::{self, vec2, RichText};
use rustide_container::{self as dev, features, Error, Plan, Source, Up};
use rustide_rpc::container;
use rustide_rpc::remote::{self, Host};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

/// Marks the notifications whose button is one of these.
pub const REOPEN: &str = "_container.reopen";
pub const START: &str = "_container.docker";

/// What was being done when Docker turned out to be off.
#[derive(Clone)]
enum Want {
    Open(Box<Plan>, bool),
    List,
}

enum Msg {
    Line(String),
    Open(Box<Plan>, Result<Up, Error>),
    List(Result<Vec<(String, String)>, Error>),
    Docker(Result<(), Error>),
}

struct Job {
    title: String,
    line: String,
    rx: Receiver<Msg>,
    stop: Arc<AtomicBool>,
    want: Want,
}

#[derive(Default)]
pub struct Containers {
    job: Option<Job>,
    /// What the question on the screen is about.
    asked: Option<Plan>,
    retry: Option<Want>,
    /// The name the configuration gives to the one that is open.
    title: String,
    /// The one started here, and what stops it.
    name: Option<String>,
    halt: Option<Vec<String>>,
    /// Folders already told that they can open in one.
    told: HashSet<PathBuf>,
    /// The picture being prepared: since when, and how far it is.
    shot: Option<(Instant, u8)>,
}

impl Drop for Containers {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.stop.store(true, Ordering::Relaxed);
        }
        if let Some(h) = self.halt.take() {
            dev::halt(&h);
        }
    }
}

/// The corner of the status bar for a folder in a container.
pub fn corner(wb: &Workbench, name: &str, path: &str) -> (String, String) {
    let shown = if container::open().is_some_and(|o| o.name == name) && !wb.containers.title.is_empty() { &wb.containers.title } else { name };
    (
        format!("$(remote) {}", crate::tf!("Contêiner: {shown}", "Container: {shown}")),
        crate::tf!("Os programas rodam no contêiner {name}, em {path}", "Programs run in the container {name}, in {path}"),
    )
}

fn accepted_file() -> PathBuf {
    rustide_config::paths::user_data_dir().join("conteineres.json")
}

fn answers() -> Value {
    std::fs::read_to_string(accepted_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or(json!({}))
}

/// Whether the person already said yes to this same configuration.
fn accepted(p: &Plan) -> bool {
    answers()[dev::folder_id(&p.folder)] == p.hash.as_str()
}

fn access_key(p: &Plan) -> String {
    format!("{}:features", dev::folder_id(&p.folder))
}

/// The access for the features that the person agreed to, with this same configuration.
fn allowed(p: &Plan) -> Vec<String> {
    let v = &answers()[access_key(p)];
    let list = v["reach"].as_array().filter(|_| v["hash"] == p.hash.as_str());
    list.into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

fn accept(p: &Plan) {
    let mut v = answers();
    v[dev::folder_id(&p.folder)] = json!(p.hash);
    if !p.allowed.is_empty() {
        v[access_key(p)] = json!({ "hash": p.hash, "reach": p.allowed });
    }
    let _ = std::fs::write(accepted_file(), v.to_string());
}

/// What is going to happen, for the person to decide.
fn summary(p: &Plan) -> String {
    let short = |f: &Path| f.strip_prefix(&p.folder).unwrap_or(f).to_string_lossy().replace('\\', "/");
    let mut t = vec![match &p.source {
        Source::Image(i) => {
            crate::tf!("Imagem: {i}. Se não estiver neste computador, é baixada da internet.", "Image: {i}. If it isn't on this computer, it is downloaded.")
        }
        Source::Build { file, .. } => {
            crate::tf!("Imagem feita com {}. O que ele pede é baixado da internet.", "Image built from {}. What it asks for is downloaded.", short(file))
        }
        Source::Compose { files, service, .. } => crate::tf!(
            "Serviços de {}, com a pasta em \"{service}\". As imagens são baixadas da internet.",
            "Services of {}, with the folder in \"{service}\". Images are downloaded.",
            files.iter().map(|f| short(f)).collect::<Vec<_>>().join(", ")
        ),
    }];
    let list = |title: &str, items: Vec<String>| {
        (!items.is_empty()).then(|| format!("{title}\n{}", items.iter().map(|i| format!("  {i}")).collect::<Vec<_>>().join("\n")))
    };
    t.extend(list(
        crate::i18n::t("Ferramentas que são instaladas nele, por programas que rodam dentro dele como administrador:"),
        p.features.iter().map(|f| f.id.clone()).collect(),
    ));
    t.extend(list(crate::i18n::t("Comandos que rodam dentro dele:"), p.create.iter().chain(&p.start).map(|c| c.text()).collect()));
    t.extend(list(crate::i18n::t("Acesso a mais neste computador:"), p.reach.clone()));
    t.extend(list(crate::i18n::t("Pedidos do arquivo que o editor não faz:"), p.ignored.clone()));
    t.push(crate::i18n::t("Ele vê e muda os arquivos desta pasta. Só abra projetos em que você confia.").into());
    t.join("\n\n")
}

impl Workbench {
    /// Only the person's own settings choose the program: a folder does not.
    pub fn container_setup(&self) {
        let own = self.settings.user.values.get("dev.containers.dockerPath").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty());
        container::set_program(own.map(PathBuf::from));
    }

    pub fn container_command(&mut self, cmd: &str, args: Option<&Value>) -> bool {
        match cmd {
            "remote-containers.openFolder" => {
                let picked = args.and_then(|a| a.as_str()).map(PathBuf::from);
                if let Some(f) = picked.or_else(|| rfd::FileDialog::new().set_title(crate::i18n::t("Pasta para abrir em um contêiner")).pick_folder()) {
                    self.container_ask(&f);
                }
            }
            "remote-containers.reopenInContainer" => match self.folder.clone() {
                Some(f) => self.container_ask(&f),
                None => {
                    self.container_command("remote-containers.openFolder", None);
                }
            },
            "remote-containers.reopenLocally" => match container::open() {
                Some(o) => {
                    self.container_leave(None);
                    self.container_told(&o.here);
                    self.open_folder(o.here);
                }
                None => self.status(crate::i18n::t("Esta pasta não está em um contêiner")),
            },
            "remote-containers.rebuildContainer" => {
                let Some(plan) = self.folder.clone().and_then(|f| self.container_plan(&f)) else { return true };
                self.dialog = Some(Dialog::Confirm {
                    title: crate::tf!("Refazer o contêiner de {}?", "Rebuild the container of {}?", self.short_name(&plan.folder)),
                    detail: format!(
                        "{}\n\n{}",
                        crate::i18n::t("O contêiner é apagado e feito de novo: o que você instalou dentro dele à mão se perde. A pasta do projeto fica."),
                        summary(&plan)
                    ),
                    action: "_container.rebuild".into(),
                    target: plan.folder.clone(),
                });
                self.containers.asked = Some(plan);
            }
            "remote-containers.attachToRunningContainer" => match args.and_then(|a| a.as_str()) {
                Some(n) => self.ssh_look(container::link(n), None),
                None => self.container_job(Want::List),
            },
            "remote-containers.openDevContainerFile" => match self.folder.as_deref().and_then(dev::find) {
                Some(f) => {
                    self.open_path(&f, None, false);
                }
                None => self.status(crate::i18n::t("Esta pasta não tem um devcontainer.json")),
            },
            "remote-containers.configureContainerFeatures" => {
                let Some(folder) = self.folder.clone() else {
                    self.status(crate::i18n::t("Esta pasta não tem um devcontainer.json"));
                    return true;
                };
                match args.and_then(|a| a.as_str()) {
                    Some(id) => self.container_add(&folder, id),
                    None if dev::find(&folder).is_none() => self.container_ask(&folder),
                    None => {
                        let item = |(name, id): &(&str, &str)| PickItem {
                            label: name.to_string(),
                            detail: id.to_string(),
                            action: Action::Run("remote-containers.configureContainerFeatures".into(), Some(json!(id))),
                        };
                        self.open_picker(crate::i18n::t("Escolha uma ferramenta para pôr no contêiner"), features::KNOWN.iter().map(item).collect());
                    }
                }
            }
            "_container.image" => {
                let arg = |k: &str| args.and_then(|a| a[k].as_str()).unwrap_or_default().to_string();
                let folder = PathBuf::from(arg("folder"));
                match dev::write_first(&folder, &arg("name"), &arg("image")) {
                    Ok(()) => self.container_ask(&folder),
                    Err(e) => {
                        self.notify(Severity::Error, &crate::tf!("Não deu para gravar o devcontainer.json: {e}", "Couldn't write devcontainer.json: {e}"))
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// The answer to a question, or the click on a notification of this module.
    pub fn container_answer(&mut self, action: &str) -> bool {
        match action {
            REOPEN => {
                self.container_command("remote-containers.reopenInContainer", None);
            }
            START => self.container_start_docker(),
            "_container.open" | "_container.rebuild" | "_container.allow" => {
                if let Some(p) = self.containers.asked.take() {
                    accept(&p);
                    self.container_job(Want::Open(Box::new(p), action.ends_with("rebuild")));
                }
            }
            _ => return false,
        }
        true
    }

    /// Writes a tool in the configuration, and asks to make the container with it.
    fn container_add(&mut self, folder: &Path, id: &str) {
        let Some(file) = dev::find(folder) else { return };
        if self.find_doc_by_path(&file).is_some_and(|d| self.docs[&d].is_dirty()) {
            self.notify(Severity::Info, crate::i18n::t("Salve o devcontainer.json antes de pôr uma ferramenta."));
            return;
        }
        let text = std::fs::read_to_string(&file).ok().and_then(|t| features::add(&t, id));
        let Some(text) = text else {
            self.notify(Severity::Error, crate::i18n::t("Não deu para mudar o devcontainer.json. Confira se ele tem algum erro."));
            return;
        };
        if let Err(e) = std::fs::write(&file, text) {
            self.notify(Severity::Error, &crate::tf!("Não deu para gravar o devcontainer.json: {e}", "Couldn't write devcontainer.json: {e}"));
            return;
        }
        self.reload_from_disk(&file);
        self.container_command("remote-containers.rebuildContainer", None);
    }

    fn short_name(&self, f: &Path) -> String {
        f.file_name().unwrap_or(f.as_os_str()).to_string_lossy().into_owned()
    }

    /// The configuration of a folder that can go in a container; tells why when there is none.
    fn container_plan(&mut self, folder: &Path) -> Option<Plan> {
        self.container_setup();
        let folder = &std::fs::canonicalize(folder).map(|p| rustide_git::strip_unc(&p)).unwrap_or(folder.into());
        if remote::place(folder).is_some_and(|at| !matches!(at.host, Host::Container(_))) {
            self.notify(
                Severity::Info,
                crate::i18n::t("Só pastas deste computador abrem em um contêiner. Esta fica no WSL, em outro computador ou já dentro de um."),
            );
            return None;
        }
        let file = dev::find(folder)?;
        match dev::read(folder, &file) {
            Ok(mut p) => {
                p.allowed = allowed(&p);
                Some(p)
            }
            Err(e) => {
                self.notify(Severity::Error, &crate::tf!("O devcontainer.json tem um erro: {e}", "devcontainer.json has an error: {e}"));
                self.open_path(&file, None, false);
                None
            }
        }
    }

    /// Starts opening a folder in its container: the first image, the question, or right away
    /// when the person already said yes to that configuration.
    fn container_ask(&mut self, folder: &Path) {
        if dev::find(folder).is_none() && remote::place(folder).is_none() {
            let item = |(name, image): (&str, &str)| PickItem {
                label: name.into(),
                detail: image.into(),
                action: Action::Run("_container.image".into(), Some(json!({ "folder": folder.to_string_lossy(), "name": name, "image": image }))),
            };
            let items = dev::images(folder).into_iter().map(item).collect();
            self.open_picker(crate::i18n::t("Escolha o que o contêiner deve ter (cria .devcontainer/devcontainer.json)"), items);
            return;
        }
        let Some(plan) = self.container_plan(folder) else { return };
        if accepted(&plan) {
            self.container_job(Want::Open(Box::new(plan), false));
            return;
        }
        self.dialog = Some(Dialog::Confirm {
            title: crate::tf!("Abrir {} em um contêiner?", "Open {} in a container?", self.short_name(&plan.folder)),
            detail: summary(&plan),
            action: "_container.open".into(),
            target: plan.folder.clone(),
        });
        self.containers.asked = Some(plan);
    }

    fn container_job(&mut self, want: Want) {
        if self.containers.job.is_some() {
            return;
        }
        self.container_setup();
        let title = match &want {
            Want::Open(p, false) => crate::tf!("Abrindo {} em um contêiner...", "Opening {} in a container...", self.short_name(&p.folder)),
            Want::Open(p, true) => crate::tf!("Refazendo o contêiner de {}...", "Rebuilding the container of {}...", self.short_name(&p.folder)),
            Want::List => crate::i18n::t("Procurando contêineres...").into(),
        };
        if let Want::Open(p, true) = &want {
            // Deleting it ends it: nothing else has to.
            self.containers.halt = None;
            if container::open().is_some_and(|o| o.here == p.folder) {
                self.container_leave(None);
                self.open_folder(p.folder.clone());
            }
        }
        self.container_run(title, want.clone(), move |say, stop| match want {
            Want::List => Msg::List(dev::running()),
            Want::Open(p, again) => {
                let r = if again && dev::made(&p) { dev::remove(&p) } else { Ok(()) };
                let r = r.and_then(|_| dev::up(&p, say, stop));
                if let Ok(u) = &r {
                    // The window only uses connections that are already open.
                    let _ = rustide_rpc::ssh::home(&container::link(&u.name));
                }
                Msg::Open(p, r)
            }
        });
    }

    fn container_run(&mut self, title: String, want: Want, f: impl FnOnce(&dyn Fn(&str), &AtomicBool) -> Msg + Send + 'static) {
        let (tx, rx) = channel();
        let stop: Arc<AtomicBool> = Default::default();
        let (ctx, end) = (self.ssh.ctx().clone(), stop.clone());
        std::thread::spawn(move || {
            let say = |l: &str| {
                let _ = tx.send(Msg::Line(l.to_string()));
                ctx.request_repaint();
            };
            let m = f(&say, &end);
            let _ = tx.send(m);
            ctx.request_repaint();
        });
        self.containers.job = Some(Job { title, line: String::new(), rx, stop, want });
    }

    fn container_start_docker(&mut self) {
        let Some(want) = self.containers.retry.clone().filter(|_| self.containers.job.is_none()) else { return };
        self.container_run(crate::i18n::t("Ligando o Docker...").into(), want, |_, _| Msg::Docker(dev::start_docker()));
    }

    fn container_failed(&mut self, want: Want, e: Error) {
        match e {
            Error::Stopped => {}
            Error::Missing => self.notify(
                Severity::Error,
                crate::i18n::t("O Docker não foi encontrado. Instale o Docker Desktop ou o Podman, ou indique o programa em \"dev.containers.dockerPath\"."),
            ),
            Error::Off => {
                self.notify(Severity::Error, crate::i18n::t("O Docker está instalado, mas desligado."));
                self.containers.retry = Some(want);
                if let Some(n) = self.notifications.last_mut().filter(|_| dev::can_start()) {
                    n.buttons = vec![crate::i18n::t("Ligar o Docker").to_string()];
                    n.reply = Some(json!(START));
                }
            }
            Error::NoFolder(p) => self.notify(
                Severity::Error,
                &crate::tf!(
                    "O contêiner ligou, mas a pasta {p} não existe dentro dele. Confira \"workspaceFolder\" e as pastas montadas na configuração.",
                    "The container started, but the folder {p} doesn't exist in it. Check \"workspaceFolder\" and the mounted folders in the configuration."
                ),
            ),
            Error::Feature(id, why) => self.notify(
                Severity::Error,
                &crate::tf!(
                    "Não deu para trazer a ferramenta \"{id}\" do devcontainer.json: {why}",
                    "Couldn't get the tool \"{id}\" of devcontainer.json: {why}"
                ),
            ),
            // Known only after they arrive, and nothing of them ran yet.
            Error::Reach(list) => {
                let Want::Open(mut p, _) = want else { return };
                p.allowed = list.clone();
                self.dialog = Some(Dialog::Confirm {
                    title: crate::i18n::t("Dar mais acesso a este computador?").into(),
                    detail: format!(
                        "{}\n{}\n\n{}",
                        crate::i18n::t("As ferramentas pedidas no devcontainer.json querem que o contêiner tenha:"),
                        list.iter().map(|r| format!("  {r}")).collect::<Vec<_>>().join("\n"),
                        crate::i18n::t(
                            "Com isso, um programa de dentro do contêiner pode alcançar mais do que a pasta do projeto. Só permita se você confia nelas."
                        )
                    ),
                    action: "_container.allow".into(),
                    target: p.folder.clone(),
                });
                self.containers.asked = Some(*p);
            }
            Error::Said(t) => self.notify(Severity::Error, &crate::tf!("O contêiner não abriu: {t}", "The container didn't open: {t}")),
        }
    }

    pub fn container_tick(&mut self) {
        let Some(j) = &mut self.containers.job else { return };
        let mut lines = Vec::new();
        let mut end = None;
        for m in j.rx.try_iter() {
            match m {
                Msg::Line(l) => {
                    j.line = l.clone();
                    lines.push(l);
                }
                m => end = Some(m),
            }
        }
        let channel = crate::i18n::t("Contêineres");
        lines.iter().for_each(|l| self.log(channel, l));
        let Some(end) = end else { return };
        let Some(job) = self.containers.job.take() else { return };
        let gone = job.stop.load(Ordering::Relaxed);
        match end {
            Msg::Line(_) => {}
            // Ready when nobody waits for it anymore: it does not stay on.
            Msg::Open(p, Ok(u)) if gone => {
                if u.started && p.stop {
                    dev::halt(&u.halt);
                }
            }
            _ if gone => {}
            Msg::Open(p, Ok(u)) => self.container_enter(&p, u),
            Msg::Open(_, Err(e)) | Msg::List(Err(e)) | Msg::Docker(Err(e)) => self.container_failed(job.want, e),
            Msg::Docker(Ok(())) => self.container_job(job.want),
            Msg::List(Ok(l)) if l.is_empty() => self.notify(Severity::Info, crate::i18n::t("Nenhum contêiner está rodando.")),
            Msg::List(Ok(l)) => {
                let item = |(n, image): (String, String)| PickItem {
                    detail: image,
                    action: Action::Run("remote-containers.attachToRunningContainer".into(), Some(json!(n))),
                    label: n,
                };
                self.open_picker(crate::i18n::t("Escolha o contêiner"), l.into_iter().map(item).collect());
            }
        }
    }

    fn container_enter(&mut self, p: &Plan, u: Up) {
        let other = self.folder.as_deref() != Some(p.folder.as_path());
        self.container_leave(None);
        self.containers.name = Some(u.name.clone());
        container::set_open(Some(container::Open { name: u.name, here: p.folder.clone(), there: u.workspace }));
        self.containers.title = p.title.clone();
        self.containers.halt = (u.started && p.stop).then_some(u.halt);
        self.container_told(&p.folder);
        self.container_fresh();
        if other {
            self.replace_folder(p.folder.clone());
        } else {
            self.open_folder(p.folder.clone());
        }
        for (cmd, why) in u.failed {
            let why = why.lines().last().unwrap_or_default().to_string();
            self.notify(
                Severity::Warning,
                &crate::tf!(
                    "Um comando da configuração falhou no contêiner: {cmd}\n{why}\nVeja tudo em Saída, no canal Contêineres.",
                    "A command of the configuration failed in the container: {cmd}\n{why}\nSee all of it in Output, in the Containers channel."
                ),
            );
        }
        if u.outdated {
            self.notify(
                Severity::Info,
                crate::i18n::t("A configuração mudou depois que este contêiner foi feito. Para usar a nova, rode \"Contêineres: refazer o contêiner\"."),
            );
        }
    }

    /// Servers and tests of one side do not serve the other. The terminals stay.
    fn container_fresh(&mut self) {
        self.lsp.shutdown_all();
        self.lsp = Default::default();
        self.testing.shutdown();
        self.testing = Default::default();
    }

    /// Lets the container go, unless `next` is the folder that is open in it.
    pub fn container_leave(&mut self, next: Option<&Path>) {
        let at = next.and_then(remote::place).and_then(|at| at.host.container().map(String::from));
        if let Some(o) = container::open().filter(|o| Some(o.here.as_path()) != next) {
            container::set_open(None);
            rustide_rpc::ssh::close(&container::link(&o.name));
            self.container_fresh();
            self.containers.title.clear();
        }
        // Still in use when the next folder is another one of the same container.
        if at.is_none() || at != self.containers.name {
            if let Some(h) = self.containers.halt.take() {
                dev::halt(&h);
            }
        }
    }

    fn container_told(&mut self, folder: &Path) {
        self.containers.told.insert(folder.into());
    }

    /// Says once that a folder has a configuration for a container.
    pub fn container_offer(&mut self, folder: &Path) {
        if self.screenshot.is_some() || remote::place(folder).is_some() || self.containers.told.contains(folder) || dev::find(folder).is_none() {
            return;
        }
        self.container_setup();
        self.container_told(folder);
        if container::program().is_none() {
            return;
        }
        self.notify(Severity::Info, crate::i18n::t("Esta pasta tem uma configuração de contêiner (devcontainer.json)."));
        if let Some(n) = self.notifications.last_mut() {
            n.buttons = vec![crate::i18n::t("Reabrir no contêiner").to_string()];
            n.reply = Some(json!(REOPEN));
        }
    }

    /// The pictures of the documents: `RUSTIDE_CONTAINER` is a folder with `contas.py`, its tests
    /// and a configuration.
    pub fn container_scene(&mut self, ask: bool) {
        let folder = PathBuf::from(std::env::var("RUSTIDE_CONTAINER").unwrap_or_default());
        self.open_folder(folder.clone());
        self.open_path(&folder.join("contas.py"), None, false);
        let Some(p) = self.container_plan(&folder) else { return };
        if !ask {
            accept(&p);
            self.containers.shot = Some((Instant::now(), 0));
        }
        self.container_ask(&folder);
    }

    /// Whether the picture has to wait.
    pub fn container_scene_tick(&mut self) -> bool {
        let Some((since, step)) = self.containers.shot else { return false };
        let wait = since.elapsed().as_secs();
        if step == 0 {
            if container::open().is_some() {
                self.run_in_terminal("python -m unittest; cat /etc/os-release | head -1", None);
                self.containers.shot = Some((Instant::now(), 1));
            }
            return wait < 120;
        }
        wait < 6
    }
}

/// The wait, over the window.
pub fn show(wb: &mut Workbench, ctx: &egui::Context) {
    let Some(j) = &wb.containers.job else { return };
    let (title, line) = (j.title.clone(), j.line.clone());
    let mut stop = false;
    super::ssh::card(wb, ctx, "container-job", egui::Align2::CENTER_CENTER, vec2(0.0, -60.0), 460.0, |ui| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(&title).color(wb.pal.fg));
        });
        if !line.is_empty() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(&line).monospace().size(12.0).color(wb.pal.desc)).truncate());
        }
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            stop = style::button(ui, crate::i18n::t("Cancelar"), false, None).named(crate::i18n::t("Cancelar")).clicked();
        });
    });
    if stop {
        if let Some(j) = &mut wb.containers.job {
            j.stop.store(true, Ordering::Relaxed);
            j.title = crate::i18n::t("Parando...").into();
        }
    }
}
