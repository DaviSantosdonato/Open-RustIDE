//! Markdown on screen: the README of an extension and the hovers of the editor.

use super::style;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Rect, RichText, Sense, Stroke};

#[derive(Clone, Debug, PartialEq, Default)]
struct Span {
    text: String,
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<String>,
}

/// HTML tags seen in READMEs and hovers.
const TAGS: [&str; 42] = [
    "a",
    "b",
    "i",
    "u",
    "p",
    "s",
    "br",
    "hr",
    "em",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "ol",
    "ul",
    "td",
    "th",
    "tr",
    "div",
    "img",
    "kbd",
    "pre",
    "sub",
    "sup",
    "code",
    "span",
    "table",
    "tbody",
    "thead",
    "center",
    "strong",
    "small",
    "details",
    "summary",
    "picture",
    "source",
    "video",
    "font",
    "blockquote",
];

/// Text that shows as it is, for messages that are not Markdown.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut code = false;
    for c in text.chars() {
        code ^= c == '`';
        if !code && matches!(c, '*' | '_' | '[' | '<' | '#' | '|' | '\\' | '>') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Images, comments and HTML tags out, entities decoded. `<br>` and paragraphs become spaces.
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    let mut code = false;
    while let Some(c) = rest.chars().next() {
        if c == '\\' && !code && rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) {
            out.push_str(&rest[..2]);
            rest = &rest[2..];
            continue;
        }
        if c == '`' {
            code = !code;
        } else if !code && rest.starts_with("![") {
            // An image, with the closing parenthesis of its address.
            if let Some(end) = rest.find("](").and_then(|m| rest[m..].find(')').map(|e| m + e + 1)) {
                rest = &rest[end..];
                continue;
            }
        } else if !code && c == '<' && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            if let Some(end) = rest.find('>') {
                let tag = &rest[1..end];
                // `<https://...>` is a link, and `Vec<T>` is text.
                let name: String = tag.trim_start_matches(['/', '!']).chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                let link = tag.starts_with("http");
                if link {
                    out.push_str(tag);
                }
                if link || TAGS.contains(&name.to_lowercase().as_str()) {
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    for (from, to) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        out = out.replace(from, to);
    }
    out
}

/// Splits a line into runs of one look.
fn spans(line: &str) -> Vec<Span> {
    let line = clean(line);
    let mut out: Vec<Span> = Vec::new();
    let mut cur = Span::default();
    let mut rest = line.as_str();
    let flush = |cur: &mut Span, out: &mut Vec<Span>| {
        if !cur.text.is_empty() {
            out.push(cur.clone());
            cur.text.clear();
        }
    };
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        if c == '\\' && rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) {
            cur.text.push_str(&rest[1..2]);
            rest = &rest[2..];
            continue;
        }
        if c == '`' {
            let ticks = rest.chars().take_while(|c| *c == '`').count();
            if let Some(end) = rest[ticks..].find(&rest[..ticks]) {
                flush(&mut cur, &mut out);
                out.push(Span { text: rest[ticks..ticks + end].trim().into(), code: true, ..cur.clone() });
                rest = &rest[ticks * 2 + end..];
                before = '`';
                continue;
            }
        }
        if rest.starts_with("**") && (cur.bold || rest[2..].contains("**")) {
            flush(&mut cur, &mut out);
            cur.bold = !cur.bold;
            rest = &rest[2..];
            continue;
        }
        if c == '*' || c == '_' {
            // Emphasis opens before a word and closes after one; `a * b` and `snake_case` stay.
            let next = rest[1..].chars().next().unwrap_or(' ');
            let opens = !cur.italic && !before.is_alphanumeric() && !next.is_whitespace() && next != c && rest[1..].contains(c);
            let closes = cur.italic && !before.is_whitespace() && !next.is_alphanumeric();
            if opens || closes {
                flush(&mut cur, &mut out);
                cur.italic = !cur.italic;
                rest = &rest[1..];
                continue;
            }
        }
        if c == '[' {
            let link = rest.find("](").and_then(|m| Some((m, m + rest[m..].find(')')?)));
            if let Some((mid, end)) = link {
                flush(&mut cur, &mut out);
                let label = rest[1..mid].replace(['`', '*'], "");
                let url = rest[mid + 2..end].split(' ').next().unwrap_or("").to_string();
                if !label.trim().is_empty() {
                    let web = url.starts_with("https://") || url.starts_with("http://");
                    out.push(Span { text: label, link: web.then_some(url), ..cur.clone() });
                }
                rest = &rest[end + 1..];
                continue;
            }
        }
        cur.text.push(c);
        before = c;
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut cur, &mut out);
    out
}

fn paragraph(ui: &mut egui::Ui, text: &str, size: f32, color: Color32, heading: bool) {
    let pal = style::of(ui.ctx());
    let list = spans(text);
    if list.iter().all(|s| s.text.trim().is_empty()) {
        return;
    }
    // Text runs share one label, so it wraps as one paragraph; links are controls of their own.
    let top = egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 0.0), top, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
        ui.spacing_mut().interact_size.y = 0.0;
        let mut job = egui::text::LayoutJob::default();
        let put = |ui: &mut egui::Ui, job: &mut egui::text::LayoutJob| {
            if !job.is_empty() {
                ui.label(std::mem::take(job));
            }
        };
        for s in list {
            if let Some(url) = &s.link {
                put(ui, &mut job);
                ui.hyperlink_to(RichText::new(&s.text).size(size).color(pal.link), url);
                continue;
            }
            let font = if s.code {
                FontId::monospace(size * 0.93)
            } else if s.bold || heading {
                style::semibold(size)
            } else {
                FontId::proportional(size)
            };
            let background = if s.code { pal.code_bg } else { Color32::TRANSPARENT };
            job.append(&s.text, 0.0, egui::TextFormat { font_id: font, color, italics: s.italic, background, ..Default::default() });
        }
        put(ui, &mut job);
    });
}

/// Where a view that can put code in the editor finds the code asked for: it keeps an empty text
/// there while the Markdown is drawn.
pub fn insert_id() -> egui::Id {
    egui::Id::new("markdown-insert")
}

/// The theme in use and a number that changes with it.
type Shared = (u64, std::sync::Arc<std::sync::Mutex<rustide_extensions::theme::Theme>>);

/// Gives the colors of code to the blocks drawn from now on.
pub fn publish_theme(ctx: &egui::Context, theme: &rustide_extensions::theme::Theme) {
    let id = egui::Id::new("markdown-theme");
    let n = ctx.data(|d| d.get_temp::<Shared>(id)).map_or(1, |s| s.0 + 1);
    ctx.data_mut(|d| d.insert_temp::<Shared>(id, (n, std::sync::Arc::new(std::sync::Mutex::new(theme.clone())))));
}

/// The id of the language written after the fence.
fn language(info: &str) -> &str {
    let name = info.trim().trim_start_matches('{').split([' ', ',', '{', '}', ':']).next().unwrap_or("");
    match name {
        "rs" => "rust",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" => "typescript",
        "jsx" => "javascriptreact",
        "tsx" => "typescriptreact",
        "py" => "python",
        "sh" | "bash" | "zsh" | "shell" | "console" => "shellscript",
        "ps1" | "pwsh" => "powershell",
        "c++" | "h" | "hpp" | "cc" => "cpp",
        "c#" | "cs" => "csharp",
        "golang" => "go",
        "kt" => "kotlin",
        "yml" => "yaml",
        "rb" => "ruby",
        "rt" => "rattle",
        n => n,
    }
}

type Runs = std::rc::Rc<Vec<(String, Color32)>>;

thread_local! {
    /// Colored code by its text, and the frame that last used it.
    static COLORED: std::cell::RefCell<std::collections::HashMap<u64, (u64, Runs)>> = Default::default();
}

/// The code split in runs of one color.
fn colored(ctx: &egui::Context, code: &str, language: &str, plain: Color32) -> Runs {
    use std::hash::{Hash, Hasher};
    let theme = ctx.data(|d| d.get_temp::<Shared>(egui::Id::new("markdown-theme")));
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (code, language, theme.as_ref().map(|t| t.0), plain.to_array()).hash(&mut h);
    let (key, frame) = (h.finish(), ctx.cumulative_pass_nr());
    COLORED.with_borrow_mut(|all| {
        if let Some((seen, runs)) = all.get_mut(&key) {
            *seen = frame;
            return runs.clone();
        }
        if all.len() > 200 {
            all.retain(|_, (seen, _)| *seen + 2 > frame);
        }
        let theme = theme.as_ref().map(|t| t.1.lock().unwrap_or_else(|e| e.into_inner()));
        let color = |scope: &str| theme.as_ref().and_then(|t| t.token_style(scope)?.foreground).map(style::c).unwrap_or(plain);
        let mut runs: Vec<(String, Color32)> = Vec::new();
        let mut put = |text: String, c: Color32| match runs.last_mut() {
            Some((t, k)) if *k == c => t.push_str(&text),
            _ => runs.push((text, c)),
        };
        let mut state = rustide_syntax::State::Normal;
        for (n, line) in code.split('\n').enumerate() {
            if n > 0 {
                put("\n".into(), plain);
            }
            let (tokens, next) = rustide_syntax::tokenize_line(language, line, state);
            state = next;
            let chars: Vec<char> = line.chars().collect();
            let mut at = 0;
            for t in tokens {
                let (a, b) = (t.start.clamp(at, chars.len()), t.end.min(chars.len()));
                if a >= b {
                    continue;
                }
                if a > at {
                    put(chars[at..a].iter().collect(), plain);
                }
                put(chars[a..b].iter().collect(), color(t.scope));
                at = b;
            }
            if at < chars.len() {
                put(chars[at..].iter().collect(), plain);
            }
        }
        let runs = Runs::new(runs);
        all.insert(key, (frame, runs.clone()));
        runs
    })
}

fn code_block(ui: &mut egui::Ui, code: &str, info: &str, size: f32) {
    let pal = style::of(ui.ctx());
    let block = egui::Frame::NONE.fill(pal.code_bg).corner_radius(style::RADIUS_SMALL).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut job = egui::text::LayoutJob::default();
        for (text, c) in colored(ui.ctx(), code, language(info), pal.fg).iter() {
            job.append(text, 0.0, egui::TextFormat::simple(FontId::monospace(size * 0.93), *c));
        }
        job.wrap.max_width = ui.available_width();
        job.wrap.break_anywhere = false;
        ui.label(job);
    });
    code_buttons(ui, block.response.rect, code);
}

/// Copy and, where there is an editor to put it in, insert: at the corner of the block under the
/// pointer, or with keyboard focus.
fn code_buttons(ui: &mut egui::Ui, r: Rect, code: &str) {
    use super::a11y::Named;
    let pal = style::of(ui.ctx());
    let t = crate::i18n::t;
    let can_insert = ui.data(|d| d.get_temp::<String>(insert_id())).is_some();
    let over = ui.rect_contains_pointer(r);
    for (k, (icon, tip)) in [("copy", t("Copiar")), ("insert", t("Inserir no editor"))].into_iter().enumerate().take(1 + can_insert as usize) {
        let b = Rect::from_center_size(pos2(r.max.x - 15.0 - k as f32 * 24.0, r.min.y + 15.0), vec2(22.0, 22.0));
        let resp = ui.interact(b, ui.id().with(("code", r.min.y as i32, k)), Sense::click()).on_hover_text(tip).named(tip);
        if resp.clicked() {
            if k == 0 {
                ui.ctx().copy_text(code.to_string());
            } else {
                ui.data_mut(|d| d.insert_temp(insert_id(), code.to_string()));
            }
        }
        if over || resp.has_focus() {
            ui.painter().rect_filled(b, style::RADIUS_SMALL, if resp.hovered() { pal.surface } else { pal.code_bg });
            super::icons::paint_named(ui.painter(), Rect::from_center_size(b.center(), vec2(16.0, 16.0)), icon, pal.icon_fg);
        }
    }
}

fn table(ui: &mut egui::Ui, rows: &[&str], size: f32, salt: usize) {
    let pal = style::of(ui.ctx());
    let cells = |l: &str| l.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect::<Vec<_>>();
    let cols = cells(rows[0]).len().max(1);
    let max = (ui.available_width() / cols as f32 - 16.0).max(60.0);
    egui::Grid::new(("md-table", salt)).num_columns(cols).spacing(vec2(16.0, 6.0)).striped(true).max_col_width(max).show(ui, |ui| {
        for (i, r) in rows.iter().enumerate().filter(|(_, r)| !r.chars().all(|c| "|-: ".contains(c))) {
            for c in cells(r) {
                ui.vertical(|ui| {
                    ui.set_max_width(max);
                    paragraph(ui, &c, size, pal.fg, i == 0);
                });
            }
            ui.end_row();
        }
    });
}

/// Shows Markdown. With `lines`, each line stays a line (messages of tools); otherwise the
/// lines of a paragraph are joined.
pub fn show(ui: &mut egui::Ui, text: &str, size: f32, lines: bool) {
    let pal = style::of(ui.ctx());
    let mut para = String::new();
    let all: Vec<&str> = text.lines().take(3000).collect();
    let mut i = 0;
    let gap = if lines { 2.0 } else { 8.0 };
    let flush = |ui: &mut egui::Ui, para: &mut String| {
        if !para.trim().is_empty() {
            paragraph(ui, para.trim(), size, pal.fg, false);
            ui.add_space(gap);
        }
        para.clear();
    };
    let mut comment = false;
    while i < all.len() {
        let line = all[i];
        let t = line.trim();
        i += 1;
        if comment || t.starts_with("<!--") {
            comment = !t.contains("-->");
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(ui, &mut para);
            let fence = &t[..3];
            let start = i;
            while i < all.len() && !all[i].trim().starts_with(fence) {
                i += 1;
            }
            code_block(ui, &all[start..i].join("\n"), t.trim_start_matches(['`', '~']), size);
            ui.add_space(gap);
            i += 1;
        } else if t.is_empty() {
            flush(ui, &mut para);
        } else if t.starts_with('#') && t.trim_start_matches('#').starts_with(' ') {
            flush(ui, &mut para);
            let level = t.chars().take_while(|c| *c == '#').count();
            let big = size * [2.0, 1.5, 1.25, 1.0][(level - 1).min(3)];
            if !lines {
                ui.add_space(8.0);
            }
            paragraph(ui, t.trim_matches('#').trim(), if lines { size } else { big }, pal.fg, true);
            if level <= 2 && !lines {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0_f32, pal.menu_sep));
            }
            ui.add_space(gap);
        } else if t.len() >= 3 && ["-", "*", "_"].iter().any(|m| t.replace(' ', "").chars().all(|c| m.starts_with(c))) {
            flush(ui, &mut para);
            ui.separator();
        } else if t.starts_with('|') && t.len() > 1 {
            flush(ui, &mut para);
            let start = i - 1;
            while i < all.len() && all[i].trim().starts_with('|') {
                i += 1;
            }
            table(ui, &all[start..i], size, start);
            ui.add_space(gap);
        } else if let Some(q) = t.strip_prefix('>') {
            flush(ui, &mut para);
            let r = egui::Frame::NONE.inner_margin(egui::Margin { left: 14, right: 0, top: 2, bottom: 2 }).show(ui, |ui| {
                paragraph(ui, q.trim(), size, pal.desc, false);
            });
            let r = r.response.rect;
            ui.painter().vline(r.min.x + 2.0, r.y_range(), Stroke::new(4.0_f32, pal.menu_sep));
        } else if let Some((mark, item)) = list_item(t) {
            flush(ui, &mut para);
            // Lines that go on below the item belong to it.
            let mut item = item.to_string();
            while i < all.len()
                && all[i].starts_with("  ")
                && !all[i].trim().is_empty()
                && list_item(all[i].trim()).is_none()
                && !all[i].trim().starts_with("```")
            {
                item.push(' ');
                item.push_str(all[i].trim());
                i += 1;
            }
            let depth = (line.len() - line.trim_start().len()) / 2;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                // Or the first line of the text would be centred in the height of a button.
                ui.spacing_mut().interact_size.y = 0.0;
                ui.add_space(10.0 + depth.min(6) as f32 * 14.0);
                ui.add_sized(vec2(if mark == "•" { 14.0 } else { 20.0 }, size * 1.3), egui::Label::new(RichText::new(mark).size(size).color(pal.fg)));
                ui.vertical(|ui| paragraph(ui, &item, size, pal.fg, false));
            });
            ui.add_space(2.0);
        } else {
            if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(t);
            if lines || t.ends_with("<br>") || t.ends_with("<br/>") {
                flush(ui, &mut para);
            }
        }
    }
    flush(ui, &mut para);
}

/// The mark and text of a list item, if the line is one.
fn list_item(t: &str) -> Option<(String, &str)> {
    if let Some(i) = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
        return Some(("•".into(), i.trim()));
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    let rest = t[digits..].strip_prefix(". ").filter(|_| (1..=3).contains(&digits))?;
    Some((format!("{}.", &t[..digits]), rest.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_has_the_colors_of_the_theme() {
        let ctx = egui::Context::default();
        publish_theme(&ctx, &rustide_extensions::theme::Theme::default_dark());
        let code = "/* a\nb */ fn x() {}\n";
        let runs = colored(&ctx, code, language("rs"), Color32::WHITE);
        assert_eq!(runs.iter().map(|r| r.0.as_str()).collect::<String>(), code, "no character is lost");
        assert!(runs[0].0.starts_with("/* a") && runs[0].1 != Color32::WHITE);
        assert_eq!(colored(&ctx, "fn x", language(""), Color32::WHITE).len(), 1, "an unknown language stays plain");
        assert_eq!((language("ts {1,3}"), language("Rust")), ("typescript", "Rust"));
    }

    #[test]
    fn inline_marks() {
        let s = spans("Use **bold** and `a_b` at [site](https://x.dev \"t\"), not snake_case or 2 * 3 * 4");
        let look = |t: &str| s.iter().find(|s| s.text == t).cloned().unwrap_or_else(|| panic!("no {t:?} in {s:?}"));
        assert!(look("bold").bold && look("a_b").code);
        assert_eq!(look("site").link.as_deref(), Some("https://x.dev"));
        assert_eq!(s.last().unwrap().text, ", not snake_case or 2 * 3 * 4");
        assert!(spans("_so_ it").first().unwrap().italic);
    }

    #[test]
    fn html_and_images_stay_out() {
        assert_eq!(clean("<b>Hi</b> ![logo](a.png)&amp; `<T>` a < b"), "Hi & `<T>` a < b");
        assert!(spans("[![badge](https://a/b.svg)](https://a)").iter().all(|s| s.text.trim().is_empty()));
    }

    #[test]
    fn hovers_and_messages_keep_their_text() {
        let plain = |t: &str| spans(t).into_iter().map(|s| s.text).collect::<String>();
        assert_eq!(plain("veja [MDN](https://x.y/a) e `Vec&lt;T&gt;`"), "veja MDN e Vec<T>");
        assert_eq!(plain("a[0] = 1 &amp;&amp; b, Vec<T>"), "a[0] = 1 && b, Vec<T>");
        let message = "expected `*const T`, found *mut _ in Vec<b> [E1](x)";
        assert_eq!(plain(&escape(message)), message.replace('`', ""));
    }

    #[test]
    fn list_items() {
        assert_eq!(list_item("- a"), Some(("•".into(), "a")));
        assert_eq!(list_item("12. b"), Some(("12.".into(), "b")));
        assert_eq!(list_item("2024 was"), None);
    }
}
