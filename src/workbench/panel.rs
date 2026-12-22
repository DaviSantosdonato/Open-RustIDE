//! The panel: Problems, Output, Debug Console and Terminal (VS Code `workbench/browser/parts/panel`,
//! `contrib/markers`, `contrib/output`, `contrib/debug/browser/repl.ts`, `contrib/terminal`).

use super::a11y::Named;
use super::icons::{self, Icon};
use super::style;
use super::{Action, Focus, PanelView, TermTab, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, Event, FontId, Key, Rect, RichText, Sense, Stroke};
use rustide_text::Position;
use std::path::PathBuf;

pub fn terminal_id() -> egui::Id {
    egui::Id::new("rustide-terminal")
}

pub fn show(wb: &mut Workbench, ui: &mut egui::Ui) {
    let pal = wb.pal.clone();
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, pal.panel_bg);
    let tr = Rect::from_min_size(rect.min, vec2(rect.width(), style::PART_TITLE_HEIGHT));
    style::tab_strip(ui.painter(), tr, &pal);
    let mut x = tr.min.x;
    let cy = tr.center().y - 0.5;
    let problems = wb.problems.values().map(|v| v.len()).sum::<usize>();
    let tabs = [
        (PanelView::Problems, crate::i18n::t("Problemas")),
        (PanelView::Output, crate::i18n::t("Saída")),
        (PanelView::DebugConsole, crate::i18n::t("Console de depuração")),
        (PanelView::Terminal, "Terminal"),
    ];
    let current = tabs.iter().position(|(v, _)| *v == wb.panel_view).unwrap_or(0);
    for (i, (view, label)) in tabs.into_iter().enumerate() {
        let active = i == current;
        let count = if view == PanelView::Problems && problems > 0 { problems.to_string() } else { String::new() };
        let g = ui.painter().layout_no_wrap(label.into(), FontId::proportional(style::UI_FONT), pal.desc);
        let extra = if count.is_empty() { 0.0 } else { 12.0 + (count.len() as f32 * 6.0).max(12.0) };
        let r = Rect::from_min_size(pos2(x, tr.min.y), vec2((g.size().x + 32.0 + extra).round(), tr.height()));
        let resp = ui.interact(r, egui::Id::new(("panel-tab", label)), Sense::click());
        super::a11y::name(&resp, egui::WidgetType::SelectableLabel, label);
        if active {
            style::connected_tab(ui.painter(), tr, r, pal.panel_bg, &pal);
        } else if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(2.0, 4.0)), style::RADIUS_SMALL, pal.fg.gamma_multiply(0.06));
        }
        if !active && i > 0 && current + 1 != i {
            ui.painter().vline(r.min.x.round() + 0.5, egui::Rangef::new(cy - 8.0, cy + 8.0), Stroke::new(1.0_f32, pal.tab_divider));
        }
        let col = if active || resp.hovered() { pal.panel_title_active } else { pal.desc };
        ui.painter().galley_with_override_text_color(pos2(r.min.x + 16.0, cy - g.size().y / 2.0), g, col);
        if !count.is_empty() {
            style::count(ui.painter(), pos2(r.max.x - 10.0, cy), &count, pal.count_bg, pal.count_fg);
        }
        if resp.clicked() {
            wb.panel_view = view;
        }
        x = r.max.x;
    }
    // Panel actions (right side).
    let mut slot = 0.0;
    let mut action = |ui: &mut egui::Ui, icon: Icon, tip: &str| -> bool {
        let b = Rect::from_center_size(pos2(tr.max.x - 17.0 - slot * 26.0, cy), vec2(22.0, 22.0));
        slot += 1.0;
        let r = ui.interact(b, egui::Id::new(("panel-action", tip)), Sense::click()).on_hover_text(tip).named(tip);
        style::tool_button(ui.painter(), b, &r, icon, &pal);
        r.clicked()
    };
    if action(ui, Icon::Close, crate::i18n::t("Esconder painel")) {
        wb.panel_visible = false;
    }
    if action(ui, if wb.panel_maximized { Icon::Restore } else { Icon::Maximize }, crate::i18n::t("Maximizar painel")) {
        wb.panel_maximized = !wb.panel_maximized;
    }
    if wb.panel_view == PanelView::Terminal {
        if action(ui, Icon::Trash, crate::i18n::t("Fechar terminal")) {
            wb.actions.push(Action::Run("workbench.action.terminal.kill".into(), None));
        }
        if action(ui, Icon::Plus, crate::i18n::t("Novo terminal (Ctrl+Shift+`)")) {
            wb.actions.push(Action::Run("workbench.action.terminal.new".into(), None));
        }
        if action(ui, Icon::ChevronDown, crate::i18n::t("Escolher o programa do terminal")) {
            wb.actions.push(Action::Run("workbench.action.terminal.newWithProfile".into(), None));
        }
        if action(ui, Icon::Search, crate::i18n::t("Localizar no terminal (Ctrl+F)")) {
            wb.actions.push(Action::Run("workbench.action.terminal.focusFind".into(), None));
        }
        if action(ui, Icon::Split, crate::i18n::t("Dividir terminal")) {
            wb.actions.push(Action::Run("workbench.action.terminal.split".into(), None));
        }
    }
    if (wb.panel_view == PanelView::Output || wb.panel_view == PanelView::DebugConsole) && action(ui, Icon::ClearAll, crate::i18n::t("Limpar")) {
        if wb.panel_view == PanelView::Output {
            let ch = wb.output_channel.clone();
            wb.output.retain(|(c, _)| *c != ch);
        } else {
            wb.debug.console.clear();
        }
    }
    let body = Rect::from_min_max(pos2(rect.min.x, tr.max.y), rect.max);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(vec2(0.0, 0.0))).id_salt("panel-body"));
    child.set_clip_rect(body);
    match wb.panel_view {
        PanelView::Problems => problems_view(wb, &mut child),
        PanelView::Output => output_view(wb, &mut child, tr),
        PanelView::DebugConsole => debug_console(wb, &mut child),
        PanelView::Terminal => terminal_view(wb, &mut child, body, tr),
    }
}

fn problems_view(wb: &mut Workbench, ui: &mut egui::Ui) {
    let pal = wb.pal.clone();
    if wb.problems.is_empty() {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.label(RichText::new(crate::i18n::t("Nenhum problema no projeto.")).color(pal.desc));
        });
        return;
    }
    let mut open: Option<(PathBuf, Position)> = None;
    let root = wb.folder.clone();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for (path, diags) in &wb.problems {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), style::LIST_ROW_HEIGHT), Sense::hover());
            icons::small(ui.painter(), pos2(r.min.x + 16.0, r.center().y), Icon::ChevronDown, pal.icon_fg);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            icons::file_icon(ui.painter(), pos2(r.min.x + 34.0, r.center().y), &name, 16.0);
            let nr = ui.painter().text(pos2(r.min.x + 48.0, r.center().y), Align2::LEFT_CENTER, &name, FontId::proportional(style::UI_FONT), pal.fg);
            let dir = path.parent().map(|p| root.as_ref().and_then(|f| p.strip_prefix(f).ok()).unwrap_or(p).to_string_lossy().into_owned()).unwrap_or_default();
            ui.painter().text(pos2(nr.max.x + 6.0, r.center().y), Align2::LEFT_CENTER, dir, FontId::proportional(12.0), pal.desc);
            style::count(ui.painter(), pos2(r.max.x - 12.0, r.center().y), &diags.len().to_string(), pal.count_bg, pal.count_fg);
            let mut sorted = diags.clone();
            sorted.sort_by_key(|d| (d.severity, d.range.start.0));
            for d in sorted {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), style::LIST_ROW_HEIGHT), Sense::click());
                super::a11y::name(&resp, egui::WidgetType::Button, d.message.clone());
                if resp.hovered() {
                    style::row_fill(ui.painter(), r, pal.list_hover);
                }
                let (icon, col) = match d.severity {
                    rustide_lsp::Severity::Error => (Icon::Error, pal.error),
                    rustide_lsp::Severity::Warning => (Icon::Warning, pal.warning),
                    _ => (Icon::Info, pal.info),
                };
                icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + 40.0, r.center().y), vec2(16.0, 16.0)), icon, col);
                let msg = d.message.lines().next().unwrap_or("").to_string();
                let mr = ui.painter().text(pos2(r.min.x + 54.0, r.center().y), Align2::LEFT_CENTER, msg, FontId::proportional(style::UI_FONT), pal.fg);
                let src = format!(
                    "{}{} [Ln {}, Col {}]",
                    d.source,
                    if d.code.is_empty() { String::new() } else { format!("({})", d.code) },
                    d.range.start.0 + 1,
                    d.range.start.1 + 1
                );
                ui.painter().text(pos2(mr.max.x + 8.0, r.center().y), Align2::LEFT_CENTER, src, FontId::proportional(12.0), pal.desc);
                if resp.clicked() {
                    open = Some((path.clone(), Position::new(d.range.start.0, d.range.start.1)));
                }
            }
        }
    });
    if let Some((p, pos)) = open {
        wb.actions.push(Action::Open { path: p, pos: Some(pos), preview: true });
    }
}

fn output_view(wb: &mut Workbench, ui: &mut egui::Ui, title: Rect) {
    let pal = wb.pal.clone();
    let mut channels: Vec<String> = wb.output.iter().map(|(c, _)| c.clone()).collect();
    channels.sort();
    channels.dedup();
    if !channels.contains(&wb.output_channel) {
        channels.push(wb.output_channel.clone());
    }
    // Channel picker in the title bar.
    let picker = Rect::from_min_size(pos2(title.max.x - 330.0, title.min.y + 6.0), vec2(170.0, 22.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(picker).id_salt("output-channel"));
    egui::ComboBox::from_id_salt("output-channel-box").icon(style::combo_arrow).selected_text(&wb.output_channel).width(160.0).show_ui(&mut child, |ui| {
        for c in &channels {
            ui.selectable_value(&mut wb.output_channel, c.clone(), c);
        }
    });
    let lines: Vec<&String> = wb.output.iter().filter(|(c, _)| *c == wb.output_channel).map(|(_, l)| l).collect();
    let row = wb.line_height.max(16.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show_rows(ui, row, lines.len(), |ui, range| {
        for l in &lines[range] {
            ui.add_space(0.0);
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                ui.label(RichText::new(l.as_str()).monospace().size(wb.font_size - 1.0).color(pal.fg));
            });
        }
    });
}

fn debug_console(wb: &mut Workbench, ui: &mut egui::Ui) {
    let pal = wb.pal.clone();
    let avail = ui.available_height();
    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).max_height(avail - 30.0).show(ui, |ui| {
        for (cat, text) in &wb.debug.console {
            let col = match cat.as_str() {
                "stderr" => pal.error,
                "console" => pal.list_highlight,
                "repl" => pal.desc,
                _ => pal.fg,
            };
            for l in text.trim_end_matches('\n').lines() {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(RichText::new(l).monospace().size(wb.font_size - 1.0).color(col));
                });
            }
        }
    });
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new("›").color(pal.list_highlight));
        let hint = if wb.debug.active() { crate::i18n::t("Avaliar expressão") } else { crate::i18n::t("Inicie a depuração para avaliar expressões") };
        let te = ui.add(egui::TextEdit::singleline(&mut wb.debug.repl_input).hint_text(hint).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
        if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !wb.debug.repl_input.is_empty() {
            let expr = std::mem::take(&mut wb.debug.repl_input);
            let frame = wb.debug.frames.get(wb.debug.current_frame).map(|f| f.id);
            if let Some(c) = wb.debug.client.as_mut() {
                c.evaluate(&expr, frame);
            }
            te.request_focus();
        }
    });
}

impl Workbench {
    pub fn new_terminal(&mut self, cwd: Option<PathBuf>) {
        let (shell, args, env) = self.default_terminal(cwd.as_deref());
        self.new_terminal_with(&shell, &args, &env, cwd);
    }

    /// A terminal running `shell`, with variables of its own.
    pub fn new_terminal_with(&mut self, shell: &str, args: &[String], env: &[(String, String)], cwd: Option<PathBuf>) {
        let cwd = cwd.or_else(|| self.folder.clone()).or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| PathBuf::from("."));
        let scrollback = self.settings.get("terminal.integrated.scrollback").as_u64().unwrap_or(1000) as usize;
        match rustide_terminal::Terminal::spawn_env(shell, args, env, &cwd, 100, 20, scrollback) {
            Ok(t) => {
                let title = t.shell_name.clone();
                self.terminals.push(TermTab { term: t, title, scroll_offset: 0, selection: None, split: false, ext_id: None, name: None, task: None });
                self.active_terminal = self.terminals.len() - 1;
                self.panel_visible = true;
                self.panel_view = PanelView::Terminal;
                self.focus = Focus::Terminal;
                self.terminal_focus_request = true;
            }
            Err(e) => self.notify(super::Severity::Error, &crate::tf!("O terminal não abriu: {e}", "The terminal didn't open: {e}")),
        }
    }

    /// Opens a terminal beside the active one.
    pub fn split_terminal(&mut self) {
        let (at, n) = (self.active_terminal, self.terminals.len());
        self.new_terminal(None);
        if n > 0 && self.terminals.len() > n {
            let mut t = self.terminals.pop().unwrap();
            t.split = true;
            self.terminals.insert(at + 1, t);
            self.active_terminal = at + 1;
        }
    }

    /// The terminals side by side with terminal `i`.
    pub fn terminal_panes(&self, i: usize) -> std::ops::Range<usize> {
        if i >= self.terminals.len() {
            return 0..0;
        }
        let start = (0..=i).rev().find(|&k| !self.terminals[k].split).unwrap_or(0);
        let end = (i + 1..self.terminals.len()).find(|&k| !self.terminals[k].split).unwrap_or(self.terminals.len());
        start..end
    }

    pub fn remove_terminal(&mut self, i: usize) {
        if i >= self.terminals.len() {
            return;
        }
        let gone = self.terminals.remove(i);
        if let (Some(h), Some(id)) = (self.ext_host.as_ref().filter(|h| h.alive), &gone.ext_id) {
            h.notify("terminalClosed", serde_json::json!({ "id": id }));
        }
        if let Some(next) = self.terminals.get_mut(i).filter(|n| n.split && !gone.split) {
            next.split = false;
        }
        if self.active_terminal > i || self.active_terminal >= self.terminals.len() {
            self.active_terminal = self.active_terminal.saturating_sub(1);
        }
        self.terminal_focus_request |= self.focus == Focus::Terminal;
    }

    /// Runs a command line in a new terminal (tasks, Run Without Debugging).
    pub fn run_in_terminal(&mut self, command: &str, cwd: Option<PathBuf>) {
        let dir = cwd.clone().or(self.folder.clone());
        let at = dir.as_deref().and_then(rustide_rpc::remote::place);
        if let Some(d) = &dir {
            rustide_rpc::ssh::settle(d);
        }
        self.new_terminal(cwd);
        if let Some(t) = self.terminals.last() {
            let command = at.map_or(command.to_string(), |p| rustide_rpc::remote::localize(command, &p.host));
            let line = format!("{command}\r");
            t.term.write(line.as_bytes());
        }
    }
}

fn tab_name(t: &TermTab) -> &str {
    t.name.as_deref().unwrap_or_else(|| short_title(&t.title))
}

/// Shells set their own path as the title: only the program's name is shown.
fn short_title(t: &str) -> &str {
    let t = t.trim();
    let program = t.len() > 4 && t.is_char_boundary(t.len() - 4) && t[t.len() - 4..].eq_ignore_ascii_case(".exe");
    if !program {
        return t;
    }
    let name = t.rsplit(['/', '\\']).next().unwrap_or(t);
    &name[..name.len() - 4]
}

fn terminal_view(wb: &mut Workbench, ui: &mut egui::Ui, body: Rect, title: Rect) {
    let pal = wb.pal.clone();
    if wb.terminals.is_empty() {
        if wb.screenshot.is_none() {
            wb.new_terminal(None);
        }
        if wb.terminals.is_empty() {
            return;
        }
    }
    for i in (0..wb.terminals.len()).rev() {
        if wb.terminals[i].term.is_exited() {
            wb.remove_terminal(i);
        }
    }
    if wb.terminals.is_empty() {
        wb.panel_visible = false;
        return;
    }
    wb.active_terminal = wb.active_terminal.min(wb.terminals.len() - 1);
    // Terminal tabs list on the right (VS Code shows it when there are 2+ terminals).
    let list_w = if wb.terminals.len() > 1 { 160.0 } else { 0.0 };
    if list_w > 0.0 {
        let lr = Rect::from_min_max(pos2(body.max.x - list_w, body.min.y), body.max);
        ui.painter().vline(lr.min.x, lr.y_range(), Stroke::new(1.0_f32, pal.panel_border));
        for i in 0..wb.terminals.len() {
            let r = Rect::from_min_size(pos2(lr.min.x, lr.min.y + i as f32 * 22.0), vec2(list_w, 22.0));
            let resp = ui.interact(r, egui::Id::new(("term-tab", i)), Sense::click());
            super::a11y::name(&resp, egui::WidgetType::SelectableLabel, format!("{} {}", crate::i18n::t("Terminal"), i + 1));
            // Split terminals hang from the first of their group.
            let panes = wb.terminal_panes(i);
            if panes.len() > 1 {
                let x = lr.min.x + 12.0;
                let y = egui::Rangef::new(if i == panes.start { r.center().y } else { r.min.y }, if i + 1 == panes.end { r.center().y } else { r.max.y });
                ui.painter().vline(x, y, Stroke::new(1.0_f32, pal.desc));
            }
            let indent = if panes.len() > 1 { 8.0 } else { 0.0 };
            if i == wb.active_terminal {
                style::row_fill(ui.painter(), r, pal.list_active);
            } else if resp.hovered() {
                style::row_fill(ui.painter(), r, pal.list_hover);
            }
            let t: String = tab_name(&wb.terminals[i]).chars().take(18).collect();
            ui.painter().text(pos2(r.min.x + 32.0 + indent, r.center().y), Align2::LEFT_CENTER, t, FontId::proportional(style::UI_FONT), pal.fg);
            icons::small(ui.painter(), pos2(r.min.x + 18.0 + indent, r.center().y), Icon::Terminal, pal.icon_fg);
            if resp.clicked() || resp.secondary_clicked() {
                wb.active_terminal = i;
                wb.terminal_focus_request = resp.clicked();
            }
            if resp.double_clicked() {
                wb.actions.push(Action::Run("workbench.action.terminal.rename".into(), None));
            }
            resp.context_menu(|ui| {
                for (label, cmd) in [
                    (crate::i18n::t("Renomear"), "workbench.action.terminal.rename"),
                    (crate::i18n::t("Dividir terminal"), "workbench.action.terminal.split"),
                    (crate::i18n::t("Fechar terminal"), "workbench.action.terminal.kill"),
                ] {
                    if style::menu_item(ui, label, "").clicked() {
                        wb.actions.push(Action::Run(cmd.into(), None));
                        ui.close_menu();
                    }
                }
            });
        }
    } else {
        let t = tab_name(&wb.terminals[wb.active_terminal]).to_string();
        ui.painter().text(pos2(title.max.x - 170.0, title.center().y), Align2::RIGHT_CENTER, t, FontId::proportional(12.0), pal.desc);
    }
    let whole = Rect::from_min_max(body.min, pos2(body.max.x - list_w, body.max.y));
    let panes = wb.terminal_panes(wb.active_terminal);
    let w = whole.width() / panes.len().max(1) as f32;
    for (k, i) in panes.clone().enumerate() {
        let r = Rect::from_min_size(pos2(whole.min.x + w * k as f32, whole.min.y), vec2(w, whole.height()));
        if k > 0 {
            ui.painter().vline(r.min.x, r.y_range(), Stroke::new(1.0_f32, pal.panel_border));
        }
        terminal_pane(wb, ui, r, i, panes.len() > 1);
        if i == wb.active_terminal {
            super::run_more::term_find(wb, ui, r);
        }
    }
}

/// One terminal: its screen, mouse and, when it is the active one, the keyboard.
fn terminal_pane(wb: &mut Workbench, ui: &mut egui::Ui, body: Rect, index: usize, beside: bool) {
    let pal = wb.pal.clone();
    let active = index == wb.active_terminal;
    let area = Rect::from_min_max(pos2(body.min.x + if beside { 12.0 } else { 20.0 }, body.min.y + 4.0), pos2(body.max.x - 14.0, body.max.y - 2.0));
    let size = if wb.settings.f32("terminal.integrated.fontSize", 0.0) > 0.0 { wb.settings.f32("terminal.integrated.fontSize", 14.0) } else { wb.font_size };
    let font = FontId::monospace(size);
    let cw = ui.fonts(|f| f.glyph_width(&font, 'M'));
    let lh = (size * 1.2).round().max(8.0);
    let cols = ((area.width() / cw).floor() as u16).max(10);
    let rows = ((area.height() / lh).floor() as u16).max(2);
    let tab = &mut wb.terminals[index];
    tab.term.resize(cols, rows);
    let id = if active { terminal_id() } else { egui::Id::new(("terminal-pane", index)) };
    let resp = ui.interact(area, id, Sense::click_and_drag());
    if !active && (resp.clicked() || resp.drag_started() || resp.secondary_clicked()) {
        wb.active_terminal = index;
        wb.terminal_focus_request = true;
        ui.ctx().request_repaint();
    } else if active && (resp.clicked() || wb.terminal_focus_request) {
        resp.request_focus();
        wb.focus = Focus::Terminal;
        wb.terminal_focus_request = false;
    }
    let focused = active && resp.has_focus();
    if focused {
        ui.ctx().memory_mut(|m| {
            m.set_focus_lock_filter(terminal_id(), egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true })
        });
    }
    let covered = wb.covered();
    let tab = &mut wb.terminals[index];
    // Scrollback with the wheel.
    if ui.rect_contains_pointer(area) {
        let d = ui.input(|i| i.smooth_scroll_delta.y);
        if d != 0.0 {
            let sb = tab.term.screen.lock().unwrap().scrollback.len();
            let lines = (d / lh).round() as isize;
            tab.scroll_offset = (tab.scroll_offset as isize + lines).clamp(0, sb as isize) as usize;
        }
    }
    // Selecting with the mouse. Word on double click, line on triple.
    let cell_at = |tab: &super::TermTab, p: egui::Pos2| -> (usize, usize) {
        let s = tab.term.screen.lock().unwrap();
        let first = s.total_lines() - s.rows - tab.scroll_offset.min(s.scrollback.len());
        let row = (((p.y - area.min.y) / lh).floor().max(0.0) as usize).min(s.rows - 1);
        (s.dropped + first + row, (((p.x - area.min.x) / cw).round().max(0.0) as usize).min(s.cols))
    };
    let mut copy: Option<String> = None;
    if let Some(p) = resp.interact_pointer_pos() {
        if resp.triple_clicked() {
            let (l, _) = cell_at(tab, p);
            tab.selection = Some(((l, 0), (l, cols as usize)));
        } else if resp.double_clicked() {
            let (l, _) = cell_at(tab, p);
            let c = ((p.x - area.min.x) / cw).floor().max(0.0) as usize;
            let s = tab.term.screen.lock().unwrap();
            let (a, b) = word_at(s.line_at(l - s.dropped), c);
            drop(s);
            tab.selection = Some(((l, a), (l, b)));
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            // From where the button went down, not where the drag was noticed.
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
            tab.selection = Some((cell_at(tab, from), cell_at(tab, p)));
        } else if resp.dragged_by(egui::PointerButton::Primary) {
            // Past an edge the text scrolls along.
            let max = tab.term.screen.lock().unwrap().scrollback.len();
            if p.y < area.min.y {
                tab.scroll_offset = (tab.scroll_offset + 1).min(max);
            } else if p.y > area.max.y {
                tab.scroll_offset = tab.scroll_offset.saturating_sub(1);
            }
            let to = cell_at(tab, p);
            if let Some(s) = &mut tab.selection {
                s.1 = to;
            }
        } else if resp.clicked_by(egui::PointerButton::Primary) && !ui.input(|i| i.modifiers.command) {
            tab.selection = None;
        }
    }
    let selected = |tab: &super::TermTab| {
        let (a, b) = tab.selection.filter(|(a, b)| a != b)?;
        Some(tab.term.screen.lock().unwrap().text_between(a, b)).filter(|t| !t.is_empty())
    };
    // The right button copies the selection, or pastes when there is none (as in Windows Terminal).
    if resp.secondary_clicked() {
        copy = selected(tab);
        if copy.is_none() {
            resp.request_focus();
            wb.focus = Focus::Terminal;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
    }
    // Ctrl over an address or a `file:line` underlines it; a click opens it.
    let mut link: Option<(usize, usize, usize)> = None;
    let mut open_link: Option<String> = None;
    if let Some(p) = resp.hover_pos().filter(|_| ui.input(|i| i.modifiers.command)) {
        let (l, _) = cell_at(tab, p);
        let c = ((p.x - area.min.x) / cw).floor().max(0.0) as usize;
        let s = tab.term.screen.lock().unwrap();
        let (a, b, text) = token_at(s.line_at(l - s.dropped), c);
        drop(s);
        if link_target(&text, wb.folder.as_deref()).is_some() {
            link = Some((l, a, b));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if resp.clicked_by(egui::PointerButton::Primary) {
                open_link = Some(text);
            }
        }
    }
    // Keyboard to the shell.
    if focused && !covered {
        let events = ui.input(|i| i.events.clone());
        let app_cursor = tab.term.screen.lock().unwrap().app_cursor;
        for ev in events {
            match ev {
                Event::Text(t) => {
                    tab.term.write(t.as_bytes());
                    tab.scroll_offset = 0;
                }
                Event::Paste(t) => tab.term.paste(&t),
                // Ctrl+C copies what is selected; with nothing selected it interrupts, as always.
                Event::Copy => match selected(tab) {
                    Some(t) => copy = Some(t),
                    None if !ui.input(|i| i.modifiers.shift) => tab.term.write(&[3]),
                    None => {}
                },
                Event::Cut => tab.term.write(&[0x18]),
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    use rustide_terminal::Key as K;
                    let k = match key {
                        Key::Enter => Some(K::Enter),
                        Key::Backspace => Some(K::Backspace),
                        Key::Tab => Some(K::Tab),
                        Key::Escape => Some(K::Escape),
                        Key::ArrowUp => Some(K::Up),
                        Key::ArrowDown => Some(K::Down),
                        Key::ArrowLeft => Some(K::Left),
                        Key::ArrowRight => Some(K::Right),
                        Key::Home => Some(K::Home),
                        Key::End => Some(K::End),
                        Key::PageUp => Some(K::PageUp),
                        Key::PageDown => Some(K::PageDown),
                        Key::Delete => Some(K::Delete),
                        Key::Insert => Some(K::Insert),
                        _ => None,
                    };
                    if let Some(k) = k {
                        tab.term.write(&rustide_terminal::key_bytes(k, m.ctrl, m.alt, m.shift, app_cursor));
                        tab.scroll_offset = 0;
                    } else if m.ctrl && !m.alt {
                        let name = key.name();
                        if let Some(c) = name.chars().next().filter(|_| name.len() == 1) {
                            if let Some(b) = rustide_terminal::ctrl_char(c) {
                                tab.term.write(&[b]);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(t) = copy {
        ui.ctx().copy_text(t);
        tab.selection = None;
    }
    // Draw the screen.
    let blink = wb.settings.bool("terminal.integrated.cursorBlinking", false);
    let blink_on = !blink || (wb.last_activity.elapsed().as_millis() / style::CURSOR_BLINK_MS).is_multiple_of(2);
    let screen = tab.term.screen.lock().unwrap();
    let total = screen.total_lines();
    let first = total - screen.rows - tab.scroll_offset.min(screen.scrollback.len());
    let painter = ui.painter_at(area.expand(2.0));
    for r in 0..screen.rows {
        let li = first + r;
        if li >= total {
            break;
        }
        let line = screen.line_at(li);
        let y = area.min.y + r as f32 * lh;
        let abs = screen.dropped + li;
        let mark = tab.selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) }).filter(|(a, b)| a != b && (a.0..=b.0).contains(&abs)).map(|(a, b)| {
            let from = if abs == a.0 { a.1 } else { 0 };
            let to = if abs == b.0 { b.1 } else { line.len() };
            Rect::from_min_max(pos2(area.min.x + from as f32 * cw, y), pos2(area.min.x + to as f32 * cw, y + lh))
        });
        let mut job = egui::text::LayoutJob::default();
        let mut c = 0;
        while c < line.len() {
            let cell = line[c];
            let (mut fg, mut bg) = (pal.term_color(cell.fg, true), pal.term_color(cell.bg, false));
            if cell.bold {
                if let rustide_terminal::Color::Indexed(i) = cell.fg {
                    if i < 8 {
                        fg = pal.ansi[i as usize + 8];
                    }
                }
            }
            if cell.inverse {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.dim {
                fg = fg.gamma_multiply(0.6);
            }
            if bg != pal.terminal_bg {
                painter.rect_filled(Rect::from_min_size(pos2(area.min.x + c as f32 * cw, y), vec2(cw + 0.5, lh)), 0.0, bg);
            }
            let mut s = String::new();
            let mut j = c;
            while j < line.len()
                && line[j].fg == cell.fg
                && line[j].bold == cell.bold
                && line[j].inverse == cell.inverse
                && line[j].dim == cell.dim
                && line[j].bg == cell.bg
                && line[j].underline == cell.underline
            {
                s.push(line[j].ch);
                j += 1;
            }
            let mut f = egui::TextFormat { font_id: font.clone(), color: fg, italics: cell.italic, ..Default::default() };
            if cell.underline {
                f.underline = Stroke::new(1.0_f32, fg);
            }
            job.append(&s, 0.0, f);
            c = j;
        }
        let g = ui.fonts(|f| f.layout_job(job));
        // Over the cell backgrounds, under the text.
        for (k, m) in wb.run.find.iter().filter(|_| active).flat_map(|f| f.matches.iter().enumerate().map(|(k, m)| (Some(k) == f.at, m))) {
            if m.0 == abs {
                let r = Rect::from_min_max(pos2(area.min.x + m.1 as f32 * cw, y), pos2(area.min.x + m.2 as f32 * cw, y + lh));
                painter.rect_filled(r, 2.0, if k { pal.find_match } else { pal.find_match_hl });
            }
        }
        if let Some(m) = mark {
            painter.rect_filled(m, 2.0, pal.selection);
        }
        if let Some((_, a, b)) = link.filter(|l| l.0 == abs) {
            painter.hline(area.min.x + a as f32 * cw..=area.min.x + b as f32 * cw, y + lh - 1.0, Stroke::new(1.0_f32, pal.list_highlight));
        }
        painter.galley(pos2(area.min.x, y + (lh - g.size().y) / 2.0), g, pal.terminal_fg);
    }
    // Cursor.
    if screen.cursor_visible && tab.scroll_offset == 0 {
        let (cr, cc) = screen.cursor;
        let r = Rect::from_min_size(pos2(area.min.x + cc as f32 * cw, area.min.y + cr as f32 * lh), vec2(cw, lh));
        if focused {
            if blink_on {
                painter.rect_filled(r, 1.0, pal.terminal_fg.gamma_multiply(0.8));
            }
        } else {
            painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, pal.terminal_fg.gamma_multiply(0.6)), egui::StrokeKind::Inside);
        }
    }
    drop(screen);
    if let Some(Some(target)) = open_link.map(|t| link_target(&t, wb.folder.as_deref())) {
        match target {
            Link::Web(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            Link::File(path, pos) => wb.actions.push(Action::Open { path, pos, preview: false }),
        }
    }
}

/// The run of cells around `c` for which `keep` holds, as (start, end, text).
fn run_at(line: &[rustide_terminal::Cell], c: usize, keep: impl Fn(char) -> bool) -> (usize, usize, String) {
    if !line.get(c).is_some_and(|x| keep(x.ch)) {
        return (c.min(line.len()), (c + 1).min(line.len()), String::new());
    }
    let a = line[..c].iter().rposition(|x| !keep(x.ch)).map(|i| i + 1).unwrap_or(0);
    let b = line[c..].iter().position(|x| !keep(x.ch)).map(|i| c + i).unwrap_or(line.len());
    (a, b, line[a..b].iter().map(|x| x.ch).collect())
}

fn word_at(line: &[rustide_terminal::Cell], c: usize) -> (usize, usize) {
    let (a, b, _) = run_at(line, c, |ch| ch.is_alphanumeric() || "_-./\\:~".contains(ch));
    (a, b)
}

/// What may be an address or a path at `c`, without the punctuation around it.
fn token_at(line: &[rustide_terminal::Cell], c: usize) -> (usize, usize, String) {
    let (a, mut b, mut t) = run_at(line, c, |ch| !ch.is_whitespace() && ch != '\0' && !"\"'`()[]{}<>|,;".contains(ch));
    while t.ends_with(['.', ':', '!', '?']) {
        t.pop();
        b -= 1;
    }
    (a, b, t)
}

#[derive(Debug, PartialEq)]
enum Link {
    Web(String),
    File(PathBuf, Option<Position>),
}

/// An `http(s)` address, or a file that exists, with `:line[:column]` after it.
fn link_target(text: &str, folder: Option<&std::path::Path>) -> Option<Link> {
    if text.starts_with("https://") || text.starts_with("http://") {
        return Some(Link::Web(text.into()));
    }
    let mut path = text;
    let mut nums: Vec<usize> = Vec::new();
    while nums.len() < 2 {
        let Some((p, n)) = path.rsplit_once(':').and_then(|(p, n)| Some((p, n.parse::<usize>().ok()?))) else { break };
        nums.insert(0, n);
        path = p;
    }
    if path.is_empty() || (nums.is_empty() && !path.contains(['.', '/', '\\'])) {
        return None;
    }
    // No network paths: only looking at one would contact the server it names.
    if path.starts_with("\\\\") || path.starts_with("//") {
        return None;
    }
    let full = match folder {
        Some(f) => f.join(path),
        None => PathBuf::from(path),
    };
    let pos = nums.first().map(|l| Position::new(l.saturating_sub(1), nums.get(1).copied().unwrap_or(1).saturating_sub(1)));
    full.is_file().then_some(Link::File(full, pos))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(s: &str) -> Vec<rustide_terminal::Cell> {
        s.chars().map(|ch| rustide_terminal::Cell { ch, ..Default::default() }).collect()
    }

    #[test]
    fn links_in_the_terminal() {
        let l = cells("  --> src/main.rs:12:5 (veja https://exemplo.org/a?b=1).");
        assert_eq!(token_at(&l, 8).2, "src/main.rs:12:5");
        assert_eq!(token_at(&l, 35).2, "https://exemplo.org/a?b=1");
        assert_eq!(token_at(&l, 0).2, "");
        let (a, b) = word_at(&l, 8);
        assert_eq!((a, b), (6, 22));

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(link_target("https://exemplo.org", None), Some(Link::Web("https://exemplo.org".into())));
        assert_eq!(link_target("src/main.rs:12:5", Some(root)), Some(Link::File(root.join("src/main.rs"), Some(Position::new(11, 4)))));
        assert_eq!(link_target("src/main.rs", Some(root)), Some(Link::File(root.join("src/main.rs"), None)));
        assert_eq!(link_target("src/nao_existe.rs:3", Some(root)), None);
        assert_eq!(link_target("//servidor/pasta/a.txt", Some(root)), None);
        assert_eq!(link_target("file:///C:/x", Some(root)), None);
        assert_eq!(link_target("12:30", Some(root)), None);
    }
}
