//! The info button (bead `pico-link-sxgt`, design
//! `.planning/design/2026-12-15-info-button.md`): every page fits its budget, Y
//! opens and closes it, and the rail tells the truth.

use alloc::vec;

use crate::input::NavIntent::{self, Back, Down, Select, ShortcutX, ShortcutY, Up};
use crate::render::info::{text_measure, wrapped_height, HEIGHT_BUDGET};
use crate::render::ButtonLabel;

use super::screens::help::{self, ALL};
use super::{App, Event};

/// The text measure and content width of the 240x240 and 320x240 panels.
const PANELS: [(u32, u32, u32); 2] = [(240, 206, 182), (320, 286, 254)];

fn live(label: &str) -> ButtonLabel {
    ButtonLabel::Live(label.into())
}

fn open_settings(app: &mut App) {
    app.handle_input(vec![ShortcutY, Down, Down, Select]);
    assert_eq!(app.current_screen_title(), "Settings");
}

fn with_usb_row(app: &mut App) {
    app.handle_event(Event::UsbClassStatus { active: 2, committed: 2, trial: 0, last_result: 0, modes_supported: 6, last_trial: 0, hires: 0 });
}

fn y(app: &App) -> ButtonLabel {
    app.rail_labels_for_test().y
}

#[test]
fn the_measures_are_182_and_254() {
    for (_, content, measure) in PANELS {
        assert_eq!(text_measure(content), measure);
    }
}

/// Every info text, wrapped to both panels' measure, fits the 200 px budget.
/// Shorten the words before adding scroll to a shipped page (ux-copy rule 12).
#[test]
fn every_info_text_fits_the_height_budget_at_both_widths() {
    assert!(ALL.len() >= 20, "the page list went missing");
    for text in ALL {
        for (panel, content, measure) in PANELS {
            let height = wrapped_height(text, content);
            assert!(height > 0, "{}", text.title);
            assert!(height <= HEIGHT_BUDGET, "{:?} is {height} px tall at {panel} px ({measure} px measure); the budget is {HEIGHT_BUDGET}", text.title);
        }
    }
}

/// The USB audio page is the longest. If a one-word addition makes this fail,
/// the page no longer fits one screen at 240: shorten it (design
/// `2026-12-15-info-button.md` section 8).
#[test]
fn the_usb_audio_page_height_is_pinned() {
    assert_eq!(wrapped_height(&help::USB_AUDIO, 206), 156, "240 panel");
    assert_eq!(wrapped_height(&help::USB_AUDIO, 286), 138, "320 panel");
    // Line counts catch a one-word addition that wraps onto an existing line's
    // spare room (same px) or a new line (px changes) either way.
    for (content, lines) in [(206, 8usize), (286, 7usize)] {
        let n = crate::render::info::Layout::new(&help::USB_AUDIO, text_measure(content)).line_count();
        assert_eq!(n, lines, "wrapped line count at content width {content}");
    }
}

/// A page's own words, unwrapped, never contain a word wider than the measure
/// (such a word would be cut with an ellipsis).
#[test]
fn no_word_is_wider_than_the_measure() {
    use crate::render::text::{face, Role};
    for text in ALL {
        for block in text.blocks {
            for word in block.body.split_whitespace() {
                assert!(face(Role::Body).width(word) <= 182, "{word}");
            }
            for word in block.heading.into_iter().flat_map(str::split_whitespace) {
                assert!(face(Role::Row).width(word) <= 182, "{word}");
            }
        }
    }
}

#[test]
fn y_reads_info_on_a_row_with_text_and_is_inert_on_one_without() {
    let mut app = App::new(240, 240);
    with_usb_row(&mut app);
    open_settings(&mut app);
    app.render();
    // Buffer, LDAC min, Brightness, Screensaver, Now playing, Show alerts, USB audio, Hide USB audio, Debug.
    let expect = [true, true, false, true, true, true, true, true, false];
    for (i, has_text) in expect.into_iter().enumerate() {
        assert_eq!(y(&app) == live("info"), has_text, "Settings row {i}");
        if !has_text {
            assert_eq!(y(&app), ButtonLabel::Inert, "Settings row {i}");
        }
        app.handle_input(vec![Down]);
    }
}

#[test]
fn y_opens_the_page_and_y_or_b_close_it_with_focus_kept() {
    for closer in [ShortcutY, Back] {
        let mut app = App::new(240, 240);
        with_usb_row(&mut app);
        open_settings(&mut app);
        app.handle_input(vec![Down, Down, Down, Down, Down]); // Show alerts
        let depth = app.navigator_depth();
        app.handle_input(vec![ShortcutY]);
        assert_eq!(app.current_screen_title(), "Show alerts");
        assert_eq!(app.navigator_depth(), depth + 1);
        let labels = app.rail_labels_for_test();
        assert_eq!((labels.a, labels.b, labels.x, labels.y), (ButtonLabel::Inert, live("back"), ButtonLabel::Inert, live("close")));
        app.handle_input(vec![closer]);
        assert_eq!(app.current_screen_title(), "Settings");
        assert_eq!(app.navigator_depth(), depth);
        // The toggle was not flipped by the round trip, and focus stayed on the row.
        assert!(app.take_audio_warnings_to_save().is_none());
        assert_eq!(y(&app), live("info"));
        app.handle_input(vec![ShortcutY]);
        assert_eq!(app.current_screen_title(), "Show alerts", "still on Show alerts");
    }
}

#[test]
fn y_on_a_row_without_text_does_nothing() {
    let mut app = App::new(240, 240);
    open_settings(&mut app);
    app.handle_input(vec![Down, Down]); // Brightness
    let depth = app.navigator_depth();
    app.handle_input(vec![ShortcutY]);
    assert_eq!(app.navigator_depth(), depth);
    assert_eq!(app.current_screen_title(), "Settings");
}

#[test]
fn a_and_x_do_nothing_on_the_page() {
    let mut app = App::new(240, 240);
    open_settings(&mut app);
    app.handle_input(vec![ShortcutY]); // Buffer
    let depth = app.navigator_depth();
    app.handle_input(vec![Select, ShortcutX, NavIntent::Left, NavIntent::Right]);
    assert_eq!(app.navigator_depth(), depth);
    assert_eq!(app.current_screen_title(), "Buffer");
}

#[test]
fn a_picker_opens_the_same_page_and_y_never_picks() {
    let mut app = App::new(240, 240);
    open_settings(&mut app);
    app.handle_input(vec![Select, Down]); // Buffer picker, on Stable
    assert_eq!(app.current_screen_title(), "Buffer");
    assert_eq!(y(&app), live("info"));
    assert!(app.take_cushion_policy_to_save().is_none());
    let depth = app.navigator_depth();
    app.handle_input(vec![ShortcutY]);
    assert_eq!(app.navigator_depth(), depth + 1);
    app.handle_input(vec![ShortcutY]);
    assert!(app.take_cushion_policy_to_save().is_none(), "Y picked nothing");
}

#[test]
fn the_usb_picker_carries_the_volume_note_in_the_info_pages_words() {
    let mut app = App::new(240, 240);
    with_usb_row(&mut app);
    open_settings(&mut app);
    app.handle_input(vec![Down; 6]);
    app.handle_input(vec![Select, Down]); // USB picker, on Compatible
    assert_eq!(app.current_screen_title(), "USB audio");
    let depth = app.navigator_depth();
    let page = &help::USB_AUDIO;
    assert!(page.blocks.iter().any(|b| b.body.contains(help::VOLUME_ONE_WAY)));
    assert_eq!(help::usb_mode_note(1), Some("For game consoles and older devices. Volume syncs one way: source to headphones."));
    assert_eq!(help::usb_mode_note(2), Some("For computers. Volume syncs both ways."));
    assert!(crate::app::screens::usb_audio::confirm_body(1).contains(help::VOLUME_ONE_WAY));
    assert!(crate::app::screens::usb_audio::confirm_body(2).contains(help::VOLUME_BOTH_WAYS));
    assert!(page.blocks.iter().any(|b| b.body.contains(help::VOLUME_BOTH_WAYS)));
    app.handle_input(vec![ShortcutY]);
    assert_eq!(app.current_screen_title(), "USB audio");
    assert_eq!(app.navigator_depth(), depth + 1);
}

#[test]
fn only_the_info_page_names_the_uac_classes() {
    for text in ALL {
        let mentions = text.blocks.iter().any(|b| b.heading.is_some_and(|h| h.contains("UAC")) || b.body.contains("UAC"));
        assert_eq!(mentions, text.title == "USB audio", "{}", text.title);
    }
    for class in [1, 2] {
        let body = crate::app::screens::usb_audio::confirm_body(class);
        assert!(!body.contains("UAC") && !body.contains("Computers") && !body.contains("Consoles"), "{body}");
    }
}

// ---- zoomed screenshots -------------------------------------------------------

fn png(app: &mut App) -> image::RgbImage {
    use embedded_graphics::prelude::RgbColor;
    let framebuffer = app.render();
    let mut image = image::RgbImage::new(framebuffer.width(), framebuffer.height());
    for pixel in framebuffer.pixels() {
        let c = pixel.1;
        #[allow(clippy::cast_sign_loss)]
        image.put_pixel(pixel.0.x as u32, pixel.0.y as u32, image::Rgb([(c.r() << 3) | (c.r() >> 2), (c.g() << 2) | (c.g() >> 4), (c.b() << 3) | (c.b() >> 2)]));
    }
    image
}

fn save(dir: &std::path::Path, name: &str, w: u32, h: u32, image: &image::RgbImage) {
    let zoomed = image::imageops::resize(image, image.width() * 3, image.height() * 3, image::imageops::FilterType::Nearest);
    let path = dir.join(format!("{name}-{w}x{h}.png"));
    zoomed.save(&path).unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
}

/// Writes 3x PNGs of the info pages at both panel sizes. The directory is
/// `PL_INFO_SHOTS` when set (the committed `info-screenshots/`), else a temp dir.
#[test]
fn info_screenshots_at_zoom() {
    use crate::render::info::{build_info_screen, HelpBlock, HelpRef, HelpText};
    use crate::render::{FrameBuffer565, Navigator, RenderCtx};

    static LONG: HelpText = HelpText {
        title: "Overflowing page",
        blocks: &[
            HelpBlock::text_head("Synthetic", "This page is longer than one screen, so it scrolls a line at a time and shows a thumb at the right edge. No shipped page does this."),
            HelpBlock::text_head("More", "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega."),
            HelpBlock::text_head("Last", "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega."),
        ],
    };

    let dir = std::env::var_os("PL_INFO_SHOTS").map_or_else(|| std::env::temp_dir().join("pico-link-info-screenshots"), std::path::PathBuf::from);
    std::fs::create_dir_all(&dir).expect("output dir");
    for (w, h) in [(240u32, 240u32), (320, 240)] {
        let mut app = App::new(w, h);
        with_usb_row(&mut app);
        open_settings(&mut app);
        let mut shots = vec![];
        app.handle_input(vec![Down; 6]); // USB audio
        shots.push(("settings-usb-row", png(&mut app)));
        app.handle_input(vec![ShortcutY]);
        shots.push(("info-usb-audio", png(&mut app)));
        app.handle_input(vec![Back]);
        app.handle_input(vec![Select, Down]); // picker, Compatible
        shots.push(("picker-usb-compatible", png(&mut app)));
        app.handle_input(vec![Up]);
        shots.push(("picker-usb-standard", png(&mut app)));
        app.handle_input(vec![Down, ShortcutY]);
        shots.push(("info-from-picker", png(&mut app)));
        app.handle_input(vec![Back, Select]); // confirm Compatible
        app.render();
        shots.push(("confirm-compatible", png(&mut app)));
        app.handle_input(vec![Back, Back, Up, Up, Up]); // Show alerts
        shots.push(("settings-show-alerts", png(&mut app)));
        app.handle_input(vec![ShortcutY]);
        shots.push(("info-show-alerts", png(&mut app)));
        app.handle_input(vec![Back, Up, Up]); // Screensaver
        app.handle_input(vec![Select, Down, Down, Down]); // Disconnected
        shots.push(("screensaver-page", png(&mut app)));
        app.handle_input(vec![ShortcutY]);
        shots.push(("info-screensaver-disconnected", png(&mut app)));
        for (name, image) in &shots {
            save(&dir, name, w, h, image);
        }

        // An overflowing page, with its thumb, top and scrolled.
        let mut nav = Navigator::new(build_info_screen(HelpRef::page(&LONG)));
        let ctx = RenderCtx::at(crate::platform::Instant::from_micros(0));
        let mut fb = FrameBuffer565::new(w, h);
        for (name, steps) in [("info-overflow-top", 0), ("info-overflow-scrolled", 3)] {
            for _ in 0..steps {
                nav.dispatch(Down);
            }
            nav.sync_top(&ctx);
            let _ = nav.render(&ctx, &mut fb).unwrap();
            save_fb(&dir, name, w, h, &fb);
        }
    }
}

fn save_fb(dir: &std::path::Path, name: &str, w: u32, h: u32, fb: &crate::render::FrameBuffer565) {
    use embedded_graphics::prelude::RgbColor;
    let mut image = image::RgbImage::new(fb.width(), fb.height());
    for pixel in fb.pixels() {
        let c = pixel.1;
        #[allow(clippy::cast_sign_loss)]
        image.put_pixel(pixel.0.x as u32, pixel.0.y as u32, image::Rgb([(c.r() << 3) | (c.r() >> 2), (c.g() << 2) | (c.g() >> 4), (c.b() << 3) | (c.b() >> 2)]));
    }
    save(dir, name, w, h, &image);
}

/// The three-mode USB audio page does not fit one screen (accepted in the
/// Hi-res copy design: it scrolls, the picker's footer carries the deciding
/// fact). Pin its height and that scrolling is what makes it readable.
#[test]
fn the_hires_usb_audio_page_scrolls_and_its_height_is_pinned() {
    for (panel, content, px) in [(240_u32, 206_u32, 274_u32), (320, 286, 220)] {
        let height = wrapped_height(&help::USB_AUDIO_HIRES, content);
        assert_eq!(height, px, "{panel} panel");
        assert!(height > HEIGHT_BUDGET, "{panel}: no longer needs to scroll; move it back into ALL");
    }
}

/// The Max sample rate page fits (it is in ALL) and the Hi-res block's heading
/// and words are the COPY FINAL ones.
#[test]
fn the_hires_info_block_uses_the_final_copy() {
    let block = &help::USB_AUDIO_HIRES.blocks[2];
    assert_eq!(block.heading, Some("Hi-res (UAC2, 96 kHz)"));
    assert_eq!(block.body, "For 96 kHz music. Headphones that play LDAC at 96 kHz get 96 kHz. Other headphones get 48 kHz.");
    assert_eq!(help::USB_AUDIO.blocks.len(), 2, "an image without Hi-res keeps its two blocks");
}
