//! Device transport over iface 7 (EP0 class requests, recipient INTERFACE).
//!
//! The device side of iface 7 does not exist yet (bead .19), so [`UsbTransport`]
//! is UNTESTED against hardware: it is deliberately thin and only encodes the
//! request table from the protocol doc sec 3.

use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient, TransferError};
use nusb::MaybeFuture;
use std::time::Duration;

pub const NP_INTERFACE: u8 = 7;
pub const REQ_GET_STATUS: u8 = 0x01;
pub const REQ_PUT: u8 = 0x02;
pub const REQ_ART_CHUNK: u8 = 0x03;
pub const VID: u16 = 0x2E8A;
pub const PID: u16 = 0x000C;
/// The now-playing interface class triple (firmware/src/usb_descriptors.h).
pub const NP_CLASS: u8 = 0xFF;
pub const NP_SUBCLASS: u8 = 0x02;
pub const NP_PROTOCOL: u8 = 0x01;
const TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// No 2E8A:000C device at all -- idle and retry.
    NotPresent,
    /// 2E8A:000C device(s) present but none has the now-playing interface
    /// (old firmware, or another product sharing the PID such as a Debug Probe).
    NoNowPlayingInterface,
    /// The OS refused access to the device or interface.
    PermissionDenied,
    /// Another process holds the interface.
    Busy,
    /// Device NAK/STALLed the request (rejected input or old firmware).
    Stall,
    /// Device went away; reconnect.
    Disconnected,
    /// The firmware speaks a different `np_proto` than this helper.
    Incompatible { device_proto: u8 },
    Io(String),
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPresent => write!(f, "no Pico Link device present"),
            Self::NoNowPlayingInterface => write!(f, "device found but it has no now-playing interface (old firmware?)"),
            Self::PermissionDenied => write!(f, "permission denied opening the device"),
            Self::Busy => write!(f, "device interface is busy (another process?)"),
            Self::Stall => write!(f, "device rejected the request"),
            Self::Disconnected => write!(f, "device disconnected"),
            Self::Incompatible { device_proto } => write!(f, "firmware speaks np_proto {device_proto}, helper speaks {}: update the helper / the firmware", crate::proto::NP_PROTO),
            Self::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

pub trait Transport {
    /// `NP_GET_STATUS`: the raw snapshot bytes.
    fn get_status(&mut self) -> Result<Vec<u8>, TransportError>;
    /// `NP_PUT`: one encoded message (4..=512 B).
    fn put(&mut self, msg: &[u8]) -> Result<(), TransportError>;
    /// `NP_ART_CHUNK` with `wValue` = chunk index.
    fn art_chunk(&mut self, index: u16, data: &[u8]) -> Result<(), TransportError>;
}

/// True for the now-playing interface class triple.
#[must_use]
pub fn is_np_triple(class: u8, subclass: u8, protocol: u8) -> bool {
    class == NP_CLASS && subclass == NP_SUBCLASS && protocol == NP_PROTOCOL
}

/// One candidate device: its VID/PID and its interfaces as
/// `(interface number, class, subclass, protocol)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub vid: u16,
    pub pid: u16,
    pub interfaces: Vec<(u8, u8, u8, u8)>,
}

/// Pick the first 2E8A:000C candidate with a now-playing interface; returns
/// `(index into candidates, interface number)`. Errors distinguish "no
/// device" from "device without the interface".
pub fn select_device(candidates: &[Candidate]) -> Result<(usize, u8), TransportError> {
    let mut seen = false;
    for (i, c) in candidates.iter().enumerate() {
        if c.vid != VID || c.pid != PID {
            continue;
        }
        seen = true;
        if let Some(&(n, ..)) = c.interfaces.iter().find(|&&(_, cl, sc, pr)| is_np_triple(cl, sc, pr)) {
            return Ok((i, n));
        }
    }
    Err(if seen { TransportError::NoNowPlayingInterface } else { TransportError::NotPresent })
}

pub struct UsbTransport {
    iface: nusb::Interface,
    number: u8,
}

fn map_open_err(e: &nusb::Error) -> TransportError {
    match e.kind() {
        nusb::ErrorKind::PermissionDenied => TransportError::PermissionDenied,
        nusb::ErrorKind::Busy => TransportError::Busy,
        nusb::ErrorKind::Disconnected => TransportError::Disconnected,
        nusb::ErrorKind::NotFound => TransportError::NoNowPlayingInterface,
        _ => TransportError::Io(e.to_string()),
    }
}

fn map_xfer_err(e: TransferError) -> TransportError {
    match e {
        TransferError::Stall => TransportError::Stall,
        TransferError::Disconnected => TransportError::Disconnected,
        e => TransportError::Io(e.to_string()),
    }
}

impl UsbTransport {
    /// Find the now-playing device by VID/PID plus the iface class triple, claim it.
    pub fn open() -> Result<Self, TransportError> {
        let infos: Vec<nusb::DeviceInfo> = nusb::list_devices().wait().map_err(|e| map_open_err(&e))?.collect();
        let cands: Vec<Candidate> = infos
            .iter()
            .map(|d| Candidate {
                vid: d.vendor_id(),
                pid: d.product_id(),
                interfaces: d.interfaces().map(|i| (i.interface_number(), i.class(), i.subclass(), i.protocol())).collect(),
            })
            .collect();
        let (idx, number) = select_device(&cands)?;
        let device = infos[idx].open().wait().map_err(|e| map_open_err(&e))?;
        let iface = device.claim_interface(number).wait().map_err(|e| map_open_err(&e))?;
        Ok(Self { iface, number })
    }
}

impl Transport for UsbTransport {
    fn get_status(&mut self) -> Result<Vec<u8>, TransportError> {
        let req = ControlIn { control_type: ControlType::Class, recipient: Recipient::Interface, request: REQ_GET_STATUS, value: 0, index: u16::from(self.number), length: 128 };
        self.iface.control_in(req, TIMEOUT).wait().map_err(map_xfer_err)
    }
    fn put(&mut self, msg: &[u8]) -> Result<(), TransportError> {
        self.out(REQ_PUT, 0, msg)
    }
    fn art_chunk(&mut self, index: u16, data: &[u8]) -> Result<(), TransportError> {
        self.out(REQ_ART_CHUNK, index, data)
    }
}

impl UsbTransport {
    fn out(&self, request: u8, value: u16, data: &[u8]) -> Result<(), TransportError> {
        let req = ControlOut { control_type: ControlType::Class, recipient: Recipient::Interface, request, value, index: u16::from(self.number), data };
        self.iface.control_out(req, TIMEOUT).wait().map_err(map_xfer_err)
    }
}

/// Open with retry policy for the main loop. `Err` carries the reason (the
/// caller waits 10 s, protocol sec 3, and logs only when the reason changes).
pub fn try_open() -> Result<UsbTransport, TransportError> {
    UsbTransport::open()
}

/// Hook letting a test emulate the device: sees each put and the status bytes.
pub type PutHook = Box<dyn FnMut(&[u8], &mut Vec<u8>)>;

/// One call the mock recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Status,
    Put(Vec<u8>),
    Chunk(u16, usize),
}

/// Test transport: a scripted status queue (the last status repeats), a call
/// log, and an optional hook that can emulate the device reacting to puts.
#[derive(Default)]
pub struct MockTransport {
    pub statuses: std::collections::VecDeque<Vec<u8>>,
    pub last_status: Vec<u8>,
    pub calls: Vec<Call>,
    pub chunks: Vec<(u16, Vec<u8>)>,
    pub fail_puts: bool,
    pub disconnected: bool,
    /// Fail the n-th (0-based) art chunk call with a stall, once.
    pub stall_chunk_at: Option<usize>,
    pub on_put: Option<PutHook>,
}

impl MockTransport {
    #[must_use]
    pub fn puts(&self) -> Vec<&Vec<u8>> {
        self.calls.iter().filter_map(|c| if let Call::Put(p) = c { Some(p) } else { None }).collect()
    }
    #[must_use]
    pub fn puts_of(&self, msg: u8) -> usize {
        self.puts().iter().filter(|p| p[1] == msg).count()
    }
}

impl Transport for MockTransport {
    fn get_status(&mut self) -> Result<Vec<u8>, TransportError> {
        if self.disconnected {
            return Err(TransportError::Disconnected);
        }
        self.calls.push(Call::Status);
        if let Some(s) = self.statuses.pop_front() {
            self.last_status = s;
        }
        Ok(self.last_status.clone())
    }
    fn put(&mut self, msg: &[u8]) -> Result<(), TransportError> {
        if self.disconnected {
            return Err(TransportError::Disconnected);
        }
        if self.fail_puts {
            return Err(TransportError::Stall);
        }
        self.calls.push(Call::Put(msg.to_vec()));
        if let Some(h) = self.on_put.as_mut() {
            h(msg, &mut self.last_status);
        }
        Ok(())
    }
    fn art_chunk(&mut self, index: u16, data: &[u8]) -> Result<(), TransportError> {
        if self.disconnected {
            return Err(TransportError::Disconnected);
        }
        let n = self.calls.iter().filter(|c| matches!(c, Call::Chunk(..))).count();
        if self.stall_chunk_at == Some(n) {
            self.stall_chunk_at = None;
            self.calls.push(Call::Chunk(index, data.len()));
            return Err(TransportError::Stall);
        }
        self.calls.push(Call::Chunk(index, data.len()));
        self.chunks.push((index, data.to_vec()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nusb::descriptors::ConfigurationDescriptor;

    /// Build a synthetic configuration descriptor from (iface, class, sub, proto).
    fn config(ifaces: &[(u8, u8, u8, u8)]) -> Vec<u8> {
        let mut body = Vec::new();
        for &(n, c, s, p) in ifaces {
            body.extend_from_slice(&[9, 4, n, 0, 0, c, s, p, 0]);
        }
        let total = u16::try_from(9 + body.len()).unwrap();
        let mut d = vec![9, 2, total as u8, (total >> 8) as u8, u8::try_from(ifaces.len()).unwrap(), 1, 0, 0x80, 50];
        d.extend(body);
        d
    }

    fn parse(vid: u16, pid: u16, ifaces: &[(u8, u8, u8, u8)]) -> Candidate {
        let bytes = config(ifaces);
        let cd = ConfigurationDescriptor::new(&bytes).expect("valid config");
        let interfaces = cd.interface_alt_settings().map(|i| (i.interface_number(), i.class(), i.subclass(), i.protocol())).collect();
        Candidate { vid, pid, interfaces }
    }

    fn pico() -> Candidate {
        // audio ctl/stream, HID, CDC, vendor config (0xFF/0x01), now-playing (0xFF/0x02/0x01)
        parse(VID, PID, &[(0, 1, 1, 0), (1, 1, 2, 0), (2, 3, 0, 0), (4, 0xFF, 0x01, 0x01), (6, 0xFF, 0x01, 0x00), (7, 0xFF, 0x02, 0x01)])
    }

    #[test]
    fn matches_np_interface_in_composite() {
        assert_eq!(select_device(&[pico()]), Ok((0, 7)));
    }

    #[test]
    fn debug_probe_lookalike_is_skipped() {
        // Same VID/PID, vendor interfaces but not the 0xFF/0x02/0x01 triple.
        let probe = parse(VID, PID, &[(0, 0xFF, 0x00, 0x00), (1, 0x02, 0x02, 0x00), (2, 0x0A, 0x00, 0x00)]);
        assert_eq!(select_device(std::slice::from_ref(&probe)), Err(TransportError::NoNowPlayingInterface));
        assert_eq!(select_device(&[probe, pico()]), Ok((1, 7)));
    }

    #[test]
    fn old_firmware_without_iface7() {
        let old = parse(VID, PID, &[(0, 1, 1, 0), (4, 0xFF, 0x01, 0x01), (6, 0xFF, 0x01, 0x00)]);
        assert_eq!(select_device(&[old]), Err(TransportError::NoNowPlayingInterface));
    }

    #[test]
    fn no_matching_vid_pid_is_not_present() {
        let other = parse(0x1234, 0x5678, &[(7, 0xFF, 0x02, 0x01)]);
        assert_eq!(select_device(&[other]), Err(TransportError::NotPresent));
        assert_eq!(select_device(&[]), Err(TransportError::NotPresent));
    }

    #[test]
    fn right_triple_on_wrong_vid_pid_is_ignored() {
        let other = parse(VID, 0x000A, &[(7, 0xFF, 0x02, 0x01)]);
        assert_eq!(select_device(&[other, pico()]), Ok((1, 7)));
    }

    #[test]
    fn multiple_devices_first_match_wins() {
        assert_eq!(select_device(&[pico(), pico()]), Ok((0, 7)));
    }

    #[test]
    fn interface_number_comes_from_descriptor() {
        let c = parse(VID, PID, &[(3, 0xFF, 0x02, 0x01)]);
        assert_eq!(select_device(&[c]), Ok((0, 3)));
    }

    #[test]
    fn triple_is_exact() {
        assert!(is_np_triple(0xFF, 2, 1));
        assert!(!is_np_triple(0xFF, 1, 1));
        assert!(!is_np_triple(0xFF, 2, 0));
        assert!(!is_np_triple(0x03, 2, 1));
    }
}
