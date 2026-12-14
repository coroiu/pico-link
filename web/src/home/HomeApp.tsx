import * as React from "react";
import { Session } from "../session/session";
import type { SessionState } from "../session/session";
import { createStore, useStore } from "../session/store";
import { FakeTransport } from "../transport/fake";
import { isWebUsbSupported } from "../transport/webusb";
import { WebUsbSessionManager } from "../session/webusbSession";
import { emptyHomeSnapshot } from "../proto/telemetry";
import type { HomeSnapshot, VoiceStatus } from "../proto/telemetry";
import { emptyLibrarySnapshot } from "../proto/library";
import type { LibrarySnapshot } from "../proto/library";
import { TopBar } from "./TopBar";
import type { HomeTab } from "./TopBar";
import { HomeStack } from "./HomeStack";
import { ConnectScreens } from "./ConnectScreens";
import { UnpluggedOverlay } from "./UnpluggedOverlay";
import { ControllerDownBanner } from "./ControllerDownBanner";
import { EffectsTab } from "./effects/EffectsTab";
import { MiniLiveStrip } from "./effects/MiniLiveStrip";
import { LibraryController } from "../session/library";
import { RadioController } from "../session/radio";
import { DevicesTab } from "./devices/DevicesTab";
import { selectEnvScreen } from "./envState";
import { expectsDisconnect } from "../session/updateController";
import { expectsEspDisconnect } from "../session/espController";
import { boardKindFromFeatures, INFO_FEATURE_ESP_UPDATER, INFO_FEATURE_HEADLESS } from "../proto/info";
import { SettingsTab } from "./settings/SettingsTab";
import { ControllerCard } from "./settings/ControllerCard";
import { expectsPackageDisconnect } from "../session/packageController";
import type { BoardContext } from "../session/packageController";
import { useUpdateControllers } from "./update/useUpdateControllers";
import { UpdateWizardContext, useUpdateWizardModel } from "./update/UpdateWizardContext";
import { UpdateWizard } from "./update/UpdateWizard";
import { updateAvailable } from "./update/wizardView";
import type { FakeControllers } from "../dev/fakeControllers";
import { BackupController, createFlowStore } from "../session/backupController";
import type { ScenarioSetup } from "../dev/backupScenarios";

const NO_SESSION: BoardContext = { connected: false, espSupported: false, board: "unknown" };

const TEXT_REFRESH_MS = 250;

/** DEMO: the golden fake snapshot used when running without hardware (`?fake=1`, and the default when WebUSB is unsupported has nothing to fall back to -- this only backs manual/dev exploration, not the real app path). */
/** DEMO: `?fake=1&battery=<0-100>` shows a headphone battery level; absent by default. */
function fakeBatteryPercent(): number | null {
  if (typeof window === "undefined") return null;
  const v = new URLSearchParams(window.location.search).get("battery");
  const n = v === null ? NaN : Number(v);
  return Number.isFinite(n) ? Math.max(0, Math.min(100, Math.round(n))) : null;
}

/**
 * DEMO (`?fake=1` only): `&pkg=<scenario>` / `&esp=<scenario>` pick the fake update controllers (see `dev/fakeControllers.ts`);
 * `&wizard=1` opens the update wizard on load; `&nosession=1` starts no board session (E4 / E5 without a board / E6 / E7);
 * `&nousb=1` pretends the browser has no WebUSB (E8); `&ver=<v>` overrides the board's version.
 */
function fakeUi(useFake: boolean) {
  const q = typeof window === "undefined" || !useFake ? null : new URLSearchParams(window.location.search);
  return { wizard: q?.get("wizard") === "1", noSession: q?.get("nosession") === "1", noUsb: q?.get("nousb") === "1", ver: q?.get("ver") ?? null };
}

/** DEMO: `?fake=1&voice=off|starting|on|cvsd|stopping|failed|dropped` shows the microphone row; absent by default. */
const FAKE_VOICE: Record<string, VoiceStatus> = {
  off: { state: "off" },
  starting: { state: "starting" },
  on: { state: "on", codec: "mSBC" },
  cvsd: { state: "on", codec: "CVSD" },
  stopping: { state: "stopping" },
  failed: { state: "failed", reason: "didNotStart" },
  dropped: { state: "failed", reason: "linkDropped" },
};

function fakeVoice(): VoiceStatus | undefined {
  if (typeof window === "undefined") return undefined;
  const v = new URLSearchParams(window.location.search).get("voice");
  return v === null ? undefined : FAKE_VOICE[v];
}

function goldenSnapshot(uptimeMs: number, editorOpen = false, voice?: VoiceStatus): HomeSnapshot {
  const t = uptimeMs / 1000;
  const wobble = (Math.sin(t * 2) + 1) / 2;
  const empty = emptyHomeSnapshot();
  const faults = { ...empty.faults };
  if (voice?.state === "failed") {
    faults[voice.reason === "linkDropped" ? "mic_link_dropped" : "mic_start_failed"] = { count: 1, firstSeenMs: uptimeMs, lastSeenMs: uptimeMs, value: { kind: "none" } };
  }
  return {
    ...empty,
    faults,
    voice,
    uptimeMs,
    snapSeq: Math.floor(uptimeMs / 33) + 1,
    linkConnected: true,
    codecWord: "LDAC",
    kbps: 990,
    kbpsAdaptive: true,
    kbpsIsLive: true,
    deviceName: "Studio Headphones",
    fxPresetName: "Warm",
    volumePresent: true,
    volumeLevel: 100,
    volumeMuted: false,
    volumeSource: "host",
    levelPresent: true,
    peakL: Math.round(120 + wobble * 100),
    peakR: Math.round(110 + wobble * 110),
    rmsL: Math.round(70 + wobble * 60),
    rmsR: Math.round(65 + wobble * 65),
    receivedMs: uptimeMs,
    // `extras` must be present (with a `libraryRev` matching `goldenLibrary()`)
    // for `LibraryController.checkForLibraryChange` to ever fetch -- without
    // it the fake Effects tab never loads (found while screenshotting).
    extras: { libraryRev: GOLDEN_LIBRARY_REV, hostPreviewActive: false, deviceEditorOpen: editorOpen, deviceEditorEffectId: 0, presetsReady: true, codecFallbackReason: 0, radioRev: 0, batteryPercent: fakeBatteryPercent() },
  };
}

const GOLDEN_LIBRARY_REV = 1;

/** DEMO: a starter effect library for `?fake=1`, exercising the list/lock-badge/assignment/usage-count UI without hardware. */
function goldenLibrary(): LibrarySnapshot {
  return {
    ...emptyLibrarySnapshot(GOLDEN_LIBRARY_REV),
    presetsReady: true,
    effects: [
      {
        id: 1,
        persistedSeq: 1,
        preset: {
          name: "Warm",
          crossfeed: "weak",
          preamp: { kind: "auto" },
          eqLocked: true,
          micBoost: 2,
          bands: [
            { kind: "lowShelf", freqHalfHz: 200, gainCdb: 200, qMilli: 700 },
            { kind: "peak", freqHalfHz: 6000, gainCdb: -150, qMilli: 1000 },
          ],
        },
      },
      { id: 2, persistedSeq: 1, preset: { name: "Bright", crossfeed: "off", preamp: { kind: "auto" }, eqLocked: false, bands: [{ kind: "highShelf", freqHalfHz: 16000, gainCdb: 300, qMilli: 700 }] } },
    ],
    devices: [{ addr: "02:00:00:00:00:FE", presetId: 1, connected: true, name: "Studio Headphones", codecs: 0b1_1110 }],
  };
}

/** DEMO: the golden library with the paired list `?radio=` asks for. */
function demoLibrary(kind: string | null): LibrarySnapshot {
  const library = goldenLibrary();
  const office = { addr: "02:00:00:00:01:02", presetId: 0, connected: false, name: "Office Speaker", codecs: 0b1010 };
  if (kind === "empty") return { ...library, devices: [] };
  if (kind === "full") return { ...library, devices: [...library.devices, office, ...Array.from({ length: 6 }, (_, i) => ({ ...office, addr: `02:00:00:00:02:0${i}`, name: `Spare ${i + 1}` }))] };
  return { ...library, devices: [...library.devices, office] };
}

/** DEMO: what `?fake=1` finds when it searches. The last one refuses to pair. */
const DEMO_SCAN = [
  { addr: "02:00:00:00:01:01", bars: 4, alreadyPaired: false, name: "WH-1000XM4" },
  { addr: "02:00:00:00:01:02", bars: 3, alreadyPaired: true, name: "Office Speaker" },
  { addr: "02:00:00:00:01:03", bars: 1, alreadyPaired: false, name: "Kitchen Radio" },
];
const DEMO_RADIO_SCRIPT = { foundEveryMs: 900, scanMs: 10_000, stepMs: 1200, fail: { "02:00:00:00:01:03": 2 as const } };

/**
 * The real Home app (design of record: UMA DESIGN on pico-link-jyhk.8, mock
 * `2026-09-27-web-companion-v2-identity.html`). Owns the WebUSB session
 * lifecycle end to end: auto-reopen on load, the environment states when
 * there's no usable link, the Home/Effects tabs, and the unplugged overlay
 * once a device has been seen ready this page-load.
 *
 * `?fake=1` swaps in a `FakeTransport` (golden snapshot) for exploration
 * without hardware -- distinct from `?dev`'s separate debug page.
 */
export function HomeApp({ fakeControllers }: { /** Test seam: a prebuilt fake controller triple instead of the `?pkg=`/`?esp=` scenarios. */ fakeControllers?: FakeControllers } = {}) {
  // DEV: `?fakeBackup=<scenario>` (see `dev/backupScenarios.ts`) implies `?fake=1`.
  const fakeBackup = React.useMemo(() => (import.meta.env.DEV && typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("fakeBackup") : null), []);
  const useFake = React.useMemo(() => typeof window !== "undefined" && (new URLSearchParams(window.location.search).get("fake") === "1" || fakeBackup !== null), [fakeBackup]);
  // DEMO: `?tab=fx` opens straight to Effects -- headless screenshot tooling
  // has no way to click a tab after a one-shot page load.
  const initialTab = React.useMemo<HomeTab>(() => {
    if (typeof window === "undefined") return "home";
    const t = new URLSearchParams(window.location.search).get("tab");
    return t === "fx" || t === "dev" ? t : t === "settings" || (t === null && fakeBackup !== null) ? "settings" : "home";
  }, [fakeBackup]);

  const [session, setSession] = React.useState<Session | null>(null);
  const ui = React.useMemo(() => fakeUi(useFake), [useFake]);
  const [tab, setTab] = React.useState<HomeTab>(initialTab);
  const [everConnected, setEverConnected] = React.useState(false);
  const [chooserCancelled, setChooserCancelled] = React.useState(false);
  const [text, setText] = React.useState<HomeSnapshot>(emptyHomeSnapshot());
  const [library, setLibrary] = React.useState<LibraryController | null>(null);
  const [radio, setRadio] = React.useState<RadioController | null>(null);
  const managerRef = React.useRef<WebUsbSessionManager | null>(null);
  // The restore flow state outlives sessions (a replug can resume it); the
  // controller is per session, like `LibraryController`.
  const flowStore = React.useMemo(() => createFlowStore(), []);
  const [backup, setBackup] = React.useState<BackupController | null>(null);
  // Both updaters outlive sessions: flashing makes the board drop and
  // reconnect, which must not lose the updater's state or its outcome.
  const sessionRef = React.useRef<Session | null>(null);
  sessionRef.current = session;
  const scenarioRef = React.useRef<ScenarioSetup | null>(null);
  const idleStore = React.useMemo(() => createStore<SessionState>({ phase: "idle", info: null }), []);
  const status = useStore(session?.statusStore ?? idleStore);
  const ready = status.phase === "ready";

  // Per jyhk.22's review finding: the `LibraryController` is constructed
  // per session and its start()/stop() bracket the session's own lifetime
  // (a reconnect disposes the old controller and mints a fresh one).
  React.useEffect(() => {
    if (!session) {
      setLibrary(null);
      return;
    }
    const controller = new LibraryController(session);
    controller.start();
    setLibrary(controller);
    return () => controller.stop();
  }, [session]);

  React.useEffect(() => {
    setRadio(session ? new RadioController(session) : null);
  }, [session]);

  React.useEffect(() => {
    if (!session) {
      setBackup(null);
      return;
    }
    const controller = new BackupController(session, flowStore);
    controller.start();
    setBackup(controller);
    return () => controller.stop();
  }, [session, flowStore]);

  // DEMO (dev builds only): `?nolib=1` forces the pre-v2-firmware gate
  // (`effects-firmware-gate`) so it's screenshot/QA-able without a real
  // old-firmware dongle. Gated on `import.meta.env.DEV` -- unlike `?fake=1`,
  // this is a developer QA hook, not a production demo mode, so it must not
  // be reachable in a shipped build.
  const noLib = React.useMemo(() => import.meta.env.DEV && typeof window !== "undefined" && new URLSearchParams(window.location.search).get("nolib") === "1", []);

  // DEV: `?fake=1&fakeEnv=busy|oldfw|unplugged` (see `dev/envScenarios.ts`) reaches the environment states no other fake does.
  const fakeEnv = React.useMemo(() => (import.meta.env.DEV && typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("fakeEnv") : null), []);

  React.useEffect(() => {
    if (useFake && fakeEnv !== null && fakeBackup === null && import.meta.env.DEV) {
      let cancelled = false;
      let fakeSession: Session | null = null;
      void import("../dev/envScenarios").then(({ buildEnvTransport, parseEnvScenario }) => {
        const scenario = parseEnvScenario(fakeEnv);
        if (cancelled || !scenario) return;
        fakeSession = new Session(buildEnvTransport(scenario, { snapshot: () => goldenSnapshot(performance.now()), enableLibrary: true, library: goldenLibrary() }));
        setSession(fakeSession);
        void fakeSession.start().catch(() => undefined);
      });
      return () => {
        cancelled = true;
        void fakeSession?.stop();
      };
    }
    if (useFake && fakeBackup !== null && import.meta.env.DEV) {
      let cancelled = false;
      let fakeSession: Session | null = null;
      void import("../dev/backupScenarios").then(({ buildScenario, parseScenario }) => {
        if (cancelled) return;
        const setup = buildScenario(parseScenario(fakeBackup) ?? "review", (editorOpen) => goldenSnapshot(performance.now(), editorOpen));
        scenarioRef.current = setup;
        fakeSession = new Session(setup.device);
        setSession(fakeSession);
        void fakeSession.start();
      });
      return () => {
        cancelled = true;
        void fakeSession?.stop();
      };
    }
    if (useFake && ui.noSession) return;
    if (useFake) {
      let voice = fakeVoice();
      // DEV: `?home=nolink,mute,...` (see `dev/homeKnobs.ts`); loaded after mount, so the first frame is the plain golden one.
      let bend: ((s: HomeSnapshot) => HomeSnapshot) | null = null;
      if (import.meta.env.DEV) {
        const raw = new URLSearchParams(window.location.search).get("home");
        if (raw !== null) {
          void import("../dev/homeKnobs").then(({ parseHomeKnobs, applyHomeKnobs }) => {
            const knobs = parseHomeKnobs(raw);
            bend = (snap) => applyHomeKnobs(snap, knobs);
          });
        }
      }
      // DEMO: `?radio=empty|full|busy` picks the paired-headphones state; `?radio=none` is firmware without device management.
      const radioDemo = new URLSearchParams(window.location.search).get("radio");
      const fakeDevice = new FakeTransport({
          enableRadio: radioDemo !== "none",
          radioScript: DEMO_RADIO_SCRIPT,
          snapshot: () => {
            const snap = goldenSnapshot(performance.now(), false, voice);
            return bend ? bend(snap) : snap;
          },
          enableLibrary: !noLib,
          library: demoLibrary(radioDemo),
          // DEMO: `?nomic=1` is a board without a headset mic (no Mic boost control).
          micBoost: new URLSearchParams(window.location.search).get("nomic") !== "1",
          // DEMO: `?headless=1` is a board without a screen (Pico 2 W).
          headless: new URLSearchParams(window.location.search).get("headless") === "1",
          onVoiceMode: (on) => (voice = on ? { state: "on", codec: "mSBC" } : { state: "off" }),
        });
      fakeDevice.setScanCandidates(DEMO_SCAN);
      if (radioDemo === "busy") fakeDevice.patchRadio({ deviceWizardOpen: true });
      const fakeSession = new Session(fakeDevice);
      setSession(fakeSession);
      void fakeSession.start();
      return () => void fakeSession.stop();
    }

    const manager = new WebUsbSessionManager({ onSession: (s) => setSession(s) });
    managerRef.current = manager;
    void manager.start();
    return () => manager.stop();
  }, [useFake, noLib, fakeBackup, fakeEnv, ui.noSession]);

  // DEV scenarios: drive the flow once the Settings view's data is ready.
  const autoRan = React.useRef(false);
  React.useEffect(() => {
    const setup = scenarioRef.current;
    if (!setup || !backup || autoRan.current || setup.auto === "none" || status.phase !== "ready") return;
    const ready = library?.store.getSnapshot().snapshot?.presetsReady;
    if (!ready || !backup.available()) return;
    autoRan.current = true;
    void (async () => {
      const text = await setup.fileText();
      await backup.loadFile(new File([text], "pico-link-backup-pimoroni_pico_plus2_w-20261206.json", { type: "application/json" }));
      if (setup.auto === "confirm") await backup.confirm(false);
    })();
  }, [backup, library, status.phase, text]);

  const boardCtx: BoardContext = {
    connected: ready,
    espSupported: ((status.info?.features ?? 0) & INFO_FEATURE_ESP_UPDATER) !== 0,
    board: boardKindFromFeatures(status.info?.features, status.info?.version),
    version: status.info?.version,
  };
  const boardCtxRef = React.useRef(boardCtx);
  boardCtxRef.current = boardCtx;
  // Both updaters outlive sessions: flashing makes the board drop and reconnect, which must not lose the
  // updater's state or its outcome. One instance each, built once in the hook (also the single fake swap-in point).
  const { controllers, loading, fake, fakeCtx, fakeControllerDown } = useUpdateControllers({ useFake, sessionRef, ready, ctxRef: boardCtxRef, override: fakeControllers });
  const updateState = useStore(controllers.rp.state);
  const espState = useStore(controllers.esp.state);
  const pkgState = useStore(controllers.pkg.state);
  const manifest = useStore(controllers.rp.latest);
  React.useEffect(() => {
    if (ready) {
      setEverConnected(true);
      setChooserCancelled(false);
    }
  }, [ready]);

  React.useEffect(() => {
    if (!session) return;
    const timer = setInterval(() => {
      if (session.snapshotRef.current) setText(session.snapshotRef.current);
      // FERN DESIGN section 6 / LibraryController doc comment: driven at
      // the same cadence the page already reads `snapshotRef` on, not its
      // own timer.
      if (library) void library.checkForLibraryChange();
      if (radio) void radio.checkForRadioChange();
    }, TEXT_REFRESH_MS);
    return () => clearInterval(timer);
  }, [session, library, radio]);

  const onConnect = React.useCallback(() => {
    setChooserCancelled(false);
    managerRef.current?.requestDevice().catch((err: unknown) => {
      // `navigator.usb.requestDevice` rejects with `NotFoundError` when the
      // user dismisses the chooser without picking a device (design section
      // 4's "busy-elsewhere"/incompatible are session phases; a cancelled
      // chooser never reaches the session at all).
      if (err instanceof DOMException && err.name === "NotFoundError") {
        setChooserCancelled(true);
      }
    });
  }, []);

  const webUsb = !ui.noUsb && (useFake || isWebUsbSupported());
  const screen = selectEnvScreen({
    webUsbSupported: webUsb,
    phase: status.phase,
    everConnected,
    chooserCancelled,
  });

  // The update wizard: a full-page view (auto-opens on a resume record, an updater-mode board or any mid-flow
  // state; recovery beats resume) with tabs locked while it is busy. The page's context, unless a scenario sets one.
  const wizardCtx0: BoardContext = ui.noSession ? NO_SESSION : (fakeCtx ?? boardCtx);
  const wizardCtx = ui.ver !== null && wizardCtx0.connected ? { ...wizardCtx0, version: ui.ver } : wizardCtx0;
  const controllerDown = text.extras?.controllerUnresponsive === true || fakeControllerDown;
  // The Software card compares against the release list, so Settings makes sure it is loaded (the old Update card did this on mount).
  const rpForList = controllers.rp;
  const listMissing = manifest === null;
  React.useEffect(() => {
    if (tab === "settings" && ready && listMissing && webUsb) void rpForList.refreshLatest();
  }, [tab, ready, listMissing, webUsb, rpForList]);
  const wizard = useUpdateWizardModel({ controllers, ctx: wizardCtx, controllerDown, webUsb, onConnect, openOnMount: ui.wizard && !loading, sessionReady: ready && !fake });

  const wizardVisible = wizard.visible && !loading;
  const connected = screen.kind === "home";
  const usbLabel = connected ? (screen.unplugged ? "Unplugged" : "Pico Link · USB") : "Not connected";

  const onSetVoice = library?.voiceSwitchAvailable()
    ? (on: boolean) =>
        library.setVoiceMode(on).then(
          (outcome) => outcome.kind === "done",
          () => false,
        )
    : undefined;

  const connectedAddr = library?.store.getSnapshot().snapshot?.devices.find((d) => d.connected)?.addr ?? null;
  const mini = session ? <MiniLiveStrip text={text} snapshotRef={session.snapshotRef} ballistics={session.ballistics} clock={session.clock} onClickHome={() => setTab("home")} /> : null;
  const onTabChange = (t: HomeTab) => {
    if (wizardVisible) wizard.leave();
    setTab(t);
  };

  return (
    <UpdateWizardContext.Provider value={wizard}>
      <div className="field-page min-h-svh">
        <TopBar connected={connected} locked={wizard.busy && wizardVisible} usbLabel={usbLabel} tab={tab} onTabChange={onTabChange} snapshot={connected ? text : null} mini={mini} updateDot={updateAvailable(wizardCtx, manifest)} />
        <main className="mx-auto max-w-[1180px] px-3.5 pt-4.5 pb-30 sm:px-6 sm:pt-7">
          {wizardVisible ? (
            <UpdateWizard view={wizard.view} dispatch={wizard.dispatch} onFile={wizard.loadFile} />
          ) : screen.kind !== "home" || !session ? (
            <>
              {!session && espState.kind !== "idle" ? (
                <div className="mx-auto mb-6 max-w-[640px]">
                  <ControllerCard controller={controllers.esp} supported />
                </div>
              ) : null}
              <ConnectScreens screen={screen.kind === "home" ? { kind: "connect", note: "" } : screen} onConnect={onConnect} onInstall={() => wizard.open("connect")} />
            </>
          ) : tab === "home" ? (
            <>
              {controllerDown ? <ControllerDownBanner onRepair={() => wizard.open("banner")} /> : null}
              <HomeStack snapshotRef={session.snapshotRef} ballistics={session.ballistics} clock={session.clock} text={text} onEditFx={() => setTab("fx")} onSetVoice={onSetVoice} onOpenDevices={radio?.opsAvailable() ? () => setTab("dev") : undefined} />
            </>
          ) : tab === "dev" ? (
            <>
              {controllerDown ? <ControllerDownBanner onRepair={() => wizard.open("banner")} /> : null}
              {radio && library ? <DevicesTab radio={radio} library={library} text={text} onUpdate={() => wizard.open("connect")} /> : null}
            </>
          ) : tab === "settings" ? (
            backup && library ? (
              <SettingsTab
                controller={backup}
                library={library}
                editorOpen={text.extras?.deviceEditorOpen ?? false}
                onGoEffects={() => setTab("fx")}
                ctx={wizardCtx}
                manifest={manifest}
                controllerDown={controllerDown}
                headless={((status.info?.features ?? 0) & INFO_FEATURE_HEADLESS) !== 0}
                esp={fake || wizardCtx.espSupported ? controllers.esp : undefined}
                onOpenWizard={(from) => wizard.open(from)}
                onFile={wizard.loadFile}
              />
            ) : null
          ) : library ? (
            <EffectsTab library={library} connectedAddr={connectedAddr} />
          ) : null}
        </main>
        {connected && screen.kind === "home" && screen.unplugged && !expectsDisconnect(updateState) && !expectsEspDisconnect(espState) && !expectsPackageDisconnect(pkgState) ? <UnpluggedOverlay /> : null}
      </div>
    </UpdateWizardContext.Provider>
  );
}
