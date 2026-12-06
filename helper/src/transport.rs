//! Device transport over iface 7 (EP0 class requests, recipient INTERFACE).
//!
//! The device side of iface 7 does not exist yet (bead .19), so [`UsbTransport`]
//! is UNTESTED against hardware: it is deliberately thin and only encodes the
//! request table from the protocol doc sec 3.

use rusb::UsbContext;
use std::time::Duration;

pub const NP_INTERFACE: u8 = 7;
pub const REQ_GET_STATUS: u8 = 0x01;
pub const REQ_PUT: u8 = 0x02;
pub const REQ_ART_CHUNK: u8 = 0x03;
pub const VID: u16 = 0x2E8A;
pub const PID: u16 = 0x000C;
/// bmRequestType: class, recipient interface, device-to-host / host-to-device.
const RT_IN: u8 = 0xA1;
const RT_OUT: u8 = 0x21;
const TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// No device (or no iface 7: old firmware) -- idle and retry.
    NotFound,
    /// Device NAK/STALLed the request (rejected input or old firmware).
    Stall,
    /// Device went away; reconnect.
    Disconnected,
    Io(String),
}

pub trait Transport {
    /// `NP_GET_STATUS`: the raw snapshot bytes.
    fn get_status(&mut self) -> Result<Vec<u8>, TransportError>;
    /// `NP_PUT`: one encoded message (4..=512 B).
    fn put(&mut self, msg: &[u8]) -> Result<(), TransportError>;
    /// `NP_ART_CHUNK` with `wValue` = chunk index.
    fn art_chunk(&mut self, index: u16, data: &[u8]) -> Result<(), TransportError>;
}

pub struct UsbTransport {
    handle: rusb::DeviceHandle<rusb::Context>,
}

impl UsbTransport {
    /// Find the device by VID/PID, claim iface 7.
    pub fn open() -> Result<Self, TransportError> {
        let ctx = rusb::Context::new().map_err(map_err)?;
        let handle = ctx.open_device_with_vid_pid(VID, PID).ok_or(TransportError::NotFound)?;
        handle.claim_interface(NP_INTERFACE).map_err(|e| match e {
            rusb::Error::NotFound => TransportError::NotFound,
            e => map_err(e),
        })?;
        Ok(Self { handle })
    }
}

fn map_err(e: rusb::Error) -> TransportError {
    match e {
        rusb::Error::Pipe => TransportError::Stall,
        rusb::Error::NoDevice | rusb::Error::Io => TransportError::Disconnected,
        rusb::Error::NotFound => TransportError::NotFound,
        e => TransportError::Io(e.to_string()),
    }
}

impl Transport for UsbTransport {
    fn get_status(&mut self) -> Result<Vec<u8>, TransportError> {
        let mut buf = [0u8; 128];
        let n = self.handle.read_control(RT_IN, REQ_GET_STATUS, 0, u16::from(NP_INTERFACE), &mut buf, TIMEOUT).map_err(map_err)?;
        Ok(buf[..n].to_vec())
    }
    fn put(&mut self, msg: &[u8]) -> Result<(), TransportError> {
        self.handle.write_control(RT_OUT, REQ_PUT, 0, u16::from(NP_INTERFACE), msg, TIMEOUT).map(|_| ()).map_err(map_err)
    }
    fn art_chunk(&mut self, index: u16, data: &[u8]) -> Result<(), TransportError> {
        self.handle.write_control(RT_OUT, REQ_ART_CHUNK, index, u16::from(NP_INTERFACE), data, TIMEOUT).map(|_| ()).map_err(map_err)
    }
}

/// Open with retry policy for the main loop: returns `None` while the device
/// is absent / has no iface 7 (the caller waits 10 s, protocol sec 3).
#[must_use]
pub fn try_open() -> Option<UsbTransport> {
    UsbTransport::open().ok()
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
