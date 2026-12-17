//! Bonded phones for BLE control (bead `pico-link-l838.4`, design
//! `.planning/design/2026-12-15-ble-control.md` section 5). C owns the bonds and
//! the 60 s "Allow a phone" window (`BTstack`'s LE device DB, `ble_control.c`);
//! core mirrors what C pushes in [`super::Event::PhonesChanged`], encodes it as
//! the `GET_LIBRARY` phones tail, and asks for an allow window or a revoke
//! through [`super::Command`].
//!
//! Until C pushes the first event the state is `None` and the build is taken to
//! have no BLE control: no tail, no allow action, ops 28 and 29 refused.

use super::events::Command;
use super::ScreenId;
use crate::platform::Instant;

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
    /// Generation (1..=255) of the phone request waiting for a human on the
    /// dongle, `0` = none (bead `pico-link-l838.22.3`). One at a time.
    pub confirm_gen: u8,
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
        Self { window_open, confirm_gen: 0, phones }
    }

    /// The pending request generation C reported (`0` = none).
    #[must_use]
    pub fn with_confirm_gen(mut self, confirm_gen: u8) -> Self {
        self.confirm_gen = confirm_gen;
        self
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
/// `window_state` (`u8`, bit0 window open, bit1 a phone request is pending), `count` (`u8`), then `count` records
/// of `slot, flags, id_tail[2]`.
#[allow(clippy::cast_possible_truncation)] // <= LIBRARY_SNAPSHOT_MAX_LEN.
pub(crate) fn append_phones_tail(bytes: &mut alloc::vec::Vec<u8>, state: &PhonesState) {
    bytes.push(u8::from(state.window_open) | (u8::from(state.confirm_gen != 0) << 1));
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
        let old_gen = self.model.borrow().phones.as_ref().map_or(0, |p| p.confirm_gen);
        if old_gen != state.confirm_gen {
            self.on_phone_request_change(old_gen, state.confirm_gen);
            self.sync_phone_ask(state.confirm_gen);
        }
        if self.model.borrow().phones.as_ref() != Some(&state) {
            self.model.borrow_mut().phones = Some(state);
            self.mark_model_changed();
        }
    }

    /// The generation of the phone request waiting for a human on the dongle, if any.
    /// A screen board's modal (S3) is owned by this generation: it opens when it
    /// appears and closes when it clears.
    #[must_use]
    pub fn phone_confirm_pending(&self) -> Option<u8> {
        self.model.borrow().phones.as_ref().map(|p| p.confirm_gen).filter(|&g| g != 0)
    }

    /// Answers the pending phone request: accept lets it pair, otherwise it is
    /// declined and the phone dropped. At most one answer per request. Returns
    /// whether a command was queued (false: nothing pending, or already answered).
    pub fn answer_phone_request(&mut self, accept: bool) -> bool {
        let Some(gen) = self.phone_confirm_pending() else {
            return false;
        };
        if self.button.ask.answered {
            return false;
        }
        self.button.ask.answered = true;
        self.commands.borrow_mut().push_back(Command::PhoneConfirm { gen, accept });
        true
    }

    /// Keeps the Allow/Ignore modal in step with the pending generation (bead
    /// `pico-link-l838.22.5`): a request that ended, or was replaced, pops its modal
    /// silently from over whatever the stack grew since; a new one is pushed. The pushed
    /// screen is not the Home root, so the idle policy wakes the panel for it.
    fn sync_phone_ask(&mut self, new_gen: u8) {
        use super::screens::phone_ask;
        let now = Instant::from_micros(self.now_us);
        let open = (0..self.navigator.depth()).find(|&i| matches!(self.navigator.id_at(i), Some(ScreenId::PhoneAsk(_))));
        if let Some(index) = open {
            self.navigator.truncate_to(index.saturating_sub(1));
            // The screen underneath restarts its own arm dwell: a press meant for the
            // modal must not carry into it.
            self.navigator.wake_top(now);
        }
        if new_gen != 0 {
            let replaces = self.allowing_replaces_a_phone();
            self.phone_ask_answer.set(None);
            self.navigator.push(phone_ask::build_phone_ask_screen(new_gen, now, &self.phone_ask_answer, replaces));
        }
    }

    /// Turns the modal's answer into the command, and flashes "Phone allowed" after an
    /// accepted one. Called after every input batch.
    pub(super) fn drain_phone_answer(&mut self) {
        let Some(accept) = self.phone_ask_answer.take() else {
            return;
        };
        let now = Instant::from_micros(self.now_us);
        let replaces = self.allowing_replaces_a_phone();
        let sent = self.answer_phone_request(accept);
        self.navigator.wake_top(now);
        if sent && accept {
            self.phone_allowed_until_us = Some(self.now_us + super::screens::phone_ask::ALLOWED_HOLD.as_micros() as u64);
            self.navigator.push(super::screens::phone_ask::build_phone_allowed_screen(now, replaces));
        }
    }

    /// Pops the "Phone allowed" flash once due, when it is on top.
    pub(super) fn expire_phone_allowed(&mut self) {
        let due = self.phone_allowed_until_us.is_some_and(|t| self.now_us >= t);
        let top = self.navigator.depth().checked_sub(1).and_then(|i| self.navigator.id_at(i));
        if due && top == Some(ScreenId::PhoneAllowed) {
            self.phone_allowed_until_us = None;
            self.navigator.pop();
            self.navigator.wake_top(Instant::from_micros(self.now_us));
            self.dirty = true;
        }
    }

    /// Turns "Phone control" on or off from the Settings row: the model, and the command
    /// for C to persist and apply. Shared with [`App::request_phone_control`]'s shape.
    pub(crate) fn toggle_phone_control_row(model: &super::ModelHandle, commands: &alloc::rc::Rc<core::cell::RefCell<alloc::collections::VecDeque<Command>>>) {
        let on = {
            let mut m = model.borrow_mut();
            m.phone_control = !m.phone_control;
            m.phone_control
        };
        commands.borrow_mut().push_back(Command::SetPhoneControl { on });
    }

    /// Whether "Allow a phone" can be asked for now: BLE control is built. A full set of
    /// phones does not stop it: approving the next one replaces the phone used longest ago.
    #[must_use]
    pub fn can_allow_phone(&self) -> bool {
        self.model.borrow().phones.is_some()
    }

    /// Whether allowing a new phone now removes one (every phone slot is taken).
    fn allowing_replaces_a_phone(&self) -> bool {
        self.model.borrow().phones.as_ref().is_some_and(PhonesState::full)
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
        app.handle_event(Event::PhonesChanged { window_open, confirm_gen: 0, phones });
    }

    #[test]
    fn without_ble_control_ops_28_and_29_are_unknown() {
        let mut app = booted();
        assert_eq!(op(&mut app, 28, &[]), (2, 2), "UNKNOWN_OP");
        assert_eq!(op(&mut app, 29, &[0]), (2, 2));
        assert!(drain(&mut app).is_empty());
        assert!(!app.can_allow_phone());
    }

    #[test]
    fn allow_queues_one_command_and_is_not_refused_when_full() {
        let mut app = booted();
        report(&mut app, false, &[0]);
        assert_eq!(op(&mut app, 28, &[]), (1, 0));
        assert!(matches!(drain(&mut app).as_slice(), [Command::PhoneAllow]));
        report(&mut app, false, &[0, 1, 2, 3]);
        assert_eq!(op(&mut app, 28, &[]), (1, 0), "four phones: not refused, the approval replaces the oldest");
        assert!(matches!(drain(&mut app).as_slice(), [Command::PhoneAllow]));
        assert!(app.can_allow_phone());
    }

    /// Bead `pico-link-l838.22.18`: the Allow modal and the "Phone allowed" flash say a phone
    /// is removed exactly when every slot is taken.
    #[test]
    fn allowing_replaces_a_phone_only_when_every_slot_is_taken() {
        let mut app = booted();
        assert!(!app.allowing_replaces_a_phone(), "no BLE control");
        report(&mut app, false, &[0, 1, 2]);
        assert!(!app.allowing_replaces_a_phone());
        report(&mut app, false, &[0, 1, 2, 3]);
        assert!(app.allowing_replaces_a_phone());
        report(&mut app, false, &[0, 1, 3]);
        assert!(!app.allowing_replaces_a_phone(), "a phone was forgotten: a slot is free again");
    }

    /// Bead `pico-link-l838.22.4`: op 31 sets and queues once, an unchanged value
    /// queues nothing, a bad body is refused, no BLE control is `UNKNOWN_OP`, and
    /// op 28 is `NOT_READY` while Off (bonds untouched: op 29 still works).
    #[test]
    fn phone_control_op_31_gates_op_28_and_queues_one_command() {
        let mut app = booted();
        assert!(app.model().phone_control, "default On");
        assert_eq!(op(&mut app, 31, &[0]), (2, 2), "UNKNOWN_OP without BLE control");
        report(&mut app, false, &[1]);
        assert_eq!(op(&mut app, 31, &[1]), (1, 0));
        assert!(drain(&mut app).is_empty(), "unchanged: nothing queued");
        assert_eq!(op(&mut app, 31, &[2]), (2, crate::app::host_op::OpError::InvalidRequest as u8));
        assert_eq!(op(&mut app, 31, &[]), (2, crate::app::host_op::OpError::InvalidRequest as u8));
        assert_eq!(op(&mut app, 31, &[0]), (1, 0));
        assert!(!app.model().phone_control);
        assert!(matches!(drain(&mut app).as_slice(), [Command::SetPhoneControl { on: false }]));
        assert_eq!(op(&mut app, 28, &[]), (2, crate::app::host_op::OpError::NotReady as u8));
        assert!(drain(&mut app).is_empty());
        assert_eq!(op(&mut app, 29, &[1]), (1, 0), "forget still works while Off");
        assert_eq!(op(&mut app, 31, &[1]), (1, 0));
        assert!(matches!(drain(&mut app).as_slice(), [Command::PhoneForget { slot: 1 }, Command::SetPhoneControl { on: true }]));
        assert_eq!(op(&mut app, 28, &[]), (1, 0));
    }

    #[test]
    fn the_boot_load_seeds_phone_control_without_a_command() {
        let mut app = booted();
        app.handle_event(Event::PhoneControlLoaded { on: 0 });
        assert!(!app.model().phone_control);
        assert!(drain(&mut app).is_empty());
        app.handle_event(Event::PhoneControlLoaded { on: 1 });
        assert!(app.model().phone_control);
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
    fn button_action_8_is_reserved_and_decodes_as_none() {
        assert_eq!(ButtonAction::try_from_wire(8), Some(ButtonAction::None));
        assert_eq!(ButtonMap::try_from_wire([8, 1, 4]), Some(ButtonMap { single: ButtonAction::None, ..ButtonMap::from_wire([0, 1, 4]) }));
        assert_eq!(ButtonMap::from_wire([1, 8, 4]).double, ButtonAction::None);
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
