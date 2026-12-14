//! The Cover transition through the App (bead `pico-link-u4vc.8`): when it
//! arms, how it ends, and what its frames hold.

use alloc::vec;
use alloc::vec::Vec;

use super::now_playing::{MSG_HELLO, MSG_STATE, MSG_TRACK, NP_PROTO};
use super::{App, XfadeArm, XfadeEnd};
use crate::input::NavIntent;
use crate::np_settings::{NowPlayingSettings, ViewStyle};
use crate::render::art_layer::{dither_row, ArtLayer, ArtPixels, ART_KEY, DITHER_SIDE};
use crate::render::backdrop::{is_key, Compositor, Resolve};
use crate::render::cover_xfade::{self, blend_row_ref, DURATION_US};
use crate::render::idle_view::IdleArt;

const H: u32 = 240;
const T0: u64 = 10_000_000;

fn put(msg: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![NP_PROTO, msg];
    v.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
    v.extend_from_slice(body);
    v
}

/// `play`: 2 Playing, 3 Paused.
fn set_state(app: &mut App, play: u8) {
    let mut state = 1u32.to_le_bytes().to_vec();
    state.push(play);
    state.extend(1000u16.to_le_bytes());
    state.extend(1000u32.to_le_bytes());
    state.extend(200_000u32.to_le_bytes());
    app.with_now_playing(|np, now| {
        np.put(&put(MSG_STATE, &state), now).unwrap();
    });
}

/// A Cover view on a `w`x240 18-bit panel with status bar and level meter (so
/// there is UI and lift over the art), slots installed, override as given.
fn cover_app(w: u32, on: bool) -> App {
    let mut hello = 7u32.to_le_bytes().to_vec();
    hello.extend([3, b'M', b'a', b'c']);
    let mut track = 1u32.to_le_bytes().to_vec();
    track.extend([0, 1, b'T', 1, b'A']);
    let mut app = App::new(w, H);
    app.set_now_playing_settings(NowPlayingSettings { style: ViewStyle::Cover, level_meter: true, status_bar: true, ..NowPlayingSettings::default() });
    app.set_np_art_capable(true);
    app.set_panel_art666(true);
    app.with_now_playing(|np, now| {
        np.put(&put(MSG_HELLO, &hello), now).unwrap();
        np.put(&put(MSG_TRACK, &track), now).unwrap();
    });
    set_state(&mut app, 2);
    app.set_idle_view(true);
    assert!(app.xfade_install(region(6 * w as usize * H as usize)));
    app.set_debug_xfade(on);
    app
}

fn region(len: usize) -> &'static mut [u8] {
    let words = vec![0u32; len / 4].leak();
    // SAFETY: u32 to u8 is always valid.
    unsafe { words.align_to_mut::<u8>().1 }
}

/// Image number `n`, Rgb888.
fn px(w: u32, n: u32) -> Vec<u8> {
    (0..w * H * 3).map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(n * 97) >> 11) as u8).collect()
}

fn art(px: &[u8], w: u32, generation: u32) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb888(px), w: w as u16, h: H as u16, generation }
}

fn show(app: &mut App, p: &[u8], w: u32, generation: u32) {
    let _ = app.render_with_art(Some(art(p, w, generation)));
}

/// Shows image 1, then image 2, running the preparations as C would, and
/// steps the first frame.
fn running(w: u32) -> (App, Vec<u8>, Vec<u8>) {
    let (a, b) = (px(w, 1), px(w, 2));
    let mut app = cover_app(w, true);
    show(&mut app, &a, w, 1);
    assert!(app.xfade_prepare(Some(art(&a, w, 1))));
    show(&mut app, &b, w, 2);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::Start));
    assert!(app.xfade_prepare(Some(art(&b, w, 2))));
    assert!(!app.xfade_due(), "no frame before the first step");
    assert!(app.xfade_step(T0));
    (app, a, b)
}

fn frame(app: &App, w: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * H * 3) as usize];
    // In the firmware's 8-row strips.
    for (i, strip) in out.chunks_mut(8 * 3 * w as usize).enumerate() {
        assert_eq!(app.compose_rows666_xfade(8 * i as u32, 8, strip), strip.len());
    }
    out
}

fn normal(app: &App, p: &[u8], w: u32, generation: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * H * 3) as usize];
    assert_eq!(app.compose_rows666(Some(art(p, w, generation)), 0, H, &mut out), out.len());
    out
}

/// The art-only wire frame of `p` in the placement on screen.
fn art_only(app: &App, p: &[u8], w: u32) -> Vec<u8> {
    let layer = ArtLayer::new(*app.art_placement().unwrap(), &art(p, w, 0)).unwrap();
    let mut out = vec![0u8; (w * H * 3) as usize];
    assert_eq!(layer.compose_rows666(&vec![ART_KEY; (w * H) as usize], w, 0, H, &mut out), out.len());
    out
}

#[test]
fn the_start_frame_is_the_normal_compose_of_the_old_cover_under_the_current_ui() {
    for w in [320, 240] {
        let (app, a, _) = running(w);
        let layer = ArtLayer::new(*app.art_placement().unwrap(), &art(&a, w, 1)).unwrap();
        let mut want = vec![0u8; (w * H * 3) as usize];
        let compositor = Compositor { backdrop: app.backdrop(), art: Some(layer), resolve: Resolve::Keys };
        assert_eq!(compositor.compose_rows666(app.framebuffer_raw(), w, 0, H, &mut want), want.len());
        assert!(frame(&app, w) == want, "w={w}");
    }
}

#[test]
fn the_end_frame_is_the_frame_that_follows_it() {
    for w in [320, 240] {
        let (mut app, _, b) = running(w);
        assert!(!app.xfade_step(T0 + u64::from(DURATION_US)));
        assert!(app.dirty());
        show(&mut app, &b, w, 2);
        let fb = app.framebuffer_raw();
        assert!(fb.contains(&ART_KEY) && fb.iter().any(|&v| !is_key(v)), "art and UI");
        let mut end = vec![0u8; (w * H * 3) as usize];
        assert_eq!(app.compose_rows666_xfade_final(0, H, &mut end), end.len());
        assert!(end == normal(&app, &b, w, 2), "w={w}");
    }
}

#[test]
fn a_mid_frame_is_the_blend_of_the_two_covers_under_the_same_ui() {
    for w in [320, 240] {
        let (mut app, a, b) = running(w);
        assert!(app.xfade_step(T0 + 100_000));
        // A repaint mid-transition keeps it running.
        show(&mut app, &b, w, 2);
        assert!(app.xfade_due());
        let got = frame(&app, w);
        let (old, new, ui_only) = (art_only(&app, &a, w), art_only(&app, &b, w), normal(&app, &b, w, 2));
        let p = cover_xfade::params(100_000, 0, 1);
        assert!(p.dxo > 0 && p.wn > 0 && p.wo > 0);
        let rw = 3 * w as usize;
        let fb = app.framebuffer_raw();
        for y in 0..H as usize {
            let pair = [&old[y * rw..][..rw], &new[y * rw..][..rw]].concat();
            let mut blend = vec![0u8; rw];
            blend_row_ref(&pair, w, &p, &mut blend);
            for x in 0..w as usize {
                let at = y * rw + 3 * x;
                let want = if fb[y * w as usize + x] == ART_KEY { &blend[3 * x..3 * x + 3] } else { &ui_only[at..at + 3] };
                assert_eq!(&got[at..at + 3], want, "w={w} x={x} y={y}");
            }
        }
    }
}

#[test]
fn off_never_arms() {
    let (a, b) = (px(320, 1), px(320, 2));
    let mut app = cover_app(320, false);
    for (p, g) in [(&a, 1), (&b, 2), (&a, 1)] {
        show(&mut app, p, 320, g);
        assert_eq!(app.xfade_armed(), None);
        assert!(!app.xfade_prepare(Some(art(p, 320, g))));
        assert!(!app.xfade_step(T0));
    }
    assert_eq!(app.xfade_info().last_reason, XfadeEnd::None);
}

#[test]
fn a_565_panel_never_arms() {
    let a = px(320, 1);
    let mut app = cover_app(320, true);
    app.set_panel_art666(false);
    show(&mut app, &a, 320, 1);
    assert_eq!(app.xfade_armed(), None);
}

/// [`cover_app`] in the Split view, and the tile's side.
fn split_app(w: u32, status_bar: bool) -> (App, u32) {
    let mut app = cover_app(w, true);
    app.set_now_playing_settings(NowPlayingSettings { style: ViewStyle::Split, level_meter: true, status_bar, ..NowPlayingSettings::default() });
    let side = u32::from(app.idle_art_wanted().unwrap().w);
    (app, side)
}

/// Every (panel width, status bar) Split tile.
const SPLITS: [(u32, bool); 4] = [(320, false), (320, true), (240, false), (240, true)];

/// Square tile image number `n`, Rgb888, bright enough to reach saturation.
fn tile_px(side: u32, n: u32) -> Vec<u8> {
    (0..side * side * 3).map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(n * 0x0400_0001) >> 23).min(255) as u8).collect()
}

fn tile_art(px: &[u8], side: u32, generation: u32) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb888(px), w: side as u16, h: side as u16, generation }
}

fn show_tile(app: &mut App, p: &[u8], side: u32, generation: u32) {
    let _ = app.render_with_art(Some(tile_art(p, side, generation)));
}

/// [`running`] for Split.
fn running_split(w: u32, status_bar: bool) -> (App, u32, Vec<u8>, Vec<u8>) {
    let (mut app, side) = split_app(w, status_bar);
    let (a, b) = (tile_px(side, 1), tile_px(side, 2));
    show_tile(&mut app, &a, side, 1);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::PrepOnly));
    assert!(app.xfade_prepare(Some(tile_art(&a, side, 1))));
    show_tile(&mut app, &b, side, 2);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::Start));
    assert!(app.xfade_prepare(Some(tile_art(&b, side, 2))));
    assert!(app.xfade_step(T0));
    (app, side, a, b)
}

/// The window of a transition frame, in the firmware's 8-row strips.
fn window(app: &App, last: bool) -> Vec<u8> {
    let p = *app.art_placement().unwrap();
    let ((_, y), (w, h)) = (p.top_left(), p.size());
    let mut out = vec![0u8; (w * h * 3) as usize];
    for (i, strip) in out.chunks_mut(8 * 3 * w as usize).enumerate() {
        let (at, rows) = (y + 8 * i as u32, strip.len() as u32 / (3 * w));
        let n = if last { app.compose_rows666_xfade_final(at, rows, strip) } else { app.compose_rows666_xfade(at, rows, strip) };
        assert_eq!(n, strip.len());
    }
    out
}

/// The tile's rect cut out of a whole frame.
fn cut(app: &App, frame: &[u8], w: u32) -> Vec<u8> {
    let p = *app.art_placement().unwrap();
    let ((x, y), (tw, th)) = (p.top_left(), p.size());
    let rows = frame.chunks_exact(3 * w as usize).skip(y as usize).take(th as usize);
    rows.flat_map(|row| row[3 * x as usize..3 * (x + tw) as usize].to_vec()).collect()
}

/// The normal compositor with `p` as the art, over what is on screen now.
fn compose_with(app: &App, p: &[u8], side: u32, w: u32) -> Vec<u8> {
    let layer = ArtLayer::new(*app.art_placement().unwrap(), &tile_art(p, side, 0)).unwrap();
    let mut out = vec![0u8; (w * H * 3) as usize];
    let compositor = Compositor { backdrop: app.backdrop(), art: Some(layer), resolve: Resolve::Keys };
    assert_eq!(compositor.compose_rows666(app.framebuffer_raw(), w, 0, H, &mut out), out.len());
    out
}

fn composed(app: &App, p: &[u8], side: u32, w: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * H * 3) as usize];
    assert_eq!(app.compose_rows666(Some(tile_art(p, side, 2)), 0, H, &mut out), out.len());
    out
}

#[test]
fn split_frames_cover_the_tile_only() {
    for (w, bar) in SPLITS {
        let (app, side, ..) = running_split(w, bar);
        let p = *app.art_placement().unwrap();
        let ((x, y), _) = (p.top_left(), p.size());
        assert_eq!(app.xfade_window(), Some((x, y, side, side)), "w={w} bar={bar}");
        if w == 320 {
            assert_eq!(side, if bar { 156 } else { 164 });
        }
        let mut row = vec![0u8; 3 * w as usize];
        assert_eq!(app.compose_rows666_xfade(y - 1, 1, &mut row), 0, "above the tile");
        assert_eq!(app.compose_rows666_xfade(y + side - 1, 2, &mut row), 0, "below the tile");
    }
}

#[test]
fn split_start_and_end_frames_are_the_normal_compose() {
    for (w, bar) in SPLITS {
        let (mut app, side, a, b) = running_split(w, bar);
        assert!(window(&app, false) == cut(&app, &compose_with(&app, &a, side, w), w), "start w={w} bar={bar}");
        assert!(!app.xfade_step(T0 + u64::from(DURATION_US)));
        assert!(app.dirty());
        show_tile(&mut app, &b, side, 2);
        let normal = composed(&app, &b, side, w);
        assert!(normal == compose_with(&app, &b, side, w), "nothing overlaid once it ended");
        assert!(window(&app, true) == cut(&app, &normal, w), "end w={w} bar={bar}");
    }
}

/// While a Split transition runs, rows sent through the normal path carry the
/// transition's tile and are otherwise untouched.
#[test]
fn split_damage_rows_show_the_frame_in_the_tile() {
    for (w, bar) in SPLITS {
        let (mut app, side, _, b) = running_split(w, bar);
        assert!(app.xfade_step(T0 + 100_000));
        show_tile(&mut app, &b, side, 2);
        assert!(app.xfade_due());
        let (got, plain) = (composed(&app, &b, side, w), compose_with(&app, &b, side, w));
        assert!(cut(&app, &got, w) == window(&app, false), "w={w} bar={bar}");
        assert!(cut(&app, &got, w) != cut(&app, &plain, w), "mid transition is not the new art");
        let p = *app.art_placement().unwrap();
        let ((x0, y0), (tw, th)) = (p.top_left(), p.size());
        for (i, (g, n)) in got.chunks_exact(3).zip(plain.chunks_exact(3)).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            if !((x0..x0 + tw).contains(&x) && (y0..y0 + th).contains(&y)) {
                assert_eq!(g, n, "x={x} y={y}");
            }
        }
    }
}

/// Inside the frame's edge: the 8-bit blend of the two tiles, dithered at the
/// panel position as the normal path does; the rounded corner stays put.
#[test]
fn split_mid_frame_is_the_dithered_blend_inside_a_still_frame() {
    for (w, bar) in SPLITS {
        let (mut app, side, a, b) = running_split(w, bar);
        assert!(app.xfade_step(T0 + 100_000));
        let p = cover_xfade::params(100_000, 0, 1);
        let got = window(&app, false);
        let plain = cut(&app, &compose_with(&app, &b, side, w), w);
        assert_eq!(&got[..3], &plain[..3], "outside the rounded corner: the ground");
        let (x0, y0) = app.art_placement().unwrap().top_left();
        let fb = app.framebuffer_raw();
        let mut checked = 0;
        for y in 1..side - 1 {
            for x in 1..side - 1 {
                let corner = (x < 6 || x >= side - 6) && (y < 6 || y >= side - 6);
                if corner || fb[((y0 + y) * w + x0 + x) as usize] != ART_KEY {
                    continue;
                }
                let t = dither_row(y0 + y)[(x0 + x) as usize % DITHER_SIDE] >> 6;
                for c in 0..3 {
                    let sample = |px: &[u8], sx: i64| (0..i64::from(side)).contains(&sx).then(|| u32::from(px[((y * side + sx as u32) * 3 + c) as usize]));
                    let old = sample(&a, i64::from(x + p.dxo)).unwrap_or(0);
                    let new = sample(&b, i64::from(x) - i64::from(p.dxn)).unwrap_or(0);
                    let mixed = ((old * p.wo + new * p.wn + 128) >> 8) as u8;
                    assert_eq!(got[((y * side + x) * 3 + c) as usize], mixed.saturating_add(t) & 0xFC, "w={w} x={x} y={y} c={c}");
                }
                checked += 1;
            }
        }
        assert!(checked > side * side / 2);
    }
}

#[test]
fn split_565_art_is_a_plain_swap_and_a_layout_change_only_prepares() {
    let (mut app, side) = split_app(320, false);
    let tile = vec![0x1234u16; (side * side) as usize];
    let _ = app.render_with_art(Some(IdleArt { pixels: ArtPixels::Rgb565(&tile), w: side as u16, h: side as u16, generation: 1 }));
    assert!(app.art_placement().is_some());
    assert_eq!(app.xfade_armed(), None);

    // A Cover slot is not a Split one.
    let a = px(320, 1);
    let mut app = cover_app(320, true);
    show(&mut app, &a, 320, 1);
    assert!(app.xfade_prepare(Some(art(&a, 320, 1))));
    app.set_now_playing_settings(NowPlayingSettings { style: ViewStyle::Split, ..NowPlayingSettings::default() });
    let side = u32::from(app.idle_art_wanted().unwrap().w);
    show_tile(&mut app, &tile_px(side, 2), side, 2);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::PrepOnly));
}

#[test]
fn the_first_cover_only_prepares_and_a_change_of_art_starts() {
    let (a, b) = (px(320, 1), px(320, 2));
    let mut app = cover_app(320, true);
    show(&mut app, &a, 320, 1);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::PrepOnly));
    assert_eq!(app.xfade_info().phase, 1);
    assert!(app.xfade_prepare(Some(art(&a, 320, 1))));
    assert_eq!((app.xfade_armed(), app.xfade_info().cur_slot), (None, Some(0)));
    assert!(!app.xfade_step(T0), "nothing runs");
    show(&mut app, &a, 320, 1);
    assert_eq!(app.xfade_armed(), None, "the same art again");
    show(&mut app, &b, 320, 2);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::Start));
    let mut out = vec![0u8; 8 * 960];
    assert_eq!(app.compose_rows666_xfade(0, 8, &mut out), 0, "no frame due");
}

#[test]
fn an_art_change_behind_a_menu_only_prepares_on_return() {
    let (a, b) = (px(320, 1), px(320, 2));
    let mut app = cover_app(320, true);
    show(&mut app, &a, 320, 1);
    assert!(app.xfade_prepare(Some(art(&a, 320, 1))));
    app.set_idle_view(false);
    show(&mut app, &b, 320, 2);
    app.set_idle_view(true);
    show(&mut app, &b, 320, 2);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::PrepOnly));
}

#[test]
fn every_way_out_of_a_running_transition_repaints_and_keeps_the_new_slot() {
    let ends: [(XfadeEnd, fn(&mut App)); 6] = [
        (XfadeEnd::Input, |app| app.handle_input(vec![NavIntent::Back])),
        (XfadeEnd::Input, |app| app.handle_wake_input_from(&[NavIntent::Select], true)),
        (XfadeEnd::Power, App::xfade_power_lost),
        (XfadeEnd::BlitFail, App::xfade_cancel),
        (XfadeEnd::End, |app| assert!(!app.xfade_step(T0 + u64::from(DURATION_US)))),
        (XfadeEnd::Toggle, |app| app.set_debug_xfade(false)),
    ];
    for (reason, end) in ends {
        let (mut app, _, b) = running(320);
        show(&mut app, &b, 320, 2);
        assert!(!app.dirty());
        end(&mut app);
        assert!(app.dirty(), "{reason:?}");
        assert!(!app.xfade_due());
        let info = app.xfade_info();
        assert_eq!((info.phase, info.last_reason, info.frames), (0, reason, 1));
        assert_eq!(info.cur_slot, (reason != XfadeEnd::Toggle).then_some(1), "{reason:?}");
    }
}

#[test]
fn the_clock_starts_at_the_first_step_and_counts_frames() {
    let (mut app, ..) = running(320);
    assert_eq!((app.xfade_info().elapsed_us, app.xfade_info().dxo), (0, 0));
    assert!(app.xfade_step(T0 + 250_000));
    let info = app.xfade_info();
    assert_eq!((info.phase, info.frames, info.elapsed_us, info.p_q15, info.dxo), (2, 2, 250_000, 28_672, 26));
}

#[test]
fn leaving_cover_ends_the_transition() {
    let (mut app, _, b) = running(320);
    app.set_idle_view(false);
    show(&mut app, &b, 320, 2);
    assert_eq!(app.xfade_info().last_reason, XfadeEnd::View);
    assert_eq!((app.xfade_info().phase, app.xfade_armed()), (0, None));

    // The art is dropped while Cover stays up.
    let (mut app, ..) = running(320);
    let _ = app.render_with_art(None);
    assert_eq!((app.xfade_info().last_reason, app.xfade_armed()), (XfadeEnd::View, None));
}

#[test]
fn newer_art_mid_transition_starts_again_from_the_one_being_shown() {
    let (mut app, ..) = running(320);
    let c = px(320, 3);
    show(&mut app, &c, 320, 3);
    assert_eq!(app.xfade_info().last_reason, XfadeEnd::NewArt);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::Start));
    assert_eq!(app.xfade_info().cur_slot, Some(1), "the old cover is the one just animated to");
    assert!(app.xfade_prepare(Some(art(&c, 320, 3))));
    assert!(app.xfade_step(T0));
    assert!(app.xfade_due());
}

#[test]
fn a_pause_changes_the_placement_and_only_prepares() {
    let (mut app, _, b) = running(320);
    set_state(&mut app, 3);
    show(&mut app, &b, 320, 2);
    assert_eq!(app.xfade_info().last_reason, XfadeEnd::View);
    assert_eq!(app.xfade_armed(), Some(XfadeArm::PrepOnly));
}

#[test]
fn a_failed_prepare_is_not_retried_for_the_same_art() {
    let (a, b) = (px(320, 1), px(320, 2));
    let mut app = cover_app(320, true);
    show(&mut app, &a, 320, 1);
    assert!(app.xfade_prepare(Some(art(&a, 320, 1))));
    show(&mut app, &b, 320, 2);
    assert!(!app.xfade_prepare(None));
    assert_eq!((app.xfade_info().last_reason, app.xfade_info().cur_slot), (XfadeEnd::PrepFail, None));
    show(&mut app, &b, 320, 2);
    assert_eq!(app.xfade_armed(), None);
    // The wrong image is a failure too.
    show(&mut app, &a, 320, 1);
    assert!(!app.xfade_prepare(Some(art(&b, 320, 2))));
}

#[test]
fn a_region_that_does_not_fit_leaves_the_transition_off() {
    let mut app = App::new(320, H);
    assert!(!app.xfade_install(region(6 * 240 * 240)));
    app.set_debug_xfade(true);
    assert!(!app.debug_xfade());
}
