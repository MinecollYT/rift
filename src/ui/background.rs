//! Background picture (Settings > Appearance > Window background > Image).
//!
//! The chosen file is copied into the config folder, so the original can be
//! moved or deleted. What the window draws is a screen-sized, blurred
//! version cached as [`CACHE_FILE`] next to it: at startup only that small
//! PNG is decoded, never the original. Everything here is blocking work and
//! runs on a background thread.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::{Context as _, bail};
use gpui::RenderImage;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ImageFormat, ImageReader, RgbaImage};
use rust_i18n::t;

/// The blurred, screen-sized picture the window draws (not a secret).
pub const CACHE_FILE: &str = "background-cache.png";
/// Prefix of the picture's copy in the config folder.
const COPY_PREFIX: &str = "background-image-";

/// Copies the picture at `src` into `dir` and returns the copy's file name
/// (for `Settings::background_image`). Fails unless it decodes as PNG,
/// JPEG or WebP. Earlier copies and the cache are removed.
pub fn import(src: &Path, dir: &Path) -> anyhow::Result<String> {
    let reader = ImageReader::open(src)?.with_guessed_format()?;
    let ext = match reader.format() {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Jpeg) => "jpg",
        Some(ImageFormat::WebP) => "webp",
        _ => bail!("{}", t!("settings.background.unsupported")),
    };
    reader.decode()?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let name = format!("{COPY_PREFIX}{stamp}.{ext}");
    fs::create_dir_all(dir)?;
    fs::copy(src, dir.join(&name)).context("copy into the config folder")?;
    remove_except(dir, Some(&name));
    Ok(name)
}

/// Deletes the picture's copy and the cache.
pub fn remove(dir: &Path) {
    remove_except(dir, None);
}

fn remove_except(dir: &Path, keep: Option<&str>) {
    let _ = fs::remove_file(dir.join(CACHE_FILE));
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(COPY_PREFIX) && Some(name.as_ref()) != keep {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// `name` is a copy [`import`] made: a plain file name in the config folder.
/// `Settings::background_image` comes from a hand-editable `config.toml`, so a
/// path ("..\\x", "C:\\x") must never reach `dir.join`.
fn is_copy_name(name: &str) -> bool {
    name.starts_with(COPY_PREFIX)
        && !name.contains(['/', '\\', ':'])
        && !name.contains("..")
}

/// The cached picture, if it exists and is not older than the copy `name`.
pub fn load_cache(dir: &Path, name: &str) -> Option<Arc<RenderImage>> {
    if !is_copy_name(name) {
        return None;
    }
    let cache = dir.join(CACHE_FILE);
    let modified = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    if modified(&cache)? < modified(&dir.join(name))? {
        return None;
    }
    let bytes = fs::read(&cache).ok()?;
    let img = image::load_from_memory_with_format(&bytes, ImageFormat::Png).ok()?;
    Some(render_image(img.into_rgba8()))
}

/// Scales the copy `name` down to cover `screen` (physical pixels), blurs it
/// by `blur` (0 to 100), writes the cache and returns the result.
pub fn build_cache(
    dir: &Path,
    name: &str,
    blur: u8,
    screen: (u32, u32),
) -> anyhow::Result<Arc<RenderImage>> {
    if !is_copy_name(name) {
        bail!("invalid background picture name");
    }
    let src = ImageReader::open(dir.join(name))?
        .with_guessed_format()?
        .decode()?
        .into_rgba8();
    let img = prepare(&src, blur, screen);
    let mut png = Vec::new();
    img.write_with_encoder(PngEncoder::new_with_quality(
        &mut png,
        CompressionType::Fast,
        FilterType::Adaptive,
    ))?;
    let tmp = dir.join(format!("{CACHE_FILE}.tmp"));
    fs::write(&tmp, &png)?;
    fs::rename(&tmp, dir.join(CACHE_FILE))?;
    Ok(render_image(img))
}

/// Scale to cover `screen`, then blur. A blurred picture holds no fine
/// detail, so it is kept smaller (the GPU scales it up smoothly): stronger
/// blur, smaller image, less to blur and to decode at startup.
fn prepare(src: &RgbaImage, blur: u8, screen: (u32, u32)) -> RgbaImage {
    let (sw, sh) = (screen.0.max(1) as f32, screen.1.max(1) as f32);
    let (iw, ih) = (src.width().max(1) as f32, src.height().max(1) as f32);
    let cover = (sw / iw).max(sh / ih).min(1.0);
    let blur = f32::from(blur.min(100)) / 100.;
    let shrink = 1.0 / (1.0 + 4.0 * blur);
    let scale = cover * shrink;
    let (w, h) = (
        ((iw * scale).round() as u32).max(1),
        ((ih * scale).round() as u32).max(1),
    );
    let mut img = if (w, h) == src.dimensions() {
        src.clone()
    } else {
        image::imageops::thumbnail(src, w, h)
    };
    // Up to 3 % of the screen's longer side, in the shrunk image's pixels.
    let radius = (blur * 0.03 * sw.max(sh) * shrink).round() as u32;
    box_blur(&mut img, radius);
    img
}

/// Three passes of a box blur in each direction, close to a Gaussian.
/// Linear in the pixel count whatever the radius.
fn box_blur(img: &mut RgbaImage, radius: u32) {
    if radius == 0 {
        return;
    }
    let (w, h) = (img.width() as usize, img.height() as usize);
    let r = radius as usize;
    let buf: &mut [u8] = img;
    let mut tmp = vec![0u8; w.max(h) * 4];
    for _ in 0..3 {
        for y in 0..h {
            blur_line(buf, y * w * 4, 4, w, r, &mut tmp);
        }
        for x in 0..w {
            blur_line(buf, x * 4, w * 4, h, r, &mut tmp);
        }
    }
}

/// Box blur of `len` pixels starting at `start`, `stride` bytes apart.
/// Edges repeat the outermost pixel.
fn blur_line(buf: &mut [u8], start: usize, stride: usize, len: usize, r: usize, tmp: &mut [u8]) {
    let px = |i: isize| start + (i.clamp(0, len as isize - 1) as usize) * stride;
    let win = (2 * r + 1) as u32;
    let mut sum = [0u32; 4];
    for i in -(r as isize)..=(r as isize) {
        let p = px(i);
        for c in 0..4 {
            sum[c] += u32::from(buf[p + c]);
        }
    }
    for i in 0..len {
        for c in 0..4 {
            tmp[i * 4 + c] = ((sum[c] + win / 2) / win) as u8;
        }
        let (add, sub) = (px(i as isize + r as isize + 1), px(i as isize - r as isize));
        for c in 0..4 {
            sum[c] = sum[c] + u32::from(buf[add + c]) - u32::from(buf[sub + c]);
        }
    }
    for i in 0..len {
        let p = start + i * stride;
        buf[p..p + 4].copy_from_slice(&tmp[i * 4..i * 4 + 4]);
    }
}

/// GPUI draws BGRA.
fn render_image(mut img: RgbaImage) -> Arc<RenderImage> {
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use tempfile::TempDir;

    #[test]
    fn blur_keeps_flat_color_and_softens_edges() {
        let mut img = RgbaImage::from_pixel(40, 10, Rgba([10, 20, 30, 255]));
        box_blur(&mut img, 4);
        assert!(img.pixels().all(|p| p.0 == [10, 20, 30, 255]));

        let mut img = RgbaImage::from_fn(40, 1, |x, _| {
            if x < 20 {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255, 255, 255, 255])
            }
        });
        box_blur(&mut img, 3);
        let mid = img.get_pixel(20, 0).0[0];
        assert!(mid > 60 && mid < 200, "edge not softened: {mid}");
        assert_eq!(img.get_pixel(0, 0).0[0], 0);
        assert_eq!(img.get_pixel(39, 0).0[0], 255);
    }

    #[test]
    fn prepare_covers_the_screen_and_shrinks_when_blurred() {
        let src = RgbaImage::new(4000, 1000);
        // Sharp: scaled so the height covers 1000 px, never upscaled.
        assert_eq!(prepare(&src, 0, (1920, 1080)).dimensions(), (4000, 1000));
        let small = RgbaImage::new(400, 300);
        assert_eq!(prepare(&small, 0, (1920, 1080)).dimensions(), (400, 300));
        let big = RgbaImage::new(3840, 2160);
        assert_eq!(prepare(&big, 0, (1920, 1080)).dimensions(), (1920, 1080));
        assert_eq!(prepare(&big, 100, (1920, 1080)).dimensions(), (384, 216));
    }

    #[test]
    fn import_copies_and_replaces_earlier_copies() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("pic.png");
        RgbaImage::from_pixel(8, 8, Rgba([200, 0, 0, 255]))
            .save(&src)
            .unwrap();
        let dir = tmp.path().join("cfg");
        let first = import(&src, &dir).unwrap();
        fs::write(dir.join(CACHE_FILE), b"old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = import(&src, &dir).unwrap();
        assert_ne!(first, second);
        assert!(!dir.join(&first).exists());
        assert!(dir.join(&second).is_file());
        assert!(!dir.join(CACHE_FILE).exists());

        let img = build_cache(&dir, &second, 0, (64, 64)).unwrap();
        assert_eq!(img.size(0).width.0, 8);
        assert!(load_cache(&dir, &second).is_some());

        remove(&dir);
        assert!(!dir.join(&second).exists());
        assert!(!dir.join(CACHE_FILE).exists());
    }

    #[test]
    fn only_copy_names_are_opened() {
        assert!(is_copy_name("background-image-1.png"));
        for bad in [
            "..\\..\\secret.png",
            "background-image-..\\..\\x.png",
            "background-image-1/../x.png",
            "C:\\Windows\\x.png",
            "background-image-C:x.png",
            "other.png",
        ] {
            assert!(!is_copy_name(bad), "{bad}");
        }
        let tmp = TempDir::new().unwrap();
        assert!(load_cache(tmp.path(), "..\\x.png").is_none());
        assert!(build_cache(tmp.path(), "..\\x.png", 0, (8, 8)).is_err());
    }

    #[test]
    fn import_rejects_other_files() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("notes.txt");
        fs::write(&src, "not a picture").unwrap();
        assert!(import(&src, tmp.path()).is_err());
    }
}
