#!/usr/bin/env python3
"""usage: parse.py <log>... ; prints per title medians of bench frames."""
import re, sys, statistics as st
from collections import defaultdict
pat = re.compile(r"rb: n=(\d+) b=(\d) r=(\d+) rows=(\d+) rc=(\d+) c666=(\d+) b666=(\d+) r666=(\d+) blit=(\d+) tier=(\d) a666=(\d) t=(\S*)\r?$", re.M)
SCENES = ["home", "menu", "settings", "devices", "home2"]
def load(path):
    txt = open(path, "rb").read().decode(errors="replace")
    d = defaultdict(list); other = []; last = None; run = -1
    for m in pat.finditer(txt):
        n, b, r, rows, rc, c666, b666, r666, blit, tier, a666, t = m.groups()
        rec = dict(n=int(n), r=int(r), rows=int(rows), c666=int(c666), b666=int(b666), r666=int(r666), blit=int(blit), tier=int(tier), a666=int(a666), t=t)
        if b == "1":
            if last is None or rec["n"] - last > 30: run += 1
            last = rec["n"]
            name = SCENES[run] if run < len(SCENES) else f"run{run}"
            d[f"{name}({t})"].append(rec)
        else: other.append(rec)
    return d, other
def summ(v, k):
    xs = sorted(x[k] for x in v)
    return f"{st.median(xs)/1000:6.2f} [{xs[0]/1000:.2f}..{xs[-1]/1000:.2f}]"
if __name__ == "__main__":
    for p in [a for a in sys.argv[1:] if a != '-v']:
        d, other = load(p)
        print(f"== {p}  (non-bench frames: {len(other)})")
        for t, v in d.items():
            tiers = {x['tier'] for x in v}; rows = {x['rows'] for x in v}; r6 = {x['r666'] for x in v}
            print(f"  {t:22s} n={len(v):2d} rows={sorted(rows)} r666={sorted(r6)} tier={sorted(tiers)} render ms {summ(v,'r')}  c666 {summ(v,'c666')}  blit {summ(v,'blit')}")
        big = [x for x in other if x["rows"] >= 100]
        for x in big: print(f"   transition {x['t']:12s} rows={x['rows']} render {x['r']/1000:.2f} c666 {x['c666']/1000:.2f} blit {x['blit']/1000:.2f}")
