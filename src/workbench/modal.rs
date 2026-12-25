//! Settings and Keyboard Shortcuts over the editor: VS Code's modal editor.

use super::a11y::Named;
use super::{style, Action, Tab, Workbench};
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke, StrokeKind};

const HEADER: f32 = 32.0;

#[derive(Default)]
pub struct Modal {
    pub tab: Option<Tab>,
    maximized: bool,
}

/// Where it goes: 80% of the window under the title bar, up to 1400 by 900.
fn place(room: Rect, maximized: bool) -> Rect {
    if maximized {
        return room.shrink(16.0);
    }
    let size = vec2((room.width() * 0.8).clamp(room.width().min(560.0), 1400.0), (room.height() * 0.8).clamp(room.height().min(360.0), 900.0));
    let r = Rect::from_center_size(room.center(), size);
    Rect::from_min_size(pos2(r.min.x.round(), r.min.y.round()), size.floor())
}

impl Workbench {
    /// Takes the page to the modal, when it is one that opens there.
    pub(super) fn open_modal(&mut self, tab: &Tab) -> bool {
        let goes = matches!(tab, Tab::Settings | Tab::Keybindings) && self.settings.string("workbench.editor.useModal") != "off";
        // One already open as a tab stays there.
        if !goes || self.groups.iter().any(|g| g.tabs.contains(tab)) {
            self.modal.tab = None;
            return false;
        }
        self.modal.tab = Some(tab.clone());
        self.modal.maximized = false;
        true
    }

    /// Something is over the editor and takes the keyboard.
    pub fn covered(&self) -> bool {
        self.quick.is_some() || self.dialog.is_some() || self.modal.tab.is_some() || self.sync.open || self.providers.account.open
    }

    pub(super) fn close_modal(&mut self) -> bool {
        let was = self.modal.tab.take().is_some();
        self.editor_focus_request |= was;
        was
    }
}

pub fn show(wb: &mut Workbench, ctx: &egui::Context) {
    let Some(tab) = wb.modal.tab.clone() else { return };
    let pal = wb.pal.clone();
    let screen = ctx.screen_rect();
    // The title bar keeps working, so the window can be moved and closed.
    let top = if wb.zen { 0.0 } else { style::TITLEBAR_HEIGHT };
    let room = Rect::from_min_max(pos2(screen.min.x, screen.min.y + top), screen.max);
    let r = place(room, wb.modal.maximized);
    let alone = wb.quick.is_none() && wb.dialog.is_none() && !ctx.memory(|m| m.any_popup_open());
    let mut close = alone && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    egui::Area::new(egui::Id::new("modal-editor")).order(egui::Order::Middle).fixed_pos(room.min).constrain(false).show(ctx, |ui| {
        let (_, back) = ui.allocate_exact_size(room.size(), Sense::click_and_drag());
        ui.ctx().layer_painter(ui.layer_id()).rect_filled(screen, 0.0, Color32::from_black_alpha(128));
        let p = ui.painter().clone();
        p.add(egui::Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(96) }.as_shape(r, style::RADIUS_LARGE));
        p.rect_filled(r, style::RADIUS_LARGE, pal.editor_bg);
        // What is inside the box is not "outside" for the click that closes it.
        ui.interact(r, egui::Id::new("modal-body"), Sense::click_and_drag());
        let head = Rect::from_min_size(r.min, vec2(r.width(), HEADER));
        let round = egui::CornerRadius { nw: style::RADIUS_LARGE, ne: style::RADIUS_LARGE, sw: 0, se: 0 };
        p.rect_filled(head, round, pal.title_bg);
        p.hline(head.x_range(), head.max.y - 0.5, Stroke::new(1.0_f32, pal.card_border));
        let (icon, title, json) = match tab {
            Tab::Keybindings => ("keyboard", crate::i18n::t("Atalhos de teclado"), "workbench.action.openGlobalKeybindingsFile"),
            _ => ("settings", crate::i18n::t("Configurações"), "workbench.action.openSettingsJson"),
        };
        let icon_at = |x: f32| Rect::from_center_size(pos2(x, head.center().y), vec2(16.0, 16.0));
        super::icons::paint_named(&p, icon_at(head.min.x + 18.0), icon, pal.title_fg);
        p.text(pos2(head.min.x + 32.0, head.center().y), egui::Align2::LEFT_CENTER, title, style::semibold(style::LABEL_FONT), pal.title_fg);
        let mut x = head.max.x - 19.0;
        let mut button = |ui: &mut egui::Ui, icon: &str, tip: &str| {
            let b = Rect::from_center_size(pos2(x, head.center().y), vec2(22.0, 22.0));
            x -= 26.0;
            let resp = ui.interact(b, egui::Id::new(("modal-action", icon)), Sense::click()).on_hover_text(tip).named(tip);
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(b, style::RADIUS_SMALL, pal.surface);
            }
            super::icons::paint_named(ui.painter(), Rect::from_center_size(b.center(), vec2(16.0, 16.0)), icon, pal.title_fg);
            resp.clicked()
        };
        close |= button(ui, "close", crate::i18n::t("Fechar (Esc)"));
        let (full, tip) = if wb.modal.maximized { ("screen-normal", crate::i18n::t("Restaurar")) } else { ("screen-full", crate::i18n::t("Maximizar")) };
        if button(ui, full, tip) {
            wb.modal.maximized = !wb.modal.maximized;
        }
        if button(ui, "link-external", crate::i18n::t("Abrir como aba")) {
            wb.modal.tab = None;
            wb.insert_tab(tab.clone(), false);
        }
        if button(ui, "go-to-file", crate::i18n::t("Abrir como JSON")) {
            wb.actions.push(Action::Run(json.into(), None));
        }
        let body = Rect::from_min_max(pos2(r.min.x + 1.0, head.max.y), r.max - vec2(1.0, 6.0));
        let mut c = ui.new_child(egui::UiBuilder::new().id_salt("modal-page").max_rect(body));
        c.set_clip_rect(body);
        match tab {
            Tab::Keybindings => super::settings_view::keybindings_editor(wb, &mut c, body),
            _ => super::settings_view::settings_editor(wb, &mut c, body),
        }
        p.rect_stroke(r, style::RADIUS_LARGE, Stroke::new(1.0_f32, pal.widget_border), StrokeKind::Inside);
        close |= alone && back.clicked();
    });
    if close {
        wb.close_modal();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_fits_the_window() {
        let room = |w, h| Rect::from_min_size(pos2(0.0, 35.0), vec2(w, h));
        assert_eq!(place(room(1400.0, 800.0), false).size(), vec2(1120.0, 640.0));
        assert_eq!(place(room(4000.0, 2000.0), false).size(), vec2(1400.0, 900.0));
        for r in [room(420.0, 300.0), room(700.0, 500.0)] {
            assert!(r.contains_rect(place(r, false)) && r.contains_rect(place(r, true)));
        }
    }
}
