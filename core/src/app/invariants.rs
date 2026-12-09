#![cfg(test)]

use alloc::vec;

use crate::np_settings::NowPlayingSettings;
use crate::render::art_layer::ArtPixels;
use crate::render::backdrop::{is_key, Compositor, Resolve, THUMB_SIDE};
use crate::render::idle_view::IdleArt;
use crate::render::volume_toast::ToastPhase;
use crate::render::{ButtonLabel, Verb};

use super::model::MAX_PAIRED_DEVICES;
use super::*;
use super::test_support::*;

// --- The freshness invariant ---
//
// This is the acceptance mechanism for the FFI dirty gate
// (`pl_ui_dirty`, `ui-ffi/src/lib.rs`): C is allowed to skip render+blit
// whenever `App::dirty()` is false, so every screen the product can
// build must be provably safe to leave unrendered for an arbitrary
// stretch of wall-clock time unless it has explicitly opted into a
// `Widget::redraw_after` request. This table is what proves it -- a
// composite widget silently swallowing a child's `redraw_after` is
// exactly the bug class this catches.
//
// ADD YOUR NEW SCREEN BUILDER TO `freshness_cases()` BELOW whenever you
// add one -- see that function's doc comment.

/// A ten-minute span, deliberately far longer than any real idle gap
/// this device would ever sit unattended for -- if a screen is going
/// to leak a missing `redraw_after`, this window makes it unmistakable
/// rather than a maybe-it-was-close flake.
const FRESHNESS_TEN_MINUTES_US: u64 = 10 * 60 * 1_000_000;

/// What a screen builder in [`freshness_cases`] promises about its own
/// staleness.
enum Freshness {
    /// Nothing about this screen can change without an event or
    /// input -- rendering it now and rendering it again after
    /// [`FRESHNESS_TEN_MINUTES_US`] of untouched wall-clock time must
    /// produce byte-identical pixels.
    Static,
    /// This screen has a genuinely time-driven element that requests
    /// its own redraw after the first `Duration` -- rendering it now
    /// and again after the *second* `Duration` must produce
    /// *different* pixels (proving the request isn't spurious). The
    /// two durations can differ: the wizard's elapsed-seconds readout
    /// requests a redraw every 250ms but only actually changes on a
    /// whole-second boundary, so its assertion window is 2s, matching
    /// the exact scenario `wizard.rs`'s own
    /// `connecting_phase_liveness_end_to_end_tick_alone_marks_dirty_and_the_elapsed_readout_changes`
    /// test already proves.
    Live { redraw_after: Duration, assert_differs_after: Duration },
}

/// Every screen builder the product has, paired with its
/// [`Freshness`] promise. **Add every new screen builder here** --
/// this table is the single place the freshness-invariant test
/// (`dirty_gate_freshness_invariant_holds_for_every_screen`) draws its
/// cases from, and an entry missing here is an entry the dirty gate has
/// no proof about.
/// One row of [`freshness_cases`]'s table: a case name, a builder that
/// constructs the `App` already navigated to the screen under test,
/// and that screen's [`Freshness`] promise.
type FreshnessCase = (&'static str, fn() -> App, Freshness);

#[allow(clippy::too_many_lines)] // one function per screen builder is the point -- see freshness_cases's own doc comment
fn freshness_cases() -> Vec<FreshnessCase> {
    fn home_status_face() -> App {
        App::new(240, 240)
    }
    fn home_menu_face() -> App {
        let mut app = App::new(240, 240);
        app.handle_input(vec![NavIntent::ShortcutY]); // Home status -> menu face
        app
    }
    fn devices_list() -> App {
        let mut app = App::new(240, 240);
        open_devices(&mut app);
        app
    }
    fn wizard_scanning() -> App {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        app.handle_event(Event::DeviceDiscovered(DeviceEntry {
            addr: [1; 6],
            name: String::from("Cans"),
            rssi: -40,
            class_of_device: 0x24_04_04,
        }));
        app
    }
    fn wizard_nothing_found() -> App {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        // A genuine end-of-inquiry, not a `LinkStateChanged(Idle)` -- see
        // `on_scan_ended_if_applicable`'s doc comment for why
        // `LinkStateChanged(Idle)` alone must not trigger this
        // transition.
        app.handle_event(Event::DiscoveryStateChanged { scanning: false });
        app
    }
    fn wizard_connecting() -> App {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        app.handle_event(Event::DeviceDiscovered(DeviceEntry {
            addr: [2; 6],
            name: String::from("Cans"),
            rssi: -40,
            class_of_device: 0x24_04_04,
        }));
        app.handle_input(vec![NavIntent::Select]); // Scanning -> Connecting
        app
    }
    fn wizard_not_responding() -> App {
        let mut app = wizard_connecting();
        let seq = app.model().attempt.expect("wizard_connecting must record an attempt").seq;
        app.handle_event(Event::ConnectRetrying { attempt: 1, seq });
        app
    }
    fn wizard_succeeded() -> App {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let seq_for_test_4 = app.seed_connect_attempt_for_test([3; 6]);
        app.handle_event(Event::ConnectSucceeded { addr: [3; 6], degraded: false, seq: seq_for_test_4 });
        app
    }
    fn wizard_failed() -> App {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let seq_for_test_5 = app.seed_connect_attempt_for_test([4; 6]);
        app.handle_event(Event::ConnectFailed { addr: [4; 6], reason: ConnectFailureReason::Timeout, seq: seq_for_test_5 });
        app
    }
    fn forget_picker() -> App {
        let mut app = App::new(240, 240);
        let max = u8::try_from(MAX_PAIRED_DEVICES).expect("MAX_PAIRED_DEVICES is a small constant, fits in u8");
        for i in 0..max {
            app.handle_event(upsert([i; 6], "Cans", u32::from(i)));
        }
        open_devices(&mut app);
        // Overshoots on purpose -- VerticalList::on_intent's JumpBy
        // clamps at the last row ("Pair new headphones") regardless of
        // exactly how many paired rows precede it.
        app.handle_input(vec![NavIntent::JumpBy(i16::from(max) + 1)]);
        app.handle_input(vec![NavIntent::Select]); // at the cap -> forget picker, not the wizard
        app
    }
    fn forget_confirm() -> App {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([5; 6], "Cans", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::ShortcutX]); // the one paired row -> forget confirm
        app
    }
    fn device_detail() -> App {
        let mut app = App::new(240, 240);
        let addr = [6; 6];
        // `ConnectSucceeded` before `upsert`: harmless either order as of
        // bead `pico-link-bgnd` M1 -- `HomeView`'s Bluetooth-row push
        // closure borrows the live model handle at press time, not a
        // snapshot captured at construction, so `open_devices` below
        // always sees the current `connected_addr` regardless of event
        // order. Kept in this order anyway (it's also the order a real
        // successful pairing fires in).
        let seq_for_test_1012 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1012 });
        app.handle_event(upsert(addr, "Cans", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::Select]); // the connected (pinned-first) row -> device detail
        app
    }
    fn settings() -> App {
        let mut app = App::new(240, 240);
        // Settings is reached the ordinary way: Y to the menu face, Down
        // to the row, A/centre to activate it.
        app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Select]);
        app
    }
    /// Home's status face, connected, with a live OUT-meter reading.
    /// Deliberately `tick`s to a nonzero `now_us`
    /// *before* the `LevelsChanged` event so `OutLevelSample::
    /// received_at` isn't `Instant::from_micros(0)` -- otherwise this
    /// case couldn't be told apart from "app never ticked at all",
    /// and `dirty_gate_freshness_invariant_holds_for_every_screen`'s
    /// own `app.tick(0)` at the top of the test would already be
    /// t0 == received_at, not a meaningfully "just arrived" reading.
    fn home_connected_with_out_level() -> App {
        let mut app = App::new(240, 240);
        let addr = [7; 6];
        let seq_for_test_1013 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1013 });
        app.handle_event(upsert(addr, "Cans", 1));
        app.handle_event(Event::CodecChanged(ConnectedCodec { addr, word: String::from("LDAC"), nominal_bitrate_bps: 990_000, sample_rate_hz: 48_000 }));
        app.tick(1);
        app.handle_event(Event::LevelsChanged { peak_l: 200, peak_r: 180, rms_l: 120, rms_r: 100 });
        app
    }

    vec![
        ("home, status face", home_status_face, Freshness::Static),
        ("home, menu face", home_menu_face, Freshness::Static),
        ("devices list", devices_list, Freshness::Static),
        ("wizard: scanning", wizard_scanning, Freshness::Static),
        ("wizard: nothing found", wizard_nothing_found, Freshness::Static),
        (
            "wizard: connecting",
            wizard_connecting,
            Freshness::Live {
                redraw_after: crate::render::wizard::ELAPSED_REDRAW_INTERVAL,
                assert_differs_after: Duration::from_secs(2),
            },
        ),
        ("wizard: not responding", wizard_not_responding, Freshness::Static),
        ("wizard: succeeded", wizard_succeeded, Freshness::Static),
        ("wizard: failed", wizard_failed, Freshness::Static),
        ("forget picker", forget_picker, Freshness::Static),
        ("forget confirm", forget_confirm, Freshness::Static),
        ("device detail", device_detail, Freshness::Static),
        ("settings", settings, Freshness::Static),
        (
            "home, status face, connected with live out level",
            home_connected_with_out_level,
            Freshness::Live {
                redraw_after: crate::render::hero::OUT_LEVEL_REFRESH_INTERVAL,
                // Past `OUT_LEVEL_STALE_AFTER` (600ms) so the meter
                // has gone from drawn to absent by t1 -- proving the
                // "absent, never frozen" rule actually fires via
                // `redraw_after` with no new event.
                assert_differs_after: Duration::from_millis(700),
            },
        ),
    ]
}

/// The test itself: see the block comment above `freshness_cases` for
/// what this is proving and why. Table-driven so a missing case is a
/// missing table row, not a missing hand-written test function.
#[test]
fn dirty_gate_freshness_invariant_holds_for_every_screen() {
    for (name, build, freshness) in freshness_cases() {
        let mut app = build();
        app.tick(0);
        let t0: Vec<_> = app.render().pixels().collect();
        match freshness {
            Freshness::Static => {
                app.tick(FRESHNESS_TEN_MINUTES_US);
                let t1: Vec<_> = app.render().pixels().collect();
                assert_eq!(
                    t0, t1,
                    "{name}: pixels changed after 10 minutes with no input/event -- a widget is reading the \
                     clock without a matching Widget::redraw_after (pico-link-vxc D1/D2)"
                );
            }
            Freshness::Live { redraw_after, assert_differs_after } => {
                assert!(
                    assert_differs_after >= redraw_after,
                    "{name}: table error -- assert_differs_after ({assert_differs_after:?}) must be at least the \
                     claimed redraw_after ({redraw_after:?}), or this isn't actually proving the request fires"
                );
                app.tick(
                    u64::try_from(assert_differs_after.as_micros()).expect("test-only duration fits in u64 micros"),
                );
                let t1: Vec<_> = app.render().pixels().collect();
                assert_ne!(
                    t0, t1,
                    "{name}: pixels are unchanged at t+{assert_differs_after:?} -- the redraw_after request is spurious"
                );
            }
        }
    }
}

/// For every screen, a damage-rendered frame must be pixel-identical to
/// a full-frame render of the same state, and every pixel *outside* the
/// reported damage rect must be byte-identical to the previous frame.
/// Modeled on
/// [`dirty_gate_freshness_invariant_holds_for_every_screen`] just
/// above -- same "prove it for every screen, not the one you thought
/// of" table-driven shape, reusing [`freshness_cases`] itself: each
/// case's [`Freshness`] promise doubles as this test's recipe for a
/// real, screen-appropriate state mutation (`Live` cases tick forward
/// to `assert_differs_after`, already proven elsewhere to change
/// pixels; `Static` cases get a `NavIntent::Down`, which is a no-op on
/// the handful of screens with nothing to move -- this test's
/// assertions then hold trivially for those, rather than not holding
/// at all).
///
/// The "full-frame render of the same state" comparator is a second,
/// otherwise-untouched `App` built and driven through the exact same
/// setup-plus-mutation as the app under test, then rendered exactly
/// once: a freshly built `Navigator` starts with `force_full_damage:
/// true` (see that field's doc comment), so that single render is
/// guaranteed to be a full repaint -- no separate "full render" code
/// path needs to exist anywhere in production code for this test to
/// use.
#[test]
fn damage_rendered_frame_matches_a_full_frame_render_of_the_same_state_for_every_screen() {
    fn apply_mutation(app: &mut App, freshness: &Freshness) {
        match *freshness {
            Freshness::Static => {
                app.handle_input(vec![NavIntent::Down]);
            }
            Freshness::Live { assert_differs_after, .. } => {
                let micros = u64::try_from(assert_differs_after.as_micros()).expect("test-only duration fits in u64 micros");
                app.tick(micros);
            }
        }
    }

    for (name, build, freshness) in freshness_cases() {
        // The app under test: frame N and frame N+1 both go through
        // the production damage path (the same `App`/`Navigator`, so
        // frame N+1's diff is a real incremental diff against N, not
        // another cache miss).
        let mut app = build();
        app.tick(0);
        let frame_n: Vec<_> = app.render().pixels().collect();

        apply_mutation(&mut app, &freshness);
        let output = app.render();
        let damage = output.damage;
        let frame_n_plus_1: Vec<_> = output.pixels().collect();

        // The comparator, per the doc comment above.
        let mut full = build();
        full.tick(0);
        apply_mutation(&mut full, &freshness);
        let full_frame: Vec<_> = full.render().pixels().collect();

        assert_eq!(
            frame_n_plus_1, full_frame,
            "{name}: a damage-rendered frame differs from a full-frame render of the identical state"
        );

        assert_eq!(
            frame_n.len(),
            frame_n_plus_1.len(),
            "{name}: pixel count must not change frame to frame"
        );
        for (pixel_n, pixel_n_plus_1) in frame_n.iter().zip(frame_n_plus_1.iter()) {
            let point = pixel_n.0;
            if !damage.contains(point) {
                assert_eq!(
                    pixel_n.1, pixel_n_plus_1.1,
                    "{name}: pixel {point:?} outside the reported damage {damage:?} changed anyway"
                );
            }
        }
    }
}

/// The same property over a run of successive incremental frames: after each
/// step the damage-painted framebuffer must equal a full repaint of that
/// state, and nothing outside the reported bands may have moved. Steps move
/// focus (adjacent and far), scroll, and let time pass between them.
#[test]
fn successive_partial_repaints_equal_full_repaints_on_every_screen() {
    enum Step {
        Input(NavIntent),
        Wait(u64),
        Level(u8),
    }
    let steps = [
        Step::Input(NavIntent::Down),
        Step::Input(NavIntent::Down),
        Step::Input(NavIntent::JumpBy(4)),
        Step::Level(220),
        Step::Wait(120_000),
        Step::Input(NavIntent::Up),
        Step::Input(NavIntent::JumpBy(20)),
        Step::Level(40),
        Step::Wait(400_000),
        Step::Input(NavIntent::JumpBy(-20)),
        Step::Input(NavIntent::Right),
        Step::Input(NavIntent::Left),
        Step::Wait(3_000_000),
        Step::Input(NavIntent::Down),
    ];

    // The footer-under-a-list editor, whose Left/Right steps change values.
    fn effect_editor() -> App {
        let mut app = App::new(240, 240);
        open_new_effect_editor(&mut app);
        app
    }

    let mut screens: Vec<_> = freshness_cases().into_iter().map(|(name, build, _)| (name, build)).collect();
    screens.push(("effect editor", effect_editor));

    for (name, build) in screens {
        let mut app = build();
        let mut now = 2;
        app.tick(now);
        let mut previous: Vec<u16> = app.render().as_raw_u16().to_vec();
        for (index, step) in steps.iter().enumerate() {
            match *step {
                Step::Input(intent) => app.handle_input(vec![intent]),
                Step::Wait(micros) => now += micros,
                Step::Level(peak) => app.handle_event(Event::LevelsChanged { peak_l: peak, peak_r: peak / 2, rms_l: peak / 2, rms_r: peak / 4 }),
            }
            app.tick(now);
            let output = app.render();
            let damage = output.damage;
            let partial: Vec<u16> = output.as_raw_u16().to_vec();
            let width = embedded_graphics::prelude::OriginDimensions::size(&*output).width as usize;
            for (offset, (old, new)) in previous.iter().zip(&partial).enumerate() {
                let point = embedded_graphics::prelude::Point::new((offset % width) as i32, (offset / width) as i32);
                assert!(old == new || damage.contains(point), "{name}, step {index}: {point:?} changed outside {damage:?}");
            }
            // Forces a whole-frame repaint of the same state.
            app.mark_dirty();
            let full: Vec<u16> = app.render().as_raw_u16().to_vec();
            let differs = partial.iter().zip(&full).position(|(a, b)| a != b).map(|i| (i % width, i / width));
            assert_eq!(differs, None, "{name}, step {index}: partial repaint differs from full at this pixel; damage {damage:?}");
            previous = full;
        }
    }
}

// ---- The field-ground invariants (design 2026-12-08-field-impl.md section 8):
// the same screens over the house field and a cover field, on a 565 panel and
// composed at blit time for an 18-bit one. The ground is switched on by the
// test-only seam until it ships.

/// A saturated two-way gradient, so the field and accent are far from house.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates and test colours
fn cover_pixels() -> Vec<u8> {
    (0..240u32 * 240).flat_map(|i| [(255 - i / 240) as u8, (i % 240) as u8 / 2, 40]).collect()
}

fn over_field(build: fn() -> App, art666: bool) -> App {
    let mut app = build();
    app.set_field_ground(true);
    app.set_panel_art666(art666);
    app
}

fn render_over_field<'a>(app: &'a mut App, cover: Option<&[u8]>) -> crate::app::RenderOutput<'a> {
    let art = cover.map(|px| IdleArt { pixels: ArtPixels::Rgb888(px), w: 240, h: 240, generation: 1 });
    app.render_with_art(art)
}

/// Sends rows `top..top + rows` to `glass` as the firmware does.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates and test colours
fn blit(app: &App, glass: &mut [u8], top: usize, rows: usize) {
    let width = app.framebuffer.width() as usize;
    let out = &mut glass[top * width * 3..(top + rows) * width * 3];
    if let Some((first, count)) = app.composed_rows() {
        assert!(first as usize <= top && top + rows <= (first + count) as usize);
        assert_eq!(app.compose_rows666(None, top as u32, rows as u32, out), out.len());
    } else {
        for (out, &p) in out.chunks_exact_mut(3).zip(&app.framebuffer_raw()[top * width..(top + rows) * width]) {
            assert!(!is_key(p), "a key in rows that are not composed");
            let [hi, lo] = p.to_be_bytes();
            out.copy_from_slice(&[hi, lo, 0]);
        }
    }
}

/// Every key pixel of an 18-bit frame is in the composed rows and samples to
/// what the 565 compose writes there; the composed frame holds no key.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates and test colours
fn check_keys(app: &App, name: &str) {
    let (width, height) = (app.framebuffer.width(), app.framebuffer.height());
    let keyed = app.framebuffer_raw().to_vec();
    let compositor = Compositor { backdrop: app.backdrop(), art: None, resolve: Resolve::Keys };
    let mut composed = keyed.clone();
    compositor.compose_565(&mut composed, width, 0, height);
    assert!(keyed.iter().any(|&v| is_key(v)), "{name}: no key at all, so nothing was proven");
    let (first, rows) = app.composed_rows().expect("a field frame is composed");
    for (i, (&before, &after)) in keyed.iter().zip(&composed).enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        assert!(!is_key(after), "{name}: key survived the compose at {x},{y}");
        if is_key(before) {
            assert!((first..first + rows).contains(&y), "{name}: key outside the composed rows at {x},{y}");
            assert_eq!(compositor.sample565(x, y, before), after, "{name}: sampler differs at {x},{y}");
        } else {
            assert_eq!(before, after);
        }
    }
}

/// A 565 panel's frames, resolved in place, are pixel for pixel the keyed
/// frames of the 18-bit path put through the 565 compose.
#[allow(clippy::cast_possible_truncation)] // test levels
#[test]
fn in_place_frames_equal_composed_keyed_frames() {
    let cover = cover_pixels();
    let steps = [
        NavIntent::Down,
        NavIntent::Down,
        NavIntent::JumpBy(4),
        NavIntent::Up,
        NavIntent::JumpBy(-20),
        NavIntent::Right,
        NavIntent::Select,
        NavIntent::Down,
        NavIntent::ShortcutY,
        NavIntent::ShortcutX,
        NavIntent::Back,
    ];
    for (name, build, _) in freshness_cases() {
        for (ground, art) in [("house", None), ("cover", Some(cover.as_slice()))] {
            let (mut in_place, mut keyed) = (over_field(build, false), over_field(build, true));
            let mut now = 2;
            for (index, intent) in core::iter::once(None).chain(steps.iter().copied().map(Some)).enumerate() {
                now += 400_000;
                let level = (index * 17 % 90) as u8;
                for app in [&mut in_place, &mut keyed] {
                    if let Some(intent) = intent {
                        app.handle_input(vec![intent]);
                    }
                    app.tick(now);
                    app.handle_event(Event::LevelsChanged { peak_l: level, peak_r: level / 2, rms_l: level / 2, rms_r: level / 4 });
                    render_over_field(app, art);
                }
                let width = keyed.framebuffer.width();
                let mut composed = keyed.framebuffer_raw().to_vec();
                Compositor { backdrop: keyed.backdrop(), art: None, resolve: Resolve::Keys }.compose_565(&mut composed, width, 0, keyed.framebuffer.height());
                let differs = in_place.framebuffer_raw().iter().zip(&composed).position(|(a, b)| a != b).map(|i| (i as u32 % width, i as u32 / width));
                assert_eq!(differs, None, "{name}, {ground}, step {index}");
            }
        }
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates and test colours
#[test]
fn field_ground_partial_repaints_equal_full_ones_on_both_panel_paths() {
    let cover = cover_pixels();
    let steps = [NavIntent::Down, NavIntent::Down, NavIntent::JumpBy(4), NavIntent::Up, NavIntent::JumpBy(-20), NavIntent::Right];
    for (name, build, _) in freshness_cases() {
        for (ground, art) in [("house", None), ("cover", Some(cover.as_slice()))] {
            for art666 in [false, true] {
                let name = format!("{name}, {ground}, art666 {art666}");
                let mut app = over_field(build, art666);
                let size = (app.framebuffer.width() * app.framebuffer.height()) as usize;
                let mut glass = vec![0u8; size * 3];
                let mut now = 2;
                for (index, intent) in core::iter::once(None).chain(steps.iter().copied().map(Some)).enumerate() {
                    if let Some(intent) = intent {
                        app.handle_input(vec![intent]);
                    }
                    now += 120_000;
                    app.tick(now);
                    let damage = render_over_field(&mut app, art).damage;
                    for band in damage.rects() {
                        blit(&app, &mut glass, band.top_left.y as usize, band.size.height as usize);
                    }
                    let partial = app.framebuffer_raw().to_vec();
                    if art666 {
                        check_keys(&app, &name);
                    } else {
                        assert_eq!(app.composed_rows(), None);
                        assert!(!partial.iter().any(|&v| is_key(v)), "{name}, step {index}: key in a 565 frame");
                    }

                    app.mark_dirty();
                    render_over_field(&mut app, art);
                    assert!(partial == app.framebuffer_raw(), "{name}, step {index}: framebuffer differs from a full repaint");
                    let mut full = vec![0u8; size * 3];
                    blit(&app, &mut full, 0, app.framebuffer.height() as usize);
                    assert!(glass == full, "{name}, step {index}: glass differs from a full repaint");
                }
            }
        }
    }
}

#[test]
fn a_new_backdrop_repaints_everything_once_and_art_off_keeps_the_house_field() {
    let cover = cover_pixels();
    let mut app = over_field(|| App::new(240, 240), false);
    let rows = |damage: crate::render::damage::Damage| damage.bounding().size.height;
    render_over_field(&mut app, None);
    let house = app.backdrop().key();
    assert_eq!(rows(render_over_field(&mut app, None).damage), 0);
    assert_eq!(rows(render_over_field(&mut app, Some(&cover)).damage), 240);
    assert_ne!(app.backdrop().key(), house);
    assert_eq!(rows(render_over_field(&mut app, Some(&cover)).damage), 0);
    assert_eq!(app.backdrop().thumbnail(), None, "240 wide has no card thumbnail");
    assert_eq!(rows(render_over_field(&mut app, None).damage), 240);
    assert_eq!(app.backdrop().key(), house);

    app.set_now_playing_settings(NowPlayingSettings { album_art: false, ..NowPlayingSettings::default() });
    render_over_field(&mut app, Some(&cover));
    assert_eq!(app.backdrop().key(), house);
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates and test colours
#[test]
fn a_wide_panel_caches_a_thumbnail_of_the_cover() {
    let cover = cover_pixels();
    let mut app = App::new(320, 240);
    app.set_field_ground(true);
    render_over_field(&mut app, Some(&cover));
    let thumbnail = app.backdrop().thumbnail().expect("320 wide");
    assert_eq!(thumbnail.len(), (THUMB_SIDE * THUMB_SIDE) as usize);
    assert!(!thumbnail.iter().any(|&v| is_key(v)));
    // Red falls down the gradient and green rises across it.
    let red = |x: u32, y: u32| thumbnail[(y * THUMB_SIDE + x) as usize] >> 11;
    let green = |x: u32, y: u32| (thumbnail[(y * THUMB_SIDE + x) as usize] >> 5) & 0x3F;
    assert!(red(0, 0) > red(0, THUMB_SIDE - 1));
    assert!(green(THUMB_SIDE - 1, 0) > green(0, 0));
}

/// "A's liveness and A's label are the same fact." This is the **one
/// central test**, not one per screen -- a per-screen assertion is the
/// exact scatter that caused the bug this rule fixes.
///
/// Two things are checked per screen state, both against
/// [`Screen::focused_activation`] as the single source of truth:
///
/// 1. `Screen::resolve_a` (what the rail actually renders) agrees with
///    `focused_activation().is_some()`. This is a regression tripwire
///    on the *mechanism*: today the two are one call apart by
///    construction (`screen.rs`'s `activate_focused`/`resolve_a` both
///    read `focused_activation`), so this cannot fail without someone
///    reintroducing a second channel for A -- `Box<dyn Widget>` wrapper
///    forwarding is the one gap this line stands guard over.
/// 2. The rendered word matches the assignment table verbatim, which
///    *is* capable of failing on an ordinary per-screen regression
///    (wrong verb, or a screen silently losing its verb).
///
/// Reuses [`freshness_cases`]'s table of screen-state builders rather
/// than hand-rolling a second one -- one table of "every production
/// screen state", not two that can drift apart.
#[test]
fn a_rail_liveness_matches_activation_for_every_screen() {
    fn store_corrupt_boot_devices() -> App {
        let mut app = App::new(240, 240);
        app.handle_event(Event::StoreLoaded { status: StoreStatus::RecordCorrupt });
        open_devices(&mut app);
        app
    }

    // A paired device row focused on Devices -- the `open` row, distinct
    // from `devices_list`'s empty-store "Pair new headphones" row.
    fn devices_list_paired_row_focused() -> App {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([9; 6], "Cans", 1));
        open_devices(&mut app);
        app
    }

    type ActivationCase = (&'static str, fn() -> App, Option<Verb>);

    let mut cases: Vec<ActivationCase> = freshness_cases()
        .into_iter()
        .map(|(name, build, _)| {
            let expected = match name {
                "home, status face" | "home, status face, connected with live out level" => Some(Verb::Exception("devs")),
                "home, menu face" => Some(Verb::Open),
                // `devices_list`'s builder (see `freshness_cases`) has
                // no paired devices, so the only row is "Pair new
                // headphones" -- the `pair` row, not `open`.
                // `devices_list_paired_row_focused` below covers the
                // `open` case with an actual device row focused.
                "devices list" => Some(Verb::Pair),
                "forget picker" => Some(Verb::Select),
                "forget confirm" => Some(Verb::Forget),
                "device detail" => None,
                // Settings' first row ("BUFFER", bead `pico-link-8pp1.2`
                // S4) is a focusable `Action` row that pushes a picker, so
                // `A` is live: a real destination behind a row means `A`
                // must say so.
                "settings" => Some(Verb::Open),
                "wizard: scanning" => Some(Verb::Pair),
                "wizard: nothing found" => Some(Verb::Scan),
                "wizard: connecting" | "wizard: not responding" | "wizard: failed" | "wizard: succeeded" => None,
                other => panic!(
                    "{other}: no expected A-verb entry in this test -- add one from design doc \
                     .planning/design/2026-09-02-a-button-label-rule.md section 4's assignment table, don't skip it"
                ),
            };
            (name, build, expected)
        })
        .collect();
    // No devices survive a corrupt store, so (like `devices_list`) the
    // only row is "Pair new headphones" -- `pair`, not `open`. This
    // case covers a Devices screen with A silent, not a different verb.
    cases.push(("store-corrupt boot, devices", store_corrupt_boot_devices, Some(Verb::Pair)));
    cases.push(("devices list, paired row focused", devices_list_paired_row_focused, Some(Verb::Open)));

    for (name, build, expected) in cases {
        let app = build();
        let screen = app.navigator.current();
        let rendered_live = matches!(screen.resolve_a(), ButtonLabel::Live(_));
        let activation = screen.focused_activation();

        assert_eq!(
            rendered_live,
            activation.is_some(),
            "{name}: rail A liveness ({rendered_live}) disagrees with focused_activation \
             ({activation:?}) -- design rule 4 says these are the same fact"
        );
        assert_eq!(
            activation, expected,
            "{name}: A's verb is {activation:?}, expected {expected:?} per design doc section 4's assignment table"
        );
    }
}

/// `pico-link-rt4x`: Home's rail words do what they say. The knob push is
/// the same `Select` as A, so it is covered by the A half.
#[test]
fn home_rail_words_match_behaviour_on_both_faces() {
    let mut app = App::new(240, 240);
    assert_eq!(app.navigator.current().focused_activation(), Some(Verb::Exception("devs")));
    app.handle_input(vec![NavIntent::Select]);
    assert_eq!(app.current_screen_title(), super::DEVICES_TITLE);
    app.handle_input(vec![NavIntent::Back]);
    assert!(app.on_home_status_face(), "B from Devices returns to the status face");

    // "menu"
    app.handle_input(vec![NavIntent::ShortcutY]);
    assert_eq!(app.navigator_depth(), 1);
    assert_eq!(app.home_face_for_test(), super::HomeFace::Menu);
    assert_eq!(app.navigator.current().focused_activation(), Some(Verb::Open));
    // Y is inert on the menu face.
    app.handle_input(vec![NavIntent::ShortcutY]);
    assert_eq!(app.navigator_depth(), 1);
    assert_eq!(app.home_face_for_test(), super::HomeFace::Menu);
}

// ---- The volume toast (design 2026-12-10-volume-toast.md 10.3, Test R): every
// frame of a toast's life, painted incrementally, equals a forced full
// repaint of the same state, and the restore frame equals an app that never
// had a toast.

#[derive(Clone, Copy)]
enum Beat {
    /// A volume reading (level, muted) at the given ms.
    Volume(u8, bool),
    Mic(bool),
    Battery(u8),
    Wait,
}

fn toast_script() -> Vec<(u64, Beat)> {
    vec![
        (100, Beat::Volume(71, false)),   // appears: Enter1
        (120, Beat::Volume(73, false)),   // a repeat during Enter1: no re-slide
        (140, Beat::Wait),                // Enter2
        (180, Beat::Wait),                // Rest
        (600, Beat::Wait),                // hold
        (700, Beat::Volume(77, false)),   // second step
        (800, Beat::Mic(true)),           // the chip arrives under the toast
        (900, Beat::Battery(40)),         // costs nothing
        (1000, Beat::Volume(0, true)),    // muted: amber words
        (1100, Beat::Volume(90, false)),  // back to a level
        (1200, Beat::Mic(false)),
        (2600, Beat::Wait),               // hold end: Exit1
        (2620, Beat::Volume(95, false)),  // a step during the exit: re-enter from Enter2
        (2660, Beat::Wait),               // Rest again
        (4120, Beat::Wait),               // Exit1
        (4160, Beat::Wait),               // gone: the line returns
        (4200, Beat::Wait),
    ]
}

/// Where a navigator toast test stands: the Devices list, Home's menu face,
/// or a Settings page (the same strip over different content).
#[derive(Clone, Copy, Debug)]
enum Page {
    Devices,
    Menu,
    Settings,
}

fn toast_app_on(page: Page, width: u32, field: bool, art666: bool) -> App {
    let mut app = App::new(width, 240);
    app.set_field_ground(field);
    app.set_panel_art666(art666);
    match page {
        Page::Devices => open_devices(&mut app),
        Page::Menu => app.handle_input(vec![NavIntent::ShortcutY]),
        Page::Settings => app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]),
    }
    app
}

fn toast_app(width: u32, field: bool, art666: bool) -> App {
    toast_app_on(Page::Devices, width, field, art666)
}

fn apply_beat(app: &mut App, beat: Beat, with_volume: bool) {
    match beat {
        Beat::Volume(level, muted) if with_volume => app.on_volume_changed(level, muted, VolumeSource::Host),
        Beat::Volume(..) | Beat::Wait => {}
        Beat::Mic(on) => app.handle_event(Event::VoiceStateChanged(if on { VoiceState::On(VoiceCodec::Msbc) } else { VoiceState::Off })),
        Beat::Battery(p) => app.handle_event(Event::BatteryChanged { percent: Some(p) }),
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates
#[test]
fn volume_toast_frames_equal_forced_repaints_and_the_restore_equals_no_toast() {
  for page in [Page::Devices, Page::Menu, Page::Settings] {
    let script = toast_script();
    let mut toast_frames = 0;
    let mut seen = Vec::new();
    for width in [240, 320] {
        for field in [true, false] {
            for art666 in [false, true] {
                let name = format!("{page:?} {width} field {field} art666 {art666}");
                let mut app = toast_app_on(page, width, field, art666);
                // The first reading, before the script: it never toasts.
                app.on_volume_changed(64, false, VolumeSource::Host);
                let size = (app.framebuffer.width() * app.framebuffer.height()) as usize;
                let mut glass = vec![0u8; size * 3];
                let rows = app.framebuffer.height() as usize;
                app.tick(1_000);
                for band in app.render().damage.rects() {
                    blit(&app, &mut glass, band.top_left.y as usize, band.size.height as usize);
                }
                for (index, &(ms, beat)) in script.iter().enumerate() {
                    app.tick(ms * 1000);
                    apply_beat(&mut app, beat, true);
                    let live = app.volume_toast(Instant::from_micros(ms * 1000));
                    seen.extend(live.map(|t| t.phase));
                    toast_frames += usize::from(live.is_some());
                    let damage = app.render().damage;
                    for band in damage.rects() {
                        blit(&app, &mut glass, band.top_left.y as usize, band.size.height as usize);
                    }
                    assert!(damage.rects().iter().all(|r| r.top_left.y + r.size.height as i32 <= 24), "{name}, beat {index}: below the strip");
                    let partial = app.framebuffer_raw().to_vec();
                    if art666 && field {
                        check_keys(&app, &name);
                    } else {
                        assert!(!partial.iter().any(|&v| is_key(v)), "{name}, beat {index}: a key in a frame that is not composed");
                    }
                    app.mark_dirty();
                    app.render();
                    assert!(partial == app.framebuffer_raw(), "{name}, beat {index}: framebuffer differs from a full repaint");
                    let mut full = vec![0u8; size * 3];
                    blit(&app, &mut full, 0, rows);
                    assert!(glass == full, "{name}, beat {index}: glass differs from a full repaint");
                }
                assert!(!app.volume_toast(Instant::from_micros(4_200_000)).is_some(), "{name}: the toast is over");

                // C never had a toast: the final volume was its first reading.
                let mut never = toast_app_on(page, width, field, art666);
                never.on_volume_changed(115, false, VolumeSource::Host);
                never.tick(1_000);
                never.render();
                for &(ms, beat) in &script {
                    never.tick(ms * 1000);
                    apply_beat(&mut never, beat, false);
                    never.render();
                }
                assert!(never.volume_toast(Instant::from_micros(4_200_000)).is_none());
                let mut want = vec![0u8; size * 3];
                blit(&never, &mut want, 0, rows);
                assert!(glass == want, "{name}: the restore frame differs from an app that never had a toast");
            }
        }
    }
    // 2 widths x 2 grounds x 2 paths x the beats with a live toast.
    assert!(toast_frames >= 8 * 7, "only {toast_frames} toast frames ran");
    for phase in [ToastPhase::Enter1, ToastPhase::Enter2, ToastPhase::Rest, ToastPhase::Exit1] {
        assert!(seen.contains(&phase), "the script never painted {phase:?}");
    }
  }
}

// ---- Test R on the album surfaces (T3): Cover over bright and dark art,
// Split with and without art, Text. The strip is the toast's own region and the
// art under it must come back exactly.

use super::idle_bar_tests::{view, Look};

/// A banded image of the size the view wants (a lit top edge, so the strip
/// area holds real art), bright or dark.
#[allow(clippy::cast_possible_truncation)] // 8-bit colour from small coordinates
fn album_art_of(app: &App, dark: bool) -> Option<(Vec<u8>, u16, u16)> {
    let want = app.idle_art_wanted()?;
    let (w, h) = (usize::from(want.w), usize::from(want.h));
    let base: u8 = if dark { 18 } else { 200 };
    let px = (0..w * h).flat_map(|i| [base + ((i % w) * 40 / w) as u8, base + ((i / w) * 40 / h) as u8, base + (((i % w) / 8 + (i / w) / 8) % 2 * 12) as u8]).collect();
    Some((px, want.w, want.h))
}

fn render_album<'a>(app: &'a mut App, art: Option<&(Vec<u8>, u16, u16)>) -> crate::app::RenderOutput<'a> {
    let art = art.map(|(px, w, h)| IdleArt { pixels: ArtPixels::Rgb888(px), w: *w, h: *h, generation: 1 });
    app.render_with_art(art)
}

fn album_app(width: u32, look: Look, with_art: bool, field: bool, art666: bool) -> App {
    let mut app = view(width, look, false, false);
    if look != Look::Text && !with_art {
        app.set_np_art_capable(false);
    }
    app.set_field_ground(field);
    app.set_panel_art666(art666);
    app
}

/// [`blit`] for an idle frame that was rendered with `art`.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates and test colours
fn blit_art(app: &App, art: Option<&(Vec<u8>, u16, u16)>, glass: &mut [u8], top: usize, rows: usize) {
    let width = app.framebuffer.width() as usize;
    let out = &mut glass[top * width * 3..(top + rows) * width * 3];
    if let Some((first, count)) = app.composed_rows() {
        assert!(first as usize <= top && top + rows <= (first + count) as usize);
        let art = art.map(|(px, w, h)| IdleArt { pixels: ArtPixels::Rgb888(px), w: *w, h: *h, generation: 1 });
        assert_eq!(app.compose_rows666(art, top as u32, rows as u32, out), out.len());
    } else {
        blit(app, glass, top, rows);
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss)] // panel coordinates
#[test]
fn album_toast_frames_equal_forced_repaints_and_the_restore_equals_no_toast() {
    let script = toast_script();
    let mut toast_frames = 0;
    let mut seen = Vec::new();
    // (name, look, art supplied, dark art)
    let surfaces = [
        ("cover bright", Look::Cover, true, false),
        ("cover dark", Look::Cover, true, true),
        ("split art", Look::Split, true, false),
        ("split no art", Look::Split, false, false),
        ("text", Look::Text, false, false),
    ];
    for width in [240, 320] {
        for field in [true, false] {
            for art666 in [false, true] {
                for (surface, look, with_art, dark) in surfaces {
                    let name = format!("{surface} {width} field {field} art666 {art666}");
                    let mut app = album_app(width, look, with_art, field, art666);
                    let art = if with_art { album_art_of(&app, dark) } else { None };
                    assert_eq!(art.is_some(), with_art, "{name}: fixture");
                    let size = (app.framebuffer.width() * app.framebuffer.height()) as usize;
                    let rows = app.framebuffer.height() as usize;
                    let mut glass = vec![0u8; size * 3];
                    app.tick(1_000);
                    for band in render_album(&mut app, art.as_ref()).damage.rects() {
                        blit_art(&app, art.as_ref(), &mut glass, band.top_left.y as usize, band.size.height as usize);
                    }
                    for (index, &(ms, beat)) in script.iter().enumerate() {
                        app.tick(ms * 1000);
                        apply_beat(&mut app, beat, true);
                        let live = app.volume_toast(Instant::from_micros(ms * 1000));
                        seen.extend(live.map(|t| t.phase));
                        toast_frames += usize::from(live.is_some());
                        let damage = render_album(&mut app, art.as_ref()).damage;
                        for band in damage.rects() {
                            blit_art(&app, art.as_ref(), &mut glass, band.top_left.y as usize, band.size.height as usize);
                        }
                        let partial = app.framebuffer_raw().to_vec();
                        if art666 && (field || with_art) {
                            check_keys(&app, &name);
                        } else {
                            assert!(!partial.iter().any(|&v| is_key(v)), "{name}, beat {index}: a key in a frame that is not composed");
                        }
                        app.mark_dirty();
                        render_album(&mut app, art.as_ref());
                        assert!(partial == app.framebuffer_raw(), "{name}, beat {index}: framebuffer differs from a full repaint");
                        let mut full = vec![0u8; size * 3];
                        blit_art(&app, art.as_ref(), &mut full, 0, rows);
                        assert!(glass == full, "{name}, beat {index}: glass differs from a full repaint");
                    }
                    assert!(app.volume_toast(Instant::from_micros(4_200_000)).is_none(), "{name}: the toast is over");

                    // C never had a toast: the final volume was its first reading.
                    let mut never = album_app(width, look, with_art, field, art666);
                    never.on_volume_changed(90, false, VolumeSource::Host);
                    never.tick(1_000);
                    render_album(&mut never, art.as_ref());
                    for &(ms, beat) in &script {
                        never.tick(ms * 1000);
                        apply_beat(&mut never, beat, false);
                        render_album(&mut never, art.as_ref());
                    }
                    let mut want = vec![0u8; size * 3];
                    blit_art(&never, art.as_ref(), &mut want, 0, rows);
                    assert!(glass == want, "{name}: the restore frame differs from an app that never had a toast");
                }
            }
        }
    }
    assert!(toast_frames >= 5 * 8 * 7, "only {toast_frames} toast frames ran");
    for phase in [ToastPhase::Enter1, ToastPhase::Enter2, ToastPhase::Rest, ToastPhase::Exit1] {
        assert!(seen.contains(&phase), "the script never painted {phase:?}");
    }
}

// ---- Test N / R for D5 (T7): the amber MUTE / 0 in a navigator status line.

#[test]
fn a_silenced_status_line_damages_only_the_strip_and_restores_exactly() {
    for page in [Page::Devices, Page::Menu, Page::Settings] {
        for width in [240, 320] {
            for art666 in [false, true] {
                for (level, muted) in [(0u8, true), (0, false)] {
                    let name = format!("{page:?} {width} art666 {art666} level {level} muted {muted}");
                    let mut app = toast_app_on(page, width, true, art666);
                    app.on_volume_changed(64, false, VolumeSource::Host);
                    app.tick(1_000);
                    app.render();
                    let audible = app.framebuffer_raw().to_vec();
                    let mut changed = false;
                    // Silence it, ride out the toast, then restore the level.
                    for (ms, vol) in [(100u64, Some((level, muted))), (140, None), (180, None), (800, None), (4_000, None), (4_040, None), (4_100, None), (4_200, Some((64, false))), (4_240, None), (8_000, None), (8_040, None), (8_100, None)] {
                        app.tick(ms * 1000);
                        if let Some((l, m)) = vol {
                            app.on_volume_changed(l, m, VolumeSource::Host);
                        }
                        let damage = app.render().damage;
                        assert!(damage.rects().iter().all(|r| r.top_left.y + r.size.height as i32 <= 24), "{name} at {ms}: below the strip");
                        let partial = app.framebuffer_raw().to_vec();
                        app.mark_dirty();
                        app.render();
                        assert!(partial == app.framebuffer_raw(), "{name} at {ms}: incremental differs from a full repaint");
                        if ms == 4_100 {
                            // The toast is gone; the line shows the indicator.
                            assert!(app.volume_toast(Instant::from_micros(ms * 1000)).is_none(), "{name}: toast still live");
                            assert!(partial != audible, "{name}: nothing marks the silenced line");
                            changed = true;
                            // Restore equals an app that was silenced from the start.
                            let mut never = toast_app_on(page, width, true, art666);
                            never.on_volume_changed(level, muted, VolumeSource::Host);
                            never.tick(ms * 1000);
                            never.render();
                            assert!(never.framebuffer_raw() == &partial[..], "{name}: restore differs from a never-toasted silenced app");
                        }
                        if ms == 8_100 {
                            assert!(partial == audible, "{name}: unmuting leaves a trace");
                        }
                    }
                    assert!(changed);
                }
            }
        }
    }
}

// ---- Row finality (F3a, bead pico-link-cdej): tests A, B, D, E, F of
// .planning/design/2026-12-10-row-finality.md section 5.

mod finality {
    use super::*;
    use crate::render::finality::{probe, FrameOpen, RowSink};
    use alloc::rc::Rc;
    use core::cell::RefCell;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Ev {
        Open(usize),
        Release(u16),
    }

    struct Rec(Rc<RefCell<Vec<Ev>>>);
    impl RowSink for Rec {
        fn open(&mut self, frame: &FrameOpen<'_>) {
            self.0.borrow_mut().push(Ev::Open(frame.damage.rects().len()));
        }
        fn release(&mut self, y: u16) {
            self.0.borrow_mut().push(Ev::Release(y));
        }
    }

    struct Frame {
        name: String,
        fb: Vec<u16>,
        events: Vec<Ev>,
        violations: Vec<(usize, usize)>,
        damaged: bool,
        keys: bool,
        height: u16,
        top_rows: u32,
    }

    /// Renders one frame of `app` with a recording sink and the watch armed.
    fn frame(out: &mut Vec<Frame>, name: String, app: &mut App, keys: bool) {
        let log = Rc::new(RefCell::new(Vec::new()));
        app.set_row_sink(Some(alloc::boxed::Box::new(Rec(log.clone()))));
        probe::watch_reset();
        let damage = app.render().damage;
        let events = log.borrow().clone();
        out.push(Frame {
            name,
            fb: app.framebuffer_raw().to_vec(),
            events,
            violations: probe::violations(),
            damaged: !damage.rects().is_empty(),
            keys,
            height: app.framebuffer.height() as u16,
            top_rows: damage.bounding().size.height,
        });
    }

    /// Every navigator scene of the golden set (the freshness table, both
    /// panel modes, scripted steps) and every toast phase on three pages,
    /// both widths, both grounds, both panel modes.
    #[allow(clippy::cast_possible_truncation)] // panel coordinates
    fn run_all() -> Vec<Frame> {
        let mut out = Vec::new();
        let steps = [NavIntent::Down, NavIntent::Down, NavIntent::JumpBy(4), NavIntent::Up, NavIntent::JumpBy(-20), NavIntent::Right];
        for (case, build, _) in freshness_cases() {
            for art666 in [false, true] {
                let mut app = over_field(build, art666);
                let mut now = 2;
                for (index, intent) in core::iter::once(None).chain(steps.iter().copied().map(Some)).enumerate() {
                    if let Some(intent) = intent {
                        app.handle_input(vec![intent]);
                    }
                    now += 120_000;
                    app.tick(now);
                    frame(&mut out, format!("{case} art666 {art666} step {index}"), &mut app, art666);
                    // A full repaint of the same state.
                    app.mark_dirty();
                    frame(&mut out, format!("{case} art666 {art666} step {index} full"), &mut app, art666);
                }
            }
        }
        for page in [Page::Devices, Page::Menu, Page::Settings] {
            for width in [240, 320] {
                for field in [true, false] {
                    for art666 in [false, true] {
                        let mut app = toast_app_on(page, width, field, art666);
                        app.on_volume_changed(64, false, VolumeSource::Host);
                        app.tick(1_000);
                        frame(&mut out, format!("toast {page:?} {width} {field} {art666} first"), &mut app, art666);
                        for (index, &(ms, beat)) in toast_script().iter().enumerate() {
                            app.tick(ms * 1000);
                            apply_beat(&mut app, beat, true);
                            frame(&mut out, format!("toast {page:?} {width} {field} {art666} beat {index}"), &mut app, art666);
                        }
                    }
                }
            }
        }
        out
    }

    /// Runs `run_all` in a paint order and floor mode, then restores defaults.
    fn run_with(order: probe::Order, enforce: bool) -> Vec<Frame> {
        probe::set_order(order);
        probe::ENFORCE.with(|c| c.set(enforce));
        let frames = run_all();
        probe::set_order(probe::Order::New);
        probe::ENFORCE.with(|c| c.set(true));
        frames
    }

    fn assert_same_pixels(a: &[Frame], b: &[Frame], what: &str) {
        assert_eq!(a.len(), b.len());
        assert!(a.len() > 200, "{what}: only {} frames ran", a.len());
        for (x, y) in a.iter().zip(b) {
            let first = x.fb.iter().zip(&y.fb).position(|(p, q)| p != q);
            assert!(first.is_none(), "{what}: {}: first differing pixel index {:?} (x {}, y {})", x.name, first, first.map_or(0, |i| i % 240), first.map_or(0, |i| i / 240));
        }
    }

    // Test A: releases honoured vs ignored, and new order vs old order.
    #[test]
    fn a_floor_that_is_honoured_changes_no_pixel() {
        let honoured = run_with(probe::Order::New, true);
        let ignored = run_with(probe::Order::New, false);
        assert_same_pixels(&honoured, &ignored, "honoured vs ignored");
    }

    #[test]
    fn the_new_paint_order_is_byte_identical_to_the_old_one() {
        let new = run_with(probe::Order::New, true);
        let old = run_with(probe::Order::Old, true);
        assert_same_pixels(&new, &old, "new order vs old order");
    }

    // Test B: nothing below a watermark is ever written, with the floor off
    // so a violation would land rather than be dropped.
    #[test]
    fn no_pixel_is_written_below_a_watermark() {
        let frames = run_with(probe::Order::New, false);
        let early = frames.iter().filter(|f| f.events.iter().any(|e| matches!(e, Ev::Release(y) if *y < f.height))).count();
        assert!(early > 40, "only {early} frames released early: the watch checked nothing");
        for f in &frames {
            assert!(f.violations.is_empty(), "{}: a row changed below watermark: {:?}", f.name, f.violations);
        }
    }

    // Test D: the protocol.
    #[test]
    fn the_release_protocol_holds_on_every_frame() {
        let frames = run_with(probe::Order::New, true);
        let (mut with_damage, mut early) = (0, 0);
        for f in &frames {
            if !f.damaged {
                assert!(f.events.is_empty(), "{}: events on a frame with no damage: {:?}", f.name, f.events);
                continue;
            }
            with_damage += 1;
            assert!(matches!(f.events.first(), Some(Ev::Open(n)) if *n >= 1), "{}: open first: {:?}", f.name, f.events);
            assert_eq!(f.events.iter().filter(|e| matches!(e, Ev::Open(_))).count(), 1, "{}: open once", f.name);
            let releases: Vec<u16> = f.events.iter().filter_map(|e| if let Ev::Release(y) = e { Some(*y) } else { None }).collect();
            assert!(releases.windows(2).all(|w| w[0] <= w[1]), "{}: not monotone: {releases:?}", f.name);
            assert_eq!(releases.last(), Some(&f.height), "{}: last release is the height: {releases:?}", f.name);
            assert_eq!(releases.iter().filter(|&&y| y == f.height).count(), 1, "{}: nothing after the close: {releases:?}", f.name);
            let early_here = releases.len() > 1;
            if early_here {
                early += 1;
                assert!(f.keys, "{}: an early release on a 565 panel", f.name);
                assert_eq!(releases[0], 24, "{}: the early release is the strip", f.name);
            } else {
                assert!(!f.keys || f.top_rows == 0 || releases == [f.height], "{}: {releases:?}", f.name);
            }
        }
        assert!(with_damage > 200 && early > 40, "{with_damage} frames with damage, {early} early: the run proved nothing");
    }

    #[test]
    fn album_frames_release_only_at_the_end() {
        for look in [Look::Cover, Look::Split, Look::Text] {
            for art666 in [false, true] {
                let mut app = album_app(240, look, false, true, art666);
                let mut out = Vec::new();
                app.tick(1_000);
                frame(&mut out, format!("{look:?}"), &mut app, art666);
                let f = &out[0];
                assert!(f.damaged);
                assert_eq!(f.events, [Ev::Open(1), Ev::Release(240)], "{look:?} art666 {art666}");
            }
        }
    }

    // Test E: moving the strip after release(24) fails B (floor off) and A
    // (floor on: the strip is dropped); releasing before the rail does too.
    #[test]
    fn swapping_the_strip_after_the_release_is_caught() {
        for order in [probe::Order::StripAfterRelease, probe::Order::ReleaseTooEarly] {
            let good = run_with(probe::Order::New, true);
            let enforced = run_with(order, true);
            let dropped = good.iter().zip(&enforced).filter(|(g, m)| g.fb != m.fb).count();
            assert!(dropped > 40, "{order:?}: the floor dropped the late strip in only {dropped} frames");
            let recorded = run_with(order, false);
            let bad = recorded.iter().filter(|f| !f.violations.is_empty()).count();
            assert!(bad > 40, "{order:?}: the watch saw a write below the watermark in only {bad} frames");
        }
    }

    // Test F: watermarks advance in the expected steps for a full frame.
    #[test]
    fn full_home_menu_and_list_frames_release_the_strip_then_the_frame() {
        for (case, build) in [("home", (|| App::new(240, 240)) as fn() -> App), ("menu", || {
            let mut app = App::new(240, 240);
            app.handle_input(vec![NavIntent::ShortcutY]);
            app
        }), ("list", || {
            let mut app = App::new(240, 240);
            open_devices(&mut app);
            app
        })] {
            let mut app = over_field(build, true);
            let mut out = Vec::new();
            app.tick(1_000);
            frame(&mut out, case.into(), &mut app, true);
            // Home's hero is one release (F4b); the menu and the list release per slot.
            let releases: Vec<u16> = out[0].events.iter().filter_map(|e| if let Ev::Release(y) = e { Some(*y) } else { None }).collect();
            let want = match case { "home" => 2, "list" => 3, _ => 5 };
            assert!(releases.len() >= want && releases[0] == 24 && releases.last() == Some(&240), "{case}: {releases:?}");
        }
    }

    // Test C (bead pico-link-0t5h): composing a row range when it is released
    // equals composing it after the frame has rendered. This is what the
    // device's core-1 chase relies on. The sink reads the framebuffer through
    // the raw pointer in `ComposeFrame`, rows below the watermark only, as the
    // consumer contract says; the test is single-threaded.
    struct Chase {
        shared: Rc<RefCell<ChaseLog>>,
        compose: Option<(crate::render::backdrop::Compositor<'static>, *const u16, u32)>,
        rects: Vec<(u32, u32)>,
        done: u16,
    }
    #[derive(Default)]
    struct ChaseLog {
        /// Composed bytes per panel row at its release.
        rows: Vec<(u32, Vec<u8>)>,
        early_rows: usize,
        opens: usize,
        no_compose: usize,
    }
    impl RowSink for Chase {
        fn open(&mut self, frame: &FrameOpen<'_>) {
            self.rects = frame.damage.rects().iter().map(|r| (r.top_left.y as u32, r.top_left.y as u32 + r.size.height)).collect();
            self.done = 0;
            self.shared.borrow_mut().opens += 1;
            self.compose = frame.compose.map(|c| {
                // SAFETY: test only; the compositor borrows the app's backdrop, which render does not touch.
                let comp = unsafe { core::mem::transmute::<crate::render::backdrop::Compositor<'_>, crate::render::backdrop::Compositor<'static>>(c.compositor) };
                (comp, c.fb, c.width)
            });
            if self.compose.is_none() {
                self.shared.borrow_mut().no_compose += 1;
            }
        }
        fn release(&mut self, y: u16) {
            let Some((comp, fb, width)) = self.compose else { return };
            let (from, to) = (u32::from(self.done), u32::from(y));
            self.done = y;
            for &(t, b) in &self.rects {
                let (lo, hi) = (from.max(t), to.min(b));
                if lo >= hi {
                    continue;
                }
                let mut out = vec![0u8; (hi - lo) as usize * width as usize * 3];
                // SAFETY: rows lo..hi lie below the watermark: nothing writes them again this frame.
                let src = unsafe { core::slice::from_raw_parts(fb.add((lo * width) as usize), ((hi - lo) * width) as usize) };
                let n = comp.compose_rows666_src(src, width, lo, hi - lo, &mut out);
                assert_eq!(n, out.len());
                let mut log = self.shared.borrow_mut();
                if y < 240 {
                    log.early_rows += (hi - lo) as usize;
                }
                for r in 0..(hi - lo) {
                    let o = r as usize * width as usize * 3;
                    log.rows.push((lo + r, out[o..o + width as usize * 3].to_vec()));
                }
            }
        }
    }

    #[test]
    fn composing_at_release_equals_composing_after_the_render() {
        let steps = [NavIntent::Down, NavIntent::JumpBy(4), NavIntent::Up, NavIntent::Right];
        let (mut checked, mut early, mut frames) = (0usize, 0usize, 0usize);
        for (case, build, _) in freshness_cases() {
            let mut app = over_field(build, true);
            let mut now = 2;
            for (index, intent) in core::iter::once(None).chain(steps.iter().copied().map(Some)).enumerate() {
                if let Some(intent) = intent {
                    app.handle_input(vec![intent]);
                }
                now += 120_000;
                app.tick(now);
                for full in [false, true] {
                    if full {
                        app.mark_dirty();
                    }
                    let shared = Rc::new(RefCell::new(ChaseLog::default()));
                    app.set_row_sink(Some(alloc::boxed::Box::new(Chase { shared: shared.clone(), compose: None, rects: Vec::new(), done: 0 })));
                    let damaged = !app.render().damage.rects().is_empty();
                    app.set_row_sink(None);
                    let log = shared.borrow();
                    if !damaged {
                        assert_eq!(log.opens, 0);
                        continue;
                    }
                    frames += 1;
                    assert_eq!(log.opens, 1, "{case} step {index}");
                    assert_eq!(log.no_compose, 0, "{case} step {index}: the field frame must carry its compose description at open");
                    let mut out = vec![0u8; 240 * 3 * 320];
                    for (y, bytes) in &log.rows {
                        let n = app.compose_rows666(None, *y, 1, &mut out);
                        assert_eq!(n, bytes.len(), "{case} step {index} row {y}");
                        assert_eq!(&out[..n], &bytes[..], "{case} step {index} full {full}: row {y} composed at release differs from composed after render");
                    }
                    checked += log.rows.len();
                    early += log.early_rows;
                }
            }
        }
        assert!(frames > 40 && checked > 5_000 && early > 500, "frames {frames} rows {checked} early {early}: the test proved nothing");
    }
    // ---- F4a (bead pico-link-y8tf): per-slot release. ----

    /// An app on `page` with seven paired devices whose names are long enough
    /// to need the ellipsis, so the Devices list scrolls.
    fn slot_app(page: Page, width: u32, field: bool, art666: bool) -> App {
        let mut app = App::new(width, 240);
        app.set_field_ground(field);
        app.set_panel_art666(art666);
        for i in 0..7u8 {
            app.handle_event(upsert([i + 1; 6], &format!("Headphones with a very long name number {i}"), u32::from(i) + 1));
        }
        match page {
            Page::Devices => open_devices(&mut app),
            Page::Menu => app.handle_input(vec![NavIntent::ShortcutY]),
            Page::Settings => app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]),
        }
        app
    }

    fn releases_of(f: &Frame) -> Vec<u16> {
        f.events.iter().filter_map(|e| if let Ev::Release(y) = e { Some(*y) } else { None }).collect()
    }

    // Test F (F4a): the watermark steps per slot on a full frame of the menu,
    // Settings and Devices, at both widths, on both grounds.
    #[test]
    fn menu_settings_and_devices_release_per_slot() {
        for page in [Page::Menu, Page::Settings, Page::Devices] {
            for width in [240, 320] {
                for field in [true, false] {
                    let mut app = slot_app(page, width, field, true);
                    app.tick(1_000);
                    let mut out = Vec::new();
                    frame(&mut out, String::new(), &mut app, true);
                    let r = releases_of(&out[0]);
                    let name = format!("{page:?} {width} field {field}: {r:?}");
                    assert!(r.windows(2).all(|w| w[0] <= w[1]) && r.last() == Some(&240), "{name}");
                    if field {
                        assert_eq!(r[0], 24, "{name}");
                        assert!(r.len() >= 5, "{name}: the watermark passes {} values", r.len());
                        // Every slot but the last 40 rows is released early: the rest is the one wait.
                        assert!(r.iter().filter(|&&y| y < 240).count() >= 4, "{name}");
                    }
                }
            }
        }
    }

    /// Frames of one app per configuration, in lockstep with the same input.
    #[derive(Clone, Copy)]
    struct Mode {
        order: probe::Order,
        slot: bool,
        enforce: bool,
    }

    fn render_in(app: &mut App, mode: Mode) -> (Vec<u16>, Vec<(usize, usize)>) {
        probe::set_order(mode.order);
        probe::ENFORCE.with(|c| c.set(mode.enforce));
        probe::SLOT_RELEASE.with(|c| c.set(mode.slot));
        probe::watch_reset();
        app.render();
        let out = (app.framebuffer_raw().to_vec(), probe::violations());
        probe::set_order(probe::Order::New);
        probe::ENFORCE.with(|c| c.set(true));
        probe::SLOT_RELEASE.with(|c| c.set(true));
        out
    }

    /// Seeded random walk: every frame of the main-equivalent order (old
    /// paint order, no per-slot release), the new one honoured, and the new
    /// one with the floor ignored must be byte-identical; with the floor
    /// ignored no write may land below a watermark.
    #[test]
    fn per_slot_release_is_byte_identical_to_main_on_a_random_walk() {
        let reference = Mode { order: probe::Order::Old, slot: false, enforce: true };
        let honoured = Mode { order: probe::Order::New, slot: true, enforce: true };
        let ignored = Mode { order: probe::Order::New, slot: true, enforce: false };
        let (mut frames, mut early_frames) = (0usize, 0usize);
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        for page in [Page::Menu, Page::Settings, Page::Devices] {
            for width in [240, 320] {
                for field in [true, false] {
                    for art666 in [true, false] {
                        let build = || slot_app(page, width, field, art666);
                        let (mut r, mut h, mut i) = (build(), build(), build());
                        let mut now = 1_000u64;
                        for step in 0..60 {
                            let intent = match next(9) {
                                0 | 1 => Some(NavIntent::Down),
                                2 => Some(NavIntent::Up),
                                3 => Some(NavIntent::JumpBy(next(9) as i16 - 4)),
                                4 => Some(NavIntent::KnobCw),
                                5 => Some(NavIntent::KnobCcw),
                                _ => None,
                            };
                            let volume = (next(7) == 0).then(|| (next(101) as u8, next(4) == 0));
                            let full = next(10) == 0;
                            now += 30_000 + next(250) * 1000;
                            for app in [&mut r, &mut h, &mut i] {
                                if let Some(intent) = intent {
                                    app.handle_input(vec![intent]);
                                }
                                if let Some((level, muted)) = volume {
                                    app.on_volume_changed(level, muted, VolumeSource::Host);
                                }
                                app.tick(now);
                                if full {
                                    app.mark_dirty();
                                }
                            }
                            let (fr, _) = render_in(&mut r, reference);
                            let (fh, _) = render_in(&mut h, honoured);
                            let (fi, bad) = render_in(&mut i, ignored);
                            let name = format!("{page:?} {width} field {field} art666 {art666} step {step}");
                            assert!(fr == fh, "{name}: honoured differs from main");
                            assert!(fr == fi, "{name}: ignored floor differs from main");
                            assert!(bad.is_empty(), "{name}: a write below a watermark: {bad:?}");
                            frames += 1;
                            if art666 && field {
                                early_frames += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(frames == 3 * 2 * 2 * 2 * 60 && early_frames > 200, "{frames} frames");
    }
}
