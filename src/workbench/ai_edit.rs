//! "Edit with AI" (Ctrl+I): the person says what to change in the selected lines and sees the
//! change before anything is written. The answer comes from a short conversation with no tools.

use super::chat_view;
use super::style;
use super::{Severity, Workbench};
use eframe::egui::{self, pos2, Key, Rect, RichText, Stroke};
use rustide_ai::{replaced, Agent, Event, Failure};
use rustide_text::Position;

const PROMPT: &str = "You edit code inside an editor. The user shows a file with a part between <EDIT> and </EDIT> and says what to change. \
Reply only with the new text of that part, whole, ready to replace it: no tags, no fences, no explanation. \
Keep the indentation and the style of the file. When the part is empty, write what belongs there.";
const BEFORE: usize = 12_000;
const AFTER: usize = 6000;

pub struct Edit {
    doc: u64,
    version: u64,
    /// Bytes of the lines being changed.
    range: (usize, usize),
    lines: (usize, usize),
    old: String,
    input: String,
    /// The change to accept.
    pub new: Option<String>,
    error: String,
    agent: Option<Agent>,
    focus: bool,
}

/// The answer as the text of the lines: no fences or tags, and ending as they do.
fn tidy(answer: &str, old: &str) -> String {
    let s = answer.replace("\r\n", "\n");
    let mut s = s.trim_matches('\n');
    if s.trim_start().starts_with("```") {
        let inner = s.trim_start().split_once('\n').map_or("", |(_, b)| b);
        s = inner.trim_end().strip_suffix("```").unwrap_or(inner);
    }
    let s = s.replace("<EDIT>\n", "").replace("\n</EDIT>", "").replace("<EDIT>", "").replace("</EDIT>", "");
    let s = s.trim_matches('\n');
    if old.ends_with('\n') {
        format!("{s}\n")
    } else {
        s.to_string()
    }
}

/// The change as lines with `-` and `+`.
fn change(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let mut s = String::new();
    let mut at = 0;
    for h in rustide_text::diff::diff_lines(&a, &b) {
        for l in &a[at..h.old_start] {
            s.push_str(&format!(" {l}\n"));
        }
        s.push_str(&replaced(&a[h.old_start..h.old_start + h.old_len].join("\n"), &b[h.new_start..h.new_start + h.new_len].join("\n")));
        at = h.old_start + h.old_len;
    }
    for l in &a[at.min(a.len())..] {
        s.push_str(&format!(" {l}\n"));
    }
    s
}

impl Workbench {
    /// Opens the box over the selected lines, or the line of the cursor.
    pub fn edit_start(&mut self) {
        let Some(id) = self.active_doc_id() else { return };
        let Some(d) = self.docs.get(&id) else { return };
        self.completion = None;
        self.suggest.ghost = None;
        let s = d.ed.primary();
        let (a, b) = (s.start(), s.end());
        let last = if b.col == 0 && b.line > a.line { b.line - 1 } else { b.line };
        let m = &d.ed.model;
        let range = (m.offset_of(Position::new(a.line, 0)), m.offset_of(Position::new(last, m.line_len_chars(last))));
        let old = m.text_in(Position::new(a.line, 0), Position::new(last, m.line_len_chars(last)));
        self.inline_edit = Some(Edit {
            doc: id,
            version: d.version(),
            range,
            lines: (a.line + 1, last + 1),
            old,
            input: String::new(),
            new: None,
            error: String::new(),
            agent: None,
            focus: true,
        });
    }

    /// A made-up change in the box, for screenshots.
    pub fn edit_example(&mut self, new: &str) {
        self.edit_start();
        if let Some(e) = &mut self.inline_edit {
            e.new = Some(new.into());
        }
    }

    pub fn edit_ask(&mut self) {
        let Some(mut e) = self.inline_edit.take() else { return };
        let ask = e.input.trim().to_string();
        let Some(d) = self.docs.get(&e.doc).filter(|_| !ask.is_empty() && e.agent.is_none()) else {
            self.inline_edit = Some(e);
            return;
        };
        let text = d.ed.model.text();
        let before = super::ai_suggest::tail(&text[..e.range.0.min(text.len())], BEFORE);
        let after = super::ai_suggest::head(&text[e.range.1.min(text.len())..], AFTER);
        let mut full = format!("File: {} ({})\n\n{before}<EDIT>\n{}\n</EDIT>{after}\n\n", d.title(), d.language, e.old);
        if let Some(n) = &e.new {
            full.push_str(&format!("Your last version of the part:\n{n}\n\n"));
        }
        full.push_str(&format!("Change to make: {ask}"));
        e.error.clear();
        match self.bare_agent(PROMPT, None) {
            Ok(mut a) => {
                a.send(&full);
                e.agent = Some(a);
            }
            Err(why) => e.error = why,
        }
        self.inline_edit = Some(e);
    }

    pub fn edit_tick(&mut self) {
        let gone = self.inline_edit.as_ref().is_some_and(|e| self.docs.get(&e.doc).is_none_or(|d| d.version() != e.version));
        if gone {
            // The text under it is no longer the one it was about.
            self.inline_edit = None;
            self.status(crate::i18n::t("O texto mudou: a edição com a IA foi fechada."));
        }
        let name = super::providers::name_of(self.chat.prefs.provider);
        let Some(e) = &mut self.inline_edit else { return };
        for ev in e.agent.as_mut().map(|a| a.poll()).unwrap_or_default() {
            match ev {
                Event::TextDone { text, .. } if !text.trim().is_empty() || e.new.is_none() => e.new = Some(tidy(&text, &e.old)),
                Event::Done(fail) => {
                    e.agent = None;
                    match fail {
                        None if e.new.is_some() => e.input.clear(),
                        None => e.error = crate::i18n::t("A IA não respondeu nada.").into(),
                        Some(Failure::Said(s)) => e.error = s,
                        Some(Failure::Login) => {
                            e.error = crate::tf!("{name}: entre na sua conta ou confira a chave.", "{name}: sign in to your account or check the key.")
                        }
                    }
                    e.focus = true;
                    break;
                }
                Event::Exited(s) => {
                    e.agent = None;
                    e.error = s;
                    break;
                }
                _ => {}
            }
        }
    }

    /// Writes the change into the text, as one step to undo.
    pub fn edit_accept(&mut self) {
        let Some(e) = self.inline_edit.take() else { return };
        self.editor_focus_request = true;
        let Some(new) = e.new else { return };
        let Some(d) = self.docs.get_mut(&e.doc) else { return };
        if d.version() != e.version {
            self.notify(Severity::Warning, crate::i18n::t("O texto mudou: a edição com a IA foi fechada."));
            return;
        }
        let end = e.range.0 + new.len();
        d.ed.replace_ranges(vec![(e.range.0, e.range.1, new)]);
        let p = d.ed.model.position_of(end);
        d.ed.set_cursor(p, false);
        d.changed_from(e.lines.0.saturating_sub(1));
    }
}

/// The box, under the cursor's line. `y` is the bottom of that line.
pub fn show(wb: &mut Workbench, ui: &mut egui::Ui, id: u64, room: Rect, y: f32) {
    let Some(mut e) = wb.inline_edit.take_if(|e| e.doc == id) else { return };
    let t = crate::i18n::t;
    let pal = wb.pal.clone();
    let w = (room.width() - 24.0).clamp(240.0, 640.0);
    let size = egui::Id::new("inline-edit-height");
    let h = ui.data(|d| d.get_temp::<f32>(size)).unwrap_or(90.0);
    let at = pos2(room.min.x + 8.0, (y + 4.0).min(room.max.y - h - 8.0).max(room.min.y + 4.0));
    let input = egui::Id::new("inline-edit");
    let (mut ask, mut accept, mut close) = (false, false, false);
    let area = egui::Area::new(egui::Id::new("inline-edit-area")).fixed_pos(at).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        let frame = egui::Frame::NONE.fill(pal.widget_bg).stroke(Stroke::new(1.0_f32, pal.accent)).corner_radius(style::RADIUS_MEDIUM).inner_margin(8);
        frame.show(ui, |ui| {
            ui.set_width(w - 16.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            let busy = e.agent.is_some();
            let hint = if e.new.is_some() { t("Peça outro ajuste, ou Enter para aceitar") } else { t("O que mudar aqui?") };
            // Before the field sees them.
            if ui.memory(|m| m.has_focus(input)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) && !busy {
                (ask, accept) = (!e.input.trim().is_empty(), e.input.trim().is_empty() && e.new.is_some());
            }
            let te = style::input(ui, &mut e.input, hint, input, w - 16.0, &mut []);
            close |= te.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            if std::mem::take(&mut e.focus) {
                te.request_focus();
            }
            if !e.error.is_empty() {
                ui.label(RichText::new(&e.error).size(style::LABEL_FONT).color(pal.error));
            }
            if let Some(n) = &e.new {
                let d = change(&e.old, n);
                egui::ScrollArea::vertical().id_salt("inline-edit-diff").max_height((room.height() * 0.5).clamp(80.0, 360.0)).show(ui, |ui| {
                    chat_view::diff(ui, &pal, &d, usize::MAX);
                });
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if busy {
                    ui.add(egui::Spinner::new().size(12.0).color(pal.desc));
                    ui.label(RichText::new(t("Trabalhando...")).size(style::LABEL_FONT).color(pal.desc));
                    close |= style::button(ui, t("Parar"), false, None).clicked();
                    return;
                }
                if e.new.is_some() {
                    accept |= style::button(ui, t("Aceitar"), true, None).clicked();
                    close |= style::button(ui, t("Descartar"), false, None).clicked();
                } else {
                    ask |= style::button(ui, t("Pedir"), true, None).clicked();
                    close |= style::button(ui, t("Cancelar"), false, None).clicked();
                }
                let (a, b) = e.lines;
                let place = if a == b { crate::tf!("linha {a}", "line {a}") } else { crate::tf!("linhas {a} a {b}", "lines {a} to {b}") };
                ui.label(RichText::new(format!("{place} · {}", wb.chat.model_label())).size(style::SMALL_FONT).color(pal.desc));
            });
        });
    });
    let new = area.response.rect.height();
    if (new - h).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(size, new));
        ui.ctx().request_repaint();
    }
    if close {
        wb.editor_focus_request = true;
        return;
    }
    wb.inline_edit = Some(e);
    if accept {
        wb.edit_accept();
    } else if ask {
        wb.edit_ask();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_replace_whole_lines() {
        assert_eq!(tidy("```rust\n    let a = 2;\n```", "    let a = 1;"), "    let a = 2;", "the indentation stays");
        assert_eq!(tidy("<EDIT>\nx\n</EDIT>\n", "y"), "x");
        assert_eq!(tidy("\r\n  a\r\n  b\r\n", "z\n"), "  a\n  b\n");
        assert_eq!(change("a\nb\nc", "a\nB\nc"), " a\n-b\n+B\n c\n");
        assert_eq!(change("", "novo"), "+novo\n");
    }
}
