use image::{codecs::png::PngEncoder, imageops, ExtendedColorType, ImageEncoder, RgbaImage};

const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(img.as_raw(), img.width(), img.height(), ExtendedColorType::Rgba8)
        .map_err(|e| format!("تعذّر ترميز الأيقونة: {e}"))?;
    Ok(out)
}

/// Fit an image into a transparent square canvas (keeps proportions).
fn fit_square(img: &RgbaImage, size: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let scale = (size as f32 / w as f32).min(size as f32 / h as f32);
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let resized = imageops::resize(img, nw, nh, imageops::FilterType::Lanczos3);
    let mut canvas = RgbaImage::new(size, size);
    imageops::overlay(&mut canvas, &resized, ((size - nw) / 2) as i64, ((size - nh) / 2) as i64);
    canvas
}

/// Decode any supported image (png/jpg) and return a normalized 256x256 PNG.
pub fn normalize_icon(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|_| "تعذّر قراءة الأيقونة. استعمل صورة PNG أو JPG صالحة.".to_string())?
        .to_rgba8();
    encode_png(&fit_square(&img, 256))
}

/// Build a multi-size .ico (PNG-compressed entries) from a PNG/JPG.
pub fn to_ico(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|_| "تعذّر قراءة الأيقونة. استعمل صورة PNG أو JPG صالحة.".to_string())?
        .to_rgba8();
    let mut entries: Vec<(u32, Vec<u8>)> = Vec::new();
    for s in ICO_SIZES {
        entries.push((s, encode_png(&fit_square(&img, s))?));
    }
    let n = entries.len();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(n as u16).to_le_bytes());
    let mut offset = 6 + 16 * n as u32;
    for (s, data) in &entries {
        let dim = if *s >= 256 { 0u8 } else { *s as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in entries {
        out.extend_from_slice(&data);
    }
    Ok(out)
}

/// RGBA pixels of a PNG (for the window icon at runtime).
pub fn png_to_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [(r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0]
}

/// Signed distance to a rounded rectangle (negative inside).
fn rrect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) / 2.0;
    let cy = (y0 + y1) / 2.0;
    let hx = (x1 - x0) / 2.0 - r;
    let hy = (y1 - y0) / 2.0 - r;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let ox = dx.max(0.0);
    let oy = dy.max(0.0);
    (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0) - r
}

fn blend(dst: &mut [u8; 4], src: [f32; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    let da = dst[3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    for i in 0..3 {
        let d = dst[i] as f32;
        dst[i] = ((src[i] * a + d * da * (1.0 - a)) / out_a).round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round() as u8;
}

/// Default icon: a colored rounded square (color derived from the app name) with a white "window".
pub fn default_icon(name: &str) -> Result<Vec<u8>, String> {
    let hue = (crate::fnv1a(name) % 360) as f32;
    let top = hsv(hue, 0.65, 0.95);
    let bottom = hsv(hue + 25.0, 0.80, 0.70);
    let size = 256u32;
    let mut img = RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut px = [0u8; 4];
            // background tile
            let d = rrect(fx, fy, 8.0, 8.0, 248.0, 248.0, 54.0);
            let t = y as f32 / size as f32;
            let col = [
                top[0] + (bottom[0] - top[0]) * t,
                top[1] + (bottom[1] - top[1]) * t,
                top[2] + (bottom[2] - top[2]) * t,
            ];
            blend(&mut px, col, (0.5 - d).clamp(0.0, 1.0));
            // white window body
            let d = rrect(fx, fy, 52.0, 70.0, 204.0, 190.0, 16.0);
            blend(&mut px, [255.0, 255.0, 255.0], (0.5 - d).clamp(0.0, 1.0) * 0.95);
            // title bar
            let d_bar = rrect(fx, fy, 52.0, 70.0, 204.0, 104.0, 16.0);
            if fy < 104.0 {
                blend(&mut px, [bottom[0] * 0.8, bottom[1] * 0.8, bottom[2] * 0.8], (0.5 - d_bar).clamp(0.0, 1.0) * 0.55);
            }
            // content lines
            for (ly, lw) in [(128.0f32, 112.0f32), (150.0, 84.0), (172.0, 98.0)] {
                let d = rrect(fx, fy, 70.0, ly - 5.0, 70.0 + lw, ly + 5.0, 5.0);
                blend(&mut px, [top[0] * 0.9, top[1] * 0.9, top[2] * 0.9], (0.5 - d).clamp(0.0, 1.0) * 0.45);
            }
            img.put_pixel(x, y, image::Rgba(px));
        }
    }
    encode_png(&img)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    #[test]
    fn default_icon_is_a_256_png() {
        let png = default_icon("Carte Visite").unwrap();
        assert_eq!(&png[..8], &PNG_SIG);
        let (rgba, w, h) = png_to_rgba(&png).unwrap();
        assert_eq!((w, h), (256, 256));
        assert_eq!(rgba.len(), 256 * 256 * 4);
        // corner is transparent, center is opaque
        assert_eq!(rgba[3], 0);
        let center = ((128 * 256 + 128) * 4 + 3) as usize;
        assert_eq!(rgba[center], 255);
    }

    #[test]
    fn ico_has_all_sizes() {
        let png = default_icon("x").unwrap();
        let ico = to_ico(&png).unwrap();
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        let n = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        assert_eq!(n, ICO_SIZES.len());
        // first entry is 16x16, last is 256 (stored as 0)
        assert_eq!(ico[6], 16);
        assert_eq!(ico[6 + 16 * (n - 1)], 0);
        // every entry points to a PNG
        for i in 0..n {
            let e = 6 + 16 * i;
            let size = u32::from_le_bytes(ico[e + 8..e + 12].try_into().unwrap()) as usize;
            let off = u32::from_le_bytes(ico[e + 12..e + 16].try_into().unwrap()) as usize;
            assert_eq!(&ico[off..off + 8], &PNG_SIG);
            assert!(off + size <= ico.len());
        }
    }

    #[test]
    fn non_square_images_are_padded() {
        let mut wide = RgbaImage::new(400, 100);
        for p in wide.pixels_mut() {
            *p = image::Rgba([255, 0, 0, 255]);
        }
        let png = encode_png(&wide).unwrap();
        let norm = normalize_icon(&png).unwrap();
        let (rgba, w, h) = png_to_rgba(&norm).unwrap();
        assert_eq!((w, h), (256, 256));
        assert_eq!(rgba[3], 0); // top-left padding is transparent
        let mid = ((128 * 256 + 128) * 4) as usize;
        assert_eq!(&rgba[mid..mid + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(normalize_icon(b"not an image").is_err());
        assert!(to_ico(b"nope").is_err());
    }
}
