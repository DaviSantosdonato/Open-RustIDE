//! Editor groups and the code editor view (VS Code `editorGroupView.ts`, `tabsTitleControl`,
//! `breadcrumbs`, and the editor's view parts: line numbers, glyph margin, decorations,
//! view lines, selections, cursors, minimap, scrollbar, find widget, suggest widget, hover).

use super::a11y::Named;
use super::icons::{self, Icon};
use super::style::{self};
use super::view_map::{can_fold, leading_cols};
use super::{Action, Focus, Tab, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Event, FontId, Key, Rect, Sense, Stroke};
use rustide_lsp::{CompletionItem, Severity as DSev};
use rustide_text::find::{find_all, FindOptions};
use rustide_text::{Position, Selection};
use std::time::{Duration, Instant};

pub fn editor_id() -> egui::Id {
    egui::Id::new("rustide-editor")
}

#[derive(Default)]
pub struct FindState {
    pub visible: bool,
    pub replace_visible: bool,
    pub opts: FindOptions,
    pub replace: String,
    /// The new text takes the capitals of the one it replaces.
    pub preserve_case: bool,
    pub matches: Vec<(usize, usize)>,
    pub current: Option<usize>,
    pub input_focused: bool,
    pub focus_request: bool,
    key: (u64, u64, String, bool, bool, bool),
}

pub struct Completion {
    pub doc: u64,
    pub items: Vec<CompletionItem>,
    pub selected: usize,
    pub anchor: Position,
    pub screen: egui::Pos2,
    /// Column of the cursor when the items were asked for.
    pub tail: usize,
}

pub struct Hover {
    pub doc: u64,
    pub text: String,
    pub at: egui::Pos2,
    pub pos: Position,
}

/// Draws one editor group: tabs, breadcrumbs and the active editor.
pub fn group_ui(wb: &mut Workbench, ui: &mut egui::Ui, gi: usize) {
    let rect = ui.max_rect();
    let pal = wb.pal.clone();
    let tabs_rect = Rect::from_min_size(rect.min, vec2(rect.width(), style::TAB_HEIGHT));
    let mut body = rect;
    if !wb.groups[gi].tabs.is_empty() {
        style::tab_strip(ui.painter(), tabs_rect, &pal);
        tabs_ui(wb, ui, gi, tabs_rect, rect);
        body.min.y = tabs_rect.max.y;
    }
    let tab = wb.groups[gi].active_tab().cloned();
    match tab {
        Some(Tab::Doc(id)) => {
            let bc = Rect::from_min_size(body.min, vec2(body.width(), style::BREADCRUMBS_HEIGHT));
            breadcrumbs(wb, ui, bc, id);
            body.min.y = bc.max.y;
            let body = super::merge_view::merge_editor(wb, ui, body, id, gi);
            doc_editor(wb, ui, body, id, gi);
            super::merge_view::merge_button(wb, ui, body, id, gi);
        }
        Some(Tab::Settings) => super::settings_view::settings_editor(wb, ui, body),
        Some(Tab::Keybindings) => super::settings_view::keybindings_editor(wb, ui, body),
        Some(Tab::Providers) => super::providers::show(wb, ui, body),
        Some(Tab::Welcome) => super::settings_view::welcome(wb, ui, body),
        Some(Tab::Extension(ext)) => super::settings_view::extension_details(wb, ui, body, &ext),
        Some(Tab::Diff(id)) => super::diff_view::diff_editor(wb, ui, body, id),
        Some(Tab::Web(id)) => wb.webview_tab(ui, body, &id),
        None => super::settings_view::empty_group(wb, ui, body),
    }
}

fn tab_title(wb: &Workbench, t: &Tab) -> (String, bool) {
    let title = match t {
        Tab::Doc(id) => return wb.docs.get(id).map(|d| (d.title(), d.is_dirty())).unwrap_or(("?".into(), false)),
        Tab::Diff(id) => wb.diffs.get(id).map(|d| d.title.clone()).unwrap_or_default(),
        Tab::Settings => crate::i18n::t("Configurações").into(),
        Tab::Keybindings => crate::i18n::t("Atalhos de teclado").into(),
        Tab::Providers => crate::i18n::t("Provedores de IA").into(),
        Tab::Welcome => crate::i18n::t("Boas-vindas").into(),
        Tab::Web(id) => wb.webviews.panels.iter().find(|w| &w.id == id).map(|w| w.title.clone()).unwrap_or_default(),
        Tab::Extension(e) => {
            crate::tf!(
                "Extensão: {}",
                "Extension: {}",
                wb.extensions
                    .iter()
                    .find(|x| &x.id == e)
                    .map(|x| x.display_name.clone())
                    .or_else(|| wb.listing(e).map(|l| l.display_name.clone()))
                    .unwrap_or(e.clone())
            )
        }
    };
    (title, false)
}

/// Where the tabs of a group were last drawn, so a dragged tab knows where it may land.
#[derive(Clone)]
struct TabStrip {
    group: Rect,
    strip: Rect,
    tabs: Vec<Rect>,
    scroll: f32,
    /// What the strip showed when it last brought the active tab into view.
    seen: (usize, usize, f32),
}

fn strip_id(gi: usize) -> egui::Id {
    egui::Id::new(("tab-strip", gi))
}

/// The group and position where a tab let go at `p` lands.
fn tab_drop(wb: &Workbench, ctx: &egui::Context, p: egui::Pos2) -> Option<(usize, usize, TabStrip)> {
    (0..wb.groups.len()).find_map(|gi| {
        let s = ctx.data(|d| d.get_temp::<TabStrip>(strip_id(gi)))?;
        if !s.group.contains(p) {
            return None;
        }
        let at = if s.strip.y_range().contains(p.y) { s.tabs.iter().take_while(|t| t.center().x < p.x).count() } else { s.tabs.len() };
        Some((gi, at, s))
    })
}

fn tabs_ui(wb: &mut Workbench, ui: &mut egui::Ui, gi: usize, rect: Rect, group: Rect) {
    let pal = wb.pal.clone();
    let font = FontId::proportional(style::UI_FONT);
    let mut close: Option<usize> = None;
    let mut activate: Option<usize> = None;
    let mut pin: Option<usize> = None;
    let actions_w = 60.0;
    let n = wb.groups[gi].tabs.len();
    let active_tab = wb.groups[gi].active;
    let strip = Rect::from_min_max(rect.min, pos2(rect.max.x - actions_w, rect.max.y));
    let titles: Vec<(String, bool)> = wb.groups[gi].tabs.iter().map(|t| tab_title(wb, t)).collect();
    let widths: Vec<f32> = titles
        .iter()
        .map(|(t, ..)| (ui.painter().layout_no_wrap(t.clone(), font.clone(), pal.fg).size().x + 64.0).clamp(80.0, strip.width().max(90.0)))
        .collect();
    // Tabs that do not fit scroll with the wheel; the active one always comes into view.
    let total: f32 = widths.iter().sum::<f32>() + 8.0;
    let last = ui.data(|d| d.get_temp::<TabStrip>(strip_id(gi)));
    let mut scroll = last.as_ref().map(|s| s.scroll).unwrap_or(0.0);
    if ui.rect_contains_pointer(strip) {
        let d = ui.input(|i| i.smooth_scroll_delta);
        scroll -= d.x + d.y;
    }
    let seen = (active_tab, n, strip.width());
    if last.is_none_or(|s| s.seen != seen) {
        let x: f32 = widths.iter().take(active_tab).sum();
        let w = widths.get(active_tab).copied().unwrap_or(0.0);
        scroll = scroll.min(x).max(x + w + 8.0 - strip.width());
    }
    scroll = scroll.clamp(0.0, (total - strip.width()).max(0.0));
    let mut x = strip.min.x - scroll;
    let mut rects = Vec::with_capacity(n);
    let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(strip).id_salt(("tabs", gi)));
    sui.set_clip_rect(strip.intersect(ui.clip_rect()));
    for (ti, (title, dirty)) in titles.into_iter().enumerate() {
        let ui = &mut sui;
        let tab = wb.groups[gi].tabs[ti].clone();
        let is_preview = wb.groups[gi].preview == Some(ti);
        let pinned = wb.groups[gi].is_pinned(ti);
        let active = active_tab == ti;
        let group_active = wb.active_group == gi;
        let w = widths[ti];
        let r = Rect::from_min_size(pos2(x, rect.min.y), vec2(w, rect.height()));
        x += w;
        rects.push(r);
        let resp = ui.interact(r, egui::Id::new(("tab", gi, ti)), Sense::click_and_drag());
        super::a11y::name(&resp, egui::WidgetType::SelectableLabel, title.clone());
        // The active tab opens into the editor; the others are flat, filled under the mouse.
        let cy = r.center().y - 0.5;
        if active {
            style::connected_tab(ui.painter(), rect, r, pal.editor_bg, &pal);
        } else if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(2.0, 4.0)), style::RADIUS_SMALL, pal.fg.gamma_multiply(0.06));
        }
        if !active && ti > 0 && active_tab + 1 != ti {
            ui.painter().vline(r.min.x.round() + 0.5, egui::Rangef::new(cy - 8.0, cy + 8.0), Stroke::new(1.0_f32, pal.tab_divider));
        }
        // File-type icon, or the one of the page.
        if let Tab::Diff(id) = &tab {
            let name = wb.diffs.get(id).and_then(|d| d.path.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            icons::file_icon(ui.painter(), pos2(r.min.x + 18.0, cy), &name, 16.0);
        } else if let Tab::Doc(_) = tab {
            icons::file_icon(ui.painter(), pos2(r.min.x + 18.0, cy), &title, 16.0);
        } else {
            let icon = match &tab {
                Tab::Settings => "settings-gear",
                Tab::Keybindings => "keyboard",
                Tab::Providers => "chat-sparkle",
                Tab::Extension(_) => "extensions",
                Tab::Web(_) => "browser",
                _ => "info",
            };
            icons::paint_named(ui.painter(), Rect::from_center_size(pos2(r.min.x + 18.0, cy), vec2(16.0, 16.0)), icon, pal.icon_fg);
        }
        let fg = if active && group_active { pal.tab_active_fg } else { pal.tab_inactive_fg };
        let mut job = egui::text::LayoutJob::simple_singleline(title, font.clone(), fg);
        job.sections[0].format.italics = is_preview;
        job.wrap = egui::text::TextWrapping::truncate_at_width(w - 62.0);
        let g = ui.fonts(|f| f.layout_job(job));
        ui.painter().galley(pos2(r.min.x + 32.0, cy - g.size().y / 2.0), g, fg);
        let cr = Rect::from_center_size(pos2(r.max.x - 16.0, cy), vec2(20.0, 20.0));
        let cresp = ui.interact(cr, egui::Id::new(("tab-close", gi, ti)), Sense::click());
        super::a11y::name(&cresp, egui::WidgetType::Button, if pinned { crate::i18n::t("Soltar a aba") } else { crate::i18n::t("Fechar") });
        if cresp.hovered() {
            ui.painter().rect_filled(cr, style::RADIUS_SMALL, pal.surface);
        }
        if pinned && (cresp.hovered() || !dirty) {
            icons::paint_named(ui.painter(), Rect::from_center_size(cr.center(), vec2(14.0, 14.0)), "pinned", pal.icon_fg);
        } else if cresp.hovered() || (!dirty && (resp.hovered() || active)) {
            icons::small(ui.painter(), cr.center(), Icon::Close, pal.icon_fg);
        } else if dirty {
            icons::small(ui.painter(), cr.center(), Icon::Dirty, pal.icon_fg);
        }
        let set_pin = |cmd: &str| Action::Run(cmd.into(), Some(serde_json::json!({"group": gi, "tab": ti})));
        if pinned && cresp.clicked() {
            wb.actions.push(set_pin("workbench.action.unpinEditor"));
        } else if cresp.clicked() || resp.middle_clicked() && !pinned {
            close = Some(ti);
        } else if resp.double_clicked() {
            pin = Some(ti);
        } else if resp.clicked() {
            activate = Some(ti);
        }
        // Dragging a tab reorders it, or takes it to another group.
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.drag_stopped()) {
            if let Some((to, at, s)) = tab_drop(wb, ui.ctx(), p) {
                // Near an edge of the text it opens a group on that side.
                let text = Rect::from_min_max(pos2(s.group.min.x, s.strip.max.y), s.group.max);
                let side = super::layout::side_at(text, p).filter(|_| to != gi || n > 1);
                if let (Some(side), true) = (side, resp.drag_stopped()) {
                    wb.actions.push(Action::Run("_rustide.splitWithTab".into(), Some(serde_json::json!([gi, ti, to, side as usize]))));
                } else if resp.drag_stopped() {
                    wb.actions.push(Action::Run("_rustide.moveTab".into(), Some(serde_json::json!([gi, ti, to, at]))));
                } else if let Some(side) = side {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    let top = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("tab-drop")));
                    top.rect_filled(super::layout::half(text, side).shrink(4.0), style::RADIUS_LARGE, pal.accent.gamma_multiply(0.18));
                } else {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    let lx = s.tabs.get(at).map(|t| t.min.x).or(s.tabs.last().map(|t| t.max.x)).unwrap_or(s.strip.min.x + 6.0);
                    let lx = lx.clamp(s.strip.min.x + 1.0, s.strip.max.x - 1.0);
                    let top = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("tab-drop")));
                    if to != gi && !s.strip.y_range().contains(p.y) {
                        top.rect_filled(s.group.shrink(4.0), style::RADIUS_LARGE, pal.accent.gamma_multiply(0.12));
                    }
                    top.vline(lx, egui::Rangef::new(s.strip.min.y + 6.0, s.strip.max.y - 6.0), Stroke::new(2.0_f32, pal.accent));
                }
            }
        }
        resp.context_menu(|ui| {
            if style::menu_item(ui, crate::i18n::t("Fechar"), "").clicked() {
                close = Some(ti);
                ui.close_menu();
            }
            if style::menu_item(ui, crate::i18n::t("Fechar os outros"), "").clicked() {
                wb.actions.push(Action::Run("workbench.action.closeOtherEditors".into(), Some(serde_json::json!({"group": gi, "keep": ti}))));
                ui.close_menu();
            }
            if style::menu_item(ui, crate::i18n::t("Fechar tudo"), "").clicked() {
                wb.actions.push(Action::Run("workbench.action.closeAllEditors".into(), None));
                ui.close_menu();
            }
            if ti + 1 < n && style::menu_item(ui, crate::i18n::t("Fechar os da direita"), "").clicked() {
                wb.actions.push(Action::Run("workbench.action.closeEditorsToTheRight".into(), Some(serde_json::json!({"group": gi, "keep": ti}))));
                ui.close_menu();
            }
            let (label, cmd) = if pinned {
                (crate::i18n::t("Soltar a aba"), "workbench.action.unpinEditor")
            } else {
                (crate::i18n::t("Fixar a aba"), "workbench.action.pinEditor")
            };
            if style::menu_item(ui, label, "").clicked() {
                wb.actions.push(set_pin(cmd));
                ui.close_menu();
            }
            if style::menu_item(ui, crate::i18n::t("Manter aberto"), "").clicked() {
                pin = Some(ti);
                ui.close_menu();
            }
            if let Tab::Doc(id) = &tab {
                if let Some(p) = wb.docs.get(id).and_then(|d| d.path.clone()) {
                    ui.separator();
                    if style::menu_item(ui, crate::i18n::t("Copiar caminho"), "").clicked() {
                        ui.ctx().copy_text(p.to_string_lossy().into_owned());
                        ui.close_menu();
                    }
                    if style::menu_item(ui, crate::i18n::t("Mostrar no explorador"), "").clicked() {
                        wb.actions.push(Action::Run("workbench.files.action.showActiveFileInExplorer".into(), None));
                        ui.close_menu();
                    }
                }
            }
            for (label, cmd) in [
                (crate::i18n::t("Dividir à direita"), "workbench.action.splitEditor"),
                (crate::i18n::t("Dividir para baixo"), "workbench.action.splitEditorDown"),
            ] {
                if style::menu_item(ui, label, "").clicked() {
                    wb.groups[gi].active = ti;
                    wb.active_group = gi;
                    wb.actions.push(Action::Run(cmd.into(), None));
                    ui.close_menu();
                }
            }
        });
    }
    // Tabs hidden past an edge fade out instead of being cut.
    for (hidden, edge, dir) in [(scroll > 0.5, strip.min.x, 1.0), (total - scroll > strip.width() + 0.5, strip.max.x, -1.0)] {
        if hidden {
            for k in 0..14 {
                let a = 1.0 - k as f32 / 14.0;
                ui.painter().vline(edge + dir * (k as f32 + 0.5), rect.y_range(), Stroke::new(1.0_f32, pal.strip_bg.gamma_multiply(a)));
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(strip_id(gi), TabStrip { group, strip, tabs: rects, scroll, seen }));
    // Group actions: split, and a menu with the rest.
    let ar = Rect::from_min_size(pos2(strip.max.x, rect.min.y), vec2(actions_w, rect.height()));
    let action = |ui: &mut egui::Ui, k: usize, icon: Icon, tip: &str| {
        let b = Rect::from_center_size(pos2(ar.min.x + 17.0 + k as f32 * 26.0, ar.center().y - 0.5), vec2(22.0, 22.0));
        let r = ui.interact(b, egui::Id::new(("tab-action", gi, k)), Sense::click()).on_hover_text(tip).named(tip);
        style::tool_button(ui.painter(), b, &r, icon, &pal);
        r
    };
    if action(ui, 0, Icon::Split, crate::i18n::t("Dividir à direita (Ctrl+\\)")).clicked() {
        wb.active_group = gi;
        wb.actions.push(Action::Run("workbench.action.splitEditor".into(), None));
    }
    let title_entries = if gi == wb.active_group { wb.ext_menu(ui.ctx(), "editor/title", &|_| None) } else { Vec::new() };
    let more = action(ui, 1, Icon::Ellipsis, crate::i18n::t("Mais ações"));
    let menu = egui::Id::new(("tab-menu", gi));
    if more.clicked() {
        wb.active_group = gi;
        ui.memory_mut(|m| m.toggle_popup(menu));
    }
    egui::popup::popup_below_widget(ui, menu, &more, egui::popup::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(250.0);
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            for (label, cmd) in [
                (crate::i18n::t("Fechar os outros"), "workbench.action.closeOtherEditors"),
                (crate::i18n::t("Fechar os salvos"), "workbench.action.closeUnmodifiedEditors"),
                (crate::i18n::t("Fechar os editores do grupo"), "workbench.action.closeEditorsInGroup"),
                ("", ""),
                (crate::i18n::t("Dividir para baixo"), "workbench.action.splitEditorDown"),
                (crate::i18n::t("Igualar o tamanho dos editores"), "workbench.action.evenEditorWidths"),
                ("", ""),
                (crate::i18n::t("Quebra de linha"), "editor.action.toggleWordWrap"),
                (crate::i18n::t("Mostrar ou esconder minimapa"), "editor.action.toggleMinimap"),
                (crate::i18n::t("Dobrar tudo"), "editor.foldAll"),
                (crate::i18n::t("Desdobrar tudo"), "editor.unfoldAll"),
            ] {
                if cmd.is_empty() {
                    ui.separator();
                    continue;
                }
                let key = wb.keybindings.label_for(cmd).unwrap_or_default();
                if style::menu_item(ui, label, &key).clicked() {
                    wb.actions.push(Action::Run(cmd.into(), None));
                }
            }
            if let Some(c) = super::ext_ui::menu_ui(ui, &title_entries) {
                let file = wb.active_doc().and_then(|d| d.path.clone());
                wb.actions.push(Action::Run(c, file.map(|f| serde_json::json!([{"$file": f}]))));
            }
        });
    });
    if let Some(ti) = activate {
        wb.groups[gi].active = ti;
        wb.active_group = gi;
        wb.focus = Focus::Editor;
        wb.editor_focus_request = true;
    }
    if let Some(ti) = pin {
        wb.groups[gi].active = ti;
        if wb.groups[gi].preview == Some(ti) {
            wb.groups[gi].preview = None;
        }
    }
    if let Some(ti) = close {
        wb.close_tab(gi, ti, false);
    }
}

fn breadcrumbs(wb: &mut Workbench, ui: &mut egui::Ui, r: Rect, id: u64) {
    let pal = wb.pal.clone();
    ui.painter().rect_filled(r, 0.0, pal.editor_bg);
    let Some(d) = wb.docs.get(&id) else { return };
    // Path parts lead to the explorer, symbols to the list of symbols.
    let mut parts: Vec<(String, Option<super::outline::Kind>)> = Vec::new();
    match (&d.path, &wb.folder) {
        (Some(p), Some(f)) if p.starts_with(f) => {
            parts.extend(p.strip_prefix(f).unwrap().components().map(|c| (c.as_os_str().to_string_lossy().into_owned(), None)));
        }
        (Some(p), _) => parts.push((p.to_string_lossy().into_owned(), None)),
        (None, _) => parts.push((d.title(), None)),
    }
    let saved = d.path.is_some();
    // The symbols around the cursor, outermost first.
    let line = d.ed.primary().head.line;
    if wb.active_doc_id() == Some(id) {
        let mut around: Vec<super::outline::Item> = Vec::new();
        for s in wb.outline_items().into_iter().take_while(|s| s.line <= line) {
            around.retain(|a| a.depth < s.depth);
            around.push(s);
        }
        parts.extend(around.into_iter().map(|s| (s.name, Some(s.kind))));
    }
    let mut x = r.min.x + 16.0;
    let font = FontId::proportional(style::UI_FONT);
    let n = parts.len();
    let painter = ui.painter_at(r);
    for (i, (p, kind)) in parts.into_iter().enumerate() {
        let g = painter.layout_no_wrap(p.clone(), font.clone(), Color32::PLACEHOLDER);
        let icon_w = if kind.is_some() { 18.0 } else { 0.0 };
        let hit = Rect::from_min_size(pos2(x - 3.0, r.min.y + 2.0), vec2(g.size().x + icon_w + 6.0, r.height() - 4.0));
        if hit.min.x > r.max.x {
            break;
        }
        let resp = ui.interact(hit.intersect(r), egui::Id::new(("crumb", id, i)), Sense::click());
        super::a11y::name(&resp, egui::WidgetType::Button, p);
        if let Some(k) = kind {
            icons::paint(&painter, Rect::from_center_size(pos2(x + 7.0, r.center().y), vec2(16.0, 16.0)), k.icon(), k.color());
        }
        let col = if i + 1 == n || resp.hovered() { pal.crumb_focus } else { pal.crumb_fg };
        let w = g.size().x;
        painter.galley(pos2(x + icon_w, r.center().y - g.size().y / 2.0), g, col);
        x += icon_w + w + 4.0;
        if resp.clicked() {
            let cmd = if kind.is_some() { "workbench.action.gotoSymbol" } else { "workbench.files.action.showActiveFileInExplorer" };
            if kind.is_some() || saved {
                wb.actions.push(Action::Run(cmd.into(), None));
            }
        }
        if i + 1 < n {
            icons::paint(&painter, Rect::from_center_size(pos2(x + 5.0, r.center().y), vec2(16.0, 16.0)), Icon::ChevronRight, pal.crumb_fg);
            x += 13.0;
        }
    }
}

struct Layout {
    text_left: f32,
    glyph_left: f32,
    numbers_right: f32,
    deco_left: f32,
    content: Rect,
    minimap: Option<Rect>,
    scrollbar: Rect,
}

fn layout(wb: &Workbench, rect: Rect, lines: usize) -> Layout {
    let cw = wb.char_width;
    let digits = lines.to_string().len().max(5) as f32;
    let show_numbers = wb.settings.string("editor.lineNumbers") != "off";
    let glyph_left = rect.min.x;
    let numbers_w = if show_numbers { digits * cw } else { 0.0 };
    let numbers_right = glyph_left + 18.0 + numbers_w;
    let deco_left = numbers_right + 4.0;
    let text_left = deco_left + 22.0;
    let scrollbar = Rect::from_min_max(pos2(rect.max.x - style::SCROLLBAR_SIZE, rect.min.y), rect.max);
    let minimap_w = if wb.settings.bool("editor.minimap.enabled", true) && rect.width() > 500.0 { 90.0 } else { 0.0 };
    let minimap = (minimap_w > 0.0).then(|| Rect::from_min_max(pos2(scrollbar.min.x - minimap_w, rect.min.y), pos2(scrollbar.min.x, rect.max.y)));
    let content = Rect::from_min_max(pos2(text_left, rect.min.y), pos2(minimap.map(|m| m.min.x).unwrap_or(scrollbar.min.x), rect.max.y));
    Layout { text_left, glyph_left, numbers_right, deco_left, content, minimap, scrollbar }
}

/// Display text of a line with tabs expanded, and a char-column -> display-column map.
fn expand_tabs(line: &str, tab: usize, limit: usize) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(line.len());
    let mut map = Vec::with_capacity(line.len() + 1);
    let mut v = 0;
    for (i, c) in line.chars().enumerate() {
        if i >= limit {
            break;
        }
        map.push(v);
        if c == '\t' {
            let n = tab - v % tab;
            for _ in 0..n {
                out.push(' ');
            }
            v += n;
        } else {
            out.push(c);
            v += 1;
        }
    }
    map.push(v);
    (out, map)
}

fn vcol(map: &[usize], col: usize) -> usize {
    map.get(col).copied().unwrap_or_else(|| map.last().copied().unwrap_or(0) + (col + 1).saturating_sub(map.len()))
}

pub fn doc_editor(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect, id: u64, gi: usize) {
    let pal = wb.pal.clone();
    let active_group = wb.active_group == gi;
    let suggested = active_group && wb.ghost(id).is_some();
    let lh = wb.line_height;
    let cw = wb.char_width;
    let font = FontId::monospace(wb.font_size);
    let sensitivity = wb.settings.f32("editor.mouseWheelScrollSensitivity", 1.0);
    let fast = wb.settings.f32("editor.fastScrollSensitivity", 5.0);
    let beyond_last = wb.settings.bool("editor.scrollBeyondLastLine", true);
    let stop_after = wb.settings.get("editor.stopRenderingLineAfter").as_i64().unwrap_or(10000);
    let stop_after = if stop_after < 0 { usize::MAX } else { stop_after as usize };
    let bracket_colors = wb.settings.bool("editor.bracketPairColorization.enabled", true);
    let sticky_on = wb.settings.bool("editor.stickyScroll.enabled", true);
    let blink_solid = wb.settings.string("editor.cursorBlinking") == "solid";
    let cursor_style = wb.settings.string("editor.cursorStyle");
    let line_highlight = wb.settings.string("editor.renderLineHighlight") != "none";
    let diff_marks = wb.settings.string("scm.diffDecorations") != "none";
    let minimap_columns = wb.settings.usize_for("editor.minimap.maxColumn", None, 120).clamp(1, 1000);
    let wrap_default = wb.settings.get_for("editor.wordWrap", wb.docs.get(&id).map(|d| d.language.as_str())).as_str().is_some_and(|v| v != "off");
    let render_ws = wb.settings.string("editor.renderWhitespace");
    let relative_numbers = wb.settings.string("editor.lineNumbers") == "relative";
    let rulers: Vec<usize> =
        wb.settings.get("editor.rulers").as_array().map(|a| a.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect()).unwrap_or_default();
    let focused = ui.ctx().memory(|m| m.has_focus(editor_id())) && active_group;
    let blink_on = blink_solid || (wb.last_activity.elapsed().as_millis() / style::CURSOR_BLINK_MS).is_multiple_of(2);
    let debug_line = wb.debug.current_location();
    let breakpoints = wb.docs.get(&id).and_then(|d| d.path.clone()).and_then(|p| wb.debug.breakpoints.get(&p).cloned()).unwrap_or_default();
    let bp_kinds: std::collections::HashMap<usize, rustide_dap::BreakpointOptions> = match wb.docs.get(&id).and_then(|d| d.path.clone()) {
        Some(p) => wb.debug.bp_options.iter().filter(|((bp, _), _)| *bp == p).map(|((_, l), o)| (*l, o.clone())).collect(),
        None => Default::default(),
    };
    // Tests of this file: line, state; and the failures shown at the end of their lines.
    let of_tests = wb.docs.get(&id).and_then(|d| d.path.clone()).filter(|_| wb.settings.bool("testing.gutterEnabled", true));
    let tests: Vec<(usize, rustide_testing::State)> =
        of_tests.iter().flat_map(|p| wb.testing.board.in_file(p)).map(|i| (i.test.line, i.result.state)).collect();
    let failures: Vec<(usize, String)> = match &of_tests {
        Some(p) => wb.testing.board.items.iter().filter_map(|i| i.result.at.as_ref().filter(|a| a.0 == *p).map(|a| (a.1, i.result.brief.clone()))).collect(),
        None => Vec::new(),
    };
    // Light bulb on the cursor line: (line, has a quick fix).
    let bulb = wb
        .lightbulb
        .as_ref()
        .filter(|b| b.doc == id && !breakpoints.contains(&b.line))
        .map(|b| (b.line, b.actions.iter().any(|a| a.kind.starts_with("quickfix") || a.preferred)));
    let mut actions: Vec<Action> = Vec::new();
    let Some(doc) = wb.docs.get(&id) else { return };
    let line_count = doc.ed.model.line_count();
    let lay = layout(wb, rect, line_count);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, pal.editor_bg);

    // ---- interaction -------------------------------------------------------------------------
    let interact_id = if active_group { editor_id() } else { egui::Id::new(("editor-inactive", gi)) };
    let text_rect = Rect::from_min_max(pos2(lay.deco_left, rect.min.y), lay.content.max);
    let resp = ui.interact(text_rect, interact_id, Sense::click_and_drag());
    {
        let head = doc.ed.primary().head;
        super::a11y::editor(&resp, &doc.title(), head.line, doc.ed.model.line(head.line).trim_end_matches(['\r', '\n']).to_string());
    }
    // The mouse only: egui also calls Enter and Space on the focused text a click.
    let clicked = resp.clicked_by(egui::PointerButton::Primary);
    let gutter_rect = Rect::from_min_max(rect.min, pos2(lay.deco_left, rect.max.y));
    let gutter = ui.interact(gutter_rect, egui::Id::new(("gutter", gi)), Sense::click_and_drag());
    if active_group && (wb.editor_focus_request || clicked || resp.drag_started()) && wb.quick.is_none() && wb.dialog.is_none() {
        resp.request_focus();
        wb.editor_focus_request = false;
    }
    if clicked || resp.drag_started() || gutter.clicked() {
        if !active_group {
            wb.active_group = gi;
            wb.editor_focus_request = true;
        }
        wb.focus = Focus::Editor;
        wb.completion = None;
    }
    if active_group {
        ui.ctx().memory_mut(|m| {
            m.set_focus_lock_filter(editor_id(), egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true })
        });
    }
    let doc = wb.docs.get_mut(&id).unwrap();
    // Rows on screen: lines, unless something is folded or wrapped.
    let wrap_cols = doc.wrap.unwrap_or(wrap_default).then(|| (((lay.content.width() - 20.0) / cw).floor().max(8.0)) as usize);
    let view = doc.view_map(wrap_cols);
    let pos_at = |doc: &super::document::Document, p: egui::Pos2| -> Position {
        let row = view.row(((p.y - rect.min.y + doc.scroll.y) / lh).floor().max(0.0) as usize);
        let line = row.line;
        let text = doc.ed.model.line(line);
        let mut v = (p.x - lay.text_left + doc.scroll.x) / cw;
        if !view.is_identity() {
            v = (v - row.indent as f32).max(0.0) + row.start as f32;
            if !row.is_last() {
                v = v.min(row.end as f32 - 1.0);
            }
        }
        let col = doc.col_at_vcol(line, &text, v);
        Position::new(line, col)
    };
    let mods = ui.input(|i| i.modifiers);
    // Folding: the arrow between the numbers and the text, and the chip after a folded header.
    let fold_x = lay.deco_left + 6.0..lay.text_left - 1.0;
    let fold_click = clicked.then(|| resp.interact_pointer_pos()).flatten().and_then(|p| {
        let row = view.row(((p.y - rect.min.y + doc.scroll.y) / lh).floor().max(0.0) as usize);
        let folded = doc.folds.contains_key(&row.line);
        let text = doc.ed.model.line(row.line);
        let end = lay.text_left - doc.scroll.x + (doc.cursor_vcol(row.line, &text, usize::MAX).saturating_sub(row.start) + row.indent) as f32 * cw;
        let on_chip = folded && row.is_last() && (end..end + cw * 4.0).contains(&p.x);
        let on_arrow = row.is_first() && fold_x.contains(&p.x) && (folded || can_fold(&doc.ed.model, row.line, doc.ed.options.tab_size));
        (on_chip || on_arrow).then_some(row.line)
    });
    if let Some(line) = fold_click {
        doc.toggle_fold(line);
        ui.ctx().request_repaint();
    }
    if let Some(p) = resp.interact_pointer_pos().filter(|_| fold_click.is_none()) {
        let pos = pos_at(doc, p);
        if resp.triple_clicked() {
            doc.ed.set_cursor(Position::new(pos.line, 0), false);
            doc.ed.expand_line_selection();
        } else if resp.double_clicked() {
            doc.ed.select_word_at(pos);
        } else if resp.drag_started_by(egui::PointerButton::Primary) || clicked {
            if mods.alt && mods.shift {
                // Shift+Alt and the mouse select a column, from the cursor or where the drag began.
                let from = if clicked { doc.ed.primary().anchor } else { pos };
                wb.more.column = Some(from);
                doc.ed.select_column(from, pos);
            } else if mods.alt {
                doc.ed.add_cursor(pos);
            } else if mods.ctrl && clicked {
                doc.ed.set_cursor(pos, false);
                actions.push(Action::Run("editor.action.revealDefinition".into(), None));
            } else {
                doc.ed.set_cursor(pos, mods.shift);
            }
        } else if resp.secondary_clicked() {
            // The menu is about the place clicked, or the selection it is on.
            if !doc.ed.selections.iter().any(|s| !s.is_empty() && s.start() <= pos && pos <= s.end()) {
                doc.ed.set_cursor(pos, false);
            }
        } else if resp.dragged_by(egui::PointerButton::Primary) {
            match wb.more.column {
                Some(from) => doc.ed.select_column(from, pos),
                None => {
                    let mut s = doc.ed.primary();
                    s.head = doc.ed.model.clamp(pos);
                    let last = doc.ed.selections.len() - 1;
                    doc.ed.selections[last] = s;
                }
            }
            // Auto-scroll while dragging outside.
            if p.y < rect.min.y {
                doc.scroll.y -= lh;
            } else if p.y > rect.max.y {
                doc.scroll.y += lh;
            }
        }
    }
    if !resp.dragged() {
        wb.more.column = None;
    }
    // Right click on the margin: breakpoints with a condition, a hit count or a log message.
    let menu_line = egui::Id::new("gutter-menu-line");
    if gutter.secondary_clicked() {
        if let Some(p) = gutter.interact_pointer_pos() {
            let line = pos_at(doc, p).line;
            ui.ctx().data_mut(|d| d.insert_temp(menu_line, line));
        }
    }
    if let Some(path) = doc.path.clone() {
        let touches = |h: &rustide_text::diff::Hunk, l: usize| (h.new_start..h.new_start + h.new_len.max(1)).contains(&l);
        gutter.context_menu(|ui| {
            let line: usize = ui.ctx().data(|d| d.get_temp(menu_line)).unwrap_or(0);
            if tests.iter().any(|t| t.0 == line) {
                for (label, cmd) in [(crate::i18n::t("Rodar o teste"), "testing.runAtCursor"), (crate::i18n::t("Depurar o teste"), "testing.debugAtCursor")] {
                    if style::menu_item(ui, label, "").clicked() {
                        actions.push(Action::Run(cmd.into(), Some(serde_json::json!({"path": path.to_string_lossy(), "line": line}))));
                        ui.close_menu();
                    }
                }
                ui.separator();
            }
            if doc.hunks.iter().any(|h| touches(h, line)) {
                for (label, cmd) in [
                    (crate::i18n::t("Preparar só esta alteração"), "git.stageSelectedRanges"),
                    (crate::i18n::t("Desfazer só esta alteração"), "git.revertSelectedRanges"),
                ] {
                    if style::menu_item(ui, label, "").clicked() {
                        actions.push(Action::Run(cmd.into(), Some(serde_json::json!({"line": line, "doc": id}))));
                        ui.close_menu();
                    }
                }
                ui.separator();
            }
            let arg = serde_json::json!({"path": path.to_string_lossy(), "line": line});
            for (label, cmd) in [
                (crate::i18n::t("Ligar ou desligar breakpoint"), "editor.debug.action.toggleBreakpoint"),
                (crate::i18n::t("Breakpoint com condição..."), "editor.debug.action.conditionalBreakpoint"),
                (crate::i18n::t("Breakpoint depois de N passagens..."), "editor.debug.action.hitBreakpoint"),
                (crate::i18n::t("Ponto de log..."), "editor.debug.action.addLogPoint"),
            ] {
                if style::menu_item(ui, label, "").clicked() {
                    let a = if cmd.ends_with("toggleBreakpoint") { serde_json::json!({"line": line, "doc": id}) } else { arg.clone() };
                    actions.push(Action::Run(cmd.into(), Some(a)));
                    ui.close_menu();
                }
            }
        });
    }
    if gutter.clicked() {
        if let Some(p) = gutter.interact_pointer_pos() {
            let line = pos_at(doc, p).line;
            if p.x < lay.glyph_left + 18.0 && bulb.is_some_and(|(l, _)| l == line) {
                actions.push(Action::Run("_lightbulb.open".into(), None));
            } else if p.x < lay.glyph_left + 18.0 && of_tests.is_some() && tests.iter().any(|t| t.0 == line) && !breakpoints.contains(&line) {
                let at = serde_json::json!({"path": of_tests.as_ref().map(|p| p.to_string_lossy()), "line": line});
                actions.push(Action::Run("testing.runAtCursor".into(), Some(at)));
            } else if p.x < lay.glyph_left + 18.0 {
                actions.push(Action::Run("editor.debug.action.toggleBreakpoint".into(), Some(serde_json::json!({"line": line, "doc": id}))));
            } else {
                // Clicking a line number selects the line.
                doc.ed.selections = vec![Selection::new(Position::new(line, 0), doc.ed.model.clamp(Position::new(line + 1, 0)))];
            }
        }
    }
    // Hover probe (editor.hover.delay = 300 ms).
    let hovered_pos = resp.hover_pos().map(|p| (pos_at(doc, p), p));
    match (hovered_pos, &wb.hover_probe) {
        (Some((p, sp)), Some((d, q, _, _))) if *d == id && *q == p => {
            let _ = sp;
        }
        (Some((p, sp)), _) => wb.hover_probe = Some((id, p, Instant::now(), sp)),
        (None, Some((d, _, _, _))) if *d == id => {
            let over_hover = wb
                .hover
                .as_ref()
                .map(|h| ui.ctx().pointer_hover_pos().map(|pp| (pp - h.at).length() < 400.0 && pp.y >= h.at.y - 300.0).unwrap_or(false))
                .unwrap_or(false);
            if !over_hover {
                wb.hover_probe = None;
                wb.hover = None;
            }
        }
        _ => {}
    }
    let doc = wb.docs.get_mut(&id).unwrap();

    // Scrolling.
    if ui.rect_contains_pointer(rect) && wb.quick.is_none() {
        let d = ui.input(|i| i.smooth_scroll_delta);
        let k = sensitivity * if mods.alt { fast } else { 1.0 };
        if mods.shift && d.x == 0.0 {
            doc.scroll.x -= d.y * k;
        } else {
            doc.scroll.y -= d.y * k;
            doc.scroll.x -= d.x * k;
        }
        if d != egui::Vec2::ZERO {
            wb.hover = None;
        }
    }
    let view_h = rect.height();
    // Folding, clicks and the cursor above may have changed what is on screen.
    let view = doc.view_map(wrap_cols);
    let rows = view.count();
    if wrap_cols.is_some() {
        doc.scroll.x = 0.0;
    }
    let content_h = if beyond_last { (rows as f32 - 1.0) * lh + view_h } else { rows as f32 * lh };
    let max_y = (content_h - view_h).max(0.0);
    // Reveal the primary cursor after edits and jumps.
    if doc.reveal {
        doc.reveal = false;
        let h = doc.ed.primary().head;
        let text = doc.ed.model.line(h.line);
        let vc = doc.cursor_vcol(h.line, &text, h.col);
        let y = view.row_of(h.line, vc) as f32 * lh;
        if y < doc.scroll.y || y + lh > doc.scroll.y + view_h {
            let far = (y - doc.scroll.y).abs() > view_h * 1.5;
            doc.scroll.y = if far {
                y - view_h / 2.0
            } else if y < doc.scroll.y {
                y
            } else {
                y + lh - view_h
            };
        }
        let x = vc as f32 * cw;
        let vw = lay.content.width() - 20.0;
        if wrap_cols.is_some() {
            doc.scroll.x = 0.0;
        } else if x < doc.scroll.x {
            doc.scroll.x = (x - 40.0).max(0.0);
        } else if x > doc.scroll.x + vw {
            doc.scroll.x = x - vw + 40.0;
        }
    }
    doc.scroll.y = doc.scroll.y.clamp(0.0, max_y);
    doc.scroll.x = doc.scroll.x.max(0.0);

    // ---- painting ----------------------------------------------------------------------------
    // Rows `first..last` are on screen, showing lines `first_line..last_line`.
    let first = ((doc.scroll.y / lh).floor() as usize).min(rows - 1);
    let last = (((doc.scroll.y + view_h) / lh).ceil() as usize + 1).min(rows);
    let first_line = view.row(first).line;
    let last_line = view.row(last - 1).line + 1;
    doc.visible = (first_line, last_line - 1);
    let tab = doc.ed.options.tab_size;
    let primary = doc.ed.primary();
    let sels = doc.ed.selections.clone();
    let text_clip = Rect::from_min_max(pos2(lay.deco_left + 18.0, rect.min.y), lay.content.max);
    let tp = ui.painter_at(text_clip);
    if doc.conflicts.0 != doc.version() {
        let text = doc.ed.model.text();
        doc.conflicts = (doc.version(), if text.contains("<<<<<<<") { super::git_more::conflicts(text.split('\n')) } else { Vec::new() });
    }
    for r in first..last {
        let line = view.row(r).line;
        let solved = doc.merge.as_ref().and_then(|m| m.tint(line));
        if let Some(c) = super::git_more::conflict_tint(&doc.conflicts.1, line).or(solved) {
            let y = rect.min.y + r as f32 * lh - doc.scroll.y;
            tp.rect_filled(Rect::from_min_size(pos2(lay.text_left, y), vec2(lay.content.max.x - lay.text_left, lh)), 0.0, c);
        }
    }
    // Find matches as positions (only visible ones).
    let find_vis: Vec<(Position, Position, bool)> = if wb.find.visible {
        wb.find
            .matches
            .iter()
            .enumerate()
            .filter_map(|(i, &(a, b))| {
                let pa = doc.ed.model.position_of(a);
                (pa.line >= first_line && pa.line < last_line).then(|| (pa, doc.ed.model.position_of(b), Some(i) == wb.find.current))
            })
            .collect()
    } else {
        Vec::new()
    };
    // Occurrences of the selected word (selectionHighlight).
    // Server highlights count only while the cursor still sits inside one of them.
    let highlights: Vec<(Position, Position)> =
        if doc.highlights.0 == doc.version() && primary.is_empty() && doc.highlights.2.iter().any(|(a, b)| *a <= primary.head && primary.head <= *b) {
            doc.highlights.2.clone()
        } else {
            Vec::new()
        };
    let sel_word: Option<String> = if primary.anchor.line == primary.head.line && !primary.is_empty() {
        let t = doc.ed.model.text_in(primary.start(), primary.end());
        (t.chars().count() >= 2 && t.chars().all(|c| c.is_alphanumeric() || c == '_')).then_some(t)
    } else {
        None
    };
    let _lang = doc.language.clone();
    let model_lines = line_count;
    let line_depths: Vec<u32> = (first..last).map(|r| doc.bracket_depth(view.row(r).line)).collect();
    // Indent guides: each line's indent in columns; blank lines take the next non-blank line's,
    // so guides run through the empty lines of a block.
    let guide_level = |l: usize| -> usize {
        let mut k = l;
        while k < line_count && k < l + 200 {
            if let Some(n) = leading_cols(&doc.ed.model.line(k), tab) {
                return n;
            }
            k += 1;
        }
        0
    };
    // The active guide: the one just left of the cursor line's text, over the lines of that block.
    let active_guide: Option<(usize, usize, usize)> = (tab > 0)
        .then(|| {
            let c = primary.head.line;
            let lvl = guide_level(c);
            if lvl < tab {
                return None;
            }
            let (mut a, mut b) = (c, c);
            while a > 0 && c - a < 2000 && guide_level(a - 1) >= lvl {
                a -= 1;
            }
            while b + 1 < line_count && b - c < 2000 && guide_level(b + 1) >= lvl {
                b += 1;
            }
            Some((lvl - tab, a, b))
        })
        .flatten();
    let cursor_line = if doc.ed.selections.len() == 1 { doc.ed.primary().head.line } else { usize::MAX };
    let all_tp = tp;
    let decos: Vec<super::document::Decoration> = doc.decorations.iter().filter(|d| d.start.line < last_line && d.end.line >= first_line).cloned().collect();
    let over_gutter = ui.rect_contains_pointer(Rect::from_min_max(rect.min, pos2(lay.text_left, rect.max.y)));
    for ri in first..last {
        let row = view.row(ri);
        let line = row.line;
        let y = rect.min.y + ri as f32 * lh - doc.scroll.y;
        let text = doc.ed.model.line(line);
        let (disp, tmap) = expand_tabs(&text, tab, stop_after);
        // Inlay hints push the text right: boundaries (selections, squiggles) move with them.
        let line_decos: Vec<&super::document::Decoration> = decos.iter().filter(|d| d.start.line <= line && d.end.line >= line).collect();
        let attached = |col: usize, text: &str| {
            line_decos.iter().find_map(|d| {
                let at = |p: Position, a: &'_ Option<super::document::Attachment>| a.clone().filter(|a| p == Position::new(line, col) && a.text == text);
                at(d.start, &d.before).or_else(|| at(d.end, &d.after))
            })
        };
        let mut hint_at: Vec<(usize, &str, Option<super::document::Attachment>)> =
            doc.inlay.iter().filter(|h| h.0 == line).map(|h| (vcol(&tmap, h.1), h.2.as_str(), attached(h.1, &h.2))).collect();
        hint_at.sort_by_key(|h| h.0);
        let map: Vec<usize> =
            if hint_at.is_empty() { tmap.clone() } else { tmap.iter().enumerate().map(|(c, v)| v + doc.hint_shift(line, c, false)).collect() };
        let is_cursor_line = sels.iter().any(|s| s.head.line == line);
        // Current line highlight.
        if line_highlight && is_cursor_line && primary.is_empty() && sels.len() == 1 {
            painter.rect_filled(Rect::from_min_max(pos2(lay.deco_left, y), pos2(lay.content.max.x, y + lh)), 0.0, pal.line_highlight);
        }
        if debug_line.as_ref().map(|(p, l)| doc.path.as_deref() == Some(p.as_path()) && *l == line).unwrap_or(false) {
            painter.rect_filled(Rect::from_min_max(pos2(lay.deco_left, y), pos2(lay.content.max.x, y + lh)), 0.0, pal.stack_frame);
        }
        let line_x = lay.text_left - doc.scroll.x;
        // Every row of a wrapped line draws the whole line, shifted, and shows only its part.
        let x0 = line_x + (row.indent as f32 - row.start as f32) * cw;
        let tp = if row.is_first() && row.is_last() {
            all_tp.clone()
        } else {
            let right = if row.is_last() { f32::INFINITY } else { x0 + row.end as f32 * cw };
            all_tp.with_clip_rect(all_tp.clip_rect().intersect(Rect::from_min_max(pos2(x0 + row.start as f32 * cw, y), pos2(right, y + lh))))
        };
        // Backgrounds and borders extensions put on ranges.
        let deco_span = |d: &super::document::Decoration| {
            let a = if d.start.line == line { vcol(&map, d.start.col) } else { 0 };
            let b = if d.end.line == line { vcol(&map, d.end.col) } else { map.last().copied().unwrap_or(0) };
            (a, b.max(a))
        };
        for d in line_decos.iter().filter(|d| d.background.is_some() || d.border.is_some()) {
            let (a, b) = deco_span(d);
            let (left, right) = if d.whole_line { (lay.deco_left, lay.content.max.x) } else { (x0 + a as f32 * cw, x0 + b as f32 * cw) };
            let r = Rect::from_min_max(pos2(left, y), pos2(right, y + lh));
            let p = if d.whole_line { &painter } else { &tp };
            if r.width() > 0.0 {
                p.rect_filled(r, 0.0, d.background.unwrap_or(Color32::TRANSPARENT));
                if let Some(c) = d.border {
                    p.rect_stroke(r.shrink2(vec2(0.0, 0.5)), 0.0, Stroke::new(1.0_f32, c), egui::StrokeKind::Inside);
                }
            }
        }
        // Find matches.
        for (a, b, cur) in &find_vis {
            if a.line <= line && b.line >= line {
                let sa = if a.line == line { vcol(&map, a.col) } else { 0 };
                let sb = if b.line == line { vcol(&map, b.col) } else { disp.chars().count() };
                let r = Rect::from_min_max(pos2(x0 + sa as f32 * cw, y), pos2(x0 + sb as f32 * cw, y + lh));
                tp.rect_filled(r, 0.0, if *cur { pal.find_match } else { pal.find_match_hl });
            }
        }
        // Occurrences of the symbol under the cursor, from the language server.
        for (a, b) in highlights.iter().filter(|(a, b)| a.line <= line && b.line >= line) {
            let sa = if a.line == line { vcol(&map, a.col) } else { 0 };
            let sb = if b.line == line { vcol(&map, b.col) } else { disp.chars().count() };
            tp.rect_filled(Rect::from_min_max(pos2(x0 + sa as f32 * cw, y), pos2(x0 + sb as f32 * cw, y + lh)), 2.0, pal.symbol_highlight);
        }
        if let (Some(w), true) = (&sel_word, highlights.is_empty()) {
            let mut from = 0;
            while let Some(i) = text[from..].find(w.as_str()) {
                let s = from + i;
                let e = s + w.len();
                let before_ok = text[..s].chars().last().map(|c| !(c.is_alphanumeric() || c == '_')).unwrap_or(true);
                let after_ok = text[e..].chars().next().map(|c| !(c.is_alphanumeric() || c == '_')).unwrap_or(true);
                if before_ok && after_ok {
                    let ca = text[..s].chars().count();
                    let cb = ca + w.chars().count();
                    let r = Rect::from_min_max(pos2(x0 + vcol(&map, ca) as f32 * cw, y), pos2(x0 + vcol(&map, cb) as f32 * cw, y + lh));
                    tp.rect_filled(r, 2.0, pal.selection.gamma_multiply(0.45));
                }
                from = e;
            }
        }
        // Selections.
        for s in &sels {
            if s.is_empty() || s.start().line > line || s.end().line < line {
                continue;
            }
            let a = if s.start().line == line { vcol(&map, s.start().col) } else { 0 };
            let b = if s.end().line == line { vcol(&map, s.end().col) } else { disp.chars().count() + 1 };
            let r = Rect::from_min_max(pos2(x0 + a as f32 * cw, y), pos2(x0 + b as f32 * cw, y + lh));
            tp.rect_filled(r, 0.0, pal.selection);
        }
        // Indent guides.
        let indent = guide_level(line);
        let mut g = tab;
        while g <= indent && tab > 0 {
            let col = g - tab;
            let gx = (line_x + col as f32 * cw).round() + 0.5;
            if gx > lay.text_left - 1.0 {
                let active = active_guide.map(|(c, a, b)| c == col && line >= a && line <= b).unwrap_or(false);
                all_tp.vline(gx, y..=y + lh, Stroke::new(1.0_f32, if active { pal.indent_guide_active } else { pal.indent_guide }));
            }
            g += tab;
        }
        // Whitespace rendering.
        if render_ws == "all" || (render_ws == "selection" && sels.iter().any(|s| !s.is_empty() && s.start().line <= line && s.end().line >= line)) {
            for (i, c) in text.chars().enumerate() {
                let inside =
                    render_ws == "all" || sels.iter().any(|s| !s.is_empty() && s.start() <= Position::new(line, i) && Position::new(line, i) < s.end());
                if !inside {
                    continue;
                }
                let px = x0 + vcol(&map, i) as f32 * cw;
                if c == ' ' {
                    tp.circle_filled(pos2(px + cw / 2.0, y + lh / 2.0), 1.0, pal.whitespace);
                } else if c == '\t' {
                    tp.text(pos2(px, y + lh / 2.0), Align2::LEFT_CENTER, "→", font.clone(), pal.whitespace);
                }
            }
        }
        // Text with token colors.
        let mut depth = line_depths[ri - first];
        let model = &doc.ed.model;
        let toks = doc.tokens.tokens(line, model_lines, &|i| model.line(i)).to_vec();
        let mut job = egui::text::LayoutJob::default();
        let fmt = |c: Color32, italic: bool| egui::TextFormat { font_id: font.clone(), color: c, italics: italic, ..Default::default() };
        let chars: Vec<char> = disp.chars().collect();
        let mut colors: Vec<(Color32, bool)> = vec![(pal.editor_fg, false); chars.len()];
        let mut quoted = vec![false; chars.len()];
        for t in &toks {
            let rule = wb.theme.token_style(t.scope);
            let (c, it) = rule.map(|r| (r.foreground.map(style::c).unwrap_or(pal.editor_fg), r.italic)).unwrap_or((pal.editor_fg, false));
            let a = vcol(&tmap, t.start).min(chars.len());
            let b = vcol(&tmap, t.end).min(chars.len());
            if a < b {
                colors[a..b].fill((c, it));
                if rustide_syntax::is_text(t.scope) {
                    quoted[a..b].fill(true);
                }
            }
        }
        for &(a, b, scope) in doc.semantic.spans(line, model_lines, &text) {
            let Some(rule) = wb.theme.token_style(scope) else { continue };
            let (a, b) = (vcol(&tmap, a).min(chars.len()), vcol(&tmap, b).min(chars.len()));
            colors[a..b.max(a)].fill((rule.foreground.map(style::c).unwrap_or(pal.editor_fg), rule.italic));
        }
        // Bracket pair colors: cycle three colors by nesting depth, outside strings and comments.
        if bracket_colors {
            for (k, ch) in chars.iter().enumerate() {
                match ch {
                    '(' | '[' | '{' => {
                        if !quoted[k] {
                            colors[k] = (pal.brackets[depth as usize % 3], false);
                        }
                        depth += 1;
                    }
                    ')' | ']' | '}' => {
                        depth = depth.saturating_sub(1);
                        if !quoted[k] {
                            colors[k] = (pal.brackets[depth as usize % 3], false);
                        }
                    }
                    _ => {}
                }
            }
        }
        for d in &line_decos {
            let a = if d.start.line == line { vcol(&tmap, d.start.col) } else { 0 }.min(chars.len());
            let b = if d.end.line == line { vcol(&tmap, d.end.col) } else { chars.len() }.min(chars.len());
            for c in colors.get_mut(a..b.max(a)).into_iter().flatten() {
                c.0 = d.color.unwrap_or(c.0);
                c.1 |= d.italic;
                if let Some(o) = d.opacity {
                    c.0 = c.0.gamma_multiply(o);
                }
            }
        }
        let hint_fmt = egui::TextFormat { font_id: font.clone(), color: pal.inlay_fg, background: pal.inlay_bg, ..Default::default() };
        let (mut i, mut hk) = (0, 0);
        loop {
            while hk < hint_at.len() && hint_at[hk].0 <= i {
                let fmt = match &hint_at[hk].2 {
                    Some(a) => egui::TextFormat {
                        color: a.color.unwrap_or(pal.inlay_fg),
                        background: a.background.unwrap_or(Color32::TRANSPARENT),
                        italics: a.italic,
                        ..hint_fmt.clone()
                    },
                    None => hint_fmt.clone(),
                };
                job.append(hint_at[hk].1, 0.0, fmt);
                hk += 1;
            }
            if i >= chars.len() {
                break;
            }
            let stop = hint_at.get(hk).map(|h| h.0).unwrap_or(chars.len());
            let (c, it) = colors[i];
            let mut j = i;
            while j < chars.len() && j < stop && colors[j] == (c, it) {
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            job.append(&s, 0.0, fmt(c, it));
            i = j;
        }
        let mut text_w = 0.0;
        if !chars.is_empty() || !hint_at.is_empty() {
            let galley = ui.fonts(|f| f.layout_job(job));
            let gy = y + (lh - galley.size().y) / 2.0;
            text_w = galley.size().x;
            tp.galley(pos2(x0, gy), galley, pal.editor_fg);
        }
        for d in line_decos.iter().filter(|d| d.underline || d.strike) {
            let (a, b) = deco_span(d);
            let xs = x0 + a as f32 * cw..=x0 + b as f32 * cw;
            let stroke = Stroke::new(1.0_f32, d.color.unwrap_or(pal.editor_fg));
            if d.underline {
                tp.hline(xs.clone(), y + lh - 2.5, stroke);
            }
            if d.strike {
                tp.hline(xs, y + lh / 2.0, stroke);
            }
        }
        // Texts extensions attach at the end of the line.
        if row.is_last() {
            let len = doc.ed.model.line_len_chars(line);
            let end = |p: Position| p.line == line && p.col >= len;
            for a in line_decos.iter().flat_map(|d| [d.before.as_ref().filter(|_| end(d.start)), d.after.as_ref().filter(|_| end(d.end))].into_iter().flatten())
            {
                let fmt = egui::TextFormat {
                    font_id: font.clone(),
                    color: a.color.unwrap_or(pal.inlay_fg),
                    background: a.background.unwrap_or(Color32::TRANSPARENT),
                    italics: a.italic,
                    ..Default::default()
                };
                let g = ui.fonts(|f| f.layout_job(egui::text::LayoutJob::single_section(a.text.clone(), fmt)));
                let w = g.size().x;
                tp.galley(pos2(x0 + text_w, y + (lh - g.size().y) / 2.0), g, pal.inlay_fg);
                text_w += w;
            }
        }
        // Blame of the cursor line, while the blame matches this version of the text.
        let failure = failures.iter().find(|f| f.0 == line).filter(|_| row.is_last() && !suggested);
        if let Some((_, text)) = failure {
            tp.text(pos2(x0 + text_w + cw * 3.0, y + lh / 2.0), Align2::LEFT_CENTER, text, FontId::proportional(wb.font_size * 0.9), pal.test_failed);
        } else if row.is_last() && line == cursor_line && doc.blame.0 == doc.version() && !suggested {
            if let Some(b) = doc.blame.1.get(line).and_then(super::blame::label) {
                tp.text(
                    pos2(x0 + text_w + cw * if doc.folds.contains_key(&line) { 6.0 } else { 3.0 }, y + lh / 2.0),
                    Align2::LEFT_CENTER,
                    b,
                    FontId::proportional(wb.font_size * 0.9),
                    pal.inlay_fg.gamma_multiply(0.75),
                );
            }
        }
        // Commands of servers and extensions, after everything else on the line.
        if row.is_last() && !suggested {
            let here: Vec<&rustide_lsp::CodeLens> = doc.lenses.all().filter(|l| l.line == line).collect();
            if !here.is_empty() {
                let area = Rect::from_min_max(pos2(lay.text_left, y), pos2(lay.content.max.x, y + lh));
                let blamed = if line == cursor_line && doc.blame.0 == doc.version() { doc.blame.1.get(line).and_then(super::blame::label) } else { None };
                let skip = blamed.map(|b| ui.painter().layout_no_wrap(b, FontId::proportional(wb.font_size * 0.9), pal.fg).size().x + 2.0 * cw).unwrap_or(0.0);
                let at = pos2(x0 + text_w + cw * if doc.folds.contains_key(&line) { 6.0 } else { 3.0 } + skip, y);
                actions.extend(super::ext_more::lens_ui(ui, id, &here, at, area, wb.font_size * 0.85, &pal).0);
            }
        }
        // Folding: "⋯" after a folded header; arrows in the margin while the mouse is over it.
        let folded = doc.folds.contains_key(&line);
        if folded && row.is_last() {
            let chip = Rect::from_min_size(pos2(x0 + text_w + cw, y + lh * 0.2), vec2(cw * 2.4, lh * 0.6));
            tp.rect_filled(chip, 4.0, pal.surface);
            for k in -1..=1 {
                tp.circle_filled(pos2(chip.center().x + k as f32 * 5.0, chip.center().y), 1.3, pal.desc);
            }
        }
        if row.is_first() && (folded || (over_gutter && can_fold(&doc.ed.model, line, tab))) {
            let c = pos2(lay.deco_left + 13.0, y + lh / 2.0);
            let hot = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| fold_x.contains(&p.x) && (y..y + lh).contains(&p.y));
            if hot {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let icon = if folded { Icon::ChevronRight } else { Icon::ChevronDown };
            icons::paint(&painter, Rect::from_center_size(c, vec2(13.0, 13.0)), icon, if hot { pal.fg } else { pal.desc });
        }
        // Diagnostics squiggles.
        for d in &doc.diagnostics {
            if d.range.start.0 > line || d.range.end.0 < line {
                continue;
            }
            let a16 = if d.range.start.0 == line { d.range.start.1 } else { 0 };
            let b16 = if d.range.end.0 == line { d.range.end.1 } else { usize::MAX };
            let a = rustide_rpc::utf16_to_char(&text, a16);
            let mut b = rustide_rpc::utf16_to_char(&text, b16.min(1 << 20));
            if b <= a {
                b = a + 1;
            }
            let col = match d.severity {
                DSev::Error => pal.error,
                DSev::Warning => pal.warning,
                _ => pal.info,
            };
            if d.severity == DSev::Hint {
                continue;
            }
            let xa = x0 + vcol(&map, a) as f32 * cw;
            let xb = x0 + vcol(&map, b) as f32 * cw;
            let base = y + lh - 2.0;
            let mut pts = Vec::new();
            let mut x = xa;
            let mut up = true;
            while x < xb {
                pts.push(pos2(x, if up { base - 1.5 } else { base + 1.0 }));
                x += 2.0;
                up = !up;
            }
            pts.push(pos2(xb, base));
            tp.add(egui::Shape::line(pts, Stroke::new(1.0_f32, col)));
        }
        // What follows belongs to the line, not to each of its rows.
        if !row.is_first() {
            continue;
        }
        // Line number.
        let num = if relative_numbers && !is_cursor_line { (line as isize - primary.head.line as isize).unsigned_abs() } else { line + 1 };
        painter.text(
            pos2(lay.numbers_right, y + lh / 2.0),
            Align2::RIGHT_CENTER,
            num.to_string(),
            font.clone(),
            if is_cursor_line { pal.line_num_active } else { pal.line_num },
        );
        if let Some(g) = line_decos.iter().find(|d| d.start.line == line).and_then(|d| d.gutter.as_deref()) {
            super::media::picture(&painter, Rect::from_center_size(pos2(lay.glyph_left + 9.0, y + lh / 2.0), vec2(16.0, 16.0)), g);
        }
        // Light bulb: yellow with a quick fix, dimmer for refactorings only.
        if let Some((_, fix)) = bulb.filter(|(l, _)| *l == line) {
            let c = pos2(lay.glyph_left + 9.0, y + lh / 2.0 - 1.5);
            let r = (lh * 0.22).min(4.5);
            let color = if fix { Color32::from_rgb(0xff, 0xcc, 0x00) } else { Color32::from_rgb(0xff, 0xcc, 0x00).gamma_multiply(0.55) };
            painter.circle_filled(c, r, color);
            painter.rect_filled(Rect::from_center_size(pos2(c.x, c.y + r + 1.2), vec2(r * 0.9, 2.2)), 0.5, pal.line_num_active);
        } else
        // Breakpoints and the current debug frame.
        if breakpoints.contains(&line) {
            let c = pos2(lay.glyph_left + 9.0, y + lh / 2.0);
            let r = (lh * 0.28).min(5.0);
            match bp_kinds.get(&line) {
                // A log point is a diamond; a breakpoint with a condition carries a small bar.
                Some(o) if !o.log_message.is_empty() => {
                    let pts = vec![pos2(c.x, c.y - r - 1.0), pos2(c.x + r + 1.0, c.y), pos2(c.x, c.y + r + 1.0), pos2(c.x - r - 1.0, c.y)];
                    painter.add(egui::Shape::convex_polygon(pts, pal.breakpoint, Stroke::NONE));
                }
                Some(_) => {
                    painter.circle_filled(c, r, pal.breakpoint);
                    painter.rect_filled(Rect::from_center_size(c, vec2(r * 1.1, 1.6)), 0.0, pal.editor_bg);
                }
                None => {
                    painter.circle_filled(c, r, pal.breakpoint);
                }
            }
        } else if let Some((_, state)) = tests.iter().find(|t| t.0 == line) {
            let c = pos2(lay.glyph_left + 9.0, y + lh / 2.0);
            let over = gutter.hover_pos().is_some_and(|p| p.x < lay.glyph_left + 18.0 && (p.y - c.y).abs() <= lh / 2.0);
            super::testing::paint_mark(ui, c, (lh * 0.8).min(16.0), *state, over, &pal);
        }
        if debug_line.as_ref().map(|(p, l)| doc.path.as_deref() == Some(p.as_path()) && *l == line).unwrap_or(false) {
            let cx = lay.glyph_left + 9.0;
            let cy = y + lh / 2.0;
            painter.add(egui::Shape::convex_polygon(
                vec![pos2(cx - 5.0, cy - 4.0), pos2(cx + 1.0, cy - 4.0), pos2(cx + 5.0, cy), pos2(cx + 1.0, cy + 4.0), pos2(cx - 5.0, cy + 4.0)],
                Color32::from_rgb(0xff, 0xcc, 0x00),
                Stroke::NONE,
            ));
        }
    }
    // Hover dot for breakpoints in the glyph margin.
    if let Some(p) = gutter.hover_pos() {
        if p.x < lay.glyph_left + 18.0 {
            let row = ((p.y - rect.min.y + doc.scroll.y) / lh).floor() as usize;
            if row < rows && !breakpoints.contains(&view.row(row).line) && !tests.iter().any(|t| t.0 == view.row(row).line) {
                let y = rect.min.y + view.first_row(view.row(row).line) as f32 * lh - doc.scroll.y;
                painter.circle_filled(pos2(lay.glyph_left + 9.0, y + lh / 2.0), (lh * 0.28).min(5.0), pal.breakpoint.gamma_multiply(0.4));
            }
        }
    }
    // Rulers.
    for r in &rulers {
        let x = lay.text_left - doc.scroll.x + *r as f32 * cw;
        all_tp.vline(x, rect.y_range(), Stroke::new(1.0_f32, pal.indent_guide));
    }
    // Source control gutter (quick diff).
    for h in doc.hunks.iter().filter(|_| diff_marks) {
        let kind = h.kind();
        let (a, b) = (h.new_start, h.new_start + h.new_len);
        let col = match kind {
            rustide_text::diff::HunkKind::Added => pal.gutter_added,
            rustide_text::diff::HunkKind::Modified => pal.gutter_modified,
            rustide_text::diff::HunkKind::Deleted => pal.gutter_deleted,
        };
        if kind == rustide_text::diff::HunkKind::Deleted {
            let y = rect.min.y + view.first_row(a) as f32 * lh - doc.scroll.y;
            painter.add(egui::Shape::convex_polygon(
                vec![pos2(lay.deco_left, y - 4.0), pos2(lay.deco_left + 5.0, y), pos2(lay.deco_left, y + 4.0)],
                col,
                Stroke::NONE,
            ));
        } else {
            let y0 = rect.min.y + view.first_row(a) as f32 * lh - doc.scroll.y;
            let y1 = (rect.min.y + view.first_row(b) as f32 * lh - doc.scroll.y).max(y0 + if view.is_hidden(a) { 0.0 } else { lh });
            if y1 >= rect.min.y && y0 <= rect.max.y {
                painter.rect_filled(Rect::from_min_max(pos2(lay.deco_left + 1.0, y0), pos2(lay.deco_left + 4.0, y1)), 1.5, col);
            }
        }
    }
    for c in &doc.conflicts.1 {
        if (first_line..last_line).contains(&c.start) && !view.is_hidden(c.start) {
            let y = rect.min.y + view.first_row(c.start) as f32 * lh - doc.scroll.y;
            let row = Rect::from_min_max(pos2(lay.text_left, y), pos2(lay.content.max.x, y + lh));
            if rect.contains_rect(row) {
                actions.extend(super::git_more::conflict_buttons(ui, id, c.start, row, &pal));
            }
        }
    }
    // Cursors.
    if (focused || wb.screenshot.is_some()) && blink_on {
        for s in &sels {
            let line = s.head.line;
            if line < first_line || line >= last_line {
                continue;
            }
            let (x, y) = cursor_at(doc, &view, s.head, cw);
            let (x, y) = (lay.text_left + x, rect.min.y + y as f32 * lh - doc.scroll.y);
            let r = match cursor_style.as_str() {
                "block" => Rect::from_min_size(pos2(x, y), vec2(cw, lh)),
                "underline" => Rect::from_min_size(pos2(x, y + lh - 2.0), vec2(cw, 2.0)),
                _ => Rect::from_min_size(pos2(x, y), vec2(2.0, lh)),
            };
            all_tp.rect_filled(r, 0.0, pal.cursor);
        }
    }
    // Sticky scroll: the header lines of the blocks the top visible line sits in, pinned on top.
    let mut sticky_jump: Option<usize> = None;
    if sticky_on && first > 0 && tab > 0 {
        let mut heads: Vec<usize> = Vec::new();
        let mut lvl = guide_level(first_line);
        let mut l = first_line;
        while l > 0 && lvl > 0 && first_line - l < 3000 {
            l -= 1;
            let t = doc.ed.model.line(l);
            let Some(n) = leading_cols(&t, tab) else { continue };
            let s = t.trim_start();
            let closing = s.starts_with(['}', ')', ']', '#', '*']) || s.starts_with("//");
            if n < lvl && !closing {
                heads.push(l);
                lvl = n;
            }
        }
        heads.reverse();
        heads.truncate(5);
        let model = &doc.ed.model;
        let x0 = lay.text_left - doc.scroll.x;
        for (k, &h) in heads.iter().enumerate() {
            let y = rect.min.y + k as f32 * lh;
            let row = Rect::from_min_max(pos2(rect.min.x, y), pos2(lay.content.max.x, y + lh));
            let resp = ui.interact(row, egui::Id::new(("sticky", gi, k)), Sense::click());
            painter.rect_filled(row, 0.0, if resp.hovered() { pal.line_highlight } else { pal.editor_bg });
            painter.text(pos2(lay.numbers_right, y + lh / 2.0), Align2::RIGHT_CENTER, (h + 1).to_string(), font.clone(), pal.line_num);
            let text = model.line(h);
            let (disp, map) = expand_tabs(&text, tab, stop_after);
            let chars: Vec<char> = disp.chars().collect();
            let mut colors = vec![pal.editor_fg; chars.len()];
            for t in doc.tokens.tokens(h, model_lines, &|i| model.line(i)).iter() {
                let c = wb.theme.token_style(t.scope).and_then(|r| r.foreground).map(style::c).unwrap_or(pal.editor_fg);
                let (a, b) = (vcol(&map, t.start).min(chars.len()), vcol(&map, t.end).min(chars.len()));
                if a < b {
                    colors[a..b].fill(c);
                }
            }
            let mut job = egui::text::LayoutJob::default();
            let mut i = 0;
            while i < chars.len() {
                let c = colors[i];
                let mut j = i;
                while j < chars.len() && colors[j] == c {
                    j += 1;
                }
                job.append(&chars[i..j].iter().collect::<String>(), 0.0, egui::TextFormat { font_id: font.clone(), color: c, ..Default::default() });
                i = j;
            }
            let galley = ui.fonts(|f| f.layout_job(job));
            all_tp.galley(pos2(x0, y + (lh - galley.size().y) / 2.0), galley, pal.editor_fg);
            if resp.clicked() {
                sticky_jump = Some(h);
            }
        }
        if !heads.is_empty() {
            // A soft shadow under the pinned rows separates them from the scrolling text.
            let bottom = rect.min.y + heads.len() as f32 * lh;
            painter.hline(rect.min.x..=lay.content.max.x, bottom - 0.5, Stroke::new(1.0_f32, pal.card_border));
            for s in 0..6 {
                let a = (40.0 * (1.0 - s as f32 / 6.0)) as u8;
                painter.hline(rect.min.x..=lay.content.max.x, bottom + s as f32 + 0.5, Stroke::new(1.0_f32, Color32::from_black_alpha(a)));
            }
        }
    }
    if let Some(h) = sticky_jump {
        doc.scroll.y = view.first_row(h) as f32 * lh;
    }
    // Minimap: 1px per char, 2px per line, colored by token (VS Code renders characters).
    if let Some(mm) = lay.minimap {
        painter.rect_filled(mm, 0.0, pal.minimap_bg);
        let row_h = 2.0f32;
        let total_h = rows as f32 * row_h;
        let visible_rows = (mm.height() / row_h) as usize;
        // Scroll the minimap with the editor when the file is taller than it.
        let ratio = if max_y > 0.0 { doc.scroll.y / max_y } else { 0.0 };
        let mm_first = if rows > visible_rows { ((rows - visible_rows) as f32 * ratio) as usize } else { 0 };
        let model = &doc.ed.model;
        for (k, row) in (mm_first..(mm_first + visible_rows).min(rows)).map(|r| view.row(r)).enumerate() {
            let line = row.line;
            let y = mm.min.y + k as f32 * row_h;
            let text = model.line(line);
            let toks = doc.tokens.tokens(line, model_lines, &|i| model.line(i)).to_vec();
            let chars: Vec<char> = text.chars().take(row.end).take(row.start.saturating_add(minimap_columns)).collect();
            let mut col_of = vec![pal.editor_fg; chars.len()];
            for t in &toks {
                let c = wb.theme.token_style(t.scope).and_then(|r| r.foreground).map(style::c).unwrap_or(pal.editor_fg);
                let (a, b) = (t.start.min(chars.len()), t.end.min(chars.len()));
                if a < b {
                    col_of[a..b].fill(c);
                }
            }
            let mut x = row.indent;
            let mut i = row.start.min(chars.len());
            while i < chars.len() {
                if chars[i].is_whitespace() {
                    x += if chars[i] == '\t' { tab } else { 1 };
                    i += 1;
                    continue;
                }
                let c = col_of[i];
                let mut j = i;
                while j < chars.len() && !chars[j].is_whitespace() && col_of[j] == c {
                    j += 1;
                }
                let w = (j - i) as f32 * 0.9;
                painter.rect_filled(Rect::from_min_size(pos2(mm.min.x + 4.0 + x as f32 * 0.9, y), vec2(w, row_h - 0.5)), 0.0, c.gamma_multiply(0.55));
                x += j - i;
                i = j;
            }
        }
        // Visible-area slider.
        let sy = mm.min.y + (first as f32 - mm_first as f32) * row_h;
        let sh = (view_h / lh) * row_h;
        let slider = Rect::from_min_size(pos2(mm.min.x, sy), vec2(mm.width(), sh.min(total_h.max(sh))));
        let mresp = ui.interact(mm, egui::Id::new(("minimap", gi)), Sense::click_and_drag());
        if mresp.hovered() || mresp.dragged() {
            painter.rect_filled(slider, 0.0, pal.scrollbar.gamma_multiply(0.6));
        } else {
            painter.rect_filled(slider, 0.0, pal.scrollbar.gamma_multiply(0.3));
        }
        if let Some(p) = mresp.interact_pointer_pos() {
            if mresp.clicked() || mresp.dragged() {
                let line = mm_first as f32 + (p.y - mm.min.y) / row_h;
                doc.scroll.y = ((line * lh) - view_h / 2.0).clamp(0.0, max_y);
            }
        }
    }
    // Vertical scrollbar with marks for diagnostics and the cursor (overview ruler).
    {
        let sb = lay.scrollbar;
        let total = max_y + view_h;
        let h = (view_h / total * sb.height()).max(20.0);
        let t = if max_y > 0.0 { doc.scroll.y / max_y } else { 0.0 };
        let thumb = Rect::from_min_size(pos2(sb.min.x, sb.min.y + t * (sb.height() - h)), vec2(sb.width(), h));
        let sresp = ui.interact(sb, egui::Id::new(("vscroll", gi)), Sense::click_and_drag());
        for (d, col) in doc.decorations.iter().filter_map(|d| Some((d, d.ruler?))) {
            let y = sb.min.y + d.start.line as f32 / line_count.max(1) as f32 * sb.height();
            painter.rect_filled(Rect::from_min_size(pos2(sb.min.x + 1.0, y), vec2(4.0, 3.0)), 0.0, col);
        }
        for d in &doc.diagnostics {
            let y = sb.min.y + d.range.start.0 as f32 / line_count.max(1) as f32 * sb.height();
            let col = if d.severity == DSev::Error {
                pal.error
            } else if d.severity == DSev::Warning {
                pal.warning
            } else {
                continue;
            };
            painter.rect_filled(Rect::from_min_size(pos2(sb.max.x - 5.0, y), vec2(5.0, 3.0)), 0.0, col);
        }
        let cy = sb.min.y + primary.head.line as f32 / line_count.max(1) as f32 * sb.height();
        painter.hline(sb.x_range(), cy, Stroke::new(2.0_f32, pal.cursor.gamma_multiply(0.6)));
        if max_y > 0.0 {
            painter.rect_filled(
                thumb.shrink2(vec2(3.0, 2.0)),
                4.0,
                if sresp.dragged() || sresp.hovered() { pal.scrollbar.gamma_multiply(1.4) } else { pal.scrollbar },
            );
        }
        if sresp.dragged() {
            doc.scroll.y = (doc.scroll.y + sresp.drag_delta().y / (sb.height() - h).max(1.0) * max_y).clamp(0.0, max_y);
        } else if sresp.clicked() {
            if let Some(p) = sresp.interact_pointer_pos() {
                doc.scroll.y = (((p.y - sb.min.y) / sb.height()) * total - view_h / 2.0).clamp(0.0, max_y);
            }
        }
    }
    // Popups anchored at the cursor.
    let cursor_screen = {
        let (x, row) = cursor_at(doc, &view, primary.head, cw);
        pos2(lay.text_left + x, rect.min.y + (row + 1) as f32 * lh - doc.scroll.y)
    };
    if active_group {
        wb.cursor_screen = Some(cursor_screen);
    }
    // Keyboard input to the editor.
    if active_group && focused && wb.quick.is_none() && wb.dialog.is_none() {
        editor_input(wb, ui, id);
    }
    // Find widget overlay.
    if wb.docs.get_mut(&id).is_some_and(|d| d.tokens.pending()) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(8));
    }
    if active_group && wb.find.visible {
        find_widget(wb, ui, rect, lay.content.max.x - 10.0, id);
    }
    if active_group {
        ghost_text(wb, ui, id, pos2(cursor_screen.x, cursor_screen.y - lh), lay.content);
        super::ai_edit::show(wb, ui, id, lay.content, cursor_screen.y);
    }
    completion_widget(wb, ui, id);
    hover_widget(wb, ui, id);
    signature_widget(wb, ui, id);
    resp.context_menu(|ui| text_menu(wb, ui, id));
    wb.actions.extend(actions);
}

/// The AI's suggestion: the rest of the line after the cursor, and what follows in a box below,
/// over the text (which it does not move).
fn ghost_text(wb: &Workbench, ui: &egui::Ui, id: u64, at: egui::Pos2, clip: Rect) {
    let Some(g) = wb.ghost(id) else { return };
    let pal = &wb.pal;
    let (font, lh, cw) = (FontId::monospace(wb.font_size), wb.line_height, wb.char_width);
    let p = ui.painter().with_clip_rect(clip);
    let doc = &wb.docs[&id];
    let line = doc.ed.model.line(g.at.line);
    let tab = doc.ed.options.tab_size.max(1);
    let mut lines: Vec<String> = g.text.lines().map(|l| expand_tabs(l, tab, usize::MAX).0).collect();
    let color = pal.editor_fg.gamma_multiply(0.5);
    // Text after the cursor would be covered: then all of it goes in the box.
    let inline = line.chars().skip(g.at.col).all(char::is_whitespace);
    let mut left = at.x;
    if inline {
        p.text(pos2(at.x, at.y + lh / 2.0), Align2::LEFT_CENTER, lines.remove(0), font.clone(), color);
        // The next lines carry their own indentation, from the start of the line.
        left -= expand_tabs(&line.chars().take(g.at.col).collect::<String>(), tab, usize::MAX).0.chars().count() as f32 * cw;
    }
    if lines.is_empty() {
        return;
    }
    let galleys: Vec<_> = lines.into_iter().map(|l| p.layout_no_wrap(l, font.clone(), color)).collect();
    let w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let r = Rect::from_min_size(pos2(left - 6.0, at.y + lh), vec2(w + 12.0, galleys.len() as f32 * lh + 4.0));
    p.rect(r, style::RADIUS_SMALL, pal.editor_bg, Stroke::new(1.0_f32, pal.widget_border), egui::StrokeKind::Inside);
    for (i, g) in galleys.into_iter().enumerate() {
        let y = r.min.y + 2.0 + i as f32 * lh + (lh - g.size().y) / 2.0;
        p.galley(pos2(left, y), g, color);
    }
}

/// The menu of a right click on the text.
fn text_menu(wb: &mut Workbench, ui: &mut egui::Ui, id: u64) {
    wb.hover = None;
    wb.hover_probe = None;
    let groups: [&[(&str, &str)]; 5] = [
        &[
            ("Ir para a definição", "editor.action.revealDefinition"),
            ("Ir para a definição do tipo", "editor.action.goToTypeDefinition"),
            ("Ir para as implementações", "editor.action.goToImplementation"),
            ("Ir para as referências", "editor.action.goToReferences"),
            ("Espiar a definição", "editor.action.peekDefinition"),
            ("Mostrar quem chama esta função", "references-view.showIncomingCalls"),
        ],
        &[
            ("Renomear símbolo", "editor.action.rename"),
            ("Formatar documento", "editor.action.formatDocument"),
            ("Formatar a seleção", "editor.action.formatSelection"),
            ("Correção rápida...", "editor.action.quickFix"),
        ],
        &[
            ("Editar com a IA...", "inlineChat.start"),
            ("Explicar com a IA", "chat.explain"),
            ("Corrigir com a IA", "chat.fix"),
            ("Sugerir código aqui", "editor.action.inlineSuggest.trigger"),
            ("Enviar arquivo ao chat", "chat.attachFile"),
        ],
        &[("Recortar", "editor.action.clipboardCutAction"), ("Copiar", "editor.action.clipboardCopyAction"), ("Colar", "editor.action.clipboardPasteAction")],
        &[("Paleta de comandos...", "workbench.action.showCommands")],
    ];
    ui.set_min_width(250.0);
    let mut run: Option<(String, Option<serde_json::Value>)> = None;
    let entries = wb.ext_menu(ui.ctx(), "editor/context", &|k| (k == "editorTextFocus" || k == "editorFocus").then(|| "true".into()));
    for (i, g) in groups.iter().enumerate() {
        if i == 4 && !entries.is_empty() {
            if let Some(c) = super::ext_ui::menu_ui(ui, &entries) {
                let file = wb.docs.get(&id).and_then(|d| d.path.clone());
                run = Some((c, file.map(|f| serde_json::json!([{ "$file": f }]))));
            }
        }
        if i > 0 {
            ui.separator();
        }
        for (label, cmd) in g.iter() {
            let keys = match *cmd {
                "editor.action.clipboardCutAction" => Some("Ctrl+X".to_string()),
                "editor.action.clipboardCopyAction" => Some("Ctrl+C".into()),
                "editor.action.clipboardPasteAction" => Some("Ctrl+V".into()),
                c => wb.keybindings.label_for(c),
            };
            let keys = keys.map(|k| if cfg!(target_os = "macos") { k.replace("Ctrl+", "Cmd+") } else { k });
            if ui.add(egui::Button::new(crate::i18n::t(label)).shortcut_text(keys.unwrap_or_default())).clicked() {
                run = Some((cmd.to_string(), None));
                ui.close_menu();
            }
        }
    }
    if let Some((c, args)) = run {
        // The palette takes the focus; everything else goes on in the text.
        wb.editor_focus_request = c != "workbench.action.showCommands" && !c.starts_with("chat.");
        wb.actions.push(Action::Run(c, args));
    }
}

/// Where the cursor at `p` is drawn: x from the left of the text, and its row.
fn cursor_at(doc: &super::document::Document, view: &super::view_map::ViewMap, p: Position, cw: f32) -> (f32, usize) {
    let text = doc.ed.model.line(p.line);
    let v = doc.cursor_vcol(p.line, &text, p.col);
    let r = view.row_of(p.line, v);
    let row = view.row(r);
    ((v.saturating_sub(row.start) + row.indent) as f32 * cw - doc.scroll.x, r)
}

impl Workbench {
    pub fn word_prefix_start(&self, id: u64) -> Position {
        let d = &self.docs[&id];
        let h = d.ed.primary().head;
        let chars: Vec<char> = d.ed.model.line(h.line).chars().collect();
        let mut c = h.col.min(chars.len());
        while c > 0 && (chars[c - 1].is_alphanumeric() || chars[c - 1] == '_') {
            c -= 1;
        }
        Position::new(h.line, c)
    }
}

fn editor_input(wb: &mut Workbench, ui: &mut egui::Ui, id: u64) {
    let events = ui.input(|i| i.events.clone());
    let mut typed_trigger = false;
    let mut sig_trigger = false;
    let mut changed_line: Option<usize> = None;
    let page = ((ui.max_rect().height() / wb.line_height) as isize - 2).max(1);
    for ev in events {
        let Some(doc) = wb.docs.get_mut(&id) else { return };
        let before_line = doc.ed.selections.iter().map(|s| s.start().line).min().unwrap_or(0);
        let v0 = doc.version();
        match ev {
            Event::Text(t) => {
                if t.chars().all(|c| c.is_control()) {
                    continue;
                }
                let c = t.chars().last().unwrap_or(' ');
                if t.chars().count() == 1 && !c.is_alphanumeric() && c != '\\' && super::unicode_input::applies(&doc.language) {
                    super::unicode_input::apply(&mut doc.ed);
                }
                doc.ed.type_text(&t);
                if c == '(' || c == ',' {
                    sig_trigger = true;
                } else if c == ')' {
                    wb.signature = None;
                }
                if c.is_alphanumeric() || c == '_' || super::ext_ui::suggests_on(wb.ext_host.as_ref(), &doc.language, c) {
                    typed_trigger = true;
                } else {
                    wb.completion = None;
                }
            }
            Event::Copy => {
                let t = doc.ed.copy_text();
                ui.ctx().copy_text(t);
            }
            Event::Cut => {
                let t = doc.ed.cut();
                ui.ctx().copy_text(t);
            }
            Event::Paste(s) => doc.ed.paste(&s),
            Event::Key { key, pressed: true, modifiers: m, .. } => {
                let word = m.ctrl || m.alt && cfg!(target_os = "macos");
                // Suggest widget navigation.
                if let Some(cmp) = wb.completion.as_mut().filter(|c| c.doc == id) {
                    let n = filtered(wb_ref_items(&cmp.items), &current_prefix(doc, cmp.anchor)).len();
                    match key {
                        Key::ArrowDown => {
                            cmp.selected = (cmp.selected + 1) % n.max(1);
                            continue;
                        }
                        Key::ArrowUp => {
                            cmp.selected = (cmp.selected + n.max(1) - 1) % n.max(1);
                            continue;
                        }
                        Key::Enter | Key::Tab => {
                            let items = cmp.items.clone();
                            let (anchor, tail) = (cmp.anchor, cmp.tail);
                            let sel = cmp.selected;
                            let prefix = current_prefix(doc, anchor);
                            let f = filtered(&items, &prefix);
                            if let Some(&i) = f.get(sel) {
                                accept_completion(doc, &items[i], anchor, tail);
                                wb.suggestion_accepted(id, &items[i], anchor.line);
                            }
                            wb.completion = None;
                            changed_line = Some(changed_line.unwrap_or(usize::MAX).min(before_line));
                            continue;
                        }
                        Key::Escape => {
                            wb.completion = None;
                            continue;
                        }
                        _ => {}
                    }
                }
                // A suggestion of the AI ahead of the cursor.
                if matches!(key, Key::Tab | Key::Escape) && !m.ctrl && !m.shift && !m.alt && wb.ghost(id).is_some() {
                    if key == Key::Escape {
                        wb.suggest.ghost = None;
                    } else {
                        wb.ghost_accept(id);
                        changed_line = Some(changed_line.unwrap_or(usize::MAX).min(before_line));
                    }
                    continue;
                }
                let Some(doc) = wb.docs.get_mut(&id) else { return };
                let s = m.shift;
                match key {
                    Key::ArrowLeft if !m.alt => {
                        if word {
                            doc.ed.move_word(false, s)
                        } else {
                            doc.ed.move_left(s)
                        }
                        doc.skip_folds(false, s)
                    }
                    Key::ArrowRight if !m.alt => {
                        if word {
                            doc.ed.move_word(true, s)
                        } else {
                            doc.ed.move_right(s)
                        }
                        doc.skip_folds(true, s)
                    }
                    Key::ArrowUp if !m.alt && !m.ctrl => doc.move_rows(-1, s),
                    Key::ArrowDown if !m.alt && !m.ctrl => doc.move_rows(1, s),
                    Key::ArrowUp if m.ctrl && !m.alt && !s => doc.scroll.y = (doc.scroll.y - wb.line_height).max(0.0),
                    Key::ArrowDown if m.ctrl && !m.alt && !s => doc.scroll.y += wb.line_height,
                    Key::PageUp => {
                        doc.move_rows(-page, s);
                        doc.scroll.y = (doc.scroll.y - page as f32 * wb.line_height).max(0.0);
                    }
                    Key::PageDown => {
                        doc.move_rows(page, s);
                        doc.scroll.y += page as f32 * wb.line_height;
                    }
                    Key::Home => {
                        if m.ctrl {
                            doc.ed.move_doc(false, s)
                        } else {
                            doc.ed.move_home(s)
                        }
                    }
                    Key::End => {
                        if m.ctrl {
                            doc.ed.move_doc(true, s)
                        } else {
                            doc.ed.move_end(s)
                        }
                    }
                    Key::Backspace => {
                        if word {
                            doc.ed.delete_word_left()
                        } else {
                            doc.ed.backspace()
                        }
                        if wb.completion.is_some() {
                            typed_trigger = true;
                        }
                    }
                    Key::Delete => {
                        if word {
                            doc.ed.delete_word_right()
                        } else {
                            doc.ed.delete_forward()
                        }
                    }
                    Key::Enter if !m.ctrl && !m.alt => {
                        if m.shift {
                            doc.ed.move_end(false);
                        }
                        doc.ed.newline()
                    }
                    Key::Tab if !m.ctrl && !m.shift => {
                        if !next_snippet_field(doc) {
                            doc.ed.tab()
                        }
                    }
                    Key::Escape => {
                        doc.snippet_fields.clear();
                        if wb.find.visible {
                            wb.find.visible = false;
                        } else if doc.ed.selections.len() > 1 {
                            let p = doc.ed.primary();
                            doc.ed.selections = vec![p];
                        } else if !doc.ed.primary().is_empty() {
                            let p = doc.ed.primary().head;
                            doc.ed.set_cursor(p, false);
                        }
                        wb.hover = None;
                    }
                    _ => continue,
                }
                doc.reveal = true;
            }
            _ => continue,
        }
        let doc = wb.docs.get_mut(&id).unwrap();
        doc.reveal = true;
        if doc.version() != v0 {
            let after = doc.ed.selections.iter().map(|s| s.start().line).min().unwrap_or(0);
            let l = before_line.min(after).saturating_sub(1);
            changed_line = Some(changed_line.map(|c: usize| c.min(l)).unwrap_or(l));
        }
        wb.last_activity = Instant::now();
    }
    if let Some(l) = changed_line {
        if let Some(d) = wb.docs.get_mut(&id) {
            d.changed_from(l);
            d.seen_version = d.version();
        }
    }
    if sig_trigger {
        wb.request_signature(id);
    }
    if typed_trigger {
        let anchor = wb.word_prefix_start(id);
        let keep = wb.completion.as_ref().map(|c| c.doc == id && c.anchor == anchor).unwrap_or(false);
        let at_dot = wb.docs.get(&id).map(|d| {
            let h = d.ed.primary().head;
            d.ed.model.line(h.line).chars().nth(h.col.wrapping_sub(1)).is_some_and(|c| super::ext_ui::suggests_on(wb.ext_host.as_ref(), &d.language, c))
        });
        if at_dot == Some(true) {
            wb.request_completion(id);
        } else if !keep {
            let wait = Duration::from_millis(wb.settings.usize_for("editor.quickSuggestionsDelay", None, 10).min(5000) as u64);
            wb.suggest_due = Some((id, Instant::now() + wait));
            ui.ctx().request_repaint_after(wait);
        }
        if let Some(c) = wb.completion.as_mut() {
            c.selected = 0;
        }
    }
}

fn wb_ref_items(v: &[CompletionItem]) -> &[CompletionItem] {
    v
}

fn current_prefix(doc: &super::document::Document, anchor: Position) -> String {
    let h = doc.ed.primary().head;
    if h.line != anchor.line || h.col < anchor.col {
        return String::new();
    }
    doc.ed.model.line(h.line).chars().skip(anchor.col).take(h.col - anchor.col).collect()
}

/// Items matching the typed prefix, best first (VS Code's suggest widget filters with the
/// fuzzy scorer and falls back to the server's sortText).
pub fn filtered(items: &[CompletionItem], prefix: &str) -> Vec<usize> {
    let mut v: Vec<(i32, usize)> =
        items.iter().enumerate().filter_map(|(i, it)| rustide_files::fuzzy::score(prefix, &it.filter_text).map(|(s, _)| (s, i))).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| items[a.1].sort_text.cmp(&items[b.1].sort_text)));
    v.into_iter().map(|(_, i)| i).take(200).collect()
}

fn accept_completion(doc: &mut super::document::Document, item: &CompletionItem, anchor: Position, tail: usize) {
    let h = doc.ed.primary().head;
    let (start, end) = match &item.range {
        Some(r) if r.start.0 == h.line => {
            let line = doc.ed.model.line(h.line);
            // What the range takes after the cursor goes too, wherever typing left it.
            let end = if r.end.0 == h.line { rustide_rpc::utf16_to_char(&line, r.end.1).saturating_sub(tail) } else { 0 };
            (Position::new(h.line, rustide_rpc::utf16_to_char(&line, r.start.1).min(h.col)), doc.ed.model.clamp(Position::new(h.line, h.col + end)))
        }
        _ => (anchor, h),
    };
    if item.snippet {
        insert_snippet(doc, start, end, &item.insert_text);
    } else {
        put_everywhere(doc, start, end, &item.insert_text);
    }
}

/// Puts `text` in place of `start..end`, which is around the main cursor, and does the same at
/// the other cursors that have the same text around them.
fn put_everywhere(doc: &mut super::document::Document, start: Position, end: Position, text: &str) {
    let main = doc.ed.model.offset_of(doc.ed.primary().head);
    let (a, b) = (doc.ed.model.offset_of(start), doc.ed.model.offset_of(end));
    let (before, after) = (main.saturating_sub(a), b.saturating_sub(main));
    let all = doc.ed.model.text();
    let mut places: Vec<(usize, usize)> = vec![(a, b)];
    for s in &doc.ed.selections[..doc.ed.selections.len() - 1] {
        let at = doc.ed.model.offset_of(s.head);
        let r = (at.saturating_sub(before), at + after);
        if s.is_empty() && at >= before && all.get(r.0..r.1) == all.get(a..b) && places.iter().all(|p| r.1 <= p.0 || r.0 >= p.1) {
            places.push(r);
        }
    }
    let grow = text.len() as isize - (b - a) as isize;
    let carets: Vec<usize> =
        places.iter().map(|p| (p.0 as isize + grow * places.iter().filter(|q| q.0 < p.0).count() as isize) as usize + text.len()).collect();
    places.sort_unstable();
    doc.ed.replace_ranges(places.into_iter().map(|(s, e)| (s, e, text.to_string())).collect());
    // The main cursor is the last one.
    doc.ed.selections = carets.iter().rev().map(|&c| Selection::caret(doc.ed.model.position_of(c))).collect();
}

/// Puts a snippet in place of `start..end` with the cursor on its first field.
pub fn insert_snippet(doc: &mut super::document::Document, start: Position, end: Position, body: &str) {
    let (text, fields) = insert_snippet_text(doc, start.line, body);
    put_text(doc, start, end, text, fields);
}

fn put_text(doc: &mut super::document::Document, start: Position, end: Position, text: String, fields: Vec<Vec<(usize, usize)>>) {
    let a = doc.ed.model.offset_of(start);
    let b = doc.ed.model.offset_of(end);
    doc.ed.replace_ranges(vec![(a, b, text.clone())]);
    // Offsets are bytes; fields are char ranges inside the inserted text.
    let byte = |c: usize| a + text.char_indices().nth(c).map(|(i, _)| i).unwrap_or(text.len());
    let len = doc_len(doc);
    // Kept by their distance from the end, which typing before them does not change.
    doc.snippet_fields = fields.iter().map(|f| f.iter().map(|&(s, e)| (len - byte(s), len - byte(e))).collect()).collect();
    let first = doc.snippet_fields.remove(0);
    select_field(doc, first);
}

/// Selects every place a field appears in, the main one last as the editor wants it.
fn select_field(doc: &mut super::document::Document, places: Vec<(usize, usize)>) {
    let len = doc_len(doc);
    doc.ed.selections =
        places.iter().rev().map(|&(s, e)| Selection::new(doc.ed.model.position_of(len - s), doc.ed.model.position_of(len - e.min(s)))).collect();
    doc.snippet_at = (len, places);
}

/// Writes `text` where the cursor is and leaves the cursor after it.
pub fn insert_at_cursor(doc: &mut super::document::Document, text: &str) {
    let at = doc.ed.primary().head;
    let n = text.chars().count();
    put_text(doc, at, at, text.to_string(), vec![vec![(n, n)]]);
}

fn doc_len(doc: &super::document::Document) -> usize {
    let last = doc.ed.model.line_count().saturating_sub(1);
    doc.ed.model.offset_of(Position::new(last, doc.ed.model.line_len_chars(last)))
}

/// Tab inside a snippet: selects its next field. False when there is none left to visit or the
/// cursor left the field it was on (the snippet session then ends).
pub fn next_snippet_field(doc: &mut super::document::Document) -> bool {
    if doc.snippet_fields.is_empty() {
        return false;
    }
    let next = doc.snippet_fields.remove(0);
    let len = doc_len(doc) as isize;
    let (before, places) = std::mem::take(&mut doc.snippet_at);
    // Each place of the field grew by the same; what comes before a place moved away from the end.
    let grown = len - before as isize;
    let each = grown / places.len().max(1) as isize;
    let now = |d: usize| d as isize + each * places.iter().filter(|p| p.0 < d || (p.0 == d && p.1 < d)).count() as isize;
    let cur = doc.ed.model.offset_of(doc.ed.primary().head) as isize;
    let inside = places.iter().any(|&(s, e)| {
        // `e` is where the place ends: only the ones after it count.
        let end = e as isize + each * places.iter().filter(|p| p.0 < e).count() as isize;
        let start = end + (s - e) as isize + each;
        (len - start..=len - end).contains(&cur)
    });
    let moved: Vec<(isize, isize)> = next.iter().map(|&(s, e)| (now(s), now(e))).collect();
    // A field inside the one just written over is gone.
    let gone = |&(s, e): &(usize, usize)| places.iter().any(|p| s <= p.0 && e >= p.1 && p.0 > p.1 && s != p.1 && e != p.0);
    let lost = grown != 0 && next.iter().any(gone);
    if lost || grown % places.len().max(1) as isize != 0 || !inside || moved.iter().any(|&(s, e)| e < 0 || s > len || s < e) {
        doc.snippet_fields.clear();
        return false;
    }
    doc.snippet_fields = doc.snippet_fields.iter().map(|f| f.iter().map(|&(s, e)| (now(s).max(0) as usize, now(e).max(0) as usize)).collect()).collect();
    select_field(doc, moved.into_iter().map(|(s, e)| (s as usize, e as usize)).collect());
    true
}

/// Expands a snippet for insertion on `line`: later lines keep that line's indentation and
/// tabs follow the document's indentation setting. Fields come back in Tab order.
pub fn insert_snippet_text(doc: &super::document::Document, line: usize, body: &str) -> (String, Vec<Vec<(usize, usize)>>) {
    let indent: String = doc.ed.model.line(line).chars().take_while(|c| c.is_whitespace()).collect();
    let unit = if doc.ed.options.insert_spaces { " ".repeat(doc.ed.options.tab_size) } else { "\t".into() };
    let file = doc.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let var = |v: &str| match v {
        "TM_FILENAME" => Some(file.clone()),
        "TM_FILENAME_BASE" => Some(file.rsplit_once('.').map(|x| x.0.to_string()).unwrap_or(file.clone())),
        "TM_LINE_NUMBER" => Some((line + 1).to_string()),
        "TM_CURRENT_LINE" => Some(doc.ed.model.line(line)),
        _ => None,
    };
    let (text, fields) = rustide_text::snippet::expand_fields(body, &var);
    // Re-indent, remembering where each original char lands in the output.
    let mut out = String::new();
    let mut map = Vec::with_capacity(text.len() + 1);
    let mut count = 0usize;
    for ch in text.chars() {
        map.push(count);
        let piece: String = match ch {
            '\t' => unit.clone(),
            '\n' => format!("\n{indent}"),
            c => c.to_string(),
        };
        count += piece.chars().count();
        out.push_str(&piece);
    }
    map.push(count);
    let at = |c: usize| map.get(c).copied().unwrap_or(count);
    (out, fields.into_iter().map(|f| f.into_iter().map(|(s, e)| (at(s), at(e))).collect()).collect())
}
/// The icon of a language server `CompletionItemKind`.
fn completion_kind(k: u64) -> super::outline::Kind {
    use super::outline::Kind;
    match k {
        2..=4 => Kind::Function,
        7 | 8 | 13 | 22 | 25 => Kind::Type,
        9 | 17 | 19 => Kind::Module,
        5 | 6 | 10 | 12 | 20 | 21 => Kind::Constant,
        _ => Kind::Heading,
    }
}

fn completion_widget(wb: &mut Workbench, ui: &mut egui::Ui, id: u64) {
    let Some(cmp) = &wb.completion else { return };
    if cmp.doc != id {
        return;
    }
    let Some(doc) = wb.docs.get(&id) else { return };
    let prefix = current_prefix(doc, cmp.anchor);
    let idx = filtered(&cmp.items, &prefix);
    if idx.is_empty() {
        return;
    }
    let pal = wb.pal.clone();
    let pos = wb.cursor_screen.unwrap_or(cmp.screen);
    let selected = cmp.selected.min(idx.len() - 1);
    let items = cmp.items.clone();
    let mut accept: Option<usize> = None;
    // What the marked one does, beside the list.
    let marked = &items[idx[selected]];
    wb.resolve_suggestion(id, marked);
    let list = egui::Area::new(egui::Id::new("suggest")).fixed_pos(pos).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        egui::Frame::NONE.fill(pal.widget_bg).stroke(Stroke::new(1.0_f32, pal.widget_border)).corner_radius(style::RADIUS_LARGE).inner_margin(4).show(
            ui,
            |ui| {
                ui.set_width(422.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let row = 22.0;
                let visible = 12usize;
                let start = selected.saturating_sub(visible - 1);
                for (k, &i) in idx.iter().enumerate().skip(start).take(visible) {
                    let it = &items[i];
                    let (r, resp) = ui.allocate_exact_size(vec2(422.0, row), Sense::click());
                    super::a11y::name(&resp, egui::WidgetType::Button, it.label.clone());
                    if k == selected {
                        ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.suggest_selected);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, style::RADIUS_SMALL, pal.list_hover);
                    }
                    let kind = completion_kind(it.kind);
                    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + 14.0, r.center().y), vec2(15.0, 15.0)), kind.icon(), kind.color());
                    ui.painter().text(pos2(r.min.x + 28.0, r.center().y), Align2::LEFT_CENTER, &it.label, FontId::monospace(13.0), pal.fg);
                    if k == selected || resp.hovered() {
                        // What it is, or its kind when the server sent no detail.
                        let d: String =
                            if it.detail.is_empty() { rustide_lsp::completion_kind_label(it.kind).into() } else { it.detail.chars().take(40).collect() };
                        ui.painter().text(pos2(r.max.x - 6.0, r.center().y), Align2::RIGHT_CENTER, d, FontId::proportional(11.5), pal.desc);
                    }
                    if resp.clicked() {
                        accept = Some(i);
                    }
                }
            },
        );
    });
    let more = [marked.detail.trim(), marked.doc.trim()];
    if more.iter().any(|t| t.chars().count() > 30 || t.contains('\n')) || !more[1].is_empty() {
        let r = list.response.rect;
        let room = ui.ctx().screen_rect().max.x - r.max.x;
        let x = if room > 330.0 { r.max.x + 4.0 } else { r.min.x - 334.0 };
        egui::Area::new(egui::Id::new("suggest-doc")).fixed_pos(pos2(x.max(4.0), r.min.y)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
            egui::Frame::NONE.fill(pal.widget_bg).stroke(Stroke::new(1.0_f32, pal.widget_border)).corner_radius(style::RADIUS_LARGE).inner_margin(8).show(
                ui,
                |ui| {
                    ui.set_width(310.0);
                    egui::ScrollArea::vertical().id_salt(&marked.label).max_height(260.0).show(ui, |ui| {
                        if !more[0].is_empty() {
                            ui.add(egui::Label::new(egui::RichText::new(more[0]).monospace().size(12.0).color(pal.fg)).wrap());
                        }
                        super::markdown::show(ui, more[1], style::UI_FONT, true);
                    });
                },
            );
        });
    }
    if let Some(i) = accept {
        let (anchor, tail) = wb.completion.as_ref().map(|c| (c.anchor, c.tail)).unwrap();
        if let Some(doc) = wb.docs.get_mut(&id) {
            accept_completion(doc, &items[i], anchor, tail);
            doc.changed_from(anchor.line);
        }
        wb.suggestion_accepted(id, &items[i], anchor.line);
        wb.completion = None;
    }
}

/// The signature of the call being typed, above the cursor, with the current parameter marked.
fn signature_widget(wb: &mut Workbench, ui: &mut egui::Ui, id: u64) {
    let Some((doc, line, s)) = &wb.signature else { return };
    let cur = wb.docs.get(doc).map(|d| d.ed.primary().head.line);
    if *doc != id || cur != Some(*line) || ui.input(|i| i.key_pressed(Key::Escape)) {
        wb.signature = None;
        return;
    }
    let Some(at) = wb.cursor_screen else { return };
    let pal = wb.pal.clone();
    let font = FontId::monospace(wb.font_size * 0.95);
    let mut job = egui::text::LayoutJob::default();
    let chars: Vec<char> = s.label.chars().collect();
    let (a, b) = s.active.unwrap_or((0, 0));
    let (a, b) = (a.min(chars.len()), b.min(chars.len()).max(a.min(chars.len())));
    let part = |r: &[char]| r.iter().collect::<String>();
    job.append(&part(&chars[..a]), 0.0, egui::TextFormat::simple(font.clone(), pal.editor_fg));
    job.append(
        &part(&chars[a..b]),
        0.0,
        egui::TextFormat { font_id: font.clone(), color: pal.accent, underline: Stroke::new(1.0_f32, pal.accent), ..Default::default() },
    );
    job.append(&part(&chars[b..]), 0.0, egui::TextFormat::simple(font, pal.editor_fg));
    job.wrap.max_width = 640.0;
    let doc_text = s.doc.lines().take(4).collect::<Vec<_>>().join("\n");
    let lh = wb.line_height;
    egui::Area::new(egui::Id::new("signature")).fixed_pos(pos2(at.x - 12.0, at.y - lh - 6.0)).pivot(Align2::LEFT_BOTTOM).order(egui::Order::Tooltip).show(
        ui.ctx(),
        |ui| {
            egui::Frame::NONE
                .fill(pal.widget_bg)
                .stroke(Stroke::new(1.0_f32, pal.card_border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(job);
                    if !doc_text.trim().is_empty() {
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(doc_text).size(12.0).color(pal.desc));
                    }
                });
        },
    );
}

fn hover_widget(wb: &mut Workbench, ui: &mut egui::Ui, id: u64) {
    // Start a hover request when the mouse rested long enough.
    let delay = wb.settings.get("editor.hover.delay").as_u64().unwrap_or(300);
    if let Some((d, p, t, sp)) = wb.hover_probe {
        if d == id && t.elapsed() >= Duration::from_millis(delay) && wb.hover.as_ref().map(|h| h.pos != p).unwrap_or(true) {
            // Diagnostics under the mouse show right away; the language server adds its hover.
            let mut diag_text: Vec<String> = wb
                .docs
                .get(&id)
                .map(|doc| {
                    let line = doc.ed.model.line(p.line);
                    let c16 = rustide_rpc::char_to_utf16(&line, p.col);
                    doc.diagnostics
                        .iter()
                        .filter(|g| {
                            (g.range.start.0, g.range.start.1) <= (p.line, c16) && (p.line, c16) <= (g.range.end.0, g.range.end.1.max(g.range.start.1 + 1))
                        })
                        .map(|g| {
                            format!(
                                "{} {}{}",
                                super::markdown::escape(&g.message),
                                g.source,
                                if g.code.is_empty() { String::new() } else { format!("({})", g.code) }
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some(doc) = wb.docs.get(&id) {
                let on = |d: &&super::document::Decoration| {
                    !d.hover.is_empty() && (d.start <= p && p <= d.end || d.whole_line && (d.start.line..=d.end.line).contains(&p.line))
                };
                diag_text.extend(doc.decorations.iter().filter(on).map(|d| d.hover.clone()));
            }
            wb.hover = Some(Hover { doc: id, text: diag_text.join("\n"), at: sp, pos: p });
            wb.request_hover(id, p);
            wb.debug_hover(id, p);
        }
    }
    let Some(h) = &wb.hover else { return };
    if h.doc != id || h.text.trim().is_empty() {
        return;
    }
    let pal = wb.pal.clone();
    let text = h.text.clone();
    let at = pos2(h.at.x, h.at.y + 8.0);
    egui::Area::new(egui::Id::new("hover")).fixed_pos(at).order(egui::Order::Tooltip).show(ui.ctx(), |ui| {
        egui::Frame::NONE.fill(pal.widget_bg).stroke(Stroke::new(1.0_f32, pal.widget_border)).inner_margin(8).corner_radius(style::RADIUS_LARGE).show(
            ui,
            |ui| {
                ui.set_max_width(560.0);
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    super::markdown::show(ui, &text, style::UI_FONT, true);
                });
            },
        );
    });
}

fn find_widget(wb: &mut Workbench, ui: &mut egui::Ui, rect: Rect, right: f32, id: u64) {
    let pal = wb.pal.clone();
    // Recompute matches when the query, options or text changed.
    if let Some(doc) = wb.docs.get(&id) {
        let key = (id, doc.version(), wb.find.opts.query.clone(), wb.find.opts.regex, wb.find.opts.match_case, wb.find.opts.whole_word);
        if key != wb.find.key {
            wb.find.matches = find_all(&doc.ed.model.text(), &wb.find.opts, 19_999);
            let cur = doc.ed.model.offset_of(doc.ed.primary().start());
            wb.find.current = wb.find.matches.iter().position(|m| m.0 >= cur).or(if wb.find.matches.is_empty() { None } else { Some(0) });
            wb.find.key = key;
        }
    }
    let w = 419.0f32.min(rect.width() - 12.0);
    let pos = pos2(right - w - 14.0, rect.min.y);
    let (mut next, mut prev, mut close) = (false, false, false);
    let (mut replace_one, mut replace_all) = (false, false);
    let tool = |ui: &mut egui::Ui, icon: Icon, tip: &'static str| {
        let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
        let resp = resp.on_hover_text(tip).named(tip);
        style::tool_button(ui.painter(), r, &resp, icon, &style::of(ui.ctx()));
        resp.clicked()
    };
    let area = egui::Area::new(egui::Id::new("find-widget")).fixed_pos(pos).order(egui::Order::Foreground);
    area.show(ui.ctx(), |ui| {
        let round = egui::CornerRadius { nw: 0, ne: 0, sw: style::RADIUS_LARGE, se: style::RADIUS_LARGE };
        let frame = egui::Frame::NONE.fill(pal.widget_bg).stroke(Stroke::new(1.0_f32, pal.widget_border)).corner_radius(round);
        frame.shadow(ui.style().visuals.popup_shadow).inner_margin(egui::Margin { left: 20, right: 4, top: 4, bottom: 4 }).show(ui, |ui| {
            ui.set_width(w - 24.0);
            ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
            let field = (w - 24.0 - 72.0 - 3.0 * 25.0 - 6.0).max(90.0);
            ui.horizontal(|ui| {
                let o = &mut wb.find.opts;
                let te = style::input(
                    ui,
                    &mut o.query,
                    crate::i18n::t("Localizar"),
                    egui::Id::new("find-input"),
                    field,
                    &mut [
                        (Icon::CaseSensitive, crate::i18n::t("Diferenciar maiúsculas"), &mut o.match_case),
                        (Icon::WholeWord, crate::i18n::t("Palavra inteira"), &mut o.whole_word),
                        (Icon::Regex, crate::i18n::t("Expressão regular"), &mut o.regex),
                    ],
                );
                if wb.find.focus_request {
                    te.request_focus();
                    wb.find.focus_request = false;
                }
                wb.find.input_focused = te.has_focus();
                if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    let back = ui.input(|i| i.modifiers.shift);
                    (prev, next) = (back, !back);
                    te.request_focus();
                }
                let none = wb.find.matches.is_empty();
                let count = if none {
                    crate::i18n::t("Nenhum resultado").to_string()
                } else {
                    crate::tf!("{} de {}", "{} of {}", wb.find.current.map(|c| c + 1).unwrap_or(0), wb.find.matches.len())
                };
                let color = if none && !wb.find.opts.query.is_empty() { pal.error } else { pal.fg };
                let (c, _) = ui.allocate_exact_size(vec2(69.0, 22.0), Sense::hover());
                let mut job = egui::text::LayoutJob::simple(count, FontId::proportional(12.0), color, 69.0);
                job.wrap.max_rows = 2;
                let g = ui.painter().layout_job(job);
                ui.painter().galley(pos2(c.min.x + 2.0, c.center().y - g.size().y / 2.0), g, color);
                prev |= tool(ui, Icon::ArrowUp, crate::i18n::t("Anterior (Shift+Enter)"));
                next |= tool(ui, Icon::ArrowDown, crate::i18n::t("Próximo (Enter)"));
                close = tool(ui, Icon::Close, crate::i18n::t("Fechar (Esc)"));
            });
            if wb.find.replace_visible {
                ui.horizontal(|ui| {
                    let find = &mut wb.find;
                    let keep = &mut [(Icon::PreserveCase, crate::i18n::t("Manter maiúsculas e minúsculas"), &mut find.preserve_case)];
                    style::input(ui, &mut find.replace, crate::i18n::t("Substituir"), egui::Id::new("find-replace"), field, keep);
                    replace_one = tool(ui, Icon::Replace, crate::i18n::t("Substituir"));
                    replace_all = tool(ui, Icon::ReplaceAll, crate::i18n::t("Substituir tudo"));
                });
            }
            // The arrow beside the fields is as tall as they are.
            let tip = crate::i18n::t("Mostrar substituir");
            let m = ui.min_rect();
            let b = Rect::from_min_max(pos2(m.min.x - 18.0, m.min.y), pos2(m.min.x - 2.0, m.max.y));
            let resp = ui.interact(b, egui::Id::new("find-toggle-replace"), Sense::click()).on_hover_text(tip).named(tip);
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(b, style::RADIUS_SMALL, pal.surface);
            }
            icons::small(ui.painter(), b.center(), if wb.find.replace_visible { Icon::ChevronDown } else { Icon::ChevronRight }, pal.icon_fg);
            if resp.clicked() {
                wb.find.replace_visible = !wb.find.replace_visible;
            }
        });
    });
    if close {
        wb.find.visible = false;
        wb.editor_focus_request = true;
    }
    if next {
        wb.find_step(id, true);
    }
    if prev {
        wb.find_step(id, false);
    }
    if replace_one || replace_all {
        wb.find_replace(id, replace_all);
    }
}

impl Workbench {
    pub fn find_step(&mut self, id: u64, forward: bool) {
        if self.find.matches.is_empty() {
            return;
        }
        let n = self.find.matches.len();
        let Some(doc) = self.docs.get_mut(&id) else { return };
        let cur_end = doc.ed.model.offset_of(doc.ed.primary().end());
        let cur_start = doc.ed.model.offset_of(doc.ed.primary().start());
        let i = if forward {
            self.find.matches.iter().position(|m| m.0 >= cur_end).unwrap_or(0)
        } else {
            self.find.matches.iter().rposition(|m| m.1 <= cur_start).unwrap_or(n - 1)
        };
        let (a, b) = self.find.matches[i];
        let pa = doc.ed.model.position_of(a);
        let pb = doc.ed.model.position_of(b);
        doc.ed.selections = vec![Selection::new(pa, pb)];
        doc.reveal = true;
        self.find.current = Some(i);
    }

    pub fn find_replace(&mut self, id: u64, all: bool) {
        let opts = self.find.opts.clone();
        let rep = self.find.replace.clone();
        let keep = self.find.preserve_case;
        let with = |text: &str, r: (usize, usize)| {
            let new = rustide_text::find::replacement_for(text, r, &opts, &rep);
            if keep {
                rustide_text::find::with_case_of(&text[r.0..r.1], &new)
            } else {
                new
            }
        };
        let Some(doc) = self.docs.get_mut(&id) else { return };
        let text = doc.ed.model.text();
        if all {
            let edits: Vec<(usize, usize, String)> = self.find.matches.iter().map(|&(a, b)| (a, b, with(&text, (a, b)))).collect();
            let n = edits.len();
            doc.ed.replace_ranges(edits);
            doc.changed_from(0);
            self.status(&crate::tf!("{n} ocorrências substituídas", "{n} occurrences replaced"));
        } else if let Some(i) = self.find.current {
            let (a, b) = self.find.matches[i];
            let sel = (doc.ed.model.offset_of(doc.ed.primary().start()), doc.ed.model.offset_of(doc.ed.primary().end()));
            if sel == (a, b) {
                let r = with(&text, (a, b));
                doc.ed.replace_ranges(vec![(a, b, r.clone())]);
                let p = doc.ed.model.position_of(a + r.len());
                doc.ed.set_cursor(p, false);
                doc.changed_from(0);
            }
            self.find.key = Default::default();
            if let Some(doc) = self.docs.get(&id) {
                self.find.matches = find_all(&doc.ed.model.text(), &self.find.opts, 19_999);
            }
            self.find_step(id, true);
        }
    }
}

#[cfg(test)]
mod snippet_tests {
    use super::*;

    #[test]
    fn a_field_is_written_in_all_its_places_at_once() {
        let mut doc = super::super::document::Document::new(1, None, "fim\n", "UTF-8", "plaintext");
        let at = Position::new(0, 0);
        insert_snippet(&mut doc, at, at, "$2 for ${1:i} in $1..$1; $2|$3 ");
        assert_eq!(doc.ed.model.text(), " for i in i..i; | fim\n");
        assert_eq!(doc.ed.selections.len(), 3);
        doc.ed.type_text("conta");
        assert_eq!(doc.ed.model.text(), " for conta in conta..conta; | fim\n");
        // The next field comes before this one in the text, and again after it.
        assert!(next_snippet_field(&mut doc));
        doc.ed.type_text("ab");
        assert_eq!(doc.ed.model.text(), "ab for conta in conta..conta; ab| fim\n");
        assert!(next_snippet_field(&mut doc));
        doc.ed.type_text("z");
        assert_eq!(doc.ed.model.text(), "ab for conta in conta..conta; ab|z fim\n");
        assert!(next_snippet_field(&mut doc));
        doc.ed.type_text("!");
        assert_eq!(doc.ed.model.text(), "ab for conta in conta..conta; ab|z !fim\n");
        assert!(!next_snippet_field(&mut doc));
        // Leaving the field ends it.
        insert_snippet(&mut doc, at, at, "${1:x} $1 $2");
        doc.ed.set_cursor(Position::new(0, 30), false);
        assert!(!next_snippet_field(&mut doc));
    }

    #[test]
    fn a_suggestion_goes_in_at_every_cursor() {
        let mut doc = super::super::document::Document::new(1, None, "co co\n", "UTF-8", "plaintext");
        doc.ed.selections = vec![Selection::caret(Position::new(0, 5)), Selection::caret(Position::new(0, 2))];
        let item = CompletionItem { label: "conta".into(), insert_text: "conta".into(), ..Default::default() };
        accept_completion(&mut doc, &item, Position::new(0, 0), 2);
        assert_eq!(doc.ed.model.text(), "conta conta\n");
        assert_eq!(doc.ed.selections.iter().map(|s| s.head.col).collect::<Vec<_>>(), [11, 5]);
    }

    #[test]
    fn accepting_a_snippet_indents_and_selects_the_first_field() {
        let mut doc = super::super::document::Document::new(1, Some("a.rs".into()), "    fn\n", "UTF-8", "rust");
        doc.ed.options.insert_spaces = true;
        doc.ed.options.tab_size = 4;
        doc.ed.set_cursor(Position::new(0, 6), false);
        let item = CompletionItem {
            label: "fn".into(),
            kind: 15,
            detail: String::new(),
            insert_text: "fn ${1:nome}() {\n\t$0\n}".into(),
            range: None,
            sort_text: String::new(),
            filter_text: "fn".into(),
            snippet: true,
            ..Default::default()
        };
        accept_completion(&mut doc, &item, Position::new(0, 4), 6);
        assert_eq!(doc.ed.model.text(), "    fn nome() {\n        \n    }\n");
        let s = doc.ed.primary();
        assert_eq!((s.anchor, s.head), (Position::new(0, 7), Position::new(0, 11)));
        // Typing over the first field keeps the next one ($0) in place, and Tab gets there.
        doc.ed.type_text("soma");
        doc.ed.type_text("_total");
        assert!(next_snippet_field(&mut doc));
        assert_eq!(doc.ed.primary().head, Position::new(1, 8));
        assert!(!next_snippet_field(&mut doc));
    }

    #[test]
    fn the_range_of_an_item_replaces_what_is_after_the_cursor_too() {
        let mut doc = super::super::document::Document::new(1, Some("a.json".into()), "{ \"no\": 1 }\n", "UTF-8", "json");
        // Asked at column 4 (`"n|o"`), accepted after typing one more letter.
        doc.ed.set_cursor(Position::new(0, 4), false);
        doc.ed.type_text("a");
        let item = CompletionItem {
            label: "\"nome\"".into(),
            kind: 10,
            detail: String::new(),
            insert_text: "\"nome\"".into(),
            range: Some(rustide_lsp::Range { start: (0, 2), end: (0, 6) }),
            sort_text: String::new(),
            filter_text: "\"nome\"".into(),
            ..Default::default()
        };
        accept_completion(&mut doc, &item, Position::new(0, 3), 4);
        assert_eq!(doc.ed.model.text(), "{ \"nome\": 1 }\n");
    }
}
