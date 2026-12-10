//! STATUS BAR in the idle views (bead `pico-link-24wp.26.6`): where its ink
//! lands, what repaints it, what moves for it, and where MUTED goes.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use embedded_graphics::pixelcolor::{raw::RawU16, Rgb565};
use embedded_graphics::prelude::RawData;

use super::now_playing::{MSG_HELLO, MSG_STATE, MSG_TRACK, NP_PROTO};
use super::test_support::{connect_link, upsert, DGX_ADDR};
use super::{App, ConnectedCodec, Event, VolumeSource};
use crate::input::NavIntent;
use crate::np_settings::{NowPlayingSettings, ViewStyle};
use crate::render::art_layer::{ArtPixels, ART_KEY};
use crate::render::idle_view::IdleArt;
use crate::render::theme;

const MS: u64 = 1000;
const FACES: [u32; 2] = [240, 320];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Look {
    Cover,
    Split,
    Text,
}
const LOOKS: [Look; 3] = [Look::Cover, Look::Split, Look::Text];

fn put(msg: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![NP_PROTO, msg];
    v.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
    v.extend_from_slice(body);
    v
}

fn raw(c: Rgb565) -> u16 {
    RawU16::from(c).into_inner()
}

/// A playing idle view on a connected LDAC link, battery and volume known.
pub(super) fn view(w: u32, look: Look, status_bar: bool, level_meter: bool) -> App {
    let mut app = App::new(w, 240);
    app.handle_event(upsert(DGX_ADDR, "Cans", 2));
    connect_link(&mut app);
    app.handle_event(Event::ConnectSucceeded { addr: DGX_ADDR, degraded: false, seq: 0 });
    app.handle_event(Event::CodecChanged(ConnectedCodec { addr: DGX_ADDR, word: String::from("LDAC"), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
    app.on_volume_changed(62, false, VolumeSource::Host);
    let style = if look == Look::Split { ViewStyle::Split } else { ViewStyle::Cover };
    app.set_now_playing_settings(NowPlayingSettings { style, status_bar, level_meter, ..NowPlayingSettings::default() });
    app.set_np_art_capable(look != Look::Text);
    let mut hello = 7u32.to_le_bytes().to_vec();
    hello.extend([3, b'M', b'a', b'c']);
    let mut track = 1u32.to_le_bytes().to_vec();
    track.extend([0, 1, b'T', 1, b'A']);
    let mut state = 1u32.to_le_bytes().to_vec();
    state.push(2);
    state.extend(1000u16.to_le_bytes());
    state.extend(1000u32.to_le_bytes());
    state.extend(200_000u32.to_le_bytes());
    app.with_now_playing(|np, now| {
        np.put(&put(MSG_HELLO, &hello), now).unwrap();
        np.put(&put(MSG_TRACK, &track), now).unwrap();
        np.put(&put(MSG_STATE, &state), now).unwrap();
    });
    app.set_idle_view(true);
    app
}

/// A bright image of whatever size the view asks for.
fn art_of(app: &App) -> (Vec<u16>, u16, u16) {
    app.idle_art_wanted().map_or((Vec::new(), 0, 0), |a| (vec![0xE71C; usize::from(a.w) * usize::from(a.h)], a.w, a.h))
}

/// Renders and returns the damaged `(top, rows)` bands.
fn render(app: &mut App, art: Option<(&[u16], u16, u16)>) -> Vec<(i32, u32)> {
    let art = art.filter(|a| a.1 > 0).map(|(px, w, h)| IdleArt { pixels: ArtPixels::Rgb565(px), w, h, generation: 1 });
    app.render_with_art(art).damage.rects().iter().map(|r| (r.top_left.y, r.size.height)).collect()
}

#[test]
fn the_bar_ink_stays_inside_its_rows_and_off_the_side_edges() {
    for w in FACES {
        for look in LOOKS {
            for voice in [false, true] {
                let mut app = view(w, look, true, false);
                app.set_field_ground(false);
                app.handle_event(Event::BatteryChanged { percent: Some(55) });
                if voice {
                    app.handle_event(Event::VoiceStateChanged(super::VoiceState::On(super::VoiceCodec::Msbc)));
                }
                render(&mut app, None);
                let width = w as usize;
                let bg = raw(theme::BACKGROUND);
                let inked: Vec<(usize, usize)> =
                    (0..24).flat_map(|y| (0..width).map(move |x| (x, y))).filter(|&(x, y)| app.framebuffer_raw()[y * width + x] != bg).collect();
                assert!(!inked.is_empty());
                assert!(inked.iter().all(|&(_, y)| (5..=20).contains(&y)), "{w} {look:?} voice {voice}: ink rows");
                assert!(inked.iter().all(|&(x, _)| (12..=width - 12).contains(&x)), "{w} {look:?}: side margins");
            }
        }
    }
}

#[test]
fn a_volume_step_repaints_the_bar_rows_only() {
    for w in FACES {
        for look in LOOKS {
            for art666 in [false, true] {
                let mut app = view(w, look, true, false);
                app.set_panel_art666(art666);
                let (px, aw, ah) = art_of(&app);
                let art = Some((&px[..], aw, ah));
                assert_eq!(render(&mut app, art), [(0, 240)]);
                let before = app.framebuffer_raw().to_vec();
                app.on_volume_changed(90, false, VolumeSource::Host);
                assert_eq!(render(&mut app, art), [(0, 24)], "{w} {look:?} {art666}");
                assert!(before != app.framebuffer_raw());
                let partial = app.framebuffer_raw().to_vec();
                app.idle_view_keys = None;
                render(&mut app, art);
                assert!(partial == app.framebuffer_raw(), "{w} {look:?} {art666}: a partial equals a full frame");
                // Nothing changed: nothing repainted.
                assert!(render(&mut app, art).is_empty());
            }
        }
    }
}

#[test]
fn muting_repaints_only_the_bar_and_draws_no_in_content_label() {
    let warn = crate::render::text::blend565(0, crate::render::theme::ink::WARN, u8::MAX);
    for w in FACES {
        for look in LOOKS {
            let mut app = view(w, look, true, false);
            let (px, aw, ah) = art_of(&app);
            let art = Some((&px[..], aw, ah));
            render(&mut app, art);
            app.on_volume_changed(62, true, VolumeSource::Host);
            assert_eq!(render(&mut app, art), [(0, 24)], "{w} {look:?}");
            app.idle_view_keys = None;
            render(&mut app, art);
            let rows: Vec<usize> = (0..240).filter(|y| app.framebuffer_raw()[y * w as usize..(y + 1) * w as usize].contains(&warn)).collect();
            assert!(!rows.is_empty() && rows.iter().all(|&y| y < 24), "{w} {look:?}: MUTE rows {rows:?}");
        }
    }
}

#[test]
fn the_readout_follows_the_live_bitrate() {
    let mut app = view(320, Look::Cover, true, false);
    render(&mut app, None);
    app.handle_event(Event::LdacBitrateChanged { kbps: 660 });
    assert_eq!(render(&mut app, None), [(0, 24)]);
}

#[test]
fn off_has_no_bar_and_ignores_what_it_would_show() {
    for w in FACES {
        for look in LOOKS {
            let mut app = view(w, look, false, false);
            let (px, aw, ah) = art_of(&app);
            let art = Some((&px[..], aw, ah));
            render(&mut app, art);
            app.on_volume_changed(10, false, VolumeSource::Host);
            // The volume toast is the strip's own, and only the strip's.
            assert_eq!(render(&mut app, art), [(0, 24)], "{w} {look:?}");
            app.handle_event(Event::BatteryChanged { percent: Some(5) });
            assert!(render(&mut app, art).is_empty(), "{w} {look:?}");
        }
    }
}

#[test]
fn bar_and_meter_change_as_separate_bands() {
    for w in FACES {
        for look in [Look::Cover, Look::Split] {
            let mut app = view(w, look, true, true);
            let (px, aw, ah) = art_of(&app);
            let art = Some((&px[..], aw, ah));
            app.handle_event(Event::LevelsChanged { peak_l: 100, peak_r: 100, rms_l: 100, rms_r: 100 });
            render(&mut app, art);
            app.tick(2 * MS);
            app.on_volume_changed(90, false, VolumeSource::Host);
            app.handle_event(Event::LevelsChanged { peak_l: 255, peak_r: 255, rms_l: 255, rms_r: 255 });
            let bands = render(&mut app, art);
            assert_eq!(bands.len(), 2, "{w} {look:?}: {bands:?}");
            assert_eq!((bands[0], bands[1].1), ((0, 24), 9), "{w} {look:?}");
        }
    }
}

#[test]
fn cover_darkens_the_top_rows_under_the_bar_and_fades_out() {
    for w in FACES {
        for art666 in [false, true] {
            let mut app = view(w, Look::Cover, true, false);
            app.set_panel_art666(art666);
            let (px, aw, ah) = art_of(&app);
            render(&mut app, Some((&px, aw, ah)));
            let mut out = vec![0u8; w as usize * 48 * 3];
            let green = |app: &App, out: &mut [u8], y: usize| -> u32 {
                // Column 100 carries no bar ink or text on either face.
                let x = 100;
                if art666 {
                    let art = IdleArt { pixels: ArtPixels::Rgb565(&px), w: aw, h: ah, generation: 1 };
                    assert!(app.framebuffer_raw()[y * w as usize + x] == ART_KEY);
                    assert_eq!(app.compose_rows666(Some(art), 0, 48, out), out.len());
                    u32::from(out[(y * w as usize + x) * 3 + 1] >> 2)
                } else {
                    u32::from((app.framebuffer_raw()[y * w as usize + x] >> 5) & 0x3F)
                }
            };
            // The source's green is 56 of 63.
            let greens: Vec<u32> = (0..48).map(|y| green(&app, &mut out, y)).collect();
            assert!(greens[..24].iter().all(|g| (12..=14).contains(g)), "{w} {art666}: {greens:?}");
            assert!(greens.windows(2).all(|p| p[1] + 1 >= p[0]), "{w} {art666}: {greens:?}");
            assert!(greens[40..].iter().all(|&g| g == 56), "{w} {art666}: {greens:?}");
        }
    }
}

#[test]
fn split_asks_for_the_bar_on_tile_sizes() {
    for (w, meter, side) in [(240, false, 124), (240, true, 124), (320, false, 156), (320, true, 156)] {
        let app = view(w, Look::Split, true, meter);
        assert_eq!(app.idle_art_wanted().map(|a| (a.w, a.h)), Some((side, side)), "{w} {meter}");
    }
}

#[test]
fn split_ink_below_the_bar_keeps_its_margins() {
    for w in FACES {
        for meter in [false, true] {
            let mut app = view(w, Look::Split, true, meter);
            app.set_field_ground(false);
            app.handle_event(Event::LevelsChanged { peak_l: 255, peak_r: 255, rms_l: 255, rms_r: 255 });
            render(&mut app, None);
            let width = w as usize;
            let bg = raw(theme::BACKGROUND);
            let band = crate::render::idle_art::SplitGeometry::of(w, true).meter;
            let band = band.top_left.y as usize..(band.top_left.y as usize + crate::render::meter::HEIGHT as usize);
            for (i, &p) in app.framebuffer_raw().iter().enumerate() {
                let (x, y) = (i % width, i / width);
                if y < 24 {
                    continue;
                }
                // The meter alone runs edge to edge.
                let inset = if band.contains(&y) { crate::render::meter::full_width(w).0 as usize } else { 8 };
                assert!(p == bg || ((28..234).contains(&y) && (inset..width - inset).contains(&x)), "{w} {meter}: ink at {x},{y}");
            }
        }
    }
}

#[test]
fn switching_the_bar_repaints_every_layout() {
    for look in LOOKS {
        let mut app = view(320, look, false, false);
        render(&mut app, None);
        let mut np = app.now_playing_settings();
        np.status_bar = true;
        app.set_now_playing_settings(np);
        assert_eq!(render(&mut app, None), [(0, 240)], "{look:?}");
    }
}

#[test]
fn view_volume_input_takes_only_volume_batches() {
    use NavIntent::{Back, Down, KnobCcw, KnobCw, Left, Right, Select, ShortcutX, ShortcutY, Up};
    for look in LOOKS {
        let mut on = view(240, look, true, false);
        assert!(on.view_volume_input(&[KnobCw, KnobCw, Up]));
        assert_eq!(on.take_volume_step(), Some(3));
        assert!(on.view_volume_input(&[KnobCcw, Down]));
        assert_eq!(on.take_volume_step(), Some(-2));
        for other in [Select, Back, Left, Right, ShortcutX, ShortcutY, NavIntent::JumpBy(1)] {
            assert!(!on.view_volume_input(&[other]), "{other:?}");
            assert!(!on.view_volume_input(&[KnobCw, other]), "{other:?}");
        }
        assert!(!on.view_volume_input(&[]));
        assert_eq!(on.take_volume_step(), None);

        // D3: the bar being Off no longer matters; the knob steps in place.
        let mut off = view(240, look, false, false);
        assert!(off.view_volume_input(&[KnobCw]));
        assert_eq!(off.take_volume_step(), Some(1));
        assert!(!off.view_volume_input(&[Select]), "{look:?}: other input still wakes");

        on.set_idle_view(false);
        assert!(!on.view_volume_input(&[KnobCw]), "outside the view");
    }
}

#[test]
fn a_hold_repeats_in_the_view_until_another_input() {
    let mut app = view(240, Look::Cover, true, false);
    assert!(app.view_volume_input(&[NavIntent::Down]));
    app.set_vertical_held(false, true);
    assert_eq!(app.take_volume_step(), Some(-1));
    app.tick(1_000 * MS);
    app.tick(1_500 * MS);
    assert_eq!(app.take_volume_step(), Some(-1));
    assert!(!app.view_volume_input(&[NavIntent::Select]));
    app.tick(2_500 * MS);
    assert_eq!(app.take_volume_step(), None);
}
