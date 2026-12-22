//! Images that go along with a message: pasted, dropped or chosen. Each one is made to fit what
//! the services take and copied to the chat's own folder, so the conversation still has it when
//! the original is gone.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Side and size every service takes.
const SIDE: u32 = 2000;
const BYTES: usize = 3_500_000;
const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);
pub const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

pub fn is_image(p: &Path) -> bool {
    p.extension().is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// What a file of the chat's folder is.
pub fn media(p: &Path) -> &'static str {
    if p.extension().is_some_and(|e| e == "png") {
        "image/png"
    } else {
        "image/jpeg"
    }
}

fn encode(img: &image::DynamicImage) -> Option<(Vec<u8>, &'static str)> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    if out.get_ref().len() <= BYTES {
        return Some((out.into_inner(), "png"));
    }
    let mut out = Cursor::new(Vec::new());
    let quality = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
    img.to_rgb8().write_with_encoder(quality).ok()?;
    (out.get_ref().len() <= BYTES).then(|| (out.into_inner(), "jpg"))
}

fn fit(img: image::DynamicImage) -> image::DynamicImage {
    if img.width().max(img.height()) > SIDE {
        img.resize(SIDE, SIDE, image::imageops::FilterType::Triangle)
    } else {
        img
    }
}

fn keep(dir: &Path, bytes: &[u8], ext: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    let path = dir.join(format!("{:016x}.{ext}", h.finish()));
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

fn prepare(dir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let mut r = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let format = r.format()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(20_000), Some(20_000), Some(512 * 1024 * 1024));
    r.limits(limits);
    let img = r.decode().ok()?;
    let same = img.width().max(img.height()) <= SIDE && bytes.len() <= BYTES;
    match format {
        image::ImageFormat::Png if same => keep(dir, bytes, "png"),
        image::ImageFormat::Jpeg if same => keep(dir, bytes, "jpg"),
        _ => encode(&fit(img)).and_then(|(b, ext)| keep(dir, &b, ext)),
    }
}

pub fn from_file(dir: &Path, p: &Path) -> Option<PathBuf> {
    if std::fs::metadata(p).ok()?.len() > 100 * 1024 * 1024 {
        return None;
    }
    prepare(dir, &std::fs::read(p).ok()?)
}

/// The image copied, or the image files copied in the file manager.
pub fn from_clipboard(dir: &Path) -> Vec<PathBuf> {
    let Ok(mut c) = arboard::Clipboard::new() else { return Vec::new() };
    if let Ok(files) = c.get().file_list() {
        let found: Vec<PathBuf> = files.iter().filter(|f| is_image(f)).filter_map(|f| from_file(dir, f)).collect();
        if !found.is_empty() {
            return found;
        }
    }
    let Ok(i) = c.get_image() else { return Vec::new() };
    let Some(img) = image::RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned()) else { return Vec::new() };
    encode(&fit(img.into())).and_then(|(b, ext)| keep(dir, &b, ext)).into_iter().collect()
}

/// Lets go of copies nobody looked at for a month.
pub fn clean(dir: &Path) {
    let old = |p: &Path| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > KEPT));
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| is_image(&e.path()) && old(&e.path())) {
        let _ = std::fs::remove_file(e.path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_images_are_made_to_fit_and_others_stay_as_they_are() {
        let dir = std::env::temp_dir().join(format!("rustide-images-{}", std::process::id()));
        let png = |w, h| {
            let mut o = Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 255])).write_to(&mut o, image::ImageFormat::Png).unwrap();
            o.into_inner()
        };
        let small = png(30, 20);
        let p = prepare(&dir, &small).unwrap();
        assert_eq!((std::fs::read(&p).unwrap(), media(&p)), (small, "image/png"));
        let p = prepare(&dir, &png(4000, 100)).unwrap();
        assert_eq!(image::image_dimensions(&p).unwrap(), (2000, 50));
        assert!(prepare(&dir, b"texto").is_none());
        clean(&dir);
        assert!(p.is_file(), "new ones stay");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
