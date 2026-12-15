use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::convert::Infallible;

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use crate::input::NavIntent;
use crate::render::wizard::{build_wizard_screen, build_wizard_screen_titled, WIZARD_TITLE};
use crate::render::{Canvas, 
    Action, ButtonLabel, ChromeContribution, ConfirmView, FocusEvent, ListItem, ListItemKey, PaintKey, PaintPlan, RenderCtx, Screen,
    Verb, VerticalList, Widget,
};

use crate::dsp::PresetStore;

use super::device_page::build_device_page_screen;
use super::super::model::MAX_PAIRED_DEVICES;
use super::super::{
    connect, forget, start_scan, truncate_device_name, BtModel, Command, ConnectInitiator, ConnectStep, DeviceAddr, ModelHandle, PairedDevice,
    ScanOwner, ScreenId, WizardPhase,
};

/// The devices screen's "Pair new headphones" row's identity key. Not
/// backed by a `DeviceAddr` (it isn't a device), so it's a fixed sentinel
/// instead -- see [`ListItemKey::from`]'s doc comment for why this can
/// never collide with a real device's key (a device key's top two bytes
/// are always `0`; this sentinel's are always `0xFE`).
const PAIR_NEW_ROW_KEY: ListItemKey = ListItemKey::from_bytes([0xFE; 8]);

/// The Devices screen's fixed title -- reached by "A"/the menu face's
/// "Bluetooth" row from Home, which owns the "Pico Link" brand title
/// instead.
pub(crate) const DEVICES_TITLE: &str = "Headphones";

/// A paired device's display label -- its name, or, if C never reported one
/// (or it hasn't resolved yet), `(unknown device)` plus the address's last
/// three bytes as the discriminator, so a nameless row is still
/// distinguishable from every other nameless row.
pub(crate) fn paired_device_label(device: &PairedDevice) -> String {
    if device.name.is_empty() {
        format!("(unknown device) {:02X}:{:02X}:{:02X}", device.addr[3], device.addr[4], device.addr[5])
    } else {
        device.name.clone()
    }
}

/// Seed for [`DevicesListView`]'s own projection key -- see
/// [`DevicesListView::projection_key`]'s doc comment. Unrelated to any
/// widget's [`PaintKey`]-the-paint-key -- this is a private "did the fields
/// I read from the model change" hash, not anything compared against a
/// previous frame's drawn pixels.
const DEVICES_PROJECTION_SEED: u64 = 41;

/// Builds the devices screen exactly once per push -- `App::new` never
/// calls this (Devices isn't the root), but once pushed (from Home's
/// Headphones row, `render::home`'s menu closure) the resulting
/// [`DevicesListView`] is long-lived for as long as Devices stays on the
/// navigator's stack (bead `pico-link-bgnd` M2): a Bluetooth event no
/// longer rebuilds this screen -- `DevicesListView::sync` re-reads the live
/// model itself every frame Devices is on top of the stack instead (same
/// shape as `render::home`'s M1).
///
/// The connected device (if any) is pinned first, sublabelled `Connected`;
/// then every other paired device, MRU-descending, sublabelled `Paired`;
/// then `Pair new headphones` last. **No RSSI, no address, no availability
/// dot** -- never claim availability that hasn't been verified, and the
/// recurring "switch device" job belongs under the cursor while the rare
/// "pair a new one" job belongs at the end.
///
/// Every row carries a [`ListItemKey`] (`device.addr` via `From<[u8; 6]>`,
/// or [`PAIR_NEW_ROW_KEY`] for the fixed last row) so `prev_key`/
/// `prev_index` can carry the user's selection forward **by identity** --
/// see [`VerticalList::with_selected_identity`]'s doc comment for the full
/// rule this still uses for the widget's *initial* construction (a fresh
/// push, e.g. after a pop-and-repush, still wants that carry; every
/// subsequent in-place update goes through [`VerticalList::set_items`]'s
/// own identical rule instead).
pub(crate) fn build_devices_screen(
    model: &ModelHandle,
    prev_key: Option<ListItemKey>,
    prev_index: usize,
    prev_scroll_top: Option<usize>,
    presets: &Rc<RefCell<PresetStore>>,
    commands: &Rc<RefCell<VecDeque<Command>>>,
    wizard_phase: &Rc<RefCell<WizardPhase>>,
) -> Screen {
    let (items, projection_key) = {
        let snapshot = model.borrow();
        (DevicesListView::build_items(&snapshot), DevicesListView::projection_key(&snapshot))
    };

    let model_for_activate = Rc::clone(model);
    let presets_for_activate = Rc::clone(presets);
    let commands_for_activate = Rc::clone(commands);
    let wizard_phase_for_activate = Rc::clone(wizard_phase);
    let list = VerticalList::new(items)
        // The `Verb::Open` here is only the list's fallback default; every
        // row above carries its own override, so this value is never
        // actually read.
        .on_activate_key(Verb::Open, move |key| {
            if key == PAIR_NEW_ROW_KEY {
                // "Pair new headphones", the fixed last row. Gated on
                // capacity *before* any radio work: under the cap, open
                // the wizard exactly as before; at the cap, open the
                // pick-one-to-forget flow instead. Read fresh from the
                // live model at press time, not a count captured when
                // this list was last built.
                let (under_capacity, paired_for_full) = {
                    let model = model_for_activate.borrow();
                    (model.paired.len() < MAX_PAIRED_DEVICES, model.paired.clone())
                };
                if under_capacity {
                    *wizard_phase_for_activate.borrow_mut() = WizardPhase::scanning_pending();
                    // `start_scan` clears `model.discovered` (see
                    // `PairingWizardView::on_focus`'s identical rationale
                    // for the `NothingFound` re-scan case) and folds the
                    // radio-session record alongside queuing the command.
                    start_scan(&model_for_activate, &commands_for_activate, ScanOwner::Device);
                    let phase = Rc::clone(&wizard_phase_for_activate);
                    let model = Rc::clone(&model_for_activate);
                    let commands = Rc::clone(&commands_for_activate);
                    return Action::PushView(Box::new(move || build_wizard_screen(phase, model, commands)));
                }
                let commands = Rc::clone(&commands_for_activate);
                return Action::PushView(Box::new(move || build_forget_picker_screen(paired_for_full, commands)));
            }
            // A real device row: resolve the key back to a live
            // `PairedDevice` against the model at press time -- this is
            // the whole point of `on_activate_key` over the old index-
            // based callback (see its own doc comment). A key that no
            // longer resolves (the device was forgotten between the last
            // render and this press) is a real but narrow race; `Action::
            // None` is the harmless fallback rather than a panic, same
            // shape every other "structurally rare, not unreachable" arm
            // in this crate uses.
            let (device, connected_addr) = {
                let model = model_for_activate.borrow();
                (model.paired.iter().find(|d| ListItemKey::from(d.addr) == key).cloned(), model.connected_addr)
            };
            let Some(device) = device else {
                return Action::None;
            };
            if Some(device.addr) == connected_addr {
                // A on the connected row: no reconnect to do -- push the
                // real device page.
                return push_device_page(&device, &model_for_activate, &presets_for_activate, &commands_for_activate, &wizard_phase_for_activate);
            }
            if !device.bonded {
                // Keyless: no connect yet -- ask for pairing mode first.
                return push_repair_prompt(&device, &model_for_activate, &commands_for_activate, &wizard_phase_for_activate);
            }
            // A on any other paired row: switch to it.
            push_connect_wizard(WIZARD_TITLE, &device, &model_for_activate, &commands_for_activate, &wizard_phase_for_activate)
        })
        .with_selected_identity(prev_key, prev_index);
    let list = if let Some(top) = prev_scroll_top { list.with_scroll_top(top) } else { list };

    let view = DevicesListView {
        list,
        model: Rc::clone(model),
        presets: Rc::clone(presets),
        commands: Rc::clone(commands),
        wizard_phase: Rc::clone(wizard_phase),
        projection_key,
    };
    Screen::new(DEVICES_TITLE, vec![Box::new(view)]).with_id(ScreenId::Devices)
}

/// Pushes `device`'s page (A on the connected row, Y on any saved row).
fn push_device_page(
    device: &PairedDevice,
    model: &ModelHandle,
    presets: &Rc<RefCell<PresetStore>>,
    commands: &Rc<RefCell<VecDeque<Command>>>,
    wizard_phase: &Rc<RefCell<WizardPhase>>,
) -> Action {
    let addr = device.addr;
    let fallback_title = paired_device_label(device);
    let model = Rc::clone(model);
    let presets = Rc::clone(presets);
    let commands = Rc::clone(commands);
    let wizard_phase = Rc::clone(wizard_phase);
    Action::PushView(Box::new(move || {
        // The device we just resolved cannot have vanished between that
        // read and this closure running on the very same press --
        // structurally unreachable, but a same-titled empty screen is a
        // harmless fallback rather than a panic if it ever is.
        build_device_page_screen(&model, addr, &presets, &commands, &wizard_phase).unwrap_or_else(|| Screen::new(fallback_title, vec![]))
    }))
}

/// Connects to a bonded saved device and pushes the wizard straight into
/// `Connecting`, which owns progress, failure, retry and B-cancel. Shared by
/// A on a Devices row and X on a device page.
pub(in crate::app) fn push_connect_wizard(
    title: impl Into<String>,
    device: &PairedDevice,
    model: &ModelHandle,
    commands: &Rc<RefCell<VecDeque<Command>>>,
    wizard_phase: &Rc<RefCell<WizardPhase>>,
) -> Action {
    connect(model, commands, device.addr, truncate_device_name(&device.name), ConnectInitiator::Device);
    *wizard_phase.borrow_mut() = WizardPhase::connecting_pending(device.addr, ConnectStep::Connecting);
    let title = title.into();
    let phase = Rc::clone(wizard_phase);
    let model = Rc::clone(model);
    let commands = Rc::clone(commands);
    Action::PushView(Box::new(move || build_wizard_screen_titled(title, phase, model, commands)))
}

/// Pushes the "put in pairing mode" prompt for a keyless device (see
/// `WizardPhase::RepairPrompt`). Nothing is queued until A there.
pub(in crate::app) fn push_repair_prompt(
    device: &PairedDevice,
    model: &ModelHandle,
    commands: &Rc<RefCell<VecDeque<Command>>>,
    wizard_phase: &Rc<RefCell<WizardPhase>>,
) -> Action {
    *wizard_phase.borrow_mut() = WizardPhase::RepairPrompt { addr: device.addr };
    let phase = Rc::clone(wizard_phase);
    let model = Rc::clone(model);
    let commands = Rc::clone(commands);
    let title = paired_device_label(device);
    Action::PushView(Box::new(move || build_wizard_screen_titled(title, phase, model, commands)))
}

/// Wraps [`VerticalList`] to add the Devices screen's X action ("X opens
/// a forget confirm") and Y action (open the selected saved device's page,
/// connected or not) on top of it -- `VerticalList` itself has no
/// opinion about `ShortcutX`/`ShortcutY` (see `crate::input::NavIntent::
/// ShortcutX`'s doc comment), so this is the same "small wrapper widget
/// intercepts one `NavIntent` variant, delegates the rest" shape
/// `crate::render::wizard::PairingWizardView` already uses for its own
/// phase-specific `ShortcutX` handling.
///
/// As of bead `pico-link-bgnd` M2, long-lived for as long as Devices stays
/// on the navigator's stack -- [`Widget::sync`] re-projects `list`'s rows
/// from `model` **in place** via [`VerticalList::set_items`] every frame
/// Devices is on top of the stack, instead of [`build_devices_screen`]
/// being re-invoked on every model change (contrast the module's own
/// pre-M2 doc history, and see `render::home`'s M1 for the identical
/// shape on the root screen). `ShortcutX` and `chrome_contribution` below
/// resolve the selected row back to a live [`PairedDevice`] by
/// [`ListItemKey`] identity against `model` at the moment they run,
/// rather than from a `row_devices` snapshot parallel to `list` -- the
/// same "resolve by key against the live model, not a captured index"
/// rule `on_activate_key`'s own doc comment states.
struct DevicesListView {
    list: VerticalList,
    /// The live model handle, read fresh by [`Self::sync`] every frame and
    /// by `on_intent`'s `ShortcutX` arm at press time -- see
    /// [`crate::app::ModelHandle`]'s doc comment for the borrow rule.
    model: ModelHandle,
    presets: Rc<RefCell<PresetStore>>,
    commands: Rc<RefCell<VecDeque<Command>>>,
    wizard_phase: Rc<RefCell<WizardPhase>>,
    /// The last [`PaintKey`]-shaped hash of every model field this view
    /// reads (`model.connected_addr` plus each paired device's `addr`/
    /// `name`/`mru_seq`) -- see [`Self::projection_key`]'s own doc comment.
    /// [`Self::sync`] recomputes this every frame and only calls
    /// [`VerticalList::set_items`] when it changed: an allocation-saving
    /// skip, not a correctness dependency -- `set_items` is itself
    /// selection-preserving, so calling it unconditionally would still be
    /// correct, just wasteful on every one of the ~20 frames/s while
    /// streaming that carry no Devices-relevant change at all.
    projection_key: PaintKey,
}

impl DevicesListView {
    /// Builds this screen's rows from a live `&BtModel` read: the connected
    /// device (if any) pinned first, sublabelled `Connected`; then every
    /// other paired device, MRU-descending, sublabelled `Paired`; then
    /// `Pair new headphones` last. See [`build_devices_screen`]'s doc
    /// comment for the product rule this implements. Shared between the
    /// screen's initial construction and every subsequent [`Self::sync`]
    /// call, so the two can never drift into building rows two different
    /// ways.
    fn build_items(model: &BtModel) -> Vec<ListItem> {
        let connected = model.connected_addr.and_then(|addr| model.paired.iter().find(|d| d.addr == addr));
        let mut others: Vec<(usize, &PairedDevice)> =
            model.paired.iter().filter(|d| Some(d.addr) != model.connected_addr).enumerate().collect();
        // Unstable sort (no 4 KB driftsort frame on the main stack, fl24.2);
        // the index tiebreak keeps the stable order for equal `mru_seq`.
        others.sort_unstable_by_key(|(i, d)| (core::cmp::Reverse(d.mru_seq), *i));
        let others = others.into_iter().map(|(_, d)| d);

        let mut ordered: Vec<&PairedDevice> = Vec::with_capacity(model.paired.len());
        if let Some(device) = connected {
            ordered.push(device);
        }
        ordered.extend(others);

        let mut items: Vec<ListItem> = ordered
            .iter()
            .map(|device| {
                let connected_row = Some(device.addr) == model.connected_addr;
                let keyless = !device.bonded && !connected_row;
                let sublabel = if keyless {
                    NEEDS_PAIRING_SUBLABEL
                } else {
                    "Saved"
                };
                // `Verb::Open`: every paired row pushes a deeper screen --
                // device detail for the connected row, the wizard's
                // `Connecting` phase for any other.
                // A keyless row's A opens the re-pair prompt, so it is
                // labelled `pair` (bead `pico-link-vu67.3`).
                let item = ListItem::new(paired_device_label(device));
                let item = if connected_row { item.with_ok_sublabel("Connected") } else { item.with_sublabel(sublabel) };
                item.with_key(ListItemKey::from(device.addr))
                    .with_verb(if keyless { Verb::Pair } else { Verb::Open })
            })
            .collect();
        // `Verb::Pair`: begins pairing -- including at the 8-device cap,
        // where the forget-picker is the app making room, not a different
        // intent.
        let pair_new = ListItem::new("Pair new headphones").with_key(PAIR_NEW_ROW_KEY).with_verb(Verb::Pair);
        // Bead `pico-link-ltvh`: say why pairing cannot work.
        items.push(if model.controller_unresponsive { pair_new.with_sublabel("Bluetooth chip not responding") } else { pair_new });
        items
    }

    /// A cheap, total summary of every field [`Self::build_items`] reads
    /// from `model` -- `model.connected_addr` plus each paired device's
    /// `addr`/`name`/`mru_seq`, in `model.paired`'s own storage order
    /// (stable between events; MRU re-sorting only happens inside
    /// `build_items` itself, not to the underlying `Vec`). Reuses
    /// [`PaintKey`]'s fold mechanism purely as a cheap allocation-free
    /// hash accumulator -- this is a **projection key** (design
    /// `.planning/design/2026-09-24-live-widgets-retire-refresh-stack.md`
    /// §5's R2 vocabulary: "everything the view READS"), never compared
    /// against anything a widget draws, and never itself returned from
    /// [`Widget::paint_key`]/[`Widget::paint_plan`] -- folding it in
    /// there would be exactly R2's "fold a projection key into a paint
    /// key" mistake this design explicitly forbids.
    fn projection_key(model: &BtModel) -> PaintKey {
        let mut key = PaintKey::of(DEVICES_PROJECTION_SEED).fold(u64::from(model.connected_addr.is_some()));
        if let Some(addr) = model.connected_addr {
            for byte in addr {
                key = key.fold(u64::from(byte));
            }
        }
        key = key.fold(u64::from(model.controller_unresponsive));
        key = key.fold(model.paired.len() as u64);
        for device in &model.paired {
            for byte in device.addr {
                key = key.fold(u64::from(byte));
            }
            key = key.fold_str(&device.name);
            key = key.fold(u64::from(device.mru_seq));
            key = key.fold(u64::from(device.bonded));
        }
        key
    }

    /// Resolves the selected row's [`ListItemKey`] back to a live
    /// [`PairedDevice`] against `model` -- shared by `on_intent`'s
    /// `ShortcutX` arm and `chrome_contribution` below, both of which need
    /// "is a real (forgettable) device row selected, and if so which one"
    /// resolved the same way. `None` for the fixed "Pair new headphones"
    /// row (whose key is [`PAIR_NEW_ROW_KEY`], never a real device's) or
    /// for a key that no longer resolves (a narrow forget-race, same
    /// "structurally rare, not unreachable" shape [`build_devices_screen`]'s
    /// activation closure documents).
    fn selected_device(&self) -> Option<PairedDevice> {
        let key = self.list.selected_key()?;
        if key == PAIR_NEW_ROW_KEY {
            return None;
        }
        self.model.borrow().paired.iter().find(|d| ListItemKey::from(d.addr) == key).cloned()
    }
}

impl Widget for DevicesListView {
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
        self.list.measure(constraints, ctx)
    }

    fn is_focusable(&self) -> bool {
        self.list.is_focusable()
    }

    /// Forwards `list`'s own answer -- see `Widget::activation`'s doc
    /// comment on why a wrapper must forward this rather than let the
    /// default `None` silently swallow it.
    fn activation(&self) -> Option<Verb> {
        self.list.activation()
    }

    /// Re-reads the live model and updates `list`'s rows **in place** via
    /// [`VerticalList::set_items`] whenever [`Self::projection_key`]
    /// changed since the last call -- see this struct's own doc comment
    /// and [`Self::projection_key`]'s for the skip-is-an-optimization-not-
    /// a-correctness-dependency rule. Called once per frame Devices is on
    /// top of the navigator's stack, before `render`/`on_intent` (see
    /// `Navigator::sync_top`'s doc comment).
    fn sync(&mut self, _ctx: &RenderCtx) {
        let model = self.model.borrow();
        let key = Self::projection_key(&model);
        if key != self.projection_key {
            let items = Self::build_items(&model);
            drop(model);
            self.list.set_items(items);
            self.projection_key = key;
        }
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        self.list.on_focus(event)
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        if intent == NavIntent::ShortcutX {
            return match self.selected_device() {
                Some(device) => {
                    let addr = device.addr;
                    let label = paired_device_label(&device);
                    let commands = Rc::clone(&self.commands);
                    Action::PushView(Box::new(move || build_forget_confirm_from_list(addr, &label, commands)))
                }
                // Either the fixed "Pair new headphones" row (nothing to
                // forget) or a vanished-between-frames key (see
                // `Self::selected_device`'s doc comment).
                None => Action::None,
            };
        }
        if intent == NavIntent::ShortcutY {
            return match self.selected_device() {
                Some(device) => push_device_page(&device, &self.model, &self.presets, &self.commands, &self.wizard_phase),
                None => Action::None,
            };
        }
        self.list.on_intent(intent)
    }

    fn chrome_contribution(&self, _ctx: &RenderCtx) -> Option<ChromeContribution> {
        let saved = self.selected_device().is_some();
        let label = |word: &str| if saved { ButtonLabel::Live(String::from(word)) } else { ButtonLabel::Inert };
        Some(ChromeContribution { x: Some(label("forget")), y: Some(label("info")), ..ChromeContribution::default() })
    }

    fn selected_index(&self) -> Option<usize> {
        Some(self.list.selected_index())
    }

    fn selected_key(&self) -> Option<ListItemKey> {
        self.list.selected_key()
    }

    /// Forwards `list`'s own answer — see `Widget::scroll_top`'s doc
    /// comment on why a wrapper must forward this rather than let the
    /// default `None` silently swallow it (the same hazard
    /// `redraw_after` below already guards against).
    fn scroll_top(&self) -> Option<usize> {
        self.list.scroll_top()
    }

    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        self.list.paint_plan(area, ctx)
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        self.list.render(area, ctx, target)
    }

    /// Forwards `list`'s own answer -- without this the default (`None`)
    /// would swallow it. `VerticalList` has no time-driven
    /// content today, but the wrapper must not be the thing that silently
    /// drops a future one under the dirty gate.
    fn redraw_after(&self, ctx: &RenderCtx) -> Option<core::time::Duration> {
        self.list.redraw_after(ctx)
    }
}

/// The pick-one-to-forget screen: reached only when `Pair new headphones`
/// is activated while `paired.len() == MAX_PAIRED_DEVICES` -- fullness
/// discovered and resolved entirely before any radio work. Every row
/// pushes the same confirmation a device row's X
/// action does.
const FORGET_PICKER_TITLE: &str = "Pick one to forget";

/// Sublabel for a remembered device with no link key (bead
/// `pico-link-vu67.3`).
const NEEDS_PAIRING_SUBLABEL: &str = "Needs pairing";

fn build_forget_picker_screen(paired: Vec<PairedDevice>, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    let items: Vec<ListItem> =
        paired
            .iter()
            .map(|device| {
                let item = ListItem::new(paired_device_label(device)).with_key(ListItemKey::from(device.addr));
                if device.bonded {
                    item
                } else {
                    item.with_sublabel(NEEDS_PAIRING_SUBLABEL)
                }
            })
            .collect();
    let paired_for_activate = paired;
    let list = VerticalList::new(items).on_activate_index(Verb::Select, move |index| {
        if let Some(device) = paired_for_activate.get(index) {
            let addr = device.addr;
            let label = paired_device_label(device);
            let commands = Rc::clone(&commands);
            return Action::PushView(Box::new(move || build_forget_confirm_from_list(addr, &label, commands)));
        }
        Action::None
    });
    Screen::new(FORGET_PICKER_TITLE, vec![Box::new(list)])
}

/// The forget-confirmation screen (the Devices X action, the
/// pick-one-to-forget flow above and the device page's Forget row). A queues
/// [`Command::ForgetDevice`], B keeps. `core` does not remove `addr` from
/// [`BtModel::paired`] itself (see that command's doc comment for the
/// single-writer rule this preserves).
const FORGET_CONFIRM_TITLE: &str = "Forget device?";
/// Effects are global presets and survive; the device's own record, with its
/// assignment and settings, does not.
const FORGET_CONFIRM_BODY: &str = "Its pairing and settings are removed. Effects stay.";

pub(in crate::app) fn build_forget_confirm_screen(addr: DeviceAddr, label: &str, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    Screen::new(FORGET_CONFIRM_TITLE, vec![Box::new(forget_confirm_view(addr, label, commands))])
}

/// The same, naming the device in the status line: for the routes where the
/// crumb does not already.
fn build_forget_confirm_from_list(addr: DeviceAddr, label: &str, commands: Rc<RefCell<VecDeque<Command>>>) -> Screen {
    let view = forget_confirm_view(addr, label, commands).with_status_title(label);
    Screen::new(FORGET_CONFIRM_TITLE, vec![Box::new(view)])
}

fn forget_confirm_view(addr: DeviceAddr, label: &str, commands: Rc<RefCell<VecDeque<Command>>>) -> ConfirmView {
    ConfirmView::new(format!("Forget {label}?"), FORGET_CONFIRM_BODY, Verb::Forget, move || {
        forget(&commands, addr);
        Action::PopView
    })
}

#[cfg(test)]
mod tests {
    use crate::app::test_support::{open_devices, show_confirm, upsert};
    use crate::app::{App, Event, LinkState};
    use crate::input::NavIntent;

    use super::*;

    // --- Selection carried by identity, not index ---
    //
    // These prove the selection resolves to the *same device address* (not
    // just the same index), across three cases: reordering by a fresh
    // `mru_seq`, an update-in-place rename, and a forgotten device
    // vanishing.

    #[test]
    fn selecting_a_paired_device_survives_reordering_identified_by_address_not_just_index() {
        let mut app = App::new(240, 240);
        let device_a = [1, 1, 1, 1, 1, 1];
        app.handle_event(upsert(device_a, "Device A", 1));
        open_devices(&mut app);

        // Devices rows: 0 = Device A, 1 = "Pair new headphones" -- default
        // selection starts at row 0, already Device A.
        assert_eq!(app.devices_selected_index_for_test(), Some(0));
        assert_eq!(app.model().paired[0].addr, device_a);

        // Two more devices, with HIGHER mru_seq, push Device A down the list.
        app.handle_event(upsert([2, 2, 2, 2, 2, 2], "Device B", 5));
        app.handle_event(upsert([3, 3, 3, 3, 3, 3], "Device C", 6));
        // Bead `pico-link-bgnd` M2: `DevicesListView` is long-lived and only
        // re-projects its rows from the model at `Widget::sync` time (see
        // `Navigator::sync_top`'s doc comment) -- a bare `handle_event` with
        // no following `render`/`handle_input` leaves it stale by design, so
        // a render is needed here to observe the reordering.
        app.render();

        // Rows now: 0 = C (6), 1 = B (5), 2 = A (1), 3 = Pair new.
        let selected = app.devices_selected_index_for_test().expect("a device must still be selected");
        assert_eq!(selected, 2, "the selection must follow Device A's address even though it moved rows");
    }

    #[test]
    fn a_paired_device_upserted_for_a_known_addr_updates_its_row_in_place() {
        let mut app = App::new(240, 240);
        let addr = [7, 7, 7, 7, 7, 7];
        app.handle_event(upsert(addr, "", 1)); // nameless first report
        open_devices(&mut app);

        assert_eq!(app.devices_selected_index_for_test(), Some(0));

        // The name resolves later, same address, higher mru_seq.
        app.handle_event(upsert(addr, "Sony WH-1000XM5", 2));
        app.render(); // bead pico-link-bgnd M2: sync runs at render time, not fold time.

        assert_eq!(app.model().paired.len(), 1, "a re-upsert for a known addr must update the existing row, not append a second one");
        assert_eq!(app.model().paired[0].name, "Sony WH-1000XM5");
        assert_eq!(app.devices_selected_index_for_test(), Some(0), "the update must not disturb the selection");
    }

    #[test]
    fn forgetting_the_selected_paired_device_clamps_selection_instead_of_resetting_to_row_zero() {
        let mut app = App::new(240, 240);
        let addr_a = [1, 1, 1, 1, 1, 1];
        let addr_b = [2, 2, 2, 2, 2, 2];
        app.handle_event(upsert(addr_a, "Device A", 2));
        app.handle_event(upsert(addr_b, "Device B", 1));
        open_devices(&mut app);

        // Rows: 0 = A, 1 = B, 2 = Pair new. Select B.
        app.handle_input(vec![NavIntent::Down]);
        assert_eq!(app.devices_selected_index_for_test(), Some(1));

        app.handle_event(Event::PairedDeviceForgotten { addr: addr_b });
        app.render(); // bead pico-link-bgnd M2: sync runs at render time, not fold time.

        // Only Device A and "Pair new headphones" remain (rows 0 and 1);
        // B's key is gone, so `with_selected_identity` falls back to
        // clamping the previous index (1) into the new list's bounds --
        // landing on row 1, not snapping back past it to row 0.
        assert_eq!(
            app.devices_selected_index_for_test(),
            Some(1),
            "losing the selected row must clamp to the nearest surviving row, not reset to row 0"
        );
        assert!(app.model().paired.iter().all(|d| d.addr != addr_b), "the forgotten device must be gone from the model");
    }

    // --- The Devices screen's own behaviors ---

    #[test]
    fn the_connected_row_pins_first_and_a_pushes_its_device_detail_screen() {
        let mut app = App::new(240, 240);
        let addr = [4, 4, 4, 4, 4, 4];
        app.handle_event(upsert(addr, "Connected Cans", 1));
        open_devices(&mut app);

        app.handle_event(Event::LinkStateChanged(LinkState::Connected));
        let seq_for_test_1031 = app.seed_connect_attempt_for_test(addr);
        app.handle_event(Event::ConnectSucceeded { addr, degraded: false, seq: seq_for_test_1031 });
        app.poll_command(); // drain PersistDevice
        // C echoes the upsert once the persist write actually lands --
        // this is what actually refreshes the Devices screen's pinned row.
        app.handle_event(upsert(addr, "Connected Cans", 2));

        // The only paired device, now connected, pins at row 0; "Pair new
        // headphones" is row 1.
        assert_eq!(app.devices_selected_index_for_test(), Some(0));
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "Connected Cans", "A on the connected row must push its device-detail screen");
    }

    #[test]
    fn selecting_a_paired_non_connected_row_queues_connect_and_pushes_the_wizard_at_connecting() {
        let mut app = App::new(240, 240);
        let addr = [5, 5, 5, 5, 5, 5];
        app.handle_event(upsert(addr, "Headphones", 1));
        open_devices(&mut app);

        app.handle_input(vec![NavIntent::Select]); // row 0: the sole paired (not-connected) device
        assert_eq!(app.navigator_depth(), 3, "selecting a paired row must push the wizard");
        assert!(
            matches!(app.wizard_phase_for_test(), WizardPhase::Connecting { addr: a, step: ConnectStep::Connecting, .. } if a == addr),
            "the wizard must enter straight into Connecting for this device"
        );
        app.expect_connect_command_for_test(addr, "Headphones");
    }

    #[test]
    fn pair_new_headphones_opens_the_wizard_when_under_capacity() {
        let mut app = App::new(240, 240);
        open_devices(&mut app); // no paired devices -- the sole row is "Pair new headphones"

        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.navigator_depth(), 3, "under capacity, Pair new headphones must open the wizard");
        assert_eq!(app.poll_command(), Some(Command::StartScan));
    }

    #[test]
    fn pair_new_headphones_opens_the_forget_picker_when_at_capacity() {
        let mut app = App::new(240, 240);
        for i in 0..8u8 {
            app.handle_event(upsert([i; 6], "Device", u32::from(i)));
        }
        open_devices(&mut app);

        // Rows: 8 paired devices (MRU-descending) then "Pair new
        // headphones" at index 8 -- gated on capacity *before* any radio
        // work.
        app.handle_input(vec![
            NavIntent::Down,
            NavIntent::Down,
            NavIntent::Down,
            NavIntent::Down,
            NavIntent::Down,
            NavIntent::Down,
            NavIntent::Down,
            NavIntent::Down,
        ]);
        assert_eq!(app.devices_selected_index_for_test(), Some(8));

        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.navigator_depth(), 3, "at capacity, Pair new headphones must open a picker screen, not the wizard");
        assert_eq!(app.poll_command(), None, "no StartScan should be queued when gated by capacity");
    }

    #[test]
    fn x_on_a_paired_row_opens_forget_confirm_and_confirming_queues_forget_device() {
        let mut app = App::new(240, 240);
        let addr = [6, 6, 6, 6, 6, 6];
        app.handle_event(upsert(addr, "Cans", 1));
        open_devices(&mut app);

        app.handle_input(vec![NavIntent::ShortcutX]);
        assert_eq!(app.navigator_depth(), 3, "X on a paired row must push the forget-confirm screen");

        assert_eq!(app.poll_command(), None, "opening the confirmation forgets nothing");
        show_confirm(&mut app);
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), Some(Command::ForgetDevice { addr }));
        assert_eq!(app.navigator_depth(), 2, "confirming must pop back to Devices");
    }

    #[test]
    fn b_on_the_forget_confirm_keeps_the_device() {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([6; 6], "Cans", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::ShortcutX, NavIntent::Back]);
        assert_eq!(app.navigator_depth(), 2);
        assert_eq!(app.poll_command(), None);
    }

    #[test]
    fn a_double_press_cannot_forget_a_device_before_the_card_has_been_seen() {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([6; 6], "Cans", 1));
        open_devices(&mut app);
        // One batch, as `pl_ui_input` delivers it: nothing is drawn between.
        app.handle_input(vec![NavIntent::ShortcutX, NavIntent::Select, NavIntent::Select]);
        // The firmware loop's order from here: input, tick, render.
        app.tick(1_000_000);
        app.render();
        app.handle_input(vec![NavIntent::Select]);
        app.tick(1_200_000);
        app.render();
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), None);
        assert_eq!(app.navigator_depth(), 3, "the card is still up");

        // A device event while it waits must not rebuild the card and restart it.
        app.handle_event(upsert([7; 6], "Buds", 2));
        app.tick(1_300_000);
        app.render();
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), Some(Command::ForgetDevice { addr: [6; 6] }));
    }

    #[test]
    fn waking_the_display_restarts_the_confirm_dwell() {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([6; 6], "Cans", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::ShortcutX]);
        show_confirm(&mut app);
        // Long asleep, then the press that wakes and a quick second one.
        app.tick(60_000_000);
        app.handle_wake_input(&[NavIntent::Select]);
        app.tick(60_100_000);
        app.render();
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), None);
        app.tick(60_400_000);
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.poll_command(), Some(Command::ForgetDevice { addr: [6; 6] }));
    }

    #[test]
    fn x_on_the_pair_new_row_does_nothing() {
        let mut app = App::new(240, 240);
        open_devices(&mut app); // no paired devices -- the sole row is "Pair new headphones"

        app.handle_input(vec![NavIntent::ShortcutX]);
        assert_eq!(app.navigator_depth(), 2, "X on the fixed Pair-new row must be a no-op");
    }

    #[test]
    fn the_forget_body_is_two_lines_with_no_lone_word_on_either_panel() {
        for width in [240, 320] {
            let chrome = crate::render::compute_chrome(embedded_graphics::prelude::Size::new(width, 240));
            let fits = crate::render::confirm::text_width(chrome.content.size.width);
            let lines = crate::render::text::face(crate::render::text::Role::Small).wrap(FORGET_CONFIRM_BODY, fits, 3);
            assert_eq!(lines.len(), 2, "{width}: {lines:?}");
            assert!(lines[1].contains(' '), "{width}: {lines:?}");
        }
    }

    #[test]
    fn a_nameless_paired_device_renders_the_unknown_device_fallback_label() {
        let device = PairedDevice { addr: [0xAA, 0xBB, 0xCC, 0x11, 0x22, 0x33], name: String::new(), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: true };
        assert_eq!(paired_device_label(&device), "(unknown device) 11:22:33");
    }

    // --- pico-link-bgnd M2: Devices is long-lived, not rebuilt ---

    /// The design's T3 shape (`.planning/design/2026-09-24-live-widgets-
    /// retire-refresh-stack.md`, mirroring `pico-link-bgnd` M1's
    /// `home_level_event_does_not_damage_the_whole_frame_or_the_title_bar`
    /// in `crate::app::tests`): before this bead, `ScreenId::Devices`
    /// returned `Refresh::Rebuild`, which always went through `Navigator::
    /// replace_at` and therefore always forced `force_full_damage` -- a
    /// device's name resolving would repaint the ENTIRE frame, title bar
    /// included, even though nothing about the title bar changed. Fails on
    /// pre-M2 `main`; passes once `ScreenId::Devices` returns `Refresh::
    /// Keep` and `DevicesListView::sync` updates `list` in place.
    #[test]
    fn a_paired_device_rename_does_not_force_a_whole_frame_repaint() {
        use embedded_graphics::prelude::{OriginDimensions, Point};
        use embedded_graphics::primitives::Rectangle;

        let mut app = App::new(240, 240);
        let addr = [11, 11, 11, 11, 11, 11];
        app.handle_event(upsert(addr, "Cans", 1));
        open_devices(&mut app);
        // Establish a clean baseline -- the very first render of a freshly
        // pushed screen is always a full-frame cache miss (`Screen::
        // render`'s `cache_miss` branch), so it proves nothing about the
        // rename event's own damage on its own.
        app.render();

        app.handle_event(upsert(addr, "Renamed Cans", 2));
        let output = app.render();
        let whole_frame = Rectangle::new(Point::zero(), output.size());

        assert_ne!(
            output.damage.bounding(), whole_frame,
            "a paired-device rename must not force the whole frame to repaint -- Devices is being rebuilt, not kept live"
        );
        assert!(
            output.damage.bounding().top_left.y >= i32::try_from(crate::render::chrome::TITLE_BAR_HEIGHT).expect("TITLE_BAR_HEIGHT is a small constant, fits in i32"),
            "the title bar must not repaint on a Devices content change: damage={:?}",
            output.damage
        );
    }

    /// Proves the list actually reflects a live model change (the
    /// complement to the damage test above, which only proves the SCOPE of
    /// the repaint, not that anything repainted at all): a device's label
    /// updates on screen without the screen having been popped/re-pushed.
    #[test]
    fn a_paired_device_rename_is_reflected_in_the_rendered_label() {
        use crate::render::theme;

        let mut app = App::new(240, 240);
        let addr = [12, 12, 12, 12, 12, 12];
        app.handle_event(upsert(addr, "Old Name", 1));
        open_devices(&mut app);
        app.render();

        app.handle_event(upsert(addr, "New Name", 2));
        let output = app.render();
        // A crude but real pixel-presence check, same technique
        // `test_support::assert_home_hero_renders_connected` uses: the row
        // is selected/focused, so it paints in the selection-fill ink, not
        // `TEXT_PRIMARY` -- confirm some non-background ink is present in
        // the damaged region rather than asserting a specific glyph.
        assert!(
            output.pixels().any(|p| p.0.y >= output.damage.bounding().top_left.y && p.1 != theme::BACKGROUND),
            "the renamed row must actually repaint something inside the damaged region"
        );
    }

    /// Proves focus/scroll survive [`VerticalList::set_items`] rather than
    /// being reset by a rebuild -- with 8 paired devices plus the fixed
    /// "Pair new headphones" row, the list must actually scroll on a 240px
    /// panel; an unrelated field resolving on a device that is NOT the
    /// selected one must not reset either the scroll position or the
    /// selected row.
    #[test]
    fn scroll_and_selection_survive_an_in_place_update_from_a_scrolled_position() {
        let mut app = App::new(240, 240);
        for i in 0..8u8 {
            app.handle_event(upsert([i; 6], "Device", u32::from(i)));
        }
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::Down; 8]); // lands on the fixed "Pair new headphones" row (index 8)
        app.render();

        let scroll_before = app.devices_scroll_top_for_test().expect("a scrolled Devices list must report a scroll-top row");
        assert!(scroll_before > 0, "8 devices plus Pair-new on a 240px panel must actually need to scroll for this test to prove anything");
        assert_eq!(app.devices_selected_index_for_test(), Some(8));

        // Device 0's name resolves -- an unrelated field change, not a
        // reorder or removal.
        app.handle_event(upsert([0; 6], "Resolved Name", 0));
        app.render();

        assert_eq!(
            app.devices_scroll_top_for_test(),
            Some(scroll_before),
            "an unrelated model change must not reset the scroll position"
        );
        assert_eq!(
            app.devices_selected_index_for_test(),
            Some(8),
            "an unrelated model change must not disturb the selected row"
        );
    }

    fn keyless(addr: DeviceAddr, name: &str, mru_seq: u32) -> Event {
        Event::PairedDeviceUpserted(PairedDevice { addr, name: String::from(name), mru_seq, codec_id: 0, codecs: 0, ldac_quality: 3, preset_id: 5, bonded: false })
    }

    #[test]
    fn keyless_row_reads_needs_pairing_with_the_pair_verb_and_bonded_row_is_unchanged() {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([1; 6], "Bonded", 2));
        app.handle_event(keyless([2; 6], "Restored", 1));
        let items = DevicesListView::build_items(&app.model());
        assert_eq!(items[0].sublabel.as_deref(), Some("Saved"));
        assert_eq!(items[0].verb_override(), Some(Verb::Open));
        assert_eq!(items[1].sublabel.as_deref(), Some("Needs pairing"));
        assert_eq!(items[1].verb_override(), Some(Verb::Pair));
    }

    #[test]
    fn bonded_flag_is_folded_into_the_projection_key_so_the_row_updates() {
        let mut app = App::new(240, 240);
        app.handle_event(keyless([2; 6], "Restored", 1));
        let before = DevicesListView::projection_key(&app.model());
        app.handle_event(upsert([2; 6], "Restored", 1));
        let after = DevicesListView::projection_key(&app.model());
        assert_ne!(before, after, "bonded flipping alone must change the projection key");
    }

    #[test]
    fn a_on_a_keyless_row_opens_the_repair_prompt_and_queues_nothing_until_a_again() {
        let mut app = App::new(240, 240);
        let addr = [7; 6];
        app.handle_event(keyless(addr, "Restored", 1));
        open_devices(&mut app);

        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.navigator_depth(), 3);
        assert_eq!(app.current_screen_title(), "Restored");
        assert_eq!(app.wizard_phase_for_test(), WizardPhase::RepairPrompt { addr });
        assert_eq!(app.poll_command(), None, "the prompt must not page the headphones");

        app.handle_input(vec![NavIntent::Select]);
        app.expect_connect_command_for_test(addr, "Restored");
        assert!(matches!(app.wizard_phase_for_test(), WizardPhase::Connecting { addr: a, .. } if a == addr));
        assert!(app.model().repair_attempt);
    }

    #[test]
    fn b_on_the_repair_prompt_returns_to_devices_without_sending_anything() {
        let mut app = App::new(240, 240);
        app.handle_event(keyless([7; 6], "Restored", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::Select]);
        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.navigator_depth(), 2);
        assert_eq!(app.poll_command(), None);
    }

    #[test]
    fn a_connect_to_a_bonded_device_is_not_a_repair_attempt() {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([8; 6], "Cans", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::Select]);
        assert!(!app.model().repair_attempt);
    }

    // --- Y: the selected saved device's page ---

    #[test]
    fn y_on_a_disconnected_row_opens_its_page_without_connecting_and_b_returns() {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([6; 6], "Cans", 1));
        open_devices(&mut app);

        app.handle_input(vec![NavIntent::ShortcutY]);
        assert_eq!(app.current_screen_title(), "Cans");
        assert_eq!(app.poll_command(), None, "Y only looks");

        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.current_screen_title(), DEVICES_TITLE);
    }

    #[test]
    fn y_is_inert_on_pair_new_headphones() {
        let mut app = App::new(240, 240);
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::ShortcutY]);
        assert_eq!(app.navigator_depth(), 2);
        assert_eq!(app.poll_command(), None);
    }

    #[test]
    fn x_on_a_keyless_devices_page_asks_for_pairing_mode_before_connecting() {
        let mut app = App::new(240, 240);
        let keyless = PairedDevice { addr: [7; 6], name: String::from("Cans"), mru_seq: 1, codec_id: 0, codecs: 0, ldac_quality: 0, preset_id: 0, bonded: false };
        app.handle_event(Event::PairedDeviceUpserted(keyless));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::ShortcutY]);

        app.handle_input(vec![NavIntent::ShortcutX]);
        assert_eq!(app.navigator_depth(), 4, "the pairing-mode prompt sits on the page");
        assert_eq!(app.poll_command(), None, "nothing connects until A");
        app.handle_input(vec![NavIntent::Select]);
        app.expect_connect_command_for_test([7; 6], "Cans");
    }

    #[test]
    fn forgetting_a_disconnected_device_with_its_picker_open_unwinds_to_devices() {
        let mut app = App::new(240, 240);
        app.handle_event(upsert([6; 6], "Cans", 1));
        open_devices(&mut app);
        app.handle_input(vec![NavIntent::ShortcutY]);
        app.handle_input(vec![NavIntent::Down, NavIntent::Select]); // EFFECT picker
        assert_eq!(app.navigator_depth(), 4);

        app.handle_event(Event::PairedDeviceForgotten { addr: [6; 6] });
        app.render();
        assert_eq!(app.current_screen_title(), DEVICES_TITLE);
        assert_eq!(app.navigator_depth(), 2);
    }
}
