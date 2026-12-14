//! The desktop's view of a frame with art, with and without 18-bit art.

use emulator::art_preview::{ArtPreview, PreviewFrame, PreviewScreen};
use emulator::platform::HeadlessSurface;
use pico_link_core::platform::DisplaySurface;
use pico_link_core::ViewStyle;

fn png(preview: ArtPreview, width: u32, height: u32) -> image::RgbImage {
    let mut surface = HeadlessSurface::new();
    match preview.render(width, height) {
        PreviewFrame::Rgb565(fb) => {
            assert!(!preview.art666, "an 18-bit panel must get a composed frame");
            surface.flush(&fb).unwrap();
        }
        PreviewFrame::Rgb888 { width, height, pixels } => {
            assert!(preview.art666);
            assert!(pixels.iter().all(|c| c % 4 == 0), "six bits per channel");
            surface.present_rgb888(width, height, &pixels);
        }
    }
    image::load_from_memory(&surface.encode_png().unwrap()).unwrap().to_rgb8()
}

#[test]
fn both_outputs_show_the_same_picture_at_different_depths() {
    for (width, height) in [(240, 240), (320, 240)] {
        let idle = [PreviewScreen::Idle(ViewStyle::Cover), PreviewScreen::Idle(ViewStyle::Split)];
        let menus = [PreviewScreen::Home, PreviewScreen::Menu, PreviewScreen::Devices, PreviewScreen::Settings];
        for screen in idle.into_iter().chain(menus) {
            let low = png(ArtPreview { screen, art666: false }, width, height);
            let high = png(ArtPreview { screen, art666: true }, width, height);
            assert_ne!(low, high);
            // The key colour never reaches the screen, and the two differ only
            // by quantisation (UI pixels by 565 widening).
            for (a, b) in low.pixels().zip(high.pixels()) {
                // Art that lands on a compositor key moves one blue step in
                // 565 (`unkey`).
                let unkeyed = a[0] >= 248 && a[1] <= 16;
                assert!((0..3).all(|i| a[i].abs_diff(b[i]) <= if i == 2 && unkeyed { 16 } else { 8 }), "{a:?} vs {b:?}");
            }
        }
    }
}

#[test]
fn the_flags_parse() {
    let args = |a: &[&str]| ArtPreview::from_args(&a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
    assert_eq!(args(&["d"]), Ok(None));
    assert_eq!(args(&["d", "--art-preview", "split", "--art666"]), Ok(Some(ArtPreview { screen: PreviewScreen::Idle(ViewStyle::Split), art666: true })));
    assert!(args(&["d", "--art-preview"]).is_err());
    assert!(args(&["d", "--art666"]).is_err());
}
