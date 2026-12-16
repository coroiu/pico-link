// Bursty BLE replies (one per ~288 ms connection interval, with jitter) must not make the meter blink.
import { describe, expect, it } from "vitest";
import { OutLevelBallistics } from "./ballistics";
import { levelToSegmentCount } from "./segments";

function lcg(seed: number): () => number {
  let s = seed;
  return () => ((s = (s * 1664525 + 1013904223) >>> 0) / 4294967296);
}

/** Replays a music-like peak stream sampled once per reply; returns per-frame (60 Hz) visible segment counts. */
function run(pollMs: number | null, replyMs: number, seconds: number) {
  const b = new OutLevelBallistics();
  if (pollMs !== null) b.setPollIntervalMs(pollMs);
  const rnd = lcg(7);
  const frames: Array<{ live: boolean; seg: number }> = [];
  let nextReply = 0;
  let sampleAt = 0;
  for (let t = 0; t < seconds * 1000; t += 1000 / 60) {
    while (nextReply <= t) {
      sampleAt = nextReply; // device time of the folded sample
      b.fold({ atMs: sampleAt, peakL: Math.floor(20 + rnd() * 200), peakR: 100, rmsL: 0, rmsR: 0 });
      nextReply += replyMs + (rnd() - 0.5) * 120; // jitter +-60 ms
    }
    const q = b.query(t);
    frames.push({ live: !q.stale, seg: levelToSegmentCount(q.displayedPeakL) });
  }
  return frames;
}

function changesPerSecond(frames: Array<{ live: boolean; seg: number }>): number {
  let n = 0;
  for (let i = 1; i < frames.length; i++) if (frames[i].live !== frames[i - 1].live || frames[i].seg !== frames[i - 1].seg) n++;
  return n / (frames.length / 60);
}

describe("meter over a slow BLE link", () => {
  it("unadapted, the meter blanks between replies (the bug)", () => {
    const frames = run(null, 288, 20);
    expect(frames.filter((f) => !f.live).length).toBeGreaterThan(frames.length * 0.1);
  });

  it("adapted: never blanks and changes at most a few times per second", () => {
    const frames = run(288, 288, 20);
    expect(frames.every((f) => f.live)).toBe(true);
    expect(changesPerSecond(frames)).toBeLessThan(8);
  });

  it("adapted: decays monotonically between replies", () => {
    const b = new OutLevelBallistics();
    b.setPollIntervalMs(288);
    b.fold({ atMs: 1000, peakL: 200, peakR: 200, rmsL: 0, rmsR: 0 });
    let prev = Infinity;
    for (let t = 1000; t < 1000 + 288; t += 16) {
      const v = b.query(t).displayedPeakL;
      expect(v).toBeLessThanOrEqual(prev);
      expect(b.query(t).stale).toBe(false);
      prev = v;
    }
  });

  it("ignores an out-of-order reply", () => {
    const b = new OutLevelBallistics();
    b.fold({ atMs: 2000, peakL: 100, peakR: 100, rmsL: 0, rmsR: 0 });
    b.fold({ atMs: 1700, peakL: 255, peakR: 255, rmsL: 0, rmsR: 0 });
    expect(b.query(2000).displayedPeakL).toBe(100);
  });

  it("USB cadence keeps the device thresholds", () => {
    const b = new OutLevelBallistics();
    b.setPollIntervalMs(33);
    b.fold({ atMs: 1000, peakL: 100, peakR: 100, rmsL: 0, rmsR: 0 });
    expect(b.query(1199).stale).toBe(false);
    expect(b.query(1200).stale).toBe(true);
  });
});
