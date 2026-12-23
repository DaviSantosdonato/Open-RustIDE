//! Editors that are not text: Settings UI, Keyboard Shortcuts, Welcome, extension details.

use super::a11y::Named;
use super::icons::Icon;
use super::style;
use super::{Action, Workbench};
use eframe::egui::{self, pos2, vec2, FontId, Rect, RichText, Sense};
use serde_json::Value;

/// `editor.wordWrap` -> (`Editor`, `Word Wrap`), the title VS Code gives a setting.
fn setting_title(key: &str) -> (String, String) {
    let words = |s: &str| {
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i == 0 {
                out.extend(c.to_uppercase());
            } else {
                if c.is_uppercase() {
                    out.push(' ');
                }
                out.push(c);
            }
        }
        out
    };
    let mut parts: Vec<String> = key.split('.').map(words).collect();
    let last = parts.pop().unwrap_or_default();
    (parts.join(" › "), last)
}

pub fn settings_editor(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    let mut change: Option<(String, Value)> = None;
    let mut open_json = false;
    let w = (rect.width() - 48.0).clamp(240.0, 1200.0);
    let left = rect.center().x - w / 2.0;
    // Header: the search field and where the settings live.
    let mut head = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(left, rect.min.y + 11.0), vec2(w, 70.0))));
    head.spacing_mut().item_spacing.y = 8.0;
    style::input(&mut head, &mut wb.settings_query, crate::i18n::t("Buscar configurações"), egui::Id::new("settings-search"), w, &mut []);
    head.horizontal(|ui| {
        let g = ui.painter().layout_no_wrap(crate::i18n::t("Usuário").into(), style::semibold(style::UI_FONT), pal.fg);
        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 16.0, 22.0), Sense::hover());
        ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.list_inactive);
        ui.painter().galley(r.center() - g.size() / 2.0, g, pal.fg);
        resp.on_hover_text(wb.settings.user_file.display().to_string());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let sync = crate::i18n::t(if wb.sync_on() { "Sincronização ligada" } else { "Sincronizar entre computadores..." });
            if style::button(ui, sync, false, None).clicked() {
                wb.actions.push(Action::Run("workbench.userDataSync.actions.configure".into(), None));
            }
            // Over the editor, the button is in the title of the box.
            if wb.modal.tab.is_some() {
                return;
            }
            let tip = crate::i18n::t("Abrir como JSON");
            let (b, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            let resp = resp.on_hover_text(tip).named(tip);
            style::tool_button(ui.painter(), b, &resp, Icon::GoToFile, &pal);
            open_json |= resp.clicked();
        });
    });
    let top = rect.min.y + 78.0;

    let q = wb.settings_query.to_lowercase();
    let group_of = |key: &str| key.split('.').next().unwrap_or("").to_string();
    let all = rustide_config::defaults::registry();
    let found: Vec<_> =
        all.iter().filter(|d| q.is_empty() || d.key.to_lowercase().contains(&q) || crate::i18n::tr(d.description).to_lowercase().contains(&q)).collect();
    let mut groups: Vec<(String, usize)> = Vec::new();
    for d in &found {
        let g = group_of(d.key);
        match groups.iter_mut().find(|x| x.0 == g) {
            Some(x) => x.1 += 1,
            None => groups.push((g, 1)),
        }
    }
    // The table of contents leaves when there is no room for it, as in VS Code.
    let toc = if w > 660.0 { 200.0 } else { 0.0 };
    if toc > 0.0 {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, top + 10.0), pos2(left + toc, rect.max.y))));
        c.set_clip_rect(rect);
        egui::ScrollArea::vertical().id_salt("settings-toc").auto_shrink([false, false]).show(&mut c, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let everything = (String::new(), found.len());
            for (g, n) in std::iter::once(&everything).chain(&groups) {
                let (r, resp) = ui.allocate_exact_size(vec2(toc - 16.0, 22.0), Sense::click());
                let title = if g.is_empty() { crate::i18n::t("Mais usadas").to_string() } else { group_title(g) };
                super::a11y::name(&resp, egui::WidgetType::Button, title.clone());
                let on = wb.settings_group == *g;
                let color = if on || resp.hovered() { pal.settings_header } else { pal.fg.gamma_multiply(0.9) };
                let font = if on { style::semibold(style::UI_FONT) } else { FontId::proportional(style::UI_FONT) };
                let text = if q.is_empty() { title } else { format!("{title} ({n})") };
                ui.painter().text(pos2(r.min.x + 10.0, r.center().y), egui::Align2::LEFT_CENTER, text, font, color);
                if resp.clicked() {
                    wb.settings_group = g.clone();
                }
            }
        });
    }
    let only = wb.settings_group.clone();
    let only = if groups.iter().any(|g| g.0 == only) { only } else { String::new() };
    let body = Rect::from_min_max(pos2(left + toc, top), pos2((left + w + 14.0).min(rect.max.x), rect.max.y));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(body));
    c.set_clip_rect(body.intersect(rect));
    egui::ScrollArea::vertical().id_salt(("settings-list", &only)).auto_shrink([false, false]).show(&mut c, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        if found.is_empty() {
            ui.add_space(16.0);
            ui.label(RichText::new(crate::i18n::t("Nenhuma configuração encontrada")).color(pal.desc));
        }
        let mut group = "-".to_string();
        // The page starts with the ones people change most, then has all of them in order.
        let common = COMMON.iter().filter(|_| only.is_empty() && q.is_empty()).filter_map(|k| all.iter().find(|d| d.key == *k)).map(|d| (d, true));
        let rest = found.iter().copied().filter(|d| only.is_empty() || group_of(d.key) == only).map(|d| (d, false));
        for (def, again) in common.chain(rest) {
            let g = if again { String::new() } else { group_of(def.key) };
            if g != group {
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new(if again { crate::i18n::t("Mais usadas").to_string() } else { group_title(&g) })
                            .font(style::semibold(26.0))
                            .color(pal.settings_header),
                    );
                });
                ui.add_space(4.0);
                group = g;
            }
            let cur = wb.settings.get(def.key);
            let modified = wb.settings.is_modified(def.key);
            let back = ui.painter().add(egui::Shape::Noop);
            let row = egui::Frame::NONE.inner_margin(egui::Margin { left: 14, right: 14, top: 10, bottom: 12 }).show(ui, |ui| {
                ui.push_id((def.key, again), |ui| {
                    ui.set_width(ui.available_width());
                    let (category, name) = setting_title(def.key);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(&format!("{category}: "), 0.0, egui::TextFormat::simple(style::semibold(style::UI_FONT), pal.fg.gamma_multiply(0.9)));
                    job.append(&name, 0.0, egui::TextFormat::simple(style::semibold(style::UI_FONT), pal.settings_header));
                    ui.label(job).on_hover_text(def.key);
                    let describe = |ui: &mut egui::Ui| {
                        ui.add(egui::Label::new(RichText::new(crate::i18n::tr(def.description)).size(style::UI_FONT).color(pal.fg.gamma_multiply(0.9))).wrap());
                    };
                    let control = 320.0f32.min(ui.available_width());
                    if let Value::Bool(b) = &cur {
                        // The box sits beside its description.
                        ui.spacing_mut().item_spacing.x = 5.0;
                        ui.horizontal_top(|ui| {
                            let mut v = *b;
                            let resp = style::checkbox(ui, &pal, &mut v, "");
                            super::a11y::name(&resp, egui::WidgetType::Checkbox, def.key);
                            if resp.changed() {
                                change = Some((def.key.into(), Value::Bool(v)));
                            }
                            ui.vertical(|ui| describe(ui));
                        });
                        return;
                    }
                    describe(ui);
                    ui.add_space(2.0);
                    match &cur {
                        Value::String(s) if !def.options.is_empty() || def.key == "workbench.colorTheme" => {
                            let opts: Vec<String> = if def.key == "workbench.colorTheme" {
                                wb.theme_labels().into_iter().map(|t| t.0).collect()
                            } else {
                                def.options.iter().map(|s| s.to_string()).collect()
                            };
                            egui::ComboBox::from_id_salt(def.key).icon(style::combo_arrow).selected_text(s).width(control).show_ui(ui, |ui| {
                                for o in opts {
                                    if ui.selectable_label(*s == o, &o).clicked() {
                                        change = Some((def.key.into(), Value::String(o)));
                                    }
                                }
                            });
                        }
                        Value::String(_) | Value::Number(_) => {
                            let now = cur.as_str().map(String::from).unwrap_or_else(|| cur.to_string());
                            let number = cur.is_number();
                            // What is being typed is kept until the field is left.
                            let id = egui::Id::new(("setting", def.key, again));
                            let mut v = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| now.clone());
                            let width = if number { 200.0f32.min(control) } else { ui.available_width().min(420.0) };
                            let resp = style::input(ui, &mut v, "", id, width, &mut []);
                            super::a11y::text_field(&resp, def.key, &v);
                            if resp.lost_focus() {
                                ui.data_mut(|d| d.remove::<String>(id));
                                // Something that is not a number goes back to what it was.
                                let typed = if number { parse_number(&v) } else { Some(Value::String(v.clone())) };
                                if let Some(x) = typed.filter(|_| v != now) {
                                    change = Some((def.key.into(), x));
                                }
                            } else if resp.has_focus() {
                                ui.data_mut(|d| d.insert_temp(id, v));
                            }
                        }
                        _ => {
                            if ui.link(crate::i18n::t("Editar no settings.json")).clicked() {
                                open_json = true;
                            }
                        }
                    }
                });
            });
            let r = row.response.rect;
            let over = ui.rect_contains_pointer(r);
            if over {
                ui.painter().set(back, egui::epaint::RectShape::filled(r, style::RADIUS_MEDIUM, pal.list_hover.gamma_multiply(0.5)));
            }
            if modified {
                ui.painter().vline(r.min.x + 5.0, r.min.y + 12.0..=r.max.y - 12.0, egui::Stroke::new(2.0_f32, pal.modified_mark));
            }
            if over && modified {
                let tip = crate::i18n::t("Voltar ao padrão");
                let b = Rect::from_min_size(pos2(r.max.x - 28.0, r.min.y + 6.0), vec2(22.0, 22.0));
                let resp = ui.interact(b, egui::Id::new(("reset", def.key, again)), Sense::click()).on_hover_text(tip).named(tip);
                style::tool_button(ui.painter(), b, &resp, Icon::Discard, &pal);
                if resp.clicked() {
                    change = Some((def.key.into(), Value::Null));
                }
            }
        }
        ui.add_space(24.0);
    });
    if open_json {
        wb.actions.push(Action::Run("workbench.action.openSettingsJson".into(), None));
    }
    if let Some((k, v)) = change {
        wb.save_setting(&k, v);
    }
}

/// What the settings page shows first.
const COMMON: &[&str] = &[
    "workbench.colorTheme",
    "editor.fontSize",
    "editor.fontFamily",
    "files.autoSave",
    "editor.formatOnSave",
    "editor.tabSize",
    "editor.wordWrap",
    "workbench.language",
];

impl Workbench {
    pub(super) fn save_setting(&mut self, key: &str, value: Value) {
        if let Err(e) = self.settings.set_user(key, value) {
            self.notify(super::Severity::Error, &crate::tf!("Não deu para salvar as configurações: {e}", "Couldn't save settings: {e}"));
        }
        self.pending_settings_apply = true;
    }

    /// The parts of the window, to show and hide.
    pub(super) fn customize_layout(&mut self) {
        use super::quick_input::PickItem;
        let t = crate::i18n::t;
        let shown = |on: bool| if on { t("Aparecendo") } else { t("Escondido") };
        let side = if self.side_bar_right() { t("À direita") } else { t("À esquerda") };
        let items = [
            ("Barra de atividades", shown(self.settings.bool("workbench.activityBar.visible", true)), "workbench.action.toggleActivityBarVisibility"),
            ("Barra lateral", shown(self.sidebar_visible), "workbench.action.toggleSidebarVisibility"),
            ("Painel", shown(self.panel_visible), "workbench.action.togglePanel"),
            ("Chat com a IA", shown(self.chat.visible), "workbench.action.chat.toggle"),
            ("Barra de status", shown(self.settings.bool("workbench.statusBar.visible", true)), "workbench.action.toggleStatusbarVisibility"),
            ("Lado da barra lateral", side, "workbench.action.toggleSidebarPosition"),
            ("Modo zen", shown(self.zen), "workbench.action.toggleZenMode"),
        ];
        let items = items.map(|(label, detail, cmd)| PickItem { label: t(label).into(), detail: detail.into(), action: Action::Run(cmd.into(), None) });
        self.open_picker(t("Personalizar layout"), items.into());
    }
}

fn parse_number(t: &str) -> Option<Value> {
    let t = t.trim().replace(',', ".");
    t.parse::<i64>().ok().map(Value::from).or_else(|| t.parse::<f64>().ok().filter(|x| x.is_finite()).map(Value::from))
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn keybindings_editor(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    let mut open_json = false;
    let inner = Rect::from_min_max(rect.min + vec2(24.0, 11.0), rect.max - vec2(10.0, 0.0));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    c.set_clip_rect(rect);
    c.horizontal(|ui| {
        let w = ui.available_width() - 34.0;
        style::input(ui, &mut wb.keybindings_query, crate::i18n::t("Digite para buscar nos atalhos"), egui::Id::new("keys-search"), w, &mut []);
        let tip = crate::i18n::t("Abrir atalhos (JSON)");
        let (b, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
        let resp = resp.on_hover_text(tip).named(tip);
        style::tool_button(ui.painter(), b, &resp, Icon::GoToFile, &pal);
        open_json = resp.clicked();
    });
    c.add_space(6.0);
    let q = wb.keybindings_query.to_lowercase();
    let rows: Vec<(&str, String, &rustide_config::keybindings::Binding)> = wb
        .keybindings
        .bindings
        .iter()
        .rev()
        .map(|b| {
            let title = super::commands::COMMANDS.iter().find(|c| c.0 == b.command).map(|c| crate::i18n::t(c.1)).unwrap_or(&b.command);
            (title, b.keys.iter().map(|k| k.label()).collect::<Vec<_>>().join(" "), b)
        })
        .filter(|(t, k, b)| q.is_empty() || t.to_lowercase().contains(&q) || b.command.to_lowercase().contains(&q) || k.to_lowercase().contains(&q))
        .collect();
    let w = c.available_width() - 12.0;
    // Command, keys, when, source.
    let cols = [0.0, w * 0.38, w * 0.62, w * 0.88, w];
    let cell = |p: &egui::Painter, r: Rect, k: usize, text: &str, font: FontId, color: egui::Color32| {
        let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat::simple(font, color));
        job.wrap = egui::text::TextWrapping::truncate_at_width((cols[k + 1] - cols[k] - 16.0).max(20.0));
        let g = p.layout_job(job);
        p.galley(pos2(r.min.x + cols[k] + 10.0, r.center().y - g.size().y / 2.0), g, color);
    };
    let (h, _) = c.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    for (k, t) in [crate::i18n::t("Comando"), crate::i18n::t("Atalho"), crate::i18n::t("Quando"), crate::i18n::t("Código")].into_iter().enumerate() {
        cell(c.painter(), h, k, t, style::semibold(style::UI_FONT), pal.fg);
    }
    c.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("keys").auto_shrink([false, false]).show_rows(&mut c, 24.0, rows.len(), |ui, range| {
        for i in range {
            let (title, keys, b) = &rows[i];
            let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
            super::a11y::name(&resp, egui::WidgetType::Label, format!("{title}: {keys}"));
            if resp.hovered() {
                ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.list_hover);
            } else if i % 2 == 0 {
                ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.list_hover.gamma_multiply(0.35));
            }
            cell(ui.painter(), r, 0, title, FontId::proportional(style::UI_FONT), pal.fg);
            let end = style::kbd_width(ui.painter(), keys);
            style::kbd(ui.painter(), pos2(r.min.x + cols[1] + 10.0 + end, r.center().y), keys, &pal);
            cell(ui.painter(), r, 2, b.when.as_deref().unwrap_or("—"), FontId::monospace(12.0), pal.desc);
            cell(ui.painter(), r, 3, b.source, FontId::proportional(style::UI_FONT), pal.desc);
            resp.on_hover_text(&b.command);
        }
    });
    if open_json {
        wb.actions.push(Action::Run("workbench.action.openGlobalKeybindingsFile".into(), None));
    }
}

pub fn welcome(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    let w = ((rect.width() * 0.9).min(1200.0) - 78.0).max(240.0);
    let inner = Rect::from_min_size(pos2(rect.center().x - w / 2.0, rect.min.y), vec2(w, rect.height()));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(rect);
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("welcome").show(&mut child, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space((rect.height() * 0.155).clamp(16.0, 140.0));
        ui.label(RichText::new("Open RustIDE").font(style::semibold(26.0)).color(pal.fg));
        ui.label(RichText::new(crate::i18n::t("Editor de código nativo, feito em Rust.")).font(style::semibold(18.0)).color(pal.desc));
        ui.add_space(18.0);
        let two = w >= 560.0;
        let col = if two { w * 0.4615 } else { w };
        let mut acts: Vec<Action> = Vec::new();
        let start = |ui: &mut egui::Ui, acts: &mut Vec<Action>| {
            section_title(ui, &pal, crate::i18n::t("Começar"));
            for (icon, label, cmd) in [
                ("new-file", crate::i18n::t("Novo arquivo"), "workbench.action.files.newUntitledFile"),
                ("go-to-file", crate::i18n::t("Abrir arquivo"), "workbench.action.files.openFile"),
                ("folder-opened", crate::i18n::t("Abrir pasta"), "workbench.action.files.openFolder"),
                ("source-control", crate::i18n::t("Clonar um repositório"), "git.clone"),
                ("terminal", crate::i18n::t("Mostrar todos os comandos"), "workbench.action.showCommands"),
            ] {
                if link_row(ui, &pal, Some(icon), label, "") {
                    acts.push(Action::Run(cmd.into(), None));
                }
            }
            ui.add_space(16.0);
            section_title(ui, &pal, crate::i18n::t("Recentes"));
            if wb.recent.is_empty() {
                ui.add_space(3.0);
                ui.label(RichText::new(crate::i18n::t("Nenhuma pasta recente. As pastas que você abrir aparecem aqui.")).color(pal.desc));
            }
            for f in wb.recent.iter().take(5) {
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.to_string_lossy().into_owned());
                let parent = f.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                if link_row(ui, &pal, None, &name, &parent) {
                    acts.push(Action::Open { path: f.clone(), pos: None, preview: false });
                }
            }
        };
        let guide = |ui: &mut egui::Ui, acts: &mut Vec<Action>| {
            section_title(ui, &pal, crate::i18n::t("Personalizar"));
            ui.add_space(8.0);
            for (icon, title, text, cmd) in [
                (
                    "chat-sparkle",
                    crate::i18n::t("Escolha seu provedor de IA"),
                    crate::i18n::t("Claude, GPT, OpenRouter e outros, com a sua conta."),
                    "workbench.action.chat.providers",
                ),
                ("symbol-color", crate::i18n::t("Tema de cor"), crate::i18n::t("Cada tema aparece enquanto você escolhe."), "workbench.action.selectTheme"),
                ("extensions", crate::i18n::t("Extensões"), crate::i18n::t("Temas, linguagens e ferramentas do Open VSX."), "workbench.view.extensions"),
                (
                    "keyboard",
                    crate::i18n::t("Atalhos de teclado"),
                    crate::i18n::t("Os mesmos do VS Code, e dá para trocar."),
                    "workbench.action.openGlobalKeybindings",
                ),
            ] {
                if card_row(ui, &pal, icon, title, text) {
                    acts.push(Action::Run(cmd.into(), None));
                }
                ui.add_space(16.0);
            }
        };
        if two {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui(vec2(col, 0.0), |ui| ui.vertical(|ui| start(ui, &mut acts)));
                ui.add_space(w - 2.0 * col);
                ui.allocate_ui(vec2(col, 0.0), |ui| ui.vertical(|ui| guide(ui, &mut acts)));
            });
        } else {
            start(ui, &mut acts);
            ui.add_space(24.0);
            guide(ui, &mut acts);
        }
        // At the bottom of the page, or after the rest when there is no room.
        ui.add_space((rect.height() - ui.min_rect().height() - 44.0).max(16.0));
        let label = crate::i18n::t("Mostrar esta página ao abrir");
        let g = ui.painter().layout_no_wrap(label.into(), FontId::proportional(style::UI_FONT), pal.fg);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.add_space((w - g.size().x - 26.0) / 2.0);
            let mut on = wb.settings.string("workbench.startupEditor") != "none";
            if style::checkbox(ui, &pal, &mut on, label).changed() {
                acts.push(Action::Run("_rustide.welcomeOnStartup".into(), Some(on.into())));
            }
        });
        ui.add_space(16.0);
        wb.actions.extend(acts);
    });
}

fn section_title(ui: &mut egui::Ui, pal: &style::Palette, text: &str) {
    ui.label(RichText::new(text).font(style::semibold(18.0)).color(pal.fg));
    ui.add_space(5.0);
}

/// A link with its icon, and a dimmed path after it.
fn link_row(ui: &mut egui::Ui, pal: &style::Palette, icon: Option<&str>, label: &str, hint: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if icon.is_some() { 30.0 } else { 26.0 }), Sense::click());
    super::a11y::name(&resp, egui::WidgetType::Button, label);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut x = r.min.x + 2.0;
    if let Some(i) = icon {
        super::icons::paint_named(ui.painter(), Rect::from_center_size(pos2(x + 10.0, r.center().y), vec2(20.0, 20.0)), i, pal.link);
        x += 28.0;
    }
    let text = |ui: &egui::Ui, x: f32, t: &str, color: egui::Color32| {
        let mut job = egui::text::LayoutJob::single_section(t.to_string(), egui::TextFormat::simple(FontId::proportional(style::UI_FONT), color));
        job.wrap = egui::text::TextWrapping::truncate_at_width((r.max.x - x).max(20.0));
        let g = ui.painter().layout_job(job);
        let end = x + g.size().x;
        ui.painter().galley(pos2(x, r.center().y - g.size().y / 2.0), g, color);
        end
    };
    let end = text(ui, x, label, pal.link);
    if resp.hovered() || resp.has_focus() {
        ui.painter().hline(x..=end, r.center().y + 8.0, egui::Stroke::new(1.0_f32, pal.link));
    }
    if !hint.is_empty() {
        text(ui, end + 16.0, hint, pal.fg);
    }
    resp.clicked()
}

/// A tile with an icon, a title and what it is for.
fn card_row(ui: &mut egui::Ui, pal: &style::Palette, icon: &str, title: &str, text: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 59.0), Sense::click());
    super::a11y::name(&resp, egui::WidgetType::Button, title);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if resp.hovered() { style::over(pal.list_hover, pal.widget_bg) } else { pal.widget_bg };
    ui.painter().rect_filled(r, style::RADIUS_MEDIUM, fill);
    if resp.has_focus() {
        ui.painter().rect_stroke(r, style::RADIUS_MEDIUM, egui::Stroke::new(1.0_f32, pal.focus), egui::StrokeKind::Inside);
    }
    super::icons::paint_named(ui.painter(), Rect::from_center_size(pos2(r.min.x + 16.0, r.min.y + 17.0), vec2(20.0, 20.0)), icon, pal.link);
    let p = ui.painter().with_clip_rect(r.shrink(6.0));
    p.text(pos2(r.min.x + 34.0, r.min.y + 17.0), egui::Align2::LEFT_CENTER, title, style::semibold(style::UI_FONT), pal.fg);
    p.text(pos2(r.min.x + 34.0, r.min.y + 38.0), egui::Align2::LEFT_CENTER, text, FontId::proportional(style::UI_FONT), pal.fg);
    resp.clicked()
}

/// The page of an extension: installed, or only known from the registry.
pub fn extension_details(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect, id: &str) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    let installed = wb.extensions.iter().find(|x| x.id.eq_ignore_ascii_case(id)).cloned();
    // Only the page of one that is not installed needs the registry.
    let asking = installed.is_none() && wb.market_details(id);
    let listing = wb.listing(id).cloned();
    let (name, version, description, publisher) = match (&installed, &listing) {
        (Some(e), _) => (e.display_name.clone(), e.version.clone(), e.description.clone(), e.publisher.clone()),
        (None, Some(l)) => (l.display_name.clone(), l.version.clone(), l.description.clone(), id.split('.').next().unwrap_or("").to_string()),
        _ => return,
    };
    let local = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let logo = installed.as_ref().and_then(|e| e.icon.as_deref().map(local)).or_else(|| listing.as_ref().and_then(|l| l.icon_url.clone()));
    let own = installed.as_ref().is_some_and(|e| e.path.starts_with(rustide_config::paths::extensions_dir()));
    let off = wb.settings.get("extensions.disabled").as_array().is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(id))));

    let mut head = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(rect.min + vec2(20.0, 20.0), pos2(rect.max.x - 20.0, rect.max.y))));
    head.set_clip_rect(rect);
    head.horizontal_top(|ui| {
        let side = if rect.width() < 560.0 { 64.0 } else { 128.0 };
        let (r, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        super::media::logo(ui.painter(), r, logo.as_deref());
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&name).font(style::semibold(26.0)).color(pal.fg));
                ui.label(RichText::new(format!("v{version}")).size(12.0).color(pal.desc));
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let small = |ui: &mut egui::Ui, icon: Icon, color: egui::Color32| {
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    super::icons::paint(ui.painter(), r, icon, color);
                };
                if listing.as_ref().is_some_and(|l| l.verified) {
                    small(ui, Icon::Verified, pal.verified);
                }
                ui.label(RichText::new(&publisher).size(14.0).color(pal.fg));
                if let Some(l) = &listing {
                    ui.separator();
                    small(ui, Icon::CloudDownload, pal.fg);
                    ui.label(RichText::new(super::marketplace::short_count(l.downloads)).size(14.0).color(pal.fg));
                    if let Some(v) = l.rating {
                        ui.separator();
                        for k in 0..5 {
                            let left = v - k as f32;
                            let icon = if left >= 0.75 {
                                Icon::StarFull
                            } else if left >= 0.25 {
                                Icon::StarHalf
                            } else {
                                Icon::StarEmpty
                            };
                            small(ui, icon, pal.stars);
                        }
                        ui.label(RichText::new(format!("({})", l.reviews)).size(14.0).color(pal.desc));
                    }
                }
            });
            ui.add(egui::Label::new(RichText::new(&description).size(14.0).color(pal.fg)).wrap());
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(l) = &listing {
                    let (label, enabled) = wb.install_state(id);
                    if (enabled || installed.is_none()) && style::button(ui, label, enabled, None).clicked() && enabled {
                        wb.market_install(l.clone());
                    }
                }
                if let Some(e) = installed.as_ref().filter(|_| own) {
                    let text = if off { crate::i18n::t("Habilitar") } else { crate::i18n::t("Desabilitar") };
                    if e.main.is_some() && style::button(ui, text, off, None).clicked() {
                        wb.set_extension_enabled(&e.id, off);
                    }
                    if style::button(ui, crate::i18n::t("Desinstalar"), false, None).clicked() {
                        wb.actions.push(Action::Run("_extensions.uninstall".into(), Some(Value::String(e.id.clone()))));
                    }
                }
                if let Some(t) = installed.as_ref().and_then(|e| e.themes.first()) {
                    if style::button(ui, crate::i18n::t("Definir tema de cor"), false, None).clicked() {
                        let _ = wb.settings.set_user("workbench.colorTheme", Value::String(t.label.clone()));
                        wb.pending_settings_apply = true;
                    }
                }
            });
            if let Some(e) = &installed {
                ui.label(RichText::new(extension_state(wb, e, off)).size(12.0).color(pal.desc));
            }
        });
    });
    head.add_space(14.0);
    // Details and features, as tabs over a line.
    head.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        for (on, text) in [(false, crate::i18n::t("Detalhes")), (true, crate::i18n::t("Recursos"))] {
            if on && installed.is_none() {
                continue;
            }
            let chosen = installed.is_none() || wb.ext_features == on;
            let color = if chosen { pal.settings_header } else { pal.desc };
            let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(style::UI_FONT), color);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x, 28.0), Sense::click());
            super::a11y::name(&resp, egui::WidgetType::Button, text);
            ui.painter().galley(r.center() - g.size() / 2.0, g, color);
            if chosen {
                ui.painter().hline(r.x_range(), r.max.y - 1.0, egui::Stroke::new(1.0_f32, color));
            }
            if resp.clicked() {
                wb.ext_features = on;
            }
        }
    });
    let y = head.min_rect().max.y;
    ui.painter().hline(rect.x_range(), y, egui::Stroke::new(1.0_f32, pal.group_border));
    let side = if rect.width() > 820.0 { 260.0 } else { 0.0 };
    let body = Rect::from_min_max(pos2(rect.min.x + 24.0, y + 1.0), pos2(rect.max.x - side - 14.0, rect.max.y));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(body));
    c.set_clip_rect(body.intersect(rect));
    egui::ScrollArea::vertical().id_salt(("extension", id, wb.ext_features)).auto_shrink([false, false]).show(&mut c, |ui| {
        ui.set_max_width((body.width() - 16.0).min(882.0));
        ui.add_space(14.0);
        match installed.as_ref().filter(|_| wb.ext_features) {
            Some(e) => extension_features(ui, &pal, e),
            None => {
                let readme = installed.as_ref().and_then(|e| readme_file(&e.path)).or_else(|| listing.as_ref().and_then(|l| l.readme_url.clone()));
                match readme.map(|r| super::media::text(ui.ctx(), &r)) {
                    None if asking => {
                        ui.label(RichText::new(crate::i18n::t("Carregando…")).color(pal.desc));
                    }
                    Some(None) => {
                        ui.label(RichText::new(crate::i18n::t("Carregando…")).color(pal.desc));
                    }
                    Some(Some(t)) if !t.trim().is_empty() => super::markdown::show(ui, &t, 14.0, false),
                    _ => {
                        ui.label(RichText::new(crate::i18n::t("Esta extensão não tem README.")).color(pal.desc));
                    }
                }
            }
        }
        ui.add_space(24.0);
    });
    if side > 0.0 {
        ui.painter().vline(rect.max.x - side, y..=rect.max.y, egui::Stroke::new(1.0_f32, pal.group_border));
        let r = Rect::from_min_max(pos2(rect.max.x - side + 18.0, y + 14.0), rect.max - vec2(14.0, 0.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
        c.set_clip_rect(rect);
        c.label(RichText::new(if installed.is_some() { crate::i18n::t("Instalação") } else { "Open VSX" }).font(style::semibold(15.0)).color(pal.fg));
        c.add_space(4.0);
        let mut rows = vec![(crate::i18n::t("Identificador"), id.to_string()), (crate::i18n::t("Versão"), version)];
        if let Some(l) = listing.as_ref().filter(|_| installed.is_none()) {
            rows.push((crate::i18n::t("Downloads"), super::marketplace::short_count(l.downloads)));
        }
        if installed.is_some() {
            let from = if own { crate::i18n::t("instalada aqui") } else { crate::i18n::t("lida do VS Code") };
            rows.push((crate::i18n::t("Origem"), from.to_string()));
        }
        for (k, v) in rows {
            c.label(RichText::new(k).size(12.0).color(pal.desc));
            c.add(egui::Label::new(RichText::new(v).size(12.0).color(pal.fg)).wrap());
            c.add_space(4.0);
        }
        if let Some(e) = &installed {
            if c.link(RichText::new(crate::i18n::t("Mostrar na pasta do sistema")).size(12.0)).clicked() {
                super::commands::reveal_in_os(&e.path);
            }
        }
    }
}

fn readme_file(dir: &std::path::Path) -> Option<String> {
    ["README.md", "readme.md", "Readme.md"].iter().map(|n| dir.join(n)).find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

/// Whether the code of an extension runs, and why not when it does not.
fn extension_state(wb: &Workbench, e: &rustide_extensions::Extension, off: bool) -> &'static str {
    let runs = super::ext_host::runnable(wb).iter().any(|x| x.id == e.id);
    match (&e.main, runs, wb.ext_host.as_ref().is_some_and(|h| h.alive)) {
        (None, _, _) => crate::i18n::t("Só contribuições declarativas (temas, linguagens, configurações)."),
        (Some(_), false, _) if off => crate::i18n::t("Desabilitada neste perfil: o código dela não roda."),
        (Some(_), true, true) => crate::i18n::t("Código rodando no processo das extensões."),
        (Some(_), true, false) => crate::i18n::t("Tem código; ele roda quando o Node.js estiver disponível."),
        (Some(_), false, _) => crate::i18n::t("Tem código, mas não roda: só as extensões instaladas no Open RustIDE rodam (extensions.runCode)."),
    }
}

/// What the extension contributes, by kind.
fn extension_features(ui: &mut egui::Ui, pal: &style::Palette, e: &rustide_extensions::Extension) {
    let title = |ui: &mut egui::Ui, t: &str, n: usize| {
        ui.label(RichText::new(format!("{t} ({n})")).font(style::semibold(15.0)).color(pal.fg));
        ui.add_space(4.0);
    };
    let line = |ui: &mut egui::Ui, a: &str, b: &str| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(a).size(style::UI_FONT).color(pal.fg));
            ui.label(RichText::new(b).monospace().size(12.0).color(pal.desc));
        });
    };
    if !e.themes.is_empty() {
        title(ui, crate::i18n::t("Temas de cor"), e.themes.len());
        e.themes.iter().for_each(|t| line(ui, &t.label, ""));
        ui.add_space(12.0);
    }
    if !e.languages.is_empty() {
        title(ui, crate::i18n::t("Linguagens"), e.languages.len());
        e.languages.iter().for_each(|l| line(ui, &l.id, &l.extensions.join(" ")));
        ui.add_space(12.0);
    }
    if !e.commands.is_empty() {
        title(ui, crate::i18n::t("Comandos"), e.commands.len());
        e.commands.iter().for_each(|(c, t)| line(ui, t, c));
        ui.add_space(12.0);
    }
    if !e.keybindings.is_empty() {
        title(ui, crate::i18n::t("Atalhos de teclado"), e.keybindings.len());
        e.keybindings.iter().for_each(|(k, c, _)| line(ui, k, c));
        ui.add_space(12.0);
    }
    ui.label(
        RichText::new(crate::tf!(
            "{} gramáticas · {} arquivos de snippets · {} configurações",
            "{} grammars · {} snippet files · {} settings",
            e.grammars.len(),
            e.snippets,
            e.settings
        ))
        .color(pal.desc),
    );
}

/// An editor area with nothing open: the mark and the main shortcuts.
pub fn empty_group(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    let rows = [
        ("chat-sparkle", crate::i18n::t("Abrir o chat"), "workbench.action.chat.toggle"),
        ("list-selection", crate::i18n::t("Mostrar todos os comandos"), "workbench.action.showCommands"),
        ("search", crate::i18n::t("Localizar nos arquivos"), "workbench.view.search"),
    ];
    // Beside other groups only the mark is shown, as in VS Code.
    let alone = wb.groups.len() == 1 && rect.height() > 478.0;
    let w = (rect.width() - 48.0).min(if alone { 320.0 } else { 200.0 });
    let mark = w.min(256.0).min(rect.height() - 70.0);
    let tall = mark + if alone { 24.0 + rows.len() as f32 * 28.0 } else { 0.0 };
    let mut y = rect.center().y - tall / 2.0;
    if mark >= 40.0 {
        super::chrome::paint_mark_faint(ui.painter(), Rect::from_center_size(pos2(rect.center().x, y + mark / 2.0), vec2(mark, mark)), &pal);
    }
    y += mark + 24.0;
    for (icon, label, cmd) in rows.into_iter().filter(|_| alone && w > 240.0) {
        let r = Rect::from_min_size(pos2(rect.center().x - w / 2.0, y), vec2(w, 28.0));
        y += 28.0;
        let resp = ui.interact(r, egui::Id::new(("watermark", cmd)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        super::a11y::name(&resp, egui::WidgetType::Button, label);
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.surface);
        }
        super::icons::paint_named(ui.painter(), Rect::from_center_size(pos2(r.min.x + 16.0, r.center().y), vec2(16.0, 16.0)), icon, pal.desc);
        ui.painter().text(pos2(r.min.x + 32.0, r.center().y), egui::Align2::LEFT_CENTER, label, FontId::proportional(style::UI_FONT), pal.fg);
        if let Some(k) = wb.keybindings.label_for(cmd) {
            style::kbd(ui.painter(), pos2(r.max.x - 8.0, r.center().y), &k, &pal);
        }
        if resp.clicked() {
            wb.actions.push(Action::Run(cmd.into(), None));
        }
    }
}

/// Section titles of the settings editor, by the first segment of the key.
fn group_title(g: &str) -> String {
    match g {
        "editor" => "Editor".into(),
        "files" => crate::i18n::t("Arquivos").into(),
        "search" => crate::i18n::t("Busca").into(),
        "terminal" => "Terminal".into(),
        "workbench" => crate::i18n::t("Aparência").into(),
        "window" => crate::i18n::t("Janela").into(),
        "git" => "Git".into(),
        "scm" => crate::i18n::t("Controle de versão").into(),
        "lsp" => crate::i18n::t("Servidores de linguagem").into(),
        "extensions" => crate::i18n::t("Extensões").into(),
        "update" => crate::i18n::t("Atualizações").into(),
        "debug" => crate::i18n::t("Depuração").into(),
        "ai" => crate::i18n::t("IA").into(),
        "testing" => crate::i18n::t("Testes").into(),
        "remote" => crate::i18n::t("Outros computadores").into(),
        other => capitalize(other),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_typed_in_settings() {
        assert_eq!(super::parse_number(" 14 "), Some(14.into()));
        assert_eq!(super::parse_number("1,5"), Some(1.5.into()));
        assert_eq!(super::parse_number("dez"), None);
    }

    #[test]
    fn titles_of_settings() {
        assert_eq!(super::setting_title("editor.wordWrap"), ("Editor".into(), "Word Wrap".into()));
        assert_eq!(super::setting_title("terminal.integrated.fontSize"), ("Terminal › Integrated".into(), "Font Size".into()));
    }
}
