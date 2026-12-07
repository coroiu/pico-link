//! Wire encoders for every host-to-device `NP_PUT` message and the decoder for
//! the `NP_GET_STATUS` snapshot (protocol doc secs 4-5). The device side lives
//! in `core/src/app/now_playing.rs`; the golden tests below pin both together.

pub const NP_PROTO: u8 = 1;
pub const MAX_TEXT_BYTES: usize = 128;
pub const MAX_HOST_NAME_BYTES: usize = 32;
pub const ART_CHUNK_LEN: usize = 2048;
pub const ART_FORMAT_RGB565: u8 = 1;
pub const ART_FORMAT_RGB888: u8 = 2;
pub const POSITION_UNKNOWN: u32 = 0xFFFF_FFFF;
/// Shortest snapshot accepted (old firmware).
pub const STATUS_LEN: usize = 58;
/// Snapshots at least this long carry the art format fields (bytes 58, 59).
const STATUS_LEN_ART_FORMATS: usize = 60;

pub const MSG_HELLO: u8 = 1;
pub const MSG_TRACK: u8 = 2;
pub const MSG_STATE: u8 = 3;
pub const MSG_ART_BEGIN: u8 = 4;
pub const MSG_ART_END: u8 = 5;
pub const MSG_ART_NONE: u8 = 6;
pub const MSG_CLEAR: u8 = 7;

pub const RX_IDLE: u8 = 0;
pub const RX_RECEIVING: u8 = 1;
pub const RX_COMMITTED: u8 = 2;
pub const RX_REJECTED: u8 = 3;
pub const RX_ABORTED: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    NoSession = 0,
    Stopped = 1,
    Playing = 2,
    Paused = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearReason {
    NothingPlaying = 0,
    HelperExiting = 1,
    Privacy = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeError {
    /// A string exceeds its wire cap (the helper must truncate first; the
    /// device rejects, never clamps).
    TextTooLong,
    /// `track_id` 0 is reserved for "none".
    TrackIdZero,
}

fn put(msg: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![NP_PROTO, msg];
    // Bodies are bounded by the callers (strings <= 128 B each).
    v.extend_from_slice(&u16::try_from(body.len()).expect("body fits u16").to_le_bytes());
    v.extend_from_slice(body);
    v
}

fn push_str(b: &mut Vec<u8>, s: &str, cap: usize) -> Result<(), EncodeError> {
    if s.len() > cap {
        return Err(EncodeError::TextTooLong);
    }
    b.push(u8::try_from(s.len()).map_err(|_| EncodeError::TextTooLong)?);
    b.extend_from_slice(s.as_bytes());
    Ok(())
}

pub fn hello(nonce: u32, host_name: &str) -> Result<Vec<u8>, EncodeError> {
    let mut b = nonce.to_le_bytes().to_vec();
    push_str(&mut b, host_name, MAX_HOST_NAME_BYTES)?;
    Ok(put(MSG_HELLO, &b))
}

pub fn track(track_id: u32, art_will_follow: bool, title: &str, artist: &str) -> Result<Vec<u8>, EncodeError> {
    if track_id == 0 {
        return Err(EncodeError::TrackIdZero);
    }
    let mut b = track_id.to_le_bytes().to_vec();
    b.push(u8::from(art_will_follow));
    push_str(&mut b, title, MAX_TEXT_BYTES)?;
    push_str(&mut b, artist, MAX_TEXT_BYTES)?;
    Ok(put(MSG_TRACK, &b))
}

#[must_use]
pub fn state(track_id: u32, play: PlayState, rate_permille: u16, position_ms: u32, duration_ms: u32) -> Vec<u8> {
    let mut b = track_id.to_le_bytes().to_vec();
    b.push(play as u8);
    b.extend(rate_permille.to_le_bytes());
    b.extend(position_ms.to_le_bytes());
    b.extend(duration_ms.to_le_bytes());
    put(MSG_STATE, &b)
}

#[must_use]
pub fn art_begin(track_id: u32, xfer_id: u16, w: u16, h: u16, format: u8) -> Vec<u8> {
    let mut b = track_id.to_le_bytes().to_vec();
    b.extend(xfer_id.to_le_bytes());
    b.extend(w.to_le_bytes());
    b.extend(h.to_le_bytes());
    b.push(format);
    put(MSG_ART_BEGIN, &b)
}

#[must_use]
pub fn art_end(xfer_id: u16) -> Vec<u8> {
    put(MSG_ART_END, &xfer_id.to_le_bytes())
}

#[must_use]
pub fn art_none(track_id: u32) -> Vec<u8> {
    put(MSG_ART_NONE, &track_id.to_le_bytes())
}

#[must_use]
pub fn clear(reason: ClearReason) -> Vec<u8> {
    put(MSG_CLEAR, &[reason as u8])
}

/// Decoded `NP_GET_STATUS` snapshot (np_proto 1). Reads `len` and ignores any
/// tail (append-only within np_proto).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub boot_id: u32,
    pub status_rev: u16,
    pub msg_mask: u32,
    pub face_w: u16,
    pub face_h: u16,
    pub charset: u8,
    pub wants_metadata: bool,
    pub wants_art: bool,
    pub helper_present: bool,
    pub paused_dim: bool,
    pub art_w: u16,
    pub art_h: u16,
    pub art_format: u8,
    pub max_text_bytes: u8,
    pub chunk_len: u16,
    pub art_max_bytes: u32,
    pub art_req_seq: u16,
    pub art_have_track_id: u32,
    pub rx_xfer_id: u16,
    pub rx_state: u8,
    pub rx_error: u8,
    pub rx_chunks_done: u16,
    pub rx_chunks_total: u16,
    pub track_id_seen: u32,
    pub put_rejects: u16,
    pub last_put_error: u8,
    pub lease_ms: u16,
    pub heartbeat_ms: u16,
    /// The format the device wants now; `None` on old firmware.
    pub art_format_pref: Option<u8>,
    /// Bit N = `art_format` N accepted; `None` on old firmware.
    pub art_formats_mask: Option<u8>,
}

/// Pixel format of an art transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ArtFormat {
    Rgb565 = ART_FORMAT_RGB565,
    Rgb888 = ART_FORMAT_RGB888,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusError {
    TooShort,
    BadProto(u8),
    BadLen,
}

impl Status {
    pub fn decode(b: &[u8]) -> Result<Self, StatusError> {
        if b.len() < 4 {
            return Err(StatusError::TooShort);
        }
        if b[0] != NP_PROTO {
            return Err(StatusError::BadProto(b[0]));
        }
        let len = usize::from(u16::from_le_bytes([b[2], b[3]]));
        if len < STATUS_LEN || b.len() < len {
            return Err(if b.len() < STATUS_LEN { StatusError::TooShort } else { StatusError::BadLen });
        }
        let u16at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let u32at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let flags = b[19];
        Ok(Self {
            boot_id: u32at(4),
            status_rev: u16at(8),
            msg_mask: u32at(10),
            face_w: u16at(14),
            face_h: u16at(16),
            charset: b[18],
            wants_metadata: flags & 1 != 0,
            wants_art: flags & 2 != 0,
            helper_present: flags & 4 != 0,
            paused_dim: flags & 8 != 0,
            art_w: u16at(20),
            art_h: u16at(22),
            art_format: b[24],
            max_text_bytes: b[25],
            chunk_len: u16at(26),
            art_max_bytes: u32at(28),
            art_req_seq: u16at(32),
            art_have_track_id: u32at(34),
            rx_xfer_id: u16at(38),
            rx_state: b[40],
            rx_error: b[41],
            rx_chunks_done: u16at(42),
            rx_chunks_total: u16at(44),
            track_id_seen: u32at(46),
            put_rejects: u16at(50),
            last_put_error: b[52],
            lease_ms: u16at(54),
            heartbeat_ms: u16at(56),
            art_format_pref: (len >= STATUS_LEN_ART_FORMATS).then(|| b[58]),
            art_formats_mask: (len >= STATUS_LEN_ART_FORMATS).then(|| b[59]),
        })
    }

    /// What to send: the device's preference if this helper knows it and the
    /// mask accepts it, otherwise RGB565 if the legacy field (offset 24) says
    /// so. `None` = send no art.
    #[must_use]
    pub fn send_format(&self) -> Option<ArtFormat> {
        let accepted = |f: u8| self.art_formats_mask.is_some_and(|m| m & (1 << f) != 0);
        match self.art_format_pref {
            Some(ART_FORMAT_RGB888) if accepted(ART_FORMAT_RGB888) => Some(ArtFormat::Rgb888),
            Some(ART_FORMAT_RGB565) if accepted(ART_FORMAT_RGB565) => Some(ArtFormat::Rgb565),
            _ => (self.art_format == ART_FORMAT_RGB565).then_some(ArtFormat::Rgb565),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pico_link_core::app::now_playing as np;
    use pico_link_core::render::Instant;
    use std::path::Path;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/nowplaying").join(name)).unwrap()
    }

    #[test]
    fn golden_hello() {
        assert_eq!(hello(0xDEAD_BEEF, "Mac").unwrap(), fixture("put-hello.bin"));
    }
    #[test]
    fn golden_track() {
        assert_eq!(track(1, true, "Song", "Band").unwrap(), fixture("put-track.bin"));
    }
    #[test]
    fn golden_track_utf8_is_raw_bytes() {
        assert_eq!(track(2, false, "Caf\u{e9} \u{65e5}\u{672c}", "\u{c5}ngstr\u{f6}m").unwrap(), fixture("put-track-utf8.bin"));
    }
    #[test]
    fn golden_states() {
        assert_eq!(state(1, PlayState::Playing, 1000, 5000, 200_000), fixture("put-state-playing.bin"));
        assert_eq!(state(1, PlayState::Paused, 0, 5000, 200_000), fixture("put-state-paused.bin"));
    }
    #[test]
    fn golden_art_and_clear() {
        assert_eq!(art_begin(1, 9, 160, 160, 1), fixture("put-art-begin.bin"));
        assert_eq!(art_begin(1, 9, 160, 160, ART_FORMAT_RGB888), fixture("put-art-begin-888.bin"));
        assert_eq!(art_end(9), fixture("put-art-end.bin"));
        assert_eq!(art_none(1), fixture("put-art-none.bin"));
        assert_eq!(clear(ClearReason::NothingPlaying), fixture("put-clear.bin"));
    }

    #[test]
    fn rejects_overlong_and_zero_id() {
        assert_eq!(track(1, false, &"x".repeat(129), "a"), Err(EncodeError::TextTooLong));
        assert_eq!(track(1, false, "a", &"x".repeat(129)), Err(EncodeError::TextTooLong));
        assert!(track(1, false, &"x".repeat(128), "a").is_ok());
        assert_eq!(track(0, false, "a", "b"), Err(EncodeError::TrackIdZero));
        assert_eq!(hello(1, &"h".repeat(33)), Err(EncodeError::TextTooLong));
    }

    #[test]
    fn status_fixture_decodes() {
        let s = Status::decode(&fixture("status-v1.bin")).unwrap();
        assert_eq!((s.face_w, s.face_h), (320, 240));
        assert_eq!((s.art_w, s.art_h, s.art_format), (160, 160, 1));
        assert!(s.wants_metadata && s.wants_art && s.helper_present && !s.paused_dim);
        assert_eq!(s.boot_id, 0xA1B2_C3D4);
        assert_eq!(s.msg_mask, 0xFE);
        assert_eq!((s.chunk_len, s.max_text_bytes), (2048, 128));
        assert_eq!(s.art_max_bytes, 153_600);
        assert_eq!((s.lease_ms, s.heartbeat_ms), (3000, 1000));
        assert_eq!(s.charset, 1);
    }

    #[test]
    fn send_format_follows_the_device() {
        let v1 = Status::decode(&fixture("status-v1.bin")).unwrap();
        assert_eq!((v1.art_format_pref, v1.art_formats_mask), (None, None));
        assert_eq!(v1.send_format(), Some(ArtFormat::Rgb565));

        let v2 = Status::decode(&fixture("status-v2.bin")).unwrap();
        assert_eq!((v2.art_format, v2.art_format_pref, v2.art_formats_mask), (1, Some(2), Some(0b110)));
        assert_eq!(v2.send_format(), Some(ArtFormat::Rgb888));

        let with = |pref, mask| Status { art_format_pref: Some(pref), art_formats_mask: Some(mask), ..v2 }.send_format();
        assert_eq!(with(1, 0b110), Some(ArtFormat::Rgb565), "board prefers 565");
        assert_eq!(with(2, 0b010), Some(ArtFormat::Rgb565), "preference not in the mask");
        assert_eq!(with(7, 0xFF), Some(ArtFormat::Rgb565), "unknown preference");
        assert_eq!(Status { art_format: 0, art_format_pref: Some(0), ..v2 }.send_format(), None);
    }

    #[test]
    fn status_decode_errors() {
        assert_eq!(Status::decode(&[1, 0]), Err(StatusError::TooShort));
        let mut b = fixture("status-v1.bin");
        assert_eq!(Status::decode(&b[..40]), Err(StatusError::TooShort));
        b[0] = 9;
        assert_eq!(Status::decode(&b), Err(StatusError::BadProto(9)));
        // A longer snapshot (future append) decodes; a len field past the data does not.
        let mut c = fixture("status-v1.bin");
        c.extend_from_slice(&[0xAA; 6]);
        c[2] = 64;
        assert!(Status::decode(&c).is_ok());
        c[2] = 80;
        assert_eq!(Status::decode(&c), Err(StatusError::BadLen));
    }

    /// Round trip: every message the encoder emits is accepted by the real
    /// device-side decoder, and the model reacts as the protocol says.
    #[test]
    fn device_accepts_encoder_output() {
        let t = |ms: u64| Instant::from_micros(ms * 1000);
        let mut m = np::NowPlaying::new();
        m.put(&hello(7, "Mac").unwrap(), t(0)).unwrap();
        m.put(&track(5, true, "Song", "Band").unwrap(), t(0)).unwrap();
        m.put(&state(5, PlayState::Playing, 1000, 1000, 180_000), t(10)).unwrap();
        m.set_art_wanted(Some(np::ArtWanted { w: 160, h: 160 })).unwrap();
        m.put(&art_begin(5, 3, 160, 160, ART_FORMAT_RGB565), t(20)).unwrap();
        let total: usize = 160 * 160 * 2;
        for i in 0..total.div_ceil(ART_CHUNK_LEN) {
            let len = ART_CHUNK_LEN.min(total - i * ART_CHUNK_LEN);
            m.art_chunk(u16::try_from(i).unwrap(), len).unwrap();
        }
        m.put(&art_end(3), t(30)).unwrap();
        assert_eq!(m.ready_art().map(|a| (a.w, a.h, a.len)), Some((160, 160, 51_200)));
        m.put(&art_none(5), t(40)).unwrap();
        m.put(&clear(ClearReason::HelperExiting), t(50)).unwrap();
        assert_eq!(m.track_id(), None);
    }

    #[test]
    fn device_status_matches_decoder() {
        let mut m = np::NowPlaying::new();
        m.set_art_wanted(Some(np::ArtWanted { w: 240, h: 240 })).unwrap();
        let inp = np::StatusInputs { boot_id: 77, status_rev: 3, face_w: 240, face_h: 240, wants_metadata: true, paused_dim: false, helper_present: false, art666: false };
        let mut out = [0u8; np::STATUS_LEN];
        m.encode_status(&inp, &mut out);
        let s = Status::decode(&out).unwrap();
        assert_eq!((s.boot_id, s.art_w, s.art_h, s.art_max_bytes), (77, 240, 240, 172_800));
        assert!(s.wants_art && s.wants_metadata);
        assert_eq!(s.send_format(), Some(ArtFormat::Rgb565));
        m.encode_status(&np::StatusInputs { art666: true, ..inp }, &mut out);
        assert_eq!(Status::decode(&out).unwrap().send_format(), Some(ArtFormat::Rgb888));
    }
}
