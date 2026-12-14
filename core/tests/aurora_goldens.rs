//! Goldens of the aurora saver through the REAL compose path (bead
//! `pico-link-sube.8`): `App::set_saver`, the band-by-band step render, then
//! `compose_565` in place (240x240, 565 panel) or `compose_rows666` with its
//! dither (320x240, 18-bit panel), accumulated exactly as the firmware blits
//! them. Committed under `aurora-screenshots/`, zoomed 3x. Regenerate with
//! `UPDATE_FIXTURES=1 cargo test -p pico-link-core --test aurora_goldens` and
//! inspect the PNGs ZOOMED before committing.

use std::path::Path;

use pico_link_core::render::aurora::AURORA_STEP_MS;
use pico_link_core::power::{DisplaySettings, SaverBright, SaverSpeed, ScreensaverMode, ScreensaverTimeout};
use pico_link_core::{App, NavIntent};

const ZOOM: u32 = 3;
const STEP_US: u64 = AURORA_STEP_MS as u64 * 1000;
const T_SECS: [u64; 4] = [0, 10, 60, 300];
const PANELS: [(u32, u32, bool, &str); 2] = [(240, 240, false, "240x240-565"), (320, 240, true, "320x240-666")];

fn name(sub: &str, t: u64) -> String {
    format!("{sub}/aurora_t{t:03}s.png")
}

/// Runs one saver session on a panel and returns the glass at each `T_SECS`.
fn session(w: u32, h: u32, art666: bool) -> Vec<image::RgbImage> {
    // 1x: the goldens predate the Speed setting and pin the original field clock.
    session_zoomed(w, h, art666, ZOOM, true, SaverSpeed::Slow)
}

/// [`session`] with the zoom chosen; `guard` also checks [`line_crease`] on the glass.
fn session_zoomed(w: u32, h: u32, art666: bool, zoom: u32, guard: bool, speed: SaverSpeed) -> Vec<image::RgbImage> {
    let mut app = App::new(w, h);
    app.set_display_settings(DisplaySettings { saver_speed: speed, ..DisplaySettings::default() });
    app.set_panel_art666(art666);
    let t0 = 1_000_000u64;
    app.tick(t0);
    app.set_saver(true);
    // The glass: 565 panels read the framebuffer; 18-bit panels are blitted band by band.
    let mut glass = vec![0u8; (w * h * 3) as usize];
    let blit = |app: &App, glass: &mut Vec<u8>, y: u32, rows: u32| {
        let (a, b) = ((y * w * 3) as usize, ((y + rows) * w * 3) as usize);
        assert_eq!(app.compose_rows666(None, y, rows, &mut glass[a..b]), b - a);
    };
    let first = app.render().damage.rects().len();
    assert_eq!(first, 1, "entry frame is whole-panel");
    if art666 {
        blit(&app, &mut glass, 0, h);
    }
    let mut out = Vec::new();
    let mut step = 0u64;
    for secs in T_SECS {
        let target = secs * 1000 / u64::from(AURORA_STEP_MS);
        while step < target {
            step += 1;
            app.tick(t0 + step * STEP_US);
            let bands: Vec<(u32, u32)> = app.render().damage.rects().iter().map(|r| (r.top_left.y as u32, r.size.height)).collect();
            if art666 {
                for (y, rows) in bands {
                    blit(&app, &mut glass, y, rows);
                }
            }
        }
        let mut img = image::RgbImage::new(w, h);
        if art666 {
            for (i, p) in img.pixels_mut().enumerate() {
                // Six bits in D7..D2: replicate the top two so white reads as white.
                let c = |k: usize| glass[i * 3 + k] | (glass[i * 3 + k] >> 6);
                *p = image::Rgb([c(0), c(1), c(2)]);
            }
        } else {
            let fb = app.render_with_art(None).as_raw_u16().to_vec();
            for (p, v) in img.pixels_mut().zip(fb) {
                let (r, g, b) = ((v >> 11) as u8, ((v >> 5) & 0x3F) as u8, (v & 0x1F) as u8);
                *p = image::Rgb([(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]);
            }
        }
        if guard {
            let worst = line_crease(&img);
            assert!(worst <= CREASE_LINE_MAX, "{w}x{h} t={secs}s: dithered line crease {worst:.2} > {CREASE_LINE_MAX}");
        }
        out.push(image::imageops::resize(&img, w * zoom, h * zoom, image::imageops::FilterType::Nearest));
    }
    out
}

/// Bead `pico-link-sube.13`: the coherent crease on the dithered glass, in 8-bit
/// luma units. For every line `c` and every 16 px segment along it, the mean of
/// `(Y[c+4] + Y[c-4] - 2 Y[c]) / 16` over the segment, worst over both axes.
/// Spline measures <= 0.81; bilinear sampling measured 1.10-1.81.
const CREASE_LINE_MAX: f64 = 1.0;

fn line_crease(img: &image::RgbImage) -> f64 {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let y: Vec<f64> = img.pixels().map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])).collect();
    let at = |x: usize, r: usize| y[r * w + x];
    let k = 4;
    let mut worst = 0.0f64;
    // Along x: second difference across columns, averaged over 16-row segments.
    for x in k..w - k {
        for seg in 0..h / 16 {
            let sum: f64 = (seg * 16..seg * 16 + 16).map(|r| at(x + k, r) + at(x - k, r) - 2.0 * at(x, r)).sum();
            worst = worst.max((sum / 256.0).abs());
        }
    }
    for r in k..h - k {
        for seg in 0..w / 16 {
            let sum: f64 = (seg * 16..seg * 16 + 16).map(|x| at(x, r + k) + at(x, r - k) - 2.0 * at(x, r)).sum();
            worst = worst.max((sum / 256.0).abs());
        }
    }
    worst
}

#[test]
fn committed_aurora_screenshots_match_a_fresh_render() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("aurora-screenshots");
    let update = std::env::var_os("UPDATE_FIXTURES").is_some();
    let mut mismatches = Vec::new();
    for (w, h, art666, sub) in PANELS {
        std::fs::create_dir_all(repo.join(sub)).unwrap();
        for (img, t) in session(w, h, art666).into_iter().zip(T_SECS) {
            let path = repo.join(name(sub, t));
            let mut fresh = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut fresh), image::ImageFormat::Png).unwrap();
            if update {
                std::fs::write(&path, &fresh).unwrap();
            } else if std::fs::read(&path).ok().as_deref() != Some(fresh.as_slice()) {
                mismatches.push(name(sub, t));
            }
        }
    }
    assert!(mismatches.is_empty(), "aurora goldens differ: {mismatches:?}; see the module doc to regenerate");
}

/// Settings > Screensaver with Aurora while disconnected and Dim while connected: every row visible
/// on a 666 panel. On a 565 panel (the 240x240 board) the stored Aurora shows as Dim and Speed is hidden.
fn settings_page(w: u32, h: u32) -> image::RgbImage {
    let mut app = App::new(w, h);
    // 240 is the 565 board (caps say so); the 320 golden keeps the default (Aurora available) because a
    // 666 caps call would leave key colour in this 565 framebuffer readback.
    if w == 240 {
        app.set_panel_art666(false);
    }
    app.set_display_settings(DisplaySettings {
        mode: ScreensaverMode::Aurora,
        connected_mode: ScreensaverMode::Dim,
        timeout: ScreensaverTimeout::Min1,
        saver_bright: SaverBright::default(),
        saver_speed: SaverSpeed::default(),
    });
    for intent in [NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select, NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Select] {
        app.handle_input(vec![intent]);
        app.render();
    }
    assert_eq!(app.current_screen_title(), "Screensaver");
    let fb = app.render_with_art(None).as_raw_u16().to_vec();
    let mut img = image::RgbImage::new(w, h);
    for (p, v) in img.pixels_mut().zip(fb) {
        let (r, g, b) = ((v >> 11) as u8, ((v >> 5) & 0x3F) as u8, (v & 0x1F) as u8);
        *p = image::Rgb([(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]);
    }
    image::imageops::resize(&img, w * ZOOM, h * ZOOM, image::imageops::FilterType::Nearest)
}

#[test]
fn committed_screensaver_settings_page_matches_a_fresh_render() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("aurora-screenshots");
    let update = std::env::var_os("UPDATE_FIXTURES").is_some();
    for (w, h) in [(240u32, 240u32), (320, 240)] {
        let path = repo.join(format!("settings_screensaver_{w}x{h}.png"));
        let mut fresh = Vec::new();
        settings_page(w, h).write_to(&mut std::io::Cursor::new(&mut fresh), image::ImageFormat::Png).unwrap();
        if update {
            std::fs::write(&path, &fresh).unwrap();
        } else {
            assert!(std::fs::read(&path).ok().as_deref() == Some(fresh.as_slice()), "{} differs; see the module doc to regenerate", path.display());
        }
    }
}
