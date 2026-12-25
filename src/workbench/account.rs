//! The Open World account: the window to sign up and in, and the credit and codes on the page of
//! providers.
//! What it says to the panel is in `rustide_ai::account`.

use super::a11y::{self, Named};
use super::providers::enter_pressed;
use super::style::{self, Palette};
use super::{chrome, icons, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Margin, Rect, RichText, Sense, Stroke, StrokeKind};
use rustide_ai::account::{self, Coin, Credit, Door, Entered, Lasts, New, Plan, Plans, Problem, Session};
use rustide_ai::{keys, Provider, Service};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod plans;

/// The panel takes few questions, so the credit is not asked again before this.
const FRESH: Duration = Duration::from_secs(60);

enum Told {
    Door(Result<Door, Problem>),
    /// An address for the browser; the answer comes later.
    Open(String),
    MailSent(Result<(), Problem>),
    Entered(Result<Entered, Problem>),
    Credit(Result<Credit, Problem>, Option<Plans>),
    /// The plan asked for and what came of it.
    Subscribed(Plan, Result<Option<Plans>, Problem>),
    Redeemed(Result<i64, Problem>),
}

#[derive(Default)]
pub struct Form {
    /// The window is open.
    pub open: bool,
    door: Option<Door>,
    looking: Option<Receiver<Told>>,
    /// Making an account, and not signing in.
    new: bool,
    /// The name of the account or the e-mail.
    pub name: String,
    pub password: String,
    pub mail_code: String,
    /// The e-mail the code went to.
    sent_to: String,
    pub accept: bool,
    pub code: String,
    /// Pasting a key made on the site, on the page.
    by_key: bool,
    signed: String,
    session: Option<Session>,
    pub credit: Option<Credit>,
    sale: Vec<Plan>,
    /// The plans can be bought. Off, they are only announced: "Em breve".
    pub on_sale: bool,
    /// The plan waiting for the person to confirm.
    confirm: Option<i64>,
    /// The window of the plans is open.
    pub plans: bool,
    /// Signing in to see the plans.
    then_plans: bool,
    /// Made up, for pictures.
    example: bool,
    asked: Option<Instant>,
    job: Option<Receiver<Told>>,
    /// Waiting for the browser; set, it gives up.
    browser: Option<Arc<AtomicBool>>,
    error: String,
    good: String,
}

/// The sign-ins of the browser the window has a mark for.
fn every_social() -> Vec<(String, String)> {
    [("google", "Google"), ("github", "GitHub"), ("gitlab", "GitLab")].map(|(id, name)| (id.into(), name.into())).into()
}

impl Form {
    #[cfg(test)]
    pub fn error_text(&self) -> &str {
        &self.error
    }

    /// The window with everything, for pictures of the editor.
    pub fn show_example(&mut self) {
        self.open = true;
        self.new = true;
        self.door = Some(Door { email: true, social: every_social(), ..Default::default() });
    }

    /// Lets go of the sign-in of the browser: what it answers later goes nowhere.
    fn drop_browser(&mut self) {
        if let Some(c) = self.browser.take() {
            c.store(true, Ordering::Relaxed);
            self.job = None;
        }
    }

    fn fail(&mut self, p: Problem) {
        let t = crate::i18n::t;
        self.good.clear();
        self.error = match p {
            Problem::Wrong => t("Nome ou senha não conferem.").into(),
            Problem::Taken => t("Esse nome já tem dono. Escolha outro, ou entre se a conta for sua.").into(),
            Problem::OnSite => t("Esta conta pede um passo que só o site tem. Entre por lá, crie uma chave e use aqui em Tenho uma chave.").into(),
            Problem::Closed => t("O Open World não está aceitando contas novas agora.").into(),
            Problem::NoCodes => t("O Open World ainda não está aceitando códigos.").into(),
            Problem::BadCode => t("O código não foi aceito. Confira se copiou inteiro e se ele ainda não foi usado.").into(),
            Problem::BadMailCode => t("O código do e-mail não confere ou já venceu. Confira ou peça outro.").into(),
            Problem::MailTaken => t("Esse e-mail já tem uma conta. Entre com ela.").into(),
            Problem::Cancelled => t("O login foi cancelado.").into(),
            Problem::NoAnswer => t("O login não terminou. Tente de novo.").into(),
            Problem::NoCredit => t("O seu crédito não é suficiente para este plano.").into(),
            Problem::PlanClosed => t("Este plano não está mais disponível para a sua conta.").into(),
            Problem::Unsure => {
                t("A resposta não chegou, e o plano pode ter sido assinado. Antes de tentar de novo, saia da conta e entre outra vez para ver.").into()
            }
            Problem::Session => {
                self.session = None;
                t("A entrada venceu. Entre de novo.").into()
            }
            Problem::TooMany => t("Muitas tentativas seguidas. Espere alguns minutos.").into(),
            Problem::Unreachable(e) => crate::tf!("O Open World não respondeu. ({e})", "Open World didn't answer. ({e})"),
            Problem::Said(e) => e,
        };
    }

    fn clean(&mut self) {
        self.error.clear();
        self.good.clear();
    }
}

/// "US$ 1,50" or "R$ 1,50"; less than a cent is "< R$ 0,01", so it does not look like nothing.
fn money(coin: &Coin, units: i64) -> String {
    let v = coin.amount(units);
    let (less, v) = if v > 0.0 && v < 0.01 { ("< ", 0.01) } else { ("", v) };
    let s = format!("{v:.2}");
    let shown = match (coin.reais.is_some(), crate::i18n::is_english()) {
        (true, true) => format!("R${s}"),
        (false, true) => format!("${s}"),
        (true, false) => format!("R$ {}", s.replace('.', ",")),
        (false, false) => format!("US$ {}", s.replace('.', ",")),
    };
    format!("{less}{shown}")
}

fn service() -> &'static Service {
    rustide_ai::service(account::ID).expect("in the list")
}

impl Workbench {
    /// Where the panel is. Only the person's own settings count: a folder does not choose where
    /// a password goes.
    pub fn account_panel(&self) -> String {
        let own = self.settings.user.values.get("ai.openworld.url").and_then(|v| v.as_str()).unwrap_or("").trim();
        if own.is_empty() { account::PANEL } else { own }.trim_end_matches('/').to_string()
    }

    /// Opens the window to sign in or up, in the middle of the editor.
    pub fn account_open(&mut self, new: bool) {
        let nowhere = self.account_panel().is_empty();
        let form = &mut self.providers.account;
        form.open = true;
        form.new = new;
        form.by_key = false;
        form.door = None;
        form.clean();
        if nowhere {
            // The window shows all the same; what is pressed in it says there is no server yet.
            form.door = Some(Door { email: true, social: every_social(), ..Default::default() });
        } else {
            self.account_look();
        }
    }

    /// Says there is no server to talk to, when there is none.
    fn account_nowhere(&mut self) -> bool {
        let nowhere = self.account_panel().is_empty();
        if nowhere {
            self.providers.account.clean();
            self.providers.account.error = crate::i18n::t("O servidor das contas ainda não está no ar. Tente mais tarde.").into();
        }
        nowhere
    }

    fn account_look(&mut self) {
        let url = self.account_panel();
        self.providers.account.looking = Some(self.account_job(move |_| Told::Door(account::door(&url))));
    }

    fn account_close(&mut self) {
        let form = &mut self.providers.account;
        form.drop_browser();
        form.open = false;
        form.then_plans = false;
        form.password.clear();
        form.clean();
    }

    fn account_job(&self, job: impl FnOnce(&Sender<Told>) -> Told + Send + 'static) -> Receiver<Told> {
        let (tx, rx) = channel();
        let ctx = self.chat.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job(&tx));
            ctx.request_repaint();
        });
        rx
    }

    fn account_ask(&mut self, job: impl FnOnce(&Sender<Told>) -> Told + Send + 'static) {
        if self.providers.account.job.is_none() {
            self.providers.account.clean();
            self.providers.account.job = Some(self.account_job(job));
        }
    }

    fn account_social(&mut self, login: String) {
        if self.providers.account.job.is_some() || self.account_nowhere() {
            return;
        }
        let t = crate::i18n::t;
        let (url, ctx, cancel) = (self.account_panel(), self.chat.ctx.clone(), Arc::new(AtomicBool::new(false)));
        self.providers.account.browser = Some(cancel.clone());
        let says = [t("Pronto! Volte ao Open RustIDE."), t("O login foi cancelado."), t("Pode fechar esta aba.")];
        self.account_ask(move |tx| {
            Told::Entered(account::enter_social(&url, &login, &cancel, says, |u| {
                let _ = tx.send(Told::Open(u));
                ctx.request_repaint();
            }))
        });
    }

    fn account_mail_code(&mut self) {
        let url = self.account_panel();
        let form = &mut self.providers.account;
        let to = form.name.trim().to_string();
        form.sent_to.clone_from(&to);
        self.account_ask(move |_| Told::MailSent(account::send_code(&url, &to)));
    }

    fn account_enter(&mut self) {
        if self.account_nowhere() {
            return;
        }
        let t = crate::i18n::t;
        let url = self.account_panel();
        let form = &mut self.providers.account;
        let Some(d) = form.door.clone().filter(|_| form.job.is_none()) else { return };
        form.clean();
        let (name, password, new) = (form.name.trim().to_string(), form.password.clone(), form.new);
        let mail = new && d.email;
        let (at, dot) = (name.find('@'), name.rfind('.'));
        let wrong = if mail && !(at > Some(0) && dot > at && !name.contains(char::is_whitespace)) {
            t("Escreva o seu e-mail, como voce@exemplo.com.")
        } else if name.is_empty() || password.is_empty() {
            t("Preencha todos os campos.")
        } else if new && !mail && name.chars().count() > account::NAME_MAX {
            t("O nome pode ter até 20 letras.")
        } else if new && password.chars().count() < account::PASSWORD_MIN {
            t("A senha precisa ter pelo menos 8 letras ou números.")
        } else if new && (d.terms || d.privacy) && !form.accept {
            t("Para criar a conta, leia e aceite os termos.")
        } else if mail && form.sent_to == name && form.mail_code.trim().is_empty() {
            t("Escreva o código que chegou no e-mail.")
        } else {
            ""
        };
        if !wrong.is_empty() {
            form.error = wrong.into();
            return;
        }
        if mail && form.sent_to != name {
            return self.account_mail_code();
        }
        let extra = new.then(|| New { email: name.clone(), code: form.mail_code.clone() });
        self.account_ask(move |_| Told::Entered(account::enter(&url, &name, &password, extra)));
    }

    fn account_redeem(&mut self) {
        let url = self.account_panel();
        let form = &self.providers.account;
        let (Some(session), code) = (form.session.clone(), form.code.trim().to_string()) else { return };
        if !code.is_empty() {
            self.account_ask(move |_| Told::Redeemed(account::redeem(&url, &session, &code)));
        }
    }

    fn account_refresh(&mut self) {
        // The key goes only to the address it came from.
        let Some(url) = self.chat.prefs.urls.get(account::ID).cloned() else { return };
        self.providers.account.asked = Some(Instant::now());
        let session = self.providers.account.session.clone();
        self.account_ask(move |_| match keys::find(service()) {
            Some((k, _)) => {
                let credit = account::credit(&url, &k);
                let plans = match (&credit, &session) {
                    (Ok(c), Some(s)) => account::plans(&url, s, &c.coin).ok(),
                    _ => None,
                };
                Told::Credit(credit, plans)
            }
            None => Told::Credit(Err(Problem::Session), None),
        });
    }

    fn account_subscribe(&mut self, plan: Plan) {
        let url = self.account_panel();
        let form = &mut self.providers.account;
        let (Some(session), Some(c)) = (form.session.clone(), form.credit) else { return };
        form.confirm = None;
        self.account_ask(move |_| {
            let got = account::subscribe(&url, &session, plan.id, &c.coin);
            Told::Subscribed(plan, got)
        });
    }

    fn account_plans(&mut self, plans: Option<Plans>) {
        let Some(new) = plans else { return };
        self.providers.account.sale = new.sale;
        self.chat.prefs.subs = new.mine;
        self.chat.save_prefs();
    }

    /// Forgets the account on this computer.
    fn account_leave(&mut self) {
        self.provider_forget(service());
        self.chat.prefs.urls.remove(account::ID);
        self.chat.prefs.subs.clear();
        self.chat.save_prefs();
        self.providers.account = Form::default();
    }

    pub fn account_tick(&mut self) {
        let form = &mut self.providers.account;
        match form.looking.as_ref().map(|rx| rx.try_recv()) {
            None | Some(Err(TryRecvError::Empty)) => {}
            Some(r) => {
                form.looking = None;
                match r {
                    Ok(Told::Door(Ok(d))) => form.door = Some(d),
                    Ok(Told::Door(Err(p))) => form.fail(p),
                    _ => form.fail(Problem::Unreachable("?".into())),
                }
            }
        }
        let told = match form.job.as_ref().map(|rx| rx.try_recv()) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(Told::Open(url))) => return self.chat.ctx.open_url(egui::OpenUrl::new_tab(url)),
            Some(r) => r,
        };
        form.job = None;
        form.browser = None;
        match told {
            Ok(Told::Door(_) | Told::Open(_)) => {}
            Ok(Told::MailSent(Ok(()))) => {
                let to = &form.sent_to;
                form.good = crate::tf!(
                    "Mandamos um código para {to}. Olhe também no spam. Se não chegar, talvez esse e-mail já tenha conta.",
                    "We sent a code to {to}. Check the spam too. If it doesn't come, that e-mail may already have an account."
                );
            }
            Ok(Told::MailSent(Err(p))) => {
                form.sent_to.clear();
                form.fail(p);
            }
            Ok(Told::Entered(Ok(e))) => {
                if let Err(e) = keys::set(service(), &e.key.0) {
                    form.error = crate::tf!("O cofre de senhas do sistema não guardou a chave: {e}", "The system's password vault didn't keep the key: {e}");
                    return;
                }
                *form = Form {
                    on_sale: form.on_sale,
                    plans: form.then_plans,
                    signed: e.name,
                    session: Some(e.session),
                    credit: Some(e.credit),
                    asked: Some(Instant::now()),
                    ..Default::default()
                };
                self.account_plans(Some(e.plans.unwrap_or_default()));
                let url = account::api_url(&self.account_panel());
                self.providers.keys.insert(account::ID, keys::From::Vault);
                self.chat.prefs.urls.insert(account::ID.into(), url.clone());
                self.chat.save_prefs();
                self.providers.url = url;
                self.providers.key.clear();
                self.provider_connect(service());
            }
            Ok(Told::Redeemed(Ok(units))) => {
                form.code.clear();
                if let Some(c) = &mut form.credit {
                    c.left += units;
                    let added = money(&c.coin, units);
                    form.good = crate::tf!("Código aceito: {added} a mais.", "Code accepted: {added} added.");
                }
            }
            Ok(Told::Credit(Ok(c), plans)) => {
                form.credit = Some(c);
                self.account_plans(plans);
            }
            Ok(Told::Subscribed(plan, Ok(plans))) => {
                if let Some(c) = &mut form.credit {
                    c.left -= plan.price;
                }
                let name = plan.name;
                form.good = crate::tf!("Pronto! Você assinou o plano {name}.", "Done! You are on the {name} plan.");
                self.account_plans(plans);
            }
            Ok(Told::Entered(Err(p)) | Told::Credit(Err(p), _) | Told::Subscribed(_, Err(p)) | Told::Redeemed(Err(p))) => form.fail(p),
            Err(_) => form.fail(Problem::Unreachable("?".into())),
        }
    }
}

/// Everything of the account above the list of models. Tells whether to show the field for a key.
pub fn show(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) -> bool {
    let t = crate::i18n::t;
    let panel = wb.account_panel();
    let signed = wb.providers.keys.contains_key(account::ID);
    if !signed {
        ui.label(RichText::new(t("Uma conta só, com crédito para usar modelos na nuvem. O editor continua grátis e funciona sem ela.")).color(pal.fg));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if style::button(ui, t("Criar conta"), true, None).clicked() {
                wb.account_open(true);
            }
            if style::button(ui, t("Já tenho conta"), false, None).clicked() {
                wb.account_open(false);
            }
        });
        if !wb.providers.account.on_sale && !wb.providers.account.by_key {
            ui.label(RichText::new(t("Assinaturas: em breve")).color(pal.desc));
        }
    } else {
        let stale = wb.providers.account.asked.is_none_or(|a| a.elapsed() > FRESH);
        if wb.providers.account.credit.is_none() && wb.providers.account.asked.is_none() {
            wb.account_refresh();
        }
        let form = &wb.providers.account;
        let who = if form.signed.is_empty() {
            t("Conta conectada neste computador.").to_string()
        } else {
            let name = &form.signed;
            crate::tf!("Você entrou como {name}.", "Signed in as {name}.")
        };
        ui.label(RichText::new(who).color(pal.desc));
        plans::summary(wb, ui, pal);
        let busy = form.job.is_some();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if wb.providers.account.on_sale && style::button(ui, t("Ver planos"), true, None).clicked() && !busy {
                wb.plans_open();
            }
            if style::button(ui, t("Resgatar código"), false, None).clicked() && !busy {
                wb.plans_open();
            }
            if !busy && stale && style::button(ui, t("Atualizar crédito"), false, None).clicked() {
                wb.account_refresh();
            }
            if !busy && style::button(ui, t("Sair da conta"), false, None).clicked() {
                wb.account_leave();
            }
        });
    }
    let form = &wb.providers.account;
    // What the window says stays in it.
    if !form.open && !form.plans {
        if form.job.is_some() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0).color(pal.desc));
                ui.label(RichText::new(t("Conectando...")).color(pal.desc));
            });
        }
        if !form.error.is_empty() {
            ui.label(RichText::new(&form.error).color(pal.error));
        }
        if !form.good.is_empty() {
            ui.label(RichText::new(&form.good).color(pal.git_added));
        }
    }
    if signed || form.by_key {
        ui.hyperlink_to(RichText::new(t("Abrir a conta no site")).color(pal.link), panel);
    }
    !signed && wb.providers.account.by_key
}

/// The window to sign in or up, in the middle of the editor.
pub fn window(wb: &mut Workbench, ctx: &egui::Context) {
    if !wb.providers.account.open {
        return;
    }
    let pal = wb.pal.clone();
    let frame = egui::Frame::new()
        .fill(pal.widget_bg)
        .stroke(Stroke::new(1.0_f32, pal.widget_border))
        .corner_radius(12)
        .shadow(egui::Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(96) })
        .inner_margin(Margin { left: 32, right: 32, top: 16, bottom: 24 });
    let shown = egui::Modal::new(egui::Id::new("account-window")).backdrop_color(Color32::from_black_alpha(128)).frame(frame).show(ctx, |ui| {
        ui.set_width(364.0);
        // Without the least height, it keeps the size it had with the spinner alone.
        let room = ctx.screen_rect().height() - 90.0;
        egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| inside(wb, ui, &pal)).inner
    });
    if shown.inner || shown.should_close() {
        wb.account_close();
    }
}

/// The X at the top of a window. Tells whether it was clicked.
fn close_button(ui: &mut egui::Ui, pal: &Palette, id: &str) -> bool {
    let t = crate::i18n::t;
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let x = Rect::from_center_size(pos2(bar.max.x - 11.0, bar.center().y), vec2(22.0, 22.0));
    let resp = ui.interact(x, egui::Id::new(id), Sense::click()).on_hover_text(t("Fechar (Esc)")).named(t("Fechar (Esc)"));
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(x, style::RADIUS_SMALL, pal.surface);
    }
    icons::paint_named(ui.painter(), x.shrink(3.0), "close", pal.icon_fg);
    resp.clicked()
}

/// Tells whether to close it.
fn inside(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) -> bool {
    let t = crate::i18n::t;
    let site = wb.account_panel();
    let again = wb.providers.keys.contains_key(account::ID);
    let new = wb.providers.account.new;
    let close = close_button(ui, pal, "account-close");
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
        chrome::paint_mark(ui.painter(), r);
        ui.add_space(10.0);
        ui.label(RichText::new(if new { t("Crie sua conta") } else { t("Entre na sua conta") }).font(style::semibold(22.0)).color(pal.fg));
        let sub = if again {
            t("Para assinar ou resgatar um código, entre de novo.")
        } else {
            t("Modelos grandes na nuvem, com crédito.\nO editor continua grátis.")
        };
        ui.label(RichText::new(sub).color(pal.desc));
    });
    ui.add_space(14.0);

    let Some(d) = wb.providers.account.door.clone() else {
        if wb.providers.account.looking.is_some() {
            ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(20.0).color(pal.desc)));
        } else {
            message(ui, &wb.providers.account.error, pal.error);
            if wide(ui, pal, t("Tentar de novo"), None, true, true) {
                wb.providers.account.clean();
                wb.account_look();
            }
        }
        return close;
    };
    if wb.providers.account.browser.is_some() {
        ui.vertical_centered(|ui| {
            ui.add(egui::Spinner::new().size(24.0).color(pal.accent));
            ui.add_space(8.0);
            ui.label(RichText::new(t("Termine de entrar no navegador")).font(style::semibold(15.0)).color(pal.fg));
            ui.label(RichText::new(t("Depois é só voltar para cá.")).color(pal.desc));
        });
        ui.add_space(14.0);
        if wide(ui, pal, t("Cancelar"), None, false, true) {
            wb.providers.account.drop_browser();
        }
        return close;
    }

    let idle = wb.providers.account.job.is_none();
    let terms = d.terms || d.privacy;
    for (id, name) in &d.social {
        if wide(ui, pal, &crate::tf!("Continuar com {name}", "Continue with {name}"), Some(id), false, idle) {
            if new && terms && !wb.providers.account.accept {
                wb.providers.account.error = t("Para criar a conta, leia e aceite os termos.").into();
            } else {
                wb.account_social(id.clone());
            }
        }
    }
    if !d.social.is_empty() {
        divider(ui, pal, if d.email { t("ou com e-mail") } else { t("ou") });
    }

    let form = &mut wb.providers.account;
    let (mut go, mut resend) = (false, false);
    let blocked = if d.on_site {
        t("Esta conta pede um passo que só o site tem. Entre por lá, crie uma chave e use aqui em Tenho uma chave.")
    } else if new && d.closed {
        t("O Open World não está aceitando contas novas agora.")
    } else {
        ""
    };
    if blocked.is_empty() {
        let (label, hint) = match (d.email, new) {
            (true, true) => (t("E-mail"), "voce@exemplo.com"),
            (true, false) => (t("E-mail ou nome da conta"), "voce@exemplo.com"),
            _ => (t("Nome da conta"), t("Até 20 letras")),
        };
        go |= field(ui, pal, "account-name", label, &mut form.name, hint, false);
        go |= field(ui, pal, "account-password", t("Senha"), &mut form.password, if new { t("8 letras ou mais") } else { "" }, true);
        if new && d.email && !form.sent_to.is_empty() && form.sent_to == form.name.trim() {
            go |= field(ui, pal, "account-mail-code", t("Código que chegou no e-mail"), &mut form.mail_code, "", false);
            resend = ui.link(RichText::new(t("Mandar outro código")).color(pal.link)).clicked();
        }
    } else {
        message(ui, blocked, pal.warning);
    }
    if new && terms {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            style::checkbox(ui, pal, &mut form.accept, t("Li e aceito"));
            let page = |ui: &mut egui::Ui, text: &str, path: &str| ui.hyperlink_to(RichText::new(text).color(pal.link), format!("{site}{path}"));
            if d.terms {
                page(ui, t("os termos de uso"), "/user-agreement");
            }
            if d.terms && d.privacy {
                ui.label(t("e"));
            }
            if d.privacy {
                page(ui, t("a política de privacidade"), "/privacy-policy");
            }
        });
    } else if terms && !again && !d.social.is_empty() {
        // Who comes from Google or GitHub for the first time makes the account right there.
        ui.label(
            RichText::new(t("Primeira vez com Google ou GitHub? Use Criar uma, aqui embaixo, para ver os termos.")).size(style::LABEL_FONT).color(pal.desc),
        );
    }
    if !form.error.is_empty() {
        message(ui, &form.error, pal.error);
    } else if !form.good.is_empty() {
        message(ui, &form.good, pal.git_added);
    }
    ui.add_space(2.0);
    if !blocked.is_empty() {
        if wide(ui, pal, t("Abrir o site"), None, true, true) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(&site));
        }
    } else {
        let text = match (idle, new) {
            (false, _) => t("Um instante…"),
            (_, true) => t("Criar conta"),
            _ => t("Entrar"),
        };
        go |= wide(ui, pal, text, None, true, idle);
    }
    ui.add_space(6.0);
    let mut by_key = false;
    ui.vertical_centered(|ui| {
        let link = |ui: &mut egui::Ui, text: &str| ui.link(RichText::new(text).color(pal.link)).clicked();
        if !again && link(ui, if new { t("Já tem conta? Entrar") } else { t("Ainda não tem conta? Criar uma") }) {
            form.new = !new;
            form.clean();
        }
        if d.email && !new && !site.is_empty() {
            ui.hyperlink_to(RichText::new(t("Esqueci a senha")).color(pal.link), format!("{site}/forgot-password"));
        }
        by_key = !again && !site.is_empty() && link(ui, t("Tenho uma chave"));
        ui.add_space(2.0);
        ui.label(RichText::new(t("A senha vai só para o Open World e não fica guardada neste PC.")).size(style::LABEL_FONT).color(pal.desc));
    });
    if by_key {
        // The page has the field, as for any other service.
        wb.providers.account.by_key = true;
        return true;
    }
    if resend && idle {
        wb.account_mail_code();
    } else if go {
        wb.account_enter();
    }
    close
}

/// A button as wide as the window, with the mark of who does the sign-in.
fn wide(ui: &mut egui::Ui, pal: &Palette, text: &str, mark: Option<&str>, main: bool, enabled: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    let hot = enabled && resp.hovered();
    let (fg, bg) = match (main, hot) {
        (true, false) => (pal.button_fg, pal.button_bg),
        (true, true) => (pal.button_fg, pal.button_hover),
        (false, false) => (pal.button2_fg, pal.button2_bg),
        (false, true) => (pal.button2_fg, pal.button2_hover),
    };
    let dim = if enabled { 1.0 } else { 0.55 };
    let line = if resp.has_focus() {
        pal.focus
    } else if main {
        bg
    } else {
        pal.button2_border
    };
    let p = ui.painter();
    p.rect(r, style::RADIUS_MEDIUM, bg.gamma_multiply(dim), Stroke::new(1.0_f32, line), StrokeKind::Inside);
    p.text(r.center(), Align2::CENTER_CENTER, text, style::semibold(14.0), fg.gamma_multiply(dim));
    let at = Rect::from_center_size(pos2(r.min.x + 24.0, r.center().y), vec2(18.0, 18.0));
    match mark {
        Some("google") => {
            icons::paint_svg(p, at, "login:google", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/providers/google.svg")));
        }
        Some("gitlab") => {
            icons::paint_svg(p, at, "login:gitlab", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/providers/gitlab.svg")));
        }
        // Of one colour only, the one of the text.
        Some("github") => {
            let svg = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/providers/github.svg"));
            let ink = format!("#{:02x}{:02x}{:02x}", fg.r(), fg.g(), fg.b());
            icons::paint_svg(p, at, &format!("login:github:{ink}"), svg.replace("#fff", &ink).as_bytes());
        }
        Some(_) => {
            icons::paint_named(p, at, "globe", fg);
        }
        None => {}
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn divider(ui: &mut egui::Ui, pal: &Palette, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(style::LABEL_FONT), pal.desc);
    let (half, line) = (g.size().x / 2.0 + 12.0, Stroke::new(1.0_f32, pal.widget_border));
    ui.painter().hline(r.min.x..=r.center().x - half, r.center().y, line);
    ui.painter().hline(r.center().x + half..=r.max.x, r.center().y, line);
    ui.painter().galley(r.center() - g.size() / 2.0, g, pal.desc);
}

/// A field with its name above. Tells whether Enter was pressed in it.
fn field(ui: &mut egui::Ui, pal: &Palette, id: &str, name: &str, text: &mut String, hint: &str, hidden: bool) -> bool {
    ui.label(RichText::new(name).font(style::semibold(style::UI_FONT)).color(pal.fg));
    let r = ui.add_sized(
        vec2(ui.available_width(), 34.0),
        egui::TextEdit::singleline(text)
            .id(egui::Id::new(id))
            .password(hidden)
            .margin(Margin::symmetric(10, 8))
            .vertical_align(egui::Align::Center)
            .background_color(pal.input_bg)
            .text_color(pal.input_fg)
            .hint_text(RichText::new(hint).color(pal.placeholder)),
    );
    let shown = if hidden { "•".repeat(text.chars().count()) } else { text.clone() };
    a11y::text_field(&r, name, &shown);
    ui.add_space(4.0);
    enter_pressed(ui, &r)
}

fn message(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new().fill(color.gamma_multiply(0.12)).corner_radius(style::RADIUS_MEDIUM).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_is_readable() {
        let _l = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut coin = Coin { per_dollar: 500_000.0, reais: None };
        assert_eq!(money(&coin, 750_000), "US$ 1,50");
        assert_eq!(money(&coin, 4), "< US$ 0,01");
        assert_eq!(money(&coin, 0), "US$ 0,00");
        coin.reais = Some(5.5);
        assert_eq!(money(&coin, 500_000), "R$ 5,50");
    }
}
