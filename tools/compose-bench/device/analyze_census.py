#!/usr/bin/env python3
"""usage: analyze_census.py <log> <elf> [front_ms_cap]
Bead pico-link-rkjz. Joins the CENSUS PC samples with the rl: release timestamps
per frame; attributes samples to functions via `nm -S -C`; prints per scene the
T24 / T1 / render medians, phase table and the top functions of the front phase."""
import re, sys, subprocess, bisect, statistics as st, collections
log, elf = sys.argv[1], sys.argv[2]
NM = "arm-none-eabi-nm"; A2L = "arm-none-eabi-addr2line"
syms = []
for l in subprocess.run([NM, "-C", "-S", "-n", elf], capture_output=True, text=True).stdout.splitlines():
    p = l.split(None, 3)
    if len(p) == 4 and re.fullmatch(r"[0-9a-f]{8}", p[0]) and re.fullmatch(r"[0-9a-f]{8}", p[1]):
        syms.append((int(p[0], 16), int(p[1], 16), p[3]))
    elif len(p) == 3 and re.fullmatch(r"[0-9a-f]{8}", p[0]):
        syms.append((int(p[0], 16), 0, p[2]))
syms.sort()
addrs = [s[0] for s in syms]
def fn(pc):
    pc &= ~1
    i = bisect.bisect_right(addrs, pc) - 1
    if i < 0: return "?"
    n = syms[i][2]
    n = re.sub(r"::h[0-9a-f]{16}$", "", n)
    n = re.sub(r"\.llvm\.\d+$", "", n)
    return n
text = open(log, "rb").read().decode(errors="replace").replace("\r", "")
scene = None; rep = None
reps = collections.OrderedDict()  # (scene, rep) -> dict
for l in text.split("\n"):
    m = re.match(r"@@ scene (\S+)", l)
    if m: scene = m.group(1); continue
    m = re.match(r"@@ rep (\S+) (\d+|timing)", l)
    if m:
        rep = (m.group(1), -1 if m.group(2) == "timing" else int(m.group(2)))
        reps[rep] = {"rl": [], "ch": [], "rb": [], "s": {}, "begin": None}; continue
    if rep is None: continue
    d = reps[rep]
    m = re.match(r"rl: n=(\d+) (.*)$", l)
    if m:
        d["rl"].append([(int(a), int(b)) for a, b in re.findall(r"(\d+)@(\d+)", m.group(2))]); continue
    m = re.match(r"ch: n=\d+ open=(\d+) blocked=(\d+) dma_wait=(\d+) compose_max=(\d+) strips=(\d+) c1_first=(\d+) c1_done=(\d+) rend=(\d+)", l)
    if m: d["ch"].append([int(x) for x in m.groups()]); continue
    m = re.match(r"cs: begin n=(\d+) dropped=(\d+)", l)
    if m: d["begin"] = (int(m.group(1)), int(m.group(2))); continue
    if l.startswith("cs: ") and not l.startswith("cs: begin") and not l.startswith("cs: end"):
        for tok in l[4:].split():
            f = tok.split(":")
            if len(f) == 8:
                try:
                    i = int(f[0]); d["s"][i] = (int(f[1]), int(f[2], 16), int(f[3], 16), [int(x, 16) for x in f[4:8]])
                except ValueError: pass
med = lambda v: st.median(v) if v else float("nan")
HZ_US = 100.0  # 10 kHz
def top(counter, total, n=8):
    return [(k, c, 100.0 * c / total) for k, c in counter.most_common(n)]
out = []
for scn in ["home_boot", "menu", "settings", "headphones", "home"]:
    fr = collections.defaultdict(list)  # frame -> samples across reps
    t24 = []; t1 = []; rend = []; blk = []; dmaw = []; cmax = []; c1f = []; c1d = []; opn = []
    samples_front = []; samples_all = []; nfr = 0; miss = 0; expect = 0
    for (s, r), d in reps.items():
        if s != scn or r < 0: continue
        if d["begin"]: expect += d["begin"][0]
        miss += (d["begin"][0] - len(d["s"])) if d["begin"] else 0
        byf = collections.defaultdict(list)
        for i, smp in sorted(d["s"].items()): byf[smp[0]].append(smp)
        for k, rl in enumerate(d["rl"]):
            if k >= len(d["ch"]) : continue
            f = k + 1
            ch = d["ch"][k]
            rr = {y: t for y, t in rl}
            T24 = rl[0][1]
            ts = [t for y, t in rl]
            T1 = rl[1][1] if len(rl) > 2 else None  # first release after the 24 (none: home)
            t24.append(T24)
            if T1: t1.append(T1)
            rend.append(ch[7]); opn.append(ch[0]); blk.append(ch[1]); dmaw.append(ch[2]); cmax.append(ch[3]); c1f.append(ch[5]); c1d.append(ch[6])
            nfr += 1
            for smp in byf.get(f, []):
                samples_all.append((smp, T24, T1, ch[7]))
    if not nfr: continue
    T24m, T1m, Rm = med(t24), med(t1), med(rend)
    cap = T1m if t1 else T24m * 2
    out.append(f"\n### {scn}: {nfr} frames, {len(samples_all)} samples (begin sum {expect}, missing lines {miss})")
    out.append(f"T24 {T24m/1000:.2f} ms | T1 (2nd release) {('%.2f'%(T1m/1000)) if t1 else 'none (one release at 240)'} ms | render {Rm/1000:.2f} ms | core1 blocked {med(blk)/1000:.2f} dma_wait {med(dmaw)/1000:.2f} compose_max {med(cmax)/1000:.2f} c1_first {med(c1f)/1000:.2f} c1_done {med(c1d)/1000:.2f} open {med(opn)/1000:.2f}")
    # phase table: A [0,T24) B [T24,T1) C [T1,end)
    ph = {"A pre-24": collections.Counter(), "B 24..T1": collections.Counter(), "C after T1": collections.Counter()}
    for smp, T24, T1, R in samples_all:
        t = smp[1]; f = fn(smp[2])
        if t < T24: ph["A pre-24"][f] += 1
        elif T1 is None or t < T1: ph["B 24..T1"][f] += 1
        else: ph["C after T1"][f] += 1
    for k, c in ph.items():
        tot = sum(c.values())
        out.append(f"  phase {k}: {tot*HZ_US/nfr/1000:.2f} ms/frame")
    front = collections.Counter(); inc = collections.Counter(); ftot = 0; pcs = collections.defaultdict(collections.Counter)
    for smp, T24, T1, R in samples_all:
        if t1 and (T1 is None or smp[1] >= T1): continue
        if not t1 and smp[1] >= T24 * 2: continue
        f = fn(smp[2]); front[f] += 1; ftot += 1; pcs[f][smp[2] & ~1] += 1
        seen = {f}
        for c in smp[3]:
            if 0x10000000 <= c < 0x11000000:
                seen.add(fn(c))
        for x in seen: inc[x] += 1
    out.append(f"  front phase (t < {'T1' if t1 else '2*T24'}) top self time ({ftot} samples, {ftot*HZ_US/nfr/1000:.2f} ms/frame):")
    for k, c, p in top(front, ftot, 12):
        pc = pcs[k].most_common(1)[0][0]
        out.append(f"    {p:5.1f}%  {c*HZ_US/nfr/1000:6.2f} ms  {k[:90]}  @{pc:08x}")
    TAGS = [("strip (draw_status_bar/toast)", ("draw_status_bar", "draw_toast")), ("rail (draw_rail)", ("draw_rail",)),
            ("clear (Canvas::clear)", ("Canvas>::clear",)),
            ("widget render (MenuList/FieldList/VerticalList/Hero)", ("MenuList as", "FieldList as", "VerticalList as", "HeroStatusView as", "Widget>::render", "widget::Widget")),
            ("layout/plan/damage (render_over, paint_plan, App)", ("render_over", "paint_plan", "paint_key", "rail_paint_plan", "status_bar_key", "App>::", "project_hero", "measure"))]
    tagc = collections.defaultdict(list)
    for smp, T24, T1, R in samples_all:
        if t1 and (T1 is None or smp[1] >= T1): continue
        if not t1 and smp[1] >= T24 * 2: continue
        names = [fn(smp[2])] + [fn(c) for c in smp[3] if 0x10000000 <= c < 0x11000000]
        tag = "other/unattributed"
        for tg, keys in TAGS:
            if any(k in n for n in names for k in keys): tag = tg; break
        tagc[tag].append(smp[1])
    # Segment table: boundaries from the data (open = median open timestamp; clear ends at the 95th
    # percentile of samples that have Canvas::clear on the stack; the strip starts at the 5th
    # percentile of samples with draw_status_bar/draw_toast on the stack).
    def pct(v, q): v = sorted(v); return v[min(len(v) - 1, int(q * len(v)))] if v else None
    clr = [x for x in tagc.get("clear (Canvas::clear)", [])]; stp = [x for x in tagc.get("strip (draw_status_bar/toast)", [])]
    b_open = med(opn); b_clr = pct(clr, 0.95); b_stp = pct(stp, 0.05)
    if b_clr and b_stp:
        bounds = [0, b_open, b_clr, b_stp, T24m, (T1m if t1 else Rm), Rm]
        names = ["setup (App state, layout, plan, damage) up to open", "chase_begin preamble + clear bands", "rail", "status strip", "first slot / hero up to " + ("T1" if t1 else "render end"), "rest of render"]
        out.append("  segment table (boundaries from data):")
        for i, nm in enumerate(names):
            lo, hi = bounds[i], bounds[i + 1]
            if hi <= lo: continue
            cs = collections.Counter(); n = 0
            for smp, T24, T1, R in samples_all:
                if lo <= smp[1] < hi: cs[fn(smp[2])] += 1; n += 1
            out.append(f"    {lo/1000:5.2f}..{hi/1000:5.2f} ms ({(hi-lo)/1000:5.2f})  {nm}: " + "; ".join(f"{k[:46]} {100*c//max(n,1)}%" for k, c in cs.most_common(3)))
    out.append("  front phase scoped by call-stack candidates (first match; median/min/max sample time in ms validates it):")
    for tg, v in sorted(tagc.items(), key=lambda kv: -len(kv[1])):
        v = sorted(v)
        out.append(f"    {len(v)*HZ_US/nfr/1000:6.2f} ms/frame  {tg:55s} t med {v[len(v)//2]/1000:.1f} [{v[0]/1000:.1f}..{v[-1]/1000:.1f}]")
    for nm, c in ph.items():
        tot = sum(c.values())
        out.append(f"  phase {nm} top5:")
        for k, cc, p in top(c, tot, 5): out.append(f"    {p:5.1f}%  {k[:90]}")
out.append("\n### timing pass (SysTick off, RBENCH 15): median ms from ch:/rl: lines")
for scn in ["home_boot", "menu", "settings", "headphones", "home"]:
    d = reps.get((scn, -1))
    if not d or not d["rl"]: continue
    t24 = [rl[0][1] for rl in d["rl"]]; t1 = [rl[1][1] for rl in d["rl"] if len(rl) > 2]
    rend = [c[7] for c in d["ch"]]; opn = [c[0] for c in d["ch"]]
    out.append(f"  {scn:10s} n={len(d['rl'])} open {med(opn)/1000:.2f} T24 {med(t24)/1000:.2f} T1 {(med(t1)/1000 if t1 else float('nan')):.2f} render {med(rend)/1000:.2f} c1_done {med([c[6] for c in d['ch']])/1000:.2f} blocked {med([c[1] for c in d['ch']])/1000:.2f} dma_wait {med([c[2] for c in d['ch']])/1000:.2f} compose_max {med([c[3] for c in d['ch']])/1000:.2f}")
print("\n".join(out))
