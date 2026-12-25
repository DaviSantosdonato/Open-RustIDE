//! "Choose your provider": the programs already installed and the services reached with the
//! person's own key. Keys go to the system's vault and to the service, and nowhere else.

use super::a11y;
use super::icons;
use super::style::{self, Palette};
use super::{Action, Severity, Tab, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind};
use rustide_ai::{keys, open_llms, Failure, Key, Model, Provider, Service, SERVICES};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};

/// Models shown at once; the search finds the others.
const SHOWN: usize = 200;

type Found = BTreeMap<&'static str, keys::From>;

enum Job {
    Keys(Receiver<Found>),
    /// The models of a service. `keep`: the key was typed now, to keep if it works.
    Models {
        service: &'static Service,
        keep: bool,
        rx: Receiver<Result<Vec<Model>, Failure>>,
    },
}

#[derive(Default)]
pub struct Page {
    query: String,
    /// The one being set up.
    pub open: Option<Provider>,
    pub key: String,
    pub url: String,
    model_query: String,
    pub keys: Found,
    asked: bool,
    jobs: Vec<Job>,
    error: String,
    pub account: super::account::Form,
    /// A picture for the README: nothing is read or asked.
    example: bool,
}

impl Page {
    /// For screenshots: no look at the person's keys.
    #[cfg(test)]
    pub fn error_text(&self) -> &str {
        &self.error
    }

    pub fn show_example(&mut self) {
        self.example = true;
        self.asked = true;
    }

    fn connecting(&self, s: &Service) -> bool {
        self.jobs.iter().any(|j| matches!(j, Job::Models { service, .. } if service.id == s.id))
    }
}

pub fn name_of(p: Provider) -> &'static str {
    if p.id() == "custom" {
        crate::i18n::t("Outro endereço")
    } else {
        p.name()
    }
}

fn about(p: Provider) -> &'static str {
    let t = crate::i18n::t;
    match p.id() {
        "claude" => t("Usa a sua conta do Claude"),
        "codex" => t("Usa a sua conta do ChatGPT"),
        "openworld" => t("Uma conta com crédito para a nuvem"),
        "openrouter" => t("Uma chave só para centenas de modelos"),
        "anthropic" => t("Os modelos Claude, direto da Anthropic"),
        "openai" => t("Os modelos GPT, direto da OpenAI"),
        "gemini" => t("Os modelos Gemini, do Google"),
        "xai" => t("Os modelos Grok, da xAI"),
        "deepseek" => t("Os modelos da DeepSeek"),
        "mistral" => t("Os modelos da Mistral"),
        "qwen" => t("Os modelos Qwen, da Alibaba"),
        "moonshot" => t("Os modelos Kimi, da Moonshot"),
        "zai" => t("Os modelos GLM, da Z.ai"),
        "minimax" => t("Os modelos da MiniMax"),
        "openllms" => t("Do mesmo projeto do editor: roda no processador, sem chave"),
        "ollama" | "lmstudio" => t("Modelos que rodam neste computador, sem chave"),
        "vercel" | "huggingface" => t("Uma chave para modelos de várias empresas"),
        "custom" => t("Compatível com a API da OpenAI"),
        _ => t("Modelos abertos, no servidor deles"),
    }
}

/// The brand's own logo, in its own colors (see assets/icons/LICENSES.md).
fn logo_svg(id: &str) -> Option<&'static [u8]> {
    macro_rules! svg {
        ($n:literal) => {
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/providers/", $n, ".svg"))
        };
    }
    Some(match id {
        "anthropic" => svg!("anthropic"),
        "cerebras" => svg!("cerebras"),
        "claude" => svg!("claude"),
        "codex" => svg!("codex"),
        "deepinfra" => svg!("deepinfra"),
        "deepseek" => svg!("deepseek"),
        "fireworks" => svg!("fireworks"),
        "gemini" => svg!("gemini"),
        "groq" => svg!("groq"),
        "huggingface" => svg!("huggingface"),
        "lmstudio" => svg!("lmstudio"),
        "minimax" => svg!("minimax"),
        "mistral" => svg!("mistral"),
        "moonshot" => svg!("moonshot"),
        "novita" => svg!("novita"),
        "ollama" => svg!("ollama"),
        "openllms" => svg!("openllms"),
        "openai" => svg!("openai"),
        "openrouter" => svg!("openrouter"),
        "openworld" => svg!("openworld"),
        "qwen" => svg!("qwen"),
        "sambanova" => svg!("sambanova"),
        "together" => svg!("together"),
        "vercel" => svg!("vercel"),
        "xai" => svg!("xai"),
        "zai" => svg!("zai"),
        _ => return None,
    })
}

/// The provider's logo on a tile. The tile does not follow the theme: some brands' colors
/// would vanish on a dark background and others on a light one.
pub fn logo(p: &egui::Painter, r: Rect, provider: Provider, pal: &Palette) {
    let id = provider.id();
    let round = r.height() * 0.2;
    let Some(svg) = logo_svg(id) else {
        p.rect_filled(r, round, pal.surface);
        icons::paint_named(p, Rect::from_center_size(r.center(), r.size() * 0.5), "globe", pal.fg);
        return;
    };
    // Lime is only readable on black.
    let tile = match id {
        "openrouter" => Color32::BLACK,
        "openworld" => Color32::from_rgb(0x1b, 0x1f, 0x27),
        _ => Color32::WHITE,
    };
    p.rect(r, round, tile, Stroke::new(1.0_f32, pal.card_border), StrokeKind::Outside);
    icons::paint_svg(p, Rect::from_center_size(r.center(), r.size() * 0.68), &format!("provider:{id}"), svg);
}

impl Workbench {
    /// Opens the page, at one provider when it is told.
    pub fn providers_open(&mut self, p: Option<Provider>) {
        self.chat.load();
        self.provider_pick(p);
        self.show_tab(Tab::Providers, false);
    }

    fn provider_pick(&mut self, p: Option<Provider>) {
        let page = &mut self.providers;
        page.open = p;
        page.error.clear();
        page.key.clear();
        page.model_query.clear();
        page.url = p.map(|p| self.chat.prefs.urls.get(p.id()).cloned().unwrap_or_default()).unwrap_or_default();
    }

    /// Checks the key and address with the service, by asking for its models.
    pub fn provider_connect(&mut self, s: &'static Service) {
        let program = self.assistant_program(Provider::Api(s)).unwrap_or_default();
        let page = &mut self.providers;
        if page.connecting(s) || page.example {
            return;
        }
        page.error.clear();
        let typed = page.key.trim().to_string();
        let url = page.url.trim().to_string();
        let real = if url.is_empty() { s.url } else { &url };
        if !rustide_ai::safe_url(real) {
            page.error = crate::i18n::t("O endereço precisa começar com https:// (ou ser deste computador).").into();
            return;
        }
        let (tx, rx) = channel();
        let ctx = self.chat.ctx.clone();
        let keep = !typed.is_empty();
        let address = url.clone();
        std::thread::spawn(move || {
            let key = if keep { Some(Key(typed)) } else { keys::find(s).map(|(k, _)| k) };
            let list = match key {
                None if !s.local && s.id != "custom" => Err(Failure::Login),
                _ if s.id == open_llms::ID => rustide_ai::open_llms_models(&program, &address).map(|l| l.into_iter().map(local_model).collect()),
                k => rustide_ai::models(s, &address, &k.unwrap_or_default()),
            };
            let _ = tx.send(list);
            ctx.request_repaint();
        });
        page.jobs.push(Job::Models { service: s, keep, rx });
    }

    fn provider_connected(&mut self, s: &'static Service, keep: bool, list: Result<Vec<Model>, Failure>) {
        let t = crate::i18n::t;
        let here = self.providers.open == Some(Provider::Api(s));
        match list {
            Ok(l) => {
                // A key that did not work is not kept.
                if keep && here {
                    // Writing to the vault takes a moment at most, and the person just asked for it.
                    if let Err(e) = keys::set(s, &self.providers.key) {
                        self.providers.error =
                            crate::tf!("O cofre de senhas do sistema não guardou a chave: {e}", "The system's password vault didn't keep the key: {e}");
                        return;
                    }
                    self.providers.key.clear();
                    self.providers.keys.insert(s.id, keys::From::Vault);
                }
                if here {
                    let url = self.providers.url.trim().trim_end_matches('/').to_string();
                    if url.is_empty() {
                        self.chat.prefs.urls.remove(s.id);
                    } else {
                        self.chat.prefs.urls.insert(s.id.into(), url);
                    }
                }
                self.chat.prefs.models.insert(s.id.into(), l);
                self.chat.save_prefs();
                self.chat.drop_agent(Provider::Api(s));
            }
            Err(f) if here => {
                self.providers.error = match f {
                    Failure::Login => t("A chave não foi aceita. Confira se copiou inteira e se ela ainda vale.").into(),
                    Failure::Said(e) if e == open_llms::MISSING => t("O Open-LLMs não foi encontrado neste computador. Baixe e tente de novo.").into(),
                    Failure::Said(e) if s.local => crate::tf!("{} não respondeu. Ele está aberto? ({e})", "{} didn't answer. Is it running? ({e})", s.name),
                    Failure::Said(e) => e,
                }
            }
            Err(_) => {}
        }
    }

    pub fn provider_forget(&mut self, s: &'static Service) {
        if let Err(e) = keys::remove(s) {
            self.notify(Severity::Error, &crate::tf!("Não deu para apagar a chave: {e}", "Couldn't remove the key: {e}"));
            return;
        }
        self.providers.keys.remove(s.id);
        self.providers.asked = false;
        self.chat.prefs.models.remove(s.id);
        self.chat.prefs.model.remove(s.id);
        self.chat.save_prefs();
        self.chat.drop_agent(Provider::Api(s));
        self.suggest.stop();
        self.status(crate::i18n::t("Chave apagada deste computador."));
    }

    pub fn providers_tick(&mut self) {
        self.account_tick();
        let mut models = Vec::new();
        let page = &mut self.providers;
        let keys = &mut page.keys;
        page.jobs.retain(|j| match j {
            Job::Keys(rx) => match rx.try_recv() {
                Ok(k) => {
                    *keys = k;
                    false
                }
                Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
            },
            Job::Models { service, keep, rx } => match rx.try_recv() {
                Ok(l) => {
                    models.push((*service, *keep, l));
                    false
                }
                Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
            },
        });
        for (s, keep, l) in models {
            self.provider_connected(s, keep, l);
        }
    }

    /// Whether a provider is ready to use.
    fn provider_ready(&self, p: Provider) -> bool {
        match p {
            Provider::Api(s) if s.local || s.id == "custom" => self.chat.prefs.models.contains_key(s.id),
            Provider::Api(s) => self.providers.keys.contains_key(s.id),
            p => !self.providers.example && self.assistant_program(p).is_some(),
        }
    }
}

pub fn show(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    wb.chat.load();
    if !std::mem::replace(&mut wb.providers.asked, true) {
        let (tx, rx) = channel();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let _ = tx.send(SERVICES.iter().filter_map(|s| Some((s.id, keys::find(s)?.1))).collect());
            ctx.request_repaint();
        });
        wb.providers.jobs.push(Job::Keys(rx));
    }
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    let w = (rect.width() - 64.0).clamp(240.0, 980.0);
    let inner = Rect::from_min_size(pos2(rect.center().x - w / 2.0, rect.min.y), vec2(w, rect.height()));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(rect);
    let salt = wb.providers.open.map_or("all", |p| p.id());
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(("providers", salt)).show(&mut child, |ui| {
        ui.add_space(28.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        match wb.providers.open {
            Some(p) => one(wb, ui, &pal, p),
            None => all(wb, ui, &pal, w),
        }
        ui.add_space(32.0);
    });
}

fn all(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette, w: f32) {
    let t = crate::i18n::t;
    ui.label(RichText::new(t("Escolha seu provedor")).size(26.0).color(pal.fg));
    let text =
        t("De onde vêm as respostas da IA no chat, nas edições e nas sugestões. O que você escreve e os arquivos que a IA lê vão para o provedor escolhido.");
    ui.label(RichText::new(text).size(style::UI_FONT).color(pal.desc));
    ui.add_space(4.0);
    style::input(ui, &mut wb.providers.query, t("Buscar provedor"), egui::Id::new("providers-search"), w.min(420.0), &mut []);
    let q = wb.providers.query.trim().to_lowercase();
    let fits = |p: &Provider| q.is_empty() || name_of(*p).to_lowercase().contains(&q) || about(*p).to_lowercase().contains(&q);
    let mut pick = None;
    let groups: [(&str, Vec<Provider>); 3] = [
        (t("Com a conta que você já tem"), Provider::INSTALLED.to_vec()),
        (t("Com a sua chave"), SERVICES.iter().filter(|s| !s.local).map(Provider::Api).collect()),
        (t("Neste computador"), SERVICES.iter().filter(|s| s.local).map(Provider::Api).collect()),
    ];
    let mut any = false;
    for (title, list) in groups {
        let list: Vec<Provider> = list.into_iter().filter(fits).collect();
        if list.is_empty() {
            continue;
        }
        any = true;
        ui.add_space(12.0);
        ui.label(RichText::new(title).font(style::semibold(15.0)).color(pal.fg));
        let gap = 10.0;
        let cols = ((w + gap) / (280.0 + gap)).floor().max(1.0);
        let cw = (w - gap * (cols - 1.0)) / cols;
        for row in list.chunks(cols as usize) {
            let (r, _) = ui.allocate_exact_size(vec2(w, 62.0), Sense::hover());
            for (i, p) in row.iter().enumerate() {
                let c = Rect::from_min_size(pos2(r.min.x + i as f32 * (cw + gap), r.min.y), vec2(cw, r.height()));
                if card(wb, ui, pal, c, *p) {
                    pick = Some(*p);
                }
            }
        }
    }
    if !any {
        ui.label(RichText::new(t("Nenhum provedor com esse nome.")).color(pal.desc));
    }
    if pick.is_some() {
        wb.provider_pick(pick);
    }
}

fn card(wb: &Workbench, ui: &mut egui::Ui, pal: &Palette, r: Rect, p: Provider) -> bool {
    let t = crate::i18n::t;
    let soon = super::account::soon(wb, p);
    let mut resp = ui.interact(r, ui.id().with(("provider", p.id())), if soon { Sense::hover() } else { Sense::click() });
    if !soon {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let using = !soon && !wb.providers.example && wb.chat.prefs.provider == p;
    let ready = !soon && wb.provider_ready(p);
    let state = match (soon, using) {
        (true, _) => t("Em breve"),
        (_, true) => t("Em uso"),
        _ => t("Pronto"),
    };
    let kind = if soon { egui::WidgetType::Label } else { egui::WidgetType::Button };
    a11y::name(&resp, kind, if soon || using || ready { format!("{}, {state}", name_of(p)) } else { name_of(p).into() });
    let hot = !soon && (resp.hovered() || resp.has_focus());
    let edge = if using || resp.has_focus() { pal.focus } else { pal.card_border };
    ui.painter().rect(
        r,
        style::RADIUS_MEDIUM,
        if hot { style::over(pal.list_hover, pal.widget_bg) } else { pal.widget_bg },
        Stroke::new(1.0_f32, edge),
        StrokeKind::Inside,
    );
    logo(ui.painter(), Rect::from_min_size(pos2(r.min.x + 12.0, r.center().y - 18.0), vec2(36.0, 36.0)), p, pal);
    let mut right = r.max.x - 10.0;
    if soon || using || ready {
        let c = match (soon, using) {
            (true, _) => pal.desc,
            (_, true) => pal.link,
            _ => pal.git_added,
        };
        let g = ui.painter().text(pos2(right, r.min.y + 21.0), Align2::RIGHT_CENTER, state, FontId::proportional(style::SMALL_FONT), c);
        right = g.min.x - 6.0;
    }
    let line = |text: &str, y: f32, right: f32, font: FontId, c: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, c);
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - r.min.x - 58.0).max(20.0));
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(r.min.x + 58.0, y - g.size().y / 2.0), g, c);
    };
    line(name_of(p), r.min.y + 21.0, right, style::semibold(14.0), pal.fg);
    line(about(p), r.min.y + 41.0, r.max.x - 10.0, FontId::proportional(style::LABEL_FONT), pal.desc);
    resp.on_hover_text(about(p)).clicked()
}

fn one(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette, p: Provider) {
    let t = crate::i18n::t;
    let mut back = false;
    let (r, resp) = ui.allocate_exact_size(vec2(190.0, 24.0), Sense::click());
    a11y::name(&resp, egui::WidgetType::Button, t("Todos os provedores"));
    icons::paint_named(ui.painter(), Rect::from_center_size(pos2(r.min.x + 8.0, r.center().y), vec2(16.0, 16.0)), "arrow-left", pal.link);
    let g =
        ui.painter().text(pos2(r.min.x + 22.0, r.center().y), Align2::LEFT_CENTER, t("Todos os provedores"), FontId::proportional(style::UI_FONT), pal.link);
    if resp.hovered() || resp.has_focus() {
        ui.painter().hline(g.x_range(), g.max.y, Stroke::new(1.0_f32, pal.link));
    }
    back |= resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    ui.add_space(8.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    logo(ui.painter(), Rect::from_min_size(r.min, vec2(48.0, 48.0)), p, pal);
    ui.painter().text(pos2(r.min.x + 62.0, r.min.y + 15.0), Align2::LEFT_CENTER, name_of(p), style::semibold(20.0), pal.fg);
    ui.painter().text(pos2(r.min.x + 62.0, r.min.y + 37.0), Align2::LEFT_CENTER, about(p), FontId::proportional(style::UI_FONT), pal.desc);
    ui.add_space(8.0);
    match p {
        Provider::Api(s) => service(wb, ui, pal, s),
        _ => installed(wb, ui, pal, p),
    }
    if back {
        wb.provider_pick(None);
    }
}

/// A model of Open-LLMs, with what using it takes.
fn local_model(m: open_llms::Local) -> Model {
    let t = crate::i18n::t;
    let size = format!("{:.1}", m.size_gb);
    let size = if crate::i18n::is_english() { size } else { size.replace('.', ",") };
    let mut detail = if m.downloaded {
        crate::tf!("baixado, {size} GB", "downloaded, {size} GB")
    } else {
        crate::tf!("baixa {size} GB na primeira mensagem", "downloads {size} GB on the first message")
    };
    match m.fit {
        0 => {}
        1 => detail.push_str(&format!(" · {}", t("apertado para a memória deste computador"))),
        _ => detail.push_str(&format!(" · {}", t("não cabe na memória deste computador"))),
    }
    Model { id: m.id, name: m.name, detail }
}

/// Starts using a provider and goes to the chat.
fn using(wb: &mut Workbench, p: Provider, model: Option<String>) {
    wb.chat_set_model(p, model);
    wb.suggest.stop();
    wb.chat_open();
}

fn installed(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette, p: Provider) {
    let t = crate::i18n::t;
    let name = p.name();
    if wb.assistant_program(p).is_none() {
        ui.label(RichText::new(crate::tf!("O {name} não foi encontrado neste computador.", "{name} was not found on this computer.")).color(pal.fg));
        ui.hyperlink_to(RichText::new(t("Como instalar")).color(pal.link), super::chat_view::install_page(p));
        return;
    }
    ui.label(
        RichText::new(crate::tf!(
            "O {name} está instalado. O uso conta no limite da sua conta.",
            "{name} is installed. Use counts toward your account's limit."
        ))
        .color(pal.fg),
    );
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if style::button(ui, &crate::tf!("Usar o {name}", "Use {name}"), true, None).clicked() {
            let m = wb.chat.prefs.model.get(p.id()).cloned();
            using(wb, p, m);
        }
        if style::button(ui, t("Entrar pelo terminal"), false, None).clicked() {
            let m = wb.chat.prefs.model.get(p.id()).cloned();
            wb.chat_set_model(p, m);
            wb.actions.push(Action::Run("chat.signIn".into(), None));
        }
    });
}

fn service(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette, s: &'static Service) {
    let t = crate::i18n::t;
    let w = ui.available_width().min(560.0);
    let label = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).font(style::semibold(style::UI_FONT)).color(pal.fg));
    let small = |ui: &mut egui::Ui, text: &str| ui.label(RichText::new(text).size(style::LABEL_FONT).color(pal.desc));
    let mut connect = false;
    let account = s.id == rustide_ai::account::ID;
    let by_key = account && super::account::show(wb, ui, pal);
    if by_key {
        wb.providers.url = rustide_ai::account::api_url(&wb.account_panel());
    }
    if s.local || s.id == "custom" {
        label(ui, t("Endereço"));
        let hint = if s.url.is_empty() { "https://" } else { s.url };
        let r = style::input(ui, &mut wb.providers.url, hint, egui::Id::new("provider-url"), w, &mut []);
        connect |= enter_pressed(ui, &r);
    }
    let from = wb.providers.keys.get(s.id).copied();
    if !s.local && (!account || by_key) {
        label(ui, t("Chave"));
        let hint = match from {
            Some(_) => t("Cole outra chave para trocar"),
            None if s.id == "custom" => t("Cole a chave, se o serviço pedir uma"),
            None => t("Cole a sua chave aqui"),
        };
        let r = secret(ui, pal, "provider-key", t("Chave"), &mut wb.providers.key, hint, w);
        connect |= enter_pressed(ui, &r);
        match from {
            Some(keys::From::Vault) => small(ui, t("Há uma chave guardada no cofre de senhas do sistema.")),
            Some(keys::From::Env) => small(ui, &crate::tf!("Usando a chave da variável {}.", "Using the key in the {} variable.", s.env)),
            None => small(ui, t("A chave fica no cofre de senhas do sistema e só é enviada ao próprio serviço. O uso é cobrado na sua conta de lá.")),
        };
    }
    if !s.page.is_empty() {
        let text = if s.local { crate::tf!("Baixar o {}", "Download {}", s.name) } else { t("Pegar uma chave").into() };
        ui.hyperlink_to(RichText::new(text).color(pal.link), s.page);
    }
    if s.id == open_llms::ID {
        small(ui, t("O editor abre o Open-LLMs sozinho, sem janela, e o fecha junto. Escreva um endereço só se ele já estiver rodando em outro."));
        let found = !wb.providers.example && wb.assistant_program(Provider::Api(s)).is_none();
        if let Some(p) = found.then(open_llms::downloaded).flatten() {
            if style::button(ui, t("Usar o que está em Downloads"), true, None).on_hover_text(p.to_string_lossy()).clicked() {
                match wb.settings.set_user("ai.openllms.path", p.to_string_lossy().into()) {
                    Ok(()) => connect = true,
                    Err(e) => wb.providers.error = e.to_string(),
                }
            }
        }
    }
    let busy = wb.providers.connecting(s);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if busy {
            ui.add(egui::Spinner::new().size(14.0).color(pal.desc));
            ui.label(RichText::new(t("Conectando...")).color(pal.desc));
            return;
        }
        let known = wb.chat.prefs.models.contains_key(s.id) && wb.providers.key.is_empty();
        if account && !by_key && from.is_none() {
            return;
        }
        connect |= style::button(ui, if known { t("Atualizar modelos") } else { t("Conectar") }, !known, None).clicked();
        if from == Some(keys::From::Vault) && !account && style::button(ui, t("Apagar a chave"), false, None).clicked() {
            wb.provider_forget(s);
        }
    });
    if !wb.providers.error.is_empty() {
        ui.label(RichText::new(&wb.providers.error).color(pal.error));
    }
    if connect {
        wb.provider_connect(s);
    }
    let Some(list) = wb.chat.prefs.models.get(s.id) else { return };
    ui.add_space(12.0);
    label(ui, t("Escolha o modelo"));
    if list.is_empty() {
        small(ui, t("O serviço não informou nenhum modelo que sirva para programar. Se souber o nome de um, escreva abaixo."));
    }
    style::input(ui, &mut wb.providers.model_query, t("Buscar modelo, ou escrever o nome dele"), egui::Id::new("provider-model"), w, &mut []);
    let q = wb.providers.model_query.trim().to_string();
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
    let found: Vec<&Model> = list.iter().filter(|m| words.iter().all(|x| m.id.to_lowercase().contains(x) || m.name.to_lowercase().contains(x))).collect();
    let now = wb.chat.prefs.model.get(s.id);
    let mut chosen = None;
    for m in found.iter().take(SHOWN) {
        if model_row(ui, pal, m, now == Some(&m.id)) {
            chosen = Some(m.id.clone());
        }
    }
    if found.len() > SHOWN {
        small(ui, &crate::tf!("E mais {}: escreva parte do nome para achar.", "And {} more: type part of the name to find them.", found.len() - SHOWN));
    }
    if found.is_empty() && !q.is_empty() && !q.contains(' ') {
        let m = Model { name: crate::tf!("Usar \"{q}\"", "Use \"{q}\""), id: q.clone(), detail: String::new() };
        if model_row(ui, pal, &m, false) {
            chosen = Some(q);
        }
    }
    if let Some(m) = chosen {
        using(wb, Provider::Api(s), Some(m));
    }
}

fn model_row(ui: &mut egui::Ui, pal: &Palette, m: &Model, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    a11y::name(&resp, egui::WidgetType::Button, &m.name);
    if on || resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, style::RADIUS_SMALL, if on { pal.surface } else { pal.list_hover });
    }
    if on {
        icons::paint_named(ui.painter(), Rect::from_center_size(pos2(r.min.x + 14.0, r.center().y), vec2(16.0, 16.0)), "check", pal.link);
    }
    let g = ui.painter().text(pos2(r.min.x + 28.0, r.center().y), Align2::LEFT_CENTER, &m.name, FontId::proportional(style::UI_FONT), pal.fg);
    let p = ui.painter().with_clip_rect(r);
    p.text(pos2(g.max.x + 12.0, r.center().y), Align2::LEFT_CENTER, &m.detail, FontId::proportional(style::LABEL_FONT), pal.desc);
    resp.clicked()
}

/// A field whose text does not show on screen nor to a screen reader.
pub fn secret(ui: &mut egui::Ui, pal: &Palette, id: &str, name: &str, text: &mut String, hint: &str, w: f32) -> egui::Response {
    let r = ui.add_sized(
        vec2(w, 26.0),
        egui::TextEdit::singleline(text)
            .id(egui::Id::new(id))
            .password(true)
            .margin(egui::Margin::symmetric(7, 4))
            .vertical_align(egui::Align::Center)
            .background_color(pal.input_bg)
            .text_color(pal.input_fg)
            .hint_text(RichText::new(hint).color(pal.placeholder)),
    );
    let dots = "•".repeat(text.chars().count());
    a11y::text_field(&r, name, &dots);
    r
}

pub fn enter_pressed(ui: &egui::Ui, r: &egui::Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_has_a_name_and_a_description() {
        for p in Provider::all() {
            assert!(!name_of(p).is_empty() && !about(p).is_empty(), "{}", p.id());
        }
    }

    #[test]
    fn every_provider_has_a_logo_that_draws() {
        for p in Provider::all().filter(|p| p.id() != "custom") {
            let svg = logo_svg(p.id()).unwrap_or_else(|| panic!("no logo for {}", p.id()));
            let img = icons::rasterize_svg(svg, 48).unwrap_or_else(|| panic!("bad logo of {}", p.id()));
            let inked = img.pixels.iter().filter(|c| c.a() > 128).count();
            assert!(inked > 48 * 48 / 12, "{} is almost empty: {inked}", p.id());
        }
    }
}
