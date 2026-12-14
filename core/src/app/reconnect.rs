//! Auto-reconnect retry policy (bead `pico-link-sqht`).
//!
//! The boot auto-reconnect ([`App::on_store_loaded`]) used to be fire-and-
//! forget: after an abrupt reboot while connected, the headphones still
//! believe the old link is up and do not page-scan, so the one boot
//! `Connect` ends in a page timeout (HCI 0x04) and nothing ever retried.
//! Two bounded, core-owned behaviours close that:
//!
//! 1. **Outbound retry.** A retryable [`Event::ConnectFailed`] for an
//!    [`ConnectInitiator::AutoReconnect`] attempt schedules another one
//!    after a backoff ([`retry_delay_us`]), until [`BUDGET_US`] has elapsed
//!    since the chase began.
//! 2. **Inbound follow-up.** [`Event::RemoteLinkUp`] (a remembered device's
//!    ACL came up) with no A2DP link within [`INBOUND_GRACE_US`] makes us
//!    initiate the connect ourselves -- observed: the headphones page us,
//!    open L2CAP PSM 1, then drop (reason 0x13) with no A2DP following.
//!
//! The policy is pure state + the shared clock (`App::tick`'s `now_us`); it
//! never touches a platform. It gives up (drops its state) the moment
//! anything the user did makes it stale -- see [`App::poll_auto_reconnect`].

use super::events::ConnectFailureReason;
use super::model::{ConnectInitiator, LinkState};
use super::radio_actions;
use super::{App, DeviceAddr};

/// Total time the chase may run, measured from when it began.
pub(crate) const BUDGET_US: u64 = 120_000_000;
/// How long an inbound remembered-device ACL gets to produce an A2DP link
/// by itself before we page back.
pub(crate) const INBOUND_GRACE_US: u64 = 5_000_000;

/// Backoff before retry number `tries` (0-based, the delay after the
/// `tries+1`-th failure): 5s, 5s, 10s, then 15s thereafter.
pub(crate) fn retry_delay_us(tries: u8) -> u64 {
    match tries {
        0 | 1 => 5_000_000,
        2 => 10_000_000,
        _ => 15_000_000,
    }
}

/// The chase state. `target == None` means the policy is idle.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct AutoReconnect {
    target: Option<DeviceAddr>,
    started_us: u64,
    tries: u8,
    /// When the next action (a retry, or the inbound page-back) is due.
    due_us: Option<u64>,
    /// `BtModel::last_outcome`'s `seq` when `due_us` was armed. If it has
    /// moved by the time the deadline arrives, something else concluded a
    /// connect in between (the user acted) and the chase is stale.
    baseline: Option<u16>,
}

impl AutoReconnect {
    pub(crate) fn begin(&mut self, addr: DeviceAddr, now_us: u64) {
        *self = Self { target: Some(addr), started_us: now_us, ..Self::default() };
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    pub(crate) fn target(&self) -> Option<DeviceAddr> {
        self.target
    }

    #[cfg(test)]
    pub(crate) fn due_us(&self) -> Option<u64> {
        self.due_us
    }
}

impl App {
    /// Called from [`App::record_connect_failure`] once an
    /// [`ConnectInitiator::AutoReconnect`] attempt's failure has been
    /// concluded. Schedules a retry for a retryable reason while the budget
    /// lasts, otherwise ends the chase.
    pub(super) fn auto_reconnect_attempt_failed(&mut self, addr: DeviceAddr, reason: ConnectFailureReason, outcome_seq: u16) {
        let now = self.now_us;
        let st = &mut self.auto_reconnect;
        if st.target != Some(addr) || !reason.retryable() {
            st.clear();
            return;
        }
        let due = now.saturating_add(retry_delay_us(st.tries));
        if due.saturating_sub(st.started_us) > BUDGET_US {
            st.clear();
            return;
        }
        st.tries = st.tries.saturating_add(1);
        st.due_us = Some(due);
        st.baseline = Some(outcome_seq);
    }

    /// Folds [`Event::RemoteLinkUp`]: a paired device's ACL came up. If no
    /// connect is running and no link is up, arm the page-back timer.
    pub(super) fn on_remote_link_up(&mut self, addr: DeviceAddr) {
        if self.auto_reconnect.due_us.is_some() {
            return; // a retry is already scheduled; do not disturb it
        }
        let baseline = {
            let model = self.model.borrow();
            let idle = model.link_state == LinkState::Idle
                && model.connected_addr.is_none()
                && model.attempt.is_none()
                && !model.connecting
                && !model.discovering;
            if !idle || !model.paired.iter().any(|d| d.addr == addr) {
                return;
            }
            model.last_outcome.map(|o| o.seq)
        };
        let now = self.now_us;
        self.auto_reconnect.begin(addr, now);
        self.auto_reconnect.due_us = Some(now.saturating_add(INBOUND_GRACE_US));
        self.auto_reconnect.baseline = baseline;
    }

    /// Fires a due retry / page-back. Called from [`App::tick`]. Drops the
    /// chase instead if it is stale: a link is up, a connect or scan is in
    /// flight, the device was forgotten, or another connect concluded since
    /// the deadline was armed (the user took over).
    pub(super) fn poll_auto_reconnect(&mut self) {
        let AutoReconnect { target: Some(addr), due_us: Some(due), baseline, .. } = self.auto_reconnect else {
            return;
        };
        if self.now_us < due {
            return;
        }
        let name = {
            let model = self.model.borrow();
            let live = model.link_state == LinkState::Idle
                && model.connected_addr.is_none()
                && model.attempt.is_none()
                && !model.connecting
                && !model.discovering
                && model.last_outcome.map(|o| o.seq) == baseline;
            if live {
                // A target that turned keyless since the chase began
                // (`Rejected` is retryable, but a device with no key can
                // only authenticate in pairing mode) ends the chase.
                model.paired.iter().find(|d| d.addr == addr && d.bonded).map(|d| d.name.clone())
            } else {
                None
            }
        };
        self.auto_reconnect.due_us = None;
        self.auto_reconnect.baseline = None;
        let Some(name) = name else {
            self.auto_reconnect.clear();
            return;
        };
        radio_actions::connect(&self.model, &self.commands, addr, super::truncate_device_name(&name), ConnectInitiator::AutoReconnect);
        self.mark_model_changed();
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::super::events::{Command, ConnectFailureReason, Event, StoreStatus};
    use super::super::model::{ConnectInitiator, LinkState};
    use super::super::{App, PairedDevice};
    use super::*;
    use crate::input::NavIntent;

    const A: DeviceAddr = [1, 2, 3, 4, 5, 6];
    const B: DeviceAddr = [9, 9, 9, 9, 9, 9];
    const S: u64 = 1_000_000;

    fn app_with_paired() -> App {
        let mut app = App::new(240, 240);
        app.tick(0);
        for (addr, name, mru) in [(A, "Headphones", 2), (B, "Other", 1)] {
            app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name: name.into(), mru_seq: mru, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true }));
        }
        app
    }

    /// Boots: StoreLoaded -> the boot connect, drained; returns its seq.
    fn boot(app: &mut App) -> u16 {
        app.handle_event(Event::StoreLoaded { status: StoreStatus::Loaded });
        let seq = app.model().attempt.expect("boot attempt").seq;
        assert!(matches!(app.poll_command(), Some(Command::Connect { addr: A, .. })));
        seq
    }

    fn fail(app: &mut App, seq: u16, reason: ConnectFailureReason) {
        app.handle_event(Event::ConnectFailed { addr: A, reason, seq });
    }

    #[test]
    fn page_timeout_on_boot_connect_retries_after_five_seconds() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        app.tick(2 * S);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        assert_eq!(app.auto_reconnect.due_us(), Some(7 * S));
        app.tick(6 * S);
        assert!(app.poll_command().is_none(), "not due yet");
        app.tick(7 * S);
        let Some(Command::Connect { addr, name, seq: s2 }) = app.poll_command() else { panic!("retry Connect expected") };
        assert_eq!((addr, name.as_str()), (A, "Headphones"));
        assert_ne!(s2, seq);
        assert_eq!(app.model().attempt.unwrap().initiator, ConnectInitiator::AutoReconnect);
    }

    #[test]
    fn backoff_grows_and_chase_ends_at_the_budget() {
        let mut app = app_with_paired();
        let mut seq = boot(&mut app);
        let mut now = 0;
        let mut fires = 0;
        loop {
            now += 2 * S; // each attempt takes ~2s to fail
            app.tick(now);
            fail(&mut app, seq, ConnectFailureReason::Timeout);
            let Some(due) = app.auto_reconnect.due_us() else { break };
            now = due;
            app.tick(now);
            let Some(Command::Connect { seq: s, .. }) = app.poll_command() else { panic!("retry expected at {now}") };
            seq = s;
            fires += 1;
            assert!(fires < 50);
        }
        assert!(app.auto_reconnect.target().is_none());
        assert!((6..=12).contains(&fires), "fires = {fires}");
        assert!(now <= BUDGET_US + 20 * S, "now = {now}");
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn non_retryable_failure_ends_the_chase() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::NoA2dpSink);
        assert!(app.auto_reconnect.target().is_none());
        app.tick(60 * S);
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn success_cancels_a_pending_retry() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        // Headphones page us and A2DP comes up before the retry is due.
        app.handle_event(Event::LinkStateChanged(LinkState::Connected));
        app.tick(30 * S);
        assert!(app.poll_command().is_none());
        assert!(app.auto_reconnect.target().is_none());
    }

    #[test]
    fn connect_succeeded_clears_the_chase() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        app.tick(7 * S);
        let Some(Command::Connect { seq: s2, .. }) = app.poll_command() else { panic!() };
        app.handle_event(Event::ConnectSucceeded { addr: A, degraded: false, seq: s2 });
        assert!(app.auto_reconnect.target().is_none());
    }

    #[test]
    fn a_user_connect_in_the_backoff_window_wins() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        // User connects to B; it fails too (a non-auto attempt).
        radio_actions::connect(&app.model, &app.commands, B, "Other".into(), ConnectInitiator::Device);
        let user_seq = app.model().attempt.unwrap().seq;
        let _ = app.poll_command();
        app.handle_event(Event::ConnectFailed { addr: B, reason: ConnectFailureReason::Timeout, seq: user_seq });
        app.tick(30 * S);
        assert!(app.poll_command().is_none(), "stale chase must not fire");
        assert!(app.auto_reconnect.target().is_none());
    }

    #[test]
    fn a_scan_in_the_backoff_window_wins() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        app.handle_event(Event::DiscoveryStateChanged { scanning: true });
        app.tick(30 * S);
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn forgetting_the_device_stops_the_chase() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        app.handle_event(Event::PairedDeviceForgotten { addr: A });
        app.tick(30 * S);
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn cancelling_the_boot_connect_ends_the_chase() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        radio_actions::cancel_connect(&app.model, &app.commands, A);
        let _ = app.poll_command();
        // A late failure echo of the cancelled attempt is stale (seq gone).
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        app.tick(30 * S);
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn inbound_acl_without_a2dp_pages_back_after_the_grace() {
        let mut app = app_with_paired();
        app.tick(10 * S);
        app.handle_event(Event::RemoteLinkUp { addr: A });
        app.tick(14 * S);
        assert!(app.poll_command().is_none());
        app.tick(15 * S);
        let Some(Command::Connect { addr, .. }) = app.poll_command() else { panic!("page-back Connect expected") };
        assert_eq!(addr, A);
        assert_eq!(app.model().attempt.unwrap().initiator, ConnectInitiator::AutoReconnect);
    }

    #[test]
    fn inbound_acl_followed_by_a2dp_does_nothing() {
        let mut app = app_with_paired();
        app.handle_event(Event::RemoteLinkUp { addr: A });
        app.tick(S);
        app.handle_event(Event::LinkStateChanged(LinkState::Connected));
        app.tick(20 * S);
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn inbound_from_an_unpaired_device_is_ignored() {
        let mut app = app_with_paired();
        app.handle_event(Event::RemoteLinkUp { addr: [7; 6] });
        app.tick(20 * S);
        assert!(app.poll_command().is_none());
        assert!(app.auto_reconnect.target().is_none());
    }

    #[test]
    fn our_own_outbound_acl_does_not_arm_the_page_back() {
        let mut app = app_with_paired();
        let _ = boot(&mut app);
        app.handle_event(Event::RemoteLinkUp { addr: A }); // our own CONNECTION_COMPLETE
        assert!(app.auto_reconnect.due_us().is_none());
    }

    #[test]
    fn a_failed_page_back_keeps_retrying() {
        let mut app = app_with_paired();
        app.tick(0);
        app.handle_event(Event::RemoteLinkUp { addr: A });
        app.tick(5 * S);
        let Some(Command::Connect { seq, .. }) = app.poll_command() else { panic!() };
        app.tick(7 * S);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        app.tick(12 * S);
        assert!(matches!(app.poll_command(), Some(Command::Connect { addr: A, .. })));
    }

    #[test]
    fn input_is_irrelevant_to_the_policy() {
        // Smoke: navigating while a retry is pending does not panic or fire early.
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::Timeout);
        app.handle_input(vec![NavIntent::Down]);
        app.tick(S);
        assert!(app.poll_command().is_none());
    }

    fn make_keyless(app: &mut App, addr: DeviceAddr, mru: u32) {
        app.handle_event(Event::PairedDeviceUpserted(PairedDevice { addr, name: "Keyless".into(), mru_seq: mru, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: false }));
    }

    #[test]
    fn boot_reconnects_to_the_most_recent_bonded_device_not_a_newer_keyless_one() {
        let mut app = app_with_paired(); // A mru 2, B mru 1, both bonded
        make_keyless(&mut app, [7; 6], 99);
        app.handle_event(Event::StoreLoaded { status: StoreStatus::Loaded });
        assert!(matches!(app.poll_command(), Some(Command::Connect { addr: A, .. })), "must skip the keyless mru 99 entry");
        assert!(app.poll_command().is_none());
    }

    #[test]
    fn boot_pages_nothing_when_every_device_is_keyless() {
        let mut app = App::new(240, 240);
        app.tick(0);
        make_keyless(&mut app, A, 5);
        app.handle_event(Event::StoreLoaded { status: StoreStatus::Loaded });
        assert!(app.poll_command().is_none());
        assert!(app.model().attempt.is_none());
        assert!(app.auto_reconnect.target().is_none());
        assert!(app.model().last_outcome.is_none(), "no attempt, so no fault entry");
    }

    #[test]
    fn chase_stops_when_its_target_turns_keyless() {
        let mut app = app_with_paired();
        let seq = boot(&mut app);
        fail(&mut app, seq, ConnectFailureReason::Rejected);
        assert!(app.auto_reconnect.due_us().is_some(), "Rejected is retryable, a retry is scheduled");
        // C re-pushes the upsert with the key gone.
        make_keyless(&mut app, A, 2);
        app.tick(30 * S);
        assert!(app.poll_command().is_none(), "no retry may page a keyless device");
        assert!(app.auto_reconnect.target().is_none());
    }
}
