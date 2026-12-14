//! The pairing wizard: one screen at navigator depth 2 whose *content*
//! advances through six phases (design section 9 / bead pico-link-znb.7 /
//! E5). Phases replace, they never push -- this module never touches
//! `Navigator::push`/`pop` for a phase transition, only for entering (from
//! the devices screen, see `crate::app::build_devices_screen`) and leaving
//! (B, handled generically by `Navigator::dispatch`'s `NavIntent::Back`
//! arm -- see that function's doc comment for why forwarding to this
//! widget first is safe) the wizard as a whole. That is what keeps the
//! stack at depth <= 2, which is what makes `B, B` a reliable escape from
//! anywhere in the flow.
//!
//! # Why phase transitions need no screen replacement
//!
//! [`PairingWizardView`] is constructed once (when the wizard is pushed)
//! and never rebuilt or swapped for the lifetime of the wizard being open.
//! Its phase lives in a shared `Rc<RefCell<WizardPhase>>` -- see
//! `App::wizard_phase`'s doc comment -- that both this widget (on local,
//! input-driven transitions: pressing A/X) and `App` (on C-event-driven
//! transitions: a connect sub-step changing, a retry, an outcome) mutate
//! directly. Because [`Widget::render`] reads through that same `Rc` fresh
//! on every call rather than a cached snapshot, either side's write is
//! picked up on the very next frame with no `Navigator` operation
//! involved at all. The one exception is the phase-2 scan list, which
//! *does* need its `VerticalList` rebuilt when `BtModel::discovered`
//! changes shape -- handled internally by
//! [`PairingWizardView::sync_list`], not by replacing the `Screen`.
//!
//! As of bead `pico-link-bgnd` M4, phase 2's scan list reads
//! `BtModel::discovered` straight off the live [`crate::app::ModelHandle`]
//! this widget holds -- there is no more `App::wizard_devices` mirror to
//! keep in lockstep (design §6/§7 M4: "wizard reads discovered through the
//! handle; delete `wizard_devices`").

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::convert::Infallible;

use embedded_graphics::prelude::{Point, Size};
use embedded_graphics::primitives::Rectangle;

use crate::app::{
    cancel_connect, cancel_scan, connect, scan_list_view, signal_bar_level, start_scan, truncate_device_name, Command, ConnectFailureReason, ConnectInitiator,
    ConnectStep,
    DeviceEntry, ModelHandle, ScanOwner, ScreenId, WizardPhase, MAX_SCAN_LIST_ITEMS,
};
use crate::input::NavIntent;

use super::canvas::Canvas;
use super::chrome;
use super::ctx::RenderCtx;
use super::list::{ListItem, ListItemKey, VerticalList};
use super::message::{controller_down_message, MessageView};
use super::paint_key::{PaintKey, PaintPlan};
use super::rail::ButtonLabel;
use super::paint::Paint;
use super::screen::Screen;
use super::text::{face, Anchor, Role};
use super::theme::ink::{self, Ink};
use super::theme::Tone;
use super::widget::{Action, ChromeContribution, FocusEvent, Verb, Widget};

/// The wizard screen's fixed title -- also doubles as this crate's only
/// (pragmatic, not general) way to tell "is the top of the navigator
/// stack the wizard" apart from any other pushed screen, since nothing
/// else in this crate pushes a second screen today. See any call site
/// that compares against it for the caveat.
pub const WIZARD_TITLE: &str = "Pair headphones";

/// Builds the wizard screen at whatever phase `phase` currently holds
/// (typically [`WizardPhase::Scanning`], since `build_devices_screen`
/// resets it right before pushing this and queues `Command::StartScan` in
/// the same step -- pico-link-4vb.2 removed the old instructions phase 1)
/// -- see the module doc for why no further rebuild is needed as the
/// phase advances.
#[must_use]
pub fn build_wizard_screen(phase: Rc<RefCell<WizardPhase>>, model: ModelHandle, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    build_wizard_screen_titled(WIZARD_TITLE, phase, model, commands)
}

/// [`build_wizard_screen`] with a caller-chosen title -- the re-pair flow
/// (bead `pico-link-vu67.3`) titles the wizard with the device's label
/// instead of the generic [`WIZARD_TITLE`].
#[must_use]
pub fn build_wizard_screen_titled(
    title: impl Into<String>,
    phase: Rc<RefCell<WizardPhase>>,
    model: ModelHandle,
    commands: Rc<RefCell<VecDeque<Command>>>,
) -> Screen {
    let view = PairingWizardView::new(phase, model, commands);
    Screen::new(title, vec![Box::new(view)]).with_id(ScreenId::PairingWizard)
}

// Phase 2's 4-bar signal glyph (design section 9 rule 4: "signal as a
// 4-bar glyph here, dBm only in detail"; section 14 F10: "unconditional
// for the scan list") is [`signal_bar_level`], moved to
// `crate::app::model` (bead `pico-link-jyhk.27`) so `GET_RADIO`'s scan
// records use the exact same bar thresholds -- see that function's doc
// comment for the rest of this history.

/// The two lines for one of the named failure causes: what happened, then
/// what to do about it.
///
/// `repair`: the attempt started against a keyless record
/// ([`crate::app::BtModel::repair_attempt`]), where the likely remedy for a
/// timeout or refusal is pairing mode, not a stale key on the headphones.
/// `step` is where the attempt stopped, if C reported one.
fn failure_text(reason: ConnectFailureReason, repair: bool, step: Option<ConnectStep>) -> (&'static str, &'static str) {
    match reason {
        ConnectFailureReason::Timeout if repair => ("The headphones did not respond.", "Check they are on and in pairing mode."),
        ConnectFailureReason::Timeout => ("The headphones did not respond.", "Check they are on and in range."),
        ConnectFailureReason::Rejected if step == Some(ConnectStep::SettingUpAudio) => {
            ("The headphones refused the audio link.", "Put them back in pairing mode and try again.")
        }
        ConnectFailureReason::Rejected if repair => ("The headphones refused to pair.", "Put them in pairing mode first."),
        ConnectFailureReason::Rejected => ("The headphones refused to pair.", "Remove Pico Link from their paired list."),
        ConnectFailureReason::NoA2dpSink => ("This device can't play audio.", "Pick a pair of headphones or a speaker."),
        ConnectFailureReason::NeedsPin => ("These headphones need a PIN.", "Pico Link can't enter a PIN code."),
        ConnectFailureReason::RadioError => ("Bluetooth reported an error.", "Try again."),
    }
}

/// Refresh cadence for phase 4's elapsed-time readout -- see
/// [`PairingWizardView::redraw_after`]. Coarse on purpose: the readout
/// itself only has one-second resolution, so anything finer would just be
/// extra renders of pixels that didn't change. `pub(crate)` so the
/// pico-link-vxc freshness-invariant table test (`crate::app`'s test
/// module) can assert against the real value instead of duplicating it.
pub(crate) const ELAPSED_REDRAW_INTERVAL: core::time::Duration = core::time::Duration::from_millis(250);

// Connection-progress layout (`.planning/design/2026-12-08-field-impl.md`
// section 7, mocks `a_connect`/`a_failed`). Baselines are panel rows.
const NAME_Y: i32 = 82;
const STEPPER_Y: i32 = 112;
const STEPPER_H: u32 = 4;
const STEPPER_GAP: i32 = 6;
const STEPPER_INSET: i32 = 34;
const STEP_LABEL_Y: i32 = 134;
const STATUS_Y: i32 = 172;
const STATUS_PITCH: i32 = 17;
const DETAIL_PITCH: i32 = 16;
const ELAPSED_Y: i32 = 214;
/// Side margin of the centred text.
const TEXT_MARGIN: u32 = 8;
/// The mock's opacities for the status line and the failure's two lines.
const STATUS_ALPHA: u8 = ink::percent(70);
const CAUSE_ALPHA: u8 = ink::percent(85);
const REMEDY_ALPHA: u8 = ink::percent(55);

/// The stepper's captions, in [`ConnectStep::all`] order.
const STEP_NAMES: [&str; 4] = ["Link", "Pair", "Audio", "Codec"];

/// Where the stepper stands.
#[derive(Clone, Copy)]
enum Progress {
    /// Nothing reached yet.
    Waiting,
    At(usize),
    FailedAt(usize),
    Done,
}

/// `step`'s segment. [`ConnectStep::Disconnecting`] comes before the first.
fn step_index(step: ConnectStep) -> Option<usize> {
    ConnectStep::all().iter().position(|&s| s == step)
}

/// One centred, wrapped block of text. Returns the baseline after it.
fn draw_block(target: &mut Canvas<'_>, area: Rectangle, role: Role, text: &str, y: i32, pitch: i32, color: Ink) -> i32 {
    let font = face(role);
    let center_x = area.top_left.x + area.size.width as i32 / 2;
    let mut y = y;
    for line in font.wrap(text, area.size.width.saturating_sub(2 * TEXT_MARGIN), 2) {
        font.draw(target, &line, Point::new(center_x, y), Anchor::CenterBaseline, color);
        y += pitch;
    }
    y
}

/// The device name over the four-segment stepper.
fn draw_progress(target: &mut Canvas<'_>, area: Rectangle, name: &str, progress: Progress) {
    // `area` starts under the status line.
    let top = area.top_left.y - chrome::TITLE_BAR_HEIGHT as i32;
    let width = area.size.width as i32;

    let font = face(Role::Display);
    let name = font.ellipsize(name, area.size.width.saturating_sub(2 * TEXT_MARGIN));
    let center = Point::new(area.top_left.x + width / 2, top + NAME_Y);
    font.draw(target, &name, center, Anchor::CenterBaseline, ink::text(ink::PRIMARY));

    let segment = (width - 2 * STEPPER_INSET - 3 * STEPPER_GAP) / 4;
    let accent = target.accent();
    for (index, caption) in STEP_NAMES.iter().enumerate() {
        let x = area.top_left.x + STEPPER_INSET + index as i32 * (segment + STEPPER_GAP);
        let (bar, label) = match progress {
            Progress::At(current) if index == current => (ink::of(accent, ink::PRIMARY), ink::of(accent, ink::PRIMARY)),
            Progress::FailedAt(current) if index == current => {
                (ink::of(ink::ERR, ink::PRIMARY), ink::of(ink::ERR, ink::PRIMARY))
            }
            Progress::At(current) | Progress::FailedAt(current) if index < current => {
                (ink::text(ink::PRIMARY), ink::text(STATUS_ALPHA))
            }
            Progress::Done => (ink::text(ink::PRIMARY), ink::text(STATUS_ALPHA)),
            _ => (ink::text(ink::TRACK), ink::text(ink::OFF)),
        };
        let rect = Rectangle::new(Point::new(x, top + STEPPER_Y), Size::new(segment.max(0) as u32, STEPPER_H));
        target.fill_rrect(rect, 2 * 16, Paint::Ink(bar));
        let at = Point::new(x + segment / 2, top + STEP_LABEL_Y);
        face(Role::Caption).draw(target, caption, at, Anchor::CenterBaseline, label);
    }
}

/// The line or lines under the stepper: a `Meta` first line and an optional
/// quieter second one.
fn draw_status(target: &mut Canvas<'_>, area: Rectangle, first: &str, first_ink: Ink, second: Option<&str>) {
    let top = area.top_left.y - chrome::TITLE_BAR_HEIGHT as i32;
    let y = draw_block(target, area, Role::Meta, first, top + STATUS_Y, STATUS_PITCH, first_ink);
    if let Some(second) = second {
        // The mock sets the second line 18 rows under the first.
        draw_block(target, area, Role::Small, second, y + 1, DETAIL_PITCH, ink::text(REMEDY_ALPHA));
    }
}

/// Phase 4's status line, and the seconds spent once there is at least one:
/// the sign that a slow attempt is still alive.
fn draw_connecting(target: &mut Canvas<'_>, area: Rectangle, step: ConnectStep, elapsed: core::time::Duration) {
    let status = format!("{}\u{2026}", step.label());
    draw_status(target, area, &status, ink::text(STATUS_ALPHA), None);
    if elapsed.as_secs() > 0 {
        let top = area.top_left.y - chrome::TITLE_BAR_HEIGHT as i32;
        let seconds = format!("{}s", elapsed.as_secs());
        draw_block(target, area, Role::Caption, &seconds, top + ELAPSED_Y, DETAIL_PITCH, ink::text(ink::TERTIARY));
    }
}

/// The single content widget on the wizard [`Screen`], covering all six
/// phases (design section 9). See the module doc for the overall
/// architecture; see individual method doc comments for per-phase
/// behavior.
struct PairingWizardView {
    phase: Rc<RefCell<WizardPhase>>,
    /// The live model handle -- as of bead `pico-link-bgnd` M4, phase 2's
    /// scan list reads `model.discovered` straight off this fresh every
    /// [`Self::sync_list`] call, rather than a separate `App`-maintained
    /// mirror (`App::wizard_devices`, since deleted). See
    /// [`crate::app::ModelHandle`]'s doc comment for the borrow rule.
    model: ModelHandle,
    commands: Rc<RefCell<VecDeque<Command>>>,
    /// Phase 2's scan-result list, lazily (re)built by [`Self::sync_list`]
    /// whenever `model.discovered` no longer matches `list_devices` --
    /// `RefCell` because [`Widget::render`] takes `&self`.
    /// `with_selected_identity` is used exactly the way
    /// `build_devices_screen` uses it, per design section 9 rule 1/2
    /// (stable sort, first-seen/append-only order -- `model.discovered`'s
    /// own order is never touched here, so this is automatic -- and
    /// identity-keyed selection so a late name or a new arrival never
    /// moves the cursor out from under the user).
    list: RefCell<VerticalList>,
    /// The `model.discovered` snapshot `list` was last built from --
    /// compared against the live value on every [`Self::sync_list`] call
    /// to decide whether a rebuild is needed at all.
    list_devices: RefCell<Vec<DeviceEntry>>,
}

impl PairingWizardView {
    /// Bead `pico-link-ltvh`: while the controller chip is not responding, a scan can never
    /// find anything, so the scanning phases show why instead.
    fn controller_down_notice(&self) -> bool {
        self.model.borrow().controller_unresponsive && matches!(*self.phase.borrow(), WizardPhase::Scanning { .. } | WizardPhase::NothingFound)
    }

    fn new(phase: Rc<RefCell<WizardPhase>>, model: ModelHandle, commands: Rc<RefCell<VecDeque<Command>>>) -> Self {
        let list_devices = model.borrow().discovered.clone();
        let list = build_scan_list(&list_devices, &phase, &model, &commands, None, 0);
        Self { phase, model, commands, list: RefCell::new(list), list_devices: RefCell::new(list_devices) }
    }

    /// Rebuilds `list` from `model.discovered` iff the device set actually
    /// changed since the last build -- cheap no-op on every render/input
    /// call that isn't reacting to a new/updated/cleared device.
    fn sync_list(&self) {
        let current = self.model.borrow().discovered.clone();
        if *self.list_devices.borrow() == current {
            return;
        }
        let prev_key = self.list.borrow().selected_key();
        let prev_index = self.list.borrow().selected_index();
        let prev_top = self.list.borrow().scroll_top().unwrap_or(0);
        let new_list = build_scan_list(&current, &self.phase, &self.model, &self.commands, prev_key, prev_index).with_scroll_top(prev_top);
        *self.list.borrow_mut() = new_list;
        *self.list_devices.borrow_mut() = current;
    }

    /// The remembered name of `addr`, else the scan's, else a plain noun.
    fn device_name(&self, addr: Option<[u8; 6]>) -> String {
        let model = self.model.borrow();
        let named = |name: &String| !name.is_empty();
        addr.and_then(|addr| {
            let saved = model.paired.iter().filter(|d| d.addr == addr).map(|d| &d.name);
            let found = model.discovered.iter().filter(|d| d.addr == addr).map(|d| &d.name);
            saved.chain(found).find(|n| named(n)).cloned()
        })
        .unwrap_or_else(|| String::from("Headphones"))
    }
}

/// A scan row's sub-line, from the Class-of-Device's Audio/Video minor
/// class. `None` where it says nothing the user would recognise.
fn device_kind(class_of_device: u32) -> Option<&'static str> {
    if (class_of_device >> 8) & 0x1F != 0x04 {
        return None;
    }
    match (class_of_device >> 2) & 0x3F {
        0x01 | 0x02 => Some("Headset"),
        0x05 => Some("Speaker"),
        0x06 => Some("Headphones"),
        _ => None,
    }
}

/// Builds phase 2's device-row list. A free function (not a method) so
/// [`PairingWizardView::new`] and [`PairingWizardView::sync_list`] share
/// the exact same construction, mirroring `crate::app::build_devices_screen`'s
/// own snapshot-and-rebuild shape.
///
/// Filters `devices` (`BtModel::discovered`, unfiltered raw inquiry
/// results) down to audio sinks, then caps the result at
/// [`MAX_SCAN_LIST_ITEMS`] (design section 21 Tier 1 row E9 / section 13's
/// Class-of-Device row: built as a backstop regardless of whether the
/// filter is doing anything, since Class-of-Device is only *Expected*, not
/// *Confirmed*) -- via [`scan_list_view`], shared with
/// [`crate::app::radio::encode_radio_snapshot`] (design sec 13.4: "The list
/// is EXACTLY what the wizard shows ... factored into one core fn both
/// call", bead `pico-link-jyhk.27`). The filter runs at the render layer
/// (inside `scan_list_view`), rather than at `App::add_device` --
/// `BtModel::discovered` stays the complete raw inquiry feed either way
/// (nothing else reads it today, but nothing here should force a future
/// reader to reconstruct filtered-out devices from C's device-discovered
/// events again), and this bead's own text calls out that the wizard must
/// render a correct scan list whether or not this filter exists.
///
/// Stable first-seen order (design section 9 rule 1) falls out for free:
/// `devices`' own order is never touched, only truncated. Row identity
/// (rule 2, [`ListItemKey::from`] on the address) survives the filter/cap
/// for the same reason -- a device already shown never moves or drops out
/// just because a later-discovered non-audio device gets filtered ahead of
/// where it would otherwise land.
fn build_scan_list(
    devices: &[DeviceEntry],
    phase: &Rc<RefCell<WizardPhase>>,
    model: &ModelHandle,
    commands: &Rc<RefCell<VecDeque<Command>>>,
    prev_key: Option<ListItemKey>,
    prev_index: usize,
) -> VerticalList {
    let (capped, total_audio) = scan_list_view(devices);
    let capped_len = capped.len();

    let mut items: Vec<ListItem> = capped
        .iter()
        .map(|d| {
            let label = if d.name.is_empty() { String::from("(unknown device)") } else { d.name.clone() };
            let item = ListItem::new(label).with_signal_bars(signal_bar_level(d.rssi)).with_key(ListItemKey::from(d.addr));
            match device_kind(d.class_of_device) {
                Some(kind) => item.with_sublabel(kind),
                None => item,
            }
        })
        .collect();

    // Backstop readout (design section 13's Class-of-Device row fallback):
    // a non-device informational row appended past the cap. Its index
    // (`capped_len`) is deliberately past the end of `devices_snapshot`
    // below, so activating it (Select/A) is a harmless no-op rather than
    // connecting to whatever the stale index would otherwise resolve to.
    // Deliberately no "press X to rescan" hint: this bead does not wire X
    // to a fresh scan from here (that would need `CancelScan` + `StartScan`
    // sequencing this bead's scope doesn't cover), and the label's ~180px
    // budget (240px screen minus the button rail, minus the row's leading
    // icon) truncates with an ellipsis well before a sentence that long
    // finishes anyway -- see this bead's zoomed fixture screenshot. A short
    // count-only readout is honest about what's actually on screen.
    if total_audio > MAX_SCAN_LIST_ITEMS {
        // `.inert()`: this row is not a device -- activating it is a
        // no-op (see the comment above), so it must report no `Verb`
        // rather than inheriting the list's default `Verb::Pair`, or A
        // would render live on a row that does nothing (design rule 4).
        items.push(ListItem::new(format!("Showing {capped_len} of {total_audio}")).inert());
    }

    let devices_snapshot: Vec<DeviceEntry> = capped;
    let phase_for_activate = Rc::clone(phase);
    let model_for_activate = Rc::clone(model);
    let commands_for_activate = Rc::clone(commands);
    let list = VerticalList::new(items);
    let list = if total_audio == 0 {
        list
    } else {
        let found = format!("{total_audio} found");
        list.with_footer(format!("{found}  \u{b7}  hold pairing button if yours is missing"), found)
    };
    list.on_activate_index(Verb::Pair, move |index| {
            if let Some(device) = devices_snapshot.get(index) {
                connect(&model_for_activate, &commands_for_activate, device.addr, truncate_device_name(&device.name), ConnectInitiator::Device);
                *phase_for_activate.borrow_mut() = WizardPhase::connecting_pending(device.addr, ConnectStep::Connecting);
            }
            Action::None
        })
        .with_selected_identity(prev_key, prev_index)
        .with_focused(true)
}

impl Widget for PairingWizardView {
    fn measure(&self, constraints: Size, _ctx: &RenderCtx) -> Size {
        constraints
    }

    fn is_focusable(&self) -> bool {
        // Always -- the wizard screen has exactly this one top-level
        // widget, and it must be focusable in every phase (including
        // phase 1/3/6, which have no internal list at all) for `Screen`'s
        // focus machinery to ever deliver it a `NavIntent`/`FocusEvent` --
        // see `Screen::initialize_focus`.
        true
    }

    /// `NavIntent::Select` (joystick press / button A) routes through
    /// `Screen::activate_focused` -> `Widget::on_focus(Activated)`, not
    /// `on_intent` -- see `Screen::activate_focused`'s doc comment.
    fn on_focus(&mut self, event: FocusEvent) -> Action {
        if event != FocusEvent::Activated {
            return Action::None;
        }
        let phase = self.phase.borrow().clone();
        match phase {
            WizardPhase::NothingFound => {
                // Phase 3 -> phase 2 (re-scan). `start_scan` clears
                // `model.discovered` proactively (rather than waiting for
                // C's own `DevicesCleared` event), avoiding a stale-row
                // flash from a previous scan between this press and that
                // event arriving.
                start_scan(&self.model, &self.commands, ScanOwner::Device);
                *self.phase.borrow_mut() = WizardPhase::scanning_pending();
                Action::None
            }
            WizardPhase::Scanning { .. } => {
                self.sync_list();
                self.list.borrow_mut().on_focus(FocusEvent::Activated)
            }
            // Re-pair prompt: A issues the ordinary connect (the name
            // comes from the remembered record; the retry arms pass an
            // empty one and C keeps the stored name either way).
            WizardPhase::RepairPrompt { addr } => {
                let name = self
                    .model
                    .borrow()
                    .paired
                    .iter()
                    .find(|d| d.addr == addr)
                    .map(|d| truncate_device_name(&d.name))
                    .unwrap_or_default();
                connect(&self.model, &self.commands, addr, name, ConnectInitiator::Device);
                *self.phase.borrow_mut() = WizardPhase::connecting_pending(addr, ConnectStep::Connecting);
                Action::None
            }
            // Phases 4/5/6 have no A-driven action of their own (phase 6
            // success auto-dismisses via a C timer event; phase 6
            // degraded success and phase 5's retry are X-driven -- see
            // `on_intent`'s `ShortcutX` arm).
            _ => Action::None,
        }
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        let phase = self.phase.borrow().clone();
        match (intent, phase) {
            // Design section 9: "B cancels the scan" -- without this, B
            // during the 10.24s inquiry does nothing (the scan runs to
            // completion regardless of the pop), which is exactly the
            // dead-button trust cost E1/pico-link-znb.2 exists to avoid.
            // `Navigator::dispatch`'s `NavIntent::Back` arm forwards here
            // for precisely this side effect, then unconditionally pops
            // regardless of what's returned -- see that arm's doc comment.
            (NavIntent::Back, WizardPhase::Scanning { .. }) => {
                cancel_scan(&self.commands);
                Action::None
            }
            // Code-review fix (post-merge-review of this bead): B was
            // previously handled generically by `Navigator::dispatch`
            // popping the screen with no side effect at all in phases
            // 4/5 -- the screen disappeared but the abandoned ACL/SSP/
            // AVDTP attempt kept running in C with nothing telling it to
            // stop, still delivering `ConnectStepChanged`/
            // `ConnectRetrying`/`ConnectFailed`/`ConnectSucceeded` events
            // for a device the user already walked away from. Design
            // section 9 phase 4: "B genuinely aborts" -- not "B leaves
            // the screen". Mirrors the `CancelScan` arm above exactly.
            (NavIntent::Back, WizardPhase::Connecting { addr, .. } | WizardPhase::NotResponding { addr, .. }) => {
                // Bead pico-link-jyhk.25 review fix: routes through
                // `radio_actions::cancel_connect` (not a bare `Command::
                // CancelConnect` push) so `BtModel::attempt`/`last_outcome`
                // conclude immediately, rather than never -- see that
                // function's doc comment for why a fire-and-forget C cancel
                // can't be the thing that concludes them.
                cancel_connect(&self.model, &self.commands, addr);
                Action::None
            }
            (NavIntent::Up | NavIntent::Down | NavIntent::JumpBy(_), WizardPhase::Scanning { .. }) => {
                self.sync_list();
                self.list.borrow_mut().on_intent(intent)
            }
            // Phase 5 "Keep trying" / phase 6 failure "Try again"
            // (retryable reasons only -- design section 9: "no retry
            // offered for structurally impossible cases"). Both reissue
            // `Command::Connect` for the same `addr` and drop straight
            // back into phase 4 at its first sub-step, exactly like
            // selecting the device fresh from the scan list would.
            //
            // `name` is empty here, deliberately -- `WizardPhase` carries no
            // name of its own for `NotResponding`/`Failed` (bead
            // pico-link-4vb.4, T4/design section 5.3's last paragraph), and
            // C's read-modify-write persist path treats an empty name as
            // "keep whatever name the record already has" rather than
            // erasing it, so a retry can never regress an already-known
            // name to nameless.
            (NavIntent::ShortcutX, WizardPhase::NotResponding { addr, .. }) => {
                connect(&self.model, &self.commands, addr, String::new(), ConnectInitiator::Device);
                *self.phase.borrow_mut() = WizardPhase::connecting_pending(addr, ConnectStep::Connecting);
                Action::None
            }
            (NavIntent::ShortcutX, WizardPhase::Failed { addr, reason }) if reason.retryable() => {
                connect(&self.model, &self.commands, addr, String::new(), ConnectInitiator::Device);
                *self.phase.borrow_mut() = WizardPhase::connecting_pending(addr, ConnectStep::Connecting);
                Action::None
            }
            // Degraded success's X ("Codec settings", design section 9
            // phase 6 / section 6.2 link 4) has no destination yet -- the
            // codec picker screen is design section 11 / E11, not built
            // by this bead. Consumed as a deliberate no-op rather than
            // left unhandled, so pressing it is inert rather than
            // silently falling through to some other behavior. See this
            // bead's completion report for the explicit callout.
            //
            // pico-link-l4d POLICY: `(Back, Succeeded { .. })` also falls
            // through to here -- a plain, side-effect-free pop, deliberately
            // NOT touching `App::home_face`. Manual B is the user retracing
            // their own steps one screen at a time; only the *automatic*
            // dismiss (`App::on_wizard_auto_dismiss`) resets Home to its
            // status face, because there the app itself is choosing the
            // destination. A user who backs out manually lands on Devices,
            // then a further B reaches Home (on whichever face was left),
            // exactly retracing the way in.
            _ => Action::None,
        }
    }

    fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
        let phase = self.phase.borrow().clone();
        let mut contribution = ChromeContribution { y: Some(ButtonLabel::Inert), ..ChromeContribution::default() };
        if matches!(phase, WizardPhase::Connecting { .. } | WizardPhase::NotResponding { .. }) {
            // B aborts the attempt here, not just leaves the screen.
            contribution.back_verb = Some("cancel");
        }
        match phase {
            WizardPhase::NothingFound
            | WizardPhase::Scanning { .. }
            | WizardPhase::Connecting { .. }
            | WizardPhase::RepairPrompt { .. } => {
                contribution.x = Some(ButtonLabel::Inert);
                if matches!(phase, WizardPhase::Scanning { .. }) {
                    contribution.readout = Some(String::from("Scanning\u{2026}"));
                }
            }
            WizardPhase::NotResponding { .. } => {
                contribution.x = Some(ButtonLabel::Live(String::from("keep")));
            }
            WizardPhase::Succeeded { degraded: _ } => {
                // pico-link-qdc: the codec picker (E11) doesn't exist yet,
                // so X must render Inert here regardless of `degraded` --
                // a live "codec" label with nowhere to go is exactly the
                // labelled-but-dead violation design rule 2 forbids.
                // Restore this to `Live("codec")` only alongside E11
                // actually landing (see `on_intent`'s `ShortcutX` comment,
                // which already treats this as a deliberate no-op).
                contribution.x = Some(ButtonLabel::Inert);
            }
            WizardPhase::Failed { reason, .. } => {
                contribution.x =
                    Some(if reason.retryable() { ButtonLabel::Live(String::from("retry")) } else { ButtonLabel::Inert });
            }
        }
        Some(contribution)
    }

    /// A's liveness and label, per design rule 4 -- see
    /// `.planning/design/2026-09-02-a-button-label-rule.md` §4's
    /// assignment table. `Scanning` delegates to the wrapped `list`
    /// (`Verb::Pair` for a real device row, `None` for the non-device
    /// backstop readout row -- see `build_scan_list`'s `.inert()` call).
    fn activation(&self) -> Option<Verb> {
        match &*self.phase.borrow() {
            WizardPhase::NothingFound => Some(Verb::Scan),
            WizardPhase::RepairPrompt { .. } => Some(Verb::Pair),
            WizardPhase::Scanning { .. } => {
                self.sync_list();
                self.list.borrow().activation()
            }
            WizardPhase::Connecting { .. }
            | WizardPhase::NotResponding { .. }
            | WizardPhase::Succeeded { .. }
            | WizardPhase::Failed { .. } => None,
        }
    }

    /// Requests a periodic redraw while phase 4 (Connecting) is showing,
    /// so its elapsed-seconds readout (see [`draw_connecting`])
    /// actually advances instead of freezing at whatever value happened to
    /// be on screen when the last real event arrived. Every other phase
    /// has nothing time-driven to show, so this returns `None` -- see the
    /// frame-scoped clock ADR's "hacks to retire" section for why this
    /// stays scoped rather than becoming an unconditional per-tick redraw.
    ///
    /// Folded with the wrapped `list`'s own answer (pico-link-vxc, D2),
    /// `min`-of-children matching [`Screen::redraw_after`]'s fold over
    /// multiple widgets -- `VerticalList` has no time-driven content
    /// today, but the wrapper must not be the thing that silently drops a
    /// future one under the dirty gate.
    fn redraw_after(&self, ctx: &RenderCtx) -> Option<core::time::Duration> {
        let own = if matches!(*self.phase.borrow(), WizardPhase::Connecting { .. }) {
            Some(ELAPSED_REDRAW_INTERVAL)
        } else {
            None
        };
        [own, self.list.borrow().redraw_after(ctx)].into_iter().flatten().min()
    }

    fn selected_index(&self) -> Option<usize> {
        if matches!(*self.phase.borrow(), WizardPhase::Scanning { .. }) {
            Some(self.list.borrow().selected_index())
        } else {
            None
        }
    }

    fn scroll_top(&self) -> Option<usize> {
        if matches!(*self.phase.borrow(), WizardPhase::Scanning { .. }) {
            self.list.borrow().scroll_top()
        } else {
            None
        }
    }

    fn selected_key(&self) -> Option<ListItemKey> {
        if matches!(*self.phase.borrow(), WizardPhase::Scanning { .. }) {
            self.list.borrow().selected_key()
        } else {
            None
        }
    }

    /// The scan list plans row by row; every other phase repaints whole.
    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        if self.controller_down_notice() {
            return PaintPlan::whole(area, PaintKey::ALWAYS);
        }
        if matches!(*self.phase.borrow(), WizardPhase::Scanning { .. }) {
            self.sync_list();
            self.list.borrow().paint_plan(area, ctx).with_identity(1)
        } else {
            PaintPlan::whole(area, PaintKey::ALWAYS)
        }
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        if self.controller_down_notice() {
            return controller_down_message().render(area, ctx, target);
        }
        let phase = self.phase.borrow().clone();
        match phase {
            WizardPhase::NothingFound => {
                MessageView::new("No headphones found")
                    .with_headline_tone(Tone::Warn)
                    .with_subline("Press A to scan again")
                    .render(area, ctx, target)?;
            }
            WizardPhase::Scanning { .. } => {
                self.sync_list();
                self.list.borrow().render(area, ctx, target)?;
            }
            WizardPhase::RepairPrompt { addr } => {
                draw_progress(target, area, &self.device_name(Some(addr)), Progress::Waiting);
                let first = ink::text(CAUSE_ALPHA);
                draw_status(target, area, "Put them in pairing mode.", first, Some("Then press A to pair."));
            }
            WizardPhase::Connecting { addr, step, started } => {
                let progress = step_index(step).map_or(Progress::Waiting, Progress::At);
                draw_progress(target, area, &self.device_name(Some(addr)), progress);
                draw_connecting(target, area, step, ctx.elapsed_since(started));
            }
            WizardPhase::NotResponding { addr, attempt } => {
                let step = self.model.borrow().attempt.and_then(|a| a.step).unwrap_or(ConnectStep::Connecting);
                let progress = step_index(step).map_or(Progress::Waiting, Progress::At);
                draw_progress(target, area, &self.device_name(Some(addr)), progress);
                let warn = ink::of(ink::WARN, ink::PRIMARY);
                let detail = format!("Still trying ({attempt})");
                draw_status(target, area, "Not responding", warn, Some(&detail));
            }
            WizardPhase::Succeeded { degraded } => {
                let (addr, repair) = {
                    let model = self.model.borrow();
                    (model.last_outcome.map(|o| o.addr), model.repair_attempt)
                };
                draw_progress(target, area, &self.device_name(addr), Progress::Done);
                let (color, second) = if degraded {
                    (ink::WARN, Some("Using a fallback codec"))
                } else {
                    (ink::OK, repair.then_some("Settings kept"))
                };
                draw_status(target, area, "Connected", ink::of(color, ink::PRIMARY), second);
            }
            WizardPhase::Failed { addr, reason } => {
                let (step, repair) = {
                    let model = self.model.borrow();
                    (model.failed_step, model.repair_attempt)
                };
                // No report, or only the teardown of the old device: the
                // attempt stopped before it had a link.
                let stopped = step.and_then(step_index).unwrap_or(0);
                draw_progress(target, area, &self.device_name(Some(addr)), Progress::FailedAt(stopped));
                let (cause, remedy) = failure_text(reason, repair, step);
                draw_status(target, area, cause, ink::text(CAUSE_ALPHA), Some(remedy));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        App, ConnectFailureReason, ConnectOutcomeResult, ConnectStep, DeviceEntry, Event, HomeFace, LinkState, WizardPhase, DEVICES_TITLE,
    };
    use crate::input::NavIntent;
    use crate::platform::Instant;

    /// Every test in this module drives `App` without ever calling
    /// `App::tick`, so `App`'s `now_us` stays at its constructed default
    /// of 0 throughout -- meaning `stamp_pending_wizard_timestamp` always
    /// backfills a freshly entered `Scanning`/`Connecting` phase's
    /// `started` with exactly this value. Named so assertions read as "the
    /// timestamp a fresh phase gets in these tests", not a magic literal.
    fn untimed() -> Instant {
        Instant::from_micros(0)
    }

    /// Home(1) -> Devices(2) -> Wizard(3): centre on Home's status face
    /// pushes Devices ("Scan for headphones" pre-selected on a fresh
    /// screen), centre again opens the wizard.
    fn open_wizard(app: &mut App) {
        app.handle_input(vec![NavIntent::Select]); // Home status -> Devices
        app.handle_input(vec![NavIntent::Select]); // "Scan for headphones" row -> pushes the wizard
    }

    // --- pico-link-0r3: F10, RSSI -> bar-count thresholds ---

    #[test]
    fn signal_bar_level_thresholds() {
        assert_eq!(signal_bar_level(-30), 4, "well above the -50 cutoff");
        assert_eq!(signal_bar_level(-50), 4, "exactly at the -50 cutoff is still 4 bars");
        assert_eq!(signal_bar_level(-51), 3);
        assert_eq!(signal_bar_level(-60), 3, "exactly at the -60 cutoff is still 3 bars");
        assert_eq!(signal_bar_level(-61), 2);
        assert_eq!(signal_bar_level(-70), 2, "exactly at the -70 cutoff is still 2 bars");
        assert_eq!(signal_bar_level(-71), 1);
        assert_eq!(signal_bar_level(-80), 1, "exactly at the -80 cutoff is still 1 bar");
        assert_eq!(signal_bar_level(-81), 0);
        assert_eq!(signal_bar_level(-128), 0, "the weakest representable RSSI is still 0 bars, not a panic");
    }

    #[test]
    fn a_scan_row_built_the_way_build_scan_list_does_carries_signal_bars_not_sublabel_text() {
        // Mirrors `build_scan_list`'s exact row-construction line for a
        // -40 dBm device -- `ListItem`'s fields are `pub` (see its own
        // doc comment), but `VerticalList` has no accessor to read a row
        // back out once built, so this pins down the *construction* side
        // directly rather than round-tripping through the widget.
        // `list.rs`'s
        // `a_row_with_signal_bars_draws_the_graphical_glyph_not_sublabel_text`
        // covers the render-level pixel proof for the same field.
        let item = ListItem::new("Cans").with_signal_bars(signal_bar_level(-40)).with_key(ListItemKey::from([1; 6]));
        assert_eq!(item.signal_bars, Some(4));
        assert_eq!(item.sublabel, None, "the scan list must not also carry a textual dBm sublabel");
    }

    #[test]
    fn selecting_scan_opens_the_wizard_directly_into_scanning() {
        // pico-link-4vb.2: the old instructions phase 1 is gone -- opening
        // the wizard now enters `WizardPhase::Scanning` immediately and
        // queues `Command::StartScan` in the same step, with no A press
        // required first.
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        assert_eq!(app.navigator_depth(), 3);
        assert_eq!(app.current_screen_title(), WIZARD_TITLE);
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Scanning { started: untimed() });
        assert_eq!(app.poll_command(), Some(Command::StartScan));
    }

    #[test]
    fn a_device_arriving_while_scanning_does_not_change_the_phase() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [1; 6], name: String::from("Cans"), rssi: -40, class_of_device: 0 }));
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Scanning { started: untimed() });
        assert_eq!(app.navigator_depth(), 3, "the wizard must still be the top screen at Home(1)/Devices(2)/Wizard(3)");
    }

    #[test]
    fn scan_ending_with_zero_devices_moves_to_nothing_found() {
        // Bead pico-link-88xs: scan-end detection moved off
        // `LinkStateChanged` onto `Event::DiscoveryStateChanged` -- see
        // `App::on_scan_ended_if_applicable`'s doc comment.
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        app.handle_event(Event::DiscoveryStateChanged { scanning: true });
        app.handle_event(Event::DiscoveryStateChanged { scanning: false });
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::NothingFound);
    }

    #[test]
    fn scan_ending_with_devices_present_stays_on_scanning() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [2; 6], name: String::from("Cans"), rssi: -40, class_of_device: 0 }));
        app.handle_event(Event::DiscoveryStateChanged { scanning: false });
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Scanning { started: untimed() });
    }

    #[test]
    fn selecting_a_device_row_queues_connect_and_enters_the_connecting_phase() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [3; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::from("Cans"), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]); // activate the (only) row
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Connecting { addr, step: ConnectStep::Connecting, started: untimed() });
        assert_eq!(app.poll_command(), Some(Command::StartScan));
        app.expect_connect_command_for_test(addr, "Cans");
    }

    #[test]
    fn a_non_audio_class_of_device_is_excluded_from_the_scan_list_while_an_audio_sink_is_included() {
        // Bead pico-link-znb.11 (E9), design section 9 phase 2 rule 3.
        // Discover a phone first (major device class 0x01), then a real
        // pair of headphones (major device class 0x04, Audio/Video) --
        // if the phone is correctly filtered out, the headphones must be
        // the *only* row left, so pressing Select on the default (index 0)
        // selection connects to them, not the phone.
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let phone_addr = [1; 6];
        let phone_cod = 0x20_02_0C; // major device class 0x02 (Phone), minor 0x0C (smartphone)
        app.handle_event(Event::DeviceDiscovered(DeviceEntry {
            addr: phone_addr,
            name: String::from("Somebody's Phone"),
            rssi: -40,
            class_of_device: phone_cod,
        }));
        let headphones_addr = [2; 6];
        let headphones_cod = 0x24_04_04; // major device class 0x04 (Audio/Video), wearable headset
        app.handle_event(Event::DeviceDiscovered(DeviceEntry {
            addr: headphones_addr,
            name: String::from("Cans"),
            rssi: -40,
            class_of_device: headphones_cod,
        }));

        app.handle_input(vec![NavIntent::Select]); // activate whatever landed at index 0
        assert_eq!(app.poll_command(), Some(Command::StartScan));
        app.expect_connect_command_for_test(headphones_addr, "Cans");
    }

    #[test]
    fn a_device_with_unreported_class_of_device_is_never_silently_excluded() {
        // Judgement call made in this bead: `class_of_device == 0` (no
        // "available" flag exists for this inquiry-result field, unlike
        // name/rssi) means BTstack reported nothing, not "not audio" --
        // see `is_audio_sink`'s doc comment. A device with an unreported
        // class must still be selectable, or a device the user can see in
        // the room becomes permanently, silently unpairable.
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [7; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry {
            addr,
            name: String::from("Mystery Cans"),
            rssi: -40,
            class_of_device: 0,
        }));
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), Some(Command::StartScan));
        app.expect_connect_command_for_test(addr, "Mystery Cans");
    }

    #[test]
    fn the_scan_list_caps_at_max_scan_list_items_but_the_cap_itself_stays_selectable() {
        // Design section 21 Tier 1 row E9 / section 13's Class-of-Device
        // row: the 12-item cap is a backstop built regardless of whether
        // filtering works, because Class-of-Device is only *Expected*, not
        // *Confirmed*. 13 audio-classed devices discovered; the 12th (the
        // cap boundary) must still be reachable and connectable.
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        for i in 1..=13u8 {
            app.handle_event(Event::DeviceDiscovered(DeviceEntry {
                addr: [i; 6],
                name: format!("Device {i}"),
                rssi: -40,
                class_of_device: 0x24_04_04,
            }));
        }
        // 11 Down presses from the default index 0 reaches index 11 -- the
        // 12th (last, cap-boundary) device row.
        app.handle_input(vec![NavIntent::Down; 11]);
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), Some(Command::StartScan));
        app.expect_connect_command_for_test([12; 6], "Device 12");
    }

    #[test]
    fn past_the_cap_the_readout_row_is_a_harmless_no_op_not_the_13th_device() {
        // Companion to the cap test above: the row one past
        // `MAX_SCAN_LIST_ITEMS` is the "showing N of M" backstop readout,
        // not a 14th device row -- activating it must not queue a Connect
        // for anything (in particular, not for the 13th discovered device,
        // which the cap excludes from the list entirely).
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        for i in 1..=13u8 {
            app.handle_event(Event::DeviceDiscovered(DeviceEntry {
                addr: [i; 6],
                name: format!("Device {i}"),
                rssi: -40,
                class_of_device: 0x24_04_04,
            }));
        }
        // 12 Down presses from index 0 reaches index 12 -- one past the
        // last real device row (index 11), landing on the readout row.
        app.handle_input(vec![NavIntent::Down; 12]);
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), Some(Command::StartScan));
        assert_eq!(
            app.poll_command(),
            None,
            "the backstop readout row must not resolve to a device -- selecting it must be a pure no-op"
        );
    }

    #[test]
    fn a_freshly_entered_phase_is_stamped_with_the_real_current_time_not_zero() {
        // Regression test for pico-link-znb.10 step 5: `WizardPhase::
        // Scanning`/`Connecting` must carry the app's real current time as
        // `started`, not the `PENDING_TIMESTAMP` sentinel the widget uses
        // internally (it has no clock of its own -- see that constant's
        // doc comment) and not a stale `0` from before `App::tick` was
        // ever called.
        let mut app = App::new(240, 240);
        app.tick(999_000);
        open_wizard(&mut app);
        assert_eq!(
            app.wizard_phase_for_test(),
            WizardPhase::Scanning { started: Instant::from_micros(999_000) },
            "a freshly entered Scanning phase must be stamped with App's real now_us, not left pending or zero"
        );

        let addr = [7; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::from("Cans"), rssi: -40, class_of_device: 0 }));
        app.tick(1_500_000);
        app.handle_input(vec![NavIntent::Select]); // Scanning -> Connecting
        assert_eq!(
            app.wizard_phase_for_test(),
            WizardPhase::Connecting { addr, step: ConnectStep::Connecting, started: Instant::from_micros(1_500_000) },
            "a freshly entered Connecting phase must be stamped with App's real now_us at the instant it was entered"
        );
    }

    #[test]
    fn connecting_phase_liveness_end_to_end_tick_alone_marks_dirty_and_the_elapsed_readout_changes() {
        // pico-link-znb.10 step 6's real consumer, as a regression test:
        // the whole RenderCtx/redraw_after/event-timestamp seam, proven
        // end to end through phase 4's elapsed-seconds readout. See
        // `core/examples/wizard_liveness_probe.rs` for the zoomed-PNG
        // version of this same scenario (this project's rendering-
        // verification rule: a pixel-difference assertion alone is not
        // sufficient evidence for a render change, only a necessary one).
        let mut app = App::new(240, 240);
        app.tick(0);
        open_wizard(&mut app);
        let addr = [9; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::from("Cans"), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]); // Scanning -> Connecting, started == 0

        app.tick(0);
        let pixels_t0: Vec<_> = app.render().pixels().collect();
        assert!(!app.dirty(), "render() must have cleared dirty");

        // No input, no event -- purely the passage of time. This is
        // exactly the case a naive "no timestamp seam" implementation
        // cannot handle: nothing *happened*, but the screen must still
        // show the connect attempt is still alive.
        app.tick(2_000_000);
        assert!(app.dirty(), "redraw_after must mark the app dirty from tick alone, 2s into a Connecting attempt");
        let pixels_t1: Vec<_> = app.render().pixels().collect();

        assert_ne!(
            pixels_t0, pixels_t1,
            "the elapsed-seconds readout must actually change the rendered pixels between t=0s and t=2s"
        );
    }

    #[test]
    fn connect_step_events_advance_the_named_sub_steps() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [4; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);

        app.handle_event(Event::ConnectStepChanged(ConnectStep::Pairing, 1));
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Connecting { addr, step: ConnectStep::Pairing, started: untimed() });

        app.handle_event(Event::ConnectStepChanged(ConnectStep::SettingUpAudio, 1));
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Connecting { addr, step: ConnectStep::SettingUpAudio, started: untimed() });
    }

    #[test]
    fn connect_step_changed_is_ignored_outside_the_connecting_phases() {
        let mut app = App::new(240, 240);
        // Wizard not even open -- default phase is NothingFound.
        app.handle_event(Event::ConnectStepChanged(ConnectStep::Pairing, 1));
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::NothingFound);
    }

    #[test]
    fn retrying_surfaces_not_responding_with_an_incrementing_attempt_counter() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [5; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);

        app.handle_event(Event::ConnectRetrying { attempt: 1, seq: 1 });
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::NotResponding { addr, attempt: 1 });

        app.handle_event(Event::ConnectRetrying { attempt: 2, seq: 1 });
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::NotResponding { addr, attempt: 2 });
    }

    #[test]
    fn keep_trying_from_not_responding_reissues_connect_and_returns_to_connecting() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [6; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);
        app.handle_event(Event::ConnectRetrying { attempt: 1, seq: 1 });
        app.poll_command(); // drain StartScan
        app.poll_command(); // drain the first Connect

        app.handle_input(vec![NavIntent::ShortcutX]);
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Connecting { addr, step: ConnectStep::Connecting, started: untimed() });
        app.expect_connect_command_for_test(addr, "");
    }

    #[test]
    fn connect_succeeded_reaches_the_plain_success_outcome() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [7; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);

        let seq_for_test_1041 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1041 });
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Succeeded { degraded: false });
    }

    #[test]
    fn wizard_auto_dismiss_pops_all_the_way_to_home_only_after_plain_success() {
        // pico-link-4vb.2: Andreas wanted auto-dismiss to land on Home, not
        // Devices, so he doesn't have to press Back a bunch of times.
        let mut app = App::new(240, 240);
        open_wizard(&mut app); // Home status -> menu face -> Devices -> wizard
        let addr = [8; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);
        let seq_for_test_1042 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1042 });
        assert_eq!(app.navigator_depth(), 3);

        app.handle_event(Event::WizardAutoDismiss);
        assert_eq!(app.navigator_depth(), 1, "a plain success must auto-dismiss all the way back to Home");
        // pico-link-l4d: `open_wizard` reaches the wizard via Home's MENU
        // face (Home -> A -> Devices -> pair), so before the fix this
        // landed back on the Bluetooth/Settings list, not the hero --
        // `navigator_depth() == 1` alone can't see that, only the face can.
        assert_eq!(
            app.home_face_for_test(),
            HomeFace::Status,
            "auto-dismiss must land on the status hero, not whatever face was showing when the wizard was opened"
        );
    }

    #[test]
    fn background_connect_success_does_not_navigate_away_from_another_screen() {
        // pico-link-vuou: C arms the auto-dismiss timer on *every*
        // `ConnectSucceeded`, not just wizard-initiated ones (a device-page
        // relink, a boot auto-reconnect, a future web CONNECT). Before the
        // fix, `on_wizard_auto_dismiss` only checked `WizardPhase` -- which
        // `on_connect_succeeded` sets unconditionally -- so this scenario
        // yanked the user back to Home ~2s later from wherever they were.
        let mut app = App::new(240, 240);
        app.handle_input(vec![NavIntent::ShortcutY]); // Home status -> menu face
        app.handle_input(vec![NavIntent::Select]); // Headphones row -> pushes Devices
        assert_eq!(app.navigator_depth(), 2, "sitting on Devices, not the wizard");

        let addr = [10; 6];
        let seq_for_test_1043 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1043 });
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Succeeded { degraded: false }, "C sets this regardless of screen");

        app.handle_event(Event::WizardAutoDismiss);
        assert_eq!(app.navigator_depth(), 2, "a connect success must not pop a screen the wizard didn't push");
        assert_eq!(app.home_face_for_test(), HomeFace::Menu, "must not force Home's face either when the wizard isn't on top");
    }

    #[test]
    fn seq_zero_connect_failed_does_not_touch_attempt_or_wizard() {
        // Code review on bead `pico-link-chc3`: `record_connect_failure`
        // did not special-case `seq == 0` the way `on_connect_succeeded`
        // does, so a remote-initiated or `PL_DEBUG_REMOTE`-bypass
        // `ConnectFailed { seq: 0 }` unconditionally forced `wizard_phase`
        // to `Failed` even with no attempt in flight and no wizard open.
        // Mirrors `background_connect_success_does_not_navigate_away_
        // from_another_screen`'s shape, but for the failure path.
        let mut app = App::new(240, 240);
        app.handle_input(vec![NavIntent::Select]); // Home status -> Devices
        assert_eq!(app.navigator_depth(), 2, "sitting on Devices, no wizard open, no attempt in flight");

        let phase_before = app.wizard_phase_for_test();
        let addr = [13; 6];
        app.handle_event(Event::ConnectFailed { addr, reason: ConnectFailureReason::Timeout, seq: 0 });

        assert_eq!(app.wizard_phase_for_test(), phase_before, "seq == 0 must not touch wizard_phase -- there is no attempt to fail");
        assert_eq!(app.navigator_depth(), 2, "seq == 0 must not navigate anywhere");
    }

    #[test]
    fn degraded_success_does_not_auto_dismiss() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [9; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);
        let seq_for_test_1044 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: true, seq: seq_for_test_1044 });

        app.handle_event(Event::WizardAutoDismiss);
        assert_eq!(app.navigator_depth(), 3, "degraded success must require acknowledgement, never auto-dismiss");
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Succeeded { degraded: true });
    }

    #[test]
    fn connect_failed_reaches_the_failed_phase_with_its_reason() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [10; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);

        let seq_for_test_1045 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectFailed { addr, reason: ConnectFailureReason::NoA2dpSink, seq: seq_for_test_1045 });
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Failed { addr, reason: ConnectFailureReason::NoA2dpSink });
    }

    #[test]
    fn retry_is_offered_only_for_retryable_failure_reasons() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [11; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);
        let seq_for_test_1046 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectFailed { addr, reason: ConnectFailureReason::NoA2dpSink, seq: seq_for_test_1046 });
        app.poll_command(); // drain StartScan
        app.poll_command(); // drain Connect

        // Non-retryable: X must do nothing.
        app.handle_input(vec![NavIntent::ShortcutX]);
        assert_eq!(app.poll_command(), None, "NoA2dpSink is not retryable -- X must not reissue Connect");
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Failed { addr, reason: ConnectFailureReason::NoA2dpSink });
    }

    #[test]
    fn retry_reissues_connect_for_a_retryable_failure_reason() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [12; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]);
        let seq_for_test_1047 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectFailed { addr, reason: ConnectFailureReason::Timeout, seq: seq_for_test_1047 });
        app.poll_command();
        app.poll_command();

        app.handle_input(vec![NavIntent::ShortcutX]);
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::Connecting { addr, step: ConnectStep::Connecting, started: untimed() });
        app.expect_connect_command_for_test(addr, "");
    }

    // --- B always aborts the whole flow, from every phase (design section 9) ---

    fn assert_back_aborts_from(phase_setup: impl FnOnce(&mut App)) {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        phase_setup(&mut app);
        assert_eq!(app.navigator_depth(), 3, "test setup should leave the wizard open");

        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.navigator_depth(), 2, "B must pop the wizard back to Devices");
        assert_eq!(app.current_screen_title(), DEVICES_TITLE);
    }

    #[test]
    fn b_aborts_from_freshly_opened_scanning() {
        // pico-link-4vb.2: the wizard opens straight into Scanning now (the
        // old instructions phase 1 is gone), so this is what "B from the
        // very first phase" means today. `b_aborts_from_scanning_and_
        // cancels_the_scan` below covers the CancelScan side effect
        // specifically; this one just proves the generic pop.
        assert_back_aborts_from(|_app| {});
    }

    #[test]
    fn b_aborts_from_scanning_and_cancels_the_scan() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        app.poll_command(); // drain StartScan

        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.navigator_depth(), 2, "B must pop the wizard back to Devices");
        assert_eq!(
            app.poll_command(),
            Some(Command::CancelScan),
            "B during the scanning phase must queue CancelScan (design section 9: 'B cancels the scan')"
        );
    }

    #[test]
    fn b_aborts_from_nothing_found() {
        assert_back_aborts_from(|app| {
            app.handle_event(Event::LinkStateChanged(LinkState::Idle));
        });
    }

    #[test]
    fn b_aborts_from_connecting_and_queues_cancel_connect() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [13; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]); // -> Connecting
        app.poll_command(); // drain StartScan
        app.poll_command(); // drain Connect

        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.navigator_depth(), 2, "B must pop the wizard back to Devices");
        assert_eq!(
            app.poll_command(),
            Some(Command::CancelConnect { addr, seq: 1 }),
            "B during the connecting phase must queue CancelConnect (design section 9: 'B genuinely aborts') --              leaving the screen without this leaves the abandoned ACL/SSP/AVDTP attempt running in C"
        );
    }

    /// Bead pico-link-jyhk.25 review fix: B during `Connecting` must
    /// conclude `BtModel::attempt` immediately (not just queue
    /// `Command::CancelConnect` and leave the radio-session record
    /// dangling) -- a fire-and-forget C cancel only ever echoes back
    /// `LinkStateChanged(Idle)`, which doesn't conclude an attempt on its
    /// own (see `App::set_link_state`'s doc comment), so if `radio_actions::
    /// cancel_connect` didn't conclude it at queue time, `attempt` would
    /// stay `Some` forever and a future `GET_RADIO` snapshot would report a
    /// phantom in-flight connect.
    #[test]
    fn b_during_connecting_concludes_the_attempt_as_cancelled() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [16; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]); // -> Connecting
        let seq = app.model().attempt.expect("connect() must have recorded an attempt").seq;
        app.poll_command(); // drain StartScan
        app.poll_command(); // drain Connect

        app.handle_input(vec![NavIntent::Back]);
        app.poll_command(); // drain CancelConnect

        assert_eq!(app.model().attempt, None, "cancelling must conclude the attempt, not leave it dangling forever");
        let outcome = app.model().last_outcome.expect("cancelling must record a last_outcome");
        assert_eq!(outcome.seq, seq);
        assert_eq!(outcome.addr, addr);
        assert_eq!(outcome.result, ConnectOutcomeResult::Cancelled);

        // The only core-visible echo of a cancel C actually sends (see
        // `radio_actions::cancel_connect`'s doc comment) must not disturb
        // what the cancel already concluded.
        app.handle_event(Event::LinkStateChanged(LinkState::Idle));
        assert_eq!(app.model().attempt, None);
        assert_eq!(app.model().last_outcome.expect("must survive the Idle echo").result, ConnectOutcomeResult::Cancelled);
    }

    /// ADA DESIGN v2 (bead `pico-link-chc3`): a `ConnectSucceeded` arriving
    /// after the user cancelled the attempt that requested it is a real,
    /// new connection -- C's cancel is fire-and-forget and does not
    /// suppress an outcome already in flight on the wire, so if the link
    /// genuinely comes up, `core` must report it as connected, not swallow
    /// it as a stray echo. Supersedes bead `pico-link-jyhk.25`'s
    /// `stray_connect_succeeded_after_cancel_does_not_resurrect_the_attempt`,
    /// which asserted the opposite and, by keying suppression on address
    /// alone, also would have false-dropped a headset-initiated reconnect
    /// to the same address.
    #[test]
    fn connect_succeeded_after_cancel_is_reported_as_a_real_connection() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [17; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]); // -> Connecting
        app.poll_command(); // drain StartScan
        app.poll_command(); // drain Connect

        app.handle_input(vec![NavIntent::Back]);
        app.poll_command(); // drain CancelConnect
        assert_eq!(app.model().attempt, None, "cancelling must conclude the attempt");

        // The link actually came up after the cancel was sent -- C's cancel
        // doesn't suppress an outcome already in flight on the wire.
        let seq_for_test_1048 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1048 });

        assert_eq!(app.model().connected_addr, Some(addr), "a genuine post-cancel success must be reported as connected");
        assert_eq!(app.model().attempt, None, "a concluded success leaves no in-flight attempt");
        assert_eq!(
            app.model().last_outcome.expect("must record the new outcome").result,
            ConnectOutcomeResult::Ok,
            "the real success must overwrite Cancelled, not be swallowed by it"
        );
    }

    #[test]
    fn b_aborts_from_not_responding_and_queues_cancel_connect() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [14; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        app.handle_input(vec![NavIntent::Select]); // -> Connecting
        app.handle_event(Event::ConnectRetrying { attempt: 1, seq: 1 }); // -> NotResponding
        app.poll_command(); // drain StartScan
        app.poll_command(); // drain Connect

        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.navigator_depth(), 2, "B must pop the wizard back to Devices");
        assert_eq!(
            app.poll_command(),
            Some(Command::CancelConnect { addr, seq: 1 }),
            "B during the not-responding phase must queue CancelConnect, same as the connecting phase"
        );
    }

    #[test]
    fn b_aborts_from_succeeded() {
        assert_back_aborts_from(|app| {
            app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [15; 6], name: String::new(), rssi: -40, class_of_device: 0 }));
            app.handle_input(vec![NavIntent::Select]);
            let seq_for_test_17 = app.seed_connect_attempt_for_test([15; 6]);
            app.handle_event(Event::ConnectSucceeded { addr: [15; 6], degraded: true, seq: seq_for_test_17 });
        });
    }

    #[test]
    fn b_aborts_from_failed() {
        assert_back_aborts_from(|app| {
            app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [16; 6], name: String::new(), rssi: -40, class_of_device: 0 }));
            app.handle_input(vec![NavIntent::Select]);
            let seq_for_test_18 = app.seed_connect_attempt_for_test([16; 6]);
            app.handle_event(Event::ConnectFailed { addr: [16; 6], reason: ConnectFailureReason::RadioError, seq: seq_for_test_18 });
        });
    }

    // --- Depth never exceeds Home(1)/Devices(2)/Wizard(3) (design depth
    // 2), across every phase transition ---

    #[test]
    fn the_wizard_never_exceeds_depth_two_across_every_phase() {
        let mut app = App::new(240, 240);
        assert_eq!(app.navigator_depth(), 1, "a fresh app starts on Home alone");
        open_wizard(&mut app);
        assert_eq!(app.navigator_depth(), 3, "Home(1)/Devices(2)/Wizard(3)");

        let addr = [17; 6];
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr, name: String::new(), rssi: -40, class_of_device: 0 }));
        assert_eq!(app.navigator_depth(), 3);
        app.handle_input(vec![NavIntent::Select]); // -> Connecting
        assert_eq!(app.navigator_depth(), 3);
        app.handle_event(Event::ConnectStepChanged(ConnectStep::Pairing, 1));
        assert_eq!(app.navigator_depth(), 3);
        app.handle_event(Event::ConnectRetrying { attempt: 1, seq: 1 });
        assert_eq!(app.navigator_depth(), 3);
        let seq_for_test_1049 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1049 });
        assert_eq!(app.navigator_depth(), 3);
        app.handle_event(Event::WizardAutoDismiss);
        assert_eq!(app.navigator_depth(), 1, "auto-dismiss returns all the way to Home (pico-link-4vb.2: no more Back-Back-Back)");
    }

    // --- bead pico-link-bgnd M4: the scan list reads `model.discovered`
    // live, and a device arriving mid-scan must not disturb the cursor ---

    #[test]
    fn a_device_arriving_mid_scan_does_not_move_the_selection_off_the_row_the_user_is_on() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        for i in 1..=3u8 {
            app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [i; 6], name: format!("Device {i}"), rssi: -40, class_of_device: 0 }));
        }
        app.render(); // establish the list
        app.handle_input(vec![NavIntent::Down]); // focus row 1 ("Device 2")
        assert_eq!(app.wizard_selected_index_for_test(), Some(1));

        // A fourth device arrives -- purely additive, must not reset the
        // cursor back to row 0 or move it off "Device 2".
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [4; 6], name: String::from("Device 4"), rssi: -40, class_of_device: 0 }));
        app.render();
        assert_eq!(
            app.wizard_selected_index_for_test(),
            Some(1),
            "a device arriving mid-scan must not move the selection off the row the user is on"
        );
    }

    #[test]
    fn a_device_update_mid_scan_keeps_the_scroll_position() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        for i in 1..=13u8 {
            app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [i; 6], name: format!("Device {i}"), rssi: -40, class_of_device: 0x24_04_04 }));
        }
        // Scroll to the bottom, then step back up inside the viewport: the
        // top stays where it was, so only carrying it forward preserves it
        // (a fresh list would re-derive a different top from the selection).
        app.handle_input(vec![NavIntent::Down; 12]);
        app.render();
        app.handle_input(vec![NavIntent::Up; 3]);
        app.render();
        let before = app.wizard_scroll_top_for_test();
        assert!(before.is_some_and(|t| t > 0), "the list must be scrolled for this test to mean anything: {before:?}");

        // A late name for an already-shown device rebuilds the list.
        app.handle_event(Event::DeviceDiscovered(DeviceEntry { addr: [1; 6], name: String::from("Renamed"), rssi: -40, class_of_device: 0x24_04_04 }));
        app.render();
        assert_eq!(app.wizard_scroll_top_for_test(), before, "a device update must not snap the list back to the top");
    }

    #[test]
    fn device_kind_maps_the_audio_minor_classes() {
        // Major class 0x04 (Audio/Video) is bits 8..13; minor is bits 2..8.
        let cod = |major: u32, minor: u32| (major << 8) | (minor << 2);
        assert_eq!(device_kind(cod(0x04, 0x01)), Some("Headset"));
        assert_eq!(device_kind(cod(0x04, 0x02)), Some("Headset"));
        assert_eq!(device_kind(cod(0x04, 0x05)), Some("Speaker"));
        assert_eq!(device_kind(cod(0x04, 0x06)), Some("Headphones"));
        assert_eq!(device_kind(cod(0x04, 0x07)), None, "an unlisted minor class says nothing");
        assert_eq!(device_kind(cod(0x02, 0x06)), None, "a phone's minor class is not audio");
        assert_eq!(device_kind(0), None);
    }

    #[test]
    fn a_device_arriving_mid_scan_keeps_the_selection_on_the_last_row_past_the_default_viewport() {
        // Proves the "no cursor jump" guarantee at a selection index deep
        // enough that a naive rebuild-from-scratch would reset it to row 0.
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        for i in 1..=13u8 {
            app.handle_event(Event::DeviceDiscovered(DeviceEntry {
                addr: [i; 6],
                name: format!("Device {i}"),
                rssi: -40,
                class_of_device: 0x24_04_04,
            }));
        }
        app.handle_input(vec![NavIntent::Down; 11]); // the 12th (cap-boundary) device row
        app.render();
        assert_eq!(app.wizard_selected_index_for_test(), Some(11));

        // A late-arriving name update for an already-shown device (the
        // same in-place-update path `add_device` uses for a repeat report)
        // must not move the cursor.
        app.handle_event(Event::DeviceDiscovered(DeviceEntry {
            addr: [5; 6],
            name: String::from("Device 5 (resolved)"),
            rssi: -40,
            class_of_device: 0x24_04_04,
        }));
        app.render();
        assert_eq!(app.wizard_selected_index_for_test(), Some(11), "an in-place device update must not move the selection");
    }

    fn keyless_device(app: &mut App, addr: [u8; 6]) {
        app.handle_event(Event::PairedDeviceUpserted(crate::app::PairedDevice {
            addr,
            name: String::from("Restored"),
            mru_seq: 1,
            codec_id: 0,
            codecs: 0,
            ldac_quality: 0,
            preset_id: 0,
            bonded: false,
        }));
    }

    #[test]
    fn repair_failure_copy_blames_pairing_mode_and_bonded_copy_does_not() {
        let remedy = |reason, repair| failure_text(reason, repair, None).1;
        assert_eq!(remedy(ConnectFailureReason::Timeout, true), "Check they are on and in pairing mode.");
        assert_eq!(remedy(ConnectFailureReason::Rejected, true), "Put them in pairing mode first.");
        assert_eq!(remedy(ConnectFailureReason::Timeout, false), "Check they are on and in range.");
        assert_eq!(remedy(ConnectFailureReason::Rejected, false), "Remove Pico Link from their paired list.");
        // The other reasons do not depend on the flag.
        for r in [ConnectFailureReason::NoA2dpSink, ConnectFailureReason::NeedsPin, ConnectFailureReason::RadioError] {
            assert_eq!(failure_text(r, true, None), failure_text(r, false, None));
        }
    }

    #[test]
    fn a_failure_remembers_the_step_it_stopped_at() {
        let mut app = App::new(240, 240);
        open_wizard(&mut app);
        let addr = [0x41; 6];
        let seq = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectStepChanged(ConnectStep::SettingUpAudio, seq));
        app.handle_event(Event::ConnectFailed { addr, reason: ConnectFailureReason::Rejected, seq });
        assert_eq!(app.model().failed_step, Some(ConnectStep::SettingUpAudio));

        let seq = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectFailed { addr, reason: ConnectFailureReason::Timeout, seq });
        assert_eq!(app.model().failed_step, None, "an earlier attempt's step must not carry over");
    }

    #[test]
    fn repair_flag_is_captured_at_attempt_start_and_survives_the_bonded_echo() {
        let mut app = App::new(240, 240);
        let addr = [0x31; 6];
        keyless_device(&mut app, addr);
        app.handle_input(vec![NavIntent::Select]); // Home status -> Devices
        app.handle_input(vec![NavIntent::Select]); // keyless row -> prompt
        app.handle_input(vec![NavIntent::Select]); // prompt -> Connecting
        assert!(app.model().repair_attempt);
        // The write echo flips bonded mid-flow; the attempt's flag must not.
        app.handle_event(Event::PairedDeviceUpserted(crate::app::PairedDevice {
            addr,
            name: String::from("Restored"),
            mru_seq: 2,
            codec_id: 0,
            codecs: 0,
            ldac_quality: 0,
            preset_id: 0,
            bonded: true,
        }));
        assert!(app.model().repair_attempt);
    }
}
