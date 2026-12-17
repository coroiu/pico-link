use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::convert::Infallible;
use core::time::Duration;

use embedded_graphics::prelude::Size;
use embedded_graphics::primitives::Rectangle;

use crate::render::theme::Tone;
use crate::audio::{AbrFloor, CushionPolicy};
use crate::input::NavIntent;
use crate::np_settings::{IdleViewDelay, NowPlayingSettings, ViewBright, ViewStyle};
use crate::power::{DisplaySettings, SaverBright, SaverSpeed, ScreenBrightness, ScreensaverMode, ScreensaverTimeout};
use crate::render::Instant;
use crate::render::{Canvas, Action, ChromeContribution, FieldList, FieldRow, FocusEvent, ListItemKey, PaintKey, PaintPlan, RenderCtx, Screen, Verb, Widget};

use super::super::{Command, AbrFloorState, CushionPolicyState, DisplaySettingsState, ModelHandle, ScreenId, SettingsPickerKind};
use super::help;
use super::phone_ask;
use super::usb_audio;
use super::picker::{build_picker_view_screen_focused, build_picker_view_screen_with, PickerExtras, PickerOption};
use crate::render::HelpRef;

/// The Settings screen's fixed title.
pub(crate) const SETTINGS_TITLE: &str = "Settings";

/// [`ListItemKey`]s for the Settings screen's three fixed rows.
///
/// `ROW_CUSHION_KEY` is first in this list (matching Uma's 2026-09-25
/// design's row *position*, "audio is the product; the two display rows
/// stay adjacent") even though its `ListItemKey` value is the highest --
/// row order is [`settings_rows`]'s vec order, not this constant's value,
/// so there is no reason to renumber the two pre-existing keys.
const ROW_MODE_KEY: ListItemKey = ListItemKey::from_u64(0);
const ROW_CUSHION_KEY: ListItemKey = ListItemKey::from_u64(2);
/// Bead `pico-link-d42g.4` (F4) -- a fresh key, not renumbered into the
/// gap left by the other three (see this const block's own doc comment on
/// [`ROW_CUSHION_KEY`]: row order is `settings_rows`'s vec order, not this
/// value).
const ROW_ABR_FLOOR_KEY: ListItemKey = ListItemKey::from_u64(3);
/// Bead `pico-link-24wp.23`: the NOW PLAYING row (opens the sub-page).
const ROW_NOW_PLAYING_KEY: ListItemKey = ListItemKey::from_u64(4);

/// Bead `pico-link-3eic`: the global BRIGHTNESS row.
const ROW_BRIGHTNESS_KEY: ListItemKey = ListItemKey::from_u64(5);

/// Bead `pico-link-pq40`: the DEBUG row (opens the RAM-only Debug sub-page).
const ROW_DEBUG_KEY: ListItemKey = ListItemKey::from_u64(6);

/// Bead `pico-link-0o7o`: the "Show alerts" On/Off row (toggles in place).
const ROW_AUDIO_WARNINGS_KEY: ListItemKey = ListItemKey::from_u64(7);

/// Bead `pico-link-53wk.5`: the USB audio row, just above Debug.
const ROW_USB_AUDIO_KEY: ListItemKey = ListItemKey::from_u64(8);

/// Bead `pico-link-dag6.6`: the "Hide USB audio" On/Off row, directly under the
/// USB audio row (shown only with it).
const ROW_USB_HIDE_KEY: ListItemKey = ListItemKey::from_u64(9);

/// Bead `pico-link-l838.22.5`: the "Phone control" On/Off row, under Hide USB audio and above Debug
/// (shown only when the build has BLE control: the phones snapshot is `Some`).
const ROW_PHONE_CONTROL_KEY: ListItemKey = ListItemKey::from_u64(10);

/// Bead `pico-link-d42g.4` (F4), Uma's 2026-09-25 UX design sec 3/6: the
/// ABR floor options offered in the picker, **highest first**, each paired
/// with its secondary-colour note. ONE const list so a failed by-ear rung
/// (F2) can be dropped with a one-line change here -- nothing else in this
/// module enumerates the offered set.
const ABR_FLOOR_OPTIONS: &[(AbrFloor, &str)] = &[(AbrFloor::Kbps330, "default"), (AbrFloor::Kbps246, "untested"), (AbrFloor::Kbps198, "untested")];

/// Seed for [`SettingsView::projection_key`] -- only needs to differ from
/// other widgets'/views' own seeds.
const SETTINGS_PROJECTION_SEED: u64 = 61;

/// Bead `pico-link-8pp1.2` (S4): BUFFER is the FIRST row (Uma's design,
/// "audio is the product") -- the two display rows (`IDLE SCREEN`/
/// `IDLE AFTER`) stay adjacent underneath it. Bead `pico-link-d42g.4` (F4)
/// adds `LDAC MIN` directly under `BUFFER` (Uma's 2026-09-25 UX design sec
/// 6: "Settings row 2"), always visible -- Settings has no device whose
/// `QUALITY` could gate it.
fn settings_rows(current: DisplaySettings, brightness: ScreenBrightness, cushion: CushionPolicy, abr_floor: AbrFloor, np_summary: &str, audio_warnings: bool, usb_audio: Option<(&str, bool)>, phone_control: Option<bool>) -> Vec<FieldRow> {
    let mut rows = vec![
        FieldRow::action("Buffer").with_value(cushion.label(), Tone::Primary).with_key(ROW_CUSHION_KEY),
        FieldRow::action("LDAC min").with_value(abr_floor.label(), Tone::Primary).with_key(ROW_ABR_FLOOR_KEY),
        FieldRow::action("Brightness").with_value(brightness.label(), Tone::Primary).with_key(ROW_BRIGHTNESS_KEY),
        FieldRow::action("Screensaver").with_value(saver_summary(current), Tone::Primary).with_key(ROW_MODE_KEY),
        FieldRow::action("Now playing").with_value(np_summary, Tone::Primary).with_key(ROW_NOW_PLAYING_KEY),
        FieldRow::action("Show alerts").with_value(on_off(audio_warnings), Tone::Primary).with_verb(Verb::Select).with_key(ROW_AUDIO_WARNINGS_KEY),
    ];
    if let Some((value, hide)) = usb_audio {
        let tone = if value == super::usb_audio::TESTING { Tone::Warn } else { Tone::Primary };
        rows.push(FieldRow::action("USB audio").with_value(value, tone).with_key(ROW_USB_AUDIO_KEY));
        rows.push(FieldRow::action(usb_audio::HIDE_TITLE).with_value(on_off(hide), Tone::Primary).with_verb(Verb::Select).with_key(ROW_USB_HIDE_KEY));
    }
    if let Some(on) = phone_control {
        rows.push(FieldRow::action(phone_ask::PHONE_CONTROL_TITLE).with_value(on_off(on), Tone::Primary).with_verb(Verb::Select).with_key(ROW_PHONE_CONTROL_KEY));
    }
    rows.push(FieldRow::action("Debug").with_key(ROW_DEBUG_KEY));
    rows
}

/// The "Phone control" row's value: `None` (no row) until C has reported the phones
/// snapshot, which a build without BLE control never does.
fn phone_control_row(model: &ModelHandle) -> Option<bool> {
    let m = model.borrow();
    m.phones.as_ref().map(|_| m.phone_control)
}

/// The info page for each Settings row (design `2026-12-15-info-button.md`).
fn settings_help(key: ListItemKey) -> Option<HelpRef> {
    let text = match key {
        ROW_CUSHION_KEY => &help::BUFFER,
        ROW_ABR_FLOOR_KEY => &help::LDAC_MIN,
        ROW_MODE_KEY => &help::SCREENSAVER,
        ROW_NOW_PLAYING_KEY => &help::NOW_PLAYING,
        ROW_AUDIO_WARNINGS_KEY => &help::SHOW_ALERTS,
        ROW_USB_AUDIO_KEY => &help::USB_AUDIO,
        ROW_USB_HIDE_KEY => &help::USB_HIDE,
        ROW_PHONE_CONTROL_KEY => &help::PHONE_CONTROL,
        _ => return None,
    };
    Some(HelpRef::page(text))
}

/// The root SCREENSAVER row's value: `Never` when no screensaver can start,
/// otherwise the type.
fn saver_summary(current: DisplaySettings) -> &'static str {
    if current.timeout == ScreensaverTimeout::Never {
        "Never"
    } else if current.mode == current.connected_mode {
        current.mode.label()
    } else {
        "Mixed"
    }
}

/// The NOW PLAYING row's value: the helper's host name, `No helper`, or
/// `Off` when both Home block and idle view are off.
fn np_summary(model: &ModelHandle, np: NowPlayingSettings, now: Instant) -> String {
    if !np.home_block && np.idle_view == IdleViewDelay::Off {
        return String::from("Off");
    }
    let model = model.borrow();
    let helper = &model.now_playing;
    match helper.host_name() {
        Some(host) if helper.helper_present(now) => String::from(host),
        _ => String::from("No helper"),
    }
}

fn settings_projection_key(current: DisplaySettings, brightness: ScreenBrightness, cushion: CushionPolicy, abr_floor: AbrFloor, np_summary: &str, audio_warnings: bool, usb_audio: Option<(&str, bool)>, phone_control: Option<bool>) -> PaintKey {
    PaintKey::of(SETTINGS_PROJECTION_SEED)
        .fold_str(np_summary)
        .fold(u64::from(brightness.to_wire()))
        .fold(u64::from(current.mode.to_wire()))
        .fold(u64::from(current.timeout.as_secs()))
        .fold(u64::from(cushion.to_wire()))
        .fold(u64::from(abr_floor.to_wire()))
        .fold(u64::from(audio_warnings))
        .fold_opt_str(usb_audio.map(|(value, _)| value))
        .fold(u64::from(usb_audio.is_some_and(|(_, hide)| hide)))
        .fold(phone_control.map_or(2, u64::from))
}

/// The Settings screen's two rows -- `IDLE SCREEN` (mode) and `IDLE AFTER`
/// (timeout), each pushing its own picker. Built once per push (bead
/// `pico-link-bgnd` M3) and never rebuilt again while it stays on the
/// stack -- [`SettingsView::sync`] re-reads `state` itself every frame this
/// screen is on top, so a pick made in either picker (which shares this
/// same `Rc<RefCell<DisplaySettingsState>>`) is reflected here with no
/// rebuild.
pub(crate) fn build_settings_screen(
    state: &Rc<RefCell<DisplaySettingsState>>,
    cushion_state: &Rc<RefCell<CushionPolicyState>>,
    abr_floor_state: &Rc<RefCell<AbrFloorState>>,
    model: &ModelHandle,
    commands: &Rc<RefCell<VecDeque<Command>>>,
) -> Screen {
    let (rows, projection_key) = {
        let current = state.borrow().shown();
        let cushion = cushion_state.borrow().current;
        let abr_floor = abr_floor_state.borrow().current;
        let summary = np_summary(model, state.borrow().np, Instant::from_micros(0));
        let brightness = state.borrow().brightness;
        let warnings = model.borrow().audio_warnings;
        let usb = usb_audio::row_value(model.borrow().usb_class).map(|value| (value, model.borrow().usb_hide));
        let phone = phone_control_row(model);
        (settings_rows(current, brightness, cushion, abr_floor, &summary, warnings, usb.as_ref().map(|(value, hide)| (value.as_str(), *hide)), phone), settings_projection_key(current, brightness, cushion, abr_floor, &summary, warnings, usb.as_ref().map(|(value, hide)| (value.as_str(), *hide)), phone))
    };
    let model_for_activate = Rc::clone(model);
    let state_for_activate = Rc::clone(state);
    let cushion_state_for_activate = Rc::clone(cushion_state);
    let abr_floor_state_for_activate = Rc::clone(abr_floor_state);
    let commands_for_activate = Rc::clone(commands);
    let list = FieldList::new(rows).with_help(settings_help).on_activate_key(move |key| {
        if key == ROW_CUSHION_KEY {
            let cushion_state = Rc::clone(&cushion_state_for_activate);
            return Action::PushView(Box::new(move || build_cushion_picker_screen(&cushion_state)));
        }
        if key == ROW_ABR_FLOOR_KEY {
            let abr_floor_state = Rc::clone(&abr_floor_state_for_activate);
            return Action::PushView(Box::new(move || build_abr_floor_picker_screen(&abr_floor_state)));
        }
        if key == ROW_NOW_PLAYING_KEY {
            let state = Rc::clone(&state_for_activate);
            let model = Rc::clone(&model_for_activate);
            return Action::PushView(Box::new(move || build_now_playing_screen(&state, &model)));
        }
        if key == ROW_AUDIO_WARNINGS_KEY {
            let mut m = model_for_activate.borrow_mut();
            m.audio_warnings = !m.audio_warnings;
            m.audio_warnings_save_pending = true;
            return Action::None;
        }
        if key == ROW_USB_AUDIO_KEY {
            let model = Rc::clone(&model_for_activate);
            let commands = Rc::clone(&commands_for_activate);
            return Action::PushView(Box::new(move || usb_audio::build_usb_audio_picker_screen(&model, &commands)));
        }
        if key == ROW_USB_HIDE_KEY {
            let model = Rc::clone(&model_for_activate);
            // Turning it On says what it costs first; turning it Off just does it.
            if !model.borrow().usb_hide {
                return Action::PushView(Box::new(move || usb_audio::build_hide_confirm_screen(&model)));
            }
            usb_audio::set_hide(&model, false);
            return Action::None;
        }
        if key == ROW_PHONE_CONTROL_KEY {
            // In place, no confirm either way: it is reversible on the spot, and bonds are kept.
            crate::app::App::toggle_phone_control_row(&model_for_activate, &commands_for_activate);
            return Action::None;
        }
        if key == ROW_DEBUG_KEY {
            let state = Rc::clone(&state_for_activate);
            return Action::PushView(Box::new(move || build_debug_screen(&state)));
        }
        if key == ROW_BRIGHTNESS_KEY {
            let state = Rc::clone(&state_for_activate);
            return Action::PushView(Box::new(move || build_brightness_picker_screen(&state)));
        }
        if key == ROW_MODE_KEY {
            let state = Rc::clone(&state_for_activate);
            return Action::PushView(Box::new(move || build_screensaver_screen(&state)));
        }
        Action::None
    });
    let view =
        SettingsView { list, state: Rc::clone(state), cushion_state: Rc::clone(cushion_state), abr_floor_state: Rc::clone(abr_floor_state), model: Rc::clone(model), projection_key };
    Screen::new(SETTINGS_TITLE, vec![Box::new(view)]).with_id(ScreenId::Settings)
}

/// Wraps [`FieldList`] to keep the Settings screen's two rows synced to the
/// live [`DisplaySettingsState`] -- see [`build_settings_screen`]'s doc
/// comment. Every method that isn't `sync` is a plain forward, the same
/// shape `DevicesListView`/`DevicePageView` already use.
struct SettingsView {
    list: FieldList,
    state: Rc<RefCell<DisplaySettingsState>>,
    /// Bead `pico-link-8pp1.2` (S4) -- the BUFFER row's live source, read
    /// alongside `state` on every [`Self::sync`] the same way.
    cushion_state: Rc<RefCell<CushionPolicyState>>,
    /// Bead `pico-link-d42g.4` (F4) -- the LDAC MIN row's live source, read
    /// alongside `state`/`cushion_state` on every [`Self::sync`] the same
    /// way.
    abr_floor_state: Rc<RefCell<AbrFloorState>>,
    /// The NOW PLAYING row's live helper summary (bead `pico-link-24wp.23`).
    model: ModelHandle,
    /// The last [`settings_projection_key`] value -- see
    /// `DevicesListView::projection_key`'s doc comment for the full
    /// "allocation-saving skip, not a correctness dependency" rule this
    /// follows.
    projection_key: PaintKey,
}

impl Widget for SettingsView {
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
        self.list.measure(constraints, ctx)
    }

    fn is_focusable(&self) -> bool {
        self.list.is_focusable()
    }

    fn activation(&self) -> Option<Verb> {
        self.list.activation()
    }

    /// Re-reads `state` and updates `list`'s rows **in place** via
    /// [`FieldList::set_rows`] whenever [`settings_projection_key`] changed
    /// since the last call -- see this struct's own doc comment.
    fn sync(&mut self, ctx: &RenderCtx) {
        let current = self.state.borrow().shown();
        let cushion = self.cushion_state.borrow().current;
        let abr_floor = self.abr_floor_state.borrow().current;
        let summary = np_summary(&self.model, self.state.borrow().np, ctx.now());
        let brightness = self.state.borrow().brightness;
        let warnings = self.model.borrow().audio_warnings;
        let usb = usb_audio::row_value(self.model.borrow().usb_class).map(|value| (value, self.model.borrow().usb_hide));
        let phone = phone_control_row(&self.model);
        let key = settings_projection_key(current, brightness, cushion, abr_floor, &summary, warnings, usb.as_ref().map(|(value, hide)| (value.as_str(), *hide)), phone);
        if key != self.projection_key {
            self.list.set_rows(settings_rows(current, brightness, cushion, abr_floor, &summary, warnings, usb.as_ref().map(|(value, hide)| (value.as_str(), *hide)), phone));
            self.projection_key = key;
        }
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        self.list.on_focus(event)
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        self.list.on_intent(intent)
    }

    /// Forwards `list`'s Y label (`info` or the inert dot).
    fn chrome_contribution(&self, ctx: &RenderCtx) -> Option<ChromeContribution> {
        self.list.chrome_contribution(ctx)
    }

    fn selected_index(&self) -> Option<usize> {
        Some(self.list.selected_index())
    }

    fn selected_key(&self) -> Option<ListItemKey> {
        self.list.selected_key()
    }

    fn scroll_top(&self) -> Option<usize> {
        self.list.scroll_top()
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        self.list.render(area, ctx, target)
    }

    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        self.list.redraw_after(ctx)
    }

    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        self.list.paint_plan(area, ctx).with_identity(SETTINGS_PROJECTION_SEED)
    }
}

/// The Screensaver-mode picker's two options -- shared by
/// [`build_settings_picker_screen`]'s initial construction and its live
/// [`PickerView`](super::picker::PickerView) projection closure.
fn screensaver_mode_options(checked: ScreensaverMode, aurora: bool) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let option = |mode: ScreensaverMode, note: &str| PickerOption {
        key: ListItemKey::from_u64(u64::from(mode.to_wire())),
        label: String::from(mode.label()),
        note: Some((String::from(note), Tone::Secondary)),
        selectable: true,
        locked: false,
    };
    let mut options = vec![option(ScreensaverMode::Off, "saves power"), option(ScreensaverMode::Dim, "stays readable")];
    if aurora {
        options.push(option(ScreensaverMode::Aurora, "animated"));
    }
    let checked = Some(ListItemKey::from_u64(u64::from(checked.to_wire())));
    (options, checked)
}

/// The Idle-after (screensaver timeout) picker's options -- see
/// [`screensaver_mode_options`]'s doc comment for the shared-by-construction-
/// and-projection reasoning.
fn screensaver_timeout_options(current: DisplaySettings) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let options: Vec<PickerOption> = ScreensaverTimeout::ALL
        .iter()
        .map(|timeout| PickerOption { key: ListItemKey::from_u64(u64::from(timeout.as_secs())), label: String::from(timeout.label()), note: None, selectable: true, locked: false })
        .collect();
    let checked = Some(ListItemKey::from_u64(u64::from(current.timeout.as_secs())));
    (options, checked)
}

/// The saver Brightness picker's options: Auto, then brightest first.
fn saver_bright_options(current: SaverBright) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let options = SaverBright::ALL
        .iter()
        .map(|b| PickerOption { key: ListItemKey::from_u64(u64::from(b.to_wire())), label: String::from(saver_bright_label(*b)), note: None, selectable: true, locked: false })
        .collect();
    (options, Some(ListItemKey::from_u64(u64::from(current.to_wire()))))
}

/// `Auto`, or the percent through [`ScreenBrightness`]'s static labels.
fn saver_bright_label(b: SaverBright) -> &'static str {
    if b.is_auto() {
        "Auto"
    } else {
        ScreenBrightness::from_wire(b.to_wire()).label()
    }
}

/// The Speed picker's options, slowest first.
fn saver_speed_options(current: SaverSpeed) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let options = SaverSpeed::ALL
        .iter()
        .map(|sp| PickerOption { key: ListItemKey::from_u64(u64::from(sp.to_wire())), label: String::from(sp.label()), note: None, selectable: true, locked: false })
        .collect();
    (options, Some(ListItemKey::from_u64(u64::from(current.to_wire()))))
}

/// The Brightness picker's options, brightest first.
fn brightness_options(current: ScreenBrightness) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let options = ScreenBrightness::ALL
        .iter()
        .map(|b| PickerOption { key: ListItemKey::from_u64(u64::from(b.to_wire())), label: String::from(b.label()), note: None, selectable: true, locked: false })
        .collect();
    (options, Some(ListItemKey::from_u64(u64::from(current.to_wire()))))
}

/// The BRIGHTNESS row's picker. Moving the highlight previews the level
/// ([`super::super::App::effective_screen_brightness`]); `A` saves it and
/// leaving without `A` returns to the saved level. Focus starts on the saved
/// level so opening the picker changes nothing.
fn build_brightness_picker_screen(state: &Rc<RefCell<DisplaySettingsState>>) -> Screen {
    let focus = ListItemKey::from_u64(u64::from(state.borrow().brightness.to_wire()));
    let state_for_projection = Rc::clone(state);
    let projection = move || brightness_options(state_for_projection.borrow().brightness);
    let state_for_pick = Rc::clone(state);
    let on_pick = move |key: ListItemKey| {
        let mut s = state_for_pick.borrow_mut();
        s.brightness = ScreenBrightness::from_wire(u8::try_from(key.as_u64()).unwrap_or(100));
        s.brightness_save_pending = true;
        Action::None
    };
    build_picker_view_screen_focused(ScreenId::SettingsPicker(SettingsPickerKind::Brightness), "Brightness", focus, projection, on_pick)
}

/// The VIEW BRIGHT picker's options, brightest first.
fn view_bright_options(current: ViewBright) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let options = ViewBright::ALL
        .iter()
        .map(|b| PickerOption { key: ListItemKey::from_u64(u64::from(b.percent())), label: String::from(b.label()), note: None, selectable: true, locked: false })
        .collect();
    (options, Some(ListItemKey::from_u64(u64::from(current.percent()))))
}

/// The NOW PLAYING page's VIEW BRIGHT picker: same preview/save behaviour as
/// [`build_brightness_picker_screen`]
/// ([`super::super::App::view_bright_preview`]).
fn build_view_bright_picker_screen(state: &Rc<RefCell<DisplaySettingsState>>) -> Screen {
    let focus = ListItemKey::from_u64(u64::from(state.borrow().np.bright.percent()));
    let state_for_projection = Rc::clone(state);
    let projection = move || view_bright_options(state_for_projection.borrow().np.bright);
    let state_for_pick = Rc::clone(state);
    let on_pick = move |key: ListItemKey| {
        if let Some(bright) = u8::try_from(key.as_u64()).ok().and_then(ViewBright::from_percent) {
            let mut s = state_for_pick.borrow_mut();
            s.np.bright = bright;
            s.np_save_pending = true;
        }
        Action::None
    };
    build_picker_view_screen_with(ScreenId::SettingsPicker(SettingsPickerKind::ViewBright), "View brightness", Some(focus), PickerExtras { help: Some(|_| Some(HelpRef::page(&help::VIEW_BRIGHTNESS))), footer: None, help_dyn: None }, projection, on_pick)
}

/// The Buffer (congestion-cushion) picker's two options (bead
/// `pico-link-8pp1.2`, S4) -- see [`screensaver_mode_options`]'s doc
/// comment for the shared-by-construction-and-projection reasoning. Only
/// `Low`/`Stable` are listed: `Super stable` is reserved wire value `3`
/// (see [`CushionPolicy`]'s doc comment) and deliberately NOT rendered as a
/// disabled placeholder until the 64KB ring it needs actually ships (Uma's
/// 2026-09-25 design, part 1).
fn cushion_options(current: CushionPolicy) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let options = vec![
        PickerOption {
            key: ListItemKey::from_u64(u64::from(CushionPolicy::Low.to_wire())),
            label: String::from(CushionPolicy::Low.label()),
            note: Some((String::from("for calls"), Tone::Secondary)),
            selectable: true,
            locked: false,
        },
        PickerOption {
            key: ListItemKey::from_u64(u64::from(CushionPolicy::Stable.to_wire())),
            label: String::from(CushionPolicy::Stable.label()),
            note: Some((String::from("fewer skips"), Tone::Secondary)),
            selectable: true,
            locked: false,
        },
    ];
    let checked = Some(ListItemKey::from_u64(u64::from(current.to_wire())));
    (options, checked)
}

/// The LDAC MIN row's picker options (bead `pico-link-d42g.4`, F4), built
/// from the single [`ABR_FLOOR_OPTIONS`] list -- see [`screensaver_mode_
/// options`]'s doc comment for the shared-by-construction-and-projection
/// reasoning.
fn abr_floor_options(current: AbrFloor) -> (Vec<PickerOption>, Option<ListItemKey>) {
    let options = ABR_FLOOR_OPTIONS
        .iter()
        .map(|&(floor, note)| PickerOption {
            key: ListItemKey::from_u64(u64::from(floor.to_wire())),
            label: String::from(floor.label()),
            note: Some((String::from(note), Tone::Secondary)),
            selectable: true,
            locked: false,
        })
        .collect();
    let checked = Some(ListItemKey::from_u64(u64::from(current.to_wire())));
    (options, checked)
}

/// The LDAC MIN row's picker (bead `pico-link-d42g.4`, F4) -- built via
/// [`build_picker_view_screen`], same shape as [`build_cushion_picker_
/// screen`] (a different mailbox, [`AbrFloorState`], not [`DisplaySettings
/// State`]). Applies live and saves on pick (`Action::None`, stays open):
/// `core` has nothing of its own to apply a floor to, C applies it live via
/// `pl_codec_ldac_set_floor` (design `.planning/design/2026-09-25-
/// adaptive-floor.md` sec 4).
fn build_abr_floor_picker_screen(abr_floor_state: &Rc<RefCell<AbrFloorState>>) -> Screen {
    let state_for_projection = Rc::clone(abr_floor_state);
    let projection = move || abr_floor_options(state_for_projection.borrow().current);
    let state_for_pick = Rc::clone(abr_floor_state);
    let on_pick = move |key: ListItemKey| {
        let floor = AbrFloor::from_wire(u8::try_from(key.as_u64()).unwrap_or(1));
        let mut s = state_for_pick.borrow_mut();
        s.current = floor;
        s.save_pending = true;
        Action::None
    };
    build_picker_view_screen_with(ScreenId::SettingsPicker(SettingsPickerKind::AbrFloor), "LDAC minimum", None, PickerExtras { help: Some(|_| Some(HelpRef::page(&help::LDAC_MIN))), footer: None, help_dyn: None }, projection, on_pick)
}

/// The BUFFER row's picker (bead `pico-link-8pp1.2`, S4) -- built via
/// [`build_picker_view_screen`] the same way the two [`build_settings_
/// picker_screen`] pickers are, but kept separate from that function
/// because it picks into a different mailbox ([`CushionPolicyState`], not
/// [`DisplaySettingsState`]). Applies live and saves on pick, same as the
/// screensaver pickers (`Action::None`, stays open) -- but unlike them,
/// there is no `apply_pending` latch to set: `core` has nothing of its own
/// to apply a cushion policy to (see [`CushionPolicyState`]'s doc comment).
fn build_cushion_picker_screen(cushion_state: &Rc<RefCell<CushionPolicyState>>) -> Screen {
    let state_for_projection = Rc::clone(cushion_state);
    let projection = move || cushion_options(state_for_projection.borrow().current);
    let state_for_pick = Rc::clone(cushion_state);
    let on_pick = move |key: ListItemKey| {
        let policy = CushionPolicy::from_wire(u8::try_from(key.as_u64()).unwrap_or(1));
        let mut s = state_for_pick.borrow_mut();
        s.current = policy;
        s.save_pending = true;
        Action::None
    };
    build_picker_view_screen_with(ScreenId::SettingsPicker(SettingsPickerKind::Cushion), "Buffer", None, PickerExtras { help: Some(|key| Some(HelpRef::at_option(&help::BUFFER, key))), footer: None, help_dyn: None }, projection, on_pick)
}

/// The two Settings pickers (mode, timeout) -- both built via
/// [`build_picker_view_screen`], picking straight into the shared
/// [`DisplaySettingsState`] mailbox. Applies live (`Action::None`, stays
/// open, per that function's rule 2); the checkmark itself moves as soon as
/// the picker's own [`PickerView::sync`] re-reads `state` on the very next
/// frame (bead `pico-link-bgnd` M3) -- there is no `refresh_pending` latch
/// any more, because nothing needs to force a rebuild: both this picker and
/// the Settings screen underneath it read the same live `state` handle
/// directly.
///
/// # Panics
///
/// Panics if `kind` is [`SettingsPickerKind::Brightness`], [`SettingsPickerKind::Cushion`] or
/// [`SettingsPickerKind::AbrFloor`] -- both are never routed here;
/// [`build_settings_screen`] pushes [`build_cushion_picker_screen`]/
/// [`build_abr_floor_picker_screen`] directly instead, since each needs a
/// different mailbox type than this function takes.
pub(crate) fn build_settings_picker_screen(kind: SettingsPickerKind, state: &Rc<RefCell<DisplaySettingsState>>) -> Screen {
    match kind {
        SettingsPickerKind::Cushion => {
            unreachable!("SettingsPickerKind::Cushion is built by build_cushion_picker_screen, never routed through build_settings_picker_screen")
        }
        SettingsPickerKind::Brightness => {
            unreachable!("SettingsPickerKind::Brightness is built by build_brightness_picker_screen")
        }
        SettingsPickerKind::ViewBright => {
            unreachable!("SettingsPickerKind::ViewBright is built by build_view_bright_picker_screen")
        }
        SettingsPickerKind::AbrFloor => {
            unreachable!("SettingsPickerKind::AbrFloor is built by build_abr_floor_picker_screen, never routed through build_settings_picker_screen")
        }
        SettingsPickerKind::UsbClass => {
            unreachable!("SettingsPickerKind::UsbClass is built by usb_audio::build_usb_audio_picker_screen")
        }
        SettingsPickerKind::SaverDisconnected | SettingsPickerKind::SaverConnected => {
            let connected = kind == SettingsPickerKind::SaverConnected;
            let pick = move |d: DisplaySettings| d.mode_for(connected);
            let focus = ListItemKey::from_u64(u64::from(pick(state.borrow().shown()).to_wire()));
            let state_for_projection = Rc::clone(state);
            let projection = move || {
                let s = state_for_projection.borrow();
                screensaver_mode_options(pick(s.shown()), !s.aurora_blocked)
            };
            let state_for_pick = Rc::clone(state);
            let on_pick = move |key: ListItemKey| {
                let mode = ScreensaverMode::from_wire(u8::try_from(key.as_u64()).unwrap_or(1));
                let mut s = state_for_pick.borrow_mut();
                if connected {
                    s.current.connected_mode = mode;
                } else {
                    s.current.mode = mode;
                }
                s.apply_pending = true;
                s.save_pending = true;
                Action::None
            };
            let title = if connected { "Connected" } else { "Disconnected" };
            build_picker_view_screen_with(ScreenId::SettingsPicker(kind), title, Some(focus), PickerExtras { help: Some(if connected { |_| Some(HelpRef::page(&help::SAVER_CONNECTED)) } else { |_| Some(HelpRef::page(&help::SAVER_DISCONNECTED)) }), footer: None, help_dyn: None }, projection, on_pick)
        }
        SettingsPickerKind::ScreensaverTimeout => {
            let focus = ListItemKey::from_u64(u64::from(state.borrow().current.timeout.as_secs()));
            let state_for_projection = Rc::clone(state);
            let projection = move || screensaver_timeout_options(state_for_projection.borrow().current);
            let state_for_pick = Rc::clone(state);
            let on_pick = move |key: ListItemKey| {
                let timeout = ScreensaverTimeout::from_secs(u16::try_from(key.as_u64()).unwrap_or(60));
                let mut s = state_for_pick.borrow_mut();
                s.current.timeout = timeout;
                s.apply_pending = true;
                s.save_pending = true;
                Action::None
            };
            build_picker_view_screen_with(ScreenId::SettingsPicker(kind), "Starts after", Some(focus), PickerExtras { help: Some(|_| Some(HelpRef::page(&help::STARTS_AFTER))), footer: None, help_dyn: None }, projection, on_pick)
        }
        SettingsPickerKind::SaverBright => {
            let focus = ListItemKey::from_u64(u64::from(state.borrow().current.saver_bright.to_wire()));
            let state_for_projection = Rc::clone(state);
            let projection = move || saver_bright_options(state_for_projection.borrow().current.saver_bright);
            let state_for_pick = Rc::clone(state);
            let on_pick = move |key: ListItemKey| {
                let bright = SaverBright::from_wire(u8::try_from(key.as_u64()).unwrap_or(0));
                let mut s = state_for_pick.borrow_mut();
                s.current.saver_bright = bright;
                s.apply_pending = true;
                s.save_pending = true;
                Action::None
            };
            build_picker_view_screen_with(ScreenId::SettingsPicker(kind), "Brightness", Some(focus), PickerExtras { help: Some(|_| Some(HelpRef::page(&help::SAVER_BRIGHTNESS))), footer: None, help_dyn: None }, projection, on_pick)
        }
        SettingsPickerKind::SaverSpeed => {
            let focus = ListItemKey::from_u64(u64::from(state.borrow().current.saver_speed.to_wire()));
            let state_for_projection = Rc::clone(state);
            let projection = move || saver_speed_options(state_for_projection.borrow().current.saver_speed);
            let state_for_pick = Rc::clone(state);
            let on_pick = move |key: ListItemKey| {
                let speed = SaverSpeed::from_wire(u8::try_from(key.as_u64()).unwrap_or(0));
                let mut s = state_for_pick.borrow_mut();
                s.current.saver_speed = speed;
                s.apply_pending = true;
                s.save_pending = true;
                Action::None
            };
            build_picker_view_screen_focused(ScreenId::SettingsPicker(kind), "Speed", focus, projection, on_pick)
        }
    }
}

#[cfg(test)]
mod tests {
    use embedded_graphics::prelude::RgbColor;

    use crate::app::App;
    use crate::audio::{AbrFloor, CushionPolicy};
    use crate::input::NavIntent;

    use super::*;

    /// [`settings_rows`]'s default (`CushionPolicy::Low`, `AbrFloor::
    /// Kbps330`, `DisplaySettings::default()`) puts BUFFER first with
    /// `LDAC MIN` directly under it, showing `330 kbps` -- bead
    /// `pico-link-d42g.4` (F4), Uma's 2026-09-25 UX design sec 6's row
    /// position and default.
    #[test]
    fn settings_rows_default_shows_buffer_first_with_ldac_min_underneath() {
        let rows = settings_rows(DisplaySettings::default(), ScreenBrightness::P100, CushionPolicy::Low, AbrFloor::Kbps330, "No helper", false, None, None);
        assert_eq!(rows[0].label, "Buffer");
        assert_eq!(rows[0].value(), Some("Low latency"));
        assert_eq!(rows[1].label, "LDAC min");
        assert_eq!(rows[1].value(), Some("330 kbps"));
        assert_eq!(rows[2].label, "Brightness");
        assert_eq!(rows[2].value(), Some("100%"));
        assert_eq!(rows[3].label, "Screensaver");
        assert_eq!(rows[3].value(), Some("Black"));
        assert_eq!(rows[4].label, "Now playing");
    }

    fn open_brightness_picker(app: &mut App) {
        app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "Brightness");
    }

    /// Bead `pico-link-3eic`: opening changes nothing, moving previews,
    /// leaving without `A` reverts, `A` saves exactly once.
    #[test]
    fn the_brightness_picker_previews_on_highlight_and_saves_only_on_select() {
        let mut app = App::new(240, 240);
        app.set_screen_brightness(ScreenBrightness::P50);
        open_brightness_picker(&mut app);
        assert_eq!(app.effective_screen_brightness(), ScreenBrightness::P50, "focus starts on the saved level");

        app.handle_input(vec![NavIntent::Down]);
        assert_eq!(app.effective_screen_brightness(), ScreenBrightness::P40);
        assert_eq!(app.screen_brightness(), ScreenBrightness::P50);
        assert_eq!(app.take_screen_brightness_to_save(), None);

        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.effective_screen_brightness(), ScreenBrightness::P50, "leaving ends the preview");

        app.handle_input(vec![NavIntent::Select]); // reopen
        app.handle_input(vec![NavIntent::Up, NavIntent::Select]);
        assert_eq!(app.take_screen_brightness_to_save(), Some(ScreenBrightness::P60));
        assert_eq!(app.take_screen_brightness_to_save(), None);
        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.effective_screen_brightness(), ScreenBrightness::P60);
    }

    #[test]
    fn a_brightness_boot_load_applies_without_staging_a_save() {
        let mut app = App::new(240, 240);
        app.handle_event(crate::app::Event::ScreenBrightnessLoaded { percent: 25 });
        assert_eq!(app.screen_brightness(), ScreenBrightness::P30);
        assert_eq!(app.take_screen_brightness_to_save(), None);
        app.handle_event(crate::app::Event::ScreenBrightnessLoaded { percent: 0 });
        assert_eq!(app.screen_brightness(), ScreenBrightness::P100);
    }

    /// Zoomed PNGs of the Settings screen and the picker at both panel sizes.
    #[test]
    fn brightness_screenshots_at_zoom() {
        let out_dir = std::env::temp_dir().join("pico-link-brightness-screenshot");
        std::fs::create_dir_all(&out_dir).expect("failed to create output dir");
        for (w, h) in [(240, 240), (320, 240)] {
            let mut app = App::new(w, h);
            app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
            app.handle_input(vec![NavIntent::Down, NavIntent::Down]);
            let mut shots = vec![("settings", dump(&mut app))];
            app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down]);
            shots.push(("settings-bottom", dump(&mut app)));
            app.handle_input(vec![NavIntent::Up, NavIntent::Up, NavIntent::Up, NavIntent::Select, NavIntent::Down]);
            shots.push(("picker", dump(&mut app)));
            app.handle_input(vec![NavIntent::Down; 4]);
            shots.push(("picker-middle", dump(&mut app)));
            app.handle_input(vec![NavIntent::Down; 8]);
            shots.push(("picker-bottom", dump(&mut app)));
            assert_eq!(app.effective_screen_brightness(), ScreenBrightness::P10);
            for (name, image) in shots {
                let zoomed = image::imageops::resize(&image, image.width() * 3, image.height() * 3, image::imageops::FilterType::Nearest);
                let path = out_dir.join(alloc::format!("{name}-{w}x{h}.png"));
                zoomed.save(&path).unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
                println!("wrote {}", path.display());
            }
        }
    }

    fn dump(app: &mut App) -> image::RgbImage {
        let framebuffer = app.render();
        let mut image = image::RgbImage::new(framebuffer.width(), framebuffer.height());
        for pixel in framebuffer.pixels() {
            let c = pixel.1;
            #[allow(clippy::cast_sign_loss)]
            image.put_pixel(pixel.0.x as u32, pixel.0.y as u32, image::Rgb([(c.r() << 3) | (c.r() >> 2), (c.g() << 2) | (c.g() >> 4), (c.b() << 3) | (c.b() >> 2)]));
        }
        image
    }

    /// The BUFFER row's value tracks whatever `CushionPolicy` it's built
    /// with -- this is what [`SettingsView::sync`] relies on to reflect a
    /// live pick (or a `CushionPolicyLoaded` boot seed) with no rebuild.
    #[test]
    fn settings_rows_reflects_a_stable_cushion_policy() {
        let rows = settings_rows(DisplaySettings::default(), ScreenBrightness::P100, CushionPolicy::Stable, AbrFloor::Kbps330, "No helper", false, None, None);
        assert_eq!(rows[0].value(), Some("Stable"));
    }

    /// The LDAC MIN row's value tracks whatever `AbrFloor` it's built with --
    /// the same "reflects a live pick or boot seed with no rebuild" property
    /// as the BUFFER row above, bead `pico-link-d42g.4` (F4).
    #[test]
    fn settings_rows_reflects_a_198_abr_floor() {
        let rows = settings_rows(DisplaySettings::default(), ScreenBrightness::P100, CushionPolicy::Low, AbrFloor::Kbps198, "No helper", false, None, None);
        assert_eq!(rows[1].label, "LDAC min");
        assert_eq!(rows[1].value(), Some("198 kbps"));
    }

    /// End-to-end through real input: Home menu -> Settings -> BUFFER row
    /// (now row 0, no `Down` needed) -> its picker -> `Down` to `Stable` ->
    /// `Select`. Proves the pick reaches `App::take_cushion_policy_to_save`
    /// (what `ui-ffi`'s `pl_ui_poll_command` drains into
    /// `PlCommandTag::SetCushionPolicy`), and that the Settings row
    /// underneath reflects it live with no pop/re-push.
    #[test]
    fn picking_stable_in_the_buffer_picker_reaches_take_cushion_policy_to_save() {
        let mut app = App::new(240, 240);
        assert_eq!(app.cushion_policy(), CushionPolicy::Low, "default must be Low");

        app.handle_input(vec![NavIntent::ShortcutY]); // Home status -> menu face
        app.handle_input(vec![NavIntent::Down, NavIntent::Down]); // Effects row, then Settings row
        app.handle_input(vec![NavIntent::Select]); // open Settings (BUFFER row focused, row 0)
        app.handle_input(vec![NavIntent::Select]); // open the Buffer picker
        app.handle_input(vec![NavIntent::Down]); // focus Stable
        app.handle_input(vec![NavIntent::Select]); // pick it

        assert_eq!(app.cushion_policy(), CushionPolicy::Stable, "the live policy must update immediately");
        assert_eq!(app.take_cushion_policy_to_save(), Some(CushionPolicy::Stable), "the pick must arm the save latch exactly once");
        assert_eq!(app.take_cushion_policy_to_save(), None, "the save latch must drain to None after being taken once");
    }

    /// A `CushionPolicyLoaded` boot seed (S3's `Event::CushionPolicyLoaded`)
    /// must be reflected on the BUFFER row with no user pick, and must not
    /// arm the save latch -- the seeding discipline `CushionPolicyState`'s
    /// doc comment states, exercised here through the actual Settings row
    /// rather than only through `App::cushion_policy()` (S3's own tests).
    #[test]
    fn a_cushion_policy_loaded_event_before_settings_is_opened_shows_on_the_buffer_row() {
        let mut app = App::new(240, 240);
        app.handle_event(crate::app::Event::CushionPolicyLoaded { policy: 2 }); // Stable

        app.handle_input(vec![NavIntent::ShortcutY]); // Home status -> menu face
        app.handle_input(vec![NavIntent::Down, NavIntent::Down]); // Effects row, then Settings row
        app.handle_input(vec![NavIntent::Select]); // open Settings

        assert_eq!(app.current_screen_title(), SETTINGS_TITLE);
        assert_eq!(app.cushion_policy(), CushionPolicy::Stable);
        assert_eq!(app.take_cushion_policy_to_save(), None, "a boot-load seed must never arm the save latch");
    }

    /// End-to-end through real input: Home menu -> Settings -> `Down` once
    /// to LDAC MIN (row 1, under BUFFER) -> its picker -> `Down` twice to
    /// `198 kbps` -> `Select`. Proves the pick reaches `App::take_abr_floor_
    /// to_save` (what `ui-ffi`'s `pl_ui_poll_command` drains into
    /// `PlCommandTag::SetAbrFloor`), and that the Settings row underneath
    /// reflects it live with no pop/re-push -- bead `pico-link-d42g.4` (F4),
    /// mirroring [`picking_stable_in_the_buffer_picker_reaches_take_
    /// cushion_policy_to_save`] above.
    #[test]
    fn picking_198_in_the_abr_floor_picker_reaches_take_abr_floor_to_save() {
        let mut app = App::new(240, 240);
        assert_eq!(app.abr_floor(), AbrFloor::Kbps330, "default must be 330 kbps");

        app.handle_input(vec![NavIntent::ShortcutY]); // Home status -> menu face
        app.handle_input(vec![NavIntent::Down, NavIntent::Down]); // Effects row, then Settings row
        app.handle_input(vec![NavIntent::Select]); // open Settings (BUFFER row focused, row 0)
        app.handle_input(vec![NavIntent::Down]); // focus LDAC MIN (row 1)
        app.handle_input(vec![NavIntent::Select]); // open the LDAC MIN picker
        app.handle_input(vec![NavIntent::Down]); // focus 246 kbps
        app.handle_input(vec![NavIntent::Down]); // focus 198 kbps
        app.handle_input(vec![NavIntent::Select]); // pick it

        assert_eq!(app.abr_floor(), AbrFloor::Kbps198, "the live floor must update immediately");
        assert_eq!(app.take_abr_floor_to_save(), Some(AbrFloor::Kbps198), "the pick must arm the save latch exactly once");
        assert_eq!(app.take_abr_floor_to_save(), None, "the save latch must drain to None after being taken once");
    }

    /// An `AbrFloorLoaded` boot seed (F3's `Event::AbrFloorLoaded`) must be
    /// reflected on the LDAC MIN row with no user pick, and must not arm
    /// the save latch -- mirrors [`a_cushion_policy_loaded_event_before_
    /// settings_is_opened_shows_on_the_buffer_row`] above, bead
    /// `pico-link-d42g.4` (F4).
    #[test]
    fn an_abr_floor_loaded_event_before_settings_is_opened_shows_on_the_ldac_min_row() {
        let mut app = App::new(240, 240);
        app.handle_event(crate::app::Event::AbrFloorLoaded { floor: 2 }); // 246 kbps

        app.handle_input(vec![NavIntent::ShortcutY]); // Home status -> menu face
        app.handle_input(vec![NavIntent::Down, NavIntent::Down]); // Effects row, then Settings row
        app.handle_input(vec![NavIntent::Select]); // open Settings

        assert_eq!(app.current_screen_title(), SETTINGS_TITLE);
        assert_eq!(app.abr_floor(), AbrFloor::Kbps246);
        assert_eq!(app.take_abr_floor_to_save(), None, "a boot-load seed must never arm the save latch");
    }

    /// Headless PNG dump of the Settings screen (BUFFER row visible, on
    /// top) and the Buffer picker at zoom -- the same "dumped from here
    /// since this module's tests are the only place with `pub(crate)`
    /// access" shape `picker.rs::tests::picker_screenshot_at_zoom` uses.
    #[test]
    fn settings_and_buffer_picker_screenshots_at_zoom() {
        const ZOOM: u32 = 3;

        let out_dir = std::env::temp_dir().join("pico-link-settings-screenshot");
        std::fs::create_dir_all(&out_dir).expect("failed to create output dir");

        fn dump(app: &mut App, name: &str, out_dir: &std::path::Path) {
            let framebuffer = app.render();
            let mut image = image::RgbImage::new(framebuffer.width(), framebuffer.height());
            for pixel in framebuffer.pixels() {
                let color = pixel.1;
                #[allow(clippy::cast_sign_loss)]
                image.put_pixel(
                    pixel.0.x as u32,
                    pixel.0.y as u32,
                    image::Rgb([(color.r() << 3) | (color.r() >> 2), (color.g() << 2) | (color.g() >> 4), (color.b() << 3) | (color.b() >> 2)]),
                );
            }
            let zoomed = image::imageops::resize(&image, framebuffer.width() * ZOOM, framebuffer.height() * ZOOM, image::imageops::FilterType::Nearest);
            let path = out_dir.join(name);
            zoomed.save(&path).unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
            println!("wrote {}", path.display());
        }

        let mut app = App::new(240, 240);
        app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]); // open Settings
        dump(&mut app, "settings.png", &out_dir);

        app.handle_input(vec![NavIntent::Select]); // open the Buffer picker (row 0, BUFFER)
        dump(&mut app, "buffer_picker.png", &out_dir);

        app.handle_input(vec![NavIntent::Back]); // close the Buffer picker back to Settings
        app.handle_input(vec![NavIntent::Down]); // focus LDAC MIN (row 1)
        app.handle_input(vec![NavIntent::Select]); // open the LDAC MIN picker
        dump(&mut app, "abr_floor_picker.png", &out_dir);
    }
}

// --- NOW PLAYING sub-page (bead `pico-link-24wp.23`, design section 4) ---

const NP_HOME_BLOCK_KEY: ListItemKey = ListItemKey::from_u64(10);
const NP_IDLE_VIEW_KEY: ListItemKey = ListItemKey::from_u64(11);
const NP_STYLE_KEY: ListItemKey = ListItemKey::from_u64(12);
const NP_BRIGHT_KEY: ListItemKey = ListItemKey::from_u64(13);
const NP_ART_KEY: ListItemKey = ListItemKey::from_u64(14);
const NP_HELPER_KEY: ListItemKey = ListItemKey::from_u64(15);
const NP_LAST_SEEN_KEY: ListItemKey = ListItemKey::from_u64(16);
const NP_METER_KEY: ListItemKey = ListItemKey::from_u64(17);
const NP_STATUS_BAR_KEY: ListItemKey = ListItemKey::from_u64(18);
const NP_PROJECTION_SEED: u64 = 73;

fn on_off(on: bool) -> &'static str {
    if on {
        "On"
    } else {
        "Off"
    }
}

/// `(helper host or "None", LAST SEEN)`. LAST SEEN is `now` while the lease
/// is alive, then the age of the last helper's last SETUP.
fn np_helper_rows(model: &ModelHandle, now: Instant) -> (String, String) {
    let model = model.borrow();
    let helper = &model.now_playing;
    match helper.host_name() {
        Some(host) if helper.helper_present(now) => (String::from(host), String::from("now")),
        _ => {
            let age = helper.helper_last_seen().map(|t| now.saturating_duration_since(t).as_secs());
            (String::from("None"), age.map_or_else(|| String::from("never"), age_label))
        }
    }
}

/// An age in seconds as one coarse unit, rounded down.
fn age_label(secs: u64) -> String {
    match secs {
        0..=59 => String::from("<1 min ago"),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} hr ago", secs / 3600),
        86_400..=172_799 => String::from("1 day ago"),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// Time until [`age_label`] next changes.
fn age_label_changes_in(secs: u64) -> Duration {
    let unit = match secs {
        0..=3599 => 60,
        3600..=86_399 => 3600,
        _ => 86_400,
    };
    Duration::from_secs(unit - secs % unit)
}

fn np_rows(np: NowPlayingSettings, helper: &str, last_seen: &str) -> Vec<FieldRow> {
    let style_row = FieldRow::action("View style").with_value(np.style.label(), if np.album_art { Tone::Primary } else { Tone::Secondary }).with_verb(Verb::Select);
    vec![
        FieldRow::action("Home row").with_value(on_off(np.home_block), Tone::Primary).with_verb(Verb::Select).with_key(NP_HOME_BLOCK_KEY),
        FieldRow::action("Idle view").with_value(np.idle_view.label(), Tone::Primary).with_verb(Verb::Select).with_key(NP_IDLE_VIEW_KEY),
        style_row.with_key(NP_STYLE_KEY),
        FieldRow::action("View brightness").with_value(np.bright.label(), Tone::Primary).with_key(NP_BRIGHT_KEY),
        FieldRow::action("Album art").with_value(on_off(np.album_art), Tone::Primary).with_verb(Verb::Select).with_key(NP_ART_KEY),
        FieldRow::action("Level meter").with_value(on_off(np.level_meter), Tone::Primary).with_verb(Verb::Select).with_key(NP_METER_KEY),
        FieldRow::action("Status bar").with_value(on_off(np.status_bar), Tone::Primary).with_verb(Verb::Select).with_key(NP_STATUS_BAR_KEY),
        FieldRow::readonly("Helper").with_value(helper, Tone::Secondary).with_key(NP_HELPER_KEY),
        FieldRow::readonly("Last seen").with_value(last_seen, Tone::Secondary).with_key(NP_LAST_SEEN_KEY),
    ]
}

fn np_help(key: ListItemKey) -> Option<HelpRef> {
    let text = match key {
        NP_HOME_BLOCK_KEY => &help::HOME_ROW,
        NP_IDLE_VIEW_KEY => &help::IDLE_VIEW,
        NP_STYLE_KEY => &help::VIEW_STYLE,
        NP_BRIGHT_KEY => &help::VIEW_BRIGHTNESS,
        NP_METER_KEY => &help::LEVEL_METER,
        NP_STATUS_BAR_KEY => &help::STATUS_BAR,
        NP_HELPER_KEY | NP_LAST_SEEN_KEY => &help::HELPER,
        _ => return None,
    };
    Some(HelpRef::page(text))
}

fn np_key(np: NowPlayingSettings, helper: &str, last_seen: &str) -> PaintKey {
    PaintKey::of(NP_PROJECTION_SEED).fold(u64::from(np.to_wire())).fold(u64::from(np.bright.percent())).fold(u64::from(np.level_meter)).fold(u64::from(np.status_bar)).fold_str(helper).fold_str(last_seen)
}

fn next_of<T: Copy + PartialEq>(all: &[T], current: T) -> T {
    let i = all.iter().position(|&x| x == current).unwrap_or(0);
    all[(i + 1) % all.len()]
}

/// The NOW PLAYING sub-page: an `A` press on a setting row cycles it to its
/// next value and stages a save (a user-initiated write, never deferred);
/// VIEW BRIGHT opens a picker instead (ten levels);
/// VIEW STYLE is inert while ALBUM ART is Off (both styles then draw the text
/// layout); HELPER and LAST SEEN are read-only.
pub(crate) fn build_now_playing_screen(state: &Rc<RefCell<DisplaySettingsState>>, model: &ModelHandle) -> Screen {
    let np = state.borrow().np;
    let (helper, last_seen) = np_helper_rows(model, Instant::from_micros(0));
    let rows = np_rows(np, &helper, &last_seen);
    let projection_key = np_key(np, &helper, &last_seen);
    let state_for_activate = Rc::clone(state);
    let list = FieldList::new(rows).with_help(np_help).on_activate_key(move |key| {
        if key == NP_BRIGHT_KEY {
            let state = Rc::clone(&state_for_activate);
            return Action::PushView(Box::new(move || build_view_bright_picker_screen(&state)));
        }
        let mut s = state_for_activate.borrow_mut();
        let mut np = s.np;
        match key {
            NP_HOME_BLOCK_KEY => np.home_block = !np.home_block,
            NP_IDLE_VIEW_KEY => np.idle_view = next_of(&IdleViewDelay::ALL, np.idle_view),
            NP_STYLE_KEY if np.album_art => np.style = next_of(&ViewStyle::ALL, np.style),
            NP_ART_KEY => np.album_art = !np.album_art,
            NP_METER_KEY => np.level_meter = !np.level_meter,
            NP_STATUS_BAR_KEY => np.status_bar = !np.status_bar,
            _ => return Action::None,
        }
        s.np = np;
        s.np_save_pending = true;
        Action::None
    });
    let view = NowPlayingView { list, state: Rc::clone(state), model: Rc::clone(model), projection_key };
    Screen::new("Now playing", vec![Box::new(view)]).with_id(ScreenId::SettingsNowPlaying)
}

/// [`FieldList`] kept synced to the live NOW PLAYING settings and helper
/// state, the same wrap-and-forward shape as [`SettingsView`].
struct NowPlayingView {
    list: FieldList,
    state: Rc<RefCell<DisplaySettingsState>>,
    model: ModelHandle,
    projection_key: PaintKey,
}

impl Widget for NowPlayingView {
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
        self.list.measure(constraints, ctx)
    }

    fn is_focusable(&self) -> bool {
        self.list.is_focusable()
    }

    fn activation(&self) -> Option<Verb> {
        self.list.activation()
    }

    fn sync(&mut self, ctx: &RenderCtx) {
        let np = self.state.borrow().np;
        let (helper, last_seen) = np_helper_rows(&self.model, ctx.now());
        let key = np_key(np, &helper, &last_seen);
        if key != self.projection_key {
            self.list.set_rows(np_rows(np, &helper, &last_seen));
            self.projection_key = key;
        }
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        self.list.on_focus(event)
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        self.list.on_intent(intent)
    }

    /// Forwards `list`'s Y label (`info` or the inert dot).
    fn chrome_contribution(&self, ctx: &RenderCtx) -> Option<ChromeContribution> {
        self.list.chrome_contribution(ctx)
    }

    fn selected_index(&self) -> Option<usize> {
        Some(self.list.selected_index())
    }

    fn selected_key(&self) -> Option<ListItemKey> {
        self.list.selected_key()
    }

    fn scroll_top(&self) -> Option<usize> {
        self.list.scroll_top()
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        self.list.render(area, ctx, target)
    }

    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        let model = self.model.borrow();
        let helper = &model.now_playing;
        let age = helper
            .helper_last_seen()
            .filter(|_| !helper.helper_present(ctx.now()))
            .map(|t| age_label_changes_in(ctx.now().saturating_duration_since(t).as_secs()));
        [self.list.redraw_after(ctx), age].into_iter().flatten().min()
    }

    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        self.list.paint_plan(area, ctx).with_identity(NP_PROJECTION_SEED)
    }
}

#[cfg(test)]
mod now_playing_page_tests {
    use super::*;
    use crate::np_settings::{IdleViewDelay, NowPlayingSettings};
    use crate::{App, Event};

    fn open_np_page(app: &mut App) {
        app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "Now playing");
    }

    #[test]
    fn a_pick_cycles_the_value_and_stages_an_immediate_save() {
        let mut app = App::new(240, 240);
        open_np_page(&mut app);
        assert!(app.take_now_playing_settings_to_save().is_none(), "opening the page saves nothing");
        app.handle_input(vec![NavIntent::Select]); // HOME ROW On -> Off
        let saved = app.take_now_playing_settings_to_save().expect("a pick stages a save");
        assert!(!saved.home_block);
        assert_eq!(app.take_now_playing_settings_to_save(), None, "one save per pick");
        app.handle_input(vec![NavIntent::Down, NavIntent::Select]); // IDLE VIEW 30s -> 1 min
        let saved = app.take_now_playing_settings_to_save().unwrap();
        assert_eq!(saved.idle_view, IdleViewDelay::Min1);
        assert_eq!(app.now_playing_settings(), saved);
    }

    #[test]
    fn the_view_brightness_picker_previews_on_highlight_and_saves_only_on_select() {
        use crate::ViewBright;
        let mut app = App::new(240, 240);
        open_np_page(&mut app);
        assert_eq!(app.view_bright_preview(), None);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "View brightness");
        assert_eq!(app.view_bright_preview(), Some(ViewBright::P30), "focus starts on the saved level");
        app.handle_input(vec![NavIntent::Down]);
        assert_eq!(app.view_bright_preview(), Some(ViewBright::P20));
        assert!(app.take_now_playing_settings_to_save().is_none());
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.take_now_playing_settings_to_save().expect("saved").bright, ViewBright::P20);
        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.view_bright_preview(), None, "leaving ends the preview");
    }

    #[test]
    fn view_style_is_inert_while_album_art_is_off() {
        let mut app = App::new(240, 240);
        app.set_now_playing_settings(NowPlayingSettings { album_art: false, ..NowPlayingSettings::default() });
        open_np_page(&mut app);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]); // VIEW STYLE
        assert!(app.take_now_playing_settings_to_save().is_none());
        assert_eq!(app.now_playing_settings().style, crate::ViewStyle::default());
    }

    #[test]
    fn a_boot_load_keeps_a_saved_off_and_defaults_only_absent_flags() {
        let mut app = App::new(240, 240);
        // Cover saved in the packed byte, level meter saved Off, no status bar record.
        app.handle_event(Event::NowPlayingSettingsLoaded { packed: 0b001_01_0_11, view_percent: 0, level_meter: 0, status_bar: 0xFF });
        let np = app.now_playing_settings();
        assert_eq!((np.style, np.level_meter, np.status_bar), (crate::ViewStyle::Cover, false, true));
    }

    #[test]
    fn the_boot_load_applies_without_staging_a_save() {
        let mut app = App::new(240, 240);
        let loaded = NowPlayingSettings { idle_view: IdleViewDelay::Min5, ..NowPlayingSettings::default() };
        app.handle_event(Event::NowPlayingSettingsLoaded { packed: loaded.to_wire(), view_percent: loaded.bright.percent(), level_meter: 1, status_bar: 1 });
        assert_eq!(app.now_playing_settings(), loaded);
        assert!(app.take_now_playing_settings_to_save().is_none(), "never re-save what was just loaded");
    }

    #[test]
    fn home_block_off_makes_home_pixel_identical_to_having_no_helper() {
        use crate::app::now_playing::{MSG_HELLO, MSG_STATE, MSG_TRACK, NP_PROTO};
        let put = |msg: u8, body: &[u8]| {
            let mut v = vec![NP_PROTO, msg];
            v.extend_from_slice(&(body.len() as u16).to_le_bytes());
            v.extend_from_slice(body);
            v
        };
        let mut hello = 7u32.to_le_bytes().to_vec();
        hello.extend([3, b'M', b'a', b'c']);
        let mut track = 1u32.to_le_bytes().to_vec();
        track.extend([0, 1, b'T', 1, b'A']);
        let mut state = 1u32.to_le_bytes().to_vec();
        state.push(2);
        state.extend(1000u16.to_le_bytes());
        state.extend(1000u32.to_le_bytes());
        state.extend(200_000u32.to_le_bytes());
        let mut with = App::new(240, 240);
        with.set_now_playing_settings(NowPlayingSettings { home_block: false, ..NowPlayingSettings::default() });
        with.with_now_playing(|np, now| {
            np.put(&put(MSG_HELLO, &hello), now).unwrap();
            np.put(&put(MSG_TRACK, &track), now).unwrap();
            np.put(&put(MSG_STATE, &state), now).unwrap();
        });
        let mut without = App::new(240, 240);
        let a: Vec<_> = with.render().pixels().map(|p| p.1).collect();
        let b: Vec<_> = without.render().pixels().map(|p| p.1).collect();
        assert!(a == b, "HOME ROW Off must leave Home exactly as with no helper");
    }

    fn app_with_helper() -> App {
        use crate::app::now_playing::{MSG_HELLO, NP_PROTO};
        let mut hello = 7u32.to_le_bytes().to_vec();
        hello.extend([3, b'M', b'a', b'c']);
        let mut msg = vec![NP_PROTO, MSG_HELLO];
        msg.extend_from_slice(&(hello.len() as u16).to_le_bytes());
        msg.extend(hello);
        let mut app = App::new(240, 240);
        app.with_now_playing(|np, now| {
            np.put(&msg, now).unwrap();
        });
        app
    }

    #[test]
    fn the_np_page_first_frame_already_shows_the_live_helper() {
        let mut app = app_with_helper();
        open_np_page(&mut app);
        let first: Vec<_> = app.render().pixels().map(|p| p.1).collect();
        app.mark_dirty();
        let settled: Vec<_> = app.render().pixels().map(|p| p.1).collect();
        assert!(first == settled, "first frame must equal the settled frame");
    }

    #[test]
    fn last_seen_ages_after_the_helper_leaves() {
        let mut app = app_with_helper();
        let model = |app: &App| app.model_now_playing_for_test();
        let mut src = model(&app);
        // A status read after HELLO counts; the lease then runs out.
        src.touch(Instant::from_micros(10_000_000));
        let _ = src.tick(Instant::from_micros(14_000_000));
        // A later read with no HELLO is not a helper.
        src.touch(Instant::from_micros(60_000_000));
        assert_eq!(src.helper_last_seen(), Some(Instant::from_micros(10_000_000)));
        app.sync_now_playing_from(&src);
        app.tick(14_000_000);
        open_np_page(&mut app);
        app.handle_input(vec![NavIntent::Down; 8]); // scroll Last seen into view
        let _ = app.render();
        assert!(!app.dirty());
        app.tick(69_999_999);
        assert!(!app.dirty(), "the label has not changed yet");
        app.tick(70_000_000);
        assert!(app.dirty(), "<1 min ago becomes 1 min ago");
        assert!(app.render().damage.rects().len() > 0);
    }

    #[test]
    fn age_labels_and_their_next_change() {
        let cases = [
            (0, "<1 min ago", 60),
            (59, "<1 min ago", 1),
            (60, "1 min ago", 60),
            (3599, "59 min ago", 1),
            (3600, "1 hr ago", 3600),
            (86_399, "23 hr ago", 1),
            (86_400, "1 day ago", 86_400),
            (172_800, "2 days ago", 86_400),
        ];
        for (secs, label, next) in cases {
            assert_eq!(age_label(secs), label, "{secs}");
            assert_eq!(age_label_changes_in(secs), Duration::from_secs(next), "{secs}");
        }
    }

    #[test]
    fn a_helper_poll_that_only_refreshes_the_lease_does_not_dirty_the_app() {
        let mut app = app_with_helper();
        let _ = app.render();
        assert!(!app.dirty());
        let mut src = crate::app::now_playing::NowPlaying::new();
        src.clone_from(&app.model_now_playing_for_test());
        src.touch(crate::render::Instant::from_micros(2_000_000));
        app.sync_now_playing_from(&src);
        assert!(!app.dirty(), "a touch-only change draws nothing");
        // ...but the lease itself was stored.
        assert!(app.model_now_playing_for_test().helper_present(crate::render::Instant::from_micros(4_000_000)));
    }
}

// ---- Debug sub-page (bead pico-link-pq40) -------------------------------

const DEBUG_BUFFERED_KEY: ListItemKey = ListItemKey::from_u64(0);
const DEBUG_PROJECTION_SEED: u64 = 62;

/// A Debug toggle row's value: `n/a` when the firmware was built without the
/// capability (and in the emulator), else On/Off.
fn debug_toggle_label(available: bool, on: bool) -> &'static str {
    if !available {
        "n/a"
    } else {
        on_off(on)
    }
}

/// `(available, on)` of the buffered-frame toggle.
fn debug_buffered_of(s: &DisplaySettingsState) -> (bool, bool) {
    (s.debug_buffered_available, s.debug_buffered)
}

fn debug_rows((available, on): (bool, bool)) -> Vec<FieldRow> {
    let tone = if available { Tone::Primary } else { Tone::Secondary };
    vec![FieldRow::action("Buffered frame")
        .with_value(debug_toggle_label(available, on), tone)
        .with_verb(Verb::Select)
        .with_key(DEBUG_BUFFERED_KEY)]
}

fn debug_key((available, on): (bool, bool)) -> PaintKey {
    PaintKey::of(DEBUG_PROJECTION_SEED).fold(u64::from(available)).fold(u64::from(on))
}

/// The DEBUG sub-page. RAM-only toggles: nothing here is persisted, on the
/// wire, or in a backup; every flag resets on boot.
pub(crate) fn build_debug_screen(state: &Rc<RefCell<DisplaySettingsState>>) -> Screen {
    let toggles = debug_buffered_of(&state.borrow());
    let state_for_activate = Rc::clone(state);
    let list = FieldList::new(debug_rows(toggles)).with_help(|key| (key == DEBUG_BUFFERED_KEY).then(|| HelpRef::page(&help::BUFFERED_FRAME))).on_activate_key(move |key| {
        let mut s = state_for_activate.borrow_mut();
        if key == DEBUG_BUFFERED_KEY && s.debug_buffered_available {
            s.debug_buffered = !s.debug_buffered;
        }
        Action::None
    });
    let view = DebugView { list, state: Rc::clone(state), projection_key: debug_key(toggles) };
    Screen::new("Debug", vec![Box::new(view)]).with_id(ScreenId::SettingsDebug)
}

struct DebugView {
    list: FieldList,
    state: Rc<RefCell<DisplaySettingsState>>,
    projection_key: PaintKey,
}

impl Widget for DebugView {
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
        self.list.measure(constraints, ctx)
    }

    fn is_focusable(&self) -> bool {
        self.list.is_focusable()
    }

    fn activation(&self) -> Option<Verb> {
        self.list.activation()
    }

    fn sync(&mut self, _ctx: &RenderCtx) {
        let toggles = debug_buffered_of(&self.state.borrow());
        let key = debug_key(toggles);
        if key != self.projection_key {
            self.list.set_rows(debug_rows(toggles));
            self.projection_key = key;
        }
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        self.list.on_focus(event)
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        self.list.on_intent(intent)
    }

    /// Forwards `list`'s Y label (`info` or the inert dot).
    fn chrome_contribution(&self, ctx: &RenderCtx) -> Option<ChromeContribution> {
        self.list.chrome_contribution(ctx)
    }

    fn selected_index(&self) -> Option<usize> {
        Some(self.list.selected_index())
    }

    fn selected_key(&self) -> Option<ListItemKey> {
        self.list.selected_key()
    }

    fn scroll_top(&self) -> Option<usize> {
        self.list.scroll_top()
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        self.list.render(area, ctx, target)
    }

    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        self.list.redraw_after(ctx)
    }

    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        self.list.paint_plan(area, ctx).with_identity(DEBUG_PROJECTION_SEED)
    }
}

// --- SCREENSAVER sub-page (bead `pico-link-sube.5`, Aurora design sec 4 and 6) ---

const SS_DISCONNECTED_KEY: ListItemKey = ListItemKey::from_u64(30);
const SS_AFTER_KEY: ListItemKey = ListItemKey::from_u64(31);
const SS_BRIGHT_KEY: ListItemKey = ListItemKey::from_u64(32);
const SS_CONNECTED_KEY: ListItemKey = ListItemKey::from_u64(33);
const SS_SPEED_KEY: ListItemKey = ListItemKey::from_u64(34);
const SS_PROJECTION_SEED: u64 = 79;

/// Starts after always; Brightness unless both types are Black; then the
/// type per link state (Disconnected, Connected); Speed only when either is
/// Aurora. Rows are hidden, not greyed, and their values are kept in the
/// settings.
fn screensaver_rows(current: DisplaySettings) -> Vec<FieldRow> {
    let mut rows = vec![FieldRow::action("Starts after").with_value(current.timeout.label(), Tone::Primary).with_key(SS_AFTER_KEY)];
    if current.mode != ScreensaverMode::Off || current.connected_mode != ScreensaverMode::Off {
        rows.push(FieldRow::action("Brightness").with_value(saver_bright_label(current.saver_bright), Tone::Primary).with_key(SS_BRIGHT_KEY));
    }
    rows.push(FieldRow::action("Disconnected").with_value(current.mode.label(), Tone::Primary).with_key(SS_DISCONNECTED_KEY));
    rows.push(FieldRow::action("Connected").with_value(current.connected_mode.label(), Tone::Primary).with_key(SS_CONNECTED_KEY));
    if current.mode == ScreensaverMode::Aurora || current.connected_mode == ScreensaverMode::Aurora {
        rows.push(FieldRow::action("Speed").with_value(current.saver_speed.label(), Tone::Primary).with_key(SS_SPEED_KEY));
    }
    rows
}

fn screensaver_help(key: ListItemKey) -> Option<HelpRef> {
    let text = match key {
        SS_AFTER_KEY => &help::STARTS_AFTER,
        SS_BRIGHT_KEY => &help::SAVER_BRIGHTNESS,
        SS_DISCONNECTED_KEY => &help::SAVER_DISCONNECTED,
        SS_CONNECTED_KEY => &help::SAVER_CONNECTED,
        _ => return None,
    };
    Some(HelpRef::page(text))
}

fn screensaver_key(current: DisplaySettings) -> PaintKey {
    PaintKey::of(SS_PROJECTION_SEED)
        .fold(u64::from(current.mode.to_wire()))
        .fold(u64::from(current.connected_mode.to_wire()))
        .fold(u64::from(current.timeout.as_secs()))
        .fold(u64::from(current.saver_bright.to_wire()))
        .fold(u64::from(current.saver_speed.to_wire()))
}

/// The SCREENSAVER page: up to five pickers, no inline cycling.
pub(crate) fn build_screensaver_screen(state: &Rc<RefCell<DisplaySettingsState>>) -> Screen {
    let current = state.borrow().shown();
    let projection_key = screensaver_key(current);
    let state_for_activate = Rc::clone(state);
    let list = FieldList::new(screensaver_rows(current)).with_help(screensaver_help).on_activate_key(move |key| {
        let kind = match key {
            SS_DISCONNECTED_KEY => SettingsPickerKind::SaverDisconnected,
            SS_CONNECTED_KEY => SettingsPickerKind::SaverConnected,
            SS_AFTER_KEY => SettingsPickerKind::ScreensaverTimeout,
            SS_BRIGHT_KEY => SettingsPickerKind::SaverBright,
            SS_SPEED_KEY => SettingsPickerKind::SaverSpeed,
            _ => return Action::None,
        };
        let state = Rc::clone(&state_for_activate);
        Action::PushView(Box::new(move || build_settings_picker_screen(kind, &state)))
    });
    let view = ScreensaverView { list, state: Rc::clone(state), projection_key };
    Screen::new("Screensaver", vec![Box::new(view)]).with_id(ScreenId::SettingsScreensaver)
}

/// [`FieldList`] kept synced to the live display settings, same
/// wrap-and-forward shape as [`NowPlayingView`].
struct ScreensaverView {
    list: FieldList,
    state: Rc<RefCell<DisplaySettingsState>>,
    projection_key: PaintKey,
}

impl Widget for ScreensaverView {
    fn measure(&self, constraints: Size, ctx: &RenderCtx) -> Size {
        self.list.measure(constraints, ctx)
    }

    fn is_focusable(&self) -> bool {
        self.list.is_focusable()
    }

    fn activation(&self) -> Option<Verb> {
        self.list.activation()
    }

    fn sync(&mut self, _ctx: &RenderCtx) {
        let current = self.state.borrow().shown();
        let key = screensaver_key(current);
        if key != self.projection_key {
            self.list.set_rows(screensaver_rows(current));
            self.projection_key = key;
        }
    }

    fn on_focus(&mut self, event: FocusEvent) -> Action {
        self.list.on_focus(event)
    }

    fn on_intent(&mut self, intent: NavIntent) -> Action {
        self.list.on_intent(intent)
    }

    /// Forwards `list`'s Y label (`info` or the inert dot).
    fn chrome_contribution(&self, ctx: &RenderCtx) -> Option<ChromeContribution> {
        self.list.chrome_contribution(ctx)
    }

    fn selected_index(&self) -> Option<usize> {
        Some(self.list.selected_index())
    }

    fn selected_key(&self) -> Option<ListItemKey> {
        self.list.selected_key()
    }

    fn scroll_top(&self) -> Option<usize> {
        self.list.scroll_top()
    }

    fn render(&self, area: Rectangle, ctx: &RenderCtx, target: &mut Canvas<'_>) -> Result<(), Infallible> {
        self.list.render(area, ctx, target)
    }

    fn redraw_after(&self, ctx: &RenderCtx) -> Option<Duration> {
        self.list.redraw_after(ctx)
    }

    fn paint_plan(&self, area: Rectangle, ctx: &RenderCtx) -> PaintPlan {
        self.list.paint_plan(area, ctx).with_identity(SS_PROJECTION_SEED)
    }
}

#[cfg(test)]
mod screensaver_page_tests {
    use super::*;
    use crate::App;

    fn open_page(app: &mut App) {
        app.handle_input(vec![NavIntent::ShortcutY, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "Screensaver");
    }

    fn labels(app: &mut App) -> Vec<String> {
        let _ = app.render();
        rows_for(app.display_settings.borrow().shown()).iter().map(|r| String::from(r.label.as_str())).collect()
    }

    fn rows_for(current: DisplaySettings) -> Vec<FieldRow> {
        screensaver_rows(current)
    }

    #[test]
    fn rows_are_hidden_by_type_and_values_are_kept() {
        use ScreensaverMode::{Aurora, Dim, Off};
        let base = DisplaySettings { saver_bright: SaverBright::from_wire(70), ..DisplaySettings::default() };
        let names = |d, c| screensaver_rows(DisplaySettings { mode: d, connected_mode: c, ..base }).iter().map(|r| String::from(r.label.as_str())).collect::<Vec<_>>();
        assert_eq!(names(Off, Off), ["Starts after", "Disconnected", "Connected"]);
        assert_eq!(names(Dim, Off), ["Starts after", "Brightness", "Disconnected", "Connected"]);
        assert_eq!(names(Off, Dim), ["Starts after", "Brightness", "Disconnected", "Connected"]);
        for (d, c) in [(Aurora, Off), (Off, Aurora), (Aurora, Dim), (Dim, Aurora), (Aurora, Aurora)] {
            assert_eq!(names(d, c), ["Starts after", "Brightness", "Disconnected", "Connected", "Speed"], "{d:?} {c:?}");
        }
        let rows = screensaver_rows(DisplaySettings { mode: Aurora, connected_mode: Dim, ..base });
        assert_eq!(rows[1].value(), Some("70%"));
        assert_eq!((rows[2].value(), rows[3].value()), (Some("Aurora"), Some("Dim")));
    }

    #[test]
    fn root_row_reads_never_when_the_timeout_is_never() {
        let never = DisplaySettings { mode: ScreensaverMode::Aurora, timeout: ScreensaverTimeout::Never, ..DisplaySettings::default() };
        assert_eq!(saver_summary(never), "Never");
        let min5 = DisplaySettings { timeout: ScreensaverTimeout::Min5, ..never };
        assert_eq!(saver_summary(min5.with_mode(ScreensaverMode::Aurora)), "Aurora");
        assert_eq!(saver_summary(DisplaySettings { connected_mode: ScreensaverMode::Dim, ..min5 }), "Mixed");
    }

    #[test]
    fn a_565_panel_offers_no_aurora_and_shows_a_stored_one_as_dim_without_rewriting_it() {
        let stored = DisplaySettings { mode: ScreensaverMode::Aurora, connected_mode: ScreensaverMode::Aurora, ..DisplaySettings::default() };
        let mut app = App::new(240, 240);
        app.set_panel_art666(false);
        app.set_display_settings(stored);
        open_page(&mut app);
        assert_eq!(labels(&mut app), ["Starts after", "Brightness", "Disconnected", "Connected"], "Speed hidden");
        // The live picker: focus starts on the shown Dim, and Down finds nothing below it.
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "Disconnected");
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        let saved = app.take_display_settings_to_save().expect("a pick saves");
        assert_eq!(saved.mode, ScreensaverMode::Dim, "no Aurora option to land on");
        assert_eq!(saved.connected_mode, ScreensaverMode::Aurora, "the other, untouched row keeps its stored Aurora");
        app.handle_input(vec![NavIntent::Back]);
        let stored = saved;
        assert_eq!(app.display_settings(), stored, "storage untouched");
        assert_eq!(saver_summary(app.display_settings.borrow().shown()), "Dim");
        // The same stored value on a 666 panel is Aurora again.
        app.set_panel_art666(true);
        assert!(!app.aurora_blocked());
        assert_eq!(labels(&mut app), ["Starts after", "Brightness", "Disconnected", "Connected", "Speed"]);
    }

    #[test]
    fn disconnected_picker_picks_aurora_then_the_page_shows_speed() {
        let mut app = App::new(240, 240);
        open_page(&mut app);
        assert_eq!(labels(&mut app), ["Starts after", "Disconnected", "Connected"], "default Black/Black hides Brightness and Speed");
        app.handle_input(vec![NavIntent::Down, NavIntent::Select]); // Disconnected picker, focus on the checked Black
        assert_eq!(app.current_screen_title(), "Disconnected");
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]); // Black -> Dim -> Aurora, pick
        let saved = app.take_display_settings_to_save().expect("a pick stages a save");
        assert_eq!((saved.mode, saved.connected_mode), (ScreensaverMode::Aurora, ScreensaverMode::Off));
        assert!(app.take_display_settings_to_apply().is_some());
        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.current_screen_title(), "Screensaver");
        let _ = app.render();
        assert_eq!(labels(&mut app), ["Starts after", "Brightness", "Disconnected", "Connected", "Speed"]);
    }

    #[test]
    fn connected_picker_sets_only_the_connected_type() {
        let mut app = App::new(240, 240);
        open_page(&mut app);
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]); // Connected picker
        assert_eq!(app.current_screen_title(), "Connected");
        app.handle_input(vec![NavIntent::Down, NavIntent::Select]); // Black -> Dim
        let saved = app.take_display_settings_to_save().expect("saved");
        assert_eq!((saved.mode, saved.connected_mode), (ScreensaverMode::Off, ScreensaverMode::Dim));
    }

    #[test]
    fn type_picker_order_is_black_dim_aurora() {
        let (options, checked) = screensaver_mode_options(ScreensaverMode::Dim, true);
        let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["Black", "Dim", "Aurora"]);
        assert_eq!(checked, Some(ListItemKey::from_u64(u64::from(ScreensaverMode::Dim.to_wire()))));
    }

    #[test]
    fn pickers_open_focused_on_the_checked_value() {
        // Non-default config, so a picker opening on row 0 would be caught:
        // Disconnected = Aurora and Connected = Dim (not the first option),
        // Starts after = Never (last option).
        let mut app = App::new(240, 240);
        app.set_display_settings(DisplaySettings {
            mode: ScreensaverMode::Aurora,
            connected_mode: ScreensaverMode::Dim,
            timeout: ScreensaverTimeout::Never,
            ..DisplaySettings::default()
        });
        let _ = app.take_display_settings_to_apply();
        open_page(&mut app);
        // Rows: 0 Starts after, 1 Brightness, 2 Disconnected, 3 Connected, 4 Speed.
        for (row, title) in [(0usize, "Starts after"), (2, "Disconnected"), (3, "Connected")] {
            let mut intents = vec![NavIntent::Down; row];
            intents.push(NavIntent::Select);
            app.handle_input(intents);
            assert_eq!(app.current_screen_title(), title);
            // Select immediately: if focus opened on the checked row, the pick
            // equals the current value; row 0 would change it.
            app.handle_input(vec![NavIntent::Select]);
            let saved = app.take_display_settings_to_save().expect("a pick stages a save");
            assert_eq!((saved.mode, saved.connected_mode), (ScreensaverMode::Aurora, ScreensaverMode::Dim), "{title}");
            assert_eq!(saved.timeout, ScreensaverTimeout::Never, "{title}");
            let _ = app.take_display_settings_to_apply();
            app.handle_input(vec![NavIntent::Back]);
            assert_eq!(app.current_screen_title(), "Screensaver");
            // Return the page focus to row 0 for the next iteration.
            app.handle_input(vec![NavIntent::Up; 5]);
        }
    }

    #[test]
    fn starts_after_offers_the_long_timeouts() {
        let (options, _) = screensaver_timeout_options(DisplaySettings::default());
        let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
        for want in ["10 min", "15 min", "20 min", "30 min", "Never"] {
            assert!(labels.contains(&want), "{want} missing from {labels:?}");
        }
    }

    #[test]
    fn brightness_picker_previews_the_highlight_and_saves_only_on_select() {
        let mut app = App::new(240, 240);
        app.set_display_settings(DisplaySettings { mode: ScreensaverMode::Aurora, ..DisplaySettings::default() });
        let _ = app.take_display_settings_to_apply();
        open_page(&mut app);
        app.handle_input(vec![NavIntent::Down, NavIntent::Select]); // Brightness picker
        assert_eq!(app.current_screen_title(), "Brightness");
        assert_eq!(app.saver_bright_preview(), Some(SaverBright::AUTO), "focus starts on the saved level");
        app.handle_input(vec![NavIntent::Down]);
        assert_eq!(app.saver_bright_preview(), Some(SaverBright::from_wire(100)));
        assert_eq!(app.take_display_settings_to_save(), None, "highlighting saves nothing");
        app.handle_input(vec![NavIntent::Select]);
        assert_eq!(app.take_display_settings_to_save().expect("saved").saver_bright, SaverBright::from_wire(100));
        app.handle_input(vec![NavIntent::Back]);
        assert_eq!(app.saver_bright_preview(), None, "leaving ends the preview");
    }

    #[test]
    fn speed_row_shows_when_either_row_is_aurora_and_its_picker_saves_the_speed() {
        let mut app = App::new(240, 240);
        app.set_display_settings(DisplaySettings::default().with_mode(ScreensaverMode::Dim));
        let _ = app.take_display_settings_to_apply();
        open_page(&mut app);
        assert!(!labels(&mut app).contains(&String::from("Speed")), "Dim hides Speed");
        // Aurora on the CONNECTED row alone is enough.
        app.set_display_settings(DisplaySettings { connected_mode: ScreensaverMode::Aurora, ..DisplaySettings::default() });
        let _ = app.take_display_settings_to_apply();
        let _ = app.render();
        assert_eq!(labels(&mut app).len(), 5);
        let rows = screensaver_rows(DisplaySettings { connected_mode: ScreensaverMode::Aurora, ..DisplaySettings::default() });
        assert_eq!(rows[4].value(), Some("Normal"), "default is Normal");
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Down, NavIntent::Select]);
        assert_eq!(app.current_screen_title(), "Speed");
        app.handle_input(vec![NavIntent::Down, NavIntent::Down, NavIntent::Select]); // Normal -> Fast -> Faster
        assert_eq!(app.take_display_settings_to_save().expect("saved").saver_speed, SaverSpeed::Faster);
    }

    /// Bead `pico-link-0o7o`: default Off; A toggles in place and stages a
    /// save; the strip and `why?` follow the setting while the log is kept.
    #[test]
    fn audio_warnings_row_toggles_and_gates_the_shown_faults() {
        use crate::app::FaultKey;
        use crate::Event;

        let mut app = App::new(240, 240);
        app.handle_event(Event::FaultRaised { key: FaultKey::AirCongested, value: None, count: 1 });
        assert!(app.model().fault_log.entry(FaultKey::AirCongested).is_some(), "recorded while Off");
        assert!(app.model().shown_faults().entry(FaultKey::AirCongested).is_none(), "hidden by default");
        assert!(app.take_audio_warnings_to_save().is_none());

        app.set_audio_warnings(true);
        assert!(app.model().shown_faults().entry(FaultKey::AirCongested).is_some());
        assert!(app.take_audio_warnings_to_save().is_none(), "a boot load never saves");

        app.request_audio_warnings(false);
        assert_eq!(app.take_audio_warnings_to_save(), Some(false));
        assert!(app.take_audio_warnings_to_save().is_none());
    }
}
