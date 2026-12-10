use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::render::art_layer::{ArtPixels, ART_KEY};
use crate::render::backdrop::{is_key, Backdrop, Compositor, Resolve};
use crate::render::framebuffer::FrameBuffer565;
use crate::render::idle_bar::IdleBar;
use crate::render::idle_view::{IdleCodec, IdleKeys};
use crate::render::meter::MeterRow;
use crate::render::theme;

const H: u32 = 240;

fn art_px(w: u32, h: u32) -> Vec<u16> {
    (0..w * h).map(|i| (((i % w) * 31 / w) << 11 | ((i / w) * 63 / h) << 5 | ((i % w + i / w) & 31)) as u16 | 0x0841).collect()
}

fn art(px: &[u16], w: u32, h: u32, generation: u32) -> IdleArt<'_> {
    IdleArt { pixels: ArtPixels::Rgb565(px), w: w as u16, h: h as u16, generation }
}

/// The art size `layout` takes on a `w`-wide panel.
fn art_size(c: &IdleViewContent, w: u32) -> (u32, u32) {
    match c.layout {
        IdleLayout::Split => {
            let side = c.split_geometry(w).tile.size.width;
            (side, side)
        }
        _ => (w, H),
    }
}

fn content(layout: IdleLayout, playing: bool) -> IdleViewContent {
    IdleViewContent {
        layout,
        track_id: 1,
        title: "Everything In Its Right Place".into(),
        artist: Some("Radiohead".into()),
        playing,
        muted: false,
        progress: Some((83_000, 255_000)),
        art666: false,
        meter: LevelMeter::Off,
        bar: None,
        codec: Some(IdleCodec { word: "LDAC".into(), kbps: Some(990) }),
        toast: None,
        mic_live: false,
    }
}

fn raw(colour: embedded_graphics::pixelcolor::Rgb565) -> u16 {
    embedded_graphics::pixelcolor::IntoStorage::into_storage(colour)
}

/// Rows of `a` and `b` that differ.
fn changed_rows(a: &[u16], b: &[u16], w: u32) -> Vec<i32> {
    let mut rows: Vec<i32> = a.iter().zip(b).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i as i32 / w as i32).collect();
    rows.dedup();
    rows
}

fn full(c: &IdleViewContent, w: u32, a: Option<&IdleArt<'_>>) -> (FrameBuffer565, IdleKeys) {
    let mut fb = FrameBuffer565::new(w, H);
    let (keys, _) = c.render(&mut fb, a, None).unwrap();
    (fb, keys)
}

#[test]
fn cover_keys_split_into_art_band_and_progress() {
    let px = art_px(240, 240);
    let a = art(&px, 240, 240, 4);
    let c = content(IdleLayout::Cover, true);
    let k = c.keys(240, H, Some(&a));
    // New image: art key only.
    let k2 = c.keys(240, H, Some(&art(&px, 240, 240, 5)));
    assert_ne!(k.art, k2.art);
    assert_eq!(k.band, k2.band);
    // Title change: band key, not art.
    let mut t = c.clone();
    t.title = "Idioteque".into();
    let k3 = t.keys(240, H, Some(&a));
    assert_eq!((k.art, k.band == k3.band), (k3.art, false));
    // Progress only.
    let mut p = c.clone();
    p.progress = Some((130_000, 255_000));
    let k4 = p.keys(240, H, Some(&a));
    assert_eq!((k.art, k.band), (k4.art, k4.band));
    assert_ne!(k.progress, k4.progress);
    // Cover draws no codec.
    let mut other = c.clone();
    other.codec = None;
    assert_eq!(other.keys(240, H, Some(&a)), k);
    // Pause dims the art: art key moves.
    assert_ne!(k.art, content(IdleLayout::Cover, false).keys(240, H, Some(&a)).art);
    // Art vs no art differ; a wrong-size image counts as none.
    let none = c.keys(240, H, None);
    assert_ne!(k.art, none.art);
    let bad = art(&px[..160 * 160], 160, 160, 4);
    assert_eq!(c.keys(240, H, Some(&bad)).art, none.art);
}

/// Every partial repaint leaves the frame a full render of the new state
/// would, and stays inside its rows.
#[test]
fn partial_repaints_equal_a_full_render_for_every_layout_and_region() {
    let live = |level| LevelMeter::Live([MeterRow::from_levels(level, 200); 2]);
    let bar = IdleBar { readout: Some("LDAC 990".into()), ..IdleBar::default() };
    for w in [240u32, 320] {
        for layout in [IdleLayout::Cover, IdleLayout::Split, IdleLayout::Text] {
            for with_bar in [false, true] {
                let mut before = content(layout, true);
                before.meter = live(90);
                before.bar = with_bar.then(|| bar.clone());
                let (aw, ah) = art_size(&before, w);
                let px = art_px(aw, ah);
                let a = art(&px, aw, ah, 1);
                let a = (layout != IdleLayout::Text).then_some(&a);
                let mut after = before.clone();
                after.progress = Some((130_000, 255_000));
                after.meter = live(30);
                after.codec = Some(IdleCodec { word: "LDAC".into(), kbps: Some(660) });
                if let Some(b) = &mut after.bar {
                    b.readout = Some("LDAC 660".into());
                }
                if layout == IdleLayout::Cover {
                    after.title = "Idioteque".into();
                }
                let (mut fb, keys) = full(&before, w, a);
                let first = fb.as_raw_u16().to_vec();
                let backdrop = Backdrop::flat(theme::BACKGROUND);
                // `render` and the App both fold the backdrop, so reuse it.
                let (_, damage) = after.render_bands(&mut fb, a, &backdrop, Some(keys)).unwrap();
                let row = (w, layout, with_bar);
                assert!(damage.bounding().size.height > 0, "{row:?}");
                assert_eq!(fb.as_raw_u16(), full(&after, w, a).0.as_raw_u16(), "{row:?}");
                for y in changed_rows(&first, fb.as_raw_u16(), w) {
                    assert!(damage.contains(Point::new(0, y)), "{row:?}: row {y} changed outside the damage");
                }
                assert!(!fb.as_raw_u16().iter().any(|&p| is_key(p)), "{row:?}: a key survived");
            }
        }
    }
}

#[test]
fn a_progress_tick_repaints_only_the_bar_and_times() {
    for (w, layout, top, rows) in [
        (320u32, IdleLayout::Cover, 226, 3),
        (240, IdleLayout::Cover, 226, 3),
        (320, IdleLayout::Split, 210, 24),
        (240, IdleLayout::Split, 222, 3),
        (240, IdleLayout::Text, 210, 24),
    ] {
        let c = content(layout, true);
        let (aw, ah) = art_size(&c, w);
        let px = art_px(aw, ah);
        let a = art(&px, aw, ah, 1);
        let (mut fb, keys) = full(&c, w, Some(&a));
        assert_eq!(c.render(&mut fb, Some(&a), Some(keys)).unwrap().1.size, Size::zero());
        let mut p = c.clone();
        p.progress = Some((130_000, 255_000));
        let (_, damage) = p.render(&mut fb, Some(&a), Some(keys)).unwrap();
        assert_eq!((damage.top_left.y, damage.size.height), (top, rows), "{w} {layout:?}");
    }
}

#[test]
fn cover_scrims_the_lower_half_and_pause_dims_the_top() {
    let px = vec![0xFFFFu16; 240 * 240];
    let a = art(&px, 240, 240, 1);
    let (playing, _) = full(&content(IdleLayout::Cover, true), 240, Some(&a));
    let (paused, _) = full(&content(IdleLayout::Cover, false), 240, Some(&a));
    let green = |fb: &FrameBuffer565, y: usize| (fb.as_raw_u16()[y * 240 + 4] >> 5) & 0x3F;
    assert_eq!((green(&playing, 0), green(&playing, 118)), (63, 63));
    assert!(green(&playing, 180) < 40 && green(&playing, 180) > green(&playing, 239));
    assert!(green(&playing, 239) <= 8);
    assert!((29..=34).contains(&green(&paused, 20)), "{}", green(&paused, 20));
    assert_eq!(green(&paused, 239), green(&playing, 239), "the scrim is the same");
}

#[test]
fn the_split_tile_is_rounded_ringed_art_per_face() {
    for (w, bar, x, y, side) in [(320u32, false, 14, 14, 164u32), (320, true, 14, 28, 156), (240, false, 14, 14, 136), (240, true, 58, 28, 124)] {
        let mut c = content(IdleLayout::Split, true);
        c.bar = bar.then(IdleBar::default);
        let px = art_px(side, side);
        let a = art(&px, side, side, 1);
        let (fb, _) = full(&c, w, Some(&a));
        let at = |x: u32, y: u32| fb.as_raw_u16()[(y * w + x) as usize];
        assert_eq!(at(x + side / 2, y + side / 2), px[(side / 2 * side + side / 2) as usize], "{w} {bar}: art");
        assert_eq!(at(x, y), raw(theme::BACKGROUND), "{w} {bar}: rounded corner");
        assert_ne!(at(x + side / 2, y), px[(side / 2) as usize], "{w} {bar}: ring");
        assert_eq!(c.split_geometry(w).tile, Rectangle::new(Point::new(x as i32, y as i32), Size::new(side, side)));
    }
}

#[test]
fn split_blocks_stack_without_touching() {
    for w in [240u32, 320] {
        for bar in [false, true] {
            let g = SplitGeometry::of(w, bar);
            let end = |r: Rectangle| r.top_left.y + r.size.height as i32;
            assert!(g.tile.top_left.y >= if bar { IDLE_BAR_ROWS as i32 + 4 } else { 14 });
            assert!(end(g.tile) < g.meter.top_left.y, "{w} {bar}");
            let mut c = content(IdleLayout::Split, true);
            c.bar = bar.then(IdleBar::default);
            let track = c.progress_track(w);
            assert_eq!((g.meter.top_left.x, g.meter.size.width), (track.top_left.x, track.size.width), "{w} {bar}: meter is as wide as the bar");
            assert!(end(g.meter) < if w > 240 { BAR_Y } else { NARROW_BAR_Y }, "{w} {bar}");
            assert_eq!(g.codec.is_none(), bar);
            if let TextBlock::Below { title_y, .. } = g.text {
                assert!(title_y - face(Role::Heading).ascent() >= end(g.meter), "{w} {bar}");
            }
        }
    }
}

#[test]
fn split_ink_stays_eight_pixels_off_every_edge_on_both_faces() {
    let live = LevelMeter::Live([MeterRow::from_levels(255, 255); 2]);
    for w in [240u32, 320] {
        for (playing, meter) in [(true, LevelMeter::Off), (false, LevelMeter::Off), (true, live)] {
            for layout in [IdleLayout::Split, IdleLayout::Text] {
                let mut c = content(layout, playing);
                c.meter = meter;
                c.muted = true;
                c.title = "A very long title that cannot possibly fit on one line of this panel".into();
                c.artist = Some("An artist with an equally unreasonable name for a small panel".into());
                c.codec = Some(IdleCodec { word: "aptX Adaptive".into(), kbps: Some(420) });
                c.progress = Some((3_599_000, 7_200_000));
                let (fb, _) = full(&c, w, None);
                let g = c.split_geometry(w);
                let bg = raw(theme::BACKGROUND);
                for (i, &p) in fb.as_raw_u16().iter().enumerate() {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    // The meter alone runs edge to edge.
                    let on_meter = meter != LevelMeter::Off && (g.meter.top_left.y..g.meter.top_left.y + meter::HEIGHT as i32).contains(&(y as i32));
                    let inset = if on_meter { 14 } else { 8 };
                    assert!(p == bg || ((inset..w - inset).contains(&x) && (8..234).contains(&y)), "{w} {layout:?}: ink at {x},{y}");
                }
            }
        }
    }
}

#[test]
fn split_codec_has_its_own_rows_and_the_bar_replaces_it() {
    for w in [240u32, 320] {
        let c = content(IdleLayout::Split, true);
        let (mut fb, keys) = full(&c, w, None);
        let mut other = c.clone();
        other.codec = Some(IdleCodec { word: "LDAC".into(), kbps: Some(660) });
        let (_, damage) = other.render(&mut fb, None, Some(keys)).unwrap();
        assert_eq!(damage, c.codec_rect(w).unwrap(), "{w}");
        let mut barred = other.clone();
        barred.bar = Some(IdleBar::default());
        let mut quiet = barred.clone();
        quiet.codec = c.codec.clone();
        assert_eq!(barred.keys(w, H, None), quiet.keys(w, H, None), "{w}: not drawn, not keyed");
    }
}

#[test]
fn switching_the_meter_off_leaves_plain_rows() {
    for w in [240u32, 320] {
        let mut c = content(IdleLayout::Split, true);
        c.meter = LevelMeter::Live([MeterRow::from_levels(255, 255); 2]);
        let (mut fb, keys) = full(&c, w, None);
        assert!(lit_runs(fb.as_raw_u16(), w, c.split_geometry(w).meter.top_left.y + 1).len() == 32, "{w}: meter drawn first");
        c.meter = LevelMeter::Hidden;
        let (_, damage) = c.render(&mut fb, None, Some(keys)).unwrap();
        assert_eq!(damage.size.height, meter::HEIGHT, "{w}");
        let g = c.split_geometry(w);
        for y in [g.meter.top_left.y, g.meter.top_left.y + 1, g.meter.top_left.y + 6] {
            assert!(lit_runs(fb.as_raw_u16(), w, y).is_empty(), "{w}: row {y} is plain");
        }
    }
}

#[test]
fn an_18_bit_panel_keeps_keys_that_compose_to_the_565_frame() {
    for layout in [IdleLayout::Cover, IdleLayout::Split] {
        for w in [240u32, 320] {
            let mut c = content(layout, true);
            c.muted = true;
            let (aw, ah) = art_size(&c, w);
            let px = art_px(aw, ah);
            let a = art(&px, aw, ah, 1);
            let (plain, plain_keys) = full(&c, w, Some(&a));
            assert!(c.art_layer(w, H, Some(&a)).is_none(), "off by default");
            assert!(!plain.as_raw_u16().contains(&ART_KEY));

            c.art666 = true;
            let mut keyed = FrameBuffer565::new(w, H);
            let (_, dmg) = c.render(&mut keyed, Some(&a), Some(plain_keys)).unwrap();
            assert_eq!(dmg.size, Size::new(w, H), "switching the capability repaints everything");
            assert!(keyed.as_raw_u16().contains(&ART_KEY));
            let backdrop = Backdrop::flat(theme::BACKGROUND);
            let layer = c.art_layer(w, H, Some(&a)).expect("layer");
            Compositor { backdrop: &backdrop, art: Some(layer), resolve: Resolve::Keys }.compose_565(keyed.as_raw_u16_mut(), w, 0, H);
            assert_eq!(keyed.as_raw_u16(), plain.as_raw_u16(), "{layout:?} {w}");
        }
    }
}

#[test]
fn missing_or_wrong_size_art_is_the_ground_with_a_note() {
    let (fb, _) = full(&content(IdleLayout::Cover, true), 240, None);
    assert_eq!(fb.as_raw_u16()[5 * 240 + 5], raw(theme::BACKGROUND));
    let note = |fb: &FrameBuffer565| fb.as_raw_u16()[(55 + 20) * 240 + 88 + 32] != raw(theme::BACKGROUND);
    assert!(note(&fb), "note glyph drawn");
    let px = art_px(160, 160);
    let (wrong, _) = full(&content(IdleLayout::Cover, true), 240, Some(&art(&px, 160, 160, 3)));
    assert_eq!(fb.as_raw_u16(), wrong.as_raw_u16());
}

#[test]
fn muted_cover_shows_the_warning_label_by_the_artist() {
    let mut c = content(IdleLayout::Cover, true);
    let (plain, _) = full(&c, 240, None);
    c.muted = true;
    let (muted, _) = full(&c, 240, None);
    let rows = changed_rows(plain.as_raw_u16(), muted.as_raw_u16(), 240);
    assert!(!rows.is_empty() && rows.iter().all(|y| (200..220).contains(y)), "{rows:?}");
}

/// First and last lit column of a full-scale meter row at `y`.
fn lit_span(fb: &[u16], w: u32, y: i32) -> (i32, i32) {
    let lit: Vec<u32> = (0..w).filter(|&x| fb[(y as u32 * w + x) as usize] != raw(theme::BACKGROUND)).collect();
    (*lit.first().unwrap() as i32, *lit.last().unwrap() as i32)
}

/// Every lit run of a full-scale meter row at `y`, as `(first x, last x)`.
fn lit_runs(fb: &[u16], w: u32, y: i32) -> Vec<(i32, i32)> {
    let bg = raw(theme::BACKGROUND);
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for x in 0..w as i32 {
        if fb[(y as u32 * w + x as u32) as usize] == bg {
            continue;
        }
        match runs.last_mut() {
            Some(r) if r.1 + 1 == x => r.1 = x,
            _ => runs.push((x, x)),
        }
    }
    runs
}

/// The meter is the progress bar's width: first lit x is the track's left,
/// last lit x its right; 32 segments, widths within 1 px, gaps exactly 2.
fn assert_spans_the_bar(runs: &[(i32, i32)], track: Rectangle, what: &str) {
    let (left, right) = (track.top_left.x, track.top_left.x + track.size.width as i32 - 1);
    assert_eq!(runs.len(), 32, "{what}: 32 segments");
    assert_eq!(runs[0].0, left, "{what}: first lit x is the bar's left");
    assert_eq!(runs[31].1, right, "{what}: last lit x is the bar's right");
    let widths: Vec<i32> = runs.iter().map(|r| r.1 - r.0 + 1).collect();
    assert!(widths.iter().max().unwrap() - widths.iter().min().unwrap() <= 1, "{what}: widths {widths:?}");
    for pair in runs.windows(2) {
        assert_eq!(pair[1].0 - pair[0].1 - 1, 2, "{what}: gap");
    }
}

#[test]
fn segment_distribution_numbers() {
    let widths = |w: u32| (0..32).map(|i| meter::segment_span(i, w).1).collect::<Vec<_>>();
    // 212 px: pitch 6.69 (6/7), segments 4 or 5 px wide; 292: pitch 9.19
    // (9/10), segments 7 or 8.
    assert!(widths(212).iter().all(|&v| v == 4 || v == 5));
    assert!(widths(292).iter().all(|&v| v == 7 || v == 8));
    for w in [208u32, 212, 288, 292] {
        assert_eq!(meter::segment_span(0, w).0, 0);
        let (o, v) = meter::segment_span(31, w);
        assert_eq!(o + v, w, "{w}: last segment ends flush");
    }
}

#[test]
fn cover_meter_spans_the_bar() {
    for w in [240u32, 320] {
        let mut c = content(IdleLayout::Cover, true);
        c.meter = LevelMeter::Live([MeterRow::from_levels(255, 255); 2]);
        let (fb, _) = full(&c, w, None);
        assert_spans_the_bar(&lit_runs(fb.as_raw_u16(), w, COVER_METER_Y + 1), c.progress_track(w), &format!("cover {w}"));
    }
}

#[test]
fn split_meter_spans_the_bar() {
    for w in [240u32, 320] {
        for bar in [false, true] {
            let mut c = content(IdleLayout::Split, true);
            c.meter = LevelMeter::Live([MeterRow::from_levels(255, 255); 2]);
            if bar {
                c.bar = Some(IdleBar::default());
            }
            let (fb, _) = full(&c, w, None);
            let g = c.split_geometry(w);
            assert_spans_the_bar(&lit_runs(fb.as_raw_u16(), w, g.meter.top_left.y + 1), c.progress_track(w), &format!("split {w} bar {bar}"));
            assert_eq!(c.meter_rect(w).unwrap().top_left.y, g.meter.top_left.y);
        }
    }
}
