//! Quick input (VS Code `quickInput`, `quickAccess`): Go to File (no prefix), commands (`>`),
//! go to line (`:`), symbols of the file (`@`) and of the project (`#`), and generic pickers (themes, languages, branches...).

use super::icons;
use super::{Action, Workbench};
use eframe::egui::{self, pos2, vec2, Align2, FontId, Key, Rect, Sense, Stroke};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
    pub action: Action,
}

pub struct QuickInput {
    pub text: String,
    pub title: Option<String>,
    pub items: Option<Vec<PickItem>>,
    pub selected: usize,
    pub files: Option<Vec<PathBuf>>,
    pub focus: bool,
    /// The color theme shown while choosing one.
    previewed: Option<String>,
    /// Driven by an extension, which hears what is typed and closes the box itself.
    pub live: Option<Live>,
}

/// A box an extension opened (`createQuickPick`, `createInputBox` and what is made of them).
#[derive(Clone, Default)]
pub struct Live {
    pub id: String,
    /// Only asks for a text: no list.
    pub input: bool,
    pub placeholder: String,
    pub prompt: String,
    /// What is wrong with the text, from the extension.
    pub message: String,
    pub password: bool,
    pub busy: bool,
    /// Several items can be marked.
    pub many: bool,
    /// A click outside does not close it.
    pub stays: bool,
    pub items: Vec<LiveItem>,
}

#[derive(Clone, Default)]
pub struct LiveItem {
    pub label: String,
    pub detail: String,
    pub picked: bool,
    pub separator: bool,
    /// Listed whatever is typed.
    pub always: bool,
}

const LIVE_PICK: &str = "_extHost.pick";

/// A row of the list.
#[derive(Clone)]
struct Entry {
    label: String,
    detail: String,
    /// Characters of the label that match what was typed.
    hl: Vec<usize>,
    action: Action,
    icon: EntryIcon,
}

#[derive(Clone, Copy, PartialEq)]
enum EntryIcon {
    None,
    /// The icon of the file type, by the label.
    File,
    /// A mark to turn on and off.
    Check(bool),
    /// A title between items; it cannot be chosen.
    Separator,
    Symbol(super::outline::Kind, usize),
    /// The logo of an AI provider.
    Provider(rustide_ai::Provider),
}

/// Rows that choose an AI model carry the logo of who runs it.
fn provider_icon(a: &Action) -> EntryIcon {
    match a {
        Action::Run(c, Some(v)) if c == "chat.setModel" => {
            v["provider"].as_str().and_then(rustide_ai::Provider::from_id).map_or(EntryIcon::None, EntryIcon::Provider)
        }
        _ => EntryIcon::None,
    }
}

impl Entry {
    fn note(label: String) -> Entry {
        Entry { label, detail: String::new(), hl: vec![], action: Action::Run("noop".into(), None), icon: EntryIcon::None }
    }
}

impl QuickInput {
    pub fn new(prefix: &str) -> Self {
        QuickInput { text: prefix.into(), title: None, items: None, selected: 0, files: None, focus: true, previewed: None, live: None }
    }
}

impl Workbench {
    pub fn open_quick(&mut self, prefix: &str) {
        self.forget_project_symbols();
        self.quick = Some(QuickInput::new(prefix));
    }

    pub fn open_picker(&mut self, title: &str, items: Vec<PickItem>) {
        let mut q = QuickInput::new("");
        q.title = Some(title.into());
        q.items = Some(items);
        self.quick = Some(q);
    }

    fn quick_entries(&mut self, ctx: &egui::Context) -> Vec<Entry> {
        let q = self.quick.as_ref().unwrap();
        let text = q.text.clone();
        if let Some(l) = &q.live {
            return live_entries(l, &text);
        }
        if let Some(items) = &q.items {
            let mut rows = rank(items.iter().map(|i| (i.label.clone(), i.detail.clone(), i.action.clone())).collect(), &text);
            rows.iter_mut().for_each(|e| e.icon = provider_icon(&e.action));
            return rows;
        }
        if let Some(cmd) = text.strip_prefix('>') {
            let mut items: Vec<_> = super::commands::COMMANDS
                .iter()
                .map(|(id, title)| (crate::i18n::t(title).to_string(), self.keybindings.label_for(id).unwrap_or_default(), Action::Run(id.to_string(), None)))
                .collect();
            // Commands of extensions that run code.
            if self.ext_host.as_ref().is_some_and(|h| h.alive) {
                let hidden = self.ext_hidden_commands(ctx);
                for e in super::ext_host::runnable(self) {
                    for (id, title) in e.commands.iter().filter(|(id, _)| !hidden.contains(id)) {
                        items.push((title.clone(), e.display_name.clone(), Action::Run(id.clone(), None)));
                    }
                }
            }
            return rank(items, cmd.trim());
        }
        if let Some(l) = text.strip_prefix(':') {
            let mut parts = l.split([':', ',']);
            let line = parts.next().and_then(|x| x.trim().parse::<usize>().ok());
            let col = parts.next().and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(1);
            let n = self.active_doc().map(|d| d.ed.model.line_count()).unwrap_or(0);
            return vec![match line {
                Some(l) => Entry {
                    action: Action::Run("_rustide.goto".into(), Some(serde_json::json!([l.saturating_sub(1), col.saturating_sub(1)]))),
                    ..Entry::note(crate::tf!("Ir para a linha {l}, coluna {col}", "Go to line {l}, column {col}"))
                },
                None => Entry::note(crate::tf!(
                    "O arquivo tem {n} linhas. Digite um número de 1 a {n} para ir até ela.",
                    "The file has {n} lines. Type a number from 1 to {n} to go to it."
                )),
            }];
        }
        if let Some(q) = text.strip_prefix('@') {
            let items = self.outline_items();
            let kinds: Vec<_> = items.iter().map(|s| (s.kind, s.depth)).collect();
            let rows = items
                .into_iter()
                .enumerate()
                .map(|(i, s)| (s.name, format!("Ln {}", s.line + 1), Action::Run("_rustide.goto".into(), Some(serde_json::json!([s.line, 0, i])))))
                .collect();
            let mut v = rank(rows, q.trim());
            for e in &mut v {
                if let Action::Run(_, Some(a)) = &e.action {
                    let (kind, depth) = kinds[a[2].as_u64().unwrap_or(0) as usize];
                    // While filtering, the best matches come first and the tree makes no sense.
                    e.icon = EntryIcon::Symbol(kind, if q.trim().is_empty() { depth } else { 0 });
                }
            }
            return v;
        }
        if let Some(q) = text.strip_prefix('#') {
            let q = q.trim();
            let items = self.project_symbols(q);
            let root = self.folder.clone().unwrap_or_default();
            let mut v: Vec<_> = items.iter().filter_map(|s| rustide_files::fuzzy::score(q, &s.name).map(|(score, hl)| (score, s, hl))).collect();
            v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.len().cmp(&b.1.name.len())));
            let rows: Vec<Entry> = v
                .into_iter()
                .take(200)
                .map(|(_, s, hl)| Entry {
                    label: s.name.clone(),
                    detail: format!("{}:{}", rel(&root, &s.path), s.pos.line + 1),
                    hl,
                    action: Action::Open { path: s.path.clone(), pos: Some(s.pos), preview: false },
                    icon: EntryIcon::Symbol(s.kind, 0),
                })
                .collect();
            if rows.is_empty() {
                let wait = self.project_symbols_pending();
                return vec![Entry::note(if wait { crate::i18n::t("Procurando…") } else { crate::i18n::t("Nenhum símbolo com esse nome no projeto") }.into())];
            }
            return rows;
        }
        // Files.
        if self.quick.as_ref().unwrap().files.is_none() {
            let files = match &self.folder {
                Some(f) => {
                    let ex = rustide_files::glob::GlobSet::from_map(&self.settings.get("files.exclude"))
                        .merge(rustide_files::glob::GlobSet::from_map(&self.settings.get("search.exclude")))
                        .merge(rustide_files::search::gitignore(f));
                    rustide_files::search::list_files(f, &ex, 50_000)
                }
                None => Vec::new(),
            };
            self.quick.as_mut().unwrap().files = Some(files);
        }
        let root = self.folder.clone().unwrap_or_default();
        let files = self.quick.as_ref().unwrap().files.clone().unwrap_or_default();
        if text.trim().is_empty() {
            // Open editors first, then the rest of the folder.
            let mut seen = std::collections::HashSet::new();
            let open: Vec<PathBuf> = self.docs.values().filter_map(|d| d.path.clone()).collect();
            return open.iter().chain(files.iter().take(200)).filter(|p| seen.insert((*p).clone())).map(|p| file_entry(&root, p, vec![])).collect();
        }
        let mut scored: Vec<(i32, usize, Vec<usize>, PathBuf)> = files
            .iter()
            .filter_map(|p| {
                let r = rel(&root, p);
                let (s, pos) = rustide_files::fuzzy::score(text.trim(), &r)?;
                let name = p.file_name()?.to_string_lossy().into_owned();
                let off = r.chars().count() - name.chars().count();
                let hl = pos.into_iter().filter(|&i| i >= off).map(|i| i - off).collect();
                Some((s, r.len(), hl, p.clone()))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().take(100).map(|(_, _, h, p)| file_entry(&root, &p, h)).collect()
    }
}

fn live_entries(l: &Live, text: &str) -> Vec<Entry> {
    let q = text.trim();
    let mut v: Vec<(i32, usize, Entry)> = l
        .items
        .iter()
        .enumerate()
        // Titles say nothing about a filtered list.
        .filter(|(_, i)| !i.separator || q.is_empty())
        .filter_map(|(k, i)| {
            let (score, hl) = match rustide_files::fuzzy::score(q, &i.label) {
                Some(x) => x,
                None if i.always || i.detail.to_lowercase().contains(&q.to_lowercase()) => (i32::MIN, Vec::new()),
                None => return None,
            };
            let icon = if i.separator {
                EntryIcon::Separator
            } else if l.many {
                EntryIcon::Check(i.picked)
            } else {
                EntryIcon::None
            };
            let action = Action::Run(LIVE_PICK.into(), Some(serde_json::json!(k)));
            Some((score, k, Entry { label: i.label.clone(), detail: i.detail.clone(), hl, action, icon }))
        })
        .collect();
    if !q.is_empty() {
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    }
    v.into_iter().map(|(_, _, e)| e).collect()
}

fn file_entry(root: &std::path::Path, p: &std::path::Path, hl: Vec<usize>) -> Entry {
    let dir = rel(root, p.parent().unwrap_or(p));
    Entry {
        label: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        detail: dir,
        hl,
        action: Action::Open { path: p.to_path_buf(), pos: None, preview: false },
        icon: EntryIcon::File,
    }
}

fn rel(root: &std::path::Path, p: &std::path::Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

fn rank(items: Vec<(String, String, Action)>, q: &str) -> Vec<Entry> {
    let mut v: Vec<(i32, usize, String, String, Vec<usize>, Action)> =
        items.into_iter().enumerate().filter_map(|(i, (l, d, a))| rustide_files::fuzzy::score(q, &l).map(|(s, p)| (s, i, l, d, p, a))).collect();
    if !q.is_empty() {
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    }
    v.into_iter().map(|(_, _, label, detail, hl, action)| Entry { label, detail, hl, action, icon: EntryIcon::None }).collect()
}

pub fn show(wb: &mut Workbench, ctx: &egui::Context) {
    if wb.quick.is_none() {
        return;
    }
    let pal = wb.pal.clone();
    let screen = ctx.screen_rect();
    let w = 600.0f32.min(screen.width() * 0.62).max(360.0).min(screen.width() - 20.0);
    let pos = pos2(screen.center().x - w / 2.0, screen.min.y + 6.0);
    let room = (screen.height() * 0.42 - 41.0).clamp(110.0, 440.0);
    let entries = wb.quick_entries(ctx);
    let (up, down, enter, esc) =
        ctx.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let q = wb.quick.as_mut().unwrap();
    q.selected = q.selected.min(entries.len().saturating_sub(1));
    // Titles between items are passed over.
    let step = |from: usize, by: usize| {
        (1..=entries.len()).map(|k| (from + k * by) % entries.len()).find(|&i| entries[i].icon != EntryIcon::Separator).unwrap_or(from)
    };
    if !entries.is_empty() {
        if down || entries[q.selected].icon == EntryIcon::Separator {
            q.selected = step(q.selected, 1);
        }
        if up {
            q.selected = step(q.selected, entries.len() - 1);
        }
    }
    let live = q.live.clone();
    // What the extension hears: the text as it is typed, and the choice.
    let (mut typed, mut toggled) = (false, None);
    let mut chosen: Option<Action> = None;
    // Choosing a color theme shows it right away.
    let preview = match entries.get(q.selected).map(|e| &e.action) {
        Some(Action::Run(c, Some(serde_json::Value::String(t)))) if c == "rustide.setTheme" && q.previewed.as_ref() != Some(t) => Some(t.clone()),
        _ => None,
    };
    if let Some(t) = preview {
        q.previewed = Some(t.clone());
        wb.set_theme(&t);
        ctx.request_repaint();
    }
    let area = egui::Area::new(egui::Id::new("quick-input")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
        egui::Frame::NONE
            .fill(pal.quick_input_bg)
            .stroke(Stroke::new(1.0_f32, pal.card_border))
            .corner_radius(super::style::RADIUS_LARGE)
            .shadow(ctx.style().visuals.popup_shadow)
            .inner_margin(egui::Margin::symmetric(6, 6))
            .show(ui, |ui| {
                ui.set_width(w - 12.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let q = wb.quick.as_mut().unwrap();
                if let Some(t) = &q.title {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(t).font(super::style::semibold(12.0)).color(pal.desc));
                    });
                }
                // The field, as wide as the box.
                let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                ui.painter().rect(field, super::style::RADIUS_SMALL, pal.input_bg, Stroke::new(1.0_f32, pal.focus), egui::StrokeKind::Inside);
                let edit = field.shrink2(vec2(8.0, 4.0));
                let te = ui.put(
                    edit,
                    egui::TextEdit::singleline(&mut q.text)
                        .password(live.as_ref().is_some_and(|l| l.password))
                        .frame(false)
                        .margin(vec2(0.0, 0.0))
                        .vertical_align(egui::Align::Center)
                        .font(FontId::proportional(super::style::UI_FONT))
                        .text_color(pal.input_fg)
                        .desired_width(f32::INFINITY)
                        .hint_text(
                            egui::RichText::new(if let Some(l) = &live {
                                l.placeholder.as_str()
                            } else if q.items.is_some() {
                                crate::i18n::t("Digite para filtrar a lista")
                            } else {
                                crate::i18n::t("Buscar arquivo pelo nome  ·  > comandos  ·  : linha  ·  @ símbolo  ·  # símbolo no projeto")
                            })
                            .color(pal.placeholder),
                        )
                        .id(egui::Id::new("quick-text")),
                );
                let field_name = match &live {
                    Some(l) if !l.placeholder.is_empty() => l.placeholder.as_str(),
                    _ => crate::i18n::t("Entrada rápida"),
                };
                super::a11y::text_field(&te, field_name, if live.as_ref().is_some_and(|l| l.password) { "" } else { &q.text });
                if q.focus {
                    te.request_focus();
                    q.focus = false;
                }
                if te.changed() {
                    let many = live.as_ref().is_some_and(|l| l.many);
                    if many && q.text == " " {
                        // Space marks the item while nothing is typed.
                        q.text.clear();
                        toggled = entries.get(q.selected).map(|e| e.action.clone());
                    } else {
                        q.selected = 0;
                        typed = true;
                    }
                }
                if let Some(l) = &live {
                    let bad = !l.message.is_empty();
                    let note = if bad { &l.message } else { &l.prompt };
                    let wait = if l.busy { crate::i18n::t("Carregando…") } else { "" };
                    for (t, color) in [(note.as_str(), if bad { pal.error } else { pal.desc }), (wait, pal.desc)] {
                        if !t.is_empty() && (bad || t != l.placeholder) {
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(12.0);
                                ui.label(egui::RichText::new(t).color(color).size(12.5));
                            });
                        }
                    }
                }
                if enter {
                    chosen = entries.get(q.selected).map(|e| e.action.clone());
                }
                let sel = q.selected;
                ui.add_space(6.0);
                if live.as_ref().is_some_and(|l| l.input) {
                    return;
                }
                egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    for (i, Entry { label, detail, hl, action, icon }) in entries.iter().enumerate().take(300) {
                        if *icon == EntryIcon::Separator {
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                            let font = super::style::semibold(11.0);
                            let end = ui.painter().text(pos2(r.min.x + 12.0, r.center().y), Align2::LEFT_CENTER, label, font, pal.desc).max.x;
                            ui.painter().hline(end + 8.0..=r.max.x - 8.0, r.center().y, Stroke::new(1.0_f32, pal.card_border));
                            continue;
                        }
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                        super::a11y::name(&resp, egui::WidgetType::Button, label.clone());
                        let chosen_row = i == sel;
                        let (fg, dim) = if chosen_row { (pal.quick_focus_fg, pal.quick_focus_fg.gamma_multiply(0.8)) } else { (pal.fg, pal.desc) };
                        if chosen_row {
                            ui.painter().rect_filled(r, super::style::RADIUS_SMALL, pal.quick_focus_bg);
                            if down || up {
                                ui.scroll_to_rect(r, None);
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, super::style::RADIUS_SMALL, pal.list_hover);
                        }
                        let mut job = egui::text::LayoutJob::default();
                        for (k, c) in label.chars().enumerate() {
                            let col = if !hl.contains(&k) || chosen_row { fg } else { pal.list_highlight };
                            let font_id =
                                if hl.contains(&k) { super::style::semibold(super::style::UI_FONT) } else { FontId::proportional(super::style::UI_FONT) };
                            job.append(&c.to_string(), 0.0, egui::TextFormat { font_id, color: col, ..Default::default() });
                        }
                        let g = ui.fonts(|f| f.layout_job(job));
                        let gw = g.size().x;
                        // Long rows stay inside their own box.
                        let painter = ui.painter().with_clip_rect(r.shrink2(vec2(4.0, 0.0)));
                        let x = match *icon {
                            EntryIcon::None | EntryIcon::Separator => 8.0,
                            EntryIcon::Check(on) => {
                                let b = Rect::from_center_size(pos2(r.min.x + 18.0, r.center().y), vec2(14.0, 14.0));
                                painter.rect(
                                    b,
                                    3.0,
                                    if on { pal.button_bg } else { pal.input_bg },
                                    Stroke::new(1.0_f32, pal.card_border),
                                    egui::StrokeKind::Inside,
                                );
                                if on {
                                    let tick = vec![b.min + vec2(3.2, 7.2), b.min + vec2(6.0, 10.0), b.min + vec2(11.0, 4.2)];
                                    painter.add(egui::Shape::line(tick, Stroke::new(1.6_f32, pal.button_fg)));
                                }
                                34.0
                            }
                            EntryIcon::File => {
                                icons::file_icon(&painter, pos2(r.min.x + 18.0, r.center().y), label, 16.0);
                                34.0
                            }
                            EntryIcon::Provider(p) => {
                                let b = Rect::from_center_size(pos2(r.min.x + 18.0, r.center().y), vec2(18.0, 18.0));
                                super::providers::logo(&painter, b, p, &pal);
                                34.0
                            }
                            EntryIcon::Symbol(kind, depth) => {
                                let dx = 10.0 + depth as f32 * 14.0;
                                icons::paint(
                                    &painter,
                                    Rect::from_center_size(pos2(r.min.x + dx + 8.0, r.center().y), vec2(15.0, 15.0)),
                                    kind.icon(),
                                    kind.color(),
                                );
                                dx + 24.0
                            }
                        };
                        painter.galley(pos2(r.min.x + x, r.center().y - g.size().y / 2.0), g, fg);
                        if !detail.is_empty() {
                            let right_aligned = !label.is_empty() && looks_like_shortcut(detail);
                            if right_aligned {
                                super::style::kbd(ui.painter(), pos2(r.max.x - 10.0, r.center().y), detail, &pal);
                            } else {
                                painter.text(pos2(r.min.x + x + 10.0 + gw, r.center().y), Align2::LEFT_CENTER, detail, FontId::proportional(12.0), dim);
                            }
                        }
                        if resp.clicked() {
                            if matches!(icon, EntryIcon::Check(_)) {
                                toggled = Some(action.clone());
                            } else {
                                chosen = Some(action.clone());
                            }
                        }
                    }
                    if entries.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.label(egui::RichText::new(crate::i18n::t("Nada encontrado")).color(pal.desc));
                        });
                        ui.add_space(8.0);
                    }
                });
                let _ = Rect::NOTHING;
            });
    });
    if let Some(l) = live {
        live_events(wb, l, enter, typed, chosen.take(), toggled);
    }
    // A click outside closes it.
    let outside = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()).is_some_and(|p| !area.response.rect.contains(p));
    let close = esc || (outside && !wb.quick.as_ref().and_then(|q| q.live.as_ref()).is_some_and(|l| l.stays));
    if chosen.is_none() && close && wb.quick.as_ref().is_some_and(|q| q.previewed.is_some()) {
        // Back to the theme of the settings.
        wb.pending_settings_apply = true;
    }
    if let Some(a) = chosen {
        wb.quick = None;
        if !matches!(&a, Action::Run(c, _) if c == "noop") {
            wb.actions.push(a);
        }
        wb.editor_focus_request = true;
    } else if close {
        wb.quick = None;
        wb.editor_focus_request = true;
    }
}

/// Tells the extension what happened in its box; it answers by changing or closing it.
fn live_events(wb: &mut Workbench, l: Live, enter: bool, typed: bool, chosen: Option<Action>, toggled: Option<Action>) {
    let index = |a: &Action| match a {
        Action::Run(c, Some(i)) if c == LIVE_PICK => i.as_u64().map(|i| i as usize),
        _ => None,
    };
    let Some(q) = wb.quick.as_mut() else { return };
    let Some(items) = q.live.as_mut().map(|l| &mut l.items) else { return };
    if let Some(i) = toggled.as_ref().and_then(index).and_then(|i| items.get_mut(i)) {
        i.picked = !i.picked;
    }
    let picks: Vec<usize> = if l.many {
        items.iter().enumerate().filter(|(_, i)| i.picked).map(|(k, _)| k).collect()
    } else {
        chosen.as_ref().and_then(index).into_iter().collect()
    };
    let text = q.text.clone();
    let Some(h) = wb.ext_host.as_ref().filter(|h| h.alive) else { return };
    if typed {
        h.notify("quickValue", serde_json::json!({ "id": l.id, "value": text }));
    }
    if enter || chosen.is_some() {
        h.notify("quickAccept", serde_json::json!({ "id": l.id, "value": text, "indexes": picks }));
    }
}

/// Shortcut labels (`Ctrl+K S`, `F1`) sit on the right; paths and other details follow the label.
pub(super) fn looks_like_shortcut(d: &str) -> bool {
    d.contains('+') || (d.len() <= 3 && d.starts_with('F') && d[1..].chars().all(|c| c.is_ascii_digit()) && d.len() > 1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn items_of_an_extension_are_filtered_by_label_and_detail() {
        use super::{live_entries, EntryIcon, Live, LiveItem};
        let item = |label: &str, detail: &str| LiveItem { label: label.into(), detail: detail.into(), ..Default::default() };
        let mut l = Live {
            items: vec![
                LiveItem { separator: true, ..item("Frutas", "") },
                item("maçã", "vermelha"),
                item("uva", "roxa"),
                LiveItem { always: true, ..item("Outra...", "") },
            ],
            ..Default::default()
        };
        let labels = |l: &Live, q: &str| live_entries(l, q).into_iter().map(|e| e.label).collect::<Vec<_>>();
        assert_eq!(labels(&l, ""), ["Frutas", "maçã", "uva", "Outra..."]);
        assert_eq!(labels(&l, "uva"), ["uva", "Outra..."]);
        assert_eq!(labels(&l, "Verm"), ["maçã", "Outra..."]);
        l.many = true;
        l.items[1].picked = true;
        let v = live_entries(&l, "");
        assert!(v[0].icon == EntryIcon::Separator && v[1].icon == EntryIcon::Check(true) && v[2].icon == EntryIcon::Check(false));
    }

    #[test]
    fn shortcut_labels() {
        assert!(super::looks_like_shortcut("F1"));
        assert!(super::looks_like_shortcut("Ctrl+K Ctrl+O"));
        assert!(!super::looks_like_shortcut("src/workbench"));
        assert!(!super::looks_like_shortcut("F"));
    }
}
