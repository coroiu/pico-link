import * as React from "react";
import { Session } from "../session/session";
import type { SessionState } from "../session/session";
import { createStore, useStore } from "../session/store";
import { FakeTransport } from "../transport/fake";
import { isWebUsbSupported, WebUsbTransport } from "../transport/webusb";
import { WebUsbSessionManager } from "../session/webusbSession";
import { emptyHomeSnapshot } from "../proto/telemetry";
import type { HomeSnapshot, VoiceStatus } from "../proto/telemetry";
import { emptyLibrarySnapshot } from "../proto/library";
import type { LibrarySnapshot } from "../proto/library";
import { TopBar } from "./TopBar";
import type { HomeTab } from "./TopBar";
import { HomeStack } from "./HomeStack";
import { ConnectScreens } from "./ConnectScreens";
import { InstallScreen } from "./InstallScreen";
import { UnpluggedOverlay } from "./UnpluggedOverlay";
import { ControllerDownBanner } from "./ControllerDownBanner";
import { EffectsTab } from "./effects/EffectsTab";
import { MiniLiveStrip } from "./effects/MiniLiveStrip";
import { LibraryController } from "../session/library";
import { selectEnvScreen } from "./envState";
import { expectsDisconnect, UpdateController } from "../session/updateController";
import { EspController, expectsEspDisconnect } from "../session/espController";
import { webUsbEspEnv } from "../update/webusbEsp";
import { boardKindFromFeatures, INFO_FEATURE_ESP_UPDATER } from "../proto/info";
import { webUsbUpdateEnv } from "../update/webusbEnv";
import { SettingsTab } from "./settings/SettingsTab";
import { ControllerCard } from "./settings/ControllerCard";
import { PackageCard } from "./settings/PackageCard";
import { UpdateCard } from "./settings/UpdateCard";
import { expectsPackageDisconnect, localPackageStorage, PackageController } from "../session/packageController";
import type { BoardContext } from "../session/packageController";
import { BackupController, createFlowStore } from "../session/backupController";
import type { ScenarioSetup } from "../dev/backupScenarios";
const WizardDevHost = React.lazy(() => import("../dev/WizardDevHost"));

const TEXT_REFRESH_MS = 250;

/** DEMO: the golden fake snapshot used when running without hardware (`?fake=1`, and the default when WebUSB is unsupported has nothing to fall back to -- this only backs manual/dev exploration, not the real app path). */
/** DEMO: `?fake=1&battery=<0-100>` shows a headphone battery level; absent by default. */
function fakeBatteryPercent(): number | null {
  if (typeof window === "undefined") return null;
  const v = new URLSearchParams(window.location.search).get("battery");
  const n = v === null ? NaN : Number(v);
  return Number.isFinite(n) ? Math.max(0, Math.min(100, Math.round(n))) : null;
}

/** DEMO: `?fake=1&esp=current|different|baud|foreign|empty|nosco|failed|nochip` shows the Bluetooth controller card on a fake ESP32; absent by default. */
function fakeEspScenario() {
  return typeof window === "undefined" ? null : new URLSearchParams(window.location.search).get("esp");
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
    kbps: Math.round(660 + wobble * 300),
    kbpsAdaptive: true,
    kbpsIsLive: true,
    deviceName: "Sony WH-1000XM5",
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
    devices: [{ addr: "94:DB:56:54:7C:F2", presetId: 1, connected: true, name: "Sony WH-1000XM5" }],
  };
}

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
export function HomeApp() {
  // DEV: `?fakeBackup=<scenario>` (see `dev/backupScenarios.ts`) implies `?fake=1`.
  const fakeBackup = React.useMemo(() => (import.meta.env.DEV && typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("fakeBackup") : null), []);
  const useFake = React.useMemo(() => typeof window !== "undefined" && (new URLSearchParams(window.location.search).get("fake") === "1" || fakeBackup !== null), [fakeBackup]);
  // DEMO: `?tab=fx` opens straight to Effects -- headless screenshot tooling
  // has no way to click a tab after a one-shot page load.
  const initialTab = React.useMemo<HomeTab>(() => {
    if (typeof window === "undefined") return "home";
    const t = new URLSearchParams(window.location.search).get("tab");
    return t === "fx" ? "fx" : t === "settings" || (t === null && fakeBackup !== null) ? "settings" : "home";
  }, [fakeBackup]);

  const [session, setSession] = React.useState<Session | null>(null);
  const wizardDev = React.useMemo(() => typeof window !== "undefined" && new URLSearchParams(window.location.search).get("wizard") === "1", []);
  const [tab, setTab] = React.useState<HomeTab>(initialTab);
  const [everConnected, setEverConnected] = React.useState(false);
  const [chooserCancelled, setChooserCancelled] = React.useState(false);
  const [text, setText] = React.useState<HomeSnapshot>(emptyHomeSnapshot());
  const [library, setLibrary] = React.useState<LibraryController | null>(null);
  const managerRef = React.useRef<WebUsbSessionManager | null>(null);
  // The restore flow state outlives sessions (a replug can resume it); the
  // controller is per session, like `LibraryController`.
  const flowStore = React.useMemo(() => createFlowStore(), []);
  const [backup, setBackup] = React.useState<BackupController | null>(null);
  // Both updaters outlive sessions: flashing makes the board drop and
  // reconnect, which must not lose the updater's state or its outcome.
  const sessionRef = React.useRef<Session | null>(null);
  sessionRef.current = session;
  const updateController = React.useMemo(() => new UpdateController(webUsbUpdateEnv(() => sessionRef.current?.transport ?? null)), []);
  const scenarioRef = React.useRef<ScenarioSetup | null>(null);
  // Read-only ESP32 controller check (bead pico-link-zj1c.17); also outlives sessions.
  const espController = React.useMemo(
    () =>
      new EspController(webUsbEspEnv(() => (sessionRef.current?.transport instanceof WebUsbTransport ? sessionRef.current.transport.underlyingDevice : null)), () => {
        const board = updateController.latest.getSnapshot()?.boards.pico_link_hw;
        return { entry: board?.esp32, rpHciBaud: board?.hciBaud };
      }, {
        // A board in updater mode has no session, so nothing else has loaded the release manifest.
        ensureBundled: async () => {
          if (updateController.latest.getSnapshot()) return;
          await updateController.refreshLatest();
          if (!updateController.latest.getSnapshot()) throw new Error("manifest unavailable");
        },
      }),
    [updateController],
  );
  const [fakeEsp, setFakeEsp] = React.useState<EspController | null>(null);
  React.useEffect(() => {
    const scenario = fakeEspScenario();
    // Dynamic: the fake ESP32 and its images are test code and stay out of the main bundle.
    if (useFake && scenario) void import("../dev/fakeEsp").then(async (m) => { const sc = m.parseEspScenario(scenario); if (!sc) return; const c = await m.buildFakeEspController(sc); setFakeEsp(c); if (new URLSearchParams(window.location.search).get("espRun") === "1") void c.start(); });
  }, [useFake]);
  const [fakePkg, setFakePkg] = React.useState<import("../dev/fakePackage").FakePackage | null>(null);
  React.useEffect(() => {
    const scenario = typeof window === "undefined" ? null : new URLSearchParams(window.location.search).get("pkg");
    if (useFake && scenario) {
      void import("../dev/fakePackage").then(async (m) => {
        const sc = m.parsePkgScenario(scenario);
        if (!sc) return;
        const f = await m.buildFakePackage(sc);
        setFakePkg(f);
        if (new URLSearchParams(window.location.search).get("pkgRun") === "1") void f.run();
      });
    }
  }, [useFake]);
  const shownEsp = fakeEsp ?? fakePkg?.esp ?? espController;
  const espState = useStore(shownEsp.state);
  // A board already in updater mode (an interrupted controller update brings it back there by itself) has no
  // normal session to hang the Settings card on, so look for it on load and on every USB connect/disconnect.
  React.useEffect(() => {
    if (!isWebUsbSupported() || typeof navigator.usb.addEventListener !== "function") return;
    const look = () => void shownEsp.detectUpdaterMode();
    look();
    navigator.usb.addEventListener("connect", look);
    navigator.usb.addEventListener("disconnect", look);
    return () => {
      navigator.usb.removeEventListener("connect", look);
      navigator.usb.removeEventListener("disconnect", look);
    };
  }, [shownEsp]);
  // Whole-package "Update everything" (bead pico-link-zj1c.20): drives the two controllers above in order and
  // remembers its step in localStorage so a reload can resume.
  const pkgController = React.useMemo(() => new PackageController(updateController, espController, localPackageStorage()), [updateController, espController]);
  const pkgState = useStore(pkgController.state);
  const installer = React.useMemo(() => new UpdateController(webUsbUpdateEnv(() => null)), []);
  const updateState = useStore(updateController.state);
  const installerState = useStore(installer.state);
  const [installing, setInstalling] = React.useState(false);
  const onInstall = React.useCallback(() => {
    const { kind } = installer.state.getSnapshot();
    if (kind === "done" || kind === "idle") installer.reset(); // drop an earlier outcome
    setInstalling(true);
  }, [installer]);

  const idleStore = React.useMemo(() => createStore<SessionState>({ phase: "idle", info: null }), []);
  const status = useStore(session?.statusStore ?? idleStore);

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

  React.useEffect(() => {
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
    if (useFake) {
      let voice = fakeVoice();
      const fakeSession = new Session(
        new FakeTransport({
          snapshot: () => goldenSnapshot(performance.now(), false, voice),
          enableLibrary: !noLib,
          library: goldenLibrary(),
          // DEMO: `?nomic=1` is a board without a headset mic (no Mic boost control).
          micBoost: new URLSearchParams(window.location.search).get("nomic") !== "1",
          onVoiceMode: (on) => (voice = on ? { state: "on", codec: "mSBC" } : { state: "off" }),
        }),
      );
      setSession(fakeSession);
      void fakeSession.start();
      return () => void fakeSession.stop();
    }

    const manager = new WebUsbSessionManager({ onSession: (s) => setSession(s) });
    managerRef.current = manager;
    void manager.start();
    return () => manager.stop();
  }, [useFake, noLib, fakeBackup]);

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
    connected: status.phase === "ready",
    espSupported: ((status.info?.features ?? 0) & INFO_FEATURE_ESP_UPDATER) !== 0,
    board: boardKindFromFeatures(status.info?.features),
    version: status.info?.version,
  };
  const boardCtxRef = React.useRef(boardCtx);
  boardCtxRef.current = boardCtx;
  React.useEffect(() => {
    if (status.phase === "ready") {
      setEverConnected(true);
      setChooserCancelled(false);
      updateController.boardReturned();
      installer.boardReturned();
      espController.boardReturned();
      void pkgController.boardReturned(boardCtxRef.current);
    }
  }, [status.phase, updateController, installer, espController, pkgController]);

  React.useEffect(() => {
    if (!session) return;
    const timer = setInterval(() => {
      if (session.snapshotRef.current) setText(session.snapshotRef.current);
      // FERN DESIGN section 6 / LibraryController doc comment: driven at
      // the same cadence the page already reads `snapshotRef` on, not its
      // own timer.
      if (library) void library.checkForLibraryChange();
    }, TEXT_REFRESH_MS);
    return () => clearInterval(timer);
  }, [session, library]);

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

  const screen = selectEnvScreen({
    webUsbSupported: useFake || isWebUsbSupported(),
    phase: status.phase,
    everConnected,
    chooserCancelled,
  });

  const connected = screen.kind === "home" && !installing;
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

  return (
    <div className="min-h-svh bg-background text-foreground">
      <TopBar connected={connected} usbLabel={usbLabel} tab={tab} onTabChange={setTab} snapshot={connected ? text : null} mini={mini} />
      <main className="mx-auto max-w-[1180px] px-3.5 pt-4.5 pb-30 sm:px-6 sm:pt-7">
        {/* DEMO (W2): `?fake=1&wizard=1` renders the update wizard beside the existing cards; the real flow is W3/W5. */}
        {useFake && wizardDev ? (
          <React.Suspense fallback={null}>
            <WizardDevHost />
          </React.Suspense>
        ) : null}
        {installing ? (
          <InstallScreen controller={installer} supported={isWebUsbSupported()} onBack={() => setInstalling(false)} />
        ) : screen.kind !== "home" || !session ? (
          <>
            {!session && pkgState.kind !== "idle" ? (
              <div className="mx-auto mb-6 flex max-w-[640px] flex-col gap-4">
                <PackageCard controller={pkgController} ctx={boardCtx} release={null} supported />
                {pkgState.kind === "firmware" || (pkgState.kind === "resume" && pkgState.stage === "firmware") ? <UpdateCard controller={updateController} supported={isWebUsbSupported()} packaged /> : null}
                {pkgState.kind === "controller" ? <ControllerCard controller={espController} supported /> : null}
              </div>
            ) : null}
            {!session && espState.kind !== "idle" && pkgState.kind !== "controller" ? (
              <div className="mx-auto mb-6 max-w-[640px]">
                <ControllerCard controller={shownEsp} supported />
              </div>
            ) : null}
            <ConnectScreens screen={screen.kind === "home" ? { kind: "connect", note: "" } : screen} onConnect={onConnect} onInstall={onInstall} />
          </>
        ) : tab === "home" ? (
          <>
            {text.extras?.controllerUnresponsive ? <ControllerDownBanner onGoSettings={() => setTab("settings")} /> : null}
            <HomeStack snapshotRef={session.snapshotRef} ballistics={session.ballistics} clock={session.clock} text={text} onEditFx={() => setTab("fx")} onSetVoice={onSetVoice} />
          </>
        ) : tab === "settings" ? (
          backup && library ? <SettingsTab controller={backup} library={library} editorOpen={text.extras?.deviceEditorOpen ?? false} onGoEffects={() => setTab("fx")} update={fakePkg?.rp ?? updateController} pkg={fakePkg?.pkg ?? pkgController} pkgContext={fakePkg?.ctx ?? boardCtx} firmwareVersion={status.info?.version} esp={fakeEsp !== null || fakePkg !== null || ((status.info?.features ?? 0) & INFO_FEATURE_ESP_UPDATER) !== 0 ? shownEsp : undefined} /> : null
        ) : library ? (
          <EffectsTab library={library} connectedAddr={connectedAddr} />
        ) : null}
      </main>
      {connected && screen.kind === "home" && screen.unplugged && !expectsDisconnect(updateState) && !expectsDisconnect(installerState) && !expectsEspDisconnect(espState) && !expectsPackageDisconnect(pkgState) ? <UnpluggedOverlay /> : null}
    </div>
  );
}
