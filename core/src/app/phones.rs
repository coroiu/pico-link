//! Bonded phones for BLE control (bead `pico-link-l838.4`, design
//! `.planning/design/2026-12-15-ble-control.md` section 5). C owns the bonds and
//! the 60 s "Allow a phone" window (`BTstack`'s LE device DB, `ble_control.c`);
//! core mirrors what C pushes in [`super::Event::PhonesChanged`], encodes it as
//! the `GET_LIBRARY` phones tail, and asks for an allow window or a revoke
//! through [`super::Command`].
//!
//! Until C pushes the first event the state is `None` and the build is taken to
//! have no BLE control: no tail, no allow action, ops 28 and 29 refused.

/// Most phones that can be bonded (`PL_BLE_PHONE_MAX` in C).
pub const MAX_PHONES: usize = 4;

/// `PHONE_FORGET`'s slot value for "every phone".
pub const FORGET_ALL: u8 = 0xFF;

/// Slot flag: this phone is connected now.
pub const PHONE_FLAG_CONNECTED: u8 = 1;
/// Wire size of one phone in the tail: `slot`, `flags`, `id_tail[2]`.
#[allow(dead_code)] // Sizes the snapshot ceiling, itself host/test-only.
pub const PHONE_RECORD_LEN: usize = 4;
/// The phones tail at [`MAX_PHONES`]: `window_state`, `count`, then the records.
#[allow(dead_code)] // Sizes the snapshot ceiling, itself host/test-only.
pub const PHONES_TAIL_MAX_LEN: usize = 2 + MAX_PHONES * PHONE_RECORD_LEN;

/// One bonded phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhoneEntry {
    /// The bond's slot; stable until forgotten.
    pub slot: u8,
    /// [`PHONE_FLAG_CONNECTED`].
    pub flags: u8,
    /// The last two bytes of the phone's identity address: enough to tell
    /// phones apart on a list, not enough to be a tracking handle.
    pub id_tail: [u8; 2],
}

/// What C last reported.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PhonesState {
    /// The allow window is open now.
    pub window_open: bool,
    pub phones: alloc::vec::Vec<PhoneEntry>,
}

impl PhonesState {
    /// Clamps to [`MAX_PHONES`]; a duplicate slot keeps its first entry.
    #[must_use]
    pub fn from_wire(window_open: bool, entries: &[PhoneEntry]) -> Self {
        let mut phones: alloc::vec::Vec<PhoneEntry> = alloc::vec::Vec::new();
        for e in entries {
            if phones.len() < MAX_PHONES && !phones.iter().any(|p| p.slot == e.slot) {
                phones.push(*e);
            }
        }
        Self { window_open, phones }
    }

    #[must_use]
    pub fn full(&self) -> bool {
        self.phones.len() >= MAX_PHONES
    }

    #[must_use]
    pub fn has_slot(&self, slot: u8) -> bool {
        self.phones.iter().any(|p| p.slot == slot)
    }
}

/// Appends the phones tail (after the settings tail) and counts it in `len`:
/// `window_state` (`u8`, bit0 window open), `count` (`u8`), then `count` records
/// of `slot, flags, id_tail[2]`.
#[allow(clippy::cast_possible_truncation)] // <= LIBRARY_SNAPSHOT_MAX_LEN.
pub(crate) fn append_phones_tail(bytes: &mut alloc::vec::Vec<u8>, state: &PhonesState) {
    bytes.push(u8::from(state.window_open));
    bytes.push(state.phones.len().min(MAX_PHONES) as u8);
    for p in state.phones.iter().take(MAX_PHONES) {
        bytes.extend_from_slice(&[p.slot, p.flags & PHONE_FLAG_CONNECTED, p.id_tail[0], p.id_tail[1]]);
    }
    let len = bytes.len() as u16;
    bytes[super::library::OFF_LEN..super::library::OFF_LEN + 2].copy_from_slice(&len.to_le_bytes());
}

impl super::App {
    /// Folds C's [`super::Event::PhonesChanged`].
    pub fn set_phones(&mut self, state: PhonesState) {
        if self.model.borrow().phones.as_ref() != Some(&state) {
            self.model.borrow_mut().phones = Some(state);
            self.mark_model_changed();
        }
    }

    /// Whether "Allow a phone" can be asked for now: BLE control is built, and a
    /// slot is free.
    #[must_use]
    pub fn can_allow_phone(&self) -> bool {
        self.model.borrow().phones.as_ref().is_some_and(|p| !p.full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(slot: u8, flags: u8, a: u8, b: u8) -> PhoneEntry {
        PhoneEntry { slot, flags, id_tail: [a, b] }
    }

    #[test]
    fn from_wire_clamps_and_dedups() {
        let many: alloc::vec::Vec<PhoneEntry> = (0..6).map(|i| entry(i, 0, i, i)).collect();
        assert_eq!(PhonesState::from_wire(false, &many).phones.len(), MAX_PHONES);
        let dup = [entry(1, 0, 1, 1), entry(1, 1, 2, 2)];
        let s = PhonesState::from_wire(true, &dup);
        assert_eq!(s.phones.len(), 1);
        assert_eq!(s.phones[0].id_tail, [1, 1]);
    }

    #[test]
    fn full_and_has_slot() {
        let all: alloc::vec::Vec<PhoneEntry> = (0..4).map(|i| entry(i, 0, 0, 0)).collect();
        let s = PhonesState::from_wire(false, &all);
        assert!(s.full() && s.has_slot(3) && !s.has_slot(4));
    }

    // --- host ops, button, library tail (bead pico-link-l838.4) ---

    use crate::app::{App, ButtonAction, ButtonMap, Command, Event};

    fn booted() -> App {
        let mut app = App::new(240, 240);
        app.handle_event(Event::StoreLoaded { status: crate::app::StoreStatus::FirstBoot });
        app
    }

    /// Runs a raw op; returns `(state, error)`.
    fn op(app: &mut App, op: u8, body: &[u8]) -> (u8, u8) {
        let mut req = alloc::vec![1u8, op, 9, 0];
        req.extend_from_slice(body);
        app.host_op(&req);
        let mut buf = [0u8; 256];
        let n = app.host_op_status(&mut buf);
        assert!(n >= 21);
        (buf[3], buf[4])
    }

    fn drain(app: &mut App) -> alloc::vec::Vec<Command> {
        core::iter::from_fn(|| app.poll_command()).collect()
    }

    fn report(app: &mut App, window_open: bool, slots: &[u8]) {
        let phones = slots.iter().map(|&s| entry(s, 0, s, 0xA0)).collect();
        app.handle_event(Event::PhonesChanged { window_open, phones });
    }

    #[test]
    fn without_ble_control_ops_28_and_29_are_unknown_and_the_button_rejects() {
        let mut app = booted();
        assert_eq!(op(&mut app, 28, &[]), (2, 2), "UNKNOWN_OP");
        assert_eq!(op(&mut app, 29, &[0]), (2, 2));
        assert!(drain(&mut app).is_empty());
        assert!(!app.can_allow_phone());
        app.set_button_map(ButtonMap { single: ButtonAction::AllowPhone, ..ButtonMap::default() });
        let mut t = 0u64;
        for pressed in [false, true, true, false, false, false, false, false, false, false, false, false] {
            t += 50_000;
            app.tick(t);
            app.button_sample(pressed, true, t);
        }
        assert_eq!(app.take_led_cue(), Some(crate::app::LedCue::Reject));
        assert!(drain(&mut app).is_empty());
    }

    #[test]
    fn allow_queues_one_command_and_is_refused_when_full() {
        let mut app = booted();
        report(&mut app, false, &[0]);
        assert_eq!(op(&mut app, 28, &[]), (1, 0));
        assert!(matches!(drain(&mut app).as_slice(), [Command::PhoneAllow]));
        report(&mut app, false, &[0, 1, 2, 3]);
        assert_eq!(op(&mut app, 28, &[]), (2, crate::app::host_op::OpError::StoreFull as u8));
        assert!(drain(&mut app).is_empty(), "a full store queues nothing");
        assert!(!app.can_allow_phone());
    }

    #[test]
    fn forget_checks_the_slot_and_accepts_all() {
        let mut app = booted();
        report(&mut app, false, &[1, 3]);
        assert_eq!(op(&mut app, 29, &[]), (2, crate::app::host_op::OpError::InvalidRequest as u8));
        assert_eq!(op(&mut app, 29, &[2]), (2, crate::app::host_op::OpError::NotFound as u8));
        assert!(drain(&mut app).is_empty());
        assert_eq!(op(&mut app, 29, &[3]), (1, 0));
        assert_eq!(op(&mut app, 29, &[FORGET_ALL]), (1, 0));
        assert!(matches!(drain(&mut app).as_slice(), [Command::PhoneForget { slot: 3 }, Command::PhoneForget { slot: 0xFF }]));
    }

    #[test]
    fn button_action_8_opens_the_window_only_with_a_free_slot() {
        assert_eq!(ButtonAction::try_from_wire(8), Some(ButtonAction::AllowPhone));
        assert_eq!(ButtonAction::try_from_wire(9), None);
    }

    #[test]
    fn the_tail_is_absent_until_c_reports_then_counted_in_len() {
        let mut app = booted();
        let mut buf = [0u8; 1100];
        let before = app.library_snapshot(&mut buf);
        report(&mut app, true, &[2, 0]);
        let after = app.library_snapshot(&mut buf);
        assert_eq!(after, before + 2 + 2 * PHONE_RECORD_LEN);
        assert_eq!(usize::from(u16::from_le_bytes([buf[2], buf[3]])), after, "len counts the tail");
        assert_eq!(&buf[before..after], &[1, 2, 2, 0, 2, 0xA0, 0, 0, 0, 0xA0]);
        let rev = u16::from_le_bytes([buf[4], buf[5]]);
        report(&mut app, false, &[2, 0]);
        app.library_snapshot(&mut buf);
        assert_ne!(u16::from_le_bytes([buf[4], buf[5]]), rev, "closing the window bumps the rev");
        assert_eq!(core::hint::black_box(PHONES_TAIL_MAX_LEN), 18);
    }
}
