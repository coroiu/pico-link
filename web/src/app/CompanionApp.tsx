import * as React from "react";
import { Session } from "../session/session";
import type { SessionState } from "../session/session";
import { createStore, useStore } from "../session/store";
import { FakeTransport } from "../transport/fake";
import type { FakeTransportOptions } from "../transport/fake";
import { isWebUsbSupported } from "../transport/webusb";
import { useLinkSlowed } from "./BleSlowBanner";
import { isWebBluetoothSupported } from "../transport/ble";
import { BleSessionManager } from "../session/bleSession";
import type { BleIssue, BleProgress } from "../session/bleSession";
import { WebUsbSessionManager } from "../session/webusbSession";
import { emptyHomeSnapshot } from "../proto/telemetry";
import type { HomeSnapshot } from "../proto/telemetry";
import { LibraryController } from "../session/library";
import { RadioController } from "../session/radio";
import { selectEnvScreen } from "./envState";
import { expectsDisconnect } from "../session/updateController";
import { expectsEspDisconnect } from "../session/espController";
import type { UsbClassInfo, UsbHideInfo, UsbHiresInfo } from "../proto/info";
import { reportedEspVersion } from "../pages/dongle/espReported";
import { boardKindFromFeatures, INFO_FEATURE_ESP_UPDATER, INFO_FEATURE_HEADLESS } from "../proto/info";
import { ControllerCard } from "../pages/dongle/ControllerCard";
import { expectsUsbModeDisconnect, UsbModeController } from "../session/usbMode";
import { UsbModeToaster } from "../pages/dongle/UsbModeCard";
import { expectsPackageDisconnect } from "../session/packageController";
import type { BoardContext } from "../session/packageController";
import { useUpdateControllers } from "./wizard/useUpdateControllers";
import { UpdateWizardContext, useUpdateWizardModel } from "./wizard/UpdateWizardContext";
import { UpdateWizard } from "./wizard/UpdateWizard";
import { updateAvailable } from "./wizard/wizardView";
import type { FakeControllers } from "../dev/fakeControllers";
import { BackupController, createFlowStore } from "../session/backupController";
import type { ScenarioSetup } from "../dev/backupScenarios";
import { ToastProvider } from "../components/ui/Toast";
import { useToast } from "../components/ui/toastContext";
import { PHONES_COPY } from "../pages/dongle/phonesCopy";
import { demoLibrary, DEMO_RADIO_SCRIPT, DEMO_SCAN, fakeUi, fakeVoice, goldenLibrary, goldenSnapshot } from "./demo";
import { AppContext, type AppValue } from "./appContext";
import { isPageId, type PageId, type Route } from "./routes";
import { Shell } from "./Shell";
import { Gate } from "./Gate";
import type { ConnectProgress } from "./Gate";
import { connectProgressNote } from "./Gate";
import { UnpluggedDialog } from "./UnpluggedDialog";
import { PairingDialog } from "./PairingDialog";
import type { PairingController } from "../session/pairing";
import { useBoardLed } from "./useBoardLed";
import { useRadioActivity } from "./radioActivity";
import { HomePage } from "../pages/home/HomePage";
import { HeadphonesPage } from "../pages/headphones/HeadphonesPage";
import { PairingFlow } from "../pages/headphones/PairingFlow";
import { useFirstRun } from "../pages/headphones/useFirstRun";
import { SoundPage } from "../pages/sound/SoundPage";
import { DonglePage } from "../pages/dongle/DonglePage";

function demoUsbClass(kind: string | null): UsbClassInfo {
  if (kind === "compat") return { active: 1, committed: 1, trial: 0, lastResult: 0 };
  if (kind === "trial") return { active: 1, committed: 2, trial: 1, lastResult: 0 };
  // `usb=hires` is a v0.19.0 dongle running the old Hi-res class (the card says so and offers no controls); `usb=reverted3` named it as last_trial.
  if (kind === "hires") return { active: 3, committed: 3, trial: 0, lastResult: 0, lastTrial: 0 };
  if (kind === "reverted3") return { active: 2, committed: 2, trial: 0, lastResult: 2, lastTrial: 3 };
  if (kind === "revertedunknown") return { active: 2, committed: 2, trial: 0, lastResult: 2, lastTrial: 0 };
  if (kind === "reverted") return { active: 2, committed: 2, trial: 0, lastResult: 2 };
  return { active: 2, committed: 2, trial: 0, lastResult: 0 };
}

/** DEMO `?hires96=on|off|revert|unsupported|none`: the 96 kHz toggle. `revert` is an Off toggle whose change last failed; `none` is firmware before info_ver 12. */
function demoUsbHires(kind: string | null): UsbHiresInfo | undefined {
  if (kind === "none") return undefined;
  const on = kind === "on";
  return { supported: kind !== "unsupported", on, offered: on, pending: false, lastRevert: kind === "revert" };
}

function demoUsbHide(kind: string | null): UsbHideInfo {
  return { enabled: kind === "on" || kind === "hidden", hidden: kind === "hidden" };
}

/** "Phone paired." once, each time a Bluetooth connect that waited for the dongle succeeds. */
function PhonePairedToaster({ count }: { count: number }) {
  const toast = useToast();
  const seen = React.useRef(count);
  React.useEffect(() => {
    if (count > seen.current) toast(PHONES_COPY.paired);
    seen.current = count;
  }, [count, toast]);
  return null;
}

/**
 * DEMO: `?phones=2` shows the Phones card with two bonded phones; add `,off` (Phone control Off), `,pending` (a phone is asking to pair),
 * `,window` (the "Let the next phone in" window is open), `,full` (four phones). Absent: firmware without BLE control (no card).
 */
function demoPhones(raw: string | null): Pick<FakeTransportOptions, "phoneControl" | "phones"> {
  if (raw === null) return {};
  const parts = raw.split(",");
  const count = parts.includes("full") ? 4 : Number.parseInt(parts[0] ?? "0", 10) || 0;
  const pending = parts.includes("pending");
  return {
    phoneControl: { enabled: !parts.includes("off"), confirmPending: pending },
    phones: {
      windowOpen: parts.includes("window"),
      pending,
      phones: Array.from({ length: count }, (_, i) => ({ slot: i, connected: i === 0, idTail: `${(0xa0 + i * 17).toString(16).toUpperCase()}:${(0x3c + i * 41).toString(16).toUpperCase().padStart(2, "0")}` })),
    },
  };
}

const NO_SESSION: BoardContext = { connected: false, espSupported: false, board: "unknown" };

const TEXT_REFRESH_MS = 250;

/**
 * The companion app (design of record: `.planning/design/2026-12-14-web-redesign.md`). Owns the WebUSB session
 * lifecycle end to end: auto-reopen on load, the gate when there's no usable link, the four destinations inside the
 * shell, and the unplugged dialog once a device has been seen ready this page-load. Pages get all of it from
 * `useApp()`; adding to a page does not mean editing this file.
 *
 * `?fake=1` swaps in a `FakeTransport` (golden snapshot) for exploration
 * without hardware -- distinct from `?dev`'s separate debug page.
 */
export function CompanionApp({ fakeControllers }: { /** Test seam: a prebuilt fake controller triple instead of the `?pkg=`/`?esp=` scenarios. */ fakeControllers?: FakeControllers } = {}) {
  // DEV: `?fakeBackup=<scenario>` (see `dev/backupScenarios.ts`) implies `?fake=1`.
  const fakeBackup = React.useMemo(() => (import.meta.env.DEV && typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("fakeBackup") : null), []);
  const useFake = React.useMemo(() => typeof window !== "undefined" && (new URLSearchParams(window.location.search).get("fake") === "1" || fakeBackup !== null), [fakeBackup]);
  // DEMO: `?tab=sound` opens straight to a destination -- headless screenshot tooling has no way to click one
  // after a one-shot page load.
  const initialPage = React.useMemo<PageId>(() => {
    if (typeof window === "undefined") return "home";
    const t = new URLSearchParams(window.location.search).get("tab");
    return isPageId(t) ? t : t === null && fakeBackup !== null ? "dongle" : "home";
  }, [fakeBackup]);

  const [session, setSession] = React.useState<Session | null>(null);
  const ui = React.useMemo(() => fakeUi(useFake), [useFake]);
  const [route, setRoute] = React.useState<Route>({ page: initialPage, flow: null });
  const [everConnected, setEverConnected] = React.useState(false);
  const [chooserCancelled, setChooserCancelled] = React.useState(false);
  const [text, setText] = React.useState<HomeSnapshot>(emptyHomeSnapshot());
  const [library, setLibrary] = React.useState<LibraryController | null>(null);
  const [radio, setRadio] = React.useState<RadioController | null>(null);
  const managerRef = React.useRef<WebUsbSessionManager | null>(null);
  const bleManagerRef = React.useRef<BleSessionManager | null>(null);
  const [bleIssue, setBleIssue] = React.useState<BleIssue | null>(null);
  const [bleProgress, setBleProgress] = React.useState<BleProgress | null>(null);
  const [bleConfirming, setBleConfirming] = React.useState<{ headless: boolean } | null>(null);
  const [blePaired, setBlePaired] = React.useState(0);
  const [pairing, setPairing] = React.useState<PairingController | null>(null);
  const [usbChoosing, setUsbChoosing] = React.useState(false);
  const [usbReconnecting, setUsbReconnecting] = React.useState(false);
  // The restore flow state outlives sessions (a replug can resume it); the
  // controller is per session, like `LibraryController`.
  const flowStore = React.useMemo(() => createFlowStore(), []);
  // The USB audio switch restarts the dongle, so its state outlives sessions too.
  const usbMode = React.useMemo(() => new UsbModeController(), []);
  const usbModeState = useStore(usbMode.store);
  React.useEffect(() => () => usbMode.dispose(), [usbMode]);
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
    if (!session || !library) return;
    return usbMode.attach(session, library);
  }, [session, library, usbMode]);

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

  // DEV: `?fake=1&nosession=1&bleGate=confirm|confirmScreen|declined|declinedScreen|closed|oldfw|full|off|offScreen` shows the Bluetooth connect screen in that state.
  React.useEffect(() => {
    if (!import.meta.env.DEV || !useFake || !ui.noSession) return;
    const gate = new URLSearchParams(window.location.search).get("bleGate");
    if (gate === "confirm" || gate === "confirmScreen") {
      setBleProgress("connecting");
      setBleConfirming({ headless: gate === "confirm" });
    } else if (gate === "declined" || gate === "declinedScreen") setBleIssue({ kind: "declined", headless: gate === "declined" });
    else if (gate === "closed" || gate === "full") setBleIssue({ kind: "needsAllow", reason: gate === "closed" ? "cooldown" : "full" });
    else if (gate === "oldfw") setBleIssue({ kind: "needsAllow", reason: "oldFirmware" });
    else if (gate === "offScreen") setBleIssue({ kind: "phoneControlOff", headless: false });
    else if (gate === "off") setBleIssue({ kind: "phoneControlOff", headless: true });
  }, [useFake, ui.noSession]);

  // DEV: `?fake=1&nosession=1&pair=<stage>[&dongle=screen]` shows the pairing dialog in that stage (see `dev/fakePairing.ts`).
  React.useEffect(() => {
    if (!import.meta.env.DEV || !useFake || !ui.noSession) return;
    const params = new URLSearchParams(window.location.search);
    let cancelled = false;
    void import("../dev/fakePairing").then(({ FakePairing, parsePairDemo }) => {
      const demo = parsePairDemo(params.get("pair"));
      if (demo && !cancelled) setPairing(new FakePairing(demo, params.get("dongle") !== "screen"));
    });
    return () => {
      cancelled = true;
    };
  }, [useFake, ui.noSession]);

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
      // DEMO: `?radio=empty|full|busy|search|pair|switch` picks the paired-headphones or radio state; `?radio=none` is firmware without device management.
      const radioDemo = new URLSearchParams(window.location.search).get("radio");
      const fakeDevice = new FakeTransport({
          // DEMO: `?ble=1` plays the fake over a Bluetooth transport (1 s poll, no level meter).
          kind: new URLSearchParams(window.location.search).get("ble") === "1" ? "ble" : "usb",
          minPollIntervalMs: new URLSearchParams(window.location.search).get("ble") === "1" ? 1000 : undefined,
          // DEMO: `?slowed=1` (with `?ble=1`) shows the "slower while music plays" banner; `?slowed=flip` toggles it every 6 s.
          slowedForAudio: ["1", "flip"].includes(new URLSearchParams(window.location.search).get("slowed") ?? ""),
          enableRadio: radioDemo !== "none",
          radioScript: DEMO_RADIO_SCRIPT,
          snapshot: () => {
            const snap = goldenSnapshot(performance.now(), false, voice);
            return bend ? bend(snap) : snap;
          },
          enableLibrary: !noLib,
          library: demoLibrary(radioDemo, new URLSearchParams(window.location.search).get("hires") === "1"),
          // DEMO: `?usb=compat|trial|reverted` starts the USB audio card in Compatible, a pending trial, or a reverted notice.
          usbClass: demoUsbClass(new URLSearchParams(window.location.search).get("usb") ?? (new URLSearchParams(window.location.search).get("hires96") === "revert" ? "reverted" : null)),
          // DEMO: `?hires=1` gives the saved headphones LDAC capability bytes (96 kHz on the first); the page shows their Max sample rate row while 96 kHz audio is on.
          // DEMO: `?hires96=on|off|revert|unsupported|none` sets the 96 kHz audio switch (default Off); `revert` also sets `usb=reverted` so the notice shows.
          ...(new URLSearchParams(window.location.search).get("hires96") !== "none" ? { usbHires: demoUsbHires(new URLSearchParams(window.location.search).get("hires96") ?? (new URLSearchParams(window.location.search).get("hires") === "1" ? "on" : null)) } : {}),
          ...(new URLSearchParams(window.location.search).get("ble") === "1" && new URLSearchParams(window.location.search).get("refuse") === "1" ? { refuseUsbSwitchOverBle: true } : {}),
          // DEMO: `?hide=on|hidden` starts "Hide USB audio" On, or On with the card hidden; anything else shows it Off.
          usbHide: demoUsbHide(new URLSearchParams(window.location.search).get("hide")),
          ...demoPhones(new URLSearchParams(window.location.search).get("phones")),
          // DEMO: `?nomic=1` is a board without a headset mic (no Mic boost control).
          micBoost: new URLSearchParams(window.location.search).get("nomic") !== "1",
          // DEMO: `?headless=1` is a board without a screen and with one button (Pico 2 W).
          headless: new URLSearchParams(window.location.search).get("headless") === "1",
          hwButton: new URLSearchParams(window.location.search).get("headless") === "1",
          onVoiceMode: (on) => (voice = on ? { state: "on", codec: "mSBC" } : { state: "off" }),
        });
      fakeDevice.setScanCandidates(DEMO_SCAN);
      const flip = new URLSearchParams(window.location.search).get("slowed") === "flip" ? window.setInterval(() => fakeDevice.setSlowedForAudio(!fakeDevice.slowedForAudio?.getSnapshot()), 6000) : undefined;
      if (radioDemo === "busy") fakeDevice.patchRadio({ deviceWizardOpen: true });
      // As the board's button leaves it: a search, then a connect to a new pair (or a switch).
      if (radioDemo === "search") fakeDevice.patchRadio({ discovering: true, scanOwner: "device" });
      if (radioDemo === "pair" || radioDemo === "switch") {
        const step = radioDemo === "pair" ? "pairing" : "disconnecting";
        fakeDevice.patchRadio({ connecting: true, scan: DEMO_SCAN, attempt: { seq: 1, addr: DEMO_SCAN[0].addr, initiator: "device", step, retries: 0 } });
      }
      const fakeSession = new Session(fakeDevice);
      setSession(fakeSession);
      void fakeSession.start();
      return () => {
        if (flip !== undefined) window.clearInterval(flip);
        void fakeSession.stop();
      };
    }

    // USB wins: when a cable session starts, a Bluetooth one is released, and the other way round on a Bluetooth connect.
    const manager = new WebUsbSessionManager({
      onSession: (s) => {
        void bleManagerRef.current?.releaseSession();
        setSession(s);
      },
    });
    managerRef.current = manager;
    const unsubscribeChoosing = manager.choosing.subscribe(() => setUsbChoosing(manager.choosing.getSnapshot()));
    const unsubscribeReconnecting = manager.reconnecting.subscribe(() => setUsbReconnecting(manager.reconnecting.getSnapshot()));
    void manager.start();
    // A Bluetooth session reaches here only once ready; a cable session it replaces is released. Auto-open skips while USB holds the page.
    const ble = new BleSessionManager({
      onSession: (s) => {
        void managerRef.current?.releaseSession();
        setSession(s);
      },
      canAutoOpen: () => !managerRef.current?.session,
    });
    bleManagerRef.current = ble;
    setPairing(ble);
    const unsubscribeIssue = ble.issue.subscribe(() => setBleIssue(ble.issue.getSnapshot()));
    const unsubscribeProgress = ble.progress.subscribe(() => setBleProgress(ble.progress.getSnapshot()));
    const unsubscribeConfirming = ble.confirming.subscribe(() => setBleConfirming(ble.confirming.getSnapshot()));
    const unsubscribePaired = ble.paired.subscribe(() => setBlePaired(ble.paired.getSnapshot()));
    void ble.start();
    return () => {
      unsubscribeChoosing();
      unsubscribeReconnecting();
      unsubscribeProgress();
      unsubscribeConfirming();
      unsubscribePaired();
      unsubscribeIssue();
      manager.stop();
      ble.stop();
    };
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
    espSupported: session?.transport.kind !== "ble" && ((status.info?.features ?? 0) & INFO_FEATURE_ESP_UPDATER) !== 0,
    board: boardKindFromFeatures(status.info?.features, status.info?.version),
    version: status.info?.version,
    espVersion: reportedEspVersion(status.info),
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

  const onConnectBle = React.useCallback(() => {
    setChooserCancelled(false);
    // The cable session is released only once a device was picked and reached ready (the BLE onSession above), so a cancelled chooser keeps it.
    bleManagerRef.current?.requestDevice().catch((err: unknown) => {
      if (err instanceof DOMException && err.name === "NotFoundError") setChooserCancelled(true);
    });
  }, []);

  let connectProgress: ConnectProgress | null = null;
  if (bleProgress) connectProgress = bleProgress === "connecting" && bleConfirming ? { via: "ble", step: "confirming", headless: bleConfirming.headless } : { via: "ble", step: bleProgress };
  else if (usbChoosing) connectProgress = { via: "usb", step: "choosing" };
  else if (status.phase === "opening" || status.phase === "handshaking") connectProgress = { via: "usb", step: "connecting" };

  const webUsb = !ui.noUsb && (useFake || isWebUsbSupported());
  // DEV: `?bleGate=` (with `nousb=1`) plays a phone browser, so it offers Bluetooth.
  const webBluetooth = (!useFake && isWebBluetoothSupported()) || (import.meta.env.DEV && useFake && ui.noUsb && new URLSearchParams(window.location.search).get("bleGate") !== null);
  // Update, art, backup and the ESP update stay on the cable (BLE design section 4).
  const viaBle = session?.transport.kind === "ble";
  const bleSlowed = useLinkSlowed(session);
  const screen = selectEnvScreen({
    webUsbSupported: webUsb,
    webBluetoothSupported: webBluetooth,
    phase: status.phase,
    everConnected,
    chooserCancelled,
    reconnecting: usbReconnecting,
  });

  // The update wizard: a full-page view (auto-opens on a resume record, an updater-mode board or any mid-flow
  // state; recovery beats resume) with tabs locked while it is busy. The page's context, unless a scenario sets one.
  const wizardCtx0: BoardContext = ui.noSession ? NO_SESSION : (fakeCtx ?? boardCtx);
  const wizardCtx = ui.ver !== null && wizardCtx0.connected ? { ...wizardCtx0, version: ui.ver } : wizardCtx0;
  const controllerDown = text.extras?.controllerUnresponsive === true || fakeControllerDown;
  const rpForList = controllers.rp;
  const refreshManifest = React.useCallback(() => void rpForList.refreshLatest(), [rpForList]);
  const wizard = useUpdateWizardModel({ controllers, ctx: wizardCtx, controllerDown, webUsb, usbOnly: viaBle, onConnect, openOnMount: ui.wizard && !loading, sessionReady: ready && !fake });

  const wizardVisible = wizard.visible && !loading;
  const connected = screen.kind === "home";

  const navigate = React.useCallback(
    (page: PageId) => {
      if (wizardVisible) wizard.leave();
      setRoute({ page, flow: null });
    },
    [wizard, wizardVisible],
  );
  const openPairing = React.useCallback(() => setRoute((r) => ({ ...r, flow: "pairing" })), []);
  const startFirstRun = React.useCallback(() => setRoute({ page: "home", flow: "firstRun" }), []);
  const closeFlow = React.useCallback(() => setRoute((r) => ({ ...r, flow: null })), []);
  // Telemetry has to have said the chip is fine before an empty paired list means anything.
  useFirstRun(library, radio, ready && text.extras !== undefined && !controllerDown, startFirstRun);

  const led = useBoardLed(text, radio, ready);
  const activity = useRadioActivity(radio, library, text);
  const hasUpdate = updateAvailable(wizardCtx, manifest);
  const version = status.info?.version;

  const app: AppValue | null = session
    ? {
        session,
        notePhoneControlOff: (headless) => bleManagerRef.current?.noteIssue({ kind: "phoneControlOff", headless }),
        info: status.info,
        library,
        radio,
        backup,
        text,
        board: wizardCtx.board ?? "unknown",
        headless: ((status.info?.features ?? 0) & INFO_FEATURE_HEADLESS) !== 0,
        led,
        boardCtx: wizardCtx,
        manifest,
        updateAvailable: hasUpdate,
        refreshManifest,
        controllerDown,
        esp: fake || wizardCtx.espSupported ? controllers.esp : undefined,
        webUsb,
        usbMode,
        navigate,
        openPairing,
        closeFlow,
        openWizard: wizard.open,
        loadFirmwareFile: wizard.loadFile,
      }
    : null;

  const unplugged = screen.kind === "home" && screen.unplugged && !expectsDisconnect(updateState) && !expectsEspDisconnect(espState) && !expectsPackageDisconnect(pkgState) && !expectsUsbModeDisconnect(usbModeState);

  // One column without navigation: the gate, and first run (nothing to wander into).
  const bare = !connected || !app || (route.flow === "firstRun" && !wizardVisible);

  let content: React.ReactNode;
  if (wizardVisible) {
    content = <UpdateWizard view={wizard.view} dispatch={wizard.dispatch} onFile={wizard.loadFile} />;
  } else if (!connected || !app) {
    content = (
      <>
        {!session && espState.kind !== "idle" ? (
          <div className="mb-6">
            <ControllerCard controller={controllers.esp} supported />
          </div>
        ) : null}
        <Gate screen={screen.kind === "home" ? { kind: "connect", note: "" } : screen} onConnect={onConnect} onInstall={() => wizard.open("connect")} version={version} onConnectBle={webBluetooth ? onConnectBle : undefined} bleIssue={bleIssue} progress={connectProgress} usbSupported={webUsb} />
      </>
    );
  } else if (route.flow !== null) {
    content = <PairingFlow firstRun={route.flow === "firstRun"} />;
  } else {
    content = route.page === "home" ? <HomePage /> : route.page === "headphones" ? <HeadphonesPage /> : route.page === "sound" ? <SoundPage /> : <DonglePage />;
  }

  return (
    <UpdateWizardContext.Provider value={wizard}>
      <ToastProvider>
        <UsbModeToaster controller={usbMode} />
        <PhonePairedToaster count={blePaired} />
        <AppContext.Provider value={app}>
          <div className="field-page min-h-svh">
            <Shell
              bare={bare}
              unplugged={screen.kind === "home" && screen.unplugged}
              page={route.page}
              overlaid={wizardVisible || route.flow !== null}
              locked={wizard.busy && wizardVisible}
              onNavigate={navigate}
              board={wizardCtx.board ?? "unknown"}
              version={version}
              led={led}
              attention={hasUpdate || controllerDown}
              text={text}
              controllerDown={controllerDown}
              bleSlowed={bleSlowed}
              activity={activity}
            >
              {content}
            </Shell>
            {connected && unplugged ? <UnpluggedDialog /> : null}
            {pairing ? <PairingDialog controller={pairing} /> : null}
            {connected && usbReconnecting ? (
              <p className="pl-reconnecting" role="status" data-testid="reconnecting-note">
                {connectProgressNote({ via: "usb", step: "reconnecting" })}
              </p>
            ) : null}
          </div>
        </AppContext.Provider>
      </ToastProvider>
    </UpdateWizardContext.Provider>
  );
}
