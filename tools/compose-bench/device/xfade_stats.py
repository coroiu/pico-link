#!/usr/bin/env python3
"""Cover transition numbers (bead pico-link-u4vc.9).

Parses the xf:/xfs:/xff:/xfc: lines of a debug-remote console capture and prints,
per transition and in total: period median and p95, fps (1e6/median), compose,
blit and render medians, frames, duration, prep time, end reason and CRC
matches. Period of a transition's first frame is not defined and is skipped.

  xfade_stats.py capture.log [more.log ...]
"""
import re
import sys

KV = re.compile(r"(\w+)=([0-9a-fx]+)")
REASONS = ["None", "End", "Input", "View", "Power", "BlitFail", "PrepFail", "Toggle", "NewArt"]


def pct(xs, p):
    if not xs:
        return 0
    s = sorted(xs)
    return s[min(len(s) - 1, int(round(p / 100 * (len(s) - 1))))]


def med(xs):
    return pct(xs, 50)


def parse(paths):
    trans, cur, crc, audit = [], {}, {}, []
    for path in paths:
        with open(path, errors="replace") as f:
            for line in f:
                m = re.search(r"\b(xf|xfs|xff|xfc): (.*)", line)
                if not m:
                    continue
                kind, kv = m.group(1), dict(KV.findall(m.group(2)))
                try:
                    n = int(kv["n"])
                    if kind == "xf":
                        row = {k: int(v) for k, v in kv.items()}
                        if not {"per", "c", "b", "r"} <= row.keys():
                            continue
                        cur.setdefault((path, n), []).append(row)
                    elif kind == "xfs":
                        trans.append((n, cur.pop((path, n), []), {k: int(v) for k, v in kv.items()}, path))
                    elif kind == "xfc":
                        audit.append((int(kv["frames"]), int(kv["mism"])))
                    else:
                        crc[(path, n)] = (kv["crc"], kv["xcrc"], kv["match"])
                except (KeyError, ValueError):
                    continue  # the console is not line-atomic
    return trans, crc, audit


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    trans, crc, audit = parse(sys.argv[1:])
    if not trans:
        sys.exit("no xfs: lines")
    all_per, all_c, all_b, all_r, all_hit, all_miss = [], [], [], [], [], []
    frames, reasons, ms = [], {}, []
    print("   n frames  got  ms  prep_us  per_med per_p95   fps   c_med c_p95  b_med  r_med  reason  crc")
    for n, rows, s, path in trans:
        per = [r["per"] for r in rows if r["per"] > 0]
        c = [r["c"] for r in rows]
        b = [r["b"] for r in rows]
        r_ = [r["r"] for r in rows]
        reason = REASONS[s["reason"]] if s["reason"] < len(REASONS) else "?"
        x = crc.get((path, n))
        print(f"{n:4d} {s['frames']:6d} {len(rows):4d} {s['ms']:4d} {s['prep']:8d} {med(per):8d} {pct(per, 95):7d} "
              f"{1e6 / med(per) if per else 0:5.1f} {med(c):7d} {pct(c, 95):5d} {med(b):6d} {med(r_):6d}  {reason:6s} "
              f"{'-' if x is None else ('ok' if x[2] == '1' else 'MISMATCH')}")
        all_per += per
        all_c += c
        all_b += b
        all_r += r_
        all_hit += [r.get("hit", 0) for r in rows]
        all_miss += [r.get("miss", 0) for r in rows]
        frames.append(s["frames"])
        ms.append(s["ms"])
        reasons[reason] = reasons.get(reason, 0) + 1
    print(f"\ntransitions={len(trans)} reasons={reasons} frames min/med={min(frames)}/{med(frames)} "
          f"ms med/max={med(ms)}/{max(ms)}")
    if all_per:
        print(f"period  med={med(all_per)} p95={pct(all_per, 95)} max={max(all_per)} us -> fps={1e6 / med(all_per):.1f}")
        print(f"compose med={med(all_c)} p95={pct(all_c, 95)} us")
        print(f"blit    med={med(all_b)} p95={pct(all_b, 95)} us")
        print(f"render  med={med(all_r)} p95={pct(all_r, 95)} us, frames with a render: {sum(1 for v in all_r if v)}/{len(all_r)}")
        print(f"stage_dma per frame hit med={med(all_hit)} miss med={med(all_miss)}")
    if audit:
        print(f"per-frame audit (stream DMA vs CPU copy): {sum(a for a, _ in audit)} frames, {sum(m for _, m in audit)} mismatches")
    if crc:
        ok = sum(1 for v in crc.values() if v[2] == "1")
        print(f"crc: {ok}/{len(crc)} match")


if __name__ == "__main__":
    main()
