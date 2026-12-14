//! Pico Link host helper core: protocol encoders, image pipeline, transport,
//! source adapter interface and the sync engine. The helper is optional; the
//! device never needs it (ADR 2026-12-06).

pub mod autostart;
pub mod bg;
pub mod dryrun;
pub mod imaging;
pub mod lock;
pub mod macos;
pub mod proto;
pub mod source;
pub mod status;
pub mod sync;
pub mod text;
pub mod transport;
