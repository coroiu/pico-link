//! The synthetic covers of the design language mockups (no real artwork),
//! ported from `design_language_mock.py`: `dusk`, `kiln` and the bright
//! `paper`. Square RGB888, supersampled 4x4, deterministic.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    Dusk,
    Kiln,
    Paper,
}

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    core::array::from_fn(|c| a[c] * (1.0 - t) + b[c] * t)
}

fn disc(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> bool {
    (x - cx) * (x - cx) + (y - cy) * (y - cy) < r * r
}

fn dusk(x: f32, y: f32) -> [f32; 3] {
    const STOPS: [(f32, [f32; 3]); 4] =
        [(0.0, [20.0, 16.0, 58.0]), (0.34, [96.0, 30.0, 110.0]), (0.52, [224.0, 72.0, 96.0]), (0.63, [255.0, 158.0, 72.0])];
    const DEEP: [f32; 3] = [14.0, 26.0, 54.0];
    if y > 0.63 {
        let d = (y - 0.63) / 0.37;
        let glint = (x - 0.5).abs() < 0.2 * (1.0 - d * 0.7) && (d * 14.0).floor() as i32 % 2 == 0;
        return if glint {
            let (near, far) = (1.0 - d * 0.7, d * 0.7);
            core::array::from_fn(|c| [255.0, 170.0, 110.0][c] * near + DEEP[c] * far)
        } else {
            lerp(DEEP, [6.0, 10.0, 24.0], d)
        };
    }
    if disc(x, y, 0.5, 0.5, 0.19) {
        return [255.0, 232.0, 176.0];
    }
    let mut colour = [0.0; 3];
    for pair in STOPS.windows(2) {
        let ((p0, c0), (p1, c1)) = (pair[0], pair[1]);
        if y >= p0 {
            colour = lerp(c0, c1, ((y - p0) / (p1 - p0)).clamp(0.0, 1.0));
        }
    }
    colour
}

fn kiln(x: f32, y: f32) -> [f32; 3] {
    if disc(x, y, 0.34, 0.66, 0.21) {
        [44.0, 26.0, 34.0]
    } else if disc(x, y, 0.62, 0.40, 0.30) {
        [240.0, 222.0, 190.0]
    } else {
        [188.0, 78.0, 44.0]
    }
}

fn paper(x: f32, y: f32) -> [f32; 3] {
    if disc(x, y, 0.74, 0.72, 0.15) {
        return [214.0, 52.0, 40.0];
    }
    let bars = [(0.08, 0.78), (0.08, 0.52), (0.08, 0.66)];
    let on_bar = bars.iter().enumerate().any(|(i, &(x0, x1))| (y - (0.16 + 0.1 * i as f32)).abs() < 0.03 && x > x0 && x < x1);
    if on_bar {
        [22.0, 22.0, 26.0]
    } else {
        [230.0, 226.0, 214.0]
    }
}

/// `side` x `side` pixels of `cover`, 3 bytes each.
#[must_use]
pub fn square(cover: Cover, side: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let shade = match cover {
        Cover::Dusk => dusk,
        Cover::Kiln => kiln,
        Cover::Paper => paper,
    };
    let full = (side * SS) as f32;
    let mut out = Vec::with_capacity((side * side * 3) as usize);
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0.0f32; 3];
            for sy in 0..SS {
                for sx in 0..SS {
                    let c = shade((x * SS + sx) as f32 / full, (y * SS + sy) as f32 / full);
                    for (s, v) in sum.iter_mut().zip(c) {
                        *s += v;
                    }
                }
            }
            out.extend(sum.map(|s| (s / (SS * SS) as f32).round().clamp(0.0, 255.0) as u8));
        }
    }
    out
}

/// The cover as the whole `w` x `h` panel's art: the square image centred and
/// the sides a half-bright stretch of its edge columns, as the helper
/// composes the 320x240 face.
#[must_use]
pub fn panel(cover: Cover, w: u32, h: u32) -> Vec<u8> {
    let side = w.min(h);
    let img = square(cover, side);
    let left = (w - side) / 2;
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let inside = x >= left && x < left + side;
            let from = x.saturating_sub(left).min(side - 1);
            let at = ((y.min(side - 1) * side + from) * 3) as usize;
            out.extend(img[at..at + 3].iter().map(|&v| if inside { v } else { v / 2 }));
        }
    }
    out
}
