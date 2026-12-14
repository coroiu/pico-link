# Backup / Restore: web companion UX

Uma, 2026-12-06, bead pico-link-vu67.5 (S7, epic pico-link-vu67). Refines sec 7
of `2026-12-06-device-state-export-import.md`. Builds on the S6 session API
(`web/src/session/backup.ts`, `web/src/proto/backupFile.ts`) and the on-device
re-pair copy in `2026-12-06-unbonded-devices-ux.md`. Ruby builds from this.

Main job: move a Pimoroni setup onto the custom board. Secondary: a manual
rollback point before experimenting. Both are rare, deliberate actions, so the
UI is calm and wordy where it matters (what gets lost, what to do next) and
never one click from changing the board.

## 1. Placement

**Recommended: a gear button at the right of the top-bar tabs opens a
`Settings` view. Its first (for now only) section is `Backup and restore`.**

- Backup is a once-a-year action. A full text tab beside Home and Effects
  gives it the same weight as daily controls. A gear does not, and the
  Settings view is where display, buffering and bitrate-floor controls go
  when the web grows them.
- `HomeTab` becomes `"home" | "fx" | "settings"`. The gear is a
  `role="tab"` button with `aria-label="Settings"`, the same underline
  selected state as the text tabs, 20px gear icon, disabled when not
  connected like the others. Fits compact mode (icon only).
- `?tab=settings` opens straight to it (same DEMO hook as `?tab=fx`) for
  headless screenshots.
- The mini live strip shows on Settings too (it shows on every non-Home tab).

Alternative (Andreas decision D1): a third text tab `Backup`. Same content,
no Settings shell.

## 2. Page layout

```
Settings                                                       (h1, 22px)

+- Backup and restore --------------------------------------------- (h2) -+
|                                                                         |
|  +- Back up this board ------------+  +- Restore from a backup -------+ |
|  | Saves your effects, your        |  | Adds the effects, headphones  | |
|  | headphones' names and effect    |  | and settings from a backup    | |
|  | choices, and the dongle's       |  | file to this board. Nothing   | |
|  | settings to a file on this      |  | on this board is deleted.     | |
|  | computer.                       |  |                               | |
|  |                                 |  |  [ Choose backup file... ]    | |
|  | Not included: Bluetooth         |  |  or drop it here              | |
|  | pairings. ...                   |  |                               | |
|  |                                 |  +-------------------------------+ |
|  | This board: 6 effects,          |                                    |
|  | 4 headphones.                   |                                    |
|  |   [ Download backup ]           |                                    |
|  +---------------------------------+                                    |
+-------------------------------------------------------------------------+
```

- Two cards side by side at `lg`, stacked below. Cards use the existing
  `rounded-md border border-border bg-card p-4` look (LibraryPanel).
- Card titles are h3, 16px semibold. Body 14px `text-muted-foreground`,
  line-height 1.55 (ConnectScreens). Emphasised facts (counts, names) in
  `text-foreground`.
- Once a restore file is chosen, the Restore card grows to full width and
  the Backup card moves below it (`order` swap), because the review is the
  only thing that matters at that point.
- Colours: `primary` for the one primary action per card; `warning` text +
  left border for "needs pairing" and newer-firmware notes (these are
  consequences, not faults); `destructive` only for errors that stopped the
  flow; `success` for the completion tick. Nothing in this flow is
  destructive to the board, so no red buttons.

## 3. Availability gates (both cards)

Checked in this order; the first match replaces both cards' bodies.

| Condition | Shown | Strings |
|---|---|---|
| Not connected | Unreachable: the app shows ConnectScreens and tabs are disabled. If the link drops mid-flow, see sec 6 `transport`. | - |
| `!backupAvailable(session)` | Centered gate, same style as `effects-firmware-gate` | h2 `Backup needs newer firmware` / p `This dongle's firmware can't back up or restore yet. Update its firmware, then reload this page.` |
| library not loaded (`presetsReady` false or no library snapshot) | Buttons disabled, one line under them | `Loading the dongle's effects and headphones...` |
| A restore is uploading/applying | Backup button disabled | (no extra text; the Restore card shows progress) |

## 4. Backup flow

States: `idle -> preparing -> saved | failed`.

1. **idle.** Card body (exact strings):
   - `Saves your effects, your headphones' names and effect choices, and the dongle's settings (display, buffering, bitrate floor, Now Playing) to a file on this computer.`
   - `Not included: Bluetooth pairings. Each pairing only works with the board that made it, so after restoring onto another board you pair each pair of headphones once.`
   - `The file contains your headphones' names and Bluetooth addresses. No keys or passwords.` (13px, `text-3`)
   - Live line from the library snapshot: `This board: {effects(n)}, {headphones(m)}.`
   - Button (primary): `Download backup`
2. **preparing.** Button disabled, label `Preparing backup...` with an inline
   spinner. Under 1 s in practice; no progress bar.
3. **saved.** `backupExport` returned a `BackupFile`: serialise with
   `serializeBackupFile`, download via a Blob + `<a download={backupFileName(file)}>`
   click, then show under the button (role="status"):
   `Saved {filename}: {effects(n)}, {headphones(m)} and settings.` with a
   success tick. Counts come from `file.contents`, not the library snapshot
   (they describe what is in the file). Button returns to `Download backup`.
4. **failed.** Error line under the button (role="alert"), copy from sec 6.
   Button stays enabled for a retry.

Read-only on the device and safe while streaming, so no warning about audio.

## 5. Restore flow

States (one reducer, `restoreFlow.ts`):
`idle -> checking -> staging -> review -> [backingUp] -> applying -> done | partial | failed`,
plus `fileError` (from idle, local only) and `upToDate` (from review).

### 5.1 idle

- `Adds the effects, headphones and settings from a backup file to this board. Nothing on this board is deleted.`
- Button (outline, not primary: it starts a review, not a change):
  `Choose backup file...` opening a hidden `<input type="file" accept=".json,application/json">`.
- Drop target: the whole Restore card (not the page: Effects owns page-wide
  drop for .txt). Hint line `or drop it here`; while dragging over, the card
  border turns `accent` dashed with `Drop to check this backup`.
- File-size cap before reading: reject `file.size > 64 KiB` as `notBackup`
  (a real file is about 2 KB). Also apply the S6-review caps in
  `parseBackupFile` (sec 9).

### 5.2 checking (local, no device traffic)

`parseBackupFile(text)`. Errors go to `fileError` (sec 6), shown in the
Restore card with a `Choose another file` button. Success goes straight to
staging; there is no separate "file looks fine" screen.

### 5.3 staging (device, writes nothing)

`restorePlan(session, loaded)`: BEGIN, chunks, PLAN. One line, role="status":
`Checking the backup against this board...`. Under 1 s. Failures go to
`failed` with sec 6 copy. `storeFull` is not a dead end: it renders the
review with the store-full block (5.5) in place of the Restore button.

### 5.4 review (the explicit confirmation)

Focus moves to the review heading on entry (`tabIndex={-1}`, `.focus()`).

```
Restore from backup                                          (h3, 18px)
pico-link-backup-pimoroni_pico_plus2_w-20261206.json
Made 6 Dec 2026 on a Pimoroni Pico Plus 2 W · firmware 0.9.3   (13px text-3)

What changes on this board
  Settings      3 changed
  Effects       Warm, Bright  new
                Bass+         replaces the one on this board
  Headphones    Sony WH-1000XM5     added · needs pairing · effect Warm
                AirPods Pro         updated · stays paired · effect Off
                Bose QC45           added · needs pairing · effect Bass+

| ! 2 headphones will need pairing on this board: Sony WH-1000XM5,
|   Bose QC45. Pairings can't be copied between boards. Everything else
|   about them is restored, so you only pair each one once.

Nothing on this board is deleted. Effects and headphones that are only
on this board stay as they are. Where both have the same effect name or
the same headphones, the backup's version is used.

Audio may drop out for a moment while the board saves.

[x] Download a backup of this board first

                                    [ Cancel ]  [ Restore 9 changes ]
```

Rows and exact strings:

- **File line:** `{filename}` (from the picked File) then
  `Made {date} on {boardName} · firmware {file.firmware}`. Date: locale
  medium date from `file.created`; omit `Made {date} ` if empty/invalid.
  Omit ` · firmware ...` if empty. `boardName`: `pimoroni_pico_plus2_w` ->
  `a Pimoroni Pico Plus 2 W`, `pico_link_hw` -> `a Pico Link board`,
  `unknown` -> `an unknown board`.
- **Settings:** `{n} changed` from `plan.settingsChanged`; 0 ->
  `already the same`.
- **Effects:** each backup effect name with a tag: `new` or
  `replaces the one on this board`. The tag is computed by name against the
  live library snapshot; if those tallies disagree with
  `plan.effectsCreate`/`effectsOverwrite` (library moved), drop the per-name
  tags and show `{create} new, {overwrite} replaced` instead. The plan is the
  truth. None in backup -> `none in this backup`.
- **Headphones:** from `summary.devices` (the S6 `PlannedDevice[]`), in image
  order. Name, then a tag from `decision`:
  `newKeyless` -> `added · needs pairing`; `updateBonded` ->
  `updated · stays paired`; `updateKeyless` -> `updated · needs pairing`.
  Then ` · effect {effect ?? "Off"}`. "needs pairing" in `warning`. None ->
  `none in this backup`. On narrow screens the tag wraps under the name.
- **Pairing note** (only if `needPairing.length > 0`), warning left-border box:
  - 1: `{name} will need pairing on this board. Pairings can't be copied between boards. Everything else about it is restored, so you only pair once.`
  - n: `{n} headphones will need pairing on this board: {names joined ", "}. Pairings can't be copied between boards. Everything else about them is restored, so you only pair each one once.`
- **Newer-firmware note** (only if `skippedUnknown > 0`), warning box:
  `This backup was made by newer firmware. {k} item(s) in it aren't understood by this board's firmware and will be skipped. Update this board's firmware to restore everything.`
- **Merge sentence** (always): as in the sketch.
- **Audio sentence** (always): `Audio may drop out for a moment while the board saves.`
- **Back-up-first checkbox:** native `<input type="checkbox">` + label
  `Download a backup of this board first`, default **checked**. If the live
  library has 0 effects and 0 devices (the typical fresh custom board), hide
  the checkbox and show nothing: there is nothing to save. (D2.)
- **Device editor open** (`extras.deviceEditorOpen` from telemetry, live):
  replace the Restore button's enabled state with disabled + a line above the
  buttons, role="status": `The effect editor is open on the dongle. Close it there (press B) to continue.`
  It re-enables on its own when the editor closes. (Pairing-wizard busy is
  not in telemetry; it surfaces as the `busy device` error on Apply.)
- **Buttons:** `Cancel` (outline) sends `restoreAbort` and returns to idle.
  Primary `Restore {total} change(s)` where
  `total = settingsChanged + effectsCreate + effectsOverwrite + devicesNew + devicesUpdate`.
  `Esc` inside the review = Cancel. No second "are you sure" modal: this
  screen is the confirmation, and its button names the count.

**upToDate:** if `total === 0` and `skippedUnknown === 0`, skip the list:
`This board already matches the backup. Nothing to restore.` + `Done`
(sends abort). If `total === 0` but `skippedUnknown > 0`, show the same
line plus the newer-firmware note.

### 5.5 store full (inside review)

Rendered instead of the pairing note / checkbox / Restore button; the change
list above stays so the user sees why.

```
| x This board doesn't have room for this backup.
|   It holds up to 8 effects and 8 headphones. To make room, delete
|   2 effects and forget 1 pair of headphones on this board, then try again.
|   Delete effects in the Effects tab. Forget headphones on the dongle:
|   Devices, select them, press X.
                                         [ Cancel ]  [ Check again ]
```

- Line 1: `This board doesn't have room for this backup.`
- Line 2: `It holds up to {maxEffects} effects and {maxDevices} headphones. To make room, {parts}, then try again.`
  where parts = `delete {effectsOver} effect(s)` and/or
  `forget {devices(devicesOver)}` joined with ` and `. Capacities from the
  library snapshot (fall back to 8/8).
- Help lines, each only if its count > 0:
  `Delete effects in the Effects tab.` (an inline link that switches tab) /
  `Forget headphones on the dongle: Devices, select them, press X.`
- `Check again` re-runs staging with the held file. No forced eviction, no
  partial restore, per the design of record.

### 5.6 backingUp (if the checkbox was on)

Status line: `Saving a backup of this board first...`. Runs `backupExport`,
triggers the download (filename per `backupFileName`, which carries this
board's name and date, so it does not collide with the file being restored
unless same board same day; browsers then add ` (1)`). If it fails: stop
before Apply and show
`Couldn't save a backup of this board, so nothing was restored. {failure copy}`
with `Try again` and `Restore without a backup` (outline).

### 5.7 applying

Then `restoreApply(session, planToken, { onProgress })`:

- Native `<progress max={total} value={done}>` labelled
  `Restoring... {done} of {total}` (role="status", `aria-live="polite"`,
  announce at most every 25%).
- `Keep the dongle plugged in.` under it.
- Cancel is not offered (the device cannot undo queued writes). Tabs stay
  usable; the flow lives in a controller above the tab view (sec 8), so
  switching tabs does not stop it. `beforeunload` prompt while applying.
- **Auto re-plan on `noSession` or `conflict` from APPLY** (before any write).
  The 2 s host lease drops staging whenever polling pauses (a hidden tab
  pauses the session loop), so a user who reads the review in another window
  will hit `noSession` on every slow read. Handle it silently: re-run
  `restorePlan` with the held file; if the new plan's counts and decisions are
  identical, apply it without asking; otherwise return to review with a notice
  at the top (role="status"):
  `Something changed on the dongle while you were reviewing. Here's the updated list.`
  At most one silent retry per click.

### 5.8 done

Focus moves to the result heading. Success tick + h3 `Restore complete`, then:

- `{total} change(s) saved on this board.`
- If any devices need pairing (from the held plan):
  - 1: `{name} needs pairing.`
  - n: `{n} headphones need pairing: {names}.`
  - then: `On the dongle, open Devices, select the headphones and press A. Put them in pairing mode, then press A again. Their effect and settings come back as soon as they pair.`
- Buttons: `Done` (returns to idle; sends abort to free the device result).

### 5.9 partial (`outcome.partial`)

Warning icon + h3 `Restore partly finished`, then:

- `{done - failed} of {total} changes were saved. {first} {andMore} couldn't be saved.`
  `first` = `"{name}"` of `summary.effects[failedIndex]` or
  `summary.devices[failedIndex]` by `failedKind`; `andMore` =
  ` and {failed - 1} more` when failed > 1. If the index is out of range, use
  `{failed} item(s) couldn't be saved.`
- `Restore the same file again to finish. It's safe to repeat: anything already restored is skipped, and nothing is duplicated or deleted.`
- The needs-pairing block from 5.8, if any.
- Buttons: `Restore again` (primary; re-runs staging with the held file and
  the checkbox forced off, since the board is now mid-restore) and `Done`.

### 5.10 Resume after a reload or reconnect

On Settings mount (and on reconnect when the controller still holds a file),
call `restoreStatus` once:

- `applying` -> show 5.7 progress and keep polling to completion. With no held
  file (page reloaded), show counts only and omit names.
- `complete` with a held file from this page-load -> show 5.8/5.9.
- anything else, or `complete` with no held file -> idle. Do not nag about an
  old result.

## 6. Error copy

Every message is one or two plain sentences, says whether anything changed,
and says what to do. `role="alert"`, `text-destructive`, with the recovery
button beside it.

### 6.1 File errors (local, `BackupFileError`; nothing sent to the dongle)

| kind | Copy | Button |
|---|---|---|
| `notBackup` (incl. too big) | `This isn't a Pico Link backup file.` | `Choose another file` |
| `unsupportedVersion` | `This backup was made by a newer version of this page. Reload the page to get the latest version, then try again.` | `Reload page` |
| `corrupt` | `This backup file is damaged and can't be read.` | `Choose another file` |
| `shaMismatch` | `This backup file has been changed or cut short since it was saved, so it can't be trusted. Use an untouched copy.` | `Choose another file` |
| `badImage` / `unsupportedProto` | `This backup was made by newer firmware. Update this board's firmware, then try again.` | `Choose another file` |
| `badImage` / any other code | `This backup file is damaged and can't be read.` | `Choose another file` |

### 6.2 Device failures (`BackupFailure`)

`{nothing}` below = ` Nothing was changed.` Appended in every phase before
APPLY was accepted (staging, review, backingUp). Never appended during or
after applying.

| kind | Copy | Button |
|---|---|---|
| `unavailable` | Gate (sec 3). | - |
| `notReady` | `The dongle is still starting up. Try again in a few seconds.{nothing}` | `Try again` |
| `busy` editor | `The effect editor is open on the dongle. Close it there (press B), then try again.{nothing}` | `Try again` |
| `busy` device | `The dongle is busy pairing or connecting headphones. Wait for it to finish, then try again.{nothing}` | `Try again` |
| `noSession` (staging) | `The dongle dropped the upload. Try again.{nothing}` | `Try again` |
| `noSession` / `conflict` (apply, after the one silent retry) | `The dongle's contents keep changing. Close any open screens on the dongle, then try again.{nothing}` | `Try again` |
| `storeFull` | Sec 5.5 (not an error line). | - |
| `invalidContent` | `{subject} in this backup has {problem}, so it can't be restored.{nothing}` (table below) | `Choose another file` |
| `timeout` / `transport` before APPLY | `Lost contact with the dongle. Check it's plugged in, then try again.{nothing}` | `Try again` |
| `timeout` / `transport` / `noSession` during or after APPLY | `Lost contact with the dongle during the restore. Reconnect it, then restore the same file again. It's safe to repeat: nothing is duplicated or deleted.` | `Restore again` (enabled once reconnected) |
| `crcMismatch` (export, after S6's one retry) | `The backup got garbled on its way from the dongle. Try again.` | `Try again` |
| `badReply` | `The dongle sent a reply this page doesn't understand. Reload the page and try again. If it keeps happening, update the dongle's firmware.` | `Reload page` |
| `rejected` | `The dongle refused the restore (error {OpError name}).{nothing}` | `Try again` |

**invalidContent wording.** `subject`: section `effects` ->
`The effect "{summary.effects[index].name}"`; `devices` ->
`The headphones "{summary.devices[index].name}"`; null or out of range ->
`Something`. `problem` by `error`:
GainRange `a gain outside the allowed range`, FreqRange
`a frequency outside the allowed range`, QRange `a Q value outside the allowed range`,
PreampRange `a preamp outside the allowed range`, BandCount `too many bands`,
ReservedBandKind `a band type this firmware doesn't know`, NameInvalid
`a name that isn't allowed`, NameTaken `the same name as another effect in the backup`,
InvalidRequest `damaged data`. Special case BlobVersion: use the
`badImage/unsupportedProto` copy (newer firmware), not this template.

### 6.3 Plural helpers (one place, `backupCopy.ts`)

`effects(n)`: `1 effect` / `{n} effects`. `headphones(n)`:
`1 pair of headphones` / `{n} headphones`. `changes(n)`: `1 change` /
`{n} changes`. `items(n)`: `1 item` / `{n} items`.

## 7. Accessibility and keyboard

- Headings: h1 `Settings`, h2 section, h3 per card/step. One primary button
  per visible step.
- File picking is a real `<button>`; drag-and-drop is an extra, never the
  only path.
- Focus: on entering review, done, partial or a step error, focus that
  step's heading (or the alert) so screen readers announce the change and
  the keyboard is in the right card. Cancel returns focus to
  `Choose backup file...`.
- `Esc` = Cancel in review only. `Enter` on the focused primary works as
  normal; no global key bindings (Effects owns `B` for bypass).
- Progress uses native `<progress>` with a visible text twin; status lines
  `aria-live="polite"`, errors `role="alert"`.
- Disabled buttons keep a visible reason next to them (never a bare
  greyed-out button): loading, editor open, restore running.
- Colour is never the only signal: "needs pairing" is words plus warning
  colour; error and partial states carry an icon and heading.
- Long device names wrap (`break-words`); never truncated, since the name is
  how the user finds the row on the dongle.

## 8. Component / file suggestions (for Ruby; Fern may adjust)

- `web/src/home/TopBar.tsx`: gear tab, `HomeTab` gains `"settings"`.
- `web/src/home/HomeApp.tsx`: render `SettingsTab`; `?tab=settings`; own a
  per-session `BackupController` beside `LibraryController` (created and
  stopped with the session) so the restore survives tab switches and a
  reconnect can resume it (5.10).
- `web/src/session/backupController.ts`: holds the flow state in a
  `createStore` store, the held `LoadedBackup` + filename, the plan, and
  runs the S6 functions. Thin; logic lives in the reducer.
- `web/src/home/settings/restoreFlow.ts`: pure reducer + selectors (total
  changes, per-effect new/replace tags, upToDate, re-plan equality). Unit
  tested like `effects/importFlow.ts`.
- `web/src/home/settings/backupCopy.ts`: every string in this doc, the
  plural helpers, `failureCopy(failure, phase, summary)` and
  `fileErrorCopy(error)`. Tested per error kind.
- `web/src/home/settings/SettingsTab.tsx`, `BackupCard.tsx`,
  `RestoreCard.tsx` (switches on flow state), `RestoreReview.tsx`.
- `?fake=1`: wire `FakeBackupDevice` (`web/src/transport/fakeBackup.ts`) into
  the fake session. Dev-only `?fakeBackup=<scenario>` forcing each state
  (storeFull, editor, deviceBusy, partial, conflictOnce, noSessionOnce,
  newerFirmware, upToDate, transportMidApply) so Tess can screenshot every
  row of sec 5 and 6 headlessly.

## 9. Folded in from the S6 review (bead comment)

- `parseBackupFile`: reject `o.image.length > 4*ceil(4096/3)+4` as `corrupt`
  before `atob`/sha256; require `version` to be an integer >= 1 (else
  `notBackup`).
- `restorePlan`: send RESTORE_ABORT when BEGIN times out; test that a
  mid-chunk failure sends ABORT.

## 10. Known gap: destination board is not known to the page

GET_INFO carries no board id or local address, so the page cannot say
"you are restoring a Pimoroni backup onto a Pico Link board". It does not
need to: the plan's per-device decisions are the ground truth for the only
consequence that matters (needs pairing), and the review names the source
board. A same-board rollback shows `stays paired` for everyone and no
pairing note, which is exactly right. If a cross-board banner is wanted
later, append a board byte to GET_INFO (info_ver bump) and add one line to
the review: `This backup is from {boardName}; this is {boardName}.`

## 11. Decisions for Andreas (defaults keep work unblocked)

- **D1 Placement.** Default: gear icon -> Settings view with a Backup and
  restore section. Alternative: a third `Backup` text tab.
- **D2 Back up first.** Default: checkbox on, hidden when this board has no
  effects or headphones. Alternative: always shown.
