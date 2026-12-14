#!/usr/bin/env python3
"""usage: analyze_focus.py <log>...  Median and range of render ms over b=2 rb: lines."""
import re, sys, statistics as st
PAT = re.compile(r"rb: n=(\d+) b=2 r=(\d+) rows=(\d+)")
for path in sys.argv[1:]:
    txt = open(path, "rb").read().decode(errors="replace")
    seen = {m.group(1): (int(m.group(2)), int(m.group(3))) for m in PAT.finditer(txt)}
    rs = sorted(r for r, rows in seen.values() if 0 < rows < 240)
    if rs:
        print(f"{path}: {len(rs)} focus frames render {st.median(rs)/1000:.2f} ms [{rs[0]/1000:.2f}..{rs[-1]/1000:.2f}] rows {sorted({rows for r, rows in seen.values()})}")
    else:
        print(f"{path}: no focus frames ({len(seen)} b=2 lines)")
