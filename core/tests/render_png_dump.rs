//! Integration test proving the render core end-to-end, independent of
//! `examples/render_scene.rs` (which is for humans to eyeball; this is for
//! CI). Builds the same "titled screen + short vertical list" scene,
//! renders it into a `FrameBuffer565`, dumps it to a PNG in a scratch
//! directory (proving the framebuffer's pixel data round-trips through a
//! real image encoder, not just that `render()` returns `Ok`), and asserts
//! on specific pixel colors to prove the scene actually drew what it
//! should have — not merely that nothing panicked.

// See the identical allow (and rationale) on `pico_link_core::render`: this test
// mirrors that module's `embedded-graphics` `Point`(i32)/`Size`(u32)
// coordinate math directly against real pixel data, so the same
// justification applies.
#![allow(clippy::cast_possible_wrap)]

use pico_link_core::input::NavIntent;
use pico_link_core::platform::Instant;
use pico_link_core::render::chrome::TITLE_BAR_HEIGHT;
use pico_link_core::render::theme::palette;
use pico_link_core::render::{FrameBuffer565, ListItem, Navigator, RenderCtx, Screen, VerticalList, LIST_TOP_PAD, ROW_HEIGHT};
use embedded_graphics::prelude::{Point, RgbColor};

const ITEM_COUNT: i32 = 3;

fn test_ctx() -> RenderCtx {
    RenderCtx::at(Instant::from_micros(0))
}

fn build_scene() -> Navigator {
    let items = vec![
        ListItem::new("Bluetooth pairing").with_sublabel("Not paired"),
        ListItem::new("Audio codec").with_sublabel("LDAC"),
        ListItem::new("Device info").with_sublabel("Pico Plus 2 W"),
    ];
    let list = VerticalList::new(items);
    let root = Screen::new("Pico Link", vec![Box::new(list)]);
    Navigator::new(root)
}

/// Absolute y of the top edge of row `index` (0-based) in `build_scene`'s
/// list, given the content region starts right below the title bar.
fn row_top(index: i32) -> i32 {
    (TITLE_BAR_HEIGHT + LIST_TOP_PAD) as i32 + index * ROW_HEIGHT as i32
}

#[test]
fn scene_renders_expected_chrome_colors() {
    let mut navigator = build_scene();
    let mut framebuffer = FrameBuffer565::new(240, 240);
    navigator.render(&test_ctx(), &mut framebuffer).expect("core DrawTarget is Infallible");

    // The status line has no fill: it sits on the ground.
    assert_eq!(framebuffer.pixel(Point::new(0, 0)), palette::BACKGROUND);
    assert_eq!(framebuffer.pixel(Point::new(239, 0)), palette::BACKGROUND);

    // First row is selected by default (initialize_focus + selected == 0):
    // it carries the selection lift. x=195 is inside the lift and clear of
    // the row's text and chevron.
    let sample_x = 195;
    assert_ne!(framebuffer.pixel(Point::new(sample_x, row_top(0) + 2)), palette::BACKGROUND);

    // Below the last row (blank content area) should still be plain
    // screen background — proves the list isn't painting outside its own
    // rows.
    let below_last_row = row_top(ITEM_COUNT) + 5;
    assert_eq!(framebuffer.pixel(Point::new(sample_x, below_last_row)), palette::BACKGROUND);
}

#[test]
fn dispatching_next_moves_the_selection_highlight_down_one_row() {
    let mut navigator = build_scene();
    navigator.dispatch(NavIntent::Down);

    let mut framebuffer = FrameBuffer565::new(240, 240);
    navigator.render(&test_ctx(), &mut framebuffer).expect("core DrawTarget is Infallible");

    let sample_x = 195;
    // Row 0 is no longer highlighted, row 1 is.
    assert_eq!(framebuffer.pixel(Point::new(sample_x, row_top(0) + 2)), palette::BACKGROUND);
    assert_ne!(framebuffer.pixel(Point::new(sample_x, row_top(1) + 2)), palette::BACKGROUND);
}

/// Text and selection stay out of the gap between rows: the last two pixel
/// rows of every slot are bare ground across the content columns.
#[test]
fn nothing_bleeds_into_the_gap_under_a_row() {
    let mut navigator = build_scene();
    let mut framebuffer = FrameBuffer565::new(240, 240);
    navigator.render(&test_ctx(), &mut framebuffer).expect("core DrawTarget is Infallible");

    for index in 0..ITEM_COUNT {
        let bottom = row_top(index) + ROW_HEIGHT as i32;
        for y in (bottom - 2)..bottom {
            for x in 0..206 {
                assert_eq!(framebuffer.pixel(Point::new(x, y)), palette::BACKGROUND, "row {index} bled at ({x},{y})");
            }
        }
    }
}

/// Companion to the padding-bleed check above: an unselected row's pixels
/// must be identical no matter which *other* row currently holds the
/// selection highlight. This is what "the selection box cuts through
/// text" (from the bug report) would look like as a test failure — row 0,
/// never selected in either frame here, would differ between frames only
/// if some other row's highlight (or its text) reached into row 0's band.
///
/// (Comparing "row 0 selected" vs. "row 1 selected" directly doesn't work:
/// row 0 *is* selected by default, so its own fill legitimately differs
/// between those two frames — that's correct behavior, not corruption.
/// Selecting row 1 and row 2 instead keeps row 0 unselected throughout, so
/// any difference in row 0's band is unambiguously a bug.)
#[test]
fn an_unselected_rows_pixels_do_not_depend_on_which_other_row_is_selected() {
    let mut selecting_row1 = build_scene();
    selecting_row1.dispatch(NavIntent::Down);
    let mut frame_row1_selected = FrameBuffer565::new(240, 240);
    selecting_row1.render(&test_ctx(), &mut frame_row1_selected).unwrap();

    let mut selecting_row2 = build_scene();
    selecting_row2.dispatch(NavIntent::Down);
    selecting_row2.dispatch(NavIntent::Down);
    let mut frame_row2_selected = FrameBuffer565::new(240, 240);
    selecting_row2.render(&test_ctx(), &mut frame_row2_selected).unwrap();

    let row0_top = row_top(0);
    let row0_bottom = row0_top + ROW_HEIGHT as i32;
    for y in row0_top..row0_bottom {
        for x in 0..frame_row1_selected.width() as i32 {
            let point = Point::new(x, y);
            assert_eq!(
                frame_row1_selected.pixel(point),
                frame_row2_selected.pixel(point),
                "row 0's pixel at ({x},{y}), never selected in either frame, \
                 differed depending on whether row 1 or row 2 was selected"
            );
        }
    }
}

#[test]
fn framebuffer_round_trips_through_a_real_png_encoder() {
    let mut navigator = build_scene();
    let mut framebuffer = FrameBuffer565::new(240, 240);
    navigator.render(&test_ctx(), &mut framebuffer).expect("core DrawTarget is Infallible");

    let mut image = image::RgbImage::new(framebuffer.width(), framebuffer.height());
    for pixel in framebuffer.pixels() {
        let color = pixel.1;
        // See the identical comment in `examples/render_scene.rs`:
        // coordinates from this iterator are always non-negative.
        #[allow(clippy::cast_sign_loss)]
        image.put_pixel(
            pixel.0.x as u32,
            pixel.0.y as u32,
            image::Rgb([color.r() << 3, color.g() << 2, color.b() << 3]),
        );
    }

    let path = std::env::temp_dir().join("pico-link-core-render-png-dump-test.png");
    image.save(&path).expect("failed to encode/write PNG");

    // Round-trip: decode what we just wrote and check the title bar pixel
    // survived encoding intact (the theme's `palette::BACKGROUND`, downsampled
    // to 565 and back up to 8-bit-per-channel space).
    let decoded = image::open(&path).expect("failed to decode PNG we just wrote").to_rgb8();
    let title_pixel = decoded.get_pixel(0, 0);
    let expected = palette::BACKGROUND;
    assert_eq!(
        *title_pixel,
        image::Rgb([expected.r() << 3, expected.g() << 2, expected.b() << 3])
    );

    std::fs::remove_file(&path).ok();
}
