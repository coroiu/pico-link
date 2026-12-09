# Update wizard: view-model, ownership and controller deltas

**Date:** 2026-12-09 · **Bead:** `pico-link-hzhp.1` (W0 of epic `pico-link-hzhp`) · **Author:** Fern · **Status:** Proposed.
**Addendum to:** `2026-12-09-update-wizard.md` (Uma, "the UX doc"). Section refs like "UX 5.4" point there.
**Read against:** `web/src/session/{packageController,updateController,espController}.ts`, `web/src/home/HomeApp.tsx`, `web/src/home/settings/{PackageCard,UpdateCard,ControllerCard}.tsx`, `web/src/dev/{fakePackage,fakeEsp}.ts` at `main` 2403331.

No safety logic moves. The approved-hash gate and baud pair stay in `EspController.preflight/update`
(`espController.ts:217,256`), board match in `UpdateController.pick`/`applyPicked` (`updateController.ts:343`),
`FlashGuard`, the localStorage package record and the on-board in-progress record stay where they are.
The wizard only reads states and names which existing method a button calls.

## 1. Files and layers

| File (new unless noted) | Layer | Contents | Bead |
|---|---|---|---|
| `web/src/home/update/wizardView.ts` | pure | `wizardView`, `waitKey`, `autoOpenReason`, `updateAvailable`, the types in sec 2 | W1 |
| `web/src/home/update/wizardCopy.ts` | pure | all wizard strings; `packageCopy.ts` folds in (UX 7 delta 4) | W1 |
| `web/src/home/update/wizardModel.ts` | plain TS, no React | `WizardModel`: intent store, wait tracker, `dispatch` (action -> controller call) | W1 |
| `web/src/home/update/useUpdateControllers.ts` | React hook | builds rp/esp/pkg once, resolves `?pkg=`/`?esp=` fakes, owns `boardReturned` + `detectUpdaterMode` effects | W3 (W2 may stub) |
| `web/src/home/update/UpdateWizardContext.tsx` | React | provider + `useUpdateWizard()` | W2/W3 |
| `web/src/home/update/UpdateWizard.tsx` + parts | React, dumb | renders a `WizardView`, calls `dispatch(id, arg?)` | W2 |
| `web/src/session/packageController.ts` (edit) | controller | deltas 1, 3, 4, 5 (sec 5) | W4 |

The selector imports copy and returns finished strings, so components stay dumb. Tests assert structure
(screen kind, row statuses, action ids) and only a few strings.

## 2. `wizardView`: input and output

```ts
import type { PackageState, BoardContext } from "../../session/packageController";
import type { UpdateState } from "../../session/updateController";
import type { EspCheckState } from "../../session/espController";
import type { FirmwareManifest } from "../../update/sources";
import type { BoardId } from "../../update/binaryInfo";

export interface WizardIntent {
  /** The user (or an auto-open edge) opened the wizard. Plan / Start / Unsupported are only reachable this way. */
  open: boolean;
  from: "settings" | "banner" | "connect" | "auto";
  /** Set by the Advanced or no-session "install from a file" path: rp-only run (sec 6). */
  file: boolean;
  /** "Finish update" (E4) was clicked: esp states outside a package run belong to the wizard, Result says "Bluetooth is back". */
  recoveryRun: boolean;
  /** pkg.resume() fell back to idle (stale record, UX 5.4): Plan shows the "different release" note once. */
  staleResume: boolean;
}

export interface WizardInput {
  pkg: PackageState;
  rp: UpdateState;
  esp: EspCheckState;
  manifest: FirmwareManifest | null;               // rp.latest
  /** Owned by WizardModel: it calls rp.refreshLatest() on session-ready and on open. */
  release: "loading" | "ready" | "unavailable";
  ctx: BoardContext;                               // HomeApp boardCtx (or the fake's)
  controllerDown: boolean;                         // text.extras?.controllerUnresponsive === true
  webUsb: boolean;                                 // useFake || isWebUsbSupported()
  intent: WizardIntent;
  /** ms spent in the current waitKey(input); 0 when waitKey is null. Sec 3. */
  waitedMs: number;
}

export type RowId = "release" | "firmware" | "controller" | "online";
export type RowStatus = "pending" | "active" | "done" | "skipped" | "needsYou" | "failed";
export interface WizardRow { id: RowId; status: RowStatus; label: string; note?: string; tone?: "warn" }

export type WizardProgress = { kind: "determinate"; percent: number } | { kind: "indeterminate" } | null;

export type GapId = "G1" | "G2" | "G3" | "G4" | "G5" | "G6" | "G7" | "G8";

export type PlanVariant = "update" | "current" | "repair" | "pimoroni" | "pimoroniCurrent" | "loading" | "unavailable";
export type ResultKind = "both" | "notOffered" | "noUpdater" | "recovery" | "file";

export type WizardScreen =
  | { kind: "hidden" }                                           // nothing to show; HomeApp renders its normal page
  | { kind: "plan"; variant: PlanVariant; title: string; body: string; note?: string }
  | { kind: "start" }                                            // E6/E7 "Where is the board right now?"
  | { kind: "finish" }                                           // E4 before the click
  | { kind: "unfinished"; stage: "firmware" | "controller" }     // E5
  | { kind: "run"; title: string; gap: GapId | null }            // any running flow, gap or failure
  | { kind: "result"; result: ResultKind; title: string; lines: string[]; tone: "ok" | "warn" }
  | { kind: "unsupported" };                                     // E8

export interface BoardLine { text: string; tone: "ink" | "accent" | "muted" | "warn" }

export type WizardActionId =
  | "start" | "chooseBootsel" | "chooseRunning" | "allowBootrom" | "confirmBoard"
  | "restartWithoutUpdating" | "rpResume" | "rpDismiss" | "allowUpdater" | "finish"
  | "continueResume" | "discard" | "retryStart" | "retryController" | "connect"
  | "fileStart" | "refreshRelease" | "done" | "close";

export interface WizardAction {
  id: WizardActionId;
  label: string;
  role: "primary" | "secondary" | "tertiary";
  disabled?: boolean;
}

export interface WizardView {
  screen: WizardScreen;
  boardLine: BoardLine;
  rows: WizardRow[];                 // [] on start/unsupported; previews on plan/finish
  /** For the single active/needsYou/failed row only (UX 3: only the active row expands). */
  phase: { text: string; hint?: string } | null;
  progress: WizardProgress;
  failure: { message: string; boardState: string } | null;   // controller message verbatim + UX 5.6 board state line
  confirm: { why: "board" | "file"; boards: BoardId[] } | null; // rp.needConfirm, rendered inside row 2
  actions: WizardAction[];           // at most one "primary" (invariant, tested)
  /** Tabs locked, no Close, beforeunload armed only for `writing`. */
  busy: boolean;
  writing: boolean;                  // rp.updating || esp.updating
  closable: boolean;                 // !busy && !(pkg.failed && halfWritten)
}

export function wizardView(input: WizardInput): WizardView;
export function waitKey(input: Omit<WizardInput, "waitedMs">): GapId | null;   // only G3/G6/G8 return non-null (UI timers)
export function autoOpenReason(input: Omit<WizardInput, "waitedMs">): "recovery" | "resume" | "running" | "failed" | null;
export function updateAvailable(ctx: BoardContext, manifest: FirmwareManifest | null): boolean; // Settings-tab dot (E2)
export const FALLBACK_MS = 15_000; // G3/G6/G8; the 10 s G1/G4 fallbacks are the controllers' own polls (40 x 250 ms)
```

### 2.1 Action -> call table (`WizardModel.dispatch(id, arg?)`)

| Action | Calls (existing methods only, except delta 1) | Intent change |
|---|---|---|
| `start` | `pkg.start(ctx)` | - |
| `chooseBootsel` | `pkg.start({ connected: false, espSupported: false, board: "unknown" }, "bootsel")` | - |
| `chooseRunning` | `pkg.start({ connected: false, espSupported: false, board: "unknown" }, "running")` (delta 1) | - |
| `allowBootrom` | `rp.continueInBootsel()` | - |
| `confirmBoard` | `rp.confirmAndInstall(arg as BoardId)` | - |
| `restartWithoutUpdating` | `rp.restartWithoutUpdating()` | - |
| `rpResume` | `rp.resume()` | - |
| `rpDismiss` | `rp.reset()` (pkg then goes idle via `onRp`, `packageController.ts:205`) | - |
| `allowUpdater` | `esp.continueInUpdater()` | - |
| `finish` | `esp.update()` | `recoveryRun = true` (set BEFORE the call) |
| `continueResume` | `await pkg.resume(ctx)`; if pkg is then `idle` | `staleResume = true` |
| `discard` | `pkg.discardResume()` | - |
| `retryStart` | `pkg.reset(); pkg.start(ctx)` (prepare / download failures) | - |
| `retryController` | `pkg.resume(ctx)` (controller failure, `retry: true`) | - |
| `connect` | HomeApp `onConnect` (injected into the model) | - |
| `fileStart` | session: `rp.start()`; no session: `rp.startFromBootsel()` | `file = true` |
| `refreshRelease` | `rp.refreshLatest()` (Plan "unavailable") | - |
| `done` | `pkg.reset()`; `if (recoveryRun) esp.reset()`; `if (file) rp.reset()` | all flags false, `open = false` |
| `close` | on `pkg.failed` (not half-written): `pkg.reset()`; else nothing | `open = false` |

Every chooser-opening action (`chooseBootsel`, `chooseRunning`, `allowBootrom`, `allowUpdater`, `fileStart` without
session, `continueResume` on a firmware-stage record without session) must be a **direct** click handler: the
model calls the controller synchronously inside `dispatch`, no `await` before it. The start screen's two choices
therefore ARE the start click (UX 5.2 reads as choose-then-start; that would lose user activation).

## 3. Time enters purely

The selector never reads a clock. `WizardModel` holds a tracker:

```ts
class WaitTracker { key: GapId | null = null; since = 0;
  observe(key: GapId | null, now: number): number { if (key !== this.key) { this.key = key; this.since = now; } return key ? now - this.since : 0; } }
```

Per render: `key = waitKey(base)`, `waitedMs = tracker.observe(key, clock())`, `view = wizardView({ ...base, waitedMs })`.
When `key` is non-null and `waitedMs < FALLBACK_MS`, the model arms ONE `setTimeout(FALLBACK_MS - waitedMs)` that bumps a
`tick` store (no interval, no 1 Hz re-render). `clock` is injected (`performance.now` in the page, a counter in tests).
W1 tests pass `waitedMs` directly: `{ waitedMs: 0 }` vs `{ waitedMs: 15_000 }` is the whole fallback test.

Which states have a UI timer (everything else changes state by itself):

| GapId | waitKey returns it when | after FALLBACK_MS |
|---|---|---|
| G3 | `pkg.switching` | UX G3 fallback text + `connect` primary; board line "not found" (warn) |
| G6 | `esp.updated` or `esp.failed`/`esp.result` with `rebooting`, or `pkg.done` after a controller run, `!ctx.connected` | same |
| G8 | (new, sec 7.5) last write was the main firmware and nothing follows: `pkg.done` with controller `not-offered`/`no-updater` and `!ctx.connected`, or file run `rp.done`/`rp.idle.rebooting` | same |

## 4. Ownership in HomeApp

**Controllers.** `useUpdateControllers({ useFake, session })` replaces `HomeApp.tsx:172-232`. It returns one resolved
`UpdateControllers = { rp, esp, pkg, ctxOverride: BoardContext | null } | null` (null only while a fake loads). One
`UpdateController` (delta 2: the `installer` instance at `HomeApp.tsx:230` and its `installing` state, `onInstall`,
`installer.boardReturned()` are deleted). The hook also owns the two effects that today read the real controllers even
in fake mode (`HomeApp.tsx:215-225` detectUpdaterMode, `338-347` boardReturned): they move in and use the resolved triple,
so fakes and real controllers take the same path. `startFromRunning`/`startFromBootsel` never use `env.runningDevice()`,
so the single session-bound env (`webUsbUpdateEnv(() => sessionRef.current?.transport)`) serves every entry.

**Intent and view.** `WizardModel` (plain class, constructed once in the hook, `new WizardModel({ controllers, clock, onConnect })`)
holds `intent: Store<WizardIntent>`, `release: Store<...>`, `tick: Store<number>`, the `WaitTracker`, and:
- `open(from)`, `close()`, `dispatch(id, arg?)`;
- an auto-open **edge**: on every store change it computes `autoOpenReason(base)`; when it changes to a non-null value
  that differs from the last one it sets `open = true, from = "auto"`. Close keeps the wizard closed until the reason
  changes (so Close on E5 hides it for this page load, a reload brings it back, UX 1 satisfied). Busy screens have no Close.
- prefetch: `rp.refreshLatest()` when a session becomes ready and on `open()`, so a later chooser click is not preceded
  by a network await (`pkg.start` awaits `refreshLatest` before the chooser when the manifest is missing, `packageController.ts:158`).

**Subscription.** Yes, the existing pattern: `useStore` (`store.ts:40`, `useSyncExternalStore`) on `pkg.state`, `rp.state`,
`rp.latest`, `esp.state`, `model.intent`, `model.release`, `model.tick`. `useUpdateWizard()` assembles `WizardInput` with
the HomeApp-supplied `ctx`, `controllerDown`, `webUsb`, and memoises `wizardView`. No new store mechanism.

**Context.** `UpdateWizardProvider` wraps HomeApp's render and exposes `{ view, visible, open, dispatch, controllers }`.
Consumers: `UpdateWizard` (page), Settings Software card + Advanced (W5), `ControllerDownBanner` (`onRepair = open("banner")`),
`ConnectScreens` (`onInstall = open("connect")`), `TopBar` (`tabsLocked = view.busy`, dot = `updateAvailable`).
`visible = view.screen.kind !== "hidden"`. `<main>`'s first branch becomes `visible ? <UpdateWizard/> : ...`, with or
without a session. Clicking a tab while visible and not busy calls `close()` then switches tab.

**Unchanged.** Overlay suppression stays the same four `expects*Disconnect` checks (`HomeApp.tsx:428`), minus the
installer one. `beforeunload` is armed in the provider while `view.writing`.

## 5. Controller deltas (W4 owns all of them; independent of W1-W3)

All in `packageController.ts`. None touches a guard; each gets its own test in `packageController.test.ts`.

**Delta 1: start from a running board without a session.** A second parameter, not a new method, so `resume -> start`
(`:263`) and every existing caller keep their behaviour:

```ts
export type NoSessionEntry = "bootsel" | "running";
/** `noSession` only matters when !ctx.connected: "bootsel" = already in update mode (today's behaviour),
 *  "running" = choose a running Pico Link and restart it (rp.startFromRunning). */
async start(ctx: BoardContext, noSession: NoSessionEntry = "bootsel"): Promise<void>
//  ...unchanged up to :180...
//  if (ctx.connected) await this.rp.start(true);
//  else if (noSession === "running") await this.rp.startFromRunning(true);
//  else await this.rp.startFromBootsel(true);
```
Tests: (a) no session + "running" calls `startFromRunning(true)` once and saved `{stage:"firmware"}` first;
(b) default still calls `startFromBootsel(true)`; (c) `ctx.connected` ignores the argument; (d) chooser cancelled
(`chooseRunning` rejects -> rp `idle` + error) ends in `pkg.failed` stage firmware, `retry: true`, record cleared (`afterRpCall`).

**Delta 3: recovery finish clears a matching record.** Done inside the controller, not by the wizard: `onEsp` (`:274`)
gains, before its `controller` check:
```ts
if (mine.kind === "resume" && mine.stage === "controller" && esp.kind === "updated") { this.reset(); return; }
```
While pkg is `resume` nothing in pkg drives esp, so an `updated` there can only come from E4 (or the Advanced card),
and either way the controller is now fully written and verified. A `firmware`-stage record is left alone (E5 then
follows E4; asking to redo main firmware is the safe side). This removes a React-effect ordering dependency and is
unit-testable. **Bead note:** the epic table gives delta 3 to W3; move it to W4.

**Delta 4 (new, needed by row 2):** `{ kind: "controller"; firmware: "updated" | "current" }`. The selector cannot
otherwise tell "Updated to v0.10.0" from "Already v0.10.0, not rewritten" while row 3 runs: the information lives in the
private `this.firmware` (`:116`). `runController` sets it from `this.firmware`. Additive; `PackageCard` ignores it.

**Delta 5 (new, pure extraction):** export `firmwareIsRelease(ctx, manifest): boolean` = today's `rpCurrent`
expression (`:170`, `knownVersion` included). The selector's Plan "current" vs "update" uses it, so the Plan never
promises "Check Bluetooth chip" while `start` would rewrite the main firmware. Pimoroni's "current" uses
`knownVersion(ctx.version) && ctx.version.trim() === manifest.boards.pimoroni_plus2w?.version` (`board === "other"`
maps to `pimoroni_plus2w`, the only non-custom `BoardId`); `pimoroniCurrent` offers only `close`, never a call,
because `start` always rewrites on a board without the updater.

## 6. Removing the old cards without breaking the fakes

Order keeps every commit shippable:

1. **W2** mounts `UpdateWizard` behind `?fake=1&wizard=1` (and auto-open for non-idle fake pkg), next to the existing
   cards. Nothing removed.
2. **W3** makes the wizard real: removes `InstallScreen.tsx` (+ test), the no-session card stack (`HomeApp.tsx:402-413`
   except the ControllerCard branch, see below), `installer`. Settings still renders the old cards; they are unreachable
   during a run because the wizard replaces `<main>` while pkg is non-idle.
3. **W5** replaces `PackageCard` + `UpdateCard` with the Software card and Advanced; deletes `PackageCard(.test)`,
   `packageCopy.ts`; reduces `UpdateCard` to a file picker whose Install button dispatches `fileStart` (the run itself
   renders in the wizard). `ControllerCard` stays **as is** inside Advanced.

**Fake mapping** (`useUpdateControllers` is the single resolution point; the fakes stay real controllers over fake envs):

| URL | Triple | ctx | Shows |
|---|---|---|---|
| `?fake=1&pkg=<s>` (all 10 existing scenarios keep their meaning) | `fakePkg.{rp,esp,pkg}` | `fakePkg.ctx` | wizard auto-opens for non-idle; `idle` shows Settings (add `&wizard=1` for Plan) |
| `?fake=1&esp=<s>` | real rp, `fakeEsp`, `new PackageController(rp, fakeEsp, memoryStorage())` | golden | Advanced ControllerCard, as today |
| new `?fake=1&esp=recovery` | as above, fake env starts `entered = true` | golden | E4 via `detectUpdaterMode` |
| new `&nosession=1` | any of the above | `{connected:false, espSupported:false, board:"unknown"}`; no FakeTransport session started | E4 / E5-no-session / E6 / E7 and connect screens |
| new `?fake=1&pkg=halfwritten`, `pkg=repair` (`controllerDown: true` in golden extras) | fakePkg | fresh | UX 5.6 half-written row, E3 Plan |

Today `shownEsp` mixes `fakeEsp ?? fakePkg?.esp ?? espController` while `boardReturned`/overlay read the real ones
(`HomeApp.tsx:211,342-344,428`); the resolved triple ends that split.

**Advanced ControllerCard (decision, UX rule 1 narrowed).** Expert esp-only Check/Update stays a card: its states
(identify report, verdicts) are not wizard screens, and folding them in doubles the selector's state space for an expert
tool. While such a flow runs without a session the existing ControllerCard fallback (`HomeApp.tsx:410-414`) keeps
rendering it. Exception: `esp.recovery` is always the wizard (E4), whoever started the interrupted write. All rp flows,
including file installs, are the wizard (`intent.file`); this also replaces InstallScreen's blank-board `.uf2` path,
which would otherwise be lost: the Start screen gets a tertiary "Install from a file instead" (file picker, then `fileStart`).

## 7. Ambiguities and contradictions, decided

1. **E4 inside a running package.** UX 2 puts E4 above "running flow". A custom board with an earlier half-written chip
   enters the updater by itself after the main-firmware reboot, so `pkg.switching` + `esp.recovery` is real. Decision:
   render it as the package run with row 3 `needsYou` and primary `finish`, not a separate screen. When the board then
   returns, `pkg.boardReturned` re-runs the controller step, which compares and skips (nothing rewritten). Harmless.
2. **Row 2 "skipped"** needs delta 4 (the UX assumes state the code does not expose).
3. **Plan "current" must share the controller's predicate** (delta 5); Pimoroni-current never calls `pkg.start`.
4. **Start screen** choices are the start clicks (sec 2.1), not a choose-then-continue pair.
5. **Missing gap G8:** main firmware done, nothing follows (Pimoroni, not-offered, no-updater, file). `pkg.done` is set at
   `rp.done` (`packageController.ts:201-202`), before the board is back. Copy: "Main firmware installed. The board is
   restarting. About 5 seconds." Same 15 s fallback. Result waits for `ctx.connected` in every scope (UX 5.5 says it for
   G3/G6 only).
6. **G7 without string sniffing.** The selector never parses controller messages. G7 = `esp.updated && !rebooting &&
   !ctx.connected` (exit failed: `stuck`, `espController.ts:372`). An `esp.failed` that "stays in updater mode" shows the
   controller's message verbatim, which already says so; its board line is "restarting (expected)" while `rebooting`.
7. **`pkg.firmware` + `rp.idle.rebooting`** (restart without updating, `packageController.ts:205` keeps pkg in firmware
   until the board is back): row 2 phase "Restarting without changes"; the board return turns pkg idle and the wizard
   lands on Plan.
8. **Unknown board on a no-session start:** row 3 shows with note "If this board has one"; it is dropped once `rp`
   reports a non-custom board (`rp.updating.board` / `rp.done.board`). Pimoroni rows are then 1, 2, 4.
9. **Close on E5** hides until the reason changes (sec 4). Close on a failure resets pkg except half-written (no Close).
10. **Release fetch states** (`loading`, `unavailable`) are not in UX 5.1; Plan shows a disabled primary while loading and
    `refreshRelease` when unavailable. `pkg.start` still fails cleanly on its own if the manifest vanishes.
11. **E7 from an `oldfw`/`busy` connect screen** may have the device held by the session manager. Same as today's
    InstallScreen "running" path, so not new; W7's hardware pass should click it once from `oldfw`.

## 8. W1 test table format

One `it.each` over a typed table plus invariants over the same table. Base input = custom board, connected, v0.9.2,
manifest v0.10.0, everything idle, intent closed, `waitedMs: 0`; each case overrides only what it needs.

```ts
interface Case {
  name: string;                 // "E2 plan update", "G3 after fallback", ...
  entry: "E1" | "E2" | "E3" | "E4" | "E5" | "E6" | "E7" | "E8" | "run";
  input: Partial<WizardInput> & { intent?: Partial<WizardIntent> };
  expect: {
    screen: WizardScreen["kind"];
    variant?: PlanVariant | ResultKind;
    rows?: string;              // one char per row in order: "+" done ">" active "." pending "-" skipped "?" needsYou "!" failed
    board?: BoardLine["tone"];
    gap?: GapId | null;
    progress?: "det" | "indet" | null;
    primary?: WizardActionId | null;
    actions?: WizardActionId[]; // full set, order-insensitive
    busy?: boolean;
  };
}
const CASES: Case[] = [
  { name: "E2 plan", entry: "E2", input: { intent: { open: true } },
    expect: { screen: "plan", variant: "update", rows: "....", primary: "start", busy: false } },
  { name: "G3 before fallback", entry: "run", input: { pkg: { kind: "switching", plan: "update" }, ctx: NO_SESSION },
    expect: { screen: "run", rows: "++>.", gap: "G3", progress: "indet", primary: null, board: "accent", busy: true } },
  { name: "G3 after fallback", entry: "run", input: { pkg: { kind: "switching", plan: "update" }, ctx: NO_SESSION, waitedMs: 15_000 },
    expect: { screen: "run", gap: "G3", primary: "connect", board: "warn" } },
];
```

Required coverage (Ruby fills the table; a meta-test asserts each `PackageState.kind`, each `UpdateState.kind` under
`pkg.firmware`, each `EspCheckState.kind` under `pkg.controller` and under `recoveryRun`, and each entry E1-E8 appear at least once):

| Group | Cases |
|---|---|
| Plan | E1 current; E2 update; E3 repair (fw current / fw old); Pimoroni update; Pimoroni current; loading; unavailable; staleResume note |
| Start / E8 | E6/E7 start screen; E8 unsupported |
| Row 1-2 | preparing; rp downloading; restarting (G1); needContinue; needConfirm board / file; updating each phase (det); rp.failed held / board / inBootsel; idle.rebooting (sec 7.7) |
| Gaps | G3 at 0 and 15 s; G4 entering; needAllow with and without error; G5 det; G6 at 0 and 15 s; G7; G8 at 0 and 15 s |
| E4 / E5 | finish pre-click; recoveryRun each esp state; recovery inside switching (sec 7.1); E5 firmware; E5 controller with session; E5 controller no session -> primary `connect` |
| Result | both (updated/current x updated/current); notOffered; noUpdater; recovery; file; each held back while `!ctx.connected` |
| Failure | pkg.failed prepare; firmware download; controller halfWritten (no close); controller untouched |

Invariants over every case: at most one `primary`; `busy` implies no `close` and `closable === false`; `writing`
implies no action at all; `failure !== null` iff exactly one row is `failed`; every non-hidden screen has a non-empty
`boardLine.text`; Pimoroni (`ctx.board === "other"`) never has a `controller` row.

`WizardModel` gets its own small test file: dispatch table (sec 2.1) against recording fakes, the auto-open edge
(opens once, Close sticks until the reason changes), WaitTracker reset on key change, the one-timeout scheduling,
and `continueResume` setting `staleResume`.
