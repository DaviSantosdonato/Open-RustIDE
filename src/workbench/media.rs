//! Logos and texts of extensions, read from disk or from the registry on background threads:
//! asking for one never waits, it shows up when it is ready.

use super::icons::{self, Icon};
use super::style;
use eframe::egui::{self, pos2, vec2, Color32, ColorImage, Painter, Rect, TextureHandle};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

const WORKERS: usize = 4;
/// Logos are drawn at 128 px at most; this keeps them sharp on dense screens.
const MAX_SIDE: u32 = 256;
const MAX_BYTES: u64 = 4 * 1024 * 1024;

enum Loaded {
    Image(ColorImage),
    Text(String),
    Nothing,
}

enum Entry {
    Loading,
    Image(TextureHandle),
    Text(Arc<str>),
    Nothing,
}

struct Job {
    source: String,
    image: bool,
    ctx: egui::Context,
}

struct Store {
    entries: HashMap<String, Entry>,
    jobs: Sender<Job>,
    done: Receiver<(String, Loaded)>,
}

thread_local! {
    static STORE: RefCell<Option<Store>> = const { RefCell::new(None) };
}

fn start() -> Store {
    let (jobs, rx) = channel::<Job>();
    let (tx, done) = channel();
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..WORKERS {
        let (rx, tx) = (rx.clone(), tx.clone());
        std::thread::spawn(move || loop {
            let job = rx.lock().ok().and_then(|r| r.recv().ok());
            let Some(j) = job else { return };
            let out = load(&j.source, j.image).unwrap_or(Loaded::Nothing);
            if tx.send((j.source, out)).is_err() {
                return;
            }
            j.ctx.request_repaint();
        });
    }
    Store { entries: HashMap::new(), jobs, done }
}

fn load(source: &str, image: bool) -> Option<Loaded> {
    use std::io::Read;
    let bytes = if source.starts_with("https://") {
        rustide_extensions::registry::fetch(source, MAX_BYTES).ok()?
    } else {
        let mut v = Vec::new();
        std::fs::File::open(source).ok()?.take(MAX_BYTES).read_to_end(&mut v).ok()?;
        v
    };
    if image {
        decode(&bytes).map(Loaded::Image)
    } else {
        Some(Loaded::Text(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_lowercase();
    if head.contains("<svg") {
        return icons::rasterize_svg(bytes, MAX_SIDE);
    }
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    // The file may come from anyone: no huge pictures from a small file.
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(4096), Some(4096), Some(96 * 1024 * 1024));
    r.limits(limits);
    let img = r.decode().ok()?;
    let img = if img.width().max(img.height()) > MAX_SIDE { img.thumbnail(MAX_SIDE, MAX_SIDE) } else { img };
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], &rgba))
}

/// Runs `f` with what is known of `source`, asking for it the first time.
fn with<R>(ctx: &egui::Context, source: &str, image: bool, f: impl FnOnce(&Entry) -> R) -> R {
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.get_or_insert_with(start);
        while let Ok((k, l)) = s.done.try_recv() {
            let e = match l {
                Loaded::Image(i) => {
                    let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
                    Entry::Image(ctx.load_texture(&k, i, opts))
                }
                Loaded::Text(t) => Entry::Text(t.into()),
                Loaded::Nothing => Entry::Nothing,
            };
            s.entries.insert(k, e);
        }
        if !s.entries.contains_key(source) {
            let _ = s.jobs.send(Job { source: source.into(), image, ctx: ctx.clone() });
            s.entries.insert(source.into(), Entry::Loading);
        }
        f(&s.entries[source])
    })
}

/// A text by its path or address: `None` while it loads, empty when there is none.
pub fn text(ctx: &egui::Context, source: &str) -> Option<Arc<str>> {
    with(ctx, source, false, |e| match e {
        Entry::Loading => None,
        Entry::Text(t) => Some(t.clone()),
        _ => Some("".into()),
    })
}

/// A picture kept in its shape inside `r`, from its left. False when there is none to show.
pub fn picture(p: &Painter, r: Rect, source: &str) -> bool {
    with(p.ctx(), source, true, |e| match e {
        Entry::Image(t) => {
            let size = t.size_vec2();
            let k = (r.width() / size.x).min(r.height() / size.y).min(1.0);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.image(t.id(), Rect::from_center_size(r.center(), size * k), uv, Color32::WHITE);
            true
        }
        Entry::Loading => true,
        _ => false,
    })
}

/// An extension's logo, or the common one when it has none.
pub fn logo(p: &Painter, r: Rect, source: Option<&str>) {
    let drawn = source.is_some_and(|s| {
        with(p.ctx(), s, true, |e| match e {
            Entry::Image(t) => {
                // Whole picture inside the box, keeping its shape.
                let size = t.size_vec2();
                let k = (r.width() / size.x).min(r.height() / size.y);
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                p.image(t.id(), Rect::from_center_size(r.center(), size * k), uv, Color32::WHITE);
                true
            }
            Entry::Loading => true,
            _ => false,
        })
    });
    if !drawn {
        let pal = style::of(p.ctx());
        p.rect_filled(r, style::RADIUS_SMALL, pal.surface);
        icons::paint(p, Rect::from_center_size(r.center(), vec2(r.width() * 0.6, r.height() * 0.6)), Icon::Extensions, pal.desc);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_png_and_svg_and_refuses_the_rest() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(600, 300, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert_eq!(super::decode(png.get_ref()).unwrap().size, [256, 128]);
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
        assert_eq!(super::decode(svg).unwrap().size, [256, 256]);
        assert!(super::decode(b"not a picture").is_none());
    }
}
