//! The goldens come from Pillow itself (`tools/fontbake/bake.py`), so these are
//! "matches the mock generator" checks, not self-consistency ones.

use super::*;
use crate::render::backdrop::is_key;

const WIDTHS: &str = include_str!("../../../assets/fonts/golden/widths.txt");
const MASKS: &str = include_str!("../../../assets/fonts/golden/masks.txt");

const ROLES: [Role; 18] = [
    Role::Hero,
    Role::Headline,
    Role::Display,
    Role::Title,
    Role::Heading,
    Role::Row,
    Role::RowLight,
    Role::Body,
    Role::Meta,
    Role::MetaStrong,
    Role::Small,
    Role::Caption,
    Role::Label,
    Role::Rail,
    Role::Tag,
    Role::Micro,
    Role::Mono,
    Role::MonoL,
];

const ICON_LIST: [Icon; 15] = [
    Icon::ChevronRight8,
    Icon::ChevronLeft8,
    Icon::ChevronRight9,
    Icon::ChevronLeft9,
    Icon::Play,
    Icon::PlayOutline,
    Icon::Pause,
    Icon::BtRune,
    Icon::FaultSquare,
    Icon::FaultUp,
    Icon::FaultDown,
    Icon::RailDot,
    Icon::Battery,
    Icon::Check,
    Icon::Lock,
];

const WHITE: Ink = Ink { rgb: [255, 255, 255], alpha: 255 };

fn role(name: &str) -> Role {
    ROLES.into_iter().find(|r| format!("{r:?}") == name).expect("unknown role in golden")
}

/// Green of white at 4-bit coverage `q` over black; distinct for all 16 levels.
fn green_of(q: u32) -> u16 {
    u16::try_from((q * 17 * 63 + 127) / 255).unwrap()
}

#[test]
fn widths_match_pillow() {
    let mut seen = Vec::new();
    for line in WIDTHS.lines() {
        let mut fields = line.splitn(3, '\t');
        let r = role(fields.next().unwrap());
        let want: u32 = fields.next().unwrap().parse().unwrap();
        let text = fields.next().unwrap();
        assert_eq!(face(r).width(text), want, "{r:?} {text:?}");
        seen.push(r);
    }
    assert!(ROLES.iter().all(|r| seen.contains(r)));
}

#[test]
fn drawn_masks_match_pillow_for_every_role() {
    let mut lines = MASKS.lines();
    let mut per_role = [0usize; ROLES.len()];
    while let Some(header) = lines.next() {
        let fields: Vec<&str> = header.splitn(7, '\t').collect();
        let r = role(fields[0]);
        let anchor = match fields[1] {
            "ls" => Anchor::LeftBaseline,
            "ms" => Anchor::CenterBaseline,
            "rs" => Anchor::RightBaseline,
            "mm" => Anchor::CenterMiddle,
            other => panic!("anchor {other}"),
        };
        let num = |i: usize| fields[i].parse::<u32>().unwrap();
        let (w, h) = (num(2), num(3));
        let at = Point::new(i32::try_from(num(4)).unwrap(), i32::try_from(num(5)).unwrap());
        let mut fb = FrameBuffer565::new(w, h);
        face(r).draw(&mut fb, fields[6], at, anchor, WHITE);

        let mut wrong = 0;
        let mut inked = 0;
        for y in 0..h {
            let row = lines.next().unwrap();
            for (x, c) in row.chars().enumerate() {
                let q = c.to_digit(16).unwrap();
                let got = (fb.as_raw_u16()[(y * w) as usize + x] >> 5) & 0x3F;
                wrong += usize::from(got != green_of(q));
                inked += usize::from(q != 0);
            }
        }
        assert!(inked > 0, "{r:?} {header:?}: empty golden");
        assert_eq!(wrong, 0, "{r:?} {header:?}: pixels differ from Pillow");
        per_role[ROLES.iter().position(|x| *x == r).unwrap()] += 1;
    }
    assert!(per_role.iter().all(|&n| n >= 3), "{per_role:?}");
}

#[test]
fn atlases_fit_the_flash_budget() {
    let faces: usize = [
        include_bytes!("../../../assets/fonts/hero.a4f").len(),
        include_bytes!("../../../assets/fonts/headline.a4f").len(),
        include_bytes!("../../../assets/fonts/display.a4f").len(),
        include_bytes!("../../../assets/fonts/title.a4f").len(),
        include_bytes!("../../../assets/fonts/heading.a4f").len(),
        include_bytes!("../../../assets/fonts/row.a4f").len(),
        include_bytes!("../../../assets/fonts/rowlight.a4f").len(),
        include_bytes!("../../../assets/fonts/body.a4f").len(),
        include_bytes!("../../../assets/fonts/meta.a4f").len(),
        include_bytes!("../../../assets/fonts/metastrong.a4f").len(),
        include_bytes!("../../../assets/fonts/small.a4f").len(),
        include_bytes!("../../../assets/fonts/caption.a4f").len(),
        include_bytes!("../../../assets/fonts/label.a4f").len(),
        include_bytes!("../../../assets/fonts/rail.a4f").len(),
        include_bytes!("../../../assets/fonts/tag.a4f").len(),
        include_bytes!("../../../assets/fonts/micro.a4f").len(),
        include_bytes!("../../../assets/fonts/mono.a4f").len(),
        include_bytes!("../../../assets/fonts/monol.a4f").len(),
        include_bytes!("../../../assets/fonts/icons.a4f").len(),
    ]
    .iter()
    .sum();
    assert!(faces <= 200 * 1024, "{faces} bytes");
}

#[test]
fn every_face_holds_its_charset() {
    let full = (32u8..127)
        .chain(160..=255)
        .map(char::from)
        .chain("…×−‘’“”–—·".chars())
        // Geist has no soft hyphen.
        .filter(|&c| c != '\u{ad}');
    for c in full {
        for r in ROLES.into_iter().filter(|&r| r != Role::Hero && r != Role::Headline) {
            assert!(face(r).atlas.glyph(c).is_some(), "{r:?} lacks {c:?}");
        }
    }
    for c in "0123456789%.:-–".chars() {
        assert!(face(Role::Hero).atlas.glyph(c).is_some(), "Hero lacks {c:?}");
    }
}

#[test]
fn unknown_characters_are_skipped_by_measure_and_draw() {
    for r in [Role::Body, Role::Label] {
        let f = face(r);
        assert_eq!(f.width("a\u{4e00}b"), f.width("ab"));
        let draw = |text| {
            let mut fb = FrameBuffer565::new(60, 30);
            f.draw(&mut fb, text, Point::new(30, 20), Anchor::CenterBaseline, WHITE);
            fb.as_raw_u16().to_vec()
        };
        assert_eq!(draw("a\u{4e00}b"), draw("ab"));
    }
    assert_eq!(face(Role::Body).width(""), 0);
}

/// The generator's `ell`, verbatim.
fn generator_ell(f: &Face, text: &str, max: u32) -> String {
    if f.width(text) <= max {
        return text.into();
    }
    let mut t: String = text.into();
    while !t.is_empty() && f.width(&format!("{}…", t.trim_end())) > max {
        t.pop();
    }
    format!("{}…", t.trim_end())
}

#[test]
fn ellipsize_matches_the_generator_at_every_width() {
    for r in [Role::Row, Role::Label] {
        let f = face(r);
        for text in ["Everything In Its Right Place", "Björk – Jóga  ", "a \u{4e00} b c"] {
            for max in 0..=f.width(text) {
                assert_eq!(f.ellipsize(text, max), generator_ell(f, text, max), "{r:?} {text:?} {max}");
            }
        }
    }
}

#[test]
fn wrap_breaks_on_words_and_ellipsizes_the_last_line() {
    let f = face(Role::Meta);
    let text = "Press A to pick a saved pair, or to put a new one in pairing mode.";
    let all = f.wrap(text, 200, 9);
    assert_eq!(all.join(" "), text);
    assert!(all.len() > 2 && all.iter().all(|l| f.width(l) <= 200));
    let two = f.wrap(text, 200, 2);
    assert_eq!(two[0], all[0]);
    assert_eq!(two[1], f.ellipsize(&all[1..].join(" "), 200));
    assert!(two[1].ends_with('…'));
    assert!(f.wrap(text, 200, 0).is_empty());
}

#[test]
fn wrap_ellipsizes_an_over_long_word_on_any_line() {
    let f = face(Role::Heading);
    let word = "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW";
    for text in [word.to_string(), format!("Forget {word}?"), format!("{word} now"), format!("a {word} b c d")] {
        for lines in 1..=3 {
            let out = f.wrap(&text, 158, lines);
            assert!(out.iter().all(|l| f.width(l) <= 158), "{lines} {out:?}");
            assert!(out.iter().any(|l| l.ends_with('…')), "{lines} {out:?}");
        }
    }
}

#[test]
fn blend_reaches_the_source_at_full_alpha_in_both_directions() {
    let black = [0, 0, 0];
    assert_eq!(blend565(0xFFFF, black, 255), 0);
    assert_eq!(blend565(0, WHITE.rgb, 255), 0xFFFF);
    assert_eq!(blend565(0x1234, WHITE.rgb, 0), 0x1234);
}

#[test]
fn blend_never_produces_a_compositor_key() {
    for g in 0..=4u8 {
        let out = blend565(0, [255, g << 2, 255], 255);
        assert!(!is_key(out), "{out:#06x}");
    }
}

#[test]
fn every_icon_draws_and_text_clips_at_the_edges() {
    for icon in ICON_LIST {
        let mut fb = FrameBuffer565::new(40, 40);
        icon.draw(&mut fb, Point::new(12, 20), WHITE);
        assert!(fb.as_raw_u16().iter().any(|&p| p != 0), "{icon:?}");
    }
    let mut fb = FrameBuffer565::new(8, 8);
    face(Role::Hero).draw(&mut fb, "990", Point::new(-20, 4), Anchor::LeftBaseline, WHITE);
    face(Role::Hero).draw(&mut fb, "990", Point::new(4, 40), Anchor::LeftBaseline, WHITE);
}

/// The signed arithmetic `blend565` was first written with.
fn blend565_reference(dst: u16, src: Rgb8, alpha: u8) -> u16 {
    let [src_r, src_g, src_b] = src;
    let (r5, g6, b5) = (i32::from(dst >> 11), i32::from((dst >> 5) & 0x3F), i32::from(dst & 0x1F));
    let mix = |d: i32, s: u8| d + ((i32::from(s) - d) * i32::from(alpha) + 127).div_euclid(255);
    let r = (mix((r5 << 3) | (r5 >> 2), src_r) * 31 + 127) / 255;
    let g = (mix((g6 << 2) | (g6 >> 4), src_g) * 63 + 127) / 255;
    let b = (mix((b5 << 3) | (b5 >> 2), src_b) * 31 + 127) / 255;
    unkey(((r << 11) | (g << 5) | b) as u16)
}

/// Every destination level, source level and alpha of each channel: the
/// channels are independent, so this covers every input.
#[test]
fn blend565_matches_its_reference_for_every_channel_input() {
    for alpha in 0..=u8::MAX {
        for s in 0..=u8::MAX {
            for level in 0..64u16 {
                // Red and blue hold the level's low five bits, green all six.
                let dst = ((level & 0x1F) << 11) | (level << 5) | (level & 0x1F);
                assert_eq!(blend565(dst, [s, s, s], alpha), blend565_reference(dst, [s, s, s], alpha), "{dst:#06x} {s} {alpha}");
            }
        }
    }
}
