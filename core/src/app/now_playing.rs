//! Now-playing model and strict `NP_PUT` decoder (bead `pico-link-24wp.17`,
//! task P1 of `.planning/design/2026-12-06-now-playing-protocol.md`).
//!
//! Pure data: no FFI, no rendering, no platform types. Every wire value is
//! checked against a compile-time cap before use; nothing is ever sized from
//! the wire (strings live in fixed arrays, art size is derived from the
//! device's own wanted size). Hostile input yields a typed [`NpError`].
//!
//! Text rule (UI doc + protocol sec 8): wire text is UTF-8, decoded lossily;
//! controls become a space; any codepoint the Latin-1 fonts cannot draw
//! becomes `?`. A string with **zero visible glyphs** (every char either
//! blank or substituted) is *absent*, and the artist moves up into the title
//! line (see [`NowPlaying::lines`]).

use crate::render::art_layer::ArtFormat;
use crate::render::Instant;
use core::time::Duration;

pub const NP_PROTO: u8 = 1;
pub const MAX_TEXT_BYTES: usize = 128;
pub const MAX_HOST_NAME_BYTES: usize = 32;
pub const MAX_PUT_LEN: usize = 512;
pub const HEADER_LEN: usize = 4;
pub const ART_CHUNK_LEN: usize = 2048;
/// The largest image of any accepted format: 320x240 RGB888.
pub const MAX_ART_BYTES: usize = 230_400;
pub const MAX_ART_CHUNKS: usize = MAX_ART_BYTES.div_ceil(ART_CHUNK_LEN); // 113
const ART_BITMAP_WORDS: usize = MAX_ART_CHUNKS.div_ceil(32);
pub const ART_FORMAT_RGB565: u8 = ArtFormat::Rgb565 as u8;
pub const ART_FORMAT_RGB888: u8 = ArtFormat::Rgb888 as u8;
/// Status `art_formats_mask`: bit N = `art_format` N accepted.
pub const ART_FORMATS_MASK: u8 = (1 << ART_FORMAT_RGB565) | (1 << ART_FORMAT_RGB888);
pub const POSITION_UNKNOWN: u32 = 0xFFFF_FFFF;
/// Device-dictated helper lease (protocol sec 7).
pub const HELPER_LEASE: Duration = Duration::from_millis(3000);
/// Block removal grace for Stopped / no-session (UI doc 1.5).
pub const STOPPED_GRACE: Duration = Duration::from_secs(10);
/// Snap threshold between predicted and received position (protocol sec 5).
pub const POSITION_SNAP_MS: u32 = 1000;
/// Staged track change (bead `pico-link-cd5x`): with no art receive open, the
/// previous title+art pair is held at most this long after the newest TRACK.
pub const STAGE_SOFT: Duration = Duration::from_millis(1500);
/// Hard cap on the hold, measured from the first TRACK of the window, even
/// with a receive open (a full RGB888 image is ~1 s of wire alone).
pub const STAGE_HARD: Duration = Duration::from_millis(3000);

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

/// Length of the `NP_GET_STATUS` snapshot (protocol sec 4). Append-only
/// within np_proto 1: bytes 58 and 59 are the art format fields.
pub const STATUS_LEN: usize = 60;
/// Byte range of `status_rev` inside the snapshot (excluded from change compare).
pub const STATUS_REV_RANGE: core::ops::Range<usize> = 8..10;
/// `msg_mask`: bit N = `NP_PUT` msg N supported (msgs 1..=7).
pub const MSG_MASK: u32 = 0xFE;

/// Device-side inputs to the status snapshot that the model does not own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusInputs {
    /// Random per boot (C supplies it).
    pub boot_id: u32,
    /// Bumped by the caller on any byte change (encode-compare).
    pub status_rev: u16,
    pub face_w: u16,
    pub face_h: u16,
    /// HOME BLOCK or IDLE VIEW on.
    pub wants_metadata: bool,
    pub paused_dim: bool,
    pub helper_present: bool,
    /// The panel shows 18-bit art, so RGB888 is worth sending.
    pub art666: bool,
}

/// Wire error codes (protocol sec 8); `code()` is the on-wire value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpError {
    BadProto,
    BadLen,
    UnknownMsg,
    TextTooLong,
    NotCurrentTrack,
    ArtNotWanted,
    ArtSizeMismatch,
    XferUnknown,
    Incomplete,
    Aborted,
}

impl NpError {
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::BadProto => 1,
            Self::BadLen => 2,
            Self::UnknownMsg => 3,
            Self::TextTooLong => 4,
            Self::NotCurrentTrack => 5,
            Self::ArtNotWanted => 6,
            Self::ArtSizeMismatch => 7,
            Self::XferUnknown => 8,
            Self::Incomplete => 9,
            Self::Aborted => 10,
        }
    }
}

/// Fixed-capacity sanitised text (always valid UTF-8, Latin-1 repertoire).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NpText<const N: usize> {
    buf: [u8; N],
    len: u8,
}

impl<const N: usize> core::fmt::Debug for NpText<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl<const N: usize> NpText<N> {
    #[must_use]
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..usize::from(self.len)]).unwrap_or("")
    }
}

pub type Title = NpText<MAX_TEXT_BYTES>;
pub type HostName = NpText<MAX_HOST_NAME_BYTES>;

/// Is `c` a glyph the Latin-1 fonts draw as ink (not blank)?
fn is_visible_latin1(c: char) -> bool {
    matches!(u32::from(c), 0x21..=0x7E | 0xA1..=0xFF) && c != '\u{AD}'
}

/// Sanitise wire text per the module rule. `Ok(None)` = zero visible glyphs.
/// Output never exceeds the input length (a 2-byte Latin-1 char maps to 2
/// bytes; anything longer maps to one `?`), so `N >= max input` always fits.
fn sanitize<const N: usize>(raw: &[u8]) -> Option<NpText<N>> {
    let mut out = NpText::<N> { buf: [0; N], len: 0 };
    let mut visible = false;
    let mut push = |c: char, vis: bool, out: &mut NpText<N>| {
        let mut tmp = [0u8; 4];
        let s = c.encode_utf8(&mut tmp).as_bytes();
        let at = usize::from(out.len);
        if at + s.len() <= N {
            out.buf[at..at + s.len()].copy_from_slice(s);
            out.len += u8::try_from(s.len()).unwrap_or(0);
            visible |= vis;
        }
    };
    let mut rest = raw;
    while !rest.is_empty() {
        let (valid, bad) = match core::str::from_utf8(rest) {
            Ok(s) => (s, 0),
            Err(e) => {
                let n = e.valid_up_to();
                (core::str::from_utf8(&rest[..n]).unwrap_or(""), e.error_len().unwrap_or(rest.len() - n))
            }
        };
        for c in valid.chars() {
            let cp = u32::from(c);
            if cp < 0x20 || (0x7F..=0x9F).contains(&cp) {
                push(' ', false, &mut out);
            } else if cp <= 0xFF {
                push(c, is_visible_latin1(c), &mut out);
            } else {
                push('?', false, &mut out);
            }
        }
        if bad > 0 {
            push('?', false, &mut out);
        }
        rest = &rest[valid.len() + bad..];
    }
    // Trim ASCII spaces at both ends.
    let b = &out.buf[..usize::from(out.len)];
    let start = b.iter().position(|&x| x != b' ').unwrap_or(b.len());
    let end = b.iter().rposition(|&x| x != b' ').map_or(start, |p| p + 1);
    if !visible || start >= end {
        return None;
    }
    let mut t = NpText::<N> { buf: [0; N], len: 0 };
    t.buf[..end - start].copy_from_slice(&b[start..end]);
    t.len = u8::try_from(end - start).unwrap_or(0);
    Some(t)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    NoSession,
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearReason {
    NothingPlaying,
    HelperExiting,
    Privacy,
}

/// One decoded `NP_PUT` message (text already sanitised).
#[allow(clippy::large_enum_variant)] // transient, stack-only, never stored
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpMessage {
    Hello { nonce: u32, host: Option<HostName> },
    Track { track_id: u32, art_will_follow: bool, title: Option<Title>, artist: Option<Title> },
    State { track_id: u32, play: PlayState, rate_permille: u16, position_ms: Option<u32>, duration_ms: Option<u32> },
    ArtBegin { track_id: u32, xfer_id: u16, w: u16, h: u16, format: u8 },
    ArtEnd { xfer_id: u16 },
    ArtNone { track_id: u32 },
    Clear(ClearReason),
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], NpError> {
        if self.0.len() < n {
            return Err(NpError::BadLen);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, NpError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, NpError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, NpError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// `u8 len` + bytes, `len <= cap` else `TextTooLong` (reject, never clamp).
    fn text<const N: usize>(&mut self, cap: usize) -> Result<Option<NpText<N>>, NpError> {
        let len = usize::from(self.u8()?);
        if len > cap {
            return Err(NpError::TextTooLong);
        }
        Ok(sanitize::<N>(self.take(len)?))
    }
}

/// Strictly decode one `NP_PUT` payload (4..=512 bytes, exact length).
///
/// # Errors
/// A typed [`NpError`]; never panics, never allocates.
pub fn decode_put(buf: &[u8]) -> Result<NpMessage, NpError> {
    if buf.len() < HEADER_LEN || buf.len() > MAX_PUT_LEN {
        return Err(NpError::BadLen);
    }
    if buf[0] != NP_PROTO {
        return Err(NpError::BadProto);
    }
    let body_len = usize::from(u16::from_le_bytes([buf[2], buf[3]]));
    if buf.len() != HEADER_LEN + body_len {
        return Err(NpError::BadLen);
    }
    let mut r = Reader(&buf[HEADER_LEN..]);
    let msg = match buf[1] {
        MSG_HELLO => {
            let nonce = r.u32()?;
            let host = r.text::<MAX_HOST_NAME_BYTES>(MAX_HOST_NAME_BYTES)?;
            NpMessage::Hello { nonce, host }
        }
        MSG_TRACK => {
            let track_id = r.u32()?;
            if track_id == 0 {
                return Err(NpError::BadLen);
            }
            let flags = r.u8()?;
            let title = r.text::<MAX_TEXT_BYTES>(MAX_TEXT_BYTES)?;
            let artist = r.text::<MAX_TEXT_BYTES>(MAX_TEXT_BYTES)?;
            // Any bytes left are a future tail (album): body_len lets us skip.
            return Ok(NpMessage::Track { track_id, art_will_follow: flags & 1 != 0, title, artist });
        }
        MSG_STATE => {
            let track_id = r.u32()?;
            let play = match r.u8()? {
                0 => PlayState::NoSession,
                1 => PlayState::Stopped,
                2 => PlayState::Playing,
                3 => PlayState::Paused,
                _ => return Err(NpError::BadLen),
            };
            let rate_permille = r.u16()?;
            let pos = r.u32()?;
            let dur = r.u32()?;
            NpMessage::State {
                track_id,
                play,
                rate_permille,
                position_ms: (pos != POSITION_UNKNOWN).then_some(pos),
                duration_ms: (dur != 0 && dur != POSITION_UNKNOWN).then_some(dur),
            }
        }
        MSG_ART_BEGIN => {
            let track_id = r.u32()?;
            let xfer_id = r.u16()?;
            let w = r.u16()?;
            let h = r.u16()?;
            let format = r.u8()?;
            NpMessage::ArtBegin { track_id, xfer_id, w, h, format }
        }
        MSG_ART_END => NpMessage::ArtEnd { xfer_id: r.u16()? },
        MSG_ART_NONE => NpMessage::ArtNone { track_id: r.u32()? },
        MSG_CLEAR => NpMessage::Clear(match r.u8()? {
            0 => ClearReason::NothingPlaying,
            1 => ClearReason::HelperExiting,
            2 => ClearReason::Privacy,
            _ => return Err(NpError::BadLen),
        }),
        _ => return Err(NpError::UnknownMsg),
    };
    if !r.0.is_empty() {
        return Err(NpError::BadLen);
    }
    Ok(msg)
}

/// What the C side must do after a successful [`NowPlaying::put`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpAction {
    None,
    OpenRx { xfer_id: u16, total_len: u32 },
    AbortRx,
    ArtCommitted { xfer_id: u16, w: u16, h: u16, format: ArtFormat, len: u32, hash: u32 },
    /// ART_END carried exactly the pixels already shown for this track: the
    /// receive buffer is NOT swapped in and nothing repaints (bead ytto).
    ArtUnchanged { xfer_id: u16, hash: u32 },
}

/// The one art size the active style wants (protocol sec 4, `art_w`/`art_h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtWanted {
    pub w: u16,
    pub h: u16,
}

impl ArtWanted {
    /// Total bytes in `format`, or `None` if zero-sized or over
    /// [`MAX_ART_BYTES`].
    #[must_use]
    pub fn total_len(self, format: ArtFormat) -> Option<u32> {
        let n = u64::from(self.w) * u64::from(self.h) * format.bytes_per_pixel() as u64;
        u32::try_from(n).ok().filter(|&n| n != 0 && n as usize <= MAX_ART_BYTES)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtState {
    None,
    Receiving,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rx {
    xfer_id: u16,
    w: u16,
    h: u16,
    format: ArtFormat,
    total_len: u32,
    chunks_total: u16,
    bitmap: [u32; ART_BITMAP_WORDS],
    /// FNV-1a of each accepted chunk's bytes, by index (a re-sent chunk
    /// overwrites), folded by [`fold_chunk_hashes`] at ART_END.
    chunk_hash: [u32; MAX_ART_CHUNKS],
}

const FNV_OFFSET: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

fn fnv1a(mut h: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        h = (h ^ u32::from(b)).wrapping_mul(FNV_PRIME);
    }
    h
}

/// Content hash of a whole image from its per-chunk hashes, independent of
/// the order the chunks arrived in, and of the total length.
fn fold_chunk_hashes(hashes: &[u32], total_len: u32) -> u32 {
    let mut h = fnv1a(FNV_OFFSET, &total_len.to_le_bytes());
    for c in hashes {
        h = fnv1a(h, &c.to_le_bytes());
    }
    h
}

impl Rx {
    fn done(&self) -> u16 {
        self.bitmap.iter().map(|w| u16::try_from(w.count_ones()).unwrap_or(0)).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadyArt {
    pub xfer_id: u16,
    pub w: u16,
    pub h: u16,
    pub format: ArtFormat,
    pub len: u32,
    /// Content hash of the committed pixels (see [`fold_chunk_hashes`]).
    pub hash: u32,
    /// The track these pixels belong to (bead `pico-link-cd5x`).
    pub track_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Track {
    id: u32,
    title: Option<Title>,
    artist: Option<Title>,
    art_will_follow: bool,
    art_declined: bool,
}

/// A track change being held back until its art is ready (bead
/// `pico-link-cd5x`, `.planning/design/2026-12-10-staged-track-change.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Staged {
    /// The track still on screen (title, artist, declined flag).
    shown: Track,
    /// First TRACK of the window: the hard cap counts from here.
    first_at: Instant,
    /// Newest TRACK: the soft timeout counts from here.
    track_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Anchor {
    position_ms: u32,
    rate_permille: u16,
    at: Instant,
}

/// The now-playing model. Drive it with [`Self::put`] / [`Self::art_chunk`]
/// / [`Self::tick`]; read it with [`Self::lines`] / [`Self::position_ms`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowPlaying {
    helper_nonce: Option<u32>,
    host: Option<HostName>,
    last_seen: Option<Instant>,
    /// `last_seen` of the last helper that left (RAM only).
    departed_seen: Option<Instant>,
    /// The incoming (newest) track: wire validation and status follow it.
    track: Option<Track>,
    staged: Option<Staged>,
    play: PlayState,
    play_since: Option<Instant>,
    anchor: Option<Anchor>,
    duration_ms: Option<u32>,
    wanted: Option<ArtWanted>,
    rx: Option<Rx>,
    ready: Option<ReadyArt>,
    last_rx_error: u8,
    put_rejects: u16,
    last_put_error: u8,
    track_id_seen: u32,
    art_req_seq: u16,
    last_xfer_id: u16,
    rx_state: u8,
    last_chunks: (u16, u16),
}

impl Default for NowPlaying {
    fn default() -> Self {
        Self::new()
    }
}

impl NowPlaying {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            helper_nonce: None,
            host: None,
            last_seen: None,
            departed_seen: None,
            track: None,
            staged: None,
            play: PlayState::NoSession,
            play_since: None,
            anchor: None,
            duration_ms: None,
            wanted: None,
            rx: None,
            ready: None,
            last_rx_error: 0,
            put_rejects: 0,
            last_put_error: 0,
            track_id_seen: 0,
            art_req_seq: 0,
            last_xfer_id: 0,
            rx_state: RX_IDLE,
            last_chunks: (0, 0),
        }
    }

    /// Sets the art size the UI wants (`None` = art off). An open receive
    /// that no longer matches is dropped; a displayed image of another size
    /// is dropped too. Returns `Err` if the size is zero or over the cap.
    ///
    /// # Errors
    /// [`NpError::ArtSizeMismatch`] for a zero/oversized request.
    pub fn set_art_wanted(&mut self, wanted: Option<ArtWanted>) -> Result<NpAction, NpError> {
        if let Some(w) = wanted {
            // Every accepted format must fit; RGB888 is the largest.
            w.total_len(ArtFormat::Rgb888).ok_or(NpError::ArtSizeMismatch)?;
        }
        if self.wanted != wanted {
            self.art_req_seq = self.art_req_seq.wrapping_add(1);
            self.settle();
        }
        self.wanted = wanted;
        let mut action = NpAction::None;
        if self.rx.is_some_and(|rx| wanted != Some(ArtWanted { w: rx.w, h: rx.h })) {
            self.abort_rx();
            action = NpAction::AbortRx;
        }
        if self.ready.is_some_and(|a| wanted != Some(ArtWanted { w: a.w, h: a.h })) {
            self.ready = None;
        }
        Ok(action)
    }

    /// Encodes the `NP_GET_STATUS` snapshot (protocol sec 4, np_proto 1) into
    /// `out`; allocation-free, little-endian, `len` = [`STATUS_LEN`].
    #[allow(clippy::cast_possible_truncation)]
    pub fn encode_status(&self, inp: &StatusInputs, out: &mut [u8; STATUS_LEN]) {
        fn u16le(o: &mut [u8], at: usize, v: u16) {
            o[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        fn u32le(o: &mut [u8], at: usize, v: u32) {
            o[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        *out = [0; STATUS_LEN];
        out[0] = NP_PROTO;
        u16le(out, 2, STATUS_LEN as u16);
        u32le(out, 4, inp.boot_id);
        u16le(out, 8, inp.status_rev);
        u32le(out, 10, MSG_MASK);
        u16le(out, 14, inp.face_w);
        u16le(out, 16, inp.face_h);
        out[18] = 1; // ISO-8859-1
        out[19] = u8::from(inp.wants_metadata) | (u8::from(self.wanted.is_some()) << 1) | (u8::from(inp.helper_present) << 2) | (u8::from(inp.paused_dim) << 3);
        let (aw, ah) = self.wanted.map_or((0, 0), |w| (w.w, w.h));
        u16le(out, 20, aw);
        u16le(out, 22, ah);
        out[24] = if self.wanted.is_some() { ART_FORMAT_RGB565 } else { 0 };
        out[25] = MAX_TEXT_BYTES as u8;
        u16le(out, 26, ART_CHUNK_LEN as u16);
        let cap = (u32::from(inp.face_w) * u32::from(inp.face_h) * 3).min(MAX_ART_BYTES as u32);
        u32le(out, 28, cap);
        u16le(out, 32, self.art_req_seq);
        // Nonzero only for art that belongs to the INCOMING track: while a
        // change is staged the shown art is the old track's (I4).
        u32le(out, 34, match (self.ready, self.track) {
            (Some(r), Some(t)) if r.track_id == t.id => t.id,
            _ => 0,
        });
        u16le(out, 38, self.last_xfer_id);
        out[40] = self.rx_state;
        out[41] = self.last_rx_error;
        u16le(out, 42, self.last_chunks.0);
        u16le(out, 44, self.last_chunks.1);
        u32le(out, 46, self.track_id_seen);
        u16le(out, 50, self.put_rejects);
        out[52] = self.last_put_error;
        u16le(out, 54, HELPER_LEASE.as_millis() as u16);
        u16le(out, 56, 1000);
        // Offset 24 stays RGB565 for helpers that know nothing past byte 57.
        out[58] = match (self.wanted, inp.art666) {
            (None, _) => 0,
            (Some(_), true) => ART_FORMAT_RGB888,
            (Some(_), false) => ART_FORMAT_RGB565,
        };
        out[59] = ART_FORMATS_MASK;
    }

    /// Stamps the helper lease for any iface-7 SETUP (including status reads).
    pub fn touch(&mut self, now: Instant) {
        self.last_seen = Some(now);
    }

    /// `true` if `other` differs from `self` in anything drawn. The lease
    /// timestamp is compared only as seen/never-seen: a poll that just
    /// refreshes it changes no pixel.
    #[must_use]
    pub fn drawn_eq(&self, other: &Self) -> bool {
        self.drawn() == other.drawn()
    }

    /// Projection of everything the views read. Receive progress, the
    /// incoming (undisplayed) track and lease timestamps are not in it: a
    /// chunk or a poll changes no pixel.
    #[allow(clippy::type_complexity)]
    fn drawn(
        &self,
    ) -> (Option<Track>, Option<ReadyArt>, PlayState, Option<Instant>, Option<Anchor>, Option<u32>, Option<ArtWanted>, Option<HostName>, bool, bool, Option<Instant>) {
        (
            self.shown().copied(),
            self.ready_art(),
            self.play,
            self.play_since,
            self.anchor,
            self.duration_ms,
            self.wanted,
            self.host,
            self.helper_nonce.is_some(),
            self.last_seen.is_some(),
            self.departed_seen,
        )
    }

    /// The track on screen: the held old one while staged, else the newest.
    fn shown(&self) -> Option<&Track> {
        self.staged.as_ref().map(|s| &s.shown).or(self.track.as_ref())
    }

    /// Ends a staged window: the incoming track becomes the shown one. Art
    /// that belongs to another track is dropped in the same call (I2).
    fn settle(&mut self) {
        self.staged = None;
        if self.ready.is_some_and(|r| self.track.map_or(true, |t| t.id != r.track_id)) {
            self.ready = None;
        }
    }

    /// True while the displayed title/art lag the incoming track.
    #[must_use]
    pub fn is_staged(&self) -> bool {
        self.staged.is_some()
    }

    #[must_use]
    pub fn helper_present(&self, now: Instant) -> bool {
        self.helper_nonce.is_some() && self.lease_alive(now)
    }

    fn lease_alive(&self, now: Instant) -> bool {
        self.last_seen.is_some_and(|t| now.saturating_duration_since(t) <= HELPER_LEASE)
    }

    /// The latest SETUP from a helper (one that said HELLO), present or gone;
    /// `None` if there has been none since boot.
    #[must_use]
    pub fn helper_last_seen(&self) -> Option<Instant> {
        if self.helper_nonce.is_some() {
            self.last_seen
        } else {
            self.departed_seen
        }
    }

    #[must_use]
    pub fn host_name(&self) -> Option<&str> {
        self.host.as_ref().map(HostName::as_str)
    }

    #[must_use]
    pub fn put_rejects(&self) -> u16 {
        self.put_rejects
    }

    #[must_use]
    pub fn last_rx_error(&self) -> u8 {
        self.last_rx_error
    }

    #[must_use]
    pub fn track_id(&self) -> Option<u32> {
        self.shown().map(|t| t.id)
    }

    /// The newest TRACK's id (protocol/status view; differs from
    /// [`Self::track_id`] only while a change is staged).
    #[must_use]
    pub fn incoming_track_id(&self) -> Option<u32> {
        self.track.map(|t| t.id)
    }

    #[must_use]
    pub fn play_state(&self) -> PlayState {
        self.play
    }

    #[must_use]
    pub fn duration_ms(&self) -> Option<u32> {
        self.duration_ms
    }

    /// The art size currently requested (`None` = art off).
    #[must_use]
    pub fn art_wanted(&self) -> Option<ArtWanted> {
        self.wanted
    }

    #[must_use]
    pub fn ready_art(&self) -> Option<ReadyArt> {
        // I1: art is only ever offered beside the track it belongs to.
        self.ready.filter(|r| Some(r.track_id) == self.track_id())
    }

    /// `(received chunks, total chunks)` of the open receive, for status.
    #[must_use]
    pub fn rx_progress(&self) -> Option<(u16, u16)> {
        self.rx.map(|r| (r.done(), r.chunks_total))
    }

    /// True when the track declared `ART_NONE` (show the placeholder).
    #[must_use]
    pub fn art_declined(&self) -> bool {
        self.shown().is_some_and(|t| t.art_declined)
    }

    #[must_use]
    pub fn art_state(&self) -> ArtState {
        if self.ready_art().is_some() {
            ArtState::Ready
        } else if self.rx.is_some() {
            ArtState::Receiving
        } else {
            ArtState::None
        }
    }

    /// `(title line, artist line)` after the absent-title rule: a title with
    /// zero visible glyphs is absent and the artist moves up.
    #[must_use]
    pub fn lines(&self) -> (Option<&str>, Option<&str>) {
        let Some(t) = self.shown() else { return (None, None) };
        match (&t.title, &t.artist) {
            (Some(ti), a) => (Some(ti.as_str()), a.as_ref().map(NpText::as_str)),
            (None, a) => (a.as_ref().map(NpText::as_str), None),
        }
    }

    /// Should the Home track block / idle view be drawn at `now`?
    /// Needs a live lease, a track with text, and not Stopped/NoSession for
    /// longer than [`STOPPED_GRACE`].
    #[must_use]
    pub fn block_visible(&self, now: Instant) -> bool {
        if !self.helper_present(now) || self.lines().0.is_none() {
            return false;
        }
        match self.play {
            PlayState::Playing | PlayState::Paused => true,
            PlayState::Stopped | PlayState::NoSession => {
                self.play_since.map_or(true, |t| now.saturating_duration_since(t) <= STOPPED_GRACE)
            }
        }
    }

    /// Expire the lease: call every superloop pass. Clears track + art
    /// immediately on expiry and returns `AbortRx` if a receive was open.
    pub fn tick(&mut self, now: Instant) -> NpAction {
        if self.helper_nonce.is_some() && !self.lease_alive(now) {
            return self.drop_helper();
        }
        if let Some(s) = self.staged {
            let hard = now.saturating_duration_since(s.first_at) >= STAGE_HARD;
            let soft = self.rx.is_none() && now.saturating_duration_since(s.track_at) >= STAGE_SOFT;
            // An open receive is NOT aborted on the hard cap: a late commit
            // still shows its art, as it did before staging.
            if hard || soft {
                self.settle();
            }
        }
        NpAction::None
    }

    /// Bus reset / suspend / unmount: same effect as lease expiry, now.
    pub fn link_lost(&mut self) -> NpAction {
        self.drop_helper()
    }

    /// Drops an open receive, recording `aborted`; true if one was open.
    fn abort_rx(&mut self) -> bool {
        let was = self.rx.take().is_some();
        if was {
            self.rx_state = RX_ABORTED;
        }
        was
    }

    fn drop_helper(&mut self) -> NpAction {
        let a = self.clear_track();
        if self.helper_nonce.is_some() {
            self.departed_seen = self.last_seen;
        }
        self.helper_nonce = None;
        self.host = None;
        self.last_seen = None;
        a
    }

    fn clear_track(&mut self) -> NpAction {
        let aborted = self.abort_rx();
        self.track = None;
        self.staged = None;
        self.play = PlayState::NoSession;
        self.play_since = None;
        self.anchor = None;
        self.duration_ms = None;
        self.ready = None;
        if aborted {
            NpAction::AbortRx
        } else {
            NpAction::None
        }
    }

    /// Extrapolated position at `now`: anchor + elapsed * rate, clamped to
    /// `[0, duration]`. `None` when unknown.
    #[must_use]
    pub fn position_ms(&self, now: Instant) -> Option<u32> {
        let a = self.anchor?;
        let mut pos = u64::from(a.position_ms);
        if self.play == PlayState::Playing {
            let el = now.saturating_duration_since(a.at).as_millis();
            pos = pos.saturating_add(u64::try_from(el).unwrap_or(u64::MAX).saturating_mul(u64::from(a.rate_permille)) / 1000);
        }
        if let Some(d) = self.duration_ms {
            pos = pos.min(u64::from(d));
        }
        Some(u32::try_from(pos).unwrap_or(u32::MAX))
    }

    /// Decode and apply one `NP_PUT`. Stamps the lease first (any SETUP
    /// counts, even a rejected one); rejects bump `put_rejects`.
    ///
    /// # Errors
    /// The [`NpError`] to publish as `last_put_error` / `rx_error`.
    pub fn put(&mut self, buf: &[u8], now: Instant) -> Result<NpAction, NpError> {
        self.touch(now);
        let r = decode_put(buf).and_then(|m| self.apply(m, now));
        if let Err(e) = r {
            self.put_rejects = self.put_rejects.saturating_add(1);
            self.last_put_error = e.code();
        }
        r
    }

    fn on_track(&mut self, track_id: u32, art_will_follow: bool, title: Option<Title>, artist: Option<Title>, now: Instant) -> NpAction {
        if self.track.is_some_and(|t| t.id == track_id) {
            if let Some(t) = &mut self.track {
                t.title = title;
                t.artist = artist;
                t.art_will_follow = art_will_follow;
            }
            if !art_will_follow {
                self.settle();
            }
            return NpAction::None;
        }
        // Stage only when a block is on screen to hold and art is coming.
        let stage = art_will_follow && self.wanted.is_some() && (self.staged.is_some() || self.block_visible(now));
        let shown = self.shown().copied();
        let first_at = self.staged.map_or(now, |s| s.first_at);
        let aborted = self.abort_rx();
        self.anchor = None;
        self.duration_ms = None;
        self.track_id_seen = track_id;
        self.track = Some(Track { id: track_id, title, artist, art_will_follow, art_declined: false });
        match (stage, shown) {
            (true, Some(shown)) if shown.id != track_id => self.staged = Some(Staged { shown, first_at, track_at: now }),
            // Includes a return to the still-shown track: keep its art.
            _ => self.settle(),
        }
        if aborted {
            NpAction::AbortRx
        } else {
            NpAction::None
        }
    }

    #[allow(clippy::too_many_lines)]
    fn apply(&mut self, msg: NpMessage, now: Instant) -> Result<NpAction, NpError> {
        match msg {
            NpMessage::Hello { nonce, host } => {
                let mut a = NpAction::None;
                if self.helper_nonce != Some(nonce) {
                    a = self.clear_track();
                }
                self.helper_nonce = Some(nonce);
                self.host = host;
                Ok(a)
            }
            NpMessage::Track { track_id, art_will_follow, title, artist } => Ok(self.on_track(track_id, art_will_follow, title, artist, now)),
            NpMessage::State { track_id, play, rate_permille, position_ms, duration_ms } => {
                let current = self.track.is_some_and(|t| t.id == track_id);
                if !current && play != PlayState::NoSession {
                    return Err(NpError::NotCurrentTrack);
                }
                if play != self.play || self.play_since.is_none() {
                    self.play_since = Some(now);
                }
                let predicted = self.position_ms(now);
                let changed = play != self.play || self.anchor.is_some_and(|a| a.rate_permille != rate_permille);
                self.play = play;
                self.duration_ms = duration_ms;
                match position_ms {
                    None => self.anchor = None,
                    Some(p) => {
                        let snap = changed || predicted.map_or(true, |q| q.abs_diff(p) > POSITION_SNAP_MS);
                        if snap {
                            self.anchor = Some(Anchor { position_ms: p, rate_permille, at: now });
                        }
                    }
                }
                Ok(NpAction::None)
            }
            NpMessage::ArtBegin { track_id, xfer_id, w, h, format } => {
                let r = self.begin_art(track_id, xfer_id, w, h, format);
                if let Err(e) = r {
                    self.last_rx_error = e.code();
                }
                r
            }
            NpMessage::ArtEnd { xfer_id } => {
                let r = self.end_art(xfer_id);
                if let Err(e) = r {
                    self.last_rx_error = e.code();
                }
                r
            }
            NpMessage::ArtNone { track_id } => {
                match &mut self.track {
                    Some(t) if t.id == track_id => {
                        t.art_declined = true;
                        t.art_will_follow = false;
                    }
                    _ => return Err(NpError::NotCurrentTrack),
                }
                self.ready = None;
                self.staged = None;
                Ok(if self.abort_rx() { NpAction::AbortRx } else { NpAction::None })
            }
            NpMessage::Clear(reason) => {
                let a = self.clear_track();
                if reason == ClearReason::HelperExiting {
                    self.helper_nonce = None;
                    self.host = None;
                }
                Ok(a)
            }
        }
    }

    fn begin_art(&mut self, track_id: u32, xfer_id: u16, w: u16, h: u16, format: u8) -> Result<NpAction, NpError> {
        self.last_xfer_id = xfer_id;
        let r = self.begin_art_inner(track_id, xfer_id, w, h, format);
        if r.is_err() {
            self.rx_state = RX_REJECTED;
        }
        r
    }

    fn begin_art_inner(&mut self, track_id: u32, xfer_id: u16, w: u16, h: u16, format: u8) -> Result<NpAction, NpError> {
        if !self.track.is_some_and(|t| t.id == track_id) {
            return Err(NpError::NotCurrentTrack);
        }
        let wanted = self.wanted.ok_or(NpError::ArtNotWanted)?;
        let format = match format {
            ART_FORMAT_RGB565 => ArtFormat::Rgb565,
            ART_FORMAT_RGB888 => ArtFormat::Rgb888,
            _ => return Err(NpError::ArtSizeMismatch),
        };
        if (w, h) != (wanted.w, wanted.h) {
            return Err(NpError::ArtSizeMismatch);
        }
        let total_len = wanted.total_len(format).ok_or(NpError::ArtSizeMismatch)?;
        // A new BEGIN aborts any open receive; displayed art stays.
        let chunks_total = u16::try_from((total_len as usize).div_ceil(ART_CHUNK_LEN)).unwrap_or(u16::MAX);
        if usize::from(chunks_total) > MAX_ART_CHUNKS {
            return Err(NpError::ArtSizeMismatch);
        }
        self.rx = Some(Rx { xfer_id, w, h, format, total_len, chunks_total, bitmap: [0; ART_BITMAP_WORDS], chunk_hash: [0; MAX_ART_CHUNKS] });
        self.rx_state = RX_RECEIVING;
        self.last_chunks = (0, chunks_total);
        if let Some(t) = &mut self.track {
            t.art_declined = false;
        }
        Ok(NpAction::OpenRx { xfer_id, total_len })
    }

    fn end_art(&mut self, xfer_id: u16) -> Result<NpAction, NpError> {
        let rx = match self.rx {
            Some(rx) if rx.xfer_id == xfer_id => rx,
            _ => return Err(NpError::XferUnknown),
        };
        if rx.done() != rx.chunks_total {
            self.rx = None;
            self.rx_state = RX_REJECTED;
            return Err(NpError::Incomplete);
        }
        self.rx = None;
        self.rx_state = RX_COMMITTED;
        let hash = fold_chunk_hashes(&rx.chunk_hash[..usize::from(rx.chunks_total)], rx.total_len);
        // While a change is staged `ready` is the PREVIOUS track's art, so
        // the dedupe also requires it to belong to the incoming track.
        let incoming = self.track.map_or(0, |t| t.id);
        self.staged = None;
        if self.ready.is_some_and(|r| r.track_id == incoming && r.hash == hash && (r.w, r.h, r.format, r.len) == (rx.w, rx.h, rx.format, rx.total_len)) {
            return Ok(NpAction::ArtUnchanged { xfer_id, hash });
        }
        self.ready = Some(ReadyArt { xfer_id, w: rx.w, h: rx.h, format: rx.format, len: rx.total_len, hash, track_id: incoming });
        Ok(NpAction::ArtCommitted { xfer_id, w: rx.w, h: rx.h, format: rx.format, len: rx.total_len, hash })
    }

    /// [`Self::art_chunk`] plus the streaming content hash of `data`: the
    /// pixels are hashed as they arrive, so no extra buffer is needed.
    ///
    /// # Errors
    /// As [`Self::art_chunk`].
    pub fn art_chunk_data(&mut self, index: u16, data: &[u8]) -> Result<(), NpError> {
        self.art_chunk(index, data.len())?;
        if let Some(rx) = self.rx.as_mut() {
            rx.chunk_hash[usize::from(index)] = fnv1a(FNV_OFFSET, data);
        }
        Ok(())
    }

    /// Account one `NP_ART_CHUNK` (the pixels live in C's buffer). Same
    /// integer rules as the SETUP stall checks (protocol sec 3), plus: the
    /// final chunk must be exactly the remainder (a short final chunk would
    /// leave bytes unwritten). Re-sending a chunk is harmless.
    ///
    /// # Errors
    /// [`NpError::XferUnknown`] with no receive open, [`NpError::BadLen`]
    /// for an index/length that breaks the rules.
    pub fn art_chunk(&mut self, index: u16, len: usize) -> Result<(), NpError> {
        let rx = self.rx.as_mut().ok_or(NpError::XferUnknown)?;
        if index >= rx.chunks_total || len == 0 || len > ART_CHUNK_LEN {
            return Err(NpError::BadLen);
        }
        let start = usize::from(index) * ART_CHUNK_LEN;
        let remaining = rx.total_len as usize - start;
        let expect = remaining.min(ART_CHUNK_LEN);
        if len != expect {
            return Err(NpError::BadLen);
        }
        rx.bitmap[usize::from(index) / 32] |= 1 << (index % 32);
        self.last_chunks = (rx.done(), rx.chunks_total);
        Ok(())
    }
}
