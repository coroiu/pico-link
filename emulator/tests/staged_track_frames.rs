//! Bead cd5x: the frame sequence across a staged track change on the album
//! faces. Always asserts the sequence shape; with `STAGED_FRAMES_DIR` set it
//! also writes 3x PNGs (for zoomed inspection) of every step.

use pico_link_core::app::now_playing::{MSG_ART_BEGIN, MSG_ART_END, MSG_HELLO, MSG_TRACK, NP_PROTO, STAGE_SOFT};
use pico_link_core::render::art_layer::ArtPixels;
use pico_link_core::render::idle_view::IdleArt;
use pico_link_core::{App, NowPlayingSettings, ViewStyle};

fn msg(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![NP_PROTO, kind];
    v.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
    v.extend_from_slice(body);
    v
}

fn text(s: &str) -> Vec<u8> {
    let mut v = vec![u8::try_from(s.len()).unwrap()];
    v.extend_from_slice(s.as_bytes());
    v
}

fn track(id: u32, flags: u8, title: &str, artist: &str) -> Vec<u8> {
    let mut b = id.to_le_bytes().to_vec();
    b.push(flags);
    b.extend(text(title));
    b.extend(text(artist));
    msg(MSG_TRACK, &b)
}

/// A wash in a hue that differs per track so old and new art are obvious.
fn art(w: usize, h: usize, hue: u8) -> Vec<u8> {
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x * 255 / w, y * 255 / h)))
        .flat_map(|(x, y)| {
            let (a, b) = (x as u8, y as u8);
            match hue {
                0 => [a, 255 - b, 90],
                _ => [255 - a, 60, b],
            }
        })
        .collect()
}

fn send_art(app: &mut App, id: u32, xfer: u16, w: u16, h: u16) {
    app.with_now_playing(|np, now| {
        let mut b = id.to_le_bytes().to_vec();
        b.extend(xfer.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.push(1);
        np.put(&msg(MSG_ART_BEGIN, &b), now).unwrap();
        let total = usize::from(w) * usize::from(h) * 2;
        for i in 0..total.div_ceil(2048) {
            np.art_chunk(u16::try_from(i).unwrap(), (total - i * 2048).min(2048)).unwrap();
        }
        np.put(&msg(MSG_ART_END, &xfer.to_le_bytes()), now).unwrap();
    });
}

fn frame(app: &mut App, pixels: &[Vec<u8>; 2]) -> (Vec<u16>, bool) {
    let ready = app.with_now_playing(|np, _| np.ready_art());
    // The firmware offers the image only while core's own ready art names it.
    let hue = ready.map(|r| usize::from(r.track_id != 1));
    let art = ready.zip(hue).map(|(r, h)| IdleArt { pixels: ArtPixels::Rgb888(&pixels[h]), w: r.w, h: r.h, generation: r.hash });
    let out = app.render_with_art(art);
    let damaged = !out.damage.rects().is_empty();
    (out.as_raw_u16().to_vec(), damaged)
}

fn save(dir: &str, name: &str, w: u32, h: u32, px: &[u16]) {
    let img = image::RgbImage::from_fn(w * 3, h * 3, |x, y| {
        let p = px[((y / 3) * w + x / 3) as usize];
        let (r, g, b) = (u32::from(p >> 11) & 31, u32::from(p >> 5) & 63, u32::from(p) & 31);
        image::Rgb([(r * 255 / 31) as u8, (g * 255 / 63) as u8, (b * 255 / 31) as u8])
    });
    img.save(format!("{dir}/{name}.png")).unwrap();
}

#[test]
fn track_change_sequence_old_pair_then_new_pair_never_blank() {
    let dir = std::env::var("STAGED_FRAMES_DIR").ok();
    for (face, style) in [("cover", ViewStyle::Cover), ("split", ViewStyle::Split)] {
        for (pw, ph) in [(240u32, 240u32), (320, 240)] {
            let mut app = App::new(pw, ph);
            app.set_np_art_capable(true);
            app.set_panel_art666(false);
            app.set_now_playing_settings(NowPlayingSettings { style, ..NowPlayingSettings::default() });
            app.set_idle_view(true);
            let wanted = app.idle_art_wanted().unwrap();
            let (aw, ah) = (usize::from(wanted.w), usize::from(wanted.h));
            let pixels = [art(aw, ah, 0), art(aw, ah, 1)];
            app.with_now_playing(|np, now| {
                let mut hello = 7u32.to_le_bytes().to_vec();
                hello.extend(text("Mac"));
                np.put(&msg(MSG_HELLO, &hello), now).unwrap();
                np.set_art_wanted(Some(wanted)).unwrap();
                np.put(&track(1, 1, "Everything In Its Right Place", "Radiohead"), now).unwrap();
            });
            send_art(&mut app, 1, 5, wanted.w, wanted.h);
            app.tick(1_000_000);
            let (f0, _) = frame(&mut app, &pixels);
            // TRACK 2 arrives: nothing may move.
            app.with_now_playing(|np, now| np.put(&track(2, 1, "Paranoid Android", "Radiohead"), now).unwrap());
            let (f1, d1) = frame(&mut app, &pixels);
            assert!(!d1 && f1 == f0, "{face} {pw}x{ph}: the staged frame differs from the old frame");
            // Art chunks arrive: still the old pair.
            app.tick(1_400_000);
            app.with_now_playing(|np, now| {
                let mut b = 2u32.to_le_bytes().to_vec();
                b.extend(6u16.to_le_bytes());
                b.extend(wanted.w.to_le_bytes());
                b.extend(wanted.h.to_le_bytes());
                b.push(1);
                np.put(&msg(MSG_ART_BEGIN, &b), now).unwrap();
                np.art_chunk(0, 2048).unwrap();
            });
            let (f2, d2) = frame(&mut app, &pixels);
            assert!(!d2 && f2 == f0, "{face} {pw}x{ph}: receive progress moved the glass");
            // The commit: one frame, new title and new art together.
            app.with_now_playing(|np, now| {
                let total = aw * ah * 2;
                for i in 1..total.div_ceil(2048) {
                    np.art_chunk(u16::try_from(i).unwrap(), (total - i * 2048).min(2048)).unwrap();
                }
                np.put(&msg(MSG_ART_END, &6u16.to_le_bytes()), now).unwrap();
            });
            let (f3, d3) = frame(&mut app, &pixels);
            assert!(d3 && f3 != f2, "{face} {pw}x{ph}: the swap painted nothing");
            let blank = f3[0];
            assert!(f3.iter().any(|&p| p != blank), "{face} {pw}x{ph}: blank frame");
            let (f4, d4) = frame(&mut app, &pixels);
            assert!(!d4 && f4 == f3, "{face} {pw}x{ph}: a second repaint after the swap");

            // Timeout path: track 3 with no art coming back.
            app.with_now_playing(|np, now| np.put(&track(3, 1, "Lucky", "Radiohead"), now).unwrap());
            let (g1, gd) = frame(&mut app, &pixels);
            assert!(!gd && g1 == f3);
            app.tick(1_400_000 + u64::try_from(STAGE_SOFT.as_micros()).unwrap());
            app.with_now_playing(|np, now| {
                np.touch(now);
                np.tick(now);
            });
            let (g2, gd2) = frame(&mut app, &pixels);
            assert!(gd2 && g2 != g1, "{face} {pw}x{ph}: timeout swap painted nothing");

            if let Some(dir) = &dir {
                std::fs::create_dir_all(dir).unwrap();
                for (name, f) in [("0-old", &f0), ("1-staged-title-arrived", &f1), ("2-receiving", &f2), ("3-committed-new", &f3), ("4-next-track-staged", &g1), ("5-timeout-no-art", &g2)] {
                    save(dir, &format!("{face}-{pw}x{ph}-{name}"), pw, ph, f);
                }
            }
        }
    }
}
