//! Art pipeline: decode, centre-crop to square, scale to the exact size the
//! device asked for, compose the pillarbox with blurred ambient sides when the
//! face is wider than tall (320x240), and encode in the format the device asked
//! for.
//!
//! RGB888: bytes R, G, B per pixel, undithered (the device dithers).
//!
//! RGB565: dithered here; little-endian u16 per pixel, `r5 g6 b5` -- the device
//! memcpys chunks into a buffer it reads as `&[u16]` (`pl_ui_np_art_chunk`),
//! on a little-endian Cortex-M33, so wire LE == in-memory storage order.

use image::{imageops, imageops::FilterType, DynamicImage, RgbImage};

use crate::proto::ArtFormat;

#[derive(Debug)]
pub enum ImageError {
    Decode(String),
    BadSize,
}

fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Floyd-Steinberg error diffusion in linear light, quantising in sRGB space
/// to the 5/6/5 grid. Returns `w*h*2` bytes, little-endian.
#[must_use]
pub fn to_rgb565_dithered(img: &RgbImage) -> Vec<u8> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let lut: Vec<f32> = (0..=255u16).map(|v| srgb_to_lin(f32::from(v) / 255.0)).collect();
    // Linear working buffer with error carried in.
    let mut buf: Vec<[f32; 3]> = img.pixels().map(|p| [lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]]).collect();
    let levels = [31.0f32, 63.0, 31.0];
    let mut out = Vec::with_capacity(w * h * 2);
    for y in 0..h {
        for x in 0..w {
            let px = buf[y * w + x];
            let mut q = [0u16; 3];
            let mut err = [0f32; 3];
            for c in 0..3 {
                let s = lin_to_srgb(px[c]);
                let qi = (s * levels[c]).round().clamp(0.0, levels[c]);
                q[c] = qi as u16;
                err[c] = px[c].clamp(0.0, 1.0) - srgb_to_lin(qi / levels[c]);
            }
            let v = (q[0] << 11) | (q[1] << 5) | q[2];
            out.extend_from_slice(&v.to_le_bytes());
            let mut spread = |dx: isize, dy: usize, k: f32| {
                let nx = x as isize + dx;
                if nx < 0 || nx >= w as isize || y + dy >= h {
                    return;
                }
                let t = &mut buf[(y + dy) * w + nx as usize];
                for c in 0..3 {
                    t[c] += err[c] * k;
                }
            };
            spread(1, 0, 7.0 / 16.0);
            spread(-1, 1, 3.0 / 16.0);
            spread(0, 1, 5.0 / 16.0);
            spread(1, 1, 1.0 / 16.0);
        }
    }
    out
}

fn square_crop(img: &DynamicImage) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let s = w.min(h);
    img.crop_imm((w - s) / 2, (h - s) / 2, s, s)
}

/// Compose the exact `w x h` RGB frame (before dithering).
pub fn compose(src: &DynamicImage, w: u32, h: u32) -> Result<RgbImage, ImageError> {
    if w == 0 || h == 0 || src.width() == 0 || src.height() == 0 {
        return Err(ImageError::BadSize);
    }
    let sq = square_crop(src);
    let side = w.min(h);
    let art = sq.resize_exact(side, side, FilterType::Lanczos3).to_rgb8();
    if w == h {
        return Ok(art);
    }
    // Ambient fill: the same art stretched over the whole frame, heavily
    // blurred and darkened to half; the sharp art sits centred on top.
    let small = sq.resize_exact(w.div_ceil(4).max(1), h.div_ceil(4).max(1), FilterType::Triangle).to_rgb8();
    let blurred = imageops::blur(&small, 6.0);
    let mut bg = imageops::resize(&blurred, w, h, FilterType::Triangle);
    for p in bg.pixels_mut() {
        for c in &mut p.0 {
            *c /= 2;
        }
    }
    imageops::replace(&mut bg, &art, i64::from((w - side) / 2), i64::from((h - side) / 2));
    Ok(bg)
}

/// Full pipeline from encoded image bytes (PNG/JPEG) to the device payload.
pub fn render_art(encoded: &[u8], w: u16, h: u16, format: ArtFormat) -> Result<Vec<u8>, ImageError> {
    let src = image::load_from_memory(encoded).map_err(|e| ImageError::Decode(e.to_string()))?;
    let frame = compose(&src, u32::from(w), u32::from(h))?;
    Ok(match format {
        ArtFormat::Rgb565 => to_rgb565_dithered(&frame),
        ArtFormat::Rgb888 => frame.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_565(encoded: &[u8], w: u16, h: u16) -> Result<Vec<u8>, ImageError> {
        render_art(encoded, w, h, ArtFormat::Rgb565)
    }
    use image::{ImageFormat, Rgb};
    use std::io::Cursor;

    fn png(img: &RgbImage) -> Vec<u8> {
        let mut v = Vec::new();
        img.write_to(&mut Cursor::new(&mut v), ImageFormat::Png).unwrap();
        v
    }
    fn solid(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
        png(&RgbImage::from_pixel(w, h, Rgb(c)))
    }
    fn px(buf: &[u8], w: usize, x: usize, y: usize) -> u16 {
        let i = (y * w + x) * 2;
        u16::from_le_bytes([buf[i], buf[i + 1]])
    }
    fn gradient(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| Rgb([(x * 255 / (w - 1)) as u8, (y * 255 / (h - 1)) as u8, 128]))
    }
    fn fnv(b: &[u8]) -> u64 {
        b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &c| (h ^ u64::from(c)).wrapping_mul(0x0100_0000_01b3))
    }

    #[test]
    fn exact_sizes_for_every_style() {
        let src = png(&gradient(300, 200));
        for (w, h, bytes) in [(160u16, 160u16, 51_200usize), (240, 240, 115_200), (320, 240, 153_600)] {
            assert_eq!(render_565(&src, w, h).unwrap().len(), bytes, "{w}x{h}");
        }
    }

    #[test]
    fn white_and_black_are_exact() {
        let w = render_565(&solid(64, 64, [255; 3]), 160, 160).unwrap();
        assert!(w.chunks(2).all(|c| c == [0xFF, 0xFF]));
        let b = render_565(&solid(64, 64, [0; 3]), 160, 160).unwrap();
        assert!(b.iter().all(|&x| x == 0));
    }

    #[test]
    fn primaries_land_in_the_right_fields_little_endian() {
        let r = render_565(&solid(8, 8, [255, 0, 0]), 160, 160).unwrap();
        assert_eq!(px(&r, 160, 80, 80), 0xF800);
        assert_eq!(&r[..2], &[0x00, 0xF8], "LE byte order");
        let g = render_565(&solid(8, 8, [0, 255, 0]), 160, 160).unwrap();
        assert_eq!(px(&g, 160, 3, 3), 0x07E0);
        let b = render_565(&solid(8, 8, [0, 0, 255]), 160, 160).unwrap();
        assert_eq!(px(&b, 160, 3, 3), 0x001F);
    }

    #[test]
    fn dither_preserves_mean_in_linear_light() {
        // sRGB 100 is not on the 5-bit grid; error diffusion must keep the mean.
        let out = to_rgb565_dithered(&RgbImage::from_pixel(64, 64, Rgb([100, 100, 100])));
        let target = srgb_to_lin(100.0 / 255.0);
        let mut sum = 0.0f32;
        for c in out.chunks(2) {
            let v = u16::from_le_bytes([c[0], c[1]]);
            sum += srgb_to_lin(f32::from((v >> 11) & 31) / 31.0);
        }
        let mean = sum / 4096.0;
        assert!((mean - target).abs() < 0.01, "mean {mean} target {target}");
        // And it actually dithers: more than one distinct red level.
        let reds: std::collections::HashSet<u16> = out.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]]) >> 11).collect();
        assert!(reds.len() >= 2);
    }

    #[test]
    fn pillarbox_centre_is_art_sides_are_darkened_ambient() {
        // Left half red, right half blue square cover.
        let src = RgbImage::from_fn(240, 240, |x, _| if x < 120 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) });
        let out = render_565(&png(&src), 320, 240).unwrap();
        assert_eq!(out.len(), 153_600);
        assert_eq!(px(&out, 320, 41, 120) >> 11, 31, "art starts at x=40, full red");
        assert_eq!(px(&out, 320, 278, 120) & 31, 31, "art ends at x=279, full blue");
        // Side fill at x=2 is the (darkened, blurred) red edge: red present but at most half.
        let side = px(&out, 320, 2, 120);
        assert!((side >> 11) > 8 && (side >> 11) <= 16, "dim red, got {}", side >> 11);
        let side_r = px(&out, 320, 317, 120);
        assert!((side_r & 31) > 8 && (side_r & 31) <= 16);
    }

    #[test]
    fn non_square_source_is_centre_cropped() {
        // 300x100, red centre third.
        let src = RgbImage::from_fn(300, 100, |x, _| if (100..200).contains(&x) { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) });
        let out = render_565(&png(&src), 160, 160).unwrap();
        assert_eq!(px(&out, 160, 5, 5), 0xF800);
        assert_eq!(px(&out, 160, 154, 154), 0xF800);
    }

    #[test]
    fn golden_hash_of_gradient() {
        let out = render_565(&png(&gradient(64, 64)), 160, 160).unwrap();
        assert_eq!(fnv(&out), GOLDEN_GRADIENT_160, "pipeline output changed; update only if intentional");
    }

    #[test]
    fn rgb888_is_the_composed_frame_undithered() {
        // Off both quantisation grids: dithering of any kind would change it.
        let src = solid(64, 64, [101, 7, 203]);
        for (w, h) in [(160u16, 160u16), (240, 240), (320, 240)] {
            let out = render_art(&src, w, h, ArtFormat::Rgb888).unwrap();
            assert_eq!(out.len(), usize::from(w) * usize::from(h) * 3, "{w}x{h}");
        }
        let out = render_art(&src, 160, 160, ArtFormat::Rgb888).unwrap();
        assert!(out.chunks(3).all(|p| p == [101, 7, 203]), "R,G,B order, exact values");
        let grad = png(&gradient(300, 200));
        let frame = compose(&image::load_from_memory(&grad).unwrap(), 320, 240).unwrap();
        assert_eq!(render_art(&grad, 320, 240, ArtFormat::Rgb888).unwrap(), frame.into_raw());
    }

    #[test]
    fn bad_input() {
        assert!(matches!(render_565(b"not an image", 160, 160), Err(ImageError::Decode(_))));
        assert!(matches!(compose(&DynamicImage::ImageRgb8(RgbImage::new(4, 4)), 0, 10), Err(ImageError::BadSize)));
    }

    const GOLDEN_GRADIENT_160: u64 = 17609764664256104140;
}
