// Fake data behind `?fake=1` (exploration and screenshots without hardware).
import { emptyHomeSnapshot } from "../proto/telemetry";
import type { HomeSnapshot, VoiceStatus } from "../proto/telemetry";
import { emptyLibrarySnapshot } from "../proto/library";
import type { LibrarySnapshot } from "../proto/library";

/** DEMO: the golden fake snapshot used when running without hardware (`?fake=1`, and the default when WebUSB is unsupported has nothing to fall back to -- this only backs manual/dev exploration, not the real app path). */
/** DEMO: `?fake=1&battery=<0-100>` shows a headphone battery level; absent by default. */
export function fakeBatteryPercent(): number | null {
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
export function fakeUi(useFake: boolean) {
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

export function fakeVoice(): VoiceStatus | undefined {
  if (typeof window === "undefined") return undefined;
  const v = new URLSearchParams(window.location.search).get("voice");
  return v === null ? undefined : FAKE_VOICE[v];
}

export function goldenSnapshot(uptimeMs: number, editorOpen = false, voice?: VoiceStatus): HomeSnapshot {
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
export function goldenLibrary(): LibrarySnapshot {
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
    devices: [{ addr: "02:00:00:00:00:FE", presetId: 1, connected: true, name: "Studio Headphones", codecs: 0b1_1110, ldacQuality: 4 }],
  };
}

/** DEMO (`?hires=1`): the first pair advertised LDAC 96 kHz (caps bit0 + bit1). */
function withCaps(library: LibrarySnapshot, hires: boolean): LibrarySnapshot {
  return hires ? { ...library, devices: library.devices.map((d) => ({ ...d, ldacCaps: 3 })) } : library;
}

/** DEMO: the golden library with the paired list `?radio=` asks for. */
export function demoLibrary(kind: string | null, hires = false): LibrarySnapshot {
  const library = withCaps(goldenLibrary(), hires);
  const office = { addr: "02:00:00:00:01:02", presetId: 0, connected: false, name: "Office Speaker", codecs: 0b1010, ...(hires ? { ldacCaps: 1 } : {}) };
  if (kind === "empty") return { ...library, devices: [] };
  if (kind === "full") return { ...library, devices: [...library.devices, office, ...Array.from({ length: 6 }, (_, i) => ({ ...office, addr: `02:00:00:00:02:0${i}`, name: `Spare ${i + 1}` }))] };
  return { ...library, devices: [...library.devices, office] };
}

/** DEMO: what `?fake=1` finds when it searches. The last one refuses to pair. */
export const DEMO_SCAN = [
  { addr: "02:00:00:00:01:01", bars: 4, alreadyPaired: false, name: "WH-1000XM4" },
  { addr: "02:00:00:00:01:02", bars: 3, alreadyPaired: true, name: "Office Speaker" },
  { addr: "02:00:00:00:01:03", bars: 1, alreadyPaired: false, name: "Kitchen Radio" },
];
export const DEMO_RADIO_SCRIPT = { foundEveryMs: 900, scanMs: 30_000, stepMs: 1200, fail: { "02:00:00:00:01:03": 2 as const } };
