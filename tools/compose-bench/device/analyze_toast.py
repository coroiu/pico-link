#!/usr/bin/env python3
"""usage: analyze_toast.py <log> [-v]   buckets rb: frames (b=2 real frames) by `@@ step` marker, dedup by n."""
import re, sys, bisect, statistics as st
PAT = re.compile(r"rb: n=(\d+) b=(\d) r=(\d+) rows=(\d+) rc=(\d+) c666=(\d+) b666=(\d+) r666=(\d+) blit=(\d+) tier=(\d) a666=(\d) t=(\S*)\r?$", re.M)
path = sys.argv[1]; verbose = "-v" in sys.argv
txt = open(path, "rb").read().decode(errors="replace")
bts = open(path, "rb").read()
idx = [l.split() for l in open(path + ".idx")]
offs = [int(l[1]) for l in idx]; tms = [float(l[0]) for l in idx]
def tat(pos):  # arrival time of the chunk holding byte pos (bytes==chars unless non-ascii; fine)
    i = max(0, bisect.bisect_right(offs, pos) - 1); return tms[i]
marks = [(m.start(), m.group(1)) for m in re.finditer(r"^@@ (.*)$", txt, re.M)]
buckets = {}
for m in PAT.finditer(txt):
    # bucket = last "step" marker
    sname = next((n for p, n in reversed(marks) if p < m.start() and n.startswith("step")), None)
    if not sname: continue
    n = int(m.group(1))
    buckets.setdefault(sname, {})[n] = dict(n=n, b=int(m.group(2)), r=int(m.group(3)), rows=int(m.group(4)), rc=int(m.group(5)), c=int(m.group(6)), blit=int(m.group(9)), t=m.group(12), at=tat(m.start()))
def ms(x): return f"{x/1000:.2f}"
for s, fr in buckets.items():
    allf = sorted(fr.values(), key=lambda f: f["n"])
    idle = sum(1 for f in allf if f["rows"] == 0)
    fl = [f for f in allf if f["rows"] > 0]
    if not fl:
        print(f"{s:34s} painted 0 (idle rows=0 frames {idle})"); continue
    t0 = fl[0]["at"]
    ns = [f["n"] for f in fl]
    gaps = (ns[-1] - ns[0] + 1) - len(ns)
    rows = sorted({f["rows"] for f in fl})
    print(f"{s:34s} idle0 {idle:3d} painted {len(fl):3d} (n gaps {gaps}) rows {rows} render med {ms(st.median(f['r'] for f in fl))} [{ms(min(f['r'] for f in fl))}..{ms(max(f['r'] for f in fl))}] c666 med {ms(st.median(f['c'] for f in fl))} blit med {ms(st.median(f['blit'] for f in fl))} r+b med {ms(st.median(f['r']+f['blit'] for f in fl))} span {fl[-1]['at']-t0:.2f}s")
    if verbose:
        for f in fl: print(f"    n={f['n']} +{f['at']-t0:6.3f}s rows={f['rows']} rc={f['rc']} r={ms(f['r'])} c={ms(f['c'])} blit={ms(f['blit'])} t={f['t']}")
