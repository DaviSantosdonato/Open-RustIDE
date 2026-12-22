//! Icons. The interface draws Codicons and files draw Seti, the two icon sets VS Code ships
//! (see assets/icons/LICENSES.md); the Material Icon Theme is the other choice of
//! `workbench.iconTheme`. Glyphs are turned into textures once per size.

use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Icon {
    Files,
    Search,
    Scm,
    Debug,
    Extensions,
    Gear,
    Ellipsis,
    ChevronRight,
    ChevronDown,
    Close,
    Plus,
    Minus,
    Discard,
    Refresh,
    Play,
    Stop,
    StepOver,
    StepInto,
    StepOut,
    Pause,
    Trash,
    Split,
    Check,
    Error,
    Warning,
    Info,
    Sync,
    Maximize,
    NewFile,
    NewFolder,
    Collapse,
    ArrowLeft,
    ArrowRight,
    SymFunction,
    SymType,
    SymModule,
    SymConstant,
    SymHeading,
    FolderOpened,
    ArrowUp,
    ArrowDown,
    CaseSensitive,
    PreserveCase,
    WholeWord,
    Regex,
    Replace,
    ReplaceAll,
    ClearAll,
    Beaker,
    RunAll,
    RunErrors,
    Output,
    DebugSmall,
    CloudDownload,
    StarFull,
    StarHalf,
    StarEmpty,
    Verified,
    GoToFile,
    Dirty,
    Terminal,
    DebugStart,
    Restore,
    Colors,
    Keyboard,
}

/// The Codicon drawn for each UI icon.
fn codicon(icon: Icon) -> &'static str {
    match icon {
        Icon::Files => "files",
        Icon::Search => "search",
        Icon::Scm => "source-control",
        Icon::Debug => "debug-alt",
        Icon::Extensions => "extensions",
        Icon::Gear => "settings-gear",
        Icon::Ellipsis => "ellipsis",
        Icon::ChevronRight => "chevron-right",
        Icon::ChevronDown => "chevron-down",
        Icon::Close => "close",
        Icon::Plus => "add",
        Icon::Minus => "remove",
        Icon::Discard => "discard",
        Icon::Refresh => "refresh",
        Icon::Play => "play",
        Icon::Stop => "debug-stop",
        Icon::StepOver => "debug-step-over",
        Icon::StepInto => "debug-step-into",
        Icon::StepOut => "debug-step-out",
        Icon::Pause => "debug-pause",
        Icon::Trash => "trash",
        Icon::Split => "split-horizontal",
        Icon::Check => "check",
        Icon::Error => "error",
        Icon::Warning => "warning",
        Icon::Info => "info",
        Icon::Sync => "sync",
        Icon::Maximize => "screen-full",
        Icon::NewFile => "new-file",
        Icon::NewFolder => "new-folder",
        Icon::Collapse => "collapse-all",
        Icon::ArrowLeft => "arrow-left",
        Icon::ArrowRight => "arrow-right",
        Icon::ArrowUp => "arrow-up",
        Icon::ArrowDown => "arrow-down",
        Icon::SymFunction => "symbol-method",
        Icon::SymType => "symbol-class",
        Icon::SymModule => "symbol-namespace",
        Icon::SymConstant => "symbol-constant",
        Icon::SymHeading => "symbol-string",
        Icon::FolderOpened => "folder-opened",
        Icon::CaseSensitive => "case-sensitive",
        Icon::PreserveCase => "preserve-case",
        Icon::WholeWord => "whole-word",
        Icon::Regex => "regex",
        Icon::Replace => "replace",
        Icon::ReplaceAll => "replace-all",
        Icon::ClearAll => "clear-all",
        Icon::Beaker => "beaker",
        Icon::RunAll => "run-all",
        Icon::RunErrors => "run-errors",
        Icon::Output => "output",
        Icon::DebugSmall => "debug-alt-small",
        Icon::CloudDownload => "cloud-download",
        Icon::StarFull => "star-full",
        Icon::StarHalf => "star-half",
        Icon::StarEmpty => "star-empty",
        Icon::Verified => "verified-filled",
        Icon::GoToFile => "go-to-file",
        Icon::Dirty => "circle-filled",
        Icon::Terminal => "terminal",
        Icon::DebugStart => "debug-start",
        Icon::Restore => "screen-normal",
        Icon::Colors => "symbol-color",
        Icon::Keyboard => "keyboard",
    }
}

macro_rules! font_asset {
    ($n:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/fonts/", $n))
    };
}
static CODICON_TTF: &[u8] = font_asset!("codicon.ttf");
static SETI_TTF: &[u8] = font_asset!("seti.ttf");

/// Every Codicon by name, also the ones extensions ask for as `$(name)`.
fn codicon_char(name: &str) -> Option<char> {
    static MAP: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    MAP.get_or_init(|| {
        let src: &'static str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/fonts/codicon.txt"));
        src.lines().filter_map(|l| l.split_once(' ')).filter_map(|(n, c)| Some((n, char::from_u32(u32::from_str_radix(c, 16).ok()?)?))).collect()
    })
    .get(name)
    .copied()
}

thread_local! {
    /// Rasterized icons by (key, pixel size). Glyphs are white and tinted when drawn.
    static TEXTURES: std::cell::RefCell<HashMap<(String, u32), Option<eframe::egui::TextureHandle>>> = Default::default();
}

/// A glyph drawn on a square of its em, `px` pixels wide.
fn rasterize_glyph(font: &'static [u8], c: char, px: u32) -> Option<eframe::egui::ColorImage> {
    use resvg::tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};
    struct Outline(PathBuilder);
    impl ttf_parser::OutlineBuilder for Outline {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.move_to(x, y);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.line_to(x, y);
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            self.0.quad_to(x1, y1, x, y);
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            self.0.cubic_to(x1, y1, x2, y2, x, y);
        }
        fn close(&mut self) {
            self.0.close();
        }
    }
    let face = ttf_parser::Face::parse(font, 0).ok()?;
    let mut o = Outline(PathBuilder::new());
    face.outline_glyph(face.glyph_index(c)?, &mut o)?;
    let k = px as f32 / face.units_per_em() as f32;
    let mut pm = Pixmap::new(px, px)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    // Font outlines point up; pixels go down from the ascender.
    let t = Transform::from_row(k, 0.0, 0.0, -k, 0.0, face.ascender() as f32 * k);
    pm.fill_path(&o.0.finish()?, &paint, FillRule::Winding, t, None);
    Some(eframe::egui::ColorImage::from_rgba_premultiplied([px as usize, px as usize], pm.data()))
}

/// Turns an SVG into pixels with resvg.
pub fn rasterize_svg(bytes: &[u8], px: u32) -> Option<eframe::egui::ColorImage> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).ok()?;
    let mut pm = resvg::tiny_skia::Pixmap::new(px, px)?;
    let s = tree.size();
    let k = px as f32 / s.width().max(s.height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    Some(eframe::egui::ColorImage::from_rgba_premultiplied([px as usize, px as usize], pm.data()))
}

/// Draws an icon centred in `rect`, made once per size. False if it could not be made.
fn draw(p: &Painter, rect: Rect, key: String, tint: Color32, make: impl FnOnce(u32) -> Option<eframe::egui::ColorImage>) -> bool {
    let ppp = p.ctx().pixels_per_point();
    let side = rect.width().min(rect.height());
    let px = (side * ppp).round().max(4.0) as u32;
    let tex = TEXTURES.with(|t| {
        t.borrow_mut()
            .entry((key, px))
            .or_insert_with_key(|(key, _)| make(px).map(|img| p.ctx().load_texture(format!("icon-{key}-{px}"), img, eframe::egui::TextureOptions::LINEAR)))
            .clone()
    });
    let Some(tex) = tex else { return false };
    let s = px as f32 / ppp;
    // Snap to whole pixels so thin strokes stay sharp.
    let min = pos2((rect.center().x - s / 2.0) * ppp, (rect.center().y - s / 2.0) * ppp);
    let min = pos2(min.x.round() / ppp, min.y.round() / ppp);
    p.image(tex.id(), Rect::from_min_size(min, vec2(s, s)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
    true
}

/// Draws an SVG in its own colors. `key` names it among the icons already made.
pub fn paint_svg(p: &Painter, rect: Rect, key: &str, svg: &[u8]) -> bool {
    draw(p, rect, key.to_string(), Color32::WHITE, |px| rasterize_svg(svg, px))
}

/// The mark of the AI: two sparkles in its own colors.
pub fn paint_ai(p: &Painter, rect: Rect) {
    paint_svg(p, rect, "ia", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/own/ia.svg")));
}

/// The background of the AI button, 48 x 22, with the sparkles at its left.
pub fn paint_ai_button(p: &Painter, c: Pos2) {
    // A square drawing with the button in the middle.
    let rect = Rect::from_center_size(c, vec2(48.0, 48.0));
    paint_svg(p, rect, "ia-botao", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/own/ia-botao.svg")));
}

pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    paint_named(p, rect, codicon(icon), color);
}

/// Draws the Codicon called `name`; false when there is none.
pub fn paint_named(p: &Painter, rect: Rect, name: &str, color: Color32) -> bool {
    let Some(c) = codicon_char(name) else { return false };
    draw(p, rect, format!("codicon:{name}"), color, |px| rasterize_glyph(CODICON_TTF, c, px))
}

/// An icon at its usual 16 px, centred on `c`.
pub fn small(p: &Painter, c: Pos2, icon: Icon, color: Color32) {
    paint(p, Rect::from_center_size(c, vec2(16.0, 16.0)), icon, color);
}

/// The file icon set in use (`workbench.iconTheme`).
static FILE_ICONS: AtomicU8 = AtomicU8::new(0);
const SETI: u8 = 0;
const MATERIAL: u8 = 1;

pub fn set_file_icons(theme: &str) {
    FILE_ICONS.store(if theme == "material-icon-theme" { MATERIAL } else { SETI }, Ordering::Relaxed);
}

/// Whether folders have an icon of their own besides the arrow (Seti has none, as in VS Code).
pub fn folders_have_icons() -> bool {
    FILE_ICONS.load(Ordering::Relaxed) == MATERIAL
}

struct Seti {
    /// Glyph and its colors on dark and light themes, by icon name.
    icons: HashMap<&'static str, (char, Color32, Color32)>,
    ext: HashMap<&'static str, &'static str>,
    names: HashMap<&'static str, &'static str>,
}

fn seti() -> &'static Seti {
    static MAP: OnceLock<Seti> = OnceLock::new();
    MAP.get_or_init(|| {
        let src: &'static str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/fonts/seti.txt"));
        let mut m = Seti { icons: Default::default(), ext: Default::default(), names: Default::default() };
        let color = |s: &str| u32::from_str_radix(s, 16).map(|v| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)).unwrap_or(Color32::GRAY);
        for l in src.lines() {
            let f: Vec<&'static str> = l.split(' ').collect();
            match f[..] {
                ["i", name, c, dark, light] => {
                    if let Some(c) = u32::from_str_radix(c, 16).ok().and_then(char::from_u32) {
                        m.icons.insert(name, (c, color(dark), color(light)));
                    }
                }
                ["e", ext, icon] => {
                    m.ext.insert(ext, icon);
                }
                ["n", name, icon] => {
                    m.names.insert(name, icon);
                }
                _ => {}
            }
        }
        m
    })
}

/// The icon a name map gives a file: exact names first, then the longest known extension.
fn lookup(names: &HashMap<&'static str, &'static str>, ext: &HashMap<&'static str, &'static str>, name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    names.get(lower.as_str()).copied().or_else(|| lower.match_indices('.').find_map(|(i, _)| ext.get(&lower[i + 1..]).copied()))
}

/// Name to icon lookups from the Material Icon Theme manifest (assets/icons/files/map.txt).
struct FileIconMap {
    ext: std::collections::HashMap<&'static str, &'static str>,
    names: std::collections::HashMap<&'static str, &'static str>,
    dirs: std::collections::HashMap<&'static str, &'static str>,
    dirs_open: std::collections::HashMap<&'static str, &'static str>,
    bytes: std::collections::HashMap<&'static str, &'static [u8]>,
}

fn file_icon_map() -> &'static FileIconMap {
    static MAP: std::sync::OnceLock<FileIconMap> = std::sync::OnceLock::new();
    MAP.get_or_init(|| {
        let src: &'static str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/files/map.txt"));
        let mut m = FileIconMap {
            ext: Default::default(),
            names: Default::default(),
            dirs: Default::default(),
            dirs_open: Default::default(),
            bytes: super::file_icons_gen::FILE_ICONS.iter().copied().collect(),
        };
        for l in src.lines() {
            let mut it = l.splitn(3, ' ');
            let (Some(k), Some(key), Some(icon)) = (it.next(), it.next(), it.next()) else { continue };
            match k {
                "e" => m.ext.insert(key, icon),
                "n" => m.names.insert(key, icon),
                "d" => m.dirs.insert(key, icon),
                "o" => m.dirs_open.insert(key, icon),
                _ => None,
            };
        }
        // Icons of our own for languages the theme doesn't know (assets/icons/own).
        m.ext.insert("rt", "rattle");
        m.ext.insert("antt", "antt");
        m.bytes.insert("rattle", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/own/rattle.svg")));
        m.bytes.insert("antt", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/own/antt.svg")));
        m
    })
}

/// The Material icon for a file name.
pub fn file_icon_name(name: &str) -> &'static str {
    let m = file_icon_map();
    lookup(&m.names, &m.ext, name).unwrap_or("file")
}

/// Icons of our own, for the languages no set knows (assets/icons/own).
fn own_icon(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_lowercase().as_str() {
        "rt" => Some("rattle"),
        "antt" => Some("antt"),
        _ => None,
    }
}

/// Paints a file's icon centred on `c`, `size` px square.
pub fn file_icon(p: &Painter, c: Pos2, name: &str, size: f32) {
    let rect = Rect::from_center_size(c, vec2(size, size));
    let own = own_icon(name);
    if own.is_none() && FILE_ICONS.load(Ordering::Relaxed) == SETI {
        let m = seti();
        let icon = lookup(&m.names, &m.ext, name).unwrap_or("default");
        if let Some(&(glyph, dark, light)) = m.icons.get(icon) {
            // VS Code draws this font at 150% of the text, from the left edge of the 16 px box.
            let em = size * 19.5 / 16.0;
            let r = Rect::from_center_size(c + vec2((em - size) / 2.0, 0.0), vec2(em, em));
            let color = if p.ctx().style().visuals.dark_mode { dark } else { light };
            draw(p, r, format!("seti:{icon}"), color, |px| rasterize_glyph(SETI_TTF, glyph, px));
        }
        return;
    }
    let m = file_icon_map();
    let icon = own.unwrap_or_else(|| file_icon_name(name));
    if let Some(b) = m.bytes.get(icon).or_else(|| m.bytes.get("file")) {
        draw(p, rect, icon.to_string(), Color32::WHITE, |px| rasterize_svg(b, px));
    }
}

/// Paints a folder's icon (open or closed) centred on `c`.
pub fn folder_icon(p: &Painter, c: Pos2, name: &str, open: bool, size: f32) {
    if !folders_have_icons() {
        return;
    }
    let m = file_icon_map();
    let lower = name.to_lowercase();
    let icon = if open { m.dirs_open.get(lower.as_str()).copied().unwrap_or("folder-open") } else { m.dirs.get(lower.as_str()).copied().unwrap_or("folder") };
    if let Some(b) = m.bytes.get(icon) {
        draw(p, Rect::from_center_size(c, vec2(size, size)), icon.to_string(), Color32::WHITE, |px| rasterize_svg(b, px));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ui_icon_has_a_glyph() {
        for i in (0..=Icon::Keyboard as u8).map(|i| unsafe { std::mem::transmute::<u8, Icon>(i) }) {
            let c = codicon_char(codicon(i)).unwrap_or_else(|| panic!("{i:?} has no Codicon"));
            assert!(rasterize_glyph(CODICON_TTF, c, 16).is_some_and(|g| g.pixels.iter().any(|p| p.a() > 100)), "{i:?} is blank");
        }
    }

    #[test]
    fn file_icons_by_name_then_extension() {
        let of = |n: &str| lookup(&seti().names, &seti().ext, n);
        assert_eq!(of("main.rs"), Some("rust"));
        assert_eq!(of("Dockerfile"), Some("docker"));
        assert_eq!(of("a.test.ts"), Some("typescript_1"));
        assert_eq!(of("nothing.zzz"), None);
        assert!(seti().icons.values().all(|(c, ..)| rasterize_glyph(SETI_TTF, *c, 20).is_some()));
    }
}
