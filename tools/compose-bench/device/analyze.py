#!/usr/bin/env python3
"""usage: analyze.py <log>...

Per scene median and min..max of render, compose (c666) and blit, ms, from the
`rb:` lines (the console drops whole lines, so frames are grouped by the scene
marker and de-duplicated by sequence number n, never counted by lines). A
frame counts only with rows=240, r666=240 and tier=0 (Active); any other
bench frame is reported as dropped. A scene with fewer than 13 usable frames
of the 15 is flagged RERUN. home_boot is bimodal and is not reported.
"""
import re, sys, statistics as st

PAT = re.compile(r"rb: n=(\d+) b=(\d) r=(\d+) rows=(\d+) rc=(\d+) c666=(\d+) b666=(\d+) r666=(\d+) blit=(\d+) tier=(\d) a666=(\d) t=(\S*)\r?$", re.M)
MARK = re.compile(r"^@@ scene (\S+)", re.M)


def load(path):
    txt = open(path, "rb").read().decode(errors="replace")
    marks = [(m.start(), m.group(1)) for m in MARK.finditer(txt)]
    scenes = {}
    for m in PAT.finditer(txt):
        if m.group(2) != "1":
            continue
        at = m.start()
        scene = next((name for pos, name in reversed(marks) if pos < at), None)
        n, r, rows, c, r666, blit, tier = (int(m.group(i)) for i in (1, 3, 4, 6, 8, 9, 10))
        scenes.setdefault(scene, {})[n] = dict(r=r, rows=rows, c=c, r666=r666, blit=blit, tier=tier, t=m.group(12))
    return scenes


def span(xs):
    xs = sorted(xs)
    return f"{st.median(xs) / 1000:6.2f} [{xs[0] / 1000:.2f}..{xs[-1] / 1000:.2f}]"


if __name__ == "__main__":
    for path in sys.argv[1:]:
        print(f"== {path}")
        for scene, frames in load(path).items():
            if scene == "home_boot":
                continue
            ok = [f for f in frames.values() if f["rows"] == 240 and f["r666"] == 240 and f["tier"] == 0]
            flag = "" if len(ok) >= 13 else "  RERUN (fewer than 13 usable)"
            if ok:
                titles = sorted({f["t"] for f in ok})
                print(f"  {scene:11s} {titles} frames {len(ok):2d}/{len(frames):2d} render {span([f['r'] for f in ok])}  compose {span([f['c'] for f in ok])}  blit {span([f['blit'] for f in ok])}{flag}")
            else:
                print(f"  {scene:11s} NO USABLE FRAMES of {len(frames)}{flag}")
