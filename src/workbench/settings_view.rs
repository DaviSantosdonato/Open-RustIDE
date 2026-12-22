//! Editors that are not text: Settings UI, Keyboard Shortcuts, Welcome, extension details.

use super::icons::Icon;
use super::sidebar::primary_button;
use super::style;
use super::{Action, Workbench};
use eframe::egui::{self, pos2, vec2, FontId, Rect, RichText, Sense};
use serde_json::Value;

fn page(ui: &mut egui::Ui, rect: Rect, bg: egui::Color32, f: impl FnOnce(&mut egui::Ui)) {
    ui.painter().rect_filled(rect, 0.0, bg);
    // A centred column: long lines are hard to read on wide screens.
    let w = (rect.width() - 48.0).clamp(240.0, 880.0);
    let inner = Rect::from_min_size(pos2(rect.center().x - w / 2.0, rect.min.y + 16.0), vec2(w, rect.height() - 16.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(rect);
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(rect.min.x as i32).show(&mut child, |ui| f(ui));
}

pub fn settings_editor(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    let mut change: Option<(String, Value)> = None;
    let mut open_json = false;
    page(ui, rect, pal.editor_bg, |ui| {
        ui.label(RichText::new(crate::i18n::t("Configurações")).font(style::semibold(22.0)).color(pal.fg));
        ui.label(RichText::new(crate::tf!("Salvas em {}", "Saved in {}", wb.settings.user_file.display())).size(11.5).color(pal.desc));
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut wb.settings_query)
                    .hint_text(egui::RichText::new(crate::i18n::t("Buscar configurações")).color(pal.desc))
                    .margin(vec2(10.0, 7.0))
                    .desired_width((ui.available_width() - 200.0).max(120.0)),
            );
            if ui.button(crate::i18n::t("Abrir como JSON")).clicked() {
                open_json = true;
            }
        });
        ui.add_space(6.0);
        let q = wb.settings_query.to_lowercase();
        let mut group = String::new();
        for def in rustide_config::defaults::registry() {
            if !q.is_empty() && !def.key.to_lowercase().contains(&q) && !def.description.to_lowercase().contains(&q) {
                continue;
            }
            let g = def.key.split('.').next().unwrap_or("").to_string();
            if g != group {
                ui.add_space(18.0);
                ui.label(RichText::new(group_title(&g)).font(style::semibold(15.0)).color(pal.fg));
                ui.add_space(6.0);
                group = g;
            }
            let cur = wb.settings.get(def.key);
            let modified = wb.settings.is_modified(def.key);
            egui::Frame::NONE
                .fill(pal.sidebar_bg)
                .stroke(egui::Stroke::new(1.0_f32, if modified { pal.accent_subtle } else { pal.card_border }))
                .corner_radius(style::RADIUS_CONTROL)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let control_w = 280.0f32.min(ui.available_width() * 0.45);
                        let left =
                            ui.allocate_ui_with_layout(vec2(ui.available_width() - control_w - 12.0, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                ui.horizontal(|ui| {
                                    if modified {
                                        ui.label(RichText::new("●").size(10.0).color(pal.accent_ink));
                                    }
                                    ui.add(
                                        egui::Label::new(RichText::new(def.description.trim_end_matches('.')).font(style::semibold(13.0)).color(pal.fg)).wrap(),
                                    );
                                });
                                ui.label(RichText::new(def.key).monospace().size(11.0).color(pal.desc));
                                if modified && ui.link(RichText::new(crate::i18n::t("Voltar ao padrão")).size(11.5)).clicked() {
                                    change = Some((def.key.into(), Value::Null));
                                }
                            });
                        // Bound the control column to the text's height, so the card hugs its content.
                        let h = left.response.rect.height().max(28.0);
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), h), egui::Layout::right_to_left(egui::Align::Center), |ui| match &cur {
                            Value::Bool(b) => {
                                let mut v = *b;
                                let label = if v { crate::i18n::t("Ligado") } else { crate::i18n::t("Desligado") };
                                if ui.checkbox(&mut v, label).changed() {
                                    change = Some((def.key.into(), Value::Bool(v)));
                                }
                            }
                            Value::Number(n) => {
                                let mut v = n.as_f64().unwrap_or(0.0);
                                if ui.add(egui::DragValue::new(&mut v).speed(1.0)).changed() {
                                    let val = if n.is_f64() { serde_json::json!(v) } else { serde_json::json!(v.round() as i64) };
                                    change = Some((def.key.into(), val));
                                }
                            }
                            Value::String(s) if !def.options.is_empty() || def.key == "workbench.colorTheme" => {
                                let opts: Vec<String> = if def.key == "workbench.colorTheme" {
                                    wb.theme_labels().into_iter().map(|t| t.0).collect()
                                } else {
                                    def.options.iter().map(|s| s.to_string()).collect()
                                };
                                egui::ComboBox::from_id_salt(def.key).selected_text(s).width(control_w).show_ui(ui, |ui| {
                                    for o in opts {
                                        if ui.selectable_label(*s == o, &o).clicked() {
                                            change = Some((def.key.into(), Value::String(o)));
                                        }
                                    }
                                });
                            }
                            Value::String(s) => {
                                let mut v = s.clone();
                                if ui.add(egui::TextEdit::singleline(&mut v).desired_width(control_w)).lost_focus() && v != *s {
                                    change = Some((def.key.into(), Value::String(v)));
                                }
                            }
                            _ => {
                                if ui.link(crate::i18n::t("Editar no settings.json")).clicked() {
                                    open_json = true;
                                }
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
        ui.add_space(24.0);
    });
    if open_json {
        wb.actions.push(Action::Run("workbench.action.openSettingsJson".into(), None));
    }
    if let Some((k, v)) = change {
        if let Err(e) = wb.settings.set_user(&k, v) {
            wb.notify(super::Severity::Error, &crate::tf!("Não deu para salvar as configurações: {e}", "Couldn't save settings: {e}"));
        }
        wb.pending_settings_apply = true;
    }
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
    let mut open_json = false;
    page(ui, rect, pal.editor_bg, |ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut wb.keybindings_query)
                    .hint_text(egui::RichText::new(crate::i18n::t("Digite para buscar nos atalhos")).color(pal.desc))
                    .desired_width(ui.available_width() - 220.0),
            );
            if ui.button(crate::i18n::t("Abrir atalhos (JSON)")).clicked() {
                open_json = true;
            }
        });
        ui.add_space(8.0);
        let q = wb.keybindings_query.to_lowercase();
        egui::Grid::new("kb-grid").striped(true).num_columns(4).spacing(vec2(24.0, 6.0)).show(ui, |ui| {
            for h in [crate::i18n::t("Comando"), crate::i18n::t("Atalho"), crate::i18n::t("Quando"), crate::i18n::t("Código")] {
                ui.label(RichText::new(h).strong());
            }
            ui.end_row();
            for b in wb.keybindings.bindings.iter().rev() {
                let title = super::commands::COMMANDS.iter().find(|c| c.0 == b.command).map(|c| crate::i18n::t(c.1)).unwrap_or(&b.command);
                let keys = b.keys.iter().map(|k| k.label()).collect::<Vec<_>>().join(" ");
                if !q.is_empty() && !title.to_lowercase().contains(&q) && !b.command.contains(&q) && !keys.to_lowercase().contains(&q) {
                    continue;
                }
                ui.label(RichText::new(title).color(pal.fg)).on_hover_text(&b.command);
                ui.label(RichText::new(keys).monospace().color(pal.list_highlight));
                ui.label(RichText::new(b.when.clone().unwrap_or_default()).size(12.0).color(pal.desc));
                ui.label(RichText::new(b.source).size(12.0).color(pal.desc));
                ui.end_row();
            }
        });
    });
    if open_json {
        wb.actions.push(Action::Run("workbench.action.openGlobalKeybindingsFile".into(), None));
    }
}

pub fn welcome(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    // One centred column, at most 720 px wide; at narrow widths it simply takes the space.
    let w = (rect.width() - 64.0).clamp(280.0, 720.0);
    let inner = Rect::from_min_size(pos2(rect.center().x - w / 2.0, rect.min.y), vec2(w, rect.height()));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(rect);
    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("welcome").show(&mut child, |ui| {
        ui.add_space((rect.height() * 0.09).clamp(24.0, 88.0));
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
            super::chrome::paint_mark(ui.painter(), r);
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(RichText::new("Open RustIDE").font(style::semibold(30.0)).color(pal.fg));
                ui.label(RichText::new(crate::i18n::t("Editor de código nativo, feito em Rust.")).size(15.0).color(pal.desc));
            });
        });
        ui.add_space(32.0);
        let two = w >= 640.0;
        let col = if two { (w - 32.0) / 2.0 } else { w };
        let kb = &wb.keybindings;
        let mut acts: Vec<Action> = Vec::new();
        let start = |ui: &mut egui::Ui, acts: &mut Vec<Action>| {
            section_title(ui, &pal, crate::i18n::t("Começar"));
            for (icon, label, cmd) in [
                (Icon::NewFile, crate::i18n::t("Novo arquivo"), "workbench.action.files.newUntitledFile"),
                (Icon::Files, crate::i18n::t("Abrir arquivo"), "workbench.action.files.openFile"),
                (Icon::NewFolder, crate::i18n::t("Abrir pasta"), "workbench.action.files.openFolder"),
                (Icon::Search, crate::i18n::t("Mostrar todos os comandos"), "workbench.action.showCommands"),
            ] {
                let key = kb.label_for(cmd).unwrap_or_default();
                if action_row(ui, &pal, icon, label, &key) {
                    acts.push(Action::Run(cmd.into(), None));
                }
            }
            ui.add_space(20.0);
            section_title(ui, &pal, crate::i18n::t("Personalizar"));
            for (icon, label, cmd) in [
                (Icon::Split, crate::i18n::t("Tema de cor"), "workbench.action.selectTheme"),
                (Icon::Gear, crate::i18n::t("Configurações"), "workbench.action.openSettings"),
                (Icon::Remote, crate::i18n::t("Atalhos de teclado"), "workbench.action.openGlobalKeybindings"),
            ] {
                let key = kb.label_for(cmd).unwrap_or_default();
                if action_row(ui, &pal, icon, label, &key) {
                    acts.push(Action::Run(cmd.into(), None));
                }
            }
        };
        let recent: Vec<_> = wb.recent.iter().take(8).cloned().collect();
        let recents = |ui: &mut egui::Ui, acts: &mut Vec<Action>| {
            section_title(ui, &pal, crate::i18n::t("Recentes"));
            if recent.is_empty() {
                ui.label(RichText::new(crate::i18n::t("Nenhuma pasta recente. As pastas que você abrir aparecem aqui.")).color(pal.desc));
            }
            for f in &recent {
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.to_string_lossy().into_owned());
                let parent = f.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                if action_row(ui, &pal, Icon::Files, &name, &parent) {
                    acts.push(Action::Open { path: f.clone(), pos: None, preview: false });
                }
            }
        };
        if two {
            ui.horizontal_top(|ui| {
                ui.allocate_ui(vec2(col, 0.0), |ui| ui.vertical(|ui| start(ui, &mut acts)));
                ui.add_space(32.0);
                ui.allocate_ui(vec2(col, 0.0), |ui| ui.vertical(|ui| recents(ui, &mut acts)));
            });
        } else {
            start(ui, &mut acts);
            ui.add_space(20.0);
            recents(ui, &mut acts);
        }
        wb.actions.extend(acts);
    });
}

fn section_title(ui: &mut egui::Ui, pal: &style::Palette, text: &str) {
    ui.label(RichText::new(text).font(style::semibold(13.0)).color(pal.desc));
    ui.add_space(6.0);
}

/// A full-width row with an icon, a label and a dimmed hint on the right (shortcut or path).
fn action_row(ui: &mut egui::Ui, pal: &style::Palette, icon: Icon, label: &str, hint: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    super::a11y::name(&resp, egui::WidgetType::Button, label);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().rect_filled(r, style::RADIUS_BUTTON as f32, pal.list_hover);
    }
    let fg = if resp.hovered() { pal.fg } else { pal.sidebar_fg };
    super::icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + 18.0, r.center().y), vec2(16.0, 16.0)), icon, pal.focus);
    // The hint (shortcut or path) is laid out first so the label only gives up the room it needs.
    let is_key = super::quick_input::looks_like_shortcut(hint);
    let hint_g = (!hint.is_empty() && !is_key).then(|| {
        let mut job = egui::text::LayoutJob::single_section(hint.to_string(), egui::TextFormat::simple(FontId::proportional(12.5), pal.desc));
        job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() * 0.5).min(260.0));
        ui.painter().layout_job(job)
    });
    let hint_w = if is_key {
        style::kbd(ui.painter(), pos2(r.max.x - 10.0, r.center().y), hint, pal) + 16.0
    } else {
        hint_g.as_ref().map(|g| g.size().x + 16.0).unwrap_or(0.0)
    };
    let mut job = egui::text::LayoutJob::single_section(label.to_string(), egui::TextFormat::simple(FontId::proportional(14.0), fg));
    job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - 46.0 - hint_w).max(40.0));
    let g = ui.painter().layout_job(job);
    ui.painter().galley(pos2(r.min.x + 36.0, r.center().y - g.size().y / 2.0), g, fg);
    if let Some(g) = hint_g {
        ui.painter().galley(pos2(r.max.x - 10.0 - g.size().x, r.center().y - g.size().y / 2.0), g, pal.desc);
    }
    resp.clicked()
}
pub fn extension_details(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect, id: &str) {
    let pal = wb.pal.clone();
    let Some(e) = wb.extensions.iter().find(|x| x.id == id).cloned() else { return };
    page(ui, rect, pal.editor_bg, |ui| {
        ui.add_space(16.0);
        ui.label(RichText::new(&e.display_name).size(24.0).color(pal.fg));
        ui.label(RichText::new(format!("{}  ·  v{}  ·  {}", e.id, e.version, e.path.display())).color(pal.desc));
        ui.add_space(6.0);
        ui.label(RichText::new(&e.description).color(pal.fg));
        ui.add_space(8.0);
        let runs = super::ext_host::runnable(wb).iter().any(|x| x.id == e.id);
        let off = wb.settings.get("extensions.disabled").as_array().cloned().unwrap_or_default();
        let is_off = off.iter().any(|x| x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(&e.id)));
        let state = match (&e.main, runs, wb.ext_host.as_ref().is_some_and(|h| h.alive)) {
            (None, _, _) => crate::i18n::t("Só contribuições declarativas (temas, linguagens, configurações)."),
            (Some(_), false, _) if is_off => crate::i18n::t("Desabilitada neste perfil: o código dela não roda."),
            (Some(_), true, true) => crate::i18n::t("Código rodando no processo das extensões."),
            (Some(_), true, false) => crate::i18n::t("Tem código; ele roda quando o Node.js estiver disponível."),
            (Some(_), false, _) => crate::i18n::t("Tem código, mas não roda: só as extensões instaladas no Open RustIDE rodam (extensions.runCode)."),
        };
        ui.label(RichText::new(state).color(pal.desc));
        if e.path.starts_with(rustide_config::paths::extensions_dir()) {
            ui.add_space(6.0);
            let update = wb.market.updates.get(&e.id.to_lowercase()).cloned();
            ui.horizontal(|ui| {
                if let Some(l) = update {
                    let busy = wb.market.installing.is_some();
                    let label = if busy { crate::i18n::t("Baixando...").to_string() } else { crate::tf!("Atualizar para v{}", "Update to v{}", l.version) };
                    if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                        wb.market_install(l);
                    }
                }
                if e.main.is_some() && ui.button(if is_off { crate::i18n::t("Habilitar") } else { crate::i18n::t("Desabilitar") }).clicked() {
                    let mut list: Vec<Value> = off.into_iter().filter(|x| !x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(&e.id))).collect();
                    if !is_off {
                        list.push(Value::String(e.id.clone()));
                    }
                    let _ = wb.settings.set_user("extensions.disabled", if list.is_empty() { Value::Null } else { Value::Array(list) });
                    wb.pending_settings_apply = true;
                }
                if ui.button(crate::i18n::t("Desinstalar")).clicked() {
                    wb.actions.push(super::Action::Run("_extensions.uninstall".into(), Some(Value::String(e.id.clone()))));
                }
            });
        }
        ui.add_space(12.0);
        if !e.themes.is_empty() {
            ui.label(RichText::new(crate::i18n::t("Temas de cor")).size(16.0).color(pal.fg));
            for t in &e.themes {
                ui.horizontal(|ui| {
                    ui.label(&t.label);
                    if ui.button(crate::i18n::t("Definir tema de cor")).clicked() {
                        let _ = wb.settings.set_user("workbench.colorTheme", Value::String(t.label.clone()));
                        wb.pending_settings_apply = true;
                    }
                });
            }
        }
        if !e.languages.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::t("Linguagens")).size(16.0).color(pal.fg));
            for l in &e.languages {
                ui.label(format!("{}  {}  {}", l.id, l.extensions.join(" "), l.line_comment.clone().map(|c| format!("(comment {c})")).unwrap_or_default()));
            }
        }
        if !e.commands.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::t("Comandos")).size(16.0).color(pal.fg));
            for (c, t) in e.commands.iter().take(50) {
                ui.label(RichText::new(format!("{t}  ({c})")).color(pal.desc));
            }
        }
        ui.add_space(8.0);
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
    });
}

pub fn empty_group(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(rect, 0.0, pal.editor_bg);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(rect.center(), vec2(300.0, 160.0))));
    child.vertical_centered(|ui| {
        for (l, cmd) in [
            (crate::i18n::t("Mostrar todos os comandos"), "workbench.action.showCommands"),
            (crate::i18n::t("Ir para o arquivo"), "workbench.action.quickOpen"),
            (crate::i18n::t("Localizar nos arquivos"), "workbench.view.search"),
            (crate::i18n::t("Mostrar ou esconder terminal"), "workbench.action.terminal.toggleTerminal"),
        ] {
            let k = wb.keybindings.label_for(cmd).unwrap_or_default();
            ui.label(RichText::new(format!("{l}    {k}")).color(pal.desc));
        }
        if wb.folder.is_none() && primary_button(ui, &pal, crate::i18n::t("Abrir pasta")) {
            wb.actions.push(Action::Run("workbench.action.files.openFolder".into(), None));
        }
    });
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
        "debug" => crate::i18n::t("Depuração").into(),
        other => capitalize(other),
    }
}
