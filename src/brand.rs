//! The Open RustIDE mark, drawn from one geometry so the window icon, the title bar and the
//! exported icon files always match. Follows the Open World logo recipe (Open-Build
//! `brand/BRAND.md`): a cream rounded square, one dark symbol, one cyan detail, flat.
//!
//! Symbol: a crab with cyan eyes. Its outline is in `brand_crab.rs`.

use crate::brand_crab::OUTLINE;

/// Canvas the geometry is written in (the recipe's 512 px square).
pub const CANVAS: f32 = 512.0;
/// Corner radius of the square on the canvas (112 of 512, per the recipe).
pub const CORNER: f32 = 112.0;

pub const CREAM: [u8; 3] = [0xf9, 0xf8, 0xf4];
pub const INK: [u8; 3] = [0x1b, 0x1f, 0x27];
pub const CYAN: [u8; 3] = [0x00, 0xe5, 0xff];

/// The eyes: vertical segments with round caps, `EYE` wide.
const EYES: [[(f32, f32); 2]; 2] = [[(208.0, 261.8), (208.0, 283.0)], [(304.0, 261.8), (304.0, 283.0)]];
const EYE: f32 = 28.0;

fn dist_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let (wx, wy) = (p.0 - a.0, p.1 - a.1);
    let t = ((wx * vx + wy * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    let (dx, dy) = (wx - t * vx, wy - t * vy);
    (dx * dx + dy * dy).sqrt()
}

/// Signed distance to the rounded square (negative inside).
fn dist_to_square(p: (f32, f32)) -> f32 {
    let h = CANVAS / 2.0;
    let qx = (p.0 - h).abs() - (h - CORNER);
    let qy = (p.1 - h).abs() - (h - CORNER);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - CORNER
}

fn coverage(signed: f32, aa: f32) -> f32 {
    (0.5 - signed / aa).clamp(0.0, 1.0)
}

/// Signed distance to the crab's outline (negative inside).
fn dist_to_crab(p: (f32, f32)) -> f32 {
    let mut near = f32::MAX;
    let mut inside = false;
    let mut a = OUTLINE[OUTLINE.len() - 1];
    for &b in &OUTLINE {
        near = near.min(dist_to_segment(p, a, b));
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        a = b;
    }
    if inside {
        -near
    } else {
        near
    }
}

/// Renders the mark as straight (not premultiplied) RGBA, `size` × `size` pixels. Without
/// `back` there is no square: the crab alone, on nothing.
pub fn render(size: u32, back: Option<[u8; 3]>, ink: [u8; 3], eyes: [u8; 3]) -> Vec<u8> {
    let scale = CANVAS / size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let p = ((x as f32 + 0.5) * scale, (y as f32 + 0.5) * scale);
            let crab = coverage(dist_to_crab(p), scale);
            let eye = coverage(EYES.iter().map(|e| dist_to_segment(p, e[0], e[1])).fold(f32::MAX, f32::min) - EYE / 2.0, scale);
            let alpha = if back.is_some() { coverage(dist_to_square(p), scale) } else { crab };
            for i in 0..3 {
                let under = back.map_or(ink[i], |b| b[i]) as f32;
                let c = under + (ink[i] as f32 - under) * crab;
                out.push((c + (eyes[i] as f32 - c) * eye).round() as u8);
            }
            out.push((alpha * 255.0).round() as u8);
        }
    }
    out
}

/// The mark in its own colours.
pub fn icon_rgba(size: u32) -> Vec<u8> {
    render(size, Some(CREAM), INK, CYAN)
}

/// Writes `open-rustide.png` (512 px) and `open-rustide.ico` (16 to 256 px) into `dir`.
pub fn export(dir: &std::path::Path) -> Result<(), String> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    use image::ExtendedColorType;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    image::save_buffer(dir.join("open-rustide.png"), &icon_rgba(512), 512, 512, ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
    let frames = [16u32, 24, 32, 48, 64, 128, 256]
        .iter()
        .map(|&s| IcoFrame::as_png(&icon_rgba(s), s, s, ExtendedColorType::Rgba8).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let file = std::fs::File::create(dir.join("open-rustide.ico")).map_err(|e| e.to_string())?;
    IcoEncoder::new(file).encode_images(&frames).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    }

    #[test]
    fn a_dark_crab_with_cyan_eyes_on_a_cream_square() {
        let s = 64;
        let img = icon_rgba(s);
        assert_eq!(img.len(), (s * s * 4) as usize);
        assert_eq!(px(&img, s, 0, 0)[3], 0, "transparent corner");
        assert_eq!(px(&img, s, s - 1, s - 1)[3], 0);
        assert_eq!(px(&img, s, 26, 34), [CYAN[0], CYAN[1], CYAN[2], 255], "left eye");
        assert_eq!(px(&img, s, 38, 34), [CYAN[0], CYAN[1], CYAN[2], 255], "right eye");
        assert_eq!(px(&img, s, 32, 34), [INK[0], INK[1], INK[2], 255], "body");
        assert_eq!(px(&img, s, 32, 12), [CREAM[0], CREAM[1], CREAM[2], 255], "between the claws");
    }

    #[test]
    fn without_the_square_only_the_crab_shows() {
        let s = 64;
        let img = render(s, None, INK, CYAN);
        assert_eq!(px(&img, s, 32, 12)[3], 0);
        assert_eq!(px(&img, s, 32, 34), [INK[0], INK[1], INK[2], 255]);
    }

    /// The files in `assets/` are what `--export-icon` writes today.
    #[test]
    fn the_exported_icon_is_up_to_date() {
        let png = image::load_from_memory(include_bytes!("../assets/open-rustide.png")).unwrap().to_rgba8();
        assert_eq!((png.width(), png.height()), (512, 512));
        assert!(png.as_raw() == &icon_rgba(512), "run open-rustide --export-icon assets");
    }
}
