//! Title bar with menus and command center, activity bar, status bar, dialogs and
//! notification toasts (VS Code `parts/titlebar`, `activitybar`, `statusbar`, `notifications`).

use super::a11y::Named;
use super::icons::{self, Icon};
use super::style;
use super::{Action, Dialog, Severity, View, Workbench};
use eframe::egui::{self, pos2, vec2, FontId, Rect, RichText, Sense, Stroke};
use std::time::Duration;

fn run(wb: &mut Workbench, ui: &mut egui::Ui, label: &str, cmd: &str) {
    let key = wb.keybindings.label_for(cmd).unwrap_or_default();
    let resp = style::menu_item(ui, label, &key);
    if resp.clicked() {
        wb.actions.push(Action::Run(cmd.into(), None));
        ui.close_menu();
    }
}

pub fn title_bar(wb: &mut Workbench, ctx: &egui::Context) {
    let pal = wb.pal.clone();
    egui::TopBottomPanel::top("titlebar").exact_height(style::TITLEBAR_HEIGHT).frame(egui::Frame::NONE.fill(pal.title_bg)).show_separator_line(false).show(
        ctx,
        |ui| {
            let r = ui.max_rect();
            let mut menus_end = r.min.x;
            // The empty parts move the window; a double click maximizes it.
            if wb.custom_frame {
                let drag = ui.interact(r, egui::Id::new("title-drag"), Sense::click_and_drag());
                if drag.double_clicked() {
                    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                } else if drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
            ui.horizontal_centered(|ui| {
                paint_mark(ui.painter(), Rect::from_center_size(pos2(r.min.x + 19.0, r.center().y), vec2(16.0, 16.0)));
                ui.add_space(35.0);
                {
                    let s = ui.style_mut();
                    s.visuals.widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                    s.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                    s.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
                    s.visuals.widgets.open.bg_stroke = Stroke::NONE;
                    s.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.title_fg);
                    s.visuals.widgets.hovered.weak_bg_fill = pal.menubar_sel;
                    s.visuals.widgets.open.weak_bg_fill = pal.menubar_sel;
                    s.visuals.override_text_color = Some(pal.title_fg);
                    s.spacing.button_padding = vec2(8.0, 3.0);
                    s.spacing.interact_size.y = 22.0;
                    s.spacing.item_spacing = vec2(0.0, 0.0);
                }
                ui.menu_button(crate::i18n::t("Arquivo"), |ui| {
                    run(wb, ui, crate::i18n::t("Novo arquivo de texto"), "workbench.action.files.newUntitledFile");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Abrir arquivo..."), "workbench.action.files.openFile");
                    run(wb, ui, crate::i18n::t("Abrir pasta..."), "workbench.action.files.openFolder");
                    if cfg!(windows) {
                        run(wb, ui, crate::i18n::t("Abrir pasta no WSL..."), "remote-wsl.openFolder");
                    }
                    run(wb, ui, crate::i18n::t("Abrir pasta de outro computador (SSH)..."), "remote-ssh.openFolder");
                    run(wb, ui, crate::i18n::t("Abrir pasta em um contêiner..."), "remote-containers.openFolder");
                    run(wb, ui, crate::i18n::t("Abrir recente..."), "workbench.action.openRecent");
                    run(wb, ui, crate::i18n::t("Fechar pasta"), "workbench.action.closeFolder");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Salvar"), "workbench.action.files.save");
                    run(wb, ui, crate::i18n::t("Salvar como..."), "workbench.action.files.saveAs");
                    run(wb, ui, crate::i18n::t("Salvar todos"), "workbench.action.files.saveAll");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Configurações"), "workbench.action.openSettings");
                    run(wb, ui, crate::i18n::t("Atalhos de teclado"), "workbench.action.openGlobalKeybindings");
                    run(wb, ui, crate::i18n::t("Tema de cor"), "workbench.action.selectTheme");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Voltar à versão salva"), "workbench.action.files.revert");
                    run(wb, ui, crate::i18n::t("Fechar editor"), "workbench.action.closeActiveEditor");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Sair"), "workbench.action.quit");
                });
                ui.menu_button(crate::i18n::t("Editar"), |ui| {
                    run(wb, ui, crate::i18n::t("Desfazer"), "undo");
                    run(wb, ui, crate::i18n::t("Refazer o contêiner"), "redo");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Localizar"), "actions.find");
                    run(wb, ui, crate::i18n::t("Substituir"), "editor.action.startFindReplaceAction");
                    run(wb, ui, crate::i18n::t("Localizar nos arquivos"), "workbench.view.search");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Comentar linha"), "editor.action.commentLine");
                    run(wb, ui, crate::i18n::t("Comentar bloco"), "editor.action.blockComment");
                    run(wb, ui, crate::i18n::t("Juntar linhas"), "editor.action.joinLines");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Formatar documento"), "editor.action.formatDocument");
                    run(wb, ui, crate::i18n::t("Organizar importações"), "editor.action.organizeImports");
                });
                ui.menu_button(crate::i18n::t("Seleção"), |ui| {
                    run(wb, ui, crate::i18n::t("Selecionar tudo"), "editor.action.selectAll");
                    run(wb, ui, crate::i18n::t("Expandir a seleção"), "editor.action.smartSelect.expand");
                    run(wb, ui, crate::i18n::t("Encolher a seleção"), "editor.action.smartSelect.shrink");
                    run(wb, ui, crate::i18n::t("Expandir seleção da linha"), "expandLineSelection");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Copiar linha para cima"), "editor.action.copyLinesUpAction");
                    run(wb, ui, crate::i18n::t("Copiar linha para baixo"), "editor.action.copyLinesDownAction");
                    run(wb, ui, crate::i18n::t("Mover linha para cima"), "editor.action.moveLinesUpAction");
                    run(wb, ui, crate::i18n::t("Mover linha para baixo"), "editor.action.moveLinesDownAction");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Adicionar cursor acima"), "editor.action.insertCursorAbove");
                    run(wb, ui, crate::i18n::t("Adicionar cursor abaixo"), "editor.action.insertCursorBelow");
                    run(wb, ui, crate::i18n::t("Adicionar cursores no fim das linhas"), "editor.action.insertCursorAtEndOfEachLineSelected");
                    run(wb, ui, crate::i18n::t("Adicionar próxima ocorrência"), "editor.action.addSelectionToNextFindMatch");
                    run(wb, ui, crate::i18n::t("Selecionar todas as ocorrências"), "editor.action.selectHighlights");
                });
                ui.menu_button(crate::i18n::t("Exibir"), |ui| {
                    run(wb, ui, crate::i18n::t("Paleta de comandos..."), "workbench.action.showCommands");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Explorador"), "workbench.view.explorer");
                    run(wb, ui, crate::i18n::t("Buscar"), "workbench.view.search");
                    run(wb, ui, crate::i18n::t("Controle de versão"), "workbench.view.scm");
                    run(wb, ui, crate::i18n::t("Rodar"), "workbench.view.debug");
                    run(wb, ui, crate::i18n::t("Testes"), "workbench.view.testing.focus");
                    run(wb, ui, crate::i18n::t("Extensões"), "workbench.view.extensions");
                    run(wb, ui, "Chat", "workbench.action.chat.toggle");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Problemas"), "workbench.actions.view.problems");
                    run(wb, ui, crate::i18n::t("Saída"), "workbench.action.output.toggleOutput");
                    run(wb, ui, "Terminal", "workbench.action.terminal.toggleTerminal");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Mostrar ou esconder barra lateral"), "workbench.action.toggleSidebarVisibility");
                    run(wb, ui, crate::i18n::t("Mostrar ou esconder painel"), "workbench.action.togglePanel");
                    run(wb, ui, crate::i18n::t("Dividir editor"), "workbench.action.splitEditor");
                    run(wb, ui, crate::i18n::t("Dividir editor para baixo"), "workbench.action.splitEditorDown");
                    run(wb, ui, crate::i18n::t("Modo zen"), "workbench.action.toggleZenMode");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Quebra de linha"), "editor.action.toggleWordWrap");
                    run(wb, ui, crate::i18n::t("Dobrar tudo"), "editor.foldAll");
                    run(wb, ui, crate::i18n::t("Desdobrar tudo"), "editor.unfoldAll");
                    run(wb, ui, crate::i18n::t("Mostrar ou esconder minimapa"), "editor.action.toggleMinimap");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Aumentar zoom"), "workbench.action.zoomIn");
                    run(wb, ui, crate::i18n::t("Diminuir zoom"), "workbench.action.zoomOut");
                    run(wb, ui, crate::i18n::t("Zoom normal"), "workbench.action.zoomReset");
                });
                ui.menu_button(crate::i18n::t("Ir"), |ui| {
                    run(wb, ui, crate::i18n::t("Voltar"), "workbench.action.navigateBack");
                    run(wb, ui, crate::i18n::t("Avançar"), "workbench.action.navigateForward");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Ir para o arquivo..."), "workbench.action.quickOpen");
                    run(wb, ui, crate::i18n::t("Ir para o símbolo..."), "workbench.action.gotoSymbol");
                    run(wb, ui, crate::i18n::t("Ir para a definição"), "editor.action.revealDefinition");
                    run(wb, ui, crate::i18n::t("Ir para as referências"), "editor.action.goToReferences");
                    run(wb, ui, crate::i18n::t("Ir para a linha..."), "workbench.action.gotoLine");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Próximo problema"), "editor.action.marker.next");
                    run(wb, ui, crate::i18n::t("Problema anterior"), "editor.action.marker.prev");
                });
                ui.menu_button(crate::i18n::t("Rodar"), |ui| {
                    run(wb, ui, crate::i18n::t("Iniciar depuração"), "workbench.action.debug.start");
                    run(wb, ui, crate::i18n::t("Rodar sem depurar"), "workbench.action.debug.run");
                    run(wb, ui, crate::i18n::t("Parar depuração"), "workbench.action.debug.stop");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Pular"), "workbench.action.debug.stepOver");
                    run(wb, ui, crate::i18n::t("Entrar"), "workbench.action.debug.stepInto");
                    run(wb, ui, crate::i18n::t("Sair"), "workbench.action.debug.stepOut");
                    run(wb, ui, crate::i18n::t("Continuar"), "workbench.action.debug.continue");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Ligar ou desligar breakpoint"), "editor.debug.action.toggleBreakpoint");
                    run(wb, ui, crate::i18n::t("Adicionar configuração..."), "debug.addConfiguration");
                });
                ui.menu_button("Terminal", |ui| {
                    run(wb, ui, crate::i18n::t("Novo terminal"), "workbench.action.terminal.new");
                    run(wb, ui, crate::i18n::t("Dividir terminal"), "workbench.action.terminal.split");
                    run(wb, ui, crate::i18n::t("Rodar tarefa..."), "workbench.action.tasks.runTask");
                    run(wb, ui, crate::i18n::t("Rodar tarefa de build..."), "workbench.action.tasks.build");
                    run(wb, ui, crate::i18n::t("Fechar terminal"), "workbench.action.terminal.kill");
                });
                ui.menu_button(crate::i18n::t("Ajuda"), |ui| {
                    run(wb, ui, crate::i18n::t("Boas-vindas"), "workbench.action.openWelcome");
                    run(wb, ui, crate::i18n::t("Mostrar todos os comandos"), "workbench.action.showCommands");
                    run(wb, ui, crate::i18n::t("Lista de atalhos"), "workbench.action.openGlobalKeybindings");
                    run(wb, ui, crate::i18n::t("Mostrar saída do app"), "workbench.action.output.toggleOutput");
                });
                menus_end = ui.min_rect().max.x;
            });
            // Command center: centred when there is room, otherwise right after the menus.
            let buttons_w = if wb.custom_frame { window_buttons(ui, r, &pal) } else { 0.0 };
            let right_reserved = 144.0 + buttons_w;
            let mut cw = 600.0f32.min(r.width() * 0.38);
            let mut cx = r.center().x - cw / 2.0;
            // Room on the left of it for the Back and Forward arrows.
            if cx < menus_end + 60.0 {
                cx = menus_end + 60.0;
                cw = cw.min(r.max.x - right_reserved - cx);
            }
            let dim = |c: egui::Color32| c.gamma_multiply(0.4);
            if cw >= 120.0 {
                let cc = Rect::from_min_size(pos2(cx.round(), (r.center().y - 11.0).round()), vec2(cw.round(), 22.0));
                for (k, (icon, cmd, tip, can)) in [
                    (Icon::ArrowLeft, "workbench.action.navigateBack", crate::i18n::t("Voltar (Alt+←)"), !wb.nav_back.is_empty()),
                    (Icon::ArrowRight, "workbench.action.navigateForward", crate::i18n::t("Avançar (Alt+→)"), !wb.nav_fwd.is_empty()),
                ]
                .into_iter()
                .enumerate()
                {
                    let b = Rect::from_center_size(pos2(cc.min.x - 43.0 + k as f32 * 26.0, cc.center().y), vec2(22.0, 22.0));
                    let resp = ui.interact(b, egui::Id::new(("nav", k)), if can { Sense::click() } else { Sense::hover() }).on_hover_text(tip).named(tip);
                    if can && resp.hovered() {
                        ui.painter().rect_filled(b, style::RADIUS_SMALL, pal.surface);
                    }
                    icons::small(ui.painter(), b.center(), icon, if can { pal.title_fg } else { dim(pal.title_fg) });
                    if can && resp.clicked() {
                        wb.actions.push(Action::Run(cmd.into(), None));
                    }
                }
                let resp = ui
                    .interact(cc, egui::Id::new("command-center"), Sense::click())
                    .on_hover_text(crate::i18n::t("Buscar arquivos e comandos"))
                    .named(crate::i18n::t("Buscar arquivos e comandos"));
                let (fill, line) = if resp.hovered() { (pal.cc_hover, pal.cc_hover_border) } else { (pal.cc_bg, pal.cc_border) };
                ui.painter().rect(cc, style::RADIUS_MEDIUM, fill, Stroke::new(1.0_f32, line), egui::StrokeKind::Inside);
                // The name of the folder, centred with a magnifier before it.
                let name = wb.folder.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned());
                let text = name.unwrap_or_else(|| crate::i18n::t("Buscar").to_string());
                let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(style::LABEL_FONT), pal.cc_fg);
                job.wrap = egui::text::TextWrapping::truncate_at_width(cw - 40.0);
                let g = ui.painter().layout_job(job);
                let x = cc.center().x - (g.size().x + 20.0) / 2.0;
                let mark = Rect::from_center_size(pos2(x + 7.0, cc.center().y), vec2(14.0, 14.0));
                icons::paint(ui.painter(), mark, Icon::Search, pal.cc_fg.gamma_multiply(0.8));
                ui.painter().galley(pos2(x + 20.0, cc.center().y - g.size().y / 2.0), g, pal.cc_fg);
                if resp.clicked() {
                    wb.actions.push(Action::Run("workbench.action.quickOpen".into(), None));
                }
            }
            // The AI, in colors so it is seen; calmer while its chat is open.
            let b = Rect::from_center_size(pos2(r.max.x - buttons_w - 32.0, r.center().y.round()), vec2(48.0, 22.0));
            let tip = crate::i18n::t("Mostrar ou esconder o chat (Ctrl+Alt+I)");
            let resp = ui.interact(b, egui::Id::new("ai-button"), Sense::click()).on_hover_text(tip).named(tip);
            let hot = resp.hovered() || resp.has_focus();
            let fg = if wb.chat.visible {
                ui.painter().rect_filled(b, 11.0, if hot { pal.cc_hover } else { pal.surface });
                icons::paint_ai(ui.painter(), Rect::from_center_size(pos2(b.min.x + 16.0, b.center().y), vec2(16.0, 16.0)));
                pal.fg
            } else {
                icons::paint_ai_button(ui.painter(), b.center());
                if hot {
                    ui.painter().rect_filled(b, 11.0, egui::Color32::from_white_alpha(28));
                }
                egui::Color32::WHITE
            };
            ui.painter().text(pos2(b.min.x + 27.0, b.center().y - 1.0), egui::Align2::LEFT_CENTER, crate::i18n::t("IA"), style::semibold(12.0), fg);
            if resp.clicked() {
                wb.actions.push(Action::Run("workbench.action.chat.toggle".into(), None));
            }
            // Layout toggles beside it: the filled icon means the part is showing.
            for (i, (icon, cmd, tip)) in [
                (
                    if wb.panel_visible { "layout-panel" } else { "layout-panel-off" },
                    "workbench.action.togglePanel",
                    crate::i18n::t("Mostrar ou esconder painel (Ctrl+J)"),
                ),
                ("layout", "workbench.action.customizeLayout", crate::i18n::t("Personalizar layout")),
                (
                    match (wb.side_bar_right(), wb.sidebar_visible) {
                        (false, true) => "layout-sidebar-left",
                        (false, false) => "layout-sidebar-left-off",
                        (true, true) => "layout-sidebar-right",
                        (true, false) => "layout-sidebar-right-off",
                    },
                    "workbench.action.toggleSidebarVisibility",
                    crate::i18n::t("Mostrar ou esconder barra lateral (Ctrl+B)"),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let b = Rect::from_center_size(pos2(r.max.x - buttons_w - 73.0 - i as f32 * 26.0, r.center().y.round()), vec2(22.0, 22.0));
                let resp = ui.interact(b, egui::Id::new(("layout", i)), Sense::click()).on_hover_text(tip).named(tip);
                if resp.hovered() {
                    ui.painter().rect_filled(b, style::RADIUS_SMALL, pal.surface);
                }
                icons::paint_named(ui.painter(), Rect::from_center_size(b.center(), vec2(16.0, 16.0)), icon, pal.title_fg);
                if resp.clicked() {
                    wb.actions.push(Action::Run(cmd.into(), None));
                }
            }
        },
    );
}

/// Minimize, maximize and close, for a window without the system's frame. Returns their width.
fn window_buttons(ui: &mut egui::Ui, r: Rect, pal: &style::Palette) -> f32 {
    const W: f32 = 46.0;
    let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let zoom = if max { crate::i18n::t("Restaurar janela") } else { crate::i18n::t("Maximizar janela") };
    for (k, tip) in [crate::i18n::t("Fechar janela"), zoom, crate::i18n::t("Minimizar janela")].into_iter().enumerate() {
        let b = Rect::from_min_size(pos2(r.max.x - W * (k + 1) as f32, r.min.y), vec2(W, r.height()));
        let resp = ui.interact(b, egui::Id::new(("window-button", k)), Sense::click()).named(tip);
        let hot = resp.hovered();
        if hot {
            ui.painter().rect_filled(b, 0.0, if k == 0 { egui::Color32::from_rgb(0xc4, 0x2b, 0x1c) } else { pal.surface });
        }
        let st = Stroke::new(1.0_f32, if hot && k == 0 { egui::Color32::WHITE } else { pal.title_fg });
        // On half pixels, so the hairlines stay sharp.
        let c = pos2(b.center().x.round() + 0.5, b.center().y.round() + 0.5);
        let at = |x: f32, y: f32| pos2(c.x + x, c.y + y);
        let p = ui.painter();
        match (k, max) {
            (0, _) => {
                p.line_segment([at(-5.0, -5.0), at(5.0, 5.0)], st);
                p.line_segment([at(5.0, -5.0), at(-5.0, 5.0)], st);
            }
            (1, false) => {
                p.rect_stroke(Rect::from_min_max(at(-5.0, -5.0), at(5.0, 5.0)), 1.5, st, egui::StrokeKind::Middle);
            }
            (1, true) => {
                p.rect_stroke(Rect::from_min_max(at(-5.0, -3.0), at(3.0, 5.0)), 1.5, st, egui::StrokeKind::Middle);
                p.line(vec![at(-3.0, -5.0), at(5.0, -5.0), at(5.0, 3.0)], st);
            }
            _ => {
                p.line_segment([at(-5.0, 0.0), at(5.0, 0.0)], st);
            }
        }
        if resp.clicked() {
            ui.ctx().send_viewport_cmd(match k {
                0 => egui::ViewportCommand::Close,
                1 => egui::ViewportCommand::Maximized(!max),
                _ => egui::ViewportCommand::Minimized(true),
            });
        }
    }
    W * 3.0
}

/// Resizing from the edges and the outline of a window without the system's frame.
pub fn window_edges(wb: &Workbench, ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    let (fixed, pointer, pressed, down) = ctx.input(|i| {
        let v = i.viewport();
        (v.maximized.unwrap_or(false) || v.fullscreen.unwrap_or(false), i.pointer.hover_pos(), i.pointer.primary_pressed(), i.pointer.primary_down())
    });
    if fixed {
        return;
    }
    let r = ctx.screen_rect();
    ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("window-outline"))).rect_stroke(
        r,
        0.0,
        Stroke::new(1.0_f32, wb.pal.card_border),
        egui::StrokeKind::Inside,
    );
    let Some(p) = pointer else { return };
    if down && !pressed {
        return;
    }
    const E: f32 = 5.0;
    // Corners are easier to grab than edges.
    let near = |d: f32, corner: bool| d < if corner { E * 2.5 } else { E };
    let edge = p.x < r.min.x + E || p.x > r.max.x - E || p.y < r.min.y + E || p.y > r.max.y - E;
    if !edge {
        return;
    }
    let (w, e) = (near(p.x - r.min.x, true), near(r.max.x - p.x, true));
    let (n, s) = (near(p.y - r.min.y, true), near(r.max.y - p.y, true));
    let (dir, cursor) = match (n, s, w, e) {
        (true, _, true, _) => (D::NorthWest, egui::CursorIcon::ResizeNwSe),
        (true, _, _, true) => (D::NorthEast, egui::CursorIcon::ResizeNeSw),
        (_, true, true, _) => (D::SouthWest, egui::CursorIcon::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, egui::CursorIcon::ResizeNwSe),
        (true, ..) => (D::North, egui::CursorIcon::ResizeVertical),
        (_, true, ..) => (D::South, egui::CursorIcon::ResizeVertical),
        (_, _, true, _) => (D::West, egui::CursorIcon::ResizeHorizontal),
        _ => (D::East, egui::CursorIcon::ResizeHorizontal),
    };
    ctx.set_cursor_icon(cursor);
    if pressed {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
    }
}

pub fn activity_bar(wb: &mut Workbench, ctx: &egui::Context) {
    if !wb.settings.bool("workbench.activityBar.visible", true) {
        return;
    }
    let pal = wb.pal.clone();
    let right = wb.side_bar_right();
    let side = if right { egui::SidePanel::right("activitybar-right") } else { egui::SidePanel::left("activitybar") };
    let gap = style::GAP;
    let inner = if wb.sidebar_visible { 0.0 } else { gap };
    let margin = egui::Margin {
        left: if right { inner } else { gap } as i8,
        right: if right { gap } else { inner } as i8,
        top: if wb.custom_frame { 0 } else { gap as i8 },
        bottom: gap as i8,
    };
    let frame = egui::Frame::NONE.fill(pal.base).inner_margin(margin);
    side.exact_width(style::ACTIVITYBAR_WIDTH + gap + inner).resizable(false).frame(frame).show_separator_line(false).show(ctx, |ui| {
        let r = ui.max_rect();
        wb.side_card = Some(r);
        style::card_bg(ui.painter(), r, pal.activity_bg);
        let pitch = style::ACTIVITY_ACTION_HEIGHT + style::ACTIVITY_ACTION_GAP;
        let slot = |i: f32, from_bottom: bool| {
            let y = if from_bottom { r.max.y - 4.0 - style::ACTIVITY_ACTION_HEIGHT - i * pitch } else { r.min.y + 4.0 + i * pitch };
            Rect::from_min_size(pos2(r.min.x, y), vec2(r.width(), style::ACTIVITY_ACTION_HEIGHT))
        };
        // One item: its square, icon and state.
        let paint = |ui: &egui::Ui, a: Rect, icon: Icon, active: bool, hovered: bool| {
            let square = Rect::from_center_size(a.center(), vec2(32.0, 32.0));
            if active || hovered {
                ui.painter().rect_filled(square, style::RADIUS_SMALL, if active { pal.activity_item_active } else { pal.activity_item_hover });
            }
            let col = if active || hovered { pal.activity_item_fg } else { pal.activity_inactive };
            icons::paint(ui.painter(), Rect::from_center_size(a.center(), egui::Vec2::splat(style::ACTIVITY_ICON)), icon, col);
        };
        let updates = wb.market.updates.len();
        let failed = wb.testing.board.count().failed;
        let items = [
            (View::Explorer, Icon::Files, crate::i18n::t("Explorador (Ctrl+Shift+E)"), 0),
            (View::Search, Icon::Search, crate::i18n::t("Buscar (Ctrl+Shift+F)"), 0),
            (View::Scm, Icon::Scm, crate::i18n::t("Controle de versão (Ctrl+Shift+G)"), wb.scm.change_count()),
            (View::Debug, Icon::Debug, crate::i18n::t("Rodar e depurar (Ctrl+Shift+D)"), 0),
            (View::Extensions, Icon::Extensions, crate::i18n::t("Extensões (Ctrl+Shift+X)"), updates),
            (View::Testing, Icon::Beaker, crate::i18n::t("Testes"), failed),
        ];
        for (i, (view, icon, tip, badge)) in items.into_iter().enumerate() {
            let a = slot(i as f32, false);
            let resp = ui.interact(a, egui::Id::new(("activity", i)), Sense::click()).on_hover_text(tip).named(tip);
            paint(ui, a, icon, wb.sidebar_visible && wb.view == view, resp.hovered() || resp.has_focus());
            if badge > 0 {
                let text = if badge > 99 { "99+".to_string() } else { badge.to_string() };
                let g = ui.painter().layout_no_wrap(text, style::semibold(10.0), pal.badge_fg);
                let w = (g.size().x + 8.0).max(16.0);
                let b = Rect::from_min_size(pos2(a.max.x - 3.0 - w, a.min.y + 18.0), vec2(w, 16.0));
                ui.painter().rect_filled(b, 8.0, pal.badge_bg);
                ui.painter().galley(b.center() - g.size() / 2.0, g, pal.badge_fg);
            }
            if resp.clicked() {
                if wb.view == view && wb.sidebar_visible {
                    wb.sidebar_visible = false;
                } else {
                    wb.view = view;
                    wb.sidebar_visible = true;
                }
            }
        }
        // The gear opens its menu on a click, as in VS Code.
        let tip = crate::i18n::t("Gerenciar");
        let a = slot(0.0, true);
        let resp = ui.interact(a, egui::Id::new("activity-bottom"), Sense::click()).on_hover_text(tip).named(tip);
        paint(ui, a, Icon::Gear, false, resp.hovered() || resp.has_focus());
        let menu = egui::Id::new("manage-menu");
        if resp.clicked() || resp.secondary_clicked() {
            ui.memory_mut(|m| m.toggle_popup(menu));
        }
        let open = ui.memory(|m| m.is_popup_open(menu));
        if open {
            let pivot = if right { egui::Align2::RIGHT_BOTTOM } else { egui::Align2::LEFT_BOTTOM };
            let at = pos2(if right { a.min.x - 2.0 } else { a.max.x + 2.0 }, a.max.y);
            let area = egui::Area::new(menu).order(egui::Order::Foreground).pivot(pivot).fixed_pos(at).show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(300.0);
                    run(wb, ui, crate::i18n::t("Paleta de comandos..."), "workbench.action.showCommands");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Perfis..."), "workbench.profiles.actions.switchProfile");
                    run(wb, ui, crate::i18n::t("Configurações"), "workbench.action.openSettings");
                    run(wb, ui, crate::i18n::t("Extensões"), "workbench.view.extensions");
                    run(wb, ui, crate::i18n::t("Atalhos de teclado"), "workbench.action.openGlobalKeybindings");
                    ui.separator();
                    run(wb, ui, crate::i18n::t("Temas"), "workbench.action.selectTheme");
                    ui.separator();
                    let sync = if wb.sync_on() { "Sincronização ligada" } else { "Sincronizar entre computadores..." };
                    run(wb, ui, crate::i18n::t(sync), "workbench.userDataSync.actions.configure");
                });
            });
            let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            if esc || (!resp.clicked() && !resp.secondary_clicked() && (area.response.clicked_elsewhere() || ctx.input(|i| i.pointer.any_click()))) {
                ui.memory_mut(|m| m.close_popup());
            }
        }
    });
}

/// Draws the outline of the activity bar and the side bar, which share one card.
pub fn side_card(wb: &mut Workbench, ctx: &egui::Context) {
    if let Some(r) = wb.side_card.take() {
        style::card_finish(&ctx.layer_painter(egui::LayerId::background()), r, wb.pal.base, wb.pal.card_border);
    }
}

enum Part {
    Icon(String),
    Text(std::sync::Arc<egui::Galley>),
}

/// Splits a status item into text and icons, written as VS Code does: `$(warning) 3`.
fn status_parts(ui: &egui::Ui, text: &str, font: &FontId, fg: egui::Color32) -> Vec<(Part, f32)> {
    let mut out: Vec<(Part, f32)> = Vec::new();
    let mut put = |s: &str| {
        if !s.is_empty() {
            let g = ui.painter().layout_no_wrap(s.to_string(), font.clone(), fg);
            let w = g.size().x;
            out.push((Part::Text(g), w));
        }
        out.len()
    };
    let mut icons: Vec<(usize, String)> = Vec::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("$(") {
        let Some((name, tail)) = after.split_once(')') else { break };
        let at = put(before);
        icons.push((at, name.trim_end_matches("~spin").to_string()));
        rest = tail;
    }
    put(rest);
    for (k, (at, name)) in icons.into_iter().enumerate() {
        out.insert(at + k, (Part::Icon(name), 16.0));
    }
    out
}

/// The text of a status item without its icons.
fn plain_status(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("$(") {
        out.push_str(before);
        rest = after.split_once(')').map(|(_, t)| t).unwrap_or("");
    }
    out.push_str(rest);
    out.trim().to_string()
}

pub fn status_bar(wb: &mut Workbench, ctx: &egui::Context) {
    if !wb.settings.bool("workbench.statusBar.visible", true) {
        return;
    }
    let pal = wb.pal.clone();
    let bg = if wb.debug.active() { pal.status_debug_bg } else { pal.status_bg };
    let fg = if wb.debug.active() { pal.status_debug_fg } else { pal.status_fg };
    egui::TopBottomPanel::bottom("statusbar").exact_height(style::STATUSBAR_HEIGHT).frame(egui::Frame::NONE.fill(bg)).show_separator_line(false).show(
        ctx,
        |ui| {
            let r = ui.max_rect();
            let font = FontId::proportional(style::STATUSBAR_FONT);
            let pending: std::cell::RefCell<Vec<Action>> = Default::default();
            let item = |ui: &mut egui::Ui, x: &mut f32, right: bool, text: String, tip: &str, cmd: Option<&str>| {
                let parts = status_parts(ui, &text, &font, fg);
                let w = parts.iter().map(|(_, w)| w).sum::<f32>() + 16.0;
                let top = r.min.y + 2.0;
                let rr = if right { Rect::from_min_size(pos2(*x - w, top), vec2(w, 22.0)) } else { Rect::from_min_size(pos2(*x, top), vec2(w, 22.0)) };
                let resp = ui.interact(rr, egui::Id::new(("status", text.clone(), right)), Sense::click());
                // An item that is only an icon goes by its tip.
                super::a11y::name(&resp, egui::WidgetType::Button, {
                    let plain = plain_status(&text);
                    if plain.chars().any(|c| c.is_alphanumeric()) {
                        plain
                    } else {
                        tip.to_string()
                    }
                });
                let hot = resp.hovered() && cmd.is_some();
                if hot {
                    ui.painter().rect_filled(rr.shrink2(vec2(3.0, 0.0)), style::RADIUS_SMALL, pal.status_hover);
                }
                let fg = if hot && !wb.debug.active() { pal.status_hover_fg } else { fg };
                let mut px = rr.min.x + 8.0;
                for (part, w) in parts {
                    match part {
                        Part::Icon(i) => {
                            icons::paint_named(ui.painter(), Rect::from_center_size(pos2(px + 7.0, rr.center().y), vec2(14.0, 14.0)), &i, fg);
                        }
                        Part::Text(g) => {
                            ui.painter().galley_with_override_text_color(pos2(px, rr.center().y - g.size().y / 2.0), g, fg);
                        }
                    }
                    px += w;
                }
                if !tip.is_empty() {
                    resp.clone().on_hover_text(tip);
                }
                if resp.clicked() {
                    if let Some(c) = cmd {
                        pending.borrow_mut().push(Action::Run(c.into(), None));
                    }
                }
                if right {
                    *x -= w;
                } else {
                    *x += w;
                }
            };
            let mut x = r.min.x + 8.0;

            // Where the window is: this computer, a Linux of WSL or another computer.
            let place = wb.far_place();
            {
                let menu = Some("workbench.action.remote.showMenu");
                let under = ui.painter().add(egui::Shape::Noop);
                let (from, tip) = (x, crate::i18n::t("Abrir uma pasta do WSL, de outro computador ou de um contêiner"));
                match &place {
                    Some(p) => {
                        let (label, tip) = super::ssh::corner(wb, p);
                        item(ui, &mut x, false, label, &tip, menu);
                        let b = Rect::from_min_max(pos2(from + 3.0, r.min.y + 2.0), pos2(x - 3.0, r.min.y + 24.0));
                        ui.painter().set(under, egui::Shape::rect_filled(b, style::RADIUS_SMALL, pal.status_hover));
                    }
                    None => item(ui, &mut x, false, "$(remote)".into(), tip, menu),
                }
            }
            // The profile in use, when it is not the default one: its folder is where settings are.
            if let Some(p) = wb.settings.user_file.parent().filter(|p| p.parent().is_some_and(|d| d.ends_with("User/profiles"))).and_then(|p| p.file_name()) {
                item(
                    ui,
                    &mut x,
                    false,
                    p.to_string_lossy().into_owned(),
                    crate::i18n::t("Perfil de configurações"),
                    Some("workbench.profiles.actions.switchProfile"),
                );
            }
            if wb.scm.root.is_some() {
                let st = &wb.scm.status;
                let sync = if st.ahead + st.behind > 0 { format!("  ↓{} ↑{}", st.behind, st.ahead) } else { String::new() };
                item(ui, &mut x, false, format!("$(git-branch) {}{}", st.branch, sync), crate::i18n::t("Trocar de branch ou tag..."), Some("git.checkout"));
            }
            let (e, w) = wb.problems.values().flatten().fold((0, 0), |(e, w), d| match d.severity {
                rustide_lsp::Severity::Error => (e + 1, w),
                rustide_lsp::Severity::Warning => (e, w + 1),
                _ => (e, w),
            });
            item(
                ui,
                &mut x,
                false,
                format!("$(error) {e} $(warning) {w}"),
                &crate::tf!("Erros: {e}, avisos: {w}", "Errors: {e}, warnings: {w}"),
                Some("workbench.actions.view.problems"),
            );
            if wb.debug.active() {
                item(ui, &mut x, false, format!("$(debug-alt) {}", crate::i18n::t("Depurando")), "", Some("workbench.view.debug"));
            }
            // Items extensions put on the left.
            let ext_items = wb.ext_host.as_ref().map(|h| h.status_items.clone()).unwrap_or_default();
            for s in ext_items.iter().filter(|s| !s.right) {
                item(ui, &mut x, false, s.text.clone(), &s.tooltip, s.command.is_some().then(|| format!("_extHost.status:{}", s.id)).as_deref());
            }
            if let Some((m, t)) = &wb.status_message {
                if t.elapsed() < Duration::from_secs(5) {
                    let m = m.clone();
                    item(ui, &mut x, false, m, "", None);
                }
            }
            if !wb.lsp.progress.is_empty() {
                let p: String = wb.lsp.progress.chars().take(60).collect();
                item(ui, &mut x, false, format!("$(sync) {p}"), "", None);
            }
            if let Some(h) = &wb.ext_host {
                for p in h.progress.iter().filter(|p| !p.text.is_empty()).take(2) {
                    let text: String = p.text.chars().take(60).collect();
                    let cancel = p.cancellable.then(|| format!("_extHost.cancel:{}", p.id));
                    item(
                        ui,
                        &mut x,
                        false,
                        format!("$(sync) {text}"),
                        if p.cancellable { crate::i18n::t("Clique para cancelar") } else { "" },
                        cancel.as_deref(),
                    );
                }
            }
            let mut rx = r.max.x - 8.0;
            item(ui, &mut rx, true, "$(bell)".into(), crate::i18n::t("Notificações"), Some("notifications.toggleList"));
            if let Some(id) = wb.active_doc_id() {
                let (pos, sels, tab, spaces, enc, eol, lang, selected) = {
                    let d = &wb.docs[&id];
                    let p = d.ed.primary();
                    let selected: usize = d.ed.selections.iter().map(|s| d.ed.model.text_in(s.start(), s.end()).chars().count()).sum();
                    (
                        p.head,
                        d.ed.selections.len(),
                        d.ed.options.tab_size,
                        d.ed.options.insert_spaces,
                        d.encoding,
                        d.ed.model.eol.label(),
                        d.language.clone(),
                        selected,
                    )
                };
                for s in ext_items.iter().filter(|s| s.right) {
                    item(ui, &mut rx, true, s.text.clone(), &s.tooltip, s.command.is_some().then(|| format!("_extHost.status:{}", s.id)).as_deref());
                }
                if let Some(s) = wb.lsp.status_for(&lang) {
                    item(ui, &mut rx, true, format!("$(json) {s}"), crate::i18n::t("Servidor de linguagem"), Some("workbench.action.output.toggleOutput"));
                }
                item(
                    ui,
                    &mut rx,
                    true,
                    super::document::language_name(&lang),
                    crate::i18n::t("Escolha a linguagem"),
                    Some("workbench.action.editor.changeLanguageMode"),
                );
                item(ui, &mut rx, true, eol.into(), crate::i18n::t("Escolha o fim de linha"), Some("workbench.action.editor.changeEOL"));
                item(ui, &mut rx, true, enc.into(), crate::i18n::t("Escolha a codificação"), None);
                item(
                    ui,
                    &mut rx,
                    true,
                    if spaces { crate::tf!("Espaços: {tab}", "Spaces: {tab}") } else { crate::tf!("Tabulação: {tab}", "Tab Size: {tab}") },
                    crate::i18n::t("Escolha a indentação"),
                    Some("editor.action.indentationToggle"),
                );
                let text = if sels > 1 {
                    crate::tf!("{sels} seleções ({selected} caracteres)", "{sels} selections ({selected} characters)")
                } else if selected > 0 {
                    crate::tf!("Ln {}, Col {} ({selected} selecionados)", "Ln {}, Col {} ({selected} selected)", pos.line + 1, pos.col + 1)
                } else {
                    format!("Ln {}, Col {}", pos.line + 1, pos.col + 1)
                };
                item(ui, &mut rx, true, text, crate::i18n::t("Ir para a linha"), Some("workbench.action.gotoLine"));
            }
            let _ = item;
            wb.actions.extend(pending.into_inner());
        },
    );
}

pub fn dialogs(wb: &mut Workbench, ctx: &egui::Context) {
    let Some(d) = wb.dialog.take() else { return };
    let pal = wb.pal.clone();
    let mut keep = true;
    let mut result: Option<(String, std::path::PathBuf, String)> = None;
    let mut save_choice: Option<u8> = None;
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut dialog = d;
    egui::Window::new("dialog")
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, -60.0))
        .fixed_size(vec2(440.0, 0.0))
        .frame(
            egui::Frame::window(&ctx.style())
                .fill(pal.widget_bg)
                .stroke(Stroke::new(1.0_f32, pal.widget_border))
                .corner_radius(style::RADIUS_LARGE)
                .inner_margin(16),
        )
        .show(ctx, |ui| match &mut dialog {
            Dialog::Input { title, value, action, target } => {
                ui.label(RichText::new(title.as_str()).font(style::semibold(14.0)).color(pal.fg));
                ui.add_space(4.0);
                let te = ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                super::a11y::text_field(&te, title.as_str(), value);
                te.request_focus();
                let file_name = matches!(action.as_str(), "newFile" | "newFolder" | "rename");
                if let (true, Err(e)) = (file_name, rustide_files::ops::validate_name(value)) {
                    if !value.is_empty() {
                        ui.label(RichText::new(e).color(pal.error).size(12.0));
                    }
                }
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if style::button(ui, "OK", true, None).clicked() || enter {
                        result = Some((action.clone(), target.clone(), value.clone()));
                    }
                    if style::button(ui, crate::i18n::t("Cancelar"), false, None).clicked() || esc {
                        keep = false;
                    }
                });
            }
            Dialog::Confirm { title, detail, action, target } => {
                ui.label(RichText::new(title.as_str()).font(style::semibold(14.0)).color(pal.fg));
                ui.add_space(4.0);
                ui.label(RichText::new(detail.as_str()).color(pal.desc));
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let yes_label = if action.starts_with("git:discard") {
                        crate::i18n::t("Descartar")
                    } else if action.starts_with("git:") {
                        crate::i18n::t("Enviar")
                    } else if action == "_container.open" {
                        crate::i18n::t("Abrir no contêiner")
                    } else if action == "_container.rebuild" {
                        crate::i18n::t("Refazer o contêiner")
                    } else if action == "_container.allow" {
                        crate::i18n::t("Permitir")
                    } else if action.starts_with("_update") {
                        crate::i18n::t("Atualizar")
                    } else {
                        crate::i18n::t("Apagar")
                    };
                    // Destructive confirmations are red; an update is the ordinary primary action.
                    let yes = if action.starts_with('_') {
                        style::button(ui, yes_label, true, None).clicked()
                    } else {
                        ui.add(egui::Button::new(RichText::new(yes_label).color(egui::Color32::WHITE)).fill(pal.error).min_size(vec2(84.0, 26.0))).clicked()
                    };
                    if yes || enter {
                        result = Some((action.clone(), target.clone(), String::new()));
                    }
                    if style::button(ui, if action.starts_with("_update") { crate::i18n::t("Agora não") } else { crate::i18n::t("Cancelar") }, false, None)
                        .clicked()
                        || esc
                    {
                        keep = false;
                    }
                });
            }
            Dialog::SaveChanges { tab_group, tab_index } => {
                let name = wb
                    .groups
                    .get(*tab_group)
                    .and_then(|g| g.tabs.get(*tab_index))
                    .and_then(|t| if let super::Tab::Doc(id) = t { wb.docs.get(id).map(|d| d.title()) } else { None })
                    .unwrap_or_default();
                ui.label(
                    RichText::new(crate::tf!("Salvar as alterações em {name}?", "Do you want to save the changes to {name}?"))
                        .font(style::semibold(14.0))
                        .color(pal.fg),
                );
                ui.add_space(4.0);
                ui.label(RichText::new(crate::i18n::t("Se não salvar, as alterações se perdem.")).color(pal.desc));
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if style::button(ui, crate::i18n::t("Salvar"), true, None).clicked() || enter {
                        save_choice = Some(0);
                    }
                    if style::button(ui, crate::i18n::t("Cancelar"), false, None).clicked() || esc {
                        save_choice = Some(2);
                    }
                    if style::button(ui, crate::i18n::t("Não salvar"), false, None).clicked() {
                        save_choice = Some(1);
                    }
                });
            }
        });
    if let Dialog::SaveChanges { tab_group, tab_index } = &dialog {
        let (g, t) = (*tab_group, *tab_index);
        match save_choice {
            Some(0) => {
                if let Some(super::Tab::Doc(id)) = wb.groups.get(g).and_then(|gr| gr.tabs.get(t)).cloned() {
                    if wb.save_doc(id, false) {
                        wb.close_tab(g, t, true);
                    }
                }
                return;
            }
            Some(1) => {
                wb.close_tab(g, t, true);
                return;
            }
            Some(_) => return,
            None => {}
        }
    }
    if let Some((action, target, value)) = result {
        wb.file_dialog_result(&action, &target, &value);
        return;
    }
    if keep {
        wb.dialog = Some(dialog);
    }
}

pub fn notifications(wb: &mut Workbench, ctx: &egui::Context) {
    let pal = wb.pal.clone();
    let live: Vec<usize> = wb
        .notifications
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            !n.closed && (!n.buttons.is_empty() || n.at.elapsed() < Duration::from_secs(if matches!(n.severity, Severity::Error) { 12 } else { 6 }))
        })
        .map(|(i, _)| i)
        .collect();
    if live.is_empty() || (wb.screenshot.is_some() && wb.shot_wait_ext.is_none()) {
        return;
    }
    let screen = ctx.screen_rect();
    let mut y = screen.max.y - 36.0;
    for i in live.into_iter().rev().take(3) {
        let n = &wb.notifications[i];
        let (icon, col) = match n.severity {
            Severity::Error => (Icon::Error, pal.error),
            Severity::Warning => (Icon::Warning, pal.warning),
            Severity::Info => (Icon::Info, pal.info),
        };
        let text = n.text.clone();
        // Toasts stack upwards by their real height, known after the first frame.
        let id = egui::Id::new(("toast", i));
        let h = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(48.0);
        y -= h + 8.0;
        let mut close = false;
        let buttons = n.buttons.clone();
        let mut picked: Option<String> = None;
        let shown = egui::Area::new(id).fixed_pos(pos2(screen.max.x - 458.0, y)).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::NONE
                .fill(pal.notif_bg)
                .stroke(Stroke::new(1.0_f32, pal.notif_border))
                .corner_radius(style::RADIUS_LARGE)
                .shadow(ctx.style().visuals.popup_shadow)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(430.0);
                    ui.horizontal_top(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(16.0, 22.0), Sense::hover());
                        icons::paint(ui.painter(), r, icon, col);
                        ui.allocate_ui(vec2(376.0, 0.0), |ui| {
                            ui.set_width(376.0);
                            ui.add_space(2.0);
                            ui.add(egui::Label::new(RichText::new(text).color(pal.fg)).wrap());
                        });
                        let (b, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                        super::a11y::name(&resp, egui::WidgetType::Button, crate::i18n::t("Fechar aviso"));
                        style::tool_button(ui.painter(), b, &resp, Icon::Close, &pal);
                        close = resp.clicked();
                    });
                    if !buttons.is_empty() {
                        ui.add_space(8.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min).with_main_wrap(true), |ui| {
                            for (k, b) in buttons.iter().enumerate().rev() {
                                // The first choice is the main one.
                                if style::button(ui, b, k == 0, None).clicked() {
                                    picked = Some(b.clone());
                                }
                            }
                        });
                    }
                });
        });
        let height = shown.response.rect.height();
        if (height - h).abs() > 0.5 {
            ctx.data_mut(|d| d.insert_temp(id, height));
            ctx.request_repaint();
        }
        let n = &mut wb.notifications[i];
        n.closed |= close;
        // It stays while the mouse is on it.
        if ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| shown.response.rect.contains(p)) {
            n.at = std::time::Instant::now();
        }
        n.closed |= picked.is_some();
        if n.closed {
            n.buttons.clear();
            let reply = n.reply.take();
            wb.answer_message(reply, picked);
        }
    }
}

/// Draws the Open RustIDE mark (see `brand.rs`) in `r`.
pub(super) fn paint_mark(p: &egui::Painter, r: Rect) {
    use crate::brand::{CREAM, CYAN, INK};
    mark_in(p, r, Some(CREAM), INK, CYAN);
}

/// The crab alone in the background of an empty editor area, barely lighter than it.
pub(super) fn paint_mark_faint(p: &egui::Painter, r: Rect, pal: &style::Palette) {
    let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
    mark_in(p, r, None, rgb(style::over(pal.fg.gamma_multiply(0.06), pal.editor_bg)), rgb(pal.editor_bg));
}

/// Rendered once per size and colours, at the screen's own pixels, and kept as a texture.
fn mark_in(p: &egui::Painter, r: Rect, back: Option<[u8; 3]>, ink: [u8; 3], eyes: [u8; 3]) {
    let ctx = p.ctx();
    let px = (r.width() * ctx.pixels_per_point()).round().clamp(1.0, 512.0) as u32;
    let id = egui::Id::new(("open-rustide-mark", px, back, ink, eyes));
    let texture = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let image = egui::ColorImage::from_rgba_unmultiplied([px as usize; 2], &crate::brand::render(px, back, ink, eyes));
        let t = ctx.load_texture("open-rustide-mark", image, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let r = egui::emath::GuiRounding::round_to_pixels(r, ctx.pixels_per_point());
    p.image(texture.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
}
