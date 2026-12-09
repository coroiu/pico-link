//! The sync engine: heartbeat, track changes, art reconciliation (protocol doc
//! secs 5-7). Single-threaded and clock-injected: the caller passes a monotonic
//! `now` (time since helper start) to [`Engine::step`], so tests are exact.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::imaging;
use crate::proto::{self, ArtFormat, ClearReason, PlayState, Status};
use crate::source::{Playback, Snapshot, Source, TrackInfo};
use crate::text::prepare_title;
use crate::transport::{Transport, TransportError};

pub const HEARTBEAT: Duration = Duration::from_millis(1000);
/// How often to re-read status while art is outstanding.
const ART_POLL: Duration = Duration::from_millis(250);
/// At most this many transfers per (track_id, art_req_seq).
pub const MAX_ART_ATTEMPTS: u8 = 2;
const STATUS_POLLS_BEGIN: u32 = 40;
/// Realistic wait for the device's `committed` after ART_END: the device
/// may be starved by the LDAC encoder (~7 ms per poll, so ~3.5 s).
const STATUS_POLLS_END: u32 = 500;
const POLL_PAUSE: Duration = Duration::from_millis(5);
/// After an END whose commit was not seen, do not start another transfer for
/// this long unless the device says REJECTED (the first may still commit).
const UNACKED_HOLD: Duration = Duration::from_secs(6);
/// The source must be absent this long, continuously, before CLEAR is sent;
/// a transient nil (player switching tracks, OS hiccup) is ridden out while
/// the heartbeat continues from the last snapshot.
pub const CLEAR_GRACE: Duration = Duration::from_secs(5);

struct Current {
    key: String,
    title: String,
    artist: String,
    /// An ART_END went out and its commit was not seen: (xfer, time of END).
    unacked: Option<(u16, Duration)>,
    id: u32,
    art: Option<Vec<u8>>,
    /// The source is still looking for the artwork.
    art_pending: bool,
    /// The artwork would not render; do not take it from the source again.
    art_bad: bool,
    art_none_sent: bool,
    last_sent_seq: Option<u16>,
    rendered: HashMap<(u16, u16, ArtFormat), Vec<u8>>,
    last_art_poll: Option<Duration>,
}

pub struct Engine<T: Transport> {
    pub transport: T,
    host_name: String,
    nonce: u32,
    pub sleep: Box<dyn FnMut(Duration)>,
    boot_id: Option<u32>,
    announced: bool,
    cur: Option<Current>,
    next_id: u32,
    next_xfer: u16,
    last_hb: Option<Duration>,
    last_play: Option<PlayState>,
    attempts: HashMap<(u32, u16), u8>,
    /// Since when the source has been reporting nothing (debounce for CLEAR).
    absent_since: Option<Duration>,
    /// The last real snapshot and when it was taken (heartbeat during a nil).
    last_snap: Option<(Snapshot, Duration)>,
    /// Diagnostics: one line per notable decision (duplicates made visible).
    pub log: Box<dyn FnMut(&str)>,
    /// Last status read, for tests and diagnostics.
    pub last_status: Option<Status>,
}

fn same_track(c: &Current, t: &TrackInfo) -> bool {
    c.key == t.key || (c.title == t.title && c.artist == t.artist)
}

/// 32-bit FNV-1a of the pixel bytes, for log lines only (the device computes
/// its own, order independent, identity hash).
fn content_hash(b: &[u8]) -> u32 {
    b.iter().fold(0x811c_9dc5u32, |h, &x| (h ^ u32::from(x)).wrapping_mul(0x0100_0193))
}

fn play_state(p: Playback) -> PlayState {
    match p {
        Playback::Playing => PlayState::Playing,
        Playback::Paused => PlayState::Paused,
        Playback::Stopped => PlayState::Stopped,
    }
}

impl<T: Transport> Engine<T> {
    pub fn new(transport: T, host_name: &str, nonce: u32) -> Self {
        Self {
            transport,
            host_name: prepare_title(host_name).chars().take(proto::MAX_HOST_NAME_BYTES).collect(),
            nonce,
            sleep: Box::new(std::thread::sleep),
            boot_id: None,
            announced: false,
            cur: None,
            next_id: 1,
            next_xfer: 1,
            last_hb: None,
            last_play: None,
            attempts: HashMap::new(),
            absent_since: None,
            last_snap: None,
            log: Box::new(|m| eprintln!("{m}")),
            last_status: None,
        }
    }

    /// Forget everything the device knows (call after reconnecting).
    pub fn reset(&mut self) {
        self.boot_id = None;
        self.announced = false;
        self.cur = None;
        self.last_hb = None;
        self.last_play = None;
        self.attempts.clear();
        self.absent_since = None;
        self.last_snap = None;
        self.last_status = None;
    }

    /// Ride out a transient nil: for `CLEAR_GRACE` after the source goes
    /// absent, keep reporting the last snapshot (position extrapolated).
    fn debounce(&mut self, polled: Option<Snapshot>, now: Duration) -> Option<Snapshot> {
        if let Some(s) = polled {
            self.absent_since = None;
            self.last_snap = Some((s.clone(), now));
            return Some(s);
        }
        if self.cur.is_none() {
            self.absent_since = None;
            self.last_snap = None;
            return None;
        }
        let since = *self.absent_since.get_or_insert(now);
        if now.saturating_sub(since) >= CLEAR_GRACE {
            return None;
        }
        let (mut s, at) = self.last_snap.clone()?;
        if s.playback == Playback::Playing {
            let dt = now.saturating_sub(at).as_millis() * u128::from(s.rate_permille) / 1000;
            if let Some(p) = s.position_ms {
                let mut pos = u128::from(p) + dt;
                if let Some(d) = s.track.duration_ms.filter(|&d| d > 0) {
                    pos = pos.min(u128::from(d));
                }
                s.position_ms = Some(u32::try_from(pos).unwrap_or(u32::MAX));
            }
        }
        Some(s)
    }

    fn put(&mut self, m: &[u8]) -> Result<(), TransportError> {
        self.transport.put(m)
    }

    fn status(&mut self) -> Result<Status, TransportError> {
        let raw = self.transport.get_status()?;
        let st = Status::decode(&raw).map_err(|e| match e {
            proto::StatusError::BadProto(device_proto) => TransportError::Incompatible { device_proto },
            e => TransportError::Io(format!("bad status: {e:?}")),
        })?;
        self.last_status = Some(st);
        Ok(st)
    }

    /// Run one pass. Call every ~100-250 ms. `Err` = transport trouble; the
    /// caller reconnects and calls [`Self::reset`].
    pub fn step(&mut self, src: &mut dyn Source, now: Duration) -> Result<(), TransportError> {
        let polled = src.poll();
        let snap = self.debounce(polled, now);
        let hb_due = self.last_hb.is_none_or(|t| now.saturating_sub(t) >= HEARTBEAT);
        let key_changed = match (&snap, &self.cur) {
            (Some(s), Some(c)) => !same_track(c, &s.track),
            (Some(_), None) | (None, Some(_)) => true,
            (None, None) => false,
        };
        let play_changed = snap.as_ref().is_some_and(|s| self.last_play != Some(play_state(s.playback)));
        let art_due = self.cur.as_ref().is_some_and(|c| {
            let polled = c.last_art_poll.is_some_and(|t| now.saturating_sub(t) < ART_POLL);
            !polled && (c.art.is_some() || (!c.art_none_sent && !c.art_pending))
        });
        // Late artwork, or the source giving up on it: act now, not at the next heartbeat.
        let art_news = matches!((&snap, &self.cur), (Some(s), Some(c))
            if same_track(c, &s.track) && !c.art_bad
                && ((c.art.is_none() && (s.track.art.is_some() || s.track.art_pending != c.art_pending))
                    || (c.art.is_some() && s.track.art.is_some() && c.art != s.track.art)));
        if !(hb_due || key_changed || play_changed || art_due || art_news || !self.announced) {
            return Ok(());
        }

        let st = self.status()?;
        // Device rebooted, or its lease lapsed and it cleared everything: resync.
        let rebooted = self.boot_id.is_some_and(|b| b != st.boot_id);
        let lapsed = self.announced && !st.helper_present;
        if !self.announced || rebooted || lapsed {
            self.cur = None;
            self.last_play = None;
            self.attempts.clear();
            let h = proto::hello(self.nonce, &self.host_name).map_err(|e| TransportError::Io(format!("{e:?}")))?;
            self.put(&h)?;
            self.announced = true;
        }
        self.boot_id = Some(st.boot_id);

        let Some(s) = snap else {
            if self.cur.take().is_some() {
                (self.log)(&format!("helper: source absent {} s, CLEAR", CLEAR_GRACE.as_secs()));
                self.put(&proto::clear(ClearReason::NothingPlaying))?;
                self.last_play = None;
            }
            self.absent_since = None;
            self.last_snap = None;
            self.last_hb = Some(now);
            return Ok(());
        };

        if self.cur.as_ref().is_none_or(|c| !same_track(c, &s.track)) {
            self.begin_track(&s.track, &st)?;
        } else if let Some(c) = self.cur.as_mut() {
            if c.key != s.track.key {
                // Same title and artist under a different key (duration or
                // bundle filled in late, a player quirk): not a new track.
                (self.log)(&format!("helper: key flip with same title/artist kept as track id={} ({:?} -> {:?})", c.id, c.key, s.track.key));
                c.key.clone_from(&s.track.key);
            }
            // Art may arrive after the track did.
            c.art_pending = s.track.art_pending;
            if !c.art_bad && s.track.art.is_some() {
                if c.art.is_none() {
                    c.art = s.track.art.clone();
                    c.art_none_sent = false;
                } else if c.art != s.track.art {
                    // The source really changed the picture for this track.
                    (self.log)(&format!("helper: art changed for track id={}, resending", c.id));
                    c.art = s.track.art.clone();
                    c.rendered.clear();
                    c.last_sent_seq = None;
                    c.unacked = None;
                    let id = c.id;
                    self.attempts.retain(|(i, _), _| *i != id);
                }
            }
        }

        let play = play_state(s.playback);
        if hb_due || key_changed || self.last_play != Some(play) {
            let id = self.cur.as_ref().map_or(0, |c| c.id);
            let rate = if s.playback == Playback::Playing { s.rate_permille } else { 0 };
            let m = proto::state(id, play, rate, s.position_ms.unwrap_or(proto::POSITION_UNKNOWN), s.track.duration_ms.unwrap_or(0));
            self.put(&m)?;
            self.last_play = Some(play);
            self.last_hb = Some(now);
        }

        self.reconcile_art(&st, now)
    }

    fn begin_track(&mut self, t: &TrackInfo, st: &Status) -> Result<(), TransportError> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let title = prepare_title(&t.title);
        let artist = prepare_title(&t.artist);
        let m = proto::track(id, st.wants_art && (t.art.is_some() || t.art_pending), &title, &artist).map_err(|e| TransportError::Io(format!("{e:?}")))?;
        self.put(&m)?;
        self.cur = Some(Current { key: t.key.clone(), title: t.title.clone(), artist: t.artist.clone(), unacked: None, id, art: t.art.clone(), art_pending: t.art_pending, art_bad: false, art_none_sent: false, last_sent_seq: None, rendered: HashMap::new(), last_art_poll: None });
        Ok(())
    }

    /// Runs in the same pass that sent TRACK: PUTs are processed in order by
    /// the device, and nothing in `st` used here is changed by a TRACK.
    fn reconcile_art(&mut self, st: &Status, now: Duration) -> Result<(), TransportError> {
        let Some(c) = self.cur.as_mut() else { return Ok(()) };
        c.last_art_poll = Some(now);
        let id = c.id;
        if c.art.is_none() {
            if !c.art_none_sent && !c.art_pending {
                c.art_none_sent = true;
                let m = proto::art_none(id);
                self.put(&m)?;
            }
            return Ok(());
        }
        if !st.wants_art || st.art_w == 0 || st.art_h == 0 {
            return Ok(());
        }
        let Some(format) = st.send_format() else { return Ok(()) };
        let seq = st.art_req_seq;
        if st.art_have_track_id == id && c.last_sent_seq == Some(seq) {
            c.unacked = None;
            return Ok(());
        }
        if let Some((xfer, at)) = c.unacked {
            let st_xfer = st.rx_xfer_id == xfer;
            if st_xfer && st.rx_state == proto::RX_REJECTED {
                c.unacked = None;
            } else if now.saturating_sub(at) < UNACKED_HOLD {
                // The previous END may still commit: a second transfer would be a duplicate.
                return Ok(());
            } else {
                (self.log)(&format!("helper: xfer={xfer} never acked in {} s, resending", UNACKED_HOLD.as_secs()));
                c.unacked = None;
            }
        }
        let n = self.attempts.entry((id, seq)).or_insert(0);
        if *n >= MAX_ART_ATTEMPTS {
            return Ok(());
        }
        *n += 1;
        c.last_sent_seq = Some(seq);

        let (w, h) = (st.art_w, st.art_h);
        if !c.rendered.contains_key(&(w, h, format)) {
            match imaging::render_art(c.art.as_deref().unwrap_or(&[]), w, h, format) {
                Ok(px) if px.len() <= st.art_max_bytes as usize => {
                    c.rendered.insert((w, h, format), px);
                }
                _ => {
                    // Undecodable or oversize: the placeholder, and stop expecting art.
                    c.art = None;
                    c.art_bad = true;
                    c.art_none_sent = true;
                    let m = proto::art_none(id);
                    return self.put(&m);
                }
            }
        }
        let px = c.rendered[&(w, h, format)].clone();
        let chunk_len = usize::from(st.chunk_len).clamp(1, proto::ART_CHUNK_LEN);
        self.transfer(id, w, h, format, &px, chunk_len, now)
    }

    /// One art transfer. Torn transfers (stall, rejection, timeout) just end;
    /// the next reconcile retries until `MAX_ART_ATTEMPTS`.
    #[allow(clippy::too_many_arguments)]
    fn transfer(&mut self, id: u32, w: u16, h: u16, format: ArtFormat, px: &[u8], chunk_len: usize, now: Duration) -> Result<(), TransportError> {
        let xfer = self.next_xfer;
        (self.log)(&format!("helper: art xfer={xfer} track id={id} {w}x{h} {} B hash={:08x}", px.len(), content_hash(px)));
        self.next_xfer = self.next_xfer.wrapping_add(1);
        self.put(&proto::art_begin(id, xfer, w, h, format as u8))?;
        // Time spent in this transfer, by the injectable sleep (the engine's
        // only clock), so the unacked hold runs from the END, not the start.
        let mut waited = Duration::ZERO;
        let began = Instant::now();
        // Flow control: BEGIN is validated in the device's superloop.
        let mut open = false;
        for _ in 0..STATUS_POLLS_BEGIN {
            let st = self.status()?;
            if st.rx_xfer_id == xfer && st.rx_state == proto::RX_RECEIVING {
                open = true;
                break;
            }
            if st.rx_xfer_id == xfer && st.rx_state == proto::RX_REJECTED {
                return Ok(());
            }
            (self.sleep)(POLL_PAUSE);
            waited += POLL_PAUSE;
        }
        if !open {
            return Ok(());
        }
        for (i, chunk) in px.chunks(chunk_len).enumerate() {
            let idx = u16::try_from(i).map_err(|_| TransportError::Io("too many chunks".into()))?;
            match self.transport.art_chunk(idx, chunk) {
                Ok(()) => {}
                Err(TransportError::Stall) => return Ok(()), // torn: do not ART_END
                Err(e) => return Err(e),
            }
        }
        self.put(&proto::art_end(xfer))?;
        for _ in 0..STATUS_POLLS_END {
            let st = self.status()?;
            if st.rx_xfer_id == xfer && matches!(st.rx_state, proto::RX_COMMITTED | proto::RX_REJECTED) {
                return Ok(());
            }
            (self.sleep)(POLL_PAUSE);
            waited += POLL_PAUSE;
        }
        // No ack in the realistic transfer time: remember, so the next pass
        // does not resend while this END may still be committing.
        if let Some(c) = self.cur.as_mut() {
            c.unacked = Some((xfer, now + waited.max(began.elapsed())));
        }
        Ok(())
    }

    /// Clean exit: tell the device the helper is going away.
    pub fn shutdown(&mut self) {
        let _ = self.transport.put(&proto::clear(ClearReason::HelperExiting));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{FakeSource, ScriptedTrack};
    use crate::transport::{Call, MockTransport};
    use image::{ImageFormat, Rgb, RgbImage};
    use std::cell::RefCell;
    use std::io::Cursor;
    use std::path::Path;
    use std::rc::Rc;

    fn status_fixture(name: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/nowplaying").join(name)).unwrap()
    }
    fn patch(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }
    fn secs(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }
    fn art_png() -> Vec<u8> {
        let mut v = Vec::new();
        RgbImage::from_pixel(32, 32, Rgb([200, 30, 30])).write_to(&mut Cursor::new(&mut v), ImageFormat::Png).unwrap();
        v
    }
    fn one_track(art: bool) -> FakeSource {
        FakeSource::new(vec![ScriptedTrack {
            info: TrackInfo { key: "a".into(), title: "T\u{65e5}".into(), artist: "A".into(), duration_ms: Some(100_000), art: art.then(art_png), art_pending: false },
            length: Duration::from_secs(1000),
        }])
    }

    /// A mock whose status reacts like the device: BEGIN opens a receive,
    /// END commits (sets art_have_track_id), helper_present after any put.
    fn device_mock(reject_begin: bool) -> MockTransport {
        mock_with("status-v1.bin", reject_begin)
    }
    fn mock_with(status: &str, reject_begin: bool) -> MockTransport {
        mock_hold(status, reject_begin, Rc::new(std::cell::Cell::new(false)))
    }
    /// `hold` set: ART_END does not commit (a device too busy to answer yet).
    fn mock_hold(status: &str, reject_begin: bool, hold: Rc<std::cell::Cell<bool>>) -> MockTransport {
        let mut m = MockTransport::default();
        let mut s = status_fixture(status);
        patch(&mut s, 19, &[0b0000_0011]); // wants_metadata + wants_art, helper absent
        m.last_status = s;
        let track_id = Rc::new(RefCell::new(0u32));
        m.on_put = Some(Box::new(move |msg, st| {
            st[19] |= 0b100;
            match msg[1] {
                proto::MSG_TRACK => *track_id.borrow_mut() = u32::from_le_bytes([msg[4], msg[5], msg[6], msg[7]]),
                proto::MSG_ART_BEGIN => {
                    patch(st, 38, &msg[8..10]);
                    st[40] = if reject_begin { proto::RX_REJECTED } else { proto::RX_RECEIVING };
                }
                proto::MSG_ART_END if !hold.get() => {
                    st[40] = proto::RX_COMMITTED;
                    patch(st, 34, &track_id.borrow().to_le_bytes());
                }
                _ => {}
            }
        }));
        m
    }
    fn engine(m: MockTransport) -> Engine<MockTransport> {
        let mut e = Engine::new(m, "Mac", 42);
        e.sleep = Box::new(|_| {});
        e.log = Box::new(|_| {});
        e
    }
    fn msgs(e: &Engine<MockTransport>) -> Vec<u8> {
        e.transport.puts().iter().map(|p| p[1]).collect()
    }

    #[test]
    fn np_proto_mismatch_is_a_distinct_incompatible_error() {
        let mut m = device_mock(false);
        m.last_status[0] = 9;
        let mut e = engine(m);
        let err = e.step(&mut one_track(false), secs(0)).unwrap_err();
        assert_eq!(err, TransportError::Incompatible { device_proto: 9 });
        assert!(e.transport.puts().is_empty());
    }

    #[test]
    fn hello_then_track_then_state_with_transliterated_text() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(false);
        e.step(&mut s, secs(0)).unwrap();
        assert_eq!(msgs(&e), vec![proto::MSG_HELLO, proto::MSG_TRACK, proto::MSG_STATE, proto::MSG_ART_NONE]);
        let t = e.transport.puts()[1].clone();
        assert!(String::from_utf8_lossy(&t).contains("TRi"), "{t:?}");
        // round trip through the real device decoder
        let mut m = pico_link_core::app::now_playing::NowPlaying::new();
        for p in e.transport.puts() {
            m.put(p, pico_link_core::render::Instant::from_micros(0)).unwrap();
        }
        assert_eq!(m.track_id(), Some(1));
    }

    #[test]
    fn heartbeat_is_one_hz_not_faster() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(false);
        for ms in (0..=3000).step_by(100) {
            e.step(&mut s, secs(ms)).unwrap();
        }
        let states = msgs(&e).iter().filter(|&&m| m == proto::MSG_STATE).count();
        assert_eq!(states, 4, "t=0,1,2,3 s");
        assert_eq!(e.transport.puts_of(proto::MSG_TRACK), 1);
    }

    #[test]
    fn track_change_sends_new_id_and_state_immediately() {
        let mut e = engine(device_mock(false));
        let mut s = FakeSource::demo(Duration::from_secs(10));
        e.step(&mut s, secs(0)).unwrap();
        s.advance(Duration::from_secs(10));
        e.step(&mut s, secs(100)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_TRACK), 2);
        let last_three = &msgs(&e)[msgs(&e).len() - 3..];
        assert_eq!(last_three, &[proto::MSG_TRACK, proto::MSG_STATE, proto::MSG_ART_NONE]);
    }

    #[test]
    fn pause_sends_state_immediately_with_rate_zero() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(false);
        e.step(&mut s, secs(0)).unwrap();
        s.set_paused(true);
        e.step(&mut s, secs(100)).unwrap();
        let last = e.transport.puts().last().unwrap().to_vec();
        assert_eq!((last[1], last[8], &last[9..11]), (proto::MSG_STATE, 3, &[0u8, 0][..]));
    }

    #[test]
    fn art_goes_in_the_first_pass_with_all_chunks_and_commits() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(true);
        e.step(&mut s, secs(0)).unwrap();
        // No wait; four PUTs before the first status poll fit the device's 4-slot ring.
        assert_eq!(msgs(&e)[..4], [proto::MSG_HELLO, proto::MSG_TRACK, proto::MSG_STATE, proto::MSG_ART_BEGIN]);
        assert_eq!(e.transport.puts_of(proto::MSG_ART_END), 1);
        let chunks: Vec<(u16, usize)> = e.transport.calls.iter().filter_map(|c| if let Call::Chunk(i, n) = c { Some((*i, *n)) } else { None }).collect();
        assert_eq!(chunks.len(), 25, "160x160 = 51200 B / 2048");
        assert!(chunks.iter().enumerate().all(|(k, (i, n))| usize::from(*i) == k && *n == 2048));
        // Reassembled bytes == pipeline output.
        let got: Vec<u8> = e.transport.chunks.iter().flat_map(|(_, d)| d.clone()).collect();
        assert_eq!(got, imaging::render_art(&art_png(), 160, 160, ArtFormat::Rgb565).unwrap());
        // Committed: no further transfer.
        e.step(&mut s, secs(2000)).unwrap();
        e.step(&mut s, secs(3000)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_ART_BEGIN), 1);
        // The TRACK told the device art would follow.
        assert_eq!(e.transport.puts()[1][8], 1);
    }

    #[test]
    fn art_msgs_are_accepted_by_device_model() {
        use pico_link_core::app::now_playing as np;
        let mut e = engine(device_mock(false));
        let mut s = one_track(true);
        e.step(&mut s, secs(0)).unwrap();
        let mut m = np::NowPlaying::new();
        m.set_art_wanted(Some(np::ArtWanted { w: 160, h: 160 })).unwrap();
        let t = |ms: u64| pico_link_core::render::Instant::from_micros(ms * 1000);
        let mut chunk_idx = 0;
        for c in &e.transport.calls {
            match c {
                Call::Put(p) => {
                    m.put(p, t(0)).unwrap();
                }
                Call::Chunk(i, n) => {
                    m.art_chunk(*i, *n).unwrap();
                    chunk_idx += 1;
                }
                Call::Status => {}
            }
        }
        assert_eq!(chunk_idx, 25);
        assert_eq!(m.ready_art().map(|a| (a.w, a.h)), Some((160, 160)));
    }

    /// Art BEGIN formats and the reassembled payload bytes.
    fn sent_art(e: &Engine<MockTransport>) -> (Vec<u8>, Vec<u8>) {
        let formats = e.transport.puts().iter().filter(|p| p[1] == proto::MSG_ART_BEGIN).map(|p| p[14]).collect();
        let bytes = e.transport.chunks.iter().flat_map(|(_, d)| d.clone()).collect();
        (formats, bytes)
    }
    fn run_to_art(m: MockTransport) -> Engine<MockTransport> {
        let mut e = engine(m);
        let mut s = one_track(true);
        e.step(&mut s, secs(0)).unwrap();
        e
    }

    #[test]
    fn old_firmware_gets_dithered_565() {
        let (formats, bytes) = sent_art(&run_to_art(device_mock(false)));
        assert_eq!(formats, vec![proto::ART_FORMAT_RGB565]);
        assert_eq!(bytes, imaging::render_art(&art_png(), 160, 160, ArtFormat::Rgb565).unwrap());
    }

    #[test]
    fn firmware_preferring_565_gets_dithered_565() {
        let mut m = mock_with("status-v2.bin", false);
        m.last_status[58] = proto::ART_FORMAT_RGB565;
        let (formats, bytes) = sent_art(&run_to_art(m));
        assert_eq!(formats, vec![proto::ART_FORMAT_RGB565]);
        assert_eq!(bytes, imaging::render_art(&art_png(), 160, 160, ArtFormat::Rgb565).unwrap());
    }

    #[test]
    fn firmware_preferring_888_gets_888_and_the_device_model_commits_it() {
        use pico_link_core::app::now_playing as np;
        for (side, chunks) in [(160u16, 38usize), (240, 85)] {
            let mut m = mock_with("status-v2.bin", false);
            patch(&mut m.last_status, 20, &side.to_le_bytes());
            patch(&mut m.last_status, 22, &side.to_le_bytes());
            let e = run_to_art(m);
            let (formats, bytes) = sent_art(&e);
            assert_eq!(formats, vec![proto::ART_FORMAT_RGB888]);
            assert_eq!(bytes, imaging::render_art(&art_png(), side, side, ArtFormat::Rgb888).unwrap());
            assert_eq!(e.transport.chunks.len(), chunks);
            assert_eq!(e.transport.puts_of(proto::MSG_ART_END), 1);

            let mut dev = np::NowPlaying::new();
            dev.set_art_wanted(Some(np::ArtWanted { w: side, h: side })).unwrap();
            for c in &e.transport.calls {
                match c {
                    Call::Put(p) => {
                        dev.put(p, pico_link_core::render::Instant::from_micros(0)).unwrap();
                    }
                    Call::Chunk(i, n) => dev.art_chunk(*i, *n).unwrap(),
                    Call::Status => {}
                }
            }
            let ready = dev.ready_art().unwrap();
            assert_eq!((ready.format as u8, ready.len as usize), (proto::ART_FORMAT_RGB888, bytes.len()));
        }
    }

    #[test]
    fn preference_change_resends_in_the_new_format() {
        let mut e = engine(mock_with("status-v2.bin", false));
        let mut s = one_track(true);
        e.step(&mut s, secs(0)).unwrap();
        let st = &mut e.transport.last_status;
        st[58] = proto::ART_FORMAT_RGB565;
        patch(st, 32, &9u16.to_le_bytes());
        patch(st, 34, &0u32.to_le_bytes());
        e.step(&mut s, secs(2000)).unwrap();
        let (formats, bytes) = sent_art(&e);
        assert_eq!(formats, vec![proto::ART_FORMAT_RGB888, proto::ART_FORMAT_RGB565]);
        assert_eq!(bytes.len(), 76_800 + 51_200);
    }

    #[test]
    fn torn_transfer_retries_at_most_twice_per_seq() {
        let mut m = device_mock(false);
        m.stall_chunk_at = Some(3);
        let mut e = engine(m);
        let mut s = one_track(true);
        e.step(&mut s, secs(0)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_ART_END), 0, "torn: no END");
        e.step(&mut s, secs(300)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_ART_BEGIN), 2);
        assert_eq!(e.transport.puts_of(proto::MSG_ART_END), 1, "second attempt completes");
    }

    #[test]
    fn rejected_art_gives_up_after_two_attempts() {
        let mut e = engine(device_mock(true));
        let mut s = one_track(true);
        e.step(&mut s, secs(0)).unwrap();
        for ms in (250..=5000).step_by(250) {
            e.step(&mut s, secs(ms)).unwrap();
        }
        assert_eq!(e.transport.puts_of(proto::MSG_ART_BEGIN), 2);
        assert_eq!(e.transport.chunks.len(), 0);
    }

    #[test]
    fn new_art_req_seq_triggers_resend_with_new_size() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(true);
        e.step(&mut s, secs(0)).unwrap();
        // User changed style: device now wants 240x240, seq bumped, art dropped.
        let st = &mut e.transport.last_status;
        patch(st, 20, &240u16.to_le_bytes());
        patch(st, 22, &240u16.to_le_bytes());
        patch(st, 32, &1u16.to_le_bytes());
        patch(st, 34, &0u32.to_le_bytes());
        e.step(&mut s, secs(2000)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_ART_BEGIN), 2);
        let sizes: Vec<usize> = e.transport.chunks.iter().map(|(_, d)| d.len()).collect();
        assert_eq!(sizes.len(), 25 + 57, "57 chunks for 115,200 B");
    }

    #[test]
    fn no_art_sends_art_none_once() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(false);
        for ms in (0..=4000).step_by(250) {
            e.step(&mut s, secs(ms)).unwrap();
        }
        assert_eq!(e.transport.puts_of(proto::MSG_ART_NONE), 1);
        assert_eq!(e.transport.puts()[1][8], 0, "art_will_follow clear");
    }

    #[test]
    fn undecodable_art_becomes_art_none() {
        let mut e = engine(device_mock(false));
        let mut s = FakeSource::new(vec![ScriptedTrack {
            info: TrackInfo { key: "a".into(), title: "T".into(), artist: "A".into(), duration_ms: None, art: Some(b"garbage".to_vec()), art_pending: false },
            length: Duration::from_secs(100),
        }]);
        e.step(&mut s, secs(0)).unwrap();
        // The source keeps offering the same bytes; they are not taken again.
        for ms in (100..=3000).step_by(100) {
            e.step(&mut s, secs(ms)).unwrap();
        }
        assert_eq!(e.transport.puts_of(proto::MSG_ART_NONE), 1);
        assert_eq!(e.transport.puts_of(proto::MSG_ART_BEGIN), 0);
    }

    /// A source whose snapshot the test sets directly.
    struct Live(crate::source::Snapshot);
    impl Source for Live {
        fn poll(&mut self) -> Option<crate::source::Snapshot> {
            Some(self.0.clone())
        }
    }
    fn live(art: Option<Vec<u8>>, art_pending: bool) -> Live {
        let mut s = one_track(false).poll().unwrap();
        s.track.art = art;
        s.track.art_pending = art_pending;
        Live(s)
    }

    #[test]
    fn pending_art_is_not_declared_none_and_is_sent_as_soon_as_it_arrives() {
        let mut e = engine(device_mock(false));
        let mut s = live(None, true);
        for ms in (0..=2000).step_by(100) {
            e.step(&mut s, secs(ms)).unwrap();
        }
        assert_eq!(e.transport.puts_of(proto::MSG_ART_NONE), 0);
        assert_eq!(e.transport.puts_of(proto::MSG_ART_BEGIN), 0);
        assert_eq!(e.transport.puts()[1][8], 1, "art_will_follow while pending");
        s.0.track.art = Some(art_png());
        s.0.track.art_pending = false;
        e.step(&mut s, secs(2100)).unwrap(); // between heartbeats
        assert_eq!(e.transport.puts_of(proto::MSG_ART_END), 1);
        assert_eq!(e.transport.puts_of(proto::MSG_ART_NONE), 0);
    }

    #[test]
    fn art_none_follows_when_the_source_gives_up() {
        let mut e = engine(device_mock(false));
        let mut s = live(None, true);
        e.step(&mut s, secs(0)).unwrap();
        s.0.track.art_pending = false;
        e.step(&mut s, secs(100)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_ART_NONE), 1);
        for ms in (200..=3000).step_by(100) {
            e.step(&mut s, secs(ms)).unwrap();
        }
        assert_eq!(e.transport.puts_of(proto::MSG_ART_NONE), 1);
    }

    #[test]
    fn each_skip_gets_its_own_cover_and_attempt_budget() {
        let mut e = engine(device_mock(false));
        let mut s = live(Some(art_png()), false);
        for (i, key) in ["a", "b", "c"].into_iter().enumerate() {
            s.0.track.key = key.into();
            s.0.track.title = format!("Title {key}");
            e.step(&mut s, secs(i as u64 * 100)).unwrap();
        }
        let ids: Vec<u8> = e.transport.puts().iter().filter(|p| p[1] == proto::MSG_ART_BEGIN).map(|p| p[4]).collect();
        assert_eq!(ids, vec![1, 2, 3]);
        assert_eq!(e.transport.puts_of(proto::MSG_ART_END), 3);
    }

    #[test]
    fn device_reboot_resends_hello_and_track() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(false);
        e.step(&mut s, secs(0)).unwrap();
        patch(&mut e.transport.last_status, 4, &7u32.to_le_bytes()); // new boot_id
        e.step(&mut s, secs(1000)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_HELLO), 2);
        assert_eq!(e.transport.puts_of(proto::MSG_TRACK), 2);
    }

    #[test]
    fn lease_lapse_resyncs() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(false);
        e.step(&mut s, secs(0)).unwrap();
        e.transport.last_status[19] &= !0b100; // helper_present dropped
        e.step(&mut s, secs(1000)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_HELLO), 2);
        assert_eq!(e.transport.puts_of(proto::MSG_TRACK), 2);
    }

    #[test]
    fn source_end_sends_clear_and_quiet_afterwards() {
        let mut e = engine(device_mock(false));
        let mut s = FakeSource::demo(Duration::from_secs(1));
        e.step(&mut s, secs(0)).unwrap();
        s.advance(Duration::from_secs(100));
        e.step(&mut s, secs(100)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_CLEAR), 0, "debounced: a transient nil is not the end");
        e.step(&mut s, secs(5200)).unwrap();
        let last = e.transport.puts().last().unwrap().to_vec();
        assert_eq!((last[1], last[4]), (proto::MSG_CLEAR, 0));
        let n = e.transport.puts().len();
        e.step(&mut s, secs(5300)).unwrap();
        e.step(&mut s, secs(6300)).unwrap();
        assert_eq!(e.transport.puts().len(), n, "no STATE spam with no session");
    }

    #[test]
    fn shutdown_sends_helper_exiting() {
        let mut e = engine(device_mock(false));
        e.shutdown();
        let last = e.transport.puts().last().unwrap().to_vec();
        assert_eq!((last[1], last[4]), (proto::MSG_CLEAR, 1));
    }

    #[test]
    fn transport_errors_propagate_for_reconnect() {
        let mut e = engine(device_mock(false));
        let mut s = one_track(false);
        e.transport.disconnected = true;
        assert_eq!(e.step(&mut s, secs(0)), Err(TransportError::Disconnected));
        e.transport.disconnected = false;
        e.reset();
        e.step(&mut s, secs(0)).unwrap();
        assert_eq!(e.transport.puts_of(proto::MSG_HELLO), 1);
    }

    // ---- bead ytto: defensive behaviour against transients and duplicates ----

    /// A source whose answer the test sets: `None` = nothing playing.
    struct Gap(Option<crate::source::Snapshot>);
    impl Source for Gap {
        fn poll(&mut self) -> Option<crate::source::Snapshot> {
            self.0.clone()
        }
    }
    fn gap(art: bool) -> Gap {
        let mut s = one_track(art).poll().unwrap();
        s.playback = Playback::Paused;
        Gap(Some(s))
    }
    fn count(e: &Engine<MockTransport>, m: u8) -> usize {
        e.transport.puts_of(m)
    }
    fn run(e: &mut Engine<MockTransport>, s: &mut dyn Source, from_ms: u64, to_ms: u64) {
        for ms in (from_ms..=to_ms).step_by(100) {
            e.step(s, secs(ms)).unwrap();
        }
    }

    #[test]
    fn pause_with_a_transient_nil_sends_no_clear_and_no_second_track() {
        let mut e = engine(device_mock(false));
        let mut s = gap(true);
        run(&mut e, &mut s, 0, 1000);
        let (tracks, begins, clears) = (count(&e, proto::MSG_TRACK), count(&e, proto::MSG_ART_BEGIN), count(&e, proto::MSG_CLEAR));
        let snap = s.0.take();
        run(&mut e, &mut s, 1100, 4000); // 2.9 s of nils
        s.0 = snap;
        run(&mut e, &mut s, 4100, 6000);
        assert_eq!(count(&e, proto::MSG_CLEAR), clears, "no CLEAR on a transient");
        assert_eq!(count(&e, proto::MSG_TRACK), tracks, "no second TRACK");
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), begins, "art not resent");
        assert_eq!(count(&e, proto::MSG_HELLO), 1);
    }

    #[test]
    fn heartbeat_continues_during_the_nil_so_the_lease_holds() {
        let mut e = engine(device_mock(false));
        let mut s = gap(false);
        run(&mut e, &mut s, 0, 1000);
        let before = count(&e, proto::MSG_STATE);
        s.0 = None;
        run(&mut e, &mut s, 1100, 4000);
        assert!(count(&e, proto::MSG_STATE) >= before + 2, "STATE kept flowing at ~1 Hz");
    }

    #[test]
    fn clear_only_after_five_consecutive_seconds_absent_then_a_new_track_is_announced() {
        let mut e = engine(device_mock(false));
        let mut s = gap(false);
        run(&mut e, &mut s, 0, 1000);
        let snap = s.0.take();
        run(&mut e, &mut s, 1100, 5900);
        assert_eq!(count(&e, proto::MSG_CLEAR), 0, "4.9 s absent: still held");
        run(&mut e, &mut s, 6000, 6300);
        assert_eq!(count(&e, proto::MSG_CLEAR), 1, "5 s absent: CLEAR once");
        s.0 = snap;
        run(&mut e, &mut s, 6400, 6600);
        assert_eq!(count(&e, proto::MSG_TRACK), 2);
    }

    #[test]
    fn a_nil_interrupted_by_the_source_returning_restarts_the_grace() {
        let mut e = engine(device_mock(false));
        let mut s = gap(false);
        run(&mut e, &mut s, 0, 1000);
        let snap = s.0.clone();
        s.0 = None;
        run(&mut e, &mut s, 1100, 4000);
        s.0 = snap.clone();
        run(&mut e, &mut s, 4100, 4200); // one good tick
        s.0 = None;
        run(&mut e, &mut s, 4300, 8000); // 3.7 s more: not 5 consecutive
        assert_eq!(count(&e, proto::MSG_CLEAR), 0);
    }

    #[test]
    fn key_flip_with_same_title_and_artist_is_not_a_new_track() {
        let mut e = engine(device_mock(false));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 500);
        s.0.track.key = "a|duration-filled-in".into();
        s.0.track.duration_ms = Some(123_000);
        run(&mut e, &mut s, 600, 3000);
        assert_eq!(count(&e, proto::MSG_TRACK), 1);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 1);
        assert_eq!(count(&e, proto::MSG_CLEAR), 0);
    }

    #[test]
    fn real_track_change_is_announced_and_gets_its_art() {
        let mut e = engine(device_mock(false));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 500);
        s.0.track.key = "b".into();
        s.0.track.title = "Another song".into();
        run(&mut e, &mut s, 600, 1500);
        assert_eq!(count(&e, proto::MSG_TRACK), 2);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 2);
        assert_eq!(count(&e, proto::MSG_ART_END), 2);
    }

    #[test]
    fn same_art_bytes_offered_again_are_never_resent() {
        let mut e = engine(device_mock(false));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 500);
        // The source re-delivers an identical picture (fresh allocation, same bytes).
        s.0.track.art = Some(art_png());
        s.0.track.key = "a2".into();
        run(&mut e, &mut s, 600, 4000);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 1);
    }

    #[test]
    fn real_art_change_on_the_same_track_is_resent() {
        let mut e = engine(device_mock(false));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 500);
        let mut v = Vec::new();
        RgbImage::from_pixel(32, 32, Rgb([10, 200, 10])).write_to(&mut Cursor::new(&mut v), ImageFormat::Png).unwrap();
        s.0.track.art = Some(v);
        run(&mut e, &mut s, 600, 2000);
        assert_eq!(count(&e, proto::MSG_TRACK), 1);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 2);
        assert_eq!(count(&e, proto::MSG_ART_END), 2);
    }

    #[test]
    fn slow_ack_is_waited_for_and_never_triggers_a_duplicate_transfer() {
        let hold = Rc::new(std::cell::Cell::new(true));
        let mut e = engine(mock_hold("status-v1.bin", false, hold));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 100);
        assert_eq!(count(&e, proto::MSG_ART_END), 1);
        assert!(e.transport.calls.iter().filter(|c| matches!(c, Call::Status)).count() > 100, "waited past the old 100-poll limit");
        // Device is slow: 5 s of passes with no commit yet.
        run(&mut e, &mut s, 200, 5000);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 1, "no resend while the first END may still commit");
        // It finally commits.
        let tid = 1u32.to_le_bytes();
        e.transport.last_status[40] = proto::RX_COMMITTED;
        patch(&mut e.transport.last_status, 34, &tid);
        run(&mut e, &mut s, 5100, 9000);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 1);
    }

    #[test]
    fn an_ack_that_never_comes_is_retried_once_after_the_hold() {
        let hold = Rc::new(std::cell::Cell::new(true));
        let mut e = engine(mock_hold("status-v1.bin", false, hold));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 5000);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 1);
        run(&mut e, &mut s, 5100, 9000);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 2, "retried after the 6 s hold from the END");
        run(&mut e, &mut s, 9100, 30_000);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 2, "attempt budget still 2");
    }

    #[test]
    fn the_unacked_hold_runs_from_the_end_of_the_transfer_not_its_start() {
        let hold = Rc::new(std::cell::Cell::new(true));
        let mut e = engine(mock_hold("status-v1.bin", false, hold));
        let mut s = live(Some(art_png()), false);
        // The transfer starts at 0 and waits 500 x 5 ms = 2.5 s for the ack, so END-to-give-up is ~2.5 s.
        run(&mut e, &mut s, 0, 8400);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 1, "still held 6 s after the END (8.5 s), though 6 s after the start has passed");
        run(&mut e, &mut s, 8500, 8700);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 2);
    }

    #[test]
    fn lease_lapse_resyncs_once_and_resends_art_for_the_cleared_device() {
        let mut e = engine(device_mock(false));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 500);
        e.transport.last_status[19] &= !0b100; // device dropped us
        patch(&mut e.transport.last_status, 34, &0u32.to_le_bytes());
        run(&mut e, &mut s, 600, 3000);
        assert_eq!(count(&e, proto::MSG_HELLO), 2);
        assert_eq!(count(&e, proto::MSG_TRACK), 2);
        assert_eq!(count(&e, proto::MSG_ART_BEGIN), 2, "one resend for the new track id, not more");
    }

    #[test]
    fn duplicate_decisions_are_logged() {
        let lines = Rc::new(RefCell::new(Vec::<String>::new()));
        let l2 = lines.clone();
        let mut e = engine(device_mock(false));
        e.log = Box::new(move |m| l2.borrow_mut().push(m.to_owned()));
        let mut s = live(Some(art_png()), false);
        run(&mut e, &mut s, 0, 300);
        s.0.track.key = "flip".into();
        run(&mut e, &mut s, 400, 800);
        let all = lines.borrow().join("\n");
        assert!(all.contains("art xfer=1 track id=1") && all.contains("hash="), "{all}");
        assert!(all.contains("key flip with same title/artist kept"), "{all}");
    }
}
