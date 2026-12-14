//! The idle view's level meter in Cover (bead `pico-link-3ij0`) and Split
//! (bead `pico-link-24wp.26.5`): when it is drawn, what repaints it, and that
//! LEVEL METER Off changes nothing.

use alloc::vec;
use alloc::vec::Vec;

use embedded_graphics::pixelcolor::{raw::RawU16, Rgb565};
use embedded_graphics::prelude::RawData;
use embedded_graphics::primitives::Rectangle;

use super::now_playing::{MSG_HELLO, MSG_STATE, MSG_TRACK, NP_PROTO};
use super::{App, Event, VolumeSource};
use crate::np_settings::{NowPlayingSettings, ViewStyle};
use crate::render::art_layer::{ArtPixels, ART_KEY};
use crate::render::idle_view::IdleArt;
use crate::render::theme;

const W: usize = 320;
const MS: u64 = 1000;

fn put(msg: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![NP_PROTO, msg];
    v.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
    v.extend_from_slice(body);
    v
}

/// `play`: 2 Playing, 3 Paused.
/// Cover, no meter, no status bar: the layout these scenes are about.
fn bare() -> NowPlayingSettings {
    NowPlayingSettings { style: ViewStyle::Cover, level_meter: false, status_bar: false, ..NowPlayingSettings::default() }
}

fn view(level_meter: bool, play: u8) -> App {
    view_on(320, ViewStyle::Cover, level_meter, play)
}

fn view_on(width: u32, style: ViewStyle, level_meter: bool, play: u8) -> App {
    let mut hello = 7u32.to_le_bytes().to_vec();
    hello.extend([3, b'M', b'a', b'c']);
    let mut track = 1u32.to_le_bytes().to_vec();
    track.extend([0, 1, b'T', 1, b'A']);
    let mut state = 1u32.to_le_bytes().to_vec();
    state.push(play);
    state.extend(1000u16.to_le_bytes());
    state.extend(1000u32.to_le_bytes());
    state.extend(200_000u32.to_le_bytes());
    let mut app = App::new(width, 240);
    app.set_now_playing_settings(NowPlayingSettings { style, level_meter, ..bare() });
    app.set_np_art_capable(true);
    app.with_now_playing(|np, now| {
        np.put(&put(MSG_HELLO, &hello), now).unwrap();
        np.put(&put(MSG_TRACK, &track), now).unwrap();
        np.put(&put(MSG_STATE, &state), now).unwrap();
    });
    app.set_idle_view(true);
    app
}

fn levels(app: &mut App, peak: u8) {
    app.handle_event(Event::LevelsChanged { peak_l: peak, peak_r: peak, rms_l: peak, rms_r: peak });
}

fn art_px() -> Vec<u16> {
    (0..W * 240).map(|i| u16::try_from(i % 0xFFF).unwrap() | 0x8410).collect()
}

fn render(app: &mut App, px: &[u16]) -> Rectangle {
    let art = IdleArt { pixels: ArtPixels::Rgb565(px), w: 320, h: 240, generation: 1 };
    app.render_with_art(Some(art)).damage.bounding()
}

fn bands(app: &mut App, px: &[u16]) -> Vec<(i32, u32)> {
    let art = IdleArt { pixels: ArtPixels::Rgb565(px), w: 320, h: 240, generation: 1 };
    app.render_with_art(Some(art)).damage.rects().iter().map(|&r| rows(r)).collect()
}

fn rows(r: Rectangle) -> (i32, u32) {
    (r.top_left.y, r.size.height)
}

fn raw(c: Rgb565) -> u16 {
    RawU16::from(c).into_inner()
}

/// Cover's meter rows and the first segment's column.
const TOP: usize = 165;
/// Cover's meter spans its progress track at 320: x 16, 288 wide.
const X: usize = 16;
const SPAN: u32 = 288;

fn green(v: u16) -> u16 {
    (v >> 5) & 0x3F
}

/// A lit segment: near-white ink, far brighter than an unlit one or the dark
/// ground of a black cover.
fn lit(v: u16) -> bool {
    green(v) >= 48
}

fn black() -> Vec<u16> {
    vec![0; W * 240]
}

/// The L rule's first segment is lit.
fn meter_drawn(app: &App) -> bool {
    lit(app.framebuffer_raw()[TOP * W + X])
}

#[test]
fn off_ignores_levels_and_keeps_the_progress_cadence() {
    let px = art_px();
    let mut plain = view(false, 2);
    let mut fed = view(false, 2);
    levels(&mut fed, 200);
    render(&mut plain, &px);
    render(&mut fed, &px);
    assert!(plain.framebuffer_raw() == fed.framebuffer_raw());
    assert_eq!(plain.next_redraw_at, fed.next_redraw_at);
    assert_eq!(fed.next_redraw_at.unwrap().as_micros(), 1000 * MS, "the next m:ss change, nothing sooner");
    fed.tick(50 * MS);
    levels(&mut fed, 90);
    assert_eq!(render(&mut fed, &px).size.height, 0, "levels never repaint the view");
}

#[test]
fn a_live_meter_repaints_only_its_nine_rows_and_only_when_a_segment_moves() {
    let px = black();
    let mut app = view(true, 2);
    levels(&mut app, 200);
    assert_eq!(rows(render(&mut app, &px)), (0, 240));
    assert!(meter_drawn(&app));
    assert_eq!(app.next_redraw_at.unwrap().as_micros(), 200 * MS, "wakes to take the meter down");

    // A different raw peak inside the same segment: nothing to blit.
    app.tick(MS);
    levels(&mut app, 205);
    assert_eq!(render(&mut app, &px).size.height, 0);

    app.tick(2 * MS);
    levels(&mut app, 255);
    assert_eq!(rows(render(&mut app, &px)), (165, 9));
    let cap = app.framebuffer_raw()[TOP * W + X + crate::render::meter::segment_span(30, SPAN).0 as usize];
    assert!(cap >> 11 >= 28 && green(cap) < 32, "clip cap is red: {cap:#06x}");
    assert!(lit(app.framebuffer_raw()[(TOP + 6) * W + X]), "R rule");

    // Coinciding with the m:ss change: two bands, nothing in between.
    app.tick(1001 * MS);
    levels(&mut app, 40);
    assert_eq!(bands(&mut app, &px), [(165, 9), (226, 3)]);
}

#[test]
fn the_meter_is_absent_when_stale_paused_muted_or_at_volume_zero() {
    let px = black();
    let mut stale = view(true, 2);
    levels(&mut stale, 200);
    render(&mut stale, &px);
    stale.tick(200 * MS);
    assert!(stale.dirty());
    assert_eq!(rows(render(&mut stale, &px)), (165, 9), "hiding costs one meter repaint");
    assert!(!meter_drawn(&stale));
    // The vanished rows are plain band, identical to a view that never had a reading.
    let mut never = view(true, 2);
    never.tick(200 * MS);
    render(&mut never, &px);
    assert!(never.framebuffer_raw()[165 * W..174 * W] == stale.framebuffer_raw()[165 * W..174 * W]);

    let mut paused = view(true, 3);
    levels(&mut paused, 200);
    render(&mut paused, &px);
    assert!(!meter_drawn(&paused));

    for (level, muted) in [(80, true), (0, false)] {
        let mut app = view(true, 2);
        app.on_volume_changed(level, muted, VolumeSource::Sink);
        levels(&mut app, 200);
        render(&mut app, &px);
        assert!(!meter_drawn(&app), "level {level} muted {muted}");
    }
}

#[test]
fn an_18_bit_panel_composes_the_art_under_the_meter_rows() {
    let px = art_px();
    let mut app = view(true, 2);
    app.set_panel_art666(true);
    levels(&mut app, 200);
    render(&mut app, &px);
    app.tick(MS);
    levels(&mut app, 255);
    let damage = render(&mut app, &px);
    assert_eq!(rows(damage), (165, 9));
    let (top, art_rows) = app.composed_rows().expect("an art layer");
    assert!(top <= 165 && top + art_rows >= 174, "meter rows go through the compositor");
    let fb = app.framebuffer_raw();
    assert_eq!(fb[TOP * W], ART_KEY, "margin is art");
    assert_eq!(fb[(TOP + 4) * W + 100], ART_KEY, "the gap rows between L and R are art");
    assert_ne!(fb[TOP * W + X], ART_KEY);
    let art = IdleArt { pixels: ArtPixels::Rgb565(&px), w: 320, h: 240, generation: 1 };
    let mut out = vec![0u8; 9 * W * 3];
    assert_eq!(app.compose_rows666(Some(art), 165, 9, &mut out), out.len());
    let source = (px[TOP * W] >> 11) << 3;
    assert!(u16::from(out[0]) < source * 3 / 4, "art under the meter is scrimmed: {} of {source}", out[0]);
}

/// What `main.c` puts on the glass for rows `y..y + h` of the last frame, as
/// three bytes per pixel: art rows through the 18-bit compositor, the rest
/// from the framebuffer.
fn blit(app: &App, px: &[u16], glass: &mut [u8], y: usize, h: usize) {
    let art = IdleArt { pixels: ArtPixels::Rgb565(px), w: 320, h: 240, generation: 1 };
    let (art_top, art_rows) = app.composed_rows().map_or((0, 0), |(t, n)| (t as usize, n as usize));
    for row in y..y + h {
        let out = &mut glass[row * W * 3..(row + 1) * W * 3];
        if (art_top..art_top + art_rows).contains(&row) {
            assert_eq!(app.compose_rows666(Some(art), u32::try_from(row).unwrap(), 1, out), out.len());
        } else {
            for (out, &p) in out.chunks_exact_mut(3).zip(&app.framebuffer_raw()[row * W..(row + 1) * W]) {
                let [hi, lo] = p.to_be_bytes();
                out.copy_from_slice(&[hi, lo, 0]);
            }
        }
    }
}

/// Blitting only each frame's damage bands leaves the glass bit-identical to a
/// full repaint of the same state, through level changes, dropouts and
/// progress ticks, with the art in the framebuffer and composed at blit time.
#[test]
fn partial_bands_compose_bit_identically_to_a_full_frame() {
    let px = art_px();
    for art666 in [false, true] {
        let mut app = view(true, 2);
        app.set_panel_art666(art666);
        let mut glass = vec![0u8; W * 240 * 3];
        let mut two_band_frames = 0;
        for step in 0..600u64 {
            app.tick(step * 50 * MS);
            if (step / 37) % 3 != 2 {
                levels(&mut app, u8::try_from(step * 97 % 256).unwrap());
            }
            let damage = bands(&mut app, &px);
            two_band_frames += usize::from(damage.len() == 2);
            for (top, height) in damage {
                blit(&app, &px, &mut glass, usize::try_from(top).unwrap(), height as usize);
            }
            let partial_fb = app.framebuffer_raw().to_vec();

            app.idle_view_keys = None;
            assert_eq!(bands(&mut app, &px), [(0, 240)]);
            assert!(partial_fb == app.framebuffer_raw(), "art666 {art666} step {step}: framebuffer");
            let mut full = vec![0u8; W * 240 * 3];
            blit(&app, &px, &mut full, 0, 240);
            assert!(glass == full, "art666 {art666} step {step}: glass");
        }
        assert!(two_band_frames > 0, "the run never exercised two bands");
    }
}

/// `(panel width, tile side, meter top)` with LEVEL METER On.
const SPLIT_FACES: [(u32, u16, usize); 2] = [(240, 136, 158), (320, 164, 186)];

fn split_render(app: &mut App, px: &[u16], side: u16) -> Rectangle {
    let n = usize::from(side) * usize::from(side);
    let art = IdleArt { pixels: ArtPixels::Rgb565(&px[..n]), w: side, h: side, generation: 1 };
    app.render_with_art(Some(art)).damage.bounding()
}

#[test]
fn a_split_meter_sits_under_the_tile_and_repaints_only_its_rows() {
    let px = art_px();
    for (w, side, top) in SPLIT_FACES {
        // Split's track: x 14, 28 px in from the right.
        let (x, span) = (14usize, w - 28);
        for art666 in [false, true] {
            let width = w as usize;
            let mut app = view_on(w, ViewStyle::Split, true, 2);
            app.set_panel_art666(art666);
            assert_eq!(app.idle_art_wanted().map(|a| (a.w, a.h)), Some((side, side)), "{w}");
            levels(&mut app, 200);
            assert_eq!(rows(split_render(&mut app, &px, side)), (0, 240));
            let at = |app: &App, x: usize, y: usize| app.framebuffer_raw()[y * width + x];
            assert!(lit(at(&app, x, top)), "{w}: L rule");
            assert!(lit(at(&app, x, top + 6)), "{w}: R rule");
            // Outside the segments is the field: keyed for an 18-bit panel,
            // composed into the framebuffer otherwise.
            for (px_x, px_y) in [(x - 1, top), (x + span as usize, top), (x, top + 4)] {
                assert_eq!(at(&app, px_x, px_y) == ART_KEY, art666, "{w}: field at {px_x},{px_y}");
                assert!(art666 || !lit(at(&app, px_x, px_y)), "{w}: no wider than the screen-wide meter");
            }
            assert_eq!(app.composed_rows(), art666.then_some((0, 240)), "{w}: every row goes through the compositor");

            let before = app.framebuffer_raw().to_vec();
            app.tick(2 * MS);
            levels(&mut app, 255);
            let damage = split_render(&mut app, &px, side);
            assert_eq!((rows(damage), damage.size.width), ((i32::try_from(top).unwrap(), 9), w), "{w}");
            assert!(before != app.framebuffer_raw(), "{w}");
            for (i, (b, n)) in before.iter().zip(app.framebuffer_raw()).enumerate() {
                assert!(b == n || (top..top + 9).contains(&(i / width)), "{w}: row {} changed outside the meter", i / width);
            }

            // Stale: the same nine rows go back to the bare field.
            app.tick(300 * MS);
            assert_eq!(rows(split_render(&mut app, &px, side)), (i32::try_from(top).unwrap(), 9), "{w}");
            let stale = app.framebuffer_raw().to_vec();
            app.idle_view_keys = None;
            split_render(&mut app, &px, side);
            assert!(stale == app.framebuffer_raw(), "{w}: same as a view repainted without the meter");
            // Keys read as bright, so only the composed frame can say.
            let meter_row = &stale[top * width + x..][..usize::from(side)];
            assert!(art666 || !meter_row.iter().any(|&p| lit(p)), "{w}");
        }
    }
}

#[test]
fn split_off_keeps_the_tile_and_ignores_levels() {
    let px = art_px();
    for (w, side, _) in SPLIT_FACES {
        let mut app = view_on(w, ViewStyle::Split, false, 2);
        assert_eq!(app.idle_art_wanted().map(|a| (a.w, a.h)), Some((side, side)), "{w}");
        split_render(&mut app, &px, side);
        app.tick(MS);
        levels(&mut app, 255);
        assert_eq!(split_render(&mut app, &px, side).size.height, 0, "{w}");
    }
}

/// What the glass holds after `main.c` sends rows `y..y + h` of the last
/// Split frame, three bytes per pixel.
fn split_blit(app: &App, art: IdleArt<'_>, glass: &mut [u8], y: usize, h: usize) {
    let width = app.framebuffer.width() as usize;
    for row in y..y + h {
        let out = &mut glass[row * width * 3..(row + 1) * width * 3];
        let composed = app.composed_rows().is_some_and(|(t, n)| (t as usize..(t + n) as usize).contains(&row));
        if composed {
            assert_eq!(app.compose_rows666(Some(art), u32::try_from(row).unwrap(), 1, out), out.len());
        } else {
            for (out, &p) in out.chunks_exact_mut(3).zip(&app.framebuffer_raw()[row * width..(row + 1) * width]) {
                let [hi, lo] = p.to_be_bytes();
                out.copy_from_slice(&[hi, lo, 0]);
            }
        }
    }
}

fn tile_art(px: &[u16], side: u16, generation: u32) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb565(&px[..usize::from(side) * usize::from(side)]), w: side, h: side, generation }
}

#[test]
fn split_partial_bands_over_the_field_are_bit_identical_to_a_full_frame() {
    let px = art_px();
    for (w, side, _) in SPLIT_FACES {
        let width = w as usize;
        for art666 in [false, true] {
            let mut app = view_on(w, ViewStyle::Split, true, 2);
            app.set_panel_art666(art666);
            let art = tile_art(&px, side, 1);
            let mut glass = vec![0u8; width * 240 * 3];
            let (mut partial_frames, mut two_band_frames) = (0, 0);
            for step in 0..600u64 {
                app.tick(step * 50 * MS);
                if (step / 37) % 3 != 2 {
                    levels(&mut app, u8::try_from(step * 97 % 256).unwrap());
                }
                let damage: Vec<_> = app.render_with_art(Some(art)).damage.rects().iter().map(|&r| rows(r)).collect();
                partial_frames += usize::from(damage.iter().any(|&(_, h)| h < 240));
                two_band_frames += usize::from(damage.len() == 2);
                for (top, height) in damage {
                    split_blit(&app, art, &mut glass, usize::try_from(top).unwrap(), height as usize);
                }
                let partial_fb = app.framebuffer_raw().to_vec();

                app.idle_view_keys = None;
                app.render_with_art(Some(art));
                assert!(partial_fb == app.framebuffer_raw(), "{w} art666 {art666} step {step}: framebuffer");
                let mut full = vec![0u8; width * 240 * 3];
                split_blit(&app, art, &mut full, 0, 240);
                assert!(glass == full, "{w} art666 {art666} step {step}: glass");
            }
            assert!(partial_frames > 100 && two_band_frames > 0, "{w}: {partial_frames} {two_band_frames}");
        }
    }
}

#[test]
fn the_field_lives_exactly_as_long_as_split_shows_its_image() {
    let px = art_px();
    for (w, side, _) in SPLIT_FACES {
        let width = w as usize;
        let mut app = view_on(w, ViewStyle::Split, true, 2);
        // Flat ground, so the only field there can be is Split's own.
        app.set_field_ground(false);
        let key = |app: &App| app.backdrop().field_key();

        // Loading: flat background, no field.
        app.render_with_art(None);
        assert_eq!((key(&app), app.framebuffer_raw()[100 * width + 2]), (None, raw(theme::BACKGROUND)), "{w}");

        // Arrival repaints everything.
        levels(&mut app, 40);
        let damage = app.render_with_art(Some(tile_art(&px, side, 1))).damage.bounding();
        assert_eq!(rows(damage), (0, 240), "{w}");
        let first = key(&app).expect("a field");
        assert_ne!(app.framebuffer_raw()[100 * width + 2], raw(theme::BACKGROUND), "{w}");

        // Same image: kept, nothing repainted.
        assert_eq!(app.render_with_art(Some(tile_art(&px, side, 1))).damage.bounding().size.height, 0, "{w}");
        assert_eq!(key(&app), Some(first));

        // A new image: rebuilt, whole panel.
        let damage = app.render_with_art(Some(tile_art(&px, side, 2))).damage.bounding();
        assert_eq!(rows(damage), (0, 240), "{w}");
        assert_ne!(key(&app), Some(first));

        // Withdrawn (a track change): the field goes with the tile.
        let damage = app.render_with_art(None).damage.bounding();
        assert_eq!((rows(damage), key(&app)), ((0, 240), None), "{w}");
        assert_eq!(app.framebuffer_raw()[100 * width + 2], raw(theme::BACKGROUND), "{w}");

        // Leaving the view and leaving Split drop it too.
        app.render_with_art(Some(tile_art(&px, side, 2)));
        app.set_idle_view(false);
        assert_eq!(key(&app), None);
        app.set_idle_view(true);
        app.render_with_art(Some(tile_art(&px, side, 2)));
        assert!(key(&app).is_some());
        app.set_now_playing_settings(NowPlayingSettings { style: ViewStyle::Cover, ..bare() });
        app.render_with_art(Some(tile_art(&px, side, 2)));
        assert_eq!(key(&app), None, "{w}");
    }
}

#[test]
fn a_paused_split_keeps_the_field() {
    let px = art_px();
    for (w, side, _) in SPLIT_FACES {
        let mut playing = view_on(w, ViewStyle::Split, true, 2);
        let mut paused = view_on(w, ViewStyle::Split, true, 3);
        playing.render_with_art(Some(tile_art(&px, side, 1)));
        paused.render_with_art(Some(tile_art(&px, side, 1)));
        let margin = |app: &App| (0..240).map(|y| app.framebuffer_raw()[y * w as usize..][..8].to_vec()).collect::<Vec<_>>();
        assert!(margin(&playing) == margin(&paused), "{w}");
    }
}
