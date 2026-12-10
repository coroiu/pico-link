//! Tests + fixture emission for [`super::now_playing`] (bead
//! `pico-link-24wp.17`). Fixtures live in `fixtures/nowplaying/` (see its
//! README); regenerate with
//! `UPDATE_FIXTURES=1 cargo test -p pico-link-core now_playing`.

#![cfg(test)]

use alloc::vec::Vec;
use std::{env, fs, path::Path};

use super::now_playing::*;
use crate::render::art_layer::ArtFormat;
use crate::render::Instant;

fn t(ms: u64) -> Instant {
    Instant::from_micros(ms * 1000)
}

// --- message builders (the helper side of the wire) ---------------------

fn put(msg: u8, body: &[u8]) -> Vec<u8> {
    let mut v = alloc::vec![NP_PROTO, msg];
    v.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
    v.extend_from_slice(body);
    v
}
fn s(text: &[u8]) -> Vec<u8> {
    let mut v = alloc::vec![u8::try_from(text.len()).unwrap()];
    v.extend_from_slice(text);
    v
}
fn hello(nonce: u32, host: &str) -> Vec<u8> {
    let mut b = nonce.to_le_bytes().to_vec();
    b.extend(s(host.as_bytes()));
    put(MSG_HELLO, &b)
}
fn track(id: u32, flags: u8, title: &[u8], artist: &[u8]) -> Vec<u8> {
    let mut b = id.to_le_bytes().to_vec();
    b.push(flags);
    b.extend(s(title));
    b.extend(s(artist));
    put(MSG_TRACK, &b)
}
fn state(id: u32, play: u8, rate: u16, pos: u32, dur: u32) -> Vec<u8> {
    let mut b = id.to_le_bytes().to_vec();
    b.push(play);
    b.extend(rate.to_le_bytes());
    b.extend(pos.to_le_bytes());
    b.extend(dur.to_le_bytes());
    put(MSG_STATE, &b)
}
fn art_begin(id: u32, xfer: u16, w: u16, h: u16, fmt: u8) -> Vec<u8> {
    let mut b = id.to_le_bytes().to_vec();
    b.extend(xfer.to_le_bytes());
    b.extend(w.to_le_bytes());
    b.extend(h.to_le_bytes());
    b.push(fmt);
    put(MSG_ART_BEGIN, &b)
}
fn art_end(xfer: u16) -> Vec<u8> {
    put(MSG_ART_END, &xfer.to_le_bytes())
}
fn art_none(id: u32) -> Vec<u8> {
    put(MSG_ART_NONE, &id.to_le_bytes())
}
fn clear(reason: u8) -> Vec<u8> {
    put(MSG_CLEAR, &[reason])
}

fn with_track() -> NowPlaying {
    let mut m = NowPlaying::new();
    m.put(&hello(7, "Mac"), t(0)).unwrap();
    m.put(&track(1, 1, b"Song", b"Band"), t(0)).unwrap();
    m
}
const W160: ArtWanted = ArtWanted { w: 160, h: 160 };

// --- fixtures -----------------------------------------------------------

fn check(name: &str, bytes: &[u8]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("fixtures").join("nowplaying").join(name);
    if env::var_os("UPDATE_FIXTURES").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        return;
    }
    let want = fs::read(&path).unwrap_or_else(|e| panic!("missing {} ({e}); run UPDATE_FIXTURES=1 cargo test -p pico-link-core now_playing", path.display()));
    assert_eq!(bytes, want.as_slice(), "stale fixture {}", path.display());
}

#[test]
fn fixtures_valid_messages_decode_and_match_disk() {
    let ok: [(&str, Vec<u8>); 10] = [
        ("put-hello.bin", hello(0xDEAD_BEEF, "Mac")),
        ("put-track.bin", track(1, 1, b"Song", b"Band")),
        ("put-state-playing.bin", state(1, 2, 1000, 5000, 200_000)),
        ("put-state-paused.bin", state(1, 3, 0, 5000, 200_000)),
        ("put-art-begin.bin", art_begin(1, 9, 160, 160, 1)),
        ("put-art-begin-888.bin", art_begin(1, 9, 160, 160, 2)),
        ("put-art-end.bin", art_end(9)),
        ("put-art-none.bin", art_none(1)),
        ("put-clear.bin", clear(0)),
        ("put-track-utf8.bin", track(2, 0, "Caf\u{e9} \u{65e5}\u{672c}".as_bytes(), "\u{c5}ngstr\u{f6}m".as_bytes())),
    ];
    for (name, bytes) in &ok {
        assert!(decode_put(bytes).is_ok(), "{name}");
        check(name, bytes);
    }
}

#[test]
fn fixtures_error_cases_return_the_documented_code() {
    let long = track(1, 0, &[b'a'; 129], b"x");
    let cases: [(&str, Vec<u8>, NpError, u8); 8] = [
        ("err-bad-proto.bin", [alloc::vec![2], hello(1, "M")[1..].to_vec()].concat(), NpError::BadProto, 1),
        ("err-bad-len-truncated.bin", hello(1, "Mac")[..6].to_vec(), NpError::BadLen, 2),
        ("err-unknown-msg.bin", put(99, &[]), NpError::UnknownMsg, 3),
        ("err-text-too-long.bin", long, NpError::TextTooLong, 4),
        ("err-bad-len-body-mismatch.bin", [hello(1, "Mac"), alloc::vec![0]].concat(), NpError::BadLen, 2),
        ("err-bad-len-trailing.bin", put(MSG_ART_END, &[1, 0, 0]), NpError::BadLen, 2),
        ("err-bad-play-state.bin", state(1, 9, 1000, 0, 0), NpError::BadLen, 2),
        ("err-track-id-zero.bin", track(0, 0, b"a", b"b"), NpError::BadLen, 2),
    ];
    for (name, bytes, err, code) in &cases {
        assert_eq!(decode_put(bytes), Err(*err), "{name}");
        assert_eq!(err.code(), *code);
        check(name, bytes);
    }
}

// --- decoder ------------------------------------------------------------

#[test]
fn decodes_every_message() {
    assert!(matches!(decode_put(&hello(5, "Mac")), Ok(NpMessage::Hello { nonce: 5, host: Some(_) })));
    assert!(matches!(decode_put(&track(3, 1, b"A", b"B")), Ok(NpMessage::Track { track_id: 3, art_will_follow: true, .. })));
    assert_eq!(
        decode_put(&state(3, 2, 1000, 10, 20)),
        Ok(NpMessage::State { track_id: 3, play: PlayState::Playing, rate_permille: 1000, position_ms: Some(10), duration_ms: Some(20) })
    );
    assert_eq!(
        decode_put(&state(3, 0, 0, POSITION_UNKNOWN, 0)),
        Ok(NpMessage::State { track_id: 3, play: PlayState::NoSession, rate_permille: 0, position_ms: None, duration_ms: None })
    );
    assert_eq!(decode_put(&art_begin(3, 4, 160, 160, 1)), Ok(NpMessage::ArtBegin { track_id: 3, xfer_id: 4, w: 160, h: 160, format: 1 }));
    assert_eq!(decode_put(&art_end(4)), Ok(NpMessage::ArtEnd { xfer_id: 4 }));
    assert_eq!(decode_put(&art_none(3)), Ok(NpMessage::ArtNone { track_id: 3 }));
    assert_eq!(decode_put(&clear(2)), Ok(NpMessage::Clear(ClearReason::Privacy)));
    assert_eq!(decode_put(&clear(3)), Err(NpError::BadLen));
}

#[test]
fn track_tail_is_skipped_for_forward_compat() {
    let mut b = 9u32.to_le_bytes().to_vec();
    b.push(0);
    b.extend(s(b"T"));
    b.extend(s(b"A"));
    b.extend(s(b"Album-tail"));
    assert!(matches!(decode_put(&put(MSG_TRACK, &b)), Ok(NpMessage::Track { track_id: 9, .. })));
}

#[test]
fn every_truncation_and_size_is_rejected_not_panicking() {
    let msgs = [
        hello(1, "Mac"),
        track(1, 0, b"Song", b"Band"),
        state(1, 2, 1000, 5, 6),
        art_begin(1, 1, 160, 160, 1),
        art_end(1),
        art_none(1),
        clear(0),
    ];
    for m in &msgs {
        for cut in 0..m.len() {
            assert!(decode_put(&m[..cut]).is_err(), "cut {cut} of {m:?}");
        }
        assert!(decode_put(m).is_ok());
    }
    assert_eq!(decode_put(&alloc::vec![NP_PROTO; 513]), Err(NpError::BadLen));
    assert_eq!(decode_put(&[]), Err(NpError::BadLen));
    // body_len claims more than present / u16::MAX
    assert_eq!(decode_put(&[1, 1, 0xFF, 0xFF, 0, 0]), Err(NpError::BadLen));
}

#[test]
fn fuzz_every_header_and_garbage_never_panics() {
    let mut x = 0x1234_5678u32;
    for _ in 0..5000 {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let n = (x >> 24) as usize % 80;
        let mut v: Vec<u8> = (0..n)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> (8 + i % 16)) as u8
            })
            .collect();
        if n >= 4 {
            v[0] = NP_PROTO;
            v[1] = 1 + (v[1] % 8);
            v[2] = u8::try_from(n - 4).unwrap();
            v[3] = 0;
        }
        let _ = NowPlaying::new().put(&v, t(0));
    }
}

#[test]
fn text_over_cap_is_rejected_not_clamped() {
    assert!(decode_put(&track(1, 0, &[b'a'; 128], b"x")).is_ok());
    assert_eq!(decode_put(&track(1, 0, &[b'a'; 129], b"x")), Err(NpError::TextTooLong));
    assert!(decode_put(&hello(1, &"h".repeat(32))).is_ok());
    assert_eq!(decode_put(&hello(1, &"h".repeat(33))), Err(NpError::TextTooLong));
    // string length byte pointing past the body
    let mut b = 1u32.to_le_bytes().to_vec();
    b.extend([0, 50, b'a']);
    assert_eq!(decode_put(&put(MSG_TRACK, &b)), Err(NpError::BadLen));
}

// --- text rules ---------------------------------------------------------

fn title_of(raw: &[u8]) -> Option<alloc::string::String> {
    match decode_put(&track(1, 0, raw, b"x")).unwrap() {
        NpMessage::Track { title, .. } => title.map(|t| t.as_str().into()),
        _ => unreachable!(),
    }
}

#[test]
fn unsupported_glyphs_become_question_marks() {
    assert_eq!(title_of("Caf\u{e9} \u{65e5}".as_bytes()).as_deref(), Some("Caf\u{e9} ?"));
    assert_eq!(title_of("a\u{1F600}b".as_bytes()).as_deref(), Some("a?b"));
    assert_eq!(title_of(&[b'a', 0xFF, b'b']).as_deref(), Some("a?b"));
}

#[test]
fn controls_and_newlines_become_spaces() {
    assert_eq!(title_of(b"a\nb\tc\x7f").as_deref(), Some("a b c"));
    assert_eq!(title_of("a\u{85}b".as_bytes()).as_deref(), Some("a b"));
}

#[test]
fn zero_visible_glyph_titles_are_absent() {
    for raw in [&b""[..], b"   ", b"\n\t", "\u{65e5}\u{672c}\u{8a9e}".as_bytes(), b"\xff\xfe", "\u{a0}\u{ad}".as_bytes()] {
        assert_eq!(title_of(raw), None, "{raw:?}");
    }
    // a literal question mark is visible, a substituted one is not
    assert_eq!(title_of(b"?").as_deref(), Some("?"));
    assert_eq!(title_of("\u{65e5}?".as_bytes()).as_deref(), Some("??"));
}

#[test]
fn absent_title_moves_artist_up() {
    let mut m = NowPlaying::new();
    m.put(&hello(1, "M"), t(0)).unwrap();
    m.put(&track(1, 0, "\u{65e5}\u{672c}".as_bytes(), b"Band"), t(0)).unwrap();
    assert_eq!(m.lines(), (Some("Band"), None));
    m.put(&track(1, 0, b"Song", b"Band"), t(0)).unwrap();
    assert_eq!(m.lines(), (Some("Song"), Some("Band")));
    m.put(&track(1, 0, b"Song", "\u{65e5}".as_bytes()), t(0)).unwrap();
    assert_eq!(m.lines(), (Some("Song"), None));
    m.put(&track(1, 0, b"", b""), t(0)).unwrap();
    assert_eq!(m.lines(), (None, None));
}

#[test]
fn max_length_multibyte_text_fits_the_fixed_buffer() {
    let raw = "\u{e9}".repeat(64); // 128 bytes
    assert_eq!(title_of(raw.as_bytes()).unwrap().len(), 128);
    let raw = "\u{65e5}".repeat(42); // 126 bytes -> 42 '?', all invisible
    assert_eq!(title_of(raw.as_bytes()), None);
}

// --- model: track / state -----------------------------------------------

#[test]
fn state_for_other_track_is_rejected_but_no_session_is_allowed() {
    let mut m = with_track();
    assert_eq!(m.put(&state(2, 2, 1000, 0, 0), t(1)), Err(NpError::NotCurrentTrack));
    assert_eq!(m.put_rejects(), 1);
    assert!(m.put(&state(0, 0, 0, POSITION_UNKNOWN, 0), t(1)).is_ok());
    assert_eq!(m.play_state(), PlayState::NoSession);
    let mut m = NowPlaying::new();
    assert_eq!(m.put(&state(1, 2, 1000, 0, 0), t(0)), Err(NpError::NotCurrentTrack));
}

#[test]
fn extrapolation_playing_paused_clamp_and_unknown() {
    let mut m = with_track();
    m.put(&state(1, 2, 1000, 10_000, 30_000), t(0)).unwrap();
    assert_eq!(m.position_ms(t(0)), Some(10_000));
    assert_eq!(m.position_ms(t(2500)), Some(12_500));
    assert_eq!(m.position_ms(t(60_000)), Some(30_000)); // clamp to duration
    // half speed
    m.put(&state(1, 2, 500, 10_000, 30_000), t(100_000)).unwrap();
    assert_eq!(m.position_ms(t(102_000)), Some(11_000));
    // paused: frozen
    m.put(&state(1, 3, 0, 11_000, 30_000), t(103_000)).unwrap();
    assert_eq!(m.position_ms(t(200_000)), Some(11_000));
    // unknown position (stream): no bar
    m.put(&state(1, 2, 1000, POSITION_UNKNOWN, 0), t(201_000)).unwrap();
    assert_eq!(m.position_ms(t(202_000)), None);
    assert_eq!(m.duration_ms(), None);
    // time going backwards saturates, never underflows
    m.put(&state(1, 2, 1000, 5, 0), t(300_000)).unwrap();
    assert_eq!(m.position_ms(t(1)), Some(5));
}

#[test]
fn position_snaps_only_past_one_second_or_on_state_change() {
    let mut m = with_track();
    m.put(&state(1, 2, 1000, 10_000, 100_000), t(0)).unwrap();
    // 1 Hz heartbeat with +-300 ms jitter: anchor kept, label never steps back
    let mut last = 0;
    for (i, jitter) in [300i64, -300, 200, -250, 0].into_iter().enumerate() {
        let now = (i as u64 + 1) * 1000;
        let received = u32::try_from(10_000 + now as i64 + jitter).unwrap();
        m.put(&state(1, 2, 1000, received, 100_000), t(now)).unwrap();
        let shown = m.position_ms(t(now)).unwrap();
        assert!(shown >= last, "stepped back {shown} < {last}");
        last = shown;
    }
    // a seek (>1s off) snaps
    m.put(&state(1, 2, 1000, 50_000, 100_000), t(6000)).unwrap();
    assert_eq!(m.position_ms(t(6000)), Some(50_000));
    // pause -> snap to the received value
    m.put(&state(1, 3, 0, 50_100, 100_000), t(6100)).unwrap();
    assert_eq!(m.position_ms(t(9000)), Some(50_100));
}

#[test]
fn new_track_detaches_art_and_position_same_id_is_text_correction() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&state(1, 2, 1000, 5000, 9000), t(0)).unwrap();
    m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
    for i in 0..25 {
        m.art_chunk(i, if i == 24 { 51_200 - 24 * 2048 } else { 2048 }).unwrap();
    }
    m.put(&art_end(1), t(0)).unwrap();
    assert_eq!(m.art_state(), ArtState::Ready);
    // text correction keeps art + position
    m.put(&track(1, 1, b"Song 2", b"Band"), t(0)).unwrap();
    assert_eq!(m.art_state(), ArtState::Ready);
    assert!(m.position_ms(t(0)).is_some());
    // new id: position detaches at once; title+art are held as a pair
    // until the hold ends (bead cd5x), then art drops with the title swap
    m.put(&track(2, 1, b"Next", b"Band"), t(0)).unwrap();
    assert_eq!(m.position_ms(t(0)), None);
    assert_eq!((m.track_id(), m.incoming_track_id()), (Some(1), Some(2)));
    assert_eq!(m.art_state(), ArtState::Ready);
    m.tick(t(1500));
    assert_eq!(m.art_state(), ArtState::None);
    assert_eq!(m.track_id(), Some(2));
}

#[test]
fn clear_variants() {
    let mut m = with_track();
    m.put(&clear(0), t(1)).unwrap();
    assert_eq!(m.lines(), (None, None));
    assert!(m.helper_present(t(1)));
    let mut m = with_track();
    m.put(&clear(2), t(1)).unwrap();
    assert!(m.helper_present(t(1)));
    let mut m = with_track();
    m.put(&clear(1), t(1)).unwrap();
    assert!(!m.helper_present(t(1)));
    assert_eq!(m.host_name(), None);
}

#[test]
fn hello_new_nonce_resets_same_nonce_does_not() {
    let mut m = with_track();
    m.put(&hello(7, "Mac2"), t(1)).unwrap();
    assert_eq!(m.track_id(), Some(1));
    assert_eq!(m.host_name(), Some("Mac2"));
    m.put(&hello(8, "Linux"), t(1)).unwrap();
    assert_eq!(m.track_id(), None);
    assert_eq!(m.host_name(), Some("Linux"));
}

// --- lease / grace ------------------------------------------------------

#[test]
fn lease_expiry_clears_block_immediately() {
    let mut m = with_track();
    m.put(&state(1, 2, 1000, 0, 0), t(0)).unwrap();
    assert!(m.block_visible(t(3000)));
    assert_eq!(m.tick(t(3000)), NpAction::None);
    assert!(m.helper_present(t(3000)));
    assert!(!m.helper_present(t(3001)));
    assert!(!m.block_visible(t(3001)));
    m.tick(t(3001));
    assert_eq!(m.lines(), (None, None));
    assert_eq!(m.host_name(), None);
    // heartbeats keep it alive
    let mut m = with_track();
    for i in 1..20 {
        m.put(&state(1, 2, 1000, 0, 0), t(i * 1000)).unwrap();
        assert_eq!(m.tick(t(i * 1000)), NpAction::None);
    }
    assert!(m.helper_present(t(19_500)));
    // a status read (touch) also counts
    m.touch(t(21_000));
    assert!(m.helper_present(t(23_000)));
}

#[test]
fn rejected_put_still_stamps_the_lease() {
    let mut m = with_track();
    let _ = m.put(&[9, 9, 9], t(2900));
    assert!(m.helper_present(t(5800)));
}

#[test]
fn lease_expiry_aborts_open_receive() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
    assert_eq!(m.tick(t(4000)), NpAction::AbortRx);
    assert_eq!(m.rx_progress(), None);
}

#[test]
fn stopped_grace_is_ten_seconds() {
    let mut m = with_track();
    m.put(&state(1, 2, 1000, 0, 0), t(0)).unwrap();
    m.put(&state(1, 1, 0, 0, 0), t(1000)).unwrap();
    for ms in [1500u64, 5000, 10_000, 11_000] {
        m.touch(t(ms)); // helper keeps heartbeating
    }
    assert!(m.block_visible(t(11_000))); // exactly 10 s after stop
    m.touch(t(11_500));
    assert!(!m.block_visible(t(11_001 + 1)));
    // paused is never graced out
    m.put(&state(1, 3, 0, 0, 0), t(12_000)).unwrap();
    m.touch(t(100_000));
    assert!(m.block_visible(t(100_000)));
    // resuming within grace keeps it
    m.put(&state(1, 1, 0, 0, 0), t(100_001)).unwrap();
    m.put(&state(1, 2, 1000, 0, 0), t(105_000)).unwrap();
    m.touch(t(130_000));
    assert!(m.block_visible(t(130_000)));
}

#[test]
fn link_lost_clears_like_expiry() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
    assert_eq!(m.link_lost(), NpAction::AbortRx);
    assert!(!m.helper_present(t(0)));
    assert_eq!(m.track_id(), None);
}

// --- art ----------------------------------------------------------------

fn full_art(m: &mut NowPlaying, xfer: u16, total: usize) {
    let n = total.div_ceil(2048);
    for i in 0..n {
        let len = if i == n - 1 { total - i * 2048 } else { 2048 };
        m.art_chunk(u16::try_from(i).unwrap(), len).unwrap();
    }
    let _ = xfer;
}

#[test]
fn art_happy_path_any_order_with_resends() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    assert_eq!(m.put(&art_begin(1, 5, 160, 160, 1), t(0)), Ok(NpAction::OpenRx { xfer_id: 5, total_len: 51_200 }));
    assert_eq!(m.art_state(), ArtState::Receiving);
    for i in (0..25u16).rev() {
        let len = if i == 24 { 51_200 - 24 * 2048 } else { 2048 };
        m.art_chunk(i, len).unwrap();
        m.art_chunk(i, len).unwrap(); // resend harmless
    }
    assert_eq!(m.rx_progress(), Some((25, 25)));
    assert!(matches!(m.put(&art_end(5), t(0)), Ok(NpAction::ArtCommitted { xfer_id: 5, w: 160, h: 160, format: ArtFormat::Rgb565, len: 51_200, .. })));
    assert_eq!(m.art_state(), ArtState::Ready);
    assert_eq!(m.ready_art().unwrap().len, 51_200);
}

#[test]
fn art_max_size_uses_75_chunks() {
    let mut m = with_track();
    m.set_art_wanted(Some(ArtWanted { w: 320, h: 240 })).unwrap();
    m.put(&art_begin(1, 1, 320, 240, 1), t(0)).unwrap();
    assert_eq!(m.rx_progress(), Some((0, 75)));
    full_art(&mut m, 1, 153_600);
    assert!(m.put(&art_end(1), t(0)).is_ok());
}

#[test]
fn art_rgb888_max_size_uses_113_chunks_and_needs_every_one() {
    let wanted = ArtWanted { w: 320, h: 240 };
    let mut m = with_track();
    m.set_art_wanted(Some(wanted)).unwrap();
    assert_eq!(m.put(&art_begin(1, 1, 320, 240, 2), t(0)), Ok(NpAction::OpenRx { xfer_id: 1, total_len: 230_400 }));
    assert_eq!(m.rx_progress(), Some((0, 113)));
    // 112 full chunks plus a 1024 B tail; every bitmap word is exercised.
    assert_eq!(m.art_chunk(112, 2048), Err(NpError::BadLen));
    assert_eq!(m.art_chunk(113, 1024), Err(NpError::BadLen));
    for i in 0..112u16 {
        m.art_chunk(i, 2048).unwrap();
    }
    assert_eq!(m.put(&art_end(1), t(0)), Err(NpError::Incomplete));
    m.put(&art_begin(1, 2, 320, 240, 2), t(0)).unwrap();
    full_art(&mut m, 2, 230_400);
    assert_eq!(m.rx_progress(), Some((113, 113)));
    assert!(matches!(m.put(&art_end(2), t(0)), Ok(NpAction::ArtCommitted { xfer_id: 2, w: 320, h: 240, format: ArtFormat::Rgb888, len: 230_400, .. })));
    assert_eq!(m.ready_art().map(|a| (a.format, a.len)), Some((ArtFormat::Rgb888, 230_400)));
}

#[test]
fn art_format_rejections_match_disk() {
    // Each decodes, then the model refuses it (track 1 current, 160x160 wanted).
    let cases = [
        ("reject-art-format-0.bin", art_begin(1, 9, 160, 160, 0)),
        ("reject-art-format-3.bin", art_begin(1, 9, 160, 160, 3)),
        ("reject-art-size-888.bin", art_begin(1, 9, 240, 240, 2)),
    ];
    for (name, bytes) in &cases {
        check(name, bytes);
        let mut m = with_track();
        m.set_art_wanted(Some(W160)).unwrap();
        assert!(decode_put(bytes).is_ok(), "{name}");
        assert_eq!(m.put(bytes, t(0)), Err(NpError::ArtSizeMismatch), "{name}");
        assert_eq!(m.art_state(), ArtState::None);
    }
}

#[test]
fn art_incomplete_end_rejects_and_closes() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&art_begin(1, 5, 160, 160, 1), t(0)).unwrap();
    for i in 0..24u16 {
        m.art_chunk(i, 2048).unwrap();
    }
    assert_eq!(m.put(&art_end(5), t(0)), Err(NpError::Incomplete));
    assert_eq!(m.last_rx_error(), 9);
    assert_eq!(m.art_state(), ArtState::None);
    assert_eq!(m.art_chunk(24, 2048), Err(NpError::XferUnknown));
}

#[test]
fn art_chunk_rules() {
    let mut m = with_track();
    assert_eq!(m.art_chunk(0, 2048), Err(NpError::XferUnknown)); // none open
    m.set_art_wanted(Some(ArtWanted { w: 240, h: 240 })).unwrap(); // 115200 B = 56 full + 512
    m.put(&art_begin(1, 5, 240, 240, 1), t(0)).unwrap();
    assert_eq!(m.rx_progress(), Some((0, 57)));
    assert_eq!(m.art_chunk(57, 2048), Err(NpError::BadLen)); // index past end
    assert_eq!(m.art_chunk(u16::MAX, 1), Err(NpError::BadLen));
    assert_eq!(m.art_chunk(0, 2049), Err(NpError::BadLen)); // oversize
    assert_eq!(m.art_chunk(0, 2047), Err(NpError::BadLen)); // short non-final
    assert_eq!(m.art_chunk(0, 0), Err(NpError::BadLen));
    assert_eq!(m.art_chunk(56, 2048), Err(NpError::BadLen)); // final overruns total
    assert_eq!(m.art_chunk(56, 100), Err(NpError::BadLen)); // final short
    assert_eq!(m.rx_progress(), Some((0, 57)));
    m.art_chunk(56, 512).unwrap();
    assert_eq!(m.rx_progress(), Some((1, 57)));
}

#[test]
fn art_begin_rejections() {
    let mut m = with_track();
    assert_eq!(m.put(&art_begin(1, 1, 160, 160, 1), t(0)), Err(NpError::ArtNotWanted));
    m.set_art_wanted(Some(W160)).unwrap();
    assert_eq!(m.put(&art_begin(2, 1, 160, 160, 1), t(0)), Err(NpError::NotCurrentTrack));
    assert_eq!(m.put(&art_begin(1, 1, 161, 160, 1), t(0)), Err(NpError::ArtSizeMismatch));
    assert_eq!(m.put(&art_begin(1, 1, 160, 160, 3), t(0)), Err(NpError::ArtSizeMismatch));
    assert_eq!(m.put(&art_begin(1, 1, 65535, 65535, 1), t(0)), Err(NpError::ArtSizeMismatch)); // never sized from wire
    assert_eq!(m.put(&art_begin(1, 1, 0, 0, 1), t(0)), Err(NpError::ArtSizeMismatch));
    assert_eq!(m.art_state(), ArtState::None);
}

#[test]
fn set_art_wanted_validates_and_invalidates() {
    let mut m = with_track();
    assert_eq!(m.set_art_wanted(Some(ArtWanted { w: 0, h: 5 })), Err(NpError::ArtSizeMismatch));
    assert_eq!(m.set_art_wanted(Some(ArtWanted { w: 400, h: 400 })), Err(NpError::ArtSizeMismatch));
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
    assert_eq!(m.set_art_wanted(Some(ArtWanted { w: 240, h: 240 })), Ok(NpAction::AbortRx));
    m.put(&art_begin(1, 2, 240, 240, 1), t(0)).unwrap();
    full_art(&mut m, 2, 115_200);
    m.put(&art_end(2), t(0)).unwrap();
    assert_eq!(m.set_art_wanted(None), Ok(NpAction::None));
    assert_eq!(m.art_state(), ArtState::None);
}

#[test]
fn art_end_unknown_xfer_and_out_of_order() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    assert_eq!(m.put(&art_end(1), t(0)), Err(NpError::XferUnknown)); // END before BEGIN
    m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
    assert_eq!(m.put(&art_end(2), t(0)), Err(NpError::XferUnknown));
    // new BEGIN aborts the previous: old xfer no longer valid, progress reset
    m.art_chunk(0, 2048).unwrap();
    m.put(&art_begin(1, 3, 160, 160, 1), t(0)).unwrap();
    assert_eq!(m.rx_progress(), Some((0, 25)));
    assert_eq!(m.put(&art_end(1), t(0)), Err(NpError::XferUnknown));
}

#[test]
fn rebegin_keeps_displayed_art_until_commit() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
    full_art(&mut m, 1, 51_200);
    m.put(&art_end(1), t(0)).unwrap();
    m.put(&art_begin(1, 2, 160, 160, 1), t(0)).unwrap();
    assert_eq!(m.art_state(), ArtState::Ready);
    assert_eq!(m.ready_art().unwrap().xfer_id, 1);
}

#[test]
fn art_none_marks_placeholder_and_aborts() {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
    assert_eq!(m.put(&art_none(1), t(0)), Ok(NpAction::AbortRx));
    assert!(m.art_declined());
    assert_eq!(m.art_state(), ArtState::None);
    assert_eq!(m.put(&art_none(2), t(0)), Err(NpError::NotCurrentTrack));
}

#[test]
fn clear_and_new_track_abort_open_receive() {
    for kill in [clear(0), track(2, 0, b"n", b"n")] {
        let mut m = with_track();
        m.set_art_wanted(Some(W160)).unwrap();
        m.put(&art_begin(1, 1, 160, 160, 1), t(0)).unwrap();
        assert_eq!(m.put(&kill, t(0)), Ok(NpAction::AbortRx));
        assert_eq!(m.art_state(), ArtState::None);
    }
}

fn status_inputs() -> StatusInputs {
    StatusInputs { boot_id: 0xA1B2_C3D4, status_rev: 7, face_w: 320, face_h: 240, wants_metadata: true, paused_dim: false, helper_present: true, art666: true }
}

#[test]
fn status_fixture_matches_disk_and_layout() {
    let mut np = NowPlaying::new();
    np.set_art_wanted(Some(ArtWanted { w: 160, h: 160 })).unwrap();
    np.put(&hello(1, "Mac"), t(0)).unwrap();
    np.put(&track(5, 1, b"Song", b"Band"), t(0)).unwrap();
    let mut b = [0u8; STATUS_LEN];
    np.encode_status(&status_inputs(), &mut b);
    check("status-v2.bin", &b);
    // status-v1.bin is frozen (what old firmware sends): v2 only appends,
    // apart from `len` and the larger `art_max_bytes`.
    let v1 = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/nowplaying/status-v1.bin")).unwrap();
    assert_eq!(v1.len(), 58);
    for (i, (&old, &new)) in v1.iter().zip(&b).enumerate() {
        if !(2..4).contains(&i) && !(28..32).contains(&i) {
            assert_eq!(old, new, "offset {i}");
        }
    }
    assert_eq!((b[58], b[59]), (2, 0b110));
    assert_eq!(&b[..4], &[1, 0, 60, 0]);
    assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 0xA1B2_C3D4);
    assert_eq!(u16::from_le_bytes(b[8..10].try_into().unwrap()), 7);
    assert_eq!(u32::from_le_bytes(b[10..14].try_into().unwrap()), 0xFE);
    assert_eq!((u16::from_le_bytes([b[14], b[15]]), u16::from_le_bytes([b[16], b[17]])), (320, 240));
    assert_eq!((b[18], b[19]), (1, 0b0111));
    assert_eq!((u16::from_le_bytes([b[20], b[21]]), u16::from_le_bytes([b[22], b[23]]), b[24], b[25]), (160, 160, 1, 128));
    assert_eq!(u16::from_le_bytes([b[26], b[27]]), 2048);
    assert_eq!(u32::from_le_bytes(b[28..32].try_into().unwrap()), 230_400);
    assert_eq!(u32::from_le_bytes(b[46..50].try_into().unwrap()), 5);
    assert_eq!((u16::from_le_bytes([b[54], b[55]]), u16::from_le_bytes([b[56], b[57]])), (3000, 1000));
    let mut sq = status_inputs();
    sq.face_w = 240;
    sq.art666 = false;
    np.encode_status(&sq, &mut b);
    assert_eq!(u32::from_le_bytes(b[28..32].try_into().unwrap()), 172_800);
    assert_eq!((b[24], b[58], b[59]), (1, 1, 0b110), "565 panel prefers 565, still accepts both");
    np.set_art_wanted(None).unwrap();
    np.encode_status(&status_inputs(), &mut b);
    assert_eq!((b[24], b[58], b[59]), (0, 0, 0b110));
}

#[test]
fn status_tracks_art_transfer_and_errors() {
    let mut np = NowPlaying::new();
    let mut b = [0u8; STATUS_LEN];
    np.set_art_wanted(Some(ArtWanted { w: 160, h: 160 })).unwrap();
    assert!(np.put(&art_begin(1, 9, 160, 160, 1), t(0)).is_err());
    np.encode_status(&status_inputs(), &mut b);
    assert_eq!((u16::from_le_bytes([b[38], b[39]]), b[40], b[41], b[52]), (9, RX_REJECTED, 5, 5));
    assert_eq!(u16::from_le_bytes([b[50], b[51]]), 1);
    np.put(&hello(1, "Mac"), t(0)).unwrap();
    np.put(&track(1, 1, b"S", b"B"), t(0)).unwrap();
    np.put(&art_begin(1, 10, 160, 160, 1), t(0)).unwrap();
    np.art_chunk(0, 2048).unwrap();
    np.encode_status(&status_inputs(), &mut b);
    assert_eq!((b[40], u16::from_le_bytes([b[42], b[43]]), u16::from_le_bytes([b[44], b[45]])), (RX_RECEIVING, 1, 25));
    np.put(&track(2, 1, b"S2", b"B"), t(0)).unwrap();
    np.encode_status(&status_inputs(), &mut b);
    assert_eq!(b[40], RX_ABORTED);
    assert_eq!(u32::from_le_bytes(b[34..38].try_into().unwrap()), 0);
    let before = u16::from_le_bytes([b[32], b[33]]);
    np.set_art_wanted(Some(ArtWanted { w: 240, h: 240 })).unwrap();
    np.encode_status(&status_inputs(), &mut b);
    assert_eq!(u16::from_le_bytes([b[32], b[33]]), before + 1);
}

// ---- bead ytto: content hash identity and duplicate-commit dedupe ----

/// Send a whole 160x160 RGB565 image whose byte at offset i is `f(i)`,
/// chunks in `order`, as transfer `xfer` for track 1; returns the END result.
fn send_img(m: &mut NowPlaying, xfer: u16, order: &[u16], f: impl Fn(usize) -> u8) -> Result<NpAction, NpError> {
    send_img_for(m, 1, xfer, order, f, t(0))
}

fn send_img_for(m: &mut NowPlaying, track_id: u32, xfer: u16, order: &[u16], f: impl Fn(usize) -> u8, now: Instant) -> Result<NpAction, NpError> {
    m.put(&art_begin(track_id, xfer, 160, 160, 1), now).unwrap();
    for &i in order {
        let start = usize::from(i) * 2048;
        let end = (start + 2048).min(51_200);
        let data: Vec<u8> = (start..end).map(&f).collect();
        m.art_chunk_data(i, &data).unwrap();
    }
    m.put(&art_end(xfer), now)
}

fn fwd() -> Vec<u16> {
    (0..25).collect()
}

fn art_model() -> NowPlaying {
    let mut m = with_track();
    m.set_art_wanted(Some(W160)).unwrap();
    m
}

#[test]
fn same_pixels_same_track_commit_is_unchanged_and_keeps_the_shown_art() {
    let mut m = art_model();
    let first = send_img(&mut m, 5, &fwd(), |i| (i % 251) as u8).unwrap();
    let NpAction::ArtCommitted { hash, .. } = first else { panic!("{first:?}") };
    let shown = m.ready_art().unwrap();
    let second = send_img(&mut m, 6, &fwd(), |i| (i % 251) as u8).unwrap();
    assert_eq!(second, NpAction::ArtUnchanged { xfer_id: 6, hash });
    assert_eq!(m.ready_art(), Some(shown), "ready (xfer id, hash) untouched so the view stays valid");
    assert_eq!(m.art_state(), ArtState::Ready);
    let mut b = [0u8; STATUS_LEN];
    m.encode_status(&status_inputs(), &mut b);
    assert_eq!((u16::from_le_bytes([b[38], b[39]]), b[40]), (6, RX_COMMITTED), "helper sees the ack for the new xfer");
    assert_eq!(u32::from_le_bytes([b[34], b[35], b[36], b[37]]), 1, "art_have_track_id still the shown art");
}

#[test]
fn hash_is_independent_of_chunk_arrival_order() {
    let mut a = art_model();
    let mut b = art_model();
    let rev: Vec<u16> = (0..25).rev().collect();
    let ha = send_img(&mut a, 1, &fwd(), |i| (i * 7 % 256) as u8).unwrap();
    let hb = send_img(&mut b, 1, &rev, |i| (i * 7 % 256) as u8).unwrap();
    let (NpAction::ArtCommitted { hash: x, .. }, NpAction::ArtCommitted { hash: y, .. }) = (ha, hb) else { panic!() };
    assert_eq!(x, y);
}

#[test]
fn real_art_change_on_the_same_track_commits_with_a_new_hash() {
    let mut m = art_model();
    let NpAction::ArtCommitted { hash: h1, .. } = send_img(&mut m, 5, &fwd(), |i| (i % 251) as u8).unwrap() else { panic!() };
    let r = send_img(&mut m, 6, &fwd(), |i| (i % 241) as u8).unwrap();
    let NpAction::ArtCommitted { xfer_id: 6, hash: h2, .. } = r else { panic!("{r:?}") };
    assert_ne!(h1, h2);
    assert_eq!(m.ready_art().map(|r| (r.xfer_id, r.hash)), Some((6, h2)));
}

#[test]
fn one_changed_byte_changes_the_hash() {
    let mut m = art_model();
    let NpAction::ArtCommitted { hash: h1, .. } = send_img(&mut m, 5, &fwd(), |_| 9).unwrap() else { panic!() };
    let r = send_img(&mut m, 6, &fwd(), |i| if i == 51_199 { 8 } else { 9 }).unwrap();
    assert!(matches!(r, NpAction::ArtCommitted { hash, .. } if hash != h1), "{r:?}");
}

#[test]
fn a_new_track_never_dedupes_against_the_old_tracks_art() {
    let mut m = art_model();
    send_img(&mut m, 5, &fwd(), |i| (i % 251) as u8).unwrap();
    m.put(&track(2, 1, b"B", b"B"), t(0)).unwrap();
    assert_eq!(m.ready_art().map(|r| r.track_id), Some(1), "TRACK stages: the old pair stays on screen");
    assert_eq!(m.incoming_track_id(), Some(2));
    m.put(&art_begin(2, 6, 160, 160, 1), t(0)).unwrap();
    for i in 0..25u16 {
        let start = usize::from(i) * 2048;
        let data: Vec<u8> = (start..(start + 2048).min(51_200)).map(|i| (i % 251) as u8).collect();
        m.art_chunk_data(i, &data).unwrap();
    }
    assert!(matches!(m.put(&art_end(6), t(0)), Ok(NpAction::ArtCommitted { xfer_id: 6, .. })));
}

// ---- bead cd5x: staged track change ----

fn px(i: usize) -> u8 {
    (i % 251) as u8
}

/// Track 1 "Song"/"Band" playing with committed art (xfer 5), at t(0).
fn art_shown() -> NowPlaying {
    let mut m = art_model();
    m.put(&state(1, 2, 1000, 1000, 9000), t(0)).unwrap();
    send_img(&mut m, 5, &fwd(), px).unwrap();
    m
}

/// `art_shown` plus TRACK 2 "Next"/"Other" (art will follow) at t(100).
fn staged() -> NowPlaying {
    let mut m = art_shown();
    m.put(&track(2, 1, b"Next", b"Other"), t(100)).unwrap();
    assert!(m.is_staged());
    m
}

fn status34(m: &NowPlaying) -> u32 {
    let mut b = [0u8; STATUS_LEN];
    m.encode_status(&status_inputs(), &mut b);
    u32::from_le_bytes([b[34], b[35], b[36], b[37]])
}

fn assert_shows(m: &NowPlaying, id: u32, title: &str, art_of: Option<u32>) {
    assert_eq!(m.lines().0, Some(title));
    assert_eq!(m.track_id(), Some(id));
    assert_eq!(m.ready_art().map(|r| r.track_id), art_of);
}

#[test]
fn staged_track_holds_old_title_and_art() {
    let m = staged();
    assert_shows(&m, 1, "Song", Some(1));
    assert_eq!(m.lines().1, Some("Band"));
    assert_eq!(m.incoming_track_id(), Some(2));
    assert_eq!(m.art_state(), ArtState::Ready);
}

#[test]
fn commit_swaps_title_and_art_in_one_call() {
    let mut m = staged();
    m.put(&art_begin(2, 6, 160, 160, 1), t(200)).unwrap();
    assert_shows(&m, 1, "Song", Some(1));
    for i in 0..25u16 {
        let start = usize::from(i) * 2048;
        let data: Vec<u8> = (start..(start + 2048).min(51_200)).map(|i| px(i + 1)).collect();
        m.art_chunk_data(i, &data).unwrap();
        assert_shows(&m, 1, "Song", Some(1));
    }
    assert!(matches!(m.put(&art_end(6), t(300)), Ok(NpAction::ArtCommitted { xfer_id: 6, .. })));
    assert_shows(&m, 2, "Next", Some(2));
    assert!(!m.is_staged());
}

#[test]
fn art_none_swaps_to_new_title_with_no_art() {
    let mut m = staged();
    assert_eq!(m.put(&art_none(2), t(200)), Ok(NpAction::None));
    assert_shows(&m, 2, "Next", None);
    assert!(m.art_declined());
    assert!(!m.is_staged());
}

#[test]
fn no_art_follow_track_swaps_at_once() {
    let mut m = art_shown();
    m.put(&track(2, 0, b"Next", b"Other"), t(100)).unwrap();
    assert_shows(&m, 2, "Next", None);
    assert!(!m.is_staged());
    // same-id correction to "no art" while staged
    let mut m = staged();
    m.put(&track(2, 0, b"Next", b"Other"), t(150)).unwrap();
    assert_shows(&m, 2, "Next", None);
    assert!(!m.is_staged());
}

#[test]
fn soft_timeout_swaps_when_no_receive_is_open() {
    let mut m = staged();
    m.tick(t(100 + 1499));
    assert_shows(&m, 1, "Song", Some(1));
    m.tick(t(100 + 1500));
    assert_shows(&m, 2, "Next", None);
    assert!(!m.is_staged());
}

#[test]
fn open_receive_extends_hold_to_hard_cap() {
    let mut m = staged();
    m.put(&art_begin(2, 6, 160, 160, 1), t(200)).unwrap();
    for now in [100 + 1500, 100 + 2999] {
        m.touch(t(now));
        m.tick(t(now));
        assert_shows(&m, 1, "Song", Some(1));
        assert!(m.rx_progress().is_some());
    }
    m.touch(t(3100));
    m.tick(t(100 + 3000));
    assert_shows(&m, 2, "Next", None);
    assert!(m.rx_progress().is_some(), "the hard cap must not abort the receive");
    // and the late commit still shows its art
    for i in 0..25u16 {
        m.art_chunk(i, if i == 24 { 51_200 - 24 * 2048 } else { 2048 }).unwrap();
    }
    assert!(matches!(m.put(&art_end(6), t(3200)), Ok(NpAction::ArtCommitted { .. })));
    assert_shows(&m, 2, "Next", Some(2));
}

#[test]
fn restage_keeps_original_shown_and_first_deadline() {
    let mut m = staged();
    m.put(&art_begin(2, 6, 160, 160, 1), t(200)).unwrap();
    assert_eq!(m.put(&track(3, 1, b"Third", b"X"), t(1000)), Ok(NpAction::AbortRx));
    assert_shows(&m, 1, "Song", Some(1));
    assert_eq!(m.incoming_track_id(), Some(3));
    m.put(&art_begin(3, 7, 160, 160, 1), t(1100)).unwrap();
    // an open receive blocks the soft rule, so only first_at (100) can end it
    m.touch(t(3099));
    m.tick(t(3099));
    assert_shows(&m, 1, "Song", Some(1));
    m.touch(t(3100));
    m.tick(t(3100));
    assert_shows(&m, 3, "Third", None);
}

#[test]
fn restage_resets_the_soft_clock() {
    let mut m = staged();
    m.put(&track(3, 1, b"Third", b"X"), t(1000)).unwrap();
    m.tick(t(1000 + 1499));
    assert_shows(&m, 1, "Song", Some(1));
    m.tick(t(1000 + 1500));
    assert_shows(&m, 3, "Third", None);
}

#[test]
fn state_is_live_while_staged() {
    let mut m = staged();
    assert_eq!(m.put(&state(1, 2, 1000, 5000, 9000), t(200)), Err(NpError::NotCurrentTrack));
    m.put(&state(2, 3, 0, 4000, 200_000), t(200)).unwrap();
    assert_eq!(m.play_state(), PlayState::Paused);
    assert_eq!(m.position_ms(t(5000)), Some(4000));
    assert_eq!(m.duration_ms(), Some(200_000));
    assert_shows(&m, 1, "Song", Some(1));
}

#[test]
fn status_never_claims_old_art_for_the_incoming_track() {
    let mut m = staged();
    assert_eq!(status34(&m), 0);
    m.put(&art_begin(2, 6, 160, 160, 1), t(200)).unwrap();
    assert_eq!(status34(&m), 0);
    full_art(&mut m, 6, 51_200);
    m.put(&art_end(6), t(300)).unwrap();
    assert_eq!(status34(&m), 2);
}

#[test]
fn no_dedupe_across_tracks_while_staged() {
    let mut m = staged();
    // byte-identical pixels to track 1's art: must still commit for track 2
    let r = send_img_for(&mut m, 2, 6, &fwd(), px, t(200)).unwrap();
    assert!(matches!(r, NpAction::ArtCommitted { xfer_id: 6, .. }), "{r:?}");
    assert_shows(&m, 2, "Next", Some(2));
}

#[test]
fn clear_hello_lease_and_wanted_change_end_the_window() {
    type Case = (&'static str, fn(&mut NowPlaying));
    let cases: [Case; 6] = [
        ("clear", |m| {
            m.put(&clear(0), t(200)).unwrap();
        }),
        ("new nonce", |m| {
            m.put(&hello(99, "Other"), t(200)).unwrap();
        }),
        ("lease expiry", |m| {
            m.tick(t(100 + 3001));
        }),
        ("link lost", |m| {
            m.link_lost();
        }),
        ("wanted change", |m| {
            m.set_art_wanted(Some(ArtWanted { w: 120, h: 120 })).unwrap();
        }),
        ("art off", |m| {
            m.set_art_wanted(None).unwrap();
        }),
    ];
    for (name, f) in cases {
        let mut m = staged();
        f(&mut m);
        assert!(!m.is_staged(), "{name}");
        assert!(m.ready_art().is_none(), "{name}: old art must not outlive the window");
        if name.starts_with("wanted") || name == "art off" {
            assert_shows(&m, 2, "Next", None);
        } else {
            assert_eq!(m.lines(), (None, None), "{name}");
        }
    }
}

#[test]
fn not_staged_when_block_hidden_or_art_off() {
    // art off
    let mut m = art_shown();
    m.set_art_wanted(None).unwrap();
    m.put(&track(2, 1, b"Next", b"Other"), t(100)).unwrap();
    assert!(!m.is_staged());
    assert_shows(&m, 2, "Next", None);
    // block hidden: Stopped for longer than the grace
    let mut m = art_shown();
    m.put(&state(1, 1, 0, 0, 9000), t(1000)).unwrap();
    m.put(&track(2, 1, b"Next", b"Other"), t(1000 + 10_001)).unwrap();
    assert!(!m.is_staged());
    assert_shows(&m, 2, "Next", None);
    // nothing shown yet (first track)
    let mut m = NowPlaying::new();
    m.put(&hello(7, "Mac"), t(0)).unwrap();
    m.set_art_wanted(Some(W160)).unwrap();
    m.put(&track(5, 1, b"A", b"B"), t(0)).unwrap();
    assert!(!m.is_staged());
}

#[test]
fn return_to_the_shown_track_unstages_and_keeps_its_art() {
    let mut m = staged();
    m.put(&track(1, 1, b"Song", b"Band"), t(200)).unwrap();
    assert!(!m.is_staged());
    assert_shows(&m, 1, "Song", Some(1));
}

#[test]
fn pairing_invariant_fuzz() {
    let mut seed = 0x1234_5678_u32;
    let mut rnd = move |n: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % n
    };
    let mut commits = 0u32;
    let mut staged_steps = 0u32;
    for _round in 0..40 {
        let mut m = art_shown();
        let mut now = 0u64;
        let mut stage_began: Option<u64> = None;
        let mut xfer = 10u16;
        for _step in 0..300 {
            now += u64::from(rnd(400));
            match rnd(7) {
                0 | 1 => {
                    let id = 1 + rnd(4);
                    let title = alloc::format!("T{id}");
                    let _ = m.put(&track(id, u8::from(rnd(5) != 0), title.as_bytes(), b"A"), t(now));
                }
                2 | 3 => {
                    let id = 1 + rnd(4);
                    xfer += 1;
                    if m.put(&art_begin(id, xfer, 160, 160, 1), t(now)).is_ok() && rnd(3) != 0 {
                        for i in 0..25u16 {
                            let _ = m.art_chunk(i, if i == 24 { 51_200 - 24 * 2048 } else { 2048 });
                        }
                        if matches!(m.put(&art_end(xfer), t(now)), Ok(NpAction::ArtCommitted { .. })) {
                            commits += 1;
                        }
                    }
                }
                4 => {
                    let _ = m.put(&art_none(1 + rnd(4)), t(now));
                }
                5 => {
                    let id = 1 + rnd(4);
                    let _ = m.put(&state(id, 2, 1000, rnd(5000), 9000), t(now));
                }
                _ => m.touch(t(now)),
            }
            m.touch(t(now));
            m.tick(t(now));
            // I1: art is only beside the track it belongs to.
            if let Some(r) = m.ready_art() {
                assert_eq!(Some(r.track_id), m.track_id());
            }
            // I2: title text and id are one pair (title is "T<id>").
            if let (Some(id), Some(title)) = (m.track_id(), m.lines().0) {
                if id != 1 || title != "Song" {
                    assert_eq!(title, alloc::format!("T{id}"));
                }
            }
            // I3: a window never outlives the hard cap (a tick ran just now).
            if m.is_staged() {
                staged_steps += 1;
                let began = *stage_began.get_or_insert(now);
                assert!(now - began < 3000, "window older than STAGE_HARD");
            } else {
                stage_began = None;
            }
        }
    }
    assert!(commits > 20 && staged_steps > 200, "fuzz must exercise staging: commits={commits} staged={staged_steps}");
}

#[test]
fn drawn_eq_ignores_receive_progress_and_staging() {
    let mut m = art_shown();
    m.put(&state(1, 2, 1000, 1000, 9000), t(0)).unwrap();
    let base = m.clone();
    // entering a window with nothing time-dependent changes no drawn field
    let mut s = m.clone();
    s.put(&track(2, 1, b"Next", b"Other"), t(100)).unwrap();
    assert!(s.is_staged());
    s.put(&state(2, 2, 1000, 1000, 9000), t(100)).unwrap();
    // (play/anchor/duration are live: compare after re-seeding them equal)
    let mut s2 = base.clone();
    s2.put(&track(2, 1, b"Next", b"Other"), t(100)).unwrap();
    s2.put(&state(2, 2, 1000, 1000, 9000), t(0)).unwrap();
    assert!(base.drawn_eq(&s2), "staging itself paints nothing");
    // receive progress paints nothing
    let mut r = s2.clone();
    r.put(&art_begin(2, 6, 160, 160, 1), t(200)).unwrap();
    r.art_chunk(0, 2048).unwrap();
    assert!(s2.drawn_eq(&r));
    // the swap does
    r.tick(t(100 + 3000));
    assert!(!s2.drawn_eq(&r));
    assert!(!base.drawn_eq(&r));
}
