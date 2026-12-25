//! The window of the plans, and the plan and credit at a glance.
use super::*;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{CornerRadius, Vec2};
use rustide_ai::account::Sub;
use style::semibold as strong;

fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// The colors of the drawing.
struct Look {
    card: Color32,
    best: Color32,
    line: Color32,
    line_best: Color32,
    text: Color32,
    soft: Color32,
    faint: Color32,
    blue: Color32,
    blue_back: Color32,
    ok: Color32,
    ok_back: Color32,
}

/// A plan, with its texts ready.
struct Card {
    name: String,
    /// "R$ 39,90": the sign is small, next to the number.
    price: String,
    per: String,
    /// The tag, and whether it is the person's plan.
    tag: Option<(String, bool)>,
    points: Vec<String>,
    /// A line above the button.
    note: String,
    best: bool,
    buy: Buy,
}

enum Buy {
    Offer(String),
    /// Waiting for the person to confirm.
    Sure(String, String),
    /// Not enough credit.
    Short(String),
}

#[derive(PartialEq)]
enum Pressed {
    Main,
    Cancel,
}

const CARD: Vec2 = vec2(236.0, 330.0);
const GAP: f32 = 14.0;

fn put(ui: &egui::Ui, at: egui::Pos2, text: &str, font: FontId, color: Color32) -> Rect {
    ui.painter().text(at, Align2::LEFT_TOP, text, font, color)
}

/// Code letters, spaced capitals.
fn caps(ui: &egui::Ui, at: egui::Pos2, text: &str, size: f32, color: Color32) -> Rect {
    let mut job = LayoutJob::default();
    let format = TextFormat { font_id: mono(size), color, extra_letter_spacing: 0.8, ..Default::default() };
    job.append(&text.to_uppercase(), 0.0, format);
    let g = ui.painter().layout_job(job);
    let r = Rect::from_min_size(at, g.size());
    ui.painter().galley(at, g, color);
    r
}

fn card(ui: &mut egui::Ui, look: &Look, r: Rect, c: &Card, id: i64, idle: bool) -> Option<Pressed> {
    let p = ui.painter().clone();
    let (fill, line) = if c.best { (look.best, look.line_best) } else { (look.card, look.line) };
    p.rect(r, CornerRadius::same(12), fill, Stroke::new(1.0_f32, line), StrokeKind::Inside);
    let q = r.shrink2(vec2(20.0, 22.0));
    caps(ui, q.min, &c.name, 12.5, if c.best { look.text } else { look.soft });
    if let Some((tag, mine)) = &c.tag {
        let (ink, back) = if *mine { (look.ok, look.ok_back) } else { (look.blue, look.blue_back) };
        let g = p.layout_no_wrap(tag.clone(), strong(11.0), ink);
        let b = Rect::from_min_size(pos2(q.right() - g.size().x - 14.0, q.top() - 3.0), g.size() + vec2(14.0, 7.0));
        p.rect_filled(b, CornerRadius::same(6), back);
        p.galley(b.center() - g.size() / 2.0, g, ink);
    }

    // The price is what shows the most.
    let (sign, number) = c.price.split_once(' ').unwrap_or(("", &c.price));
    let top = q.top() + 34.0;
    let x = if sign.is_empty() { q.left() } else { put(ui, pos2(q.left(), top + 6.0), sign, mono(15.0), look.soft).right() + 7.0 };
    let mut size = 40.0;
    while size > 22.0 && x + p.layout_no_wrap(number.into(), mono(size), look.text).size().x > q.right() {
        size -= 2.0;
    }
    let n = put(ui, pos2(x, top), number, mono(size), look.text);
    let per = put(ui, pos2(q.left(), n.bottom() + 2.0), &c.per, mono(12.0), look.faint);

    let mut y = per.bottom() + 20.0;
    for t in &c.points {
        let g = p.layout(t.clone(), FontId::proportional(13.5), look.soft, q.width() - 18.0);
        let m = pos2(q.left() + 4.0, y + 9.0);
        if c.best {
            let s = Stroke::new(1.3_f32, look.blue);
            p.line_segment([m - vec2(4.0, 0.0), m + vec2(4.0, 0.0)], s);
            p.line_segment([m - vec2(0.0, 4.0), m + vec2(0.0, 4.0)], s);
        } else {
            p.rect_filled(Rect::from_center_size(m, vec2(5.0, 5.0)), CornerRadius::ZERO, look.blue);
        }
        let h = g.size().y;
        p.galley(pos2(q.left() + 18.0, y), g, look.soft);
        y += h + 9.0;
    }

    let b = Rect::from_min_max(pos2(q.left(), q.bottom() - 40.0), q.max);
    if !c.note.is_empty() {
        p.text(pos2(q.center().x, b.top() - 8.0), Align2::CENTER_BOTTOM, &c.note, FontId::proportional(12.0), look.soft);
    }
    match &c.buy {
        Buy::Offer(t) => big(ui, look, b, (id, 0), t, c.best, idle).clicked().then_some(Pressed::Main),
        Buy::Short(t) => {
            big(ui, look, b, (id, 0), t, false, false);
            None
        }
        Buy::Sure(yes, no) => {
            let cut = b.left() + b.width() * 0.6;
            let (l, r) = (Rect::from_min_max(b.min, pos2(cut - 4.0, b.max.y)), Rect::from_min_max(pos2(cut + 4.0, b.min.y), b.max));
            let yes = big(ui, look, l, (id, 1), yes, true, idle).clicked();
            let no = big(ui, look, r, (id, 2), no, false, idle).clicked();
            yes.then_some(Pressed::Main).or(no.then_some(Pressed::Cancel))
        }
    }
}

/// The button from side to side; the main one is filled.
fn big(ui: &mut egui::Ui, look: &Look, r: Rect, id: (i64, u8), text: &str, main: bool, on: bool) -> egui::Response {
    let sense = if on { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(r, ui.id().with(("plan", id)), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, text));
    let hot = ui.ctx().animate_bool_with_time(resp.id.with("hot"), on && (resp.hovered() || resp.has_focus()), 0.15);
    let p = ui.painter();
    let round = CornerRadius::same(6);
    let ink = if main {
        p.rect_filled(r, round, look.text.gamma_multiply(1.0 - 0.14 * hot));
        look.card
    } else {
        p.rect_filled(r, round, look.text.gamma_multiply(0.08 * hot));
        p.rect_stroke(r, round, Stroke::new(1.0_f32, look.line_best), StrokeKind::Inside);
        if on {
            look.text
        } else {
            look.faint
        }
    };
    let mut size = 13.0;
    while size > 9.0 && p.layout_no_wrap(text.into(), mono(size), ink).size().x > r.width() - 10.0 {
        size -= 0.5;
    }
    p.text(r.center() + vec2(0.0, 1.5), Align2::CENTER_CENTER, text, mono(size), ink);
    if on {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// The plans side by side, or stacked when there is no room.
fn cards(ui: &mut egui::Ui, look: &Look, list: &[(i64, Card)], idle: bool) -> Option<(i64, Pressed)> {
    let w = ui.available_width();
    let cols = (((w + GAP) / (CARD.x + GAP)) as usize).clamp(1, list.len().max(1));
    let each = ((w - GAP * (cols - 1) as f32) / cols as f32).min(360.0);
    let mut hit = None;
    for row in list.chunks(cols) {
        let (r, _) = ui.allocate_exact_size(vec2(w, CARD.y), Sense::hover());
        let used = each * row.len() as f32 + GAP * (row.len() - 1) as f32;
        for (i, (id, c)) in row.iter().enumerate() {
            let at = pos2(r.left() + (w - used) / 2.0 + i as f32 * (each + GAP), r.top());
            if let Some(k) = card(ui, look, Rect::from_min_size(at, vec2(each, CARD.y)), c, *id, idle) {
                hit = Some((*id, k));
            }
        }
        ui.add_space(GAP);
    }
    hit
}

/// The promises, in one line when it fits.
fn checks(ui: &mut egui::Ui, look: &Look, texts: &[&str]) {
    let font = FontId::proportional(13.0);
    let p = ui.painter().clone();
    let all: Vec<_> = texts.iter().map(|t| p.layout_no_wrap(t.to_string(), font.clone(), look.soft)).collect();
    let (mark, gap) = (18.0, 22.0);
    let one_line: f32 = all.iter().map(|g| g.size().x + mark).sum::<f32>() + gap * (all.len() - 1) as f32;
    let w = ui.available_width();
    let rows = if one_line <= w { vec![all] } else { all.into_iter().map(|g| vec![g]).collect() };
    for row in rows {
        let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
        let used: f32 = row.iter().map(|g| g.size().x + mark).sum::<f32>() + gap * (row.len() - 1) as f32;
        let mut x = r.center().x - used / 2.0;
        for g in row {
            let (y, s) = (r.center().y, Stroke::new(1.4_f32, look.blue));
            p.line_segment([pos2(x, y), pos2(x + 3.5, y + 3.5)], s);
            p.line_segment([pos2(x + 3.5, y + 3.5), pos2(x + 10.0, y - 4.0)], s);
            let gw = g.size().x;
            p.galley(pos2(x + mark, y - g.size().y / 2.0), g, look.soft);
            x += mark + gw + gap;
        }
    }
}

struct Tile<'a> {
    label: &'a str,
    value: String,
    /// Small, to the right of the value.
    side: String,
    /// What is left, from 0 to 1.
    bar: Option<f32>,
    line: String,
}

/// The plan and the credit, side by side.
fn tiles(ui: &mut egui::Ui, look: &Look, list: [Tile; 2]) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 108.0), Sense::hover());
    let each = (w - 12.0) / 2.0;
    for (i, tile) in list.into_iter().enumerate() {
        let t = Rect::from_min_size(pos2(r.left() + i as f32 * (each + 12.0), r.top()), vec2(each, r.height()));
        // A screen reader reads the whole tile.
        let resp = ui.interact(t, ui.id().with(("tile", i)), Sense::hover());
        let said = [format!("{}: {}", tile.label, tile.value), tile.line.clone(), tile.side.clone()];
        let said = said.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &said));
        ui.painter().rect(t, CornerRadius::same(10), look.card, Stroke::new(1.0_f32, look.line), StrokeKind::Inside);
        let q = t.shrink2(vec2(16.0, 14.0));
        let p = ui.painter().with_clip_rect(q);
        caps(ui, q.min, tile.label, 11.0, look.faint);
        let side = p.text(pos2(q.right(), q.top() + 43.0), Align2::RIGHT_BOTTOM, &tile.side, FontId::proportional(12.5), look.soft);
        p.with_clip_rect(Rect::from_min_max(q.min, pos2(side.left() - 6.0, q.bottom()))).text(
            pos2(q.left(), q.top() + 20.0),
            Align2::LEFT_TOP,
            &tile.value,
            mono(23.0),
            look.text,
        );
        let mut size = 12.5;
        while size > 9.5 && p.layout_no_wrap(tile.line.clone(), FontId::proportional(size), look.soft).size().x > q.width() {
            size -= 0.5;
        }
        p.text(q.left_bottom(), Align2::LEFT_BOTTOM, &tile.line, FontId::proportional(size), look.soft);
        if let Some(left) = tile.bar {
            let b = Rect::from_min_size(pos2(q.left(), q.bottom() - 24.0), vec2(q.width(), 4.0));
            p.rect_filled(b, 2.0, look.line_best);
            p.rect_filled(Rect::from_min_size(b.min, vec2(b.width() * left.clamp(0.0, 1.0), 4.0)), 2.0, look.blue);
        }
    }
}

/// How many per cent the use goes over the price.
fn more(price: i64, amount: i64) -> Option<i64> {
    let n = (amount.checked_mul(100)? / price.max(1)) - 100;
    (amount > 0 && price > 0 && n > 0).then_some(n)
}

fn look(pal: &Palette) -> Look {
    let mix = |top: Color32, k: f32| style::over(top.gamma_multiply(k), pal.editor_bg);
    Look {
        card: pal.editor_bg,
        best: mix(pal.fg, 0.08),
        line: mix(pal.fg, 0.13),
        line_best: mix(pal.fg, 0.25),
        text: if pal.dark { Color32::from_gray(238) } else { pal.fg },
        soft: pal.desc,
        faint: mix(pal.desc, 0.8),
        blue: pal.link,
        blue_back: mix(pal.link, 0.18),
        ok: pal.git_added,
        ok_back: mix(pal.git_added, 0.18),
    }
}

impl Form {
    /// An account with plans, for pictures of the editor.
    pub fn show_plans_example(&mut self) -> Vec<Sub> {
        let coin = Coin { per_dollar: 500_000.0, reais: Some(5.5) };
        let units = |reais: f64| (reais / 5.5 * 500_000.0) as i64;
        let plans = [
            ("Básico", "Para usar de vez em quando", 19.9, 22.0),
            ("Plus", "Para usar quase todo dia", 39.9, 46.0),
            ("Pro", "Para trabalhar o dia todo", 79.9, 96.0),
        ];
        let plan = |(i, (name, line, price, amount)): (usize, (&str, &str, f64, f64))| Plan {
            id: i as i64,
            name: name.into(),
            line: line.into(),
            price: units(price),
            amount: units(amount),
            lasts: Lasts::Months(1),
        };
        self.sale = plans.into_iter().enumerate().map(plan).collect();
        self.credit = Some(Credit { left: units(50.0), used: units(11.0), coin });
        self.asked = Some(Instant::now());
        self.example = true;
        self.on_sale = true;
        let until = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs() as i64) + 23 * 86_400;
        vec![Sub { name: "Plus".into(), amount: units(46.0), used: units(12.0), until }]
    }

    fn live(&self) -> bool {
        self.example || self.session.as_ref().is_some_and(|s| s.alive())
    }
}

impl Workbench {
    /// Opens the plans. They take a session, which is short: once over, signs in first.
    pub fn plans_open(&mut self) {
        if self.providers.account.live() {
            self.providers.account.clean();
            self.providers.account.plans = true;
        } else {
            self.account_open(false);
            self.providers.account.then_plans = true;
        }
    }
}

/// The plan and the credit, on the page of the provider.
pub fn summary(wb: &Workbench, ui: &mut egui::Ui, pal: &Palette) {
    let t = crate::i18n::t;
    let form = &wb.providers.account;
    let Some(c) = form.credit else { return };
    let mut on = wb.chat.prefs.subs.iter().filter(|s| s.days() > 0);
    let plan = match on.next() {
        None if !form.on_sale => {
            Tile { label: t("Assinaturas"), value: t("Em breve").into(), side: String::new(), bar: None, line: t("O crédito já funciona.").into() }
        }
        None => Tile { label: t("Seu plano"), value: t("Nenhum").into(), side: String::new(), bar: None, line: t("Escolha um ou use só o crédito.").into() },
        Some(s) => {
            let n = s.days();
            let rest = (s.amount - s.used).max(0);
            let (left, all) = (money(&c.coin, rest), money(&c.coin, s.amount));
            let more = on.count();
            let name = if s.name.is_empty() { t("Ativo") } else { &s.name };
            Tile {
                // Without a session, it is what the last one showed.
                label: if form.live() { t("Seu plano") } else { t("Seu plano, na última entrada") },
                value: if more > 0 { format!("{name} +{more}") } else { name.to_string() },
                side: if n == 1 { t("último dia").to_string() } else { crate::tf!("mais {n} dias", "{n} days to go") },
                bar: (s.amount > 0).then(|| rest as f32 / s.amount as f32),
                line: if s.amount > 0 { crate::tf!("Restam {left} de {all}", "{left} left of {all}") } else { t("Uso sem limite").to_string() },
            }
        }
    };
    let used = money(&c.coin, c.used);
    let line = crate::tf!("Já usado: {used}", "Used so far: {used}");
    let credit = Tile { label: t("Crédito"), value: money(&c.coin, c.left), side: String::new(), bar: None, line };
    ui.scope(|ui| {
        ui.set_max_width(560.0);
        tiles(ui, &look(pal), [plan, credit]);
    });
}

/// The window of the plans, in the middle of the editor.
pub fn window(wb: &mut Workbench, ctx: &egui::Context) {
    if !wb.providers.account.plans {
        return;
    }
    if !wb.providers.account.live() && wb.providers.account.job.is_none() {
        wb.providers.account.plans = false;
        return wb.plans_open();
    }
    let pal = wb.pal.clone();
    let frame = egui::Frame::new()
        .fill(pal.editor_bg)
        .stroke(Stroke::new(1.0_f32, pal.widget_border))
        .corner_radius(14)
        .shadow(egui::Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(96) })
        .inner_margin(Margin { left: 32, right: 32, top: 16, bottom: 22 });
    let shown = egui::Modal::new(egui::Id::new("plans-window")).backdrop_color(Color32::from_black_alpha(150)).frame(frame).show(ctx, |ui| {
        let screen = ctx.screen_rect().size();
        ui.set_width((screen.x - 120.0).min(860.0));
        let room = screen.y - 80.0;
        egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| inside(wb, ui, &pal)).inner
    });
    if shown.inner || shown.should_close() {
        let form = &mut wb.providers.account;
        form.plans = false;
        form.confirm = None;
        form.clean();
    }
}

/// Tells whether to close it.
fn inside(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) -> bool {
    let t = crate::i18n::t;
    let look = look(pal);
    let close = close_button(ui, pal, "plans-close");
    let on_sale = wb.providers.account.on_sale;
    ui.vertical_centered(|ui| {
        let (title, sub) = if on_sale {
            ("IAs grandes na nuvem,\npor um preço fixo", "Escolha um plano e pague com o crédito da sua conta.")
        } else {
            ("Assinaturas em breve", "Por enquanto, use o crédito da sua conta.")
        };
        ui.label(RichText::new(t(title)).font(mono(31.0)).color(look.text));
        ui.add_space(6.0);
        ui.label(RichText::new(t(sub)).size(14.0).color(look.soft));
    });
    ui.add_space(12.0);
    if on_sale {
        checks(ui, &look, &[t("Vale no Open RustIDE e no Open-LLMs"), t("Não renova sozinho"), t("O editor continua grátis")]);
    }
    ui.add_space(20.0);

    let form = &wb.providers.account;
    for (text, color) in [(&form.error, pal.error), (&form.good, pal.git_added)] {
        if !text.is_empty() {
            message(ui, text, color);
            ui.add_space(12.0);
        }
    }
    let Some(c) = form.credit else { return close };
    let active: Vec<_> = wb.chat.prefs.subs.iter().filter(|s| s.days() > 0).collect();
    let (n, asking, idle) = (form.sale.len(), form.confirm, form.job.is_none());
    let face = |(i, plan): (usize, &Plan)| {
        let (name, price, of) = (&plan.name, money(&c.coin, plan.price), money(&c.coin, plan.amount));
        let sure = asking == Some(plan.id);
        let card = Card {
            name: name.clone(),
            per: match plan.lasts {
                Lasts::Months(1) => t("por mês").into(),
                Lasts::Months(n) => crate::tf!("por {n} meses", "for {n} months"),
                Lasts::Days(n) => crate::tf!("por {n} dias", "for {n} days"),
                Lasts::Other => String::new(),
            },
            tag: if active.iter().any(|s| s.name == *name) {
                Some((t("Seu plano").into(), true))
            } else {
                more(plan.price, plan.amount).map(|m| (crate::tf!("+{m}% de uso", "+{m}% use"), false))
            },
            points: [
                plan.line.clone(),
                if plan.amount > 0 { crate::tf!("{of} de uso", "{of} of use") } else { t("Uso sem limite").into() },
                t("Em todas as IAs da nuvem").into(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect(),
            note: match (sure, active.is_empty()) {
                (false, _) => String::new(),
                (_, true) => t("Sai do seu crédito agora.").into(),
                _ => t("Começa agora, junto com o que já tem.").into(),
            },
            best: n > 1 && i == n / 2,
            buy: if plan.price > c.left {
                let gap = money(&c.coin, plan.price - c.left);
                Buy::Short(crate::tf!("Faltam {gap}", "{gap} short"))
            } else if sure {
                Buy::Sure(crate::tf!("Pagar {price}", "Pay {price}"), t("Cancelar").into())
            } else {
                Buy::Offer(crate::tf!("Assinar o {name}", "Get {name}"))
            },
            price,
        };
        (plan.id, card)
    };
    let list: Vec<(i64, Card)> = form.sale.iter().filter(|_| on_sale).enumerate().map(face).collect();
    if on_sale && list.is_empty() {
        ui.vertical_centered(|ui| ui.label(RichText::new(t("Ainda não há planos à venda. O crédito funciona normalmente.")).color(look.soft)));
        ui.add_space(12.0);
    }
    match cards(ui, &look, &list, idle) {
        Some((id, Pressed::Main)) if asking == Some(id) => {
            if let Some(plan) = wb.providers.account.sale.iter().find(|p| p.id == id).cloned() {
                wb.account_subscribe(plan);
            }
        }
        Some((id, Pressed::Main)) => wb.providers.account.confirm = Some(id),
        Some((_, Pressed::Cancel)) => wb.providers.account.confirm = None,
        None => {}
    }

    ui.add_space(4.0);
    ui.separator();
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(t("Seu crédito")).color(look.soft));
        ui.label(RichText::new(money(&c.coin, c.left)).font(mono(16.0)).color(look.text));
        if !idle {
            ui.add(egui::Spinner::new().size(14.0).color(pal.desc));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let go = style::button(ui, t("Resgatar"), false, None).clicked();
            let r = style::input(ui, &mut wb.providers.account.code, t("Tem um código? Cole aqui"), egui::Id::new("account-code"), 240.0, &mut []);
            if idle && (go || enter_pressed(ui, &r)) {
                wb.account_redeem();
            }
        });
    });
    close
}

#[cfg(test)]
mod tests {
    use super::more;

    #[test]
    fn the_tag_promises_only_what_the_plan_gives() {
        assert_eq!(more(3_990, 4_600), Some(15));
        assert_eq!(more(100, 100), None);
        assert_eq!(more(100, 90), None);
        assert_eq!((more(0, 100), more(100, 0)), (None, None));
    }
}
