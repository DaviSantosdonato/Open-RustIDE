//! Draws the chat: the conversation, what the assistant asks for, and the box to write in.

use super::a11y::{self, Named};
use super::chat::{mode_name, Entry};
use super::icons::{self, Icon};
use super::style::{self, Palette};
use super::{chat_images, markdown, media, providers, Action, Focus, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind};
use rustide_ai::{Answer, Kind, Status, Tool};

pub const MIN_WIDTH: f32 = 280.0;
/// Lines of a change shown before "show all".
const DIFF_LINES: usize = 14;

pub fn input_id() -> egui::Id {
    egui::Id::new("chat-input")
}

pub fn show(wb: &mut Workbench, ctx: &egui::Context) {
    wb.chat.load();
    let pal = wb.pal.clone();
    let left = wb.side_bar_right();
    let gap = style::GAP as i8;
    let screen = ctx.screen_rect().width();
    let wanted = if wb.chat.width > 0.0 { wb.chat.width } else { 380.0 };
    let resp = if left { egui::SidePanel::left("chat-left") } else { egui::SidePanel::right("chat") }
        .resizable(true)
        .default_width(wanted.min((screen * 0.4).max(MIN_WIDTH)))
        .width_range(MIN_WIDTH..=(screen * 0.6).max(MIN_WIDTH + 10.0))
        .frame(egui::Frame::NONE.fill(pal.base).inner_margin(egui::Margin { left: gap, right: gap, top: if wb.custom_frame { 0 } else { gap }, bottom: gap }))
        .show_separator_line(false)
        .show(ctx, |ui| {
            let card = ui.max_rect();
            style::card_bg(ui.painter(), card, pal.sidebar_bg);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card).id_salt("chat-card"));
            child.set_clip_rect(card);
            child.spacing_mut().item_spacing = vec2(0.0, 0.0);
            body(wb, &mut child, &pal);
            style::card_finish(&ctx.layer_painter(egui::LayerId::background()), card, pal.base, pal.card_border);
            ui.expand_to_include_rect(card);
        });
    wb.chat.width = resp.response.rect.width();
}

fn body(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) {
    let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), style::PART_TITLE_HEIGHT), Sense::hover());
    ui.painter().text(pos2(h.min.x + 12.0, h.center().y), Align2::LEFT_CENTER, "Chat", style::semibold(style::LABEL_FONT), pal.sidebar_fg);
    let t = crate::i18n::t;
    let buttons = [
        ("close", t("Fechar o chat"), "workbench.action.chat.toggle"),
        ("history", t("Conversas anteriores"), "workbench.action.chat.history"),
        ("add", t("Nova conversa"), "workbench.action.chat.newChat"),
    ];
    for (i, (icon, tip, cmd)) in buttons.into_iter().enumerate() {
        let b = Rect::from_center_size(pos2(h.max.x - 19.0 - i as f32 * 26.0, h.center().y), vec2(22.0, 22.0));
        if icon_button(ui, b, icon, tip, pal) {
            wb.actions.push(Action::Run(cmd.into(), None));
        }
    }
    // The box to write in keeps its room at the bottom; its height is the one it had.
    let whole = ui.available_rect_before_wrap();
    let need = if wb.chat.composer > 0.0 { wb.chat.composer } else { 110.0 };
    let top = Rect::from_min_max(whole.min, pos2(whole.max.x, (whole.max.y - need).max(whole.min.y)));
    let mut up = ui.new_child(egui::UiBuilder::new().max_rect(top).id_salt("chat-list"));
    up.set_clip_rect(top.intersect(ui.clip_rect()));
    if wb.chat.entries.is_empty() && wb.chat.untrusted.is_none() {
        welcome(wb, &mut up, pal);
    } else {
        conversation(wb, &mut up, pal);
    }
    let low = Rect::from_min_max(pos2(whole.min.x, top.max.y), whole.max);
    let mut down = ui.new_child(egui::UiBuilder::new().max_rect(low).id_salt("chat-box"));
    down.set_clip_rect(low.intersect(ui.clip_rect()));
    composer(wb, &mut down, pal);
    let used = down.min_rect().height();
    if (used - wb.chat.composer).abs() > 0.5 {
        wb.chat.composer = used;
        ui.ctx().request_repaint();
    }
}

fn icon_button(ui: &mut egui::Ui, b: Rect, icon: &str, tip: &str, pal: &Palette) -> bool {
    let resp = ui.interact(b, ui.id().with(("chat-button", tip)), Sense::click()).on_hover_text(tip).named(tip);
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(b, style::RADIUS_SMALL, pal.surface);
    }
    icons::paint_named(ui.painter(), Rect::from_center_size(b.center(), vec2(16.0, 16.0)), icon, pal.icon_fg);
    resp.clicked()
}

fn welcome(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) {
    let t = crate::i18n::t;
    let room = ui.available_height();
    ui.add_space((room * 0.28).min(180.0));
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    icons::paint_ai(ui.painter(), Rect::from_center_size(r.center(), vec2(40.0, 40.0)));
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(24, 8)).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new(t("Peça para a IA")).font(style::semibold(16.0)).color(pal.fg));
            let text = t("Com o Claude Code ou o Codex deste computador, ou com a sua chave do Claude, GPT, Gemini, OpenRouter e outros. O que você escreve e os arquivos que a IA lê vão para o serviço escolhido.");
            ui.label(RichText::new(text).size(style::LABEL_FONT).color(pal.desc));
            ui.add_space(4.0);
            if style::button(ui, t("Escolher o provedor"), false, None).clicked() {
                wb.actions.push(Action::Run("workbench.action.chat.providers".into(), None));
            }
            if wb.folder.is_none() && style::button(ui, t("Abrir pasta"), true, None).clicked() {
                wb.actions.push(Action::Run("workbench.action.files.openFolder".into(), None));
            }
        });
    });
}

fn conversation(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) {
    let mut todo: Vec<Action> = Vec::new();
    let mut toggled: Option<String> = None;
    let mut insert: Option<String> = None;
    ui.data_mut(|d| d.insert_temp(markdown::insert_id(), String::new()));
    egui::ScrollArea::vertical().id_salt("chat-scroll").auto_shrink([false, false]).stick_to_bottom(true).show_viewport(ui, |ui, seen| {
        let width = ui.available_width();
        let origin = ui.cursor().min.y;
        for i in 0..wb.chat.entries.len() {
            let y = ui.cursor().min.y - origin;
            let (w, h) = wb.chat.heights[i];
            if w == width && (y + h < seen.min.y - 200.0 || y > seen.max.y + 200.0) {
                ui.allocate_exact_size(vec2(width, h), Sense::hover());
                continue;
            }
            let before = ui.cursor().min.y;
            ui.push_id(i, |ui| {
                egui::Frame::NONE.inner_margin(egui::Margin { left: 12, right: 14, top: 4, bottom: 4 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    entry(wb, ui, pal, i, &mut todo, &mut toggled);
                });
            });
            wb.chat.heights[i] = (width, ui.cursor().min.y - before);
        }
        egui::Frame::NONE.inner_margin(egui::Margin { left: 12, right: 14, top: 4, bottom: 10 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            asked(wb, ui, pal);
            trust(wb, ui, pal);
            working(wb, ui, pal);
        });
    });
    ui.data_mut(|d| {
        insert = d.remove_temp::<String>(markdown::insert_id()).filter(|s| !s.is_empty());
    });
    if let Some(code) = insert {
        if let Some(d) = wb.active_doc() {
            d.ed.paste(&code);
            wb.editor_focus_request = true;
        }
    }
    if let Some(id) = toggled {
        if !wb.chat.open_tools.remove(&id) {
            wb.chat.open_tools.insert(id);
        }
    }
    wb.actions.extend(todo);
}

fn entry(wb: &Workbench, ui: &mut egui::Ui, pal: &Palette, i: usize, todo: &mut Vec<Action>, toggled: &mut Option<String>) {
    let t = crate::i18n::t;
    let size = style::UI_FONT;
    match &wb.chat.entries[i] {
        Entry::User { text, with, images } => {
            ui.add_space(4.0);
            egui::Frame::NONE.fill(pal.surface).corner_radius(style::RADIUS_LARGE).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !images.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        for p in images {
                            thumbnail(ui, pal, p, vec2(120.0, 80.0), None);
                        }
                    });
                    ui.add_space(4.0);
                }
                if !text.is_empty() {
                    ui.label(RichText::new(text).size(size).color(pal.fg));
                }
                if !with.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(with.join(" · ")).size(style::SMALL_FONT).color(pal.desc));
                }
            });
        }
        Entry::Text { text, .. } => markdown::show(ui, text, size, false),
        Entry::Tool(tool) => tool_row(wb, ui, pal, tool, todo, toggled),
        Entry::Changes(i) => changes(wb, ui, pal, *i, todo),
        Entry::Note(n) => {
            ui.label(RichText::new(n).size(style::LABEL_FONT).color(pal.desc));
        }
        Entry::Error(e) => problem(ui, pal, e),
        Entry::Login if matches!(wb.chat.prefs.provider, rustide_ai::Provider::Api(_)) => {
            let name = providers::name_of(wb.chat.prefs.provider);
            if wb.chat.prefs.provider.id() == rustide_ai::account::ID {
                problem(ui, pal, t("Entre na sua conta do Open World para continuar."));
            } else {
                problem(ui, pal, &crate::tf!("{name}: falta a chave, ou ela não foi aceita.", "{name}: the key is missing or wasn't accepted."));
            }
            ui.add_space(6.0);
            if style::button(ui, t("Abrir a página do provedor"), true, None).clicked() {
                todo.push(Action::Run("chat.setUpProvider".into(), None));
            }
        }
        Entry::Login => {
            let name = providers::name_of(wb.chat.prefs.provider);
            problem(ui, pal, &crate::tf!("O {name} não está conectado à sua conta.", "{name} is not signed in to your account."));
            ui.add_space(6.0);
            if style::button(ui, t("Entrar pelo terminal"), true, None).clicked() {
                todo.push(Action::Run("chat.signIn".into(), None));
            }
        }
        Entry::Missing => {
            let p = wb.chat.prefs.provider;
            let name = p.name();
            problem(ui, pal, &crate::tf!("O {name} não foi encontrado neste computador.", "{name} was not found on this computer."));
            ui.add_space(6.0);
            ui.hyperlink_to(RichText::new(t("Como instalar")).size(size).color(pal.link), install_page(p));
            if style::button(ui, t("Escolher o provedor"), false, None).clicked() {
                todo.push(Action::Run("workbench.action.chat.providers".into(), None));
            }
        }
    }
}

pub fn install_page(p: rustide_ai::Provider) -> &'static str {
    if p == rustide_ai::Provider::Codex {
        "https://github.com/openai/codex"
    } else {
        "https://code.claude.com/docs/en/setup"
    }
}

/// An image of a message; a click shows it in its folder or, with `remove`, takes it out.
fn thumbnail(ui: &mut egui::Ui, pal: &Palette, p: &std::path::Path, size: egui::Vec2, remove: Option<&str>) -> bool {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let tip = remove.unwrap_or(crate::i18n::t("Mostrar na pasta"));
    let resp = resp.on_hover_text(tip).named(tip);
    ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.code_bg);
    if !media::picture(ui.painter(), r.shrink(2.0), &p.to_string_lossy()) {
        icons::paint_named(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), "file-media", pal.desc);
    }
    let line = if resp.hovered() || resp.has_focus() { pal.focus } else { pal.input_border };
    ui.painter().rect_stroke(r, style::RADIUS_SMALL, Stroke::new(1.0_f32, line), StrokeKind::Inside);
    if remove.is_some() && (resp.hovered() || resp.has_focus()) {
        let b = Rect::from_center_size(pos2(r.max.x - 9.0, r.min.y + 9.0), vec2(14.0, 14.0));
        ui.painter().rect_filled(b, style::RADIUS_SMALL, pal.surface);
        icons::paint_named(ui.painter(), b, "close", pal.fg);
    }
    if resp.clicked() && remove.is_none() {
        // Only pictures: the path may come from a saved conversation.
        if let Some(p) = p.is_file().then(|| p.to_path_buf()).filter(|p| chat_images::is_image(p)) {
            super::commands::reveal_in_os(&p);
        }
    }
    resp.clicked()
}

/// What an answer changed, with the button that takes it back.
fn changes(wb: &Workbench, ui: &mut egui::Ui, pal: &Palette, i: usize, todo: &mut Vec<Action>) {
    let t = crate::i18n::t;
    let Some(turn) = wb.chat.turns.get(i) else { return };
    let n = turn.paths().count();
    egui::Frame::NONE.stroke(Stroke::new(1.0_f32, pal.card_border)).corner_radius(style::RADIUS_SMALL).inner_margin(egui::Margin::symmetric(10, 6)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            if n > 0 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let what = match (turn.undone(), n) {
                        (false, 1) => t("1 arquivo mudado").to_string(),
                        (false, n) => crate::tf!("{n} arquivos mudados", "{n} files changed"),
                        (true, 1) => t("1 arquivo desfeito").into(),
                        (true, n) => crate::tf!("{n} arquivos desfeitos", "{n} files undone"),
                    };
                    let names =
                        turn.paths().map(|p| p.strip_prefix(wb.folder.as_deref().unwrap_or(p)).unwrap_or(p).to_string_lossy().into_owned()).collect::<Vec<_>>();
                    ui.label(RichText::new(what).size(style::UI_FONT).color(pal.fg)).on_hover_text(names.join("\n"));
                    for (c, n, col) in [('+', turn.added, pal.git_added), ('-', turn.removed, pal.git_deleted)] {
                        ui.label(RichText::new(format!("{c}{n}")).font(FontId::monospace(style::SMALL_FONT)).color(col));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if turn.undone() { t("Refazer") } else { t("Desfazer") };
                        let tip = t("Volta os arquivos editados ao que eram antes desta resposta. O que comandos mudaram não volta.");
                        if style::button(ui, label, false, None).on_hover_text(tip).clicked() {
                            todo.push(Action::Run("chat.undo".into(), Some(serde_json::json!(i))));
                        }
                    });
                });
            }
            if !turn.lost.is_empty() {
                let l = turn.lost.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ");
                let text = crate::tf!("Sem como desfazer por aqui: {l}", "Can't be undone from here: {l}");
                ui.label(RichText::new(text).size(style::LABEL_FONT).color(pal.desc));
            }
        },
    );
}

fn problem(ui: &mut egui::Ui, pal: &Palette, text: &str) {
    egui::Frame::NONE.stroke(Stroke::new(1.0_f32, pal.error)).corner_radius(style::RADIUS_SMALL).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text).size(style::UI_FONT).color(pal.fg));
    });
}

/// The icon of a kind of action and what it is called.
fn verb(tool: &Tool) -> (&'static str, String) {
    let t = crate::i18n::t;
    let (icon, name) = match tool.kind {
        Kind::Read => ("book", t("Ler")),
        Kind::Edit => ("edit", t("Editar")),
        Kind::Run => ("terminal", t("Rodar")),
        Kind::Search => ("search", t("Buscar")),
        Kind::Web => ("globe", t("Web")),
        Kind::Task => ("tasklist", t("Tarefa")),
        Kind::Other => ("tools", ""),
    };
    // `mcp__rattle__rattle_verify` is the tool `rattle_verify` of `rattle`.
    let own = tool.name.strip_prefix("mcp__").map(|n| n.replacen("__", " · ", 1)).unwrap_or_else(|| tool.name.clone());
    (icon, if name.is_empty() { own } else { name.into() })
}

fn tool_row(wb: &Workbench, ui: &mut egui::Ui, pal: &Palette, tool: &Tool, todo: &mut Vec<Action>, toggled: &mut Option<String>) {
    let (icon, name) = verb(tool);
    let more = !tool.diff.is_empty() || !tool.output.is_empty() || tool.subject.contains('\n');
    let open = more && wb.chat.open_tools.contains(&tool.id);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), if more { Sense::click() } else { Sense::hover() });
    a11y::name(&resp, egui::WidgetType::Button, format!("{name} {}", tool.subject.lines().next().unwrap_or("")));
    if more && (resp.hovered() || resp.has_focus()) {
        ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.list_hover);
    }
    if resp.clicked() {
        *toggled = Some(tool.id.clone());
    }
    let y = r.center().y;
    let at = |x: f32| Rect::from_center_size(pos2(x, y), vec2(16.0, 16.0));
    icons::paint_named(ui.painter(), at(r.min.x + 12.0), icon, pal.icon_fg);
    // From the right: state, open the file, size of the change.
    let mut x = r.max.x - 12.0;
    match tool.status {
        Status::Running => {
            egui::Spinner::new().size(12.0).color(pal.desc).paint_at(ui, Rect::from_center_size(pos2(x, y), vec2(12.0, 12.0)));
        }
        Status::Ok => icons::paint(ui.painter(), at(x), Icon::Check, pal.git_added),
        Status::Failed => {
            icons::paint_named(ui.painter(), at(x), "error", pal.error);
        }
    }
    x -= 16.0;
    if matches!(tool.kind, Kind::Read | Kind::Edit) && !tool.subject.is_empty() && !tool.subject.contains(", ") {
        let b = Rect::from_center_size(pos2(x - 6.0, y), vec2(20.0, 20.0));
        if icon_button(ui, b, "go-to-file", crate::i18n::t("Abrir o arquivo"), pal) {
            let p = std::path::PathBuf::from(&tool.subject);
            let path = if p.is_absolute() { p } else { wb.folder.clone().unwrap_or_default().join(p) };
            todo.push(Action::Open { path, pos: None, preview: true });
        }
        x -= 24.0;
    }
    if !tool.diff.is_empty() {
        let n = |c: char| tool.diff.lines().filter(|l| l.starts_with(c)).count();
        for (c, col) in [('-', pal.git_deleted), ('+', pal.git_added)] {
            if n(c) > 0 {
                let d = ui.painter().text(pos2(x, y), Align2::RIGHT_CENTER, format!("{c}{}", n(c)), FontId::monospace(style::SMALL_FONT), col);
                x = d.min.x - 6.0;
            }
        }
    }
    let mut job = egui::text::LayoutJob::default();
    let fmt = |color: Color32, mono: bool| egui::TextFormat {
        font_id: if mono { FontId::monospace(style::LABEL_FONT) } else { FontId::proportional(style::UI_FONT) },
        color,
        ..Default::default()
    };
    job.append(&name, 0.0, fmt(pal.desc, false));
    job.append(tool.subject.lines().next().unwrap_or(""), 6.0, fmt(pal.fg, true));
    job.wrap = egui::text::TextWrapping::truncate_at_width((x - r.min.x - 26.0).max(20.0));
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(r.min.x + 24.0, y - g.size().y / 2.0), g, pal.fg);
    if open {
        ui.add_space(2.0);
        if tool.subject.contains('\n') {
            mono(ui, pal, &tool.subject);
        }
        if !tool.diff.is_empty() {
            diff(ui, pal, &tool.diff, usize::MAX);
        }
        if !tool.output.is_empty() {
            mono(ui, pal, &tool.output);
        }
    }
}

fn mono(ui: &mut egui::Ui, pal: &Palette, text: &str) {
    egui::Frame::NONE.fill(pal.code_bg).corner_radius(style::RADIUS_SMALL).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text).font(FontId::monospace(style::LABEL_FONT)).color(pal.fg));
    });
}

pub fn diff(ui: &mut egui::Ui, pal: &Palette, text: &str, max: usize) {
    egui::Frame::NONE.fill(pal.code_bg).corner_radius(style::RADIUS_SMALL).inner_margin(egui::Margin::symmetric(0, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let font = FontId::monospace(style::LABEL_FONT);
        for l in text.lines().take(max) {
            let col = match l.chars().next() {
                Some('+') => pal.git_added,
                Some('-') => pal.git_deleted,
                _ => pal.desc,
            };
            let g = ui.painter().layout(l.replace('\t', "    "), font.clone(), if col == pal.desc { col } else { pal.fg }, ui.available_width() - 16.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
            if col != pal.desc {
                ui.painter().rect_filled(r, 0.0, col.gamma_multiply(0.16));
            }
            ui.painter().galley(pos2(r.min.x + 8.0, r.min.y), g, pal.fg);
        }
    });
}

/// A bordered box for something the person has to decide.
fn decision(ui: &mut egui::Ui, pal: &Palette, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(6.0);
    egui::Frame::NONE.fill(pal.surface).stroke(Stroke::new(1.0_f32, pal.accent)).corner_radius(style::RADIUS_MEDIUM).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        add(ui);
    });
}

fn asked(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) {
    let t = crate::i18n::t;
    let mut answer: Option<(String, Answer)> = None;
    for a in &mut wb.chat.asked {
        ui.push_id(&a.ask.id, |ui| {
            decision(ui, pal, |ui| {
                if !a.ask.questions.is_empty() {
                    for (q, reply) in a.ask.questions.iter().zip(&mut a.replies) {
                        ui.label(RichText::new(&q.text).font(style::semibold(style::UI_FONT)).color(pal.fg));
                        for (label, detail) in &q.options {
                            let on = if q.many { reply.split(", ").any(|x| x == label) } else { reply == label };
                            let mut now = on;
                            let r = if q.many { ui.checkbox(&mut now, label) } else { ui.radio(on, label) };
                            if r.on_hover_text(detail).clicked() {
                                if q.many {
                                    let mut l: Vec<&str> = reply.split(", ").filter(|x| !x.is_empty() && x != label).collect();
                                    if !on {
                                        l.push(label);
                                    }
                                    *reply = l.join(", ");
                                } else {
                                    *reply = label.clone();
                                }
                            }
                        }
                        let w = ui.available_width();
                        style::input(ui, reply, t("Sua resposta"), ui.id().with(&q.id), w, &mut []);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let ready = a.replies.iter().all(|r| !r.trim().is_empty());
                        ui.add_enabled_ui(ready, |ui| {
                            if style::button(ui, t("Responder"), true, None).clicked() {
                                answer = Some((a.ask.id.clone(), Answer::Reply(a.replies.clone())));
                            }
                        });
                        if style::button(ui, t("Pular"), false, None).clicked() {
                            answer = Some((a.ask.id.clone(), Answer::Deny));
                        }
                    });
                    return;
                }
                let tool = &a.ask.tool;
                let plan = tool.name == "ExitPlanMode";
                let title = match tool.kind {
                    _ if plan => t("O plano está pronto. Começar?").to_string(),
                    Kind::Edit => t("Permitir esta mudança?").into(),
                    Kind::Run => t("Permitir este comando?").into(),
                    _ => crate::tf!("Permitir {}?", "Allow {}?", verb(tool).1),
                };
                ui.label(RichText::new(title).font(style::semibold(style::UI_FONT)).color(pal.fg));
                if !a.ask.reason.is_empty() {
                    if plan {
                        markdown::show(ui, &a.ask.reason, style::UI_FONT, false);
                    } else {
                        ui.label(RichText::new(&a.ask.reason).size(style::LABEL_FONT).color(pal.desc));
                    }
                }
                if !tool.subject.is_empty() && !plan {
                    mono(ui, pal, &tool.subject);
                }
                if !tool.diff.is_empty() {
                    let all = ui.id().with("all");
                    let shown = ui.data(|d| d.get_temp::<bool>(all)).unwrap_or(false);
                    diff(ui, pal, &tool.diff, if shown { usize::MAX } else { DIFF_LINES });
                    let hidden = tool.diff.lines().count().saturating_sub(DIFF_LINES);
                    if hidden > 0 && !shown && ui.link(crate::tf!("Mostrar mais {hidden} linhas", "Show {hidden} more lines")).clicked() {
                        ui.data_mut(|d| d.insert_temp(all, true));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    if style::button(ui, if plan { t("Começar") } else { t("Permitir") }, true, None).clicked() {
                        answer = Some((a.ask.id.clone(), Answer::Allow));
                    }
                    if a.ask.remember && style::button(ui, t("Permitir nesta conversa"), false, None).clicked() {
                        answer = Some((a.ask.id.clone(), Answer::AllowAlways));
                    }
                    if style::button(ui, if plan { t("Continuar planejando") } else { t("Recusar") }, false, None).clicked() {
                        answer = Some((a.ask.id.clone(), Answer::Deny));
                    }
                });
            });
        });
    }
    if let Some((id, a)) = answer {
        wb.chat_answer(&id, a);
    }
}

fn trust(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) {
    if wb.chat.untrusted.is_none() {
        return;
    }
    let t = crate::i18n::t;
    let folder = wb.folder.as_ref().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let mut answer = None;
    decision(ui, pal, |ui| {
        ui.label(RichText::new(t("Você confia nos arquivos desta pasta?")).font(style::semibold(style::UI_FONT)).color(pal.fg));
        mono(ui, pal, &folder);
        let text = t("A IA lê e pode mudar o que está nela, e as configurações da pasta podem rodar comandos quando a IA abre. Se você não conhece a origem, não continue.");
        ui.label(RichText::new(text).size(style::LABEL_FONT).color(pal.desc));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if style::button(ui, t("Confio, continuar"), true, None).clicked() {
                answer = Some(true);
            }
            if style::button(ui, t("Cancelar"), false, None).clicked() {
                answer = Some(false);
            }
        });
    });
    if let Some(yes) = answer {
        wb.chat_trust(yes);
    }
}

fn working(wb: &Workbench, ui: &mut egui::Ui, pal: &Palette) {
    let Some(since) = wb.chat.busy.filter(|_| wb.chat.asked.is_empty()) else { return };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add(egui::Spinner::new().size(12.0).color(pal.desc));
        let doing = if wb.chat.doing.is_empty() { crate::i18n::t("Trabalhando...") } else { &wb.chat.doing };
        ui.label(RichText::new(format!("{doing} {}s", since.elapsed().as_secs())).size(style::LABEL_FONT).color(pal.desc));
    });
}

/// A small button with an icon and a text, as under the box.
fn chip(ui: &mut egui::Ui, icon: &str, text: &str, tip: &str, pal: &Palette, room: f32) -> egui::Response {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), FontId::proportional(style::LABEL_FONT), pal.desc);
    job.wrap = egui::text::TextWrapping::truncate_at_width((room - 28.0).max(20.0));
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 28.0, 22.0), Sense::click());
    let resp = resp.on_hover_text(tip).named(format!("{tip}: {text}"));
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.list_hover);
    }
    icons::paint_named(ui.painter(), Rect::from_center_size(pos2(r.min.x + 12.0, r.center().y), vec2(14.0, 14.0)), icon, pal.desc);
    ui.painter().galley(pos2(r.min.x + 22.0, r.center().y - g.size().y / 2.0), g, pal.desc);
    resp
}

fn composer(wb: &mut Workbench, ui: &mut egui::Ui, pal: &Palette) {
    let t = crate::i18n::t;
    let id = input_id();
    let focused = ui.memory(|m| m.has_focus(id));
    // Enter sends and Shift+Enter breaks the line; taken before the text field sees it.
    let send = focused && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    if focused {
        wb.chat_paste_watch(ui.ctx());
    } else {
        wb.chat.v_taken = false;
    }
    let active = wb.chat_active();
    egui::Frame::NONE.inner_margin(egui::Margin { left: 10, right: 10, top: 4, bottom: 10 }).show(ui, |ui| {
        let line = if focused { pal.focus } else { pal.input_border };
        let frame = egui::Frame::NONE
            .fill(pal.input_bg)
            .stroke(Stroke::new(1.0_f32, line))
            .corner_radius(style::RADIUS_MEDIUM)
            .inner_margin(egui::Margin::symmetric(6, 6));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            // What goes along with the message.
            if active.is_some() || !wb.chat.files.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    if let Some(a) = &active {
                        let label = a.lines.map_or(a.name.clone(), |(x, y)| if x == y { format!("{}:{x}", a.name) } else { format!("{}:{x}-{y}", a.name) });
                        if attached(ui, pal, &label, !wb.chat.without_active) {
                            wb.chat.without_active = !wb.chat.without_active;
                        }
                    }
                    let mut gone = None;
                    for (i, f) in wb.chat.files.iter().enumerate() {
                        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if ui.push_id(i, |ui| attached(ui, pal, &name, true)).inner {
                            gone = Some(i);
                        }
                    }
                    if let Some(i) = gone {
                        wb.chat.files.remove(i);
                    }
                });
                ui.add_space(4.0);
            }
            if !wb.chat.images.is_empty() {
                let mut gone = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (i, p) in wb.chat.images.iter().enumerate() {
                        if ui.push_id(("image", i), |ui| thumbnail(ui, pal, p, vec2(56.0, 44.0), Some(t("Tirar a imagem")))).inner {
                            gone = Some(i);
                        }
                    }
                });
                if let Some(i) = gone {
                    wb.chat.images.remove(i);
                }
                ui.add_space(4.0);
            }
            let te = egui::ScrollArea::vertical()
                .id_salt("chat-input-scroll")
                .max_height(180.0)
                .min_scrolled_height(20.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut wb.chat.input)
                            .id(id)
                            .frame(false)
                            .margin(egui::Margin::symmetric(4, 3))
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .text_color(pal.input_fg)
                            .hint_text(RichText::new(t("Peça algo sobre o código")).color(pal.placeholder)),
                    )
                })
                .inner;
            a11y::text_field(&te, t("Mensagem para a IA"), &wb.chat.input);
            // Esc goes back to the text.
            if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                wb.focus = Focus::Editor;
                wb.editor_focus_request = true;
            }
            if te.gained_focus() || te.clicked() {
                wb.focus = Focus::Other;
            }
            if std::mem::take(&mut wb.chat.focus) {
                te.request_focus();
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                if icon_button(ui, r, "file-media", t("Anexar imagem (ou cole com Ctrl+V)"), pal) {
                    wb.actions.push(Action::Run("chat.attachImage".into(), None));
                }
                let room = ui.available_width() - 28.0;
                let model = wb.chat.model_label();
                let m = chip(ui, "", &model, t("Assistente e modelo"), pal, room * 0.55);
                let mark = Rect::from_center_size(pos2(m.rect.min.x + 11.0, m.rect.center().y), vec2(15.0, 15.0));
                providers::logo(ui.painter(), mark, wb.chat.prefs.provider, pal);
                if m.clicked() {
                    wb.actions.push(Action::Run("chat.selectModel".into(), None));
                }
                let left = room - m.rect.width();
                if chip(ui, "shield", mode_name(wb.chat.mode), t("O que a IA pode fazer"), pal, left).clicked() {
                    wb.actions.push(Action::Run("chat.selectMode".into(), None));
                }
                let r = ui.max_rect();
                let b = Rect::from_center_size(pos2(r.max.x - 12.0, m.rect.center().y), vec2(24.0, 22.0));
                let busy = wb.chat.busy.is_some();
                let can = busy || !wb.chat.input.trim().is_empty() || !wb.chat.images.is_empty();
                let tip = if busy { t("Parar") } else { t("Enviar") };
                let resp = ui.interact(b, ui.id().with("send"), if can { Sense::click() } else { Sense::hover() }).on_hover_text(tip).named(tip);
                if can {
                    ui.painter().rect_filled(b, style::RADIUS_SMALL, if resp.hovered() { pal.button_hover } else { pal.button_bg });
                }
                if resp.has_focus() {
                    ui.painter().rect_stroke(b.expand(2.0), style::RADIUS_SMALL, Stroke::new(1.0_f32, pal.focus), StrokeKind::Inside);
                }
                let fg = if can { pal.button_fg } else { pal.placeholder };
                icons::paint_named(ui.painter(), Rect::from_center_size(b.center(), vec2(16.0, 16.0)), if busy { "debug-stop" } else { "arrow-up" }, fg);
                if resp.clicked() && busy {
                    wb.chat_stop();
                } else if send || resp.clicked() {
                    wb.chat_send();
                }
            });
        });
    });
}

/// The name of something that goes along; a click takes it out (or puts it back).
fn attached(ui: &mut egui::Ui, pal: &Palette, name: &str, on: bool) -> bool {
    let col = if on { pal.fg } else { pal.placeholder };
    let g = ui.painter().layout_no_wrap(name.into(), FontId::proportional(style::SMALL_FONT), col);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 20.0), Sense::click());
    let tip = if on { crate::i18n::t("Não enviar") } else { crate::i18n::t("Enviar junto") };
    let resp = resp.on_hover_text(tip).named(format!("{tip}: {name}"));
    let line = if resp.hovered() || resp.has_focus() { pal.focus } else { pal.input_border };
    ui.painter().rect_stroke(r, style::RADIUS_SMALL, Stroke::new(1.0_f32, line), StrokeKind::Inside);
    let w = g.size().x;
    ui.painter().galley(pos2(r.min.x + 6.0, r.center().y - g.size().y / 2.0), g, col);
    if !on {
        ui.painter().hline(r.min.x + 6.0..=r.min.x + 6.0 + w, r.center().y, Stroke::new(1.0_f32, col));
    }
    icons::paint_named(
        ui.painter(),
        Rect::from_center_size(pos2(r.max.x - 11.0, r.center().y), vec2(12.0, 12.0)),
        if on { "close" } else { "add" },
        pal.icon_fg,
    );
    resp.clicked()
}
