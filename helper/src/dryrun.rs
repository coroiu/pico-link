//! Transport that talks to no USB device: it emulates the device's status
//! well enough for the sync engine to run its whole protocol, and prints what
//! would be sent. Used to exercise a real source before the device side exists.

use crate::proto;
use crate::transport::{Transport, TransportError};

const BASE_STATUS: &[u8] = include_bytes!("../../fixtures/nowplaying/status-v1.bin");

pub struct DryRunTransport {
    status: Vec<u8>,
    track_id: u32,
    art_bytes: usize,
    pub quiet: bool,
}

impl Default for DryRunTransport {
    fn default() -> Self {
        let mut status = BASE_STATUS.to_vec();
        status[19] = 0b11; // wants_metadata + wants_art, helper absent until first put
        Self { status, track_id: 0, art_bytes: 0, quiet: false }
    }
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn str_at(b: &[u8], o: usize) -> (String, usize) {
    let n = usize::from(b[o]);
    (String::from_utf8_lossy(&b[o + 1..o + 1 + n]).into_owned(), o + 1 + n)
}

/// One-line human description of an encoded `NP_PUT` message.
#[must_use]
pub fn describe(msg: &[u8]) -> String {
    if msg.len() < 4 {
        return format!("short message ({} bytes)", msg.len());
    }
    let body = &msg[4..];
    match msg[1] {
        proto::MSG_HELLO => format!("HELLO nonce={} host={:?}", u32le(body, 0), str_at(body, 4).0),
        proto::MSG_TRACK => {
            let (title, o) = str_at(body, 5);
            format!("TRACK id={} art_follows={} title={title:?} artist={:?}", u32le(body, 0), body[4] != 0, str_at(body, o).0)
        }
        proto::MSG_STATE => {
            let pos = u32le(body, 7);
            let pos = if pos == proto::POSITION_UNKNOWN { "?".to_owned() } else { format!("{pos}ms") };
            format!("STATE id={} play={} rate={} pos={pos} dur={}ms", u32le(body, 0), body[4], u16::from_le_bytes([body[5], body[6]]), u32le(body, 11))
        }
        proto::MSG_ART_BEGIN => format!("ART_BEGIN id={} xfer={}", u32le(body, 0), u16::from_le_bytes([body[4], body[5]])),
        proto::MSG_ART_END => "ART_END".to_owned(),
        proto::MSG_ART_NONE => format!("ART_NONE id={}", u32le(body, 0)),
        proto::MSG_CLEAR => format!("CLEAR reason={}", body[0]),
        m => format!("msg {m}"),
    }
}

impl Transport for DryRunTransport {
    fn get_status(&mut self) -> Result<Vec<u8>, TransportError> {
        Ok(self.status.clone())
    }

    fn put(&mut self, msg: &[u8]) -> Result<(), TransportError> {
        if !self.quiet {
            println!("would send: {}", describe(msg));
        }
        if msg.len() >= 4 {
            self.status[19] |= 0b100;
            let body = &msg[4..];
            match msg[1] {
                proto::MSG_TRACK => self.track_id = u32le(body, 0),
                proto::MSG_ART_BEGIN => {
                    self.status[38..40].copy_from_slice(&body[4..6]);
                    self.status[40] = proto::RX_RECEIVING;
                    self.art_bytes = 0;
                }
                proto::MSG_ART_END => {
                    self.status[40] = proto::RX_COMMITTED;
                    let id = self.track_id.to_le_bytes();
                    self.status[34..38].copy_from_slice(&id);
                    if !self.quiet {
                        println!("would send: art, {} bytes in chunks", self.art_bytes);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn art_chunk(&mut self, _index: u16, data: &[u8]) -> Result<(), TransportError> {
        self.art_bytes += data.len();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{FakeSource, ScriptedTrack, TrackInfo};
    use crate::sync::Engine;
    use std::time::Duration;

    #[test]
    fn describe_decodes_what_the_encoders_write() {
        assert_eq!(describe(&proto::hello(7, "Mac").unwrap()), "HELLO nonce=7 host=\"Mac\"");
        assert_eq!(describe(&proto::track(3, true, "T", "A").unwrap()), "TRACK id=3 art_follows=true title=\"T\" artist=\"A\"");
        assert_eq!(describe(&proto::state(3, proto::PlayState::Playing, 1000, 5000, 9000)), "STATE id=3 play=2 rate=1000 pos=5000ms dur=9000ms");
        assert_eq!(describe(&proto::state(3, proto::PlayState::Paused, 0, proto::POSITION_UNKNOWN, 0)), "STATE id=3 play=3 rate=0 pos=? dur=0ms");
        assert_eq!(describe(&proto::clear(proto::ClearReason::HelperExiting)), "CLEAR reason=1");
    }

    #[test]
    fn engine_runs_a_whole_track_with_art_against_it() {
        let mut png = Vec::new();
        image::RgbImage::from_pixel(32, 32, image::Rgb([9, 9, 200])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut src = FakeSource::new(vec![ScriptedTrack {
            info: TrackInfo { key: "k".into(), title: "T".into(), artist: "A".into(), duration_ms: Some(1000), art: Some(png), art_pending: false },
            length: Duration::from_secs(100),
        }]);
        let mut e = Engine::new(DryRunTransport { quiet: true, ..Default::default() }, "Mac", 1);
        e.sleep = Box::new(|_| {});
        for i in 0..6u64 {
            e.step(&mut src, Duration::from_millis(i * 600)).unwrap();
        }
        assert!(e.transport.art_bytes > 0, "art chunks flowed");
        assert_eq!(e.transport.status[40], proto::RX_COMMITTED);
    }
}
