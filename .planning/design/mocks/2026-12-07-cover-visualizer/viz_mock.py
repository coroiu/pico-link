# Cover-view level meter mocks (bead pico-link-iri0). Uma, 2026-12-07.
# Usage: python3 viz_mock.py <outdir>
# Geometry follows core/src/render/idle_art.rs at 184d313 (band 156, title 168,
# artist 188, bar 215, times 221) plus the per-option changes in the design doc.
import sys, math
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

OUT = sys.argv[1]
rng = np.random.default_rng(7)

def c565(r, g, b): return (round(r*255/31), round(g*255/63), round(b*255/31))
BG = c565(1, 2, 2); SURF = c565(3, 6, 4); DIV = c565(6, 12, 8)
BRB = c565(18, 34, 31); TP = c565(30, 61, 30); TS = c565(20, 40, 23)
WARN = c565(31, 44, 4); ERR = c565(31, 22, 11)
H = "/System/Library/Fonts/Helvetica.ttc"
def f(sz, b): return ImageFont.truetype(H, sz, index=1 if b else 0)
F_NAME = f(16, True); F_R10 = f(13, False); F_R8 = f(10, False); F_LBL = f(10, True)
def tw(d, t, fn): return d.textlength(t, font=fn)
def trunc(d, t, fn, w):
    if tw(d, t, fn) <= w: return t
    while t and tw(d, t+"...", fn) > w: t = t[:-1]
    return t.rstrip()+"..."

# ------------------------------------------------------------------ art
def grain(a, amt):
    return np.clip(a + rng.normal(0, amt, a.shape), 0, 255)

def art_dark(s=240):
    """Night skyline: dark overall, bright moon top right, lit windows in the
    bottom third (bright specks under the band are the band's hard case)."""
    y, x = np.mgrid[0:s, 0:s].astype(float)
    t = y / s
    a = np.zeros((s, s, 3))
    a[..., 0] = 14 + 70*t; a[..., 1] = 16 + 20*t; a[..., 2] = 48 + 60*t
    # moon glow
    d = np.hypot(x - s*.72, y - s*.24)
    glow = np.clip(1 - d/(s*.45), 0, 1)**2
    a += glow[..., None] * np.array([120, 90, 60])
    a[d < s*.09] = (250, 236, 200)
    im = Image.fromarray(grain(a, 6).astype(np.uint8))
    dr = ImageDraw.Draw(im)
    # stars
    for _ in range(60):
        sx, sy = rng.integers(0, s, 2)
        if sy < s*.5: dr.point((int(sx), int(sy)), fill=(220, 220, 255))
    # skyline
    xx = 0
    while xx < s:
        bw = int(rng.integers(14, 34)); bh = int(rng.integers(int(s*.25), int(s*.62)))
        top = s - bh
        dr.rectangle([xx, top, xx+bw-2, s], fill=(8, 8, 18))
        for wy in range(top+6, s-4, 7):
            for wx in range(xx+3, xx+bw-5, 6):
                if rng.random() < .33:
                    dr.rectangle([wx, wy, wx+2, wy+3], fill=(255, int(rng.integers(170, 225)), 90))
        xx += bw
    dr.text((12, 10), "NIGHT DRIVE", font=ImageFont.truetype("/System/Library/Fonts/Avenir Next.ttc", 18, index=2), fill=(235, 225, 250))
    return im

def art_light(s=240):
    """Pale paper cover, big dark serif lettering across the bottom third:
    the worst case for anything bright drawn near the band."""
    a = np.zeros((s, s, 3)); a[...] = (238, 231, 214)
    im = Image.fromarray(grain(a, 7).astype(np.uint8))
    dr = ImageDraw.Draw(im)
    dr.ellipse([int(s*.30), int(s*.08), int(s*.92), int(s*.70)], fill=(232, 96, 52))
    for i in range(9):
        dr.line([0, int(s*.12)+i*14, s, int(s*.04)+i*14], fill=(40, 40, 46), width=1)
    serif = ImageFont.truetype("/System/Library/Fonts/Supplemental/Georgia Bold.ttf", 46)
    dr.text((10, int(s*.60)), "Summer", font=serif, fill=(26, 24, 30))
    dr.text((10, int(s*.78)), "Tapes", font=serif, fill=(26, 24, 30))
    return im.filter(ImageFilter.GaussianBlur(0.4))

def cover_bg(W, src):
    sq = src(240)
    if W == 240: return sq
    fill = sq.resize((320, 320)).crop((0, 40, 320, 280)).filter(ImageFilter.GaussianBlur(14))
    fill = Image.fromarray((np.asarray(fill)*0.5).astype(np.uint8)); fill.paste(sq, (40, 0))
    return fill

def keep(a, k):
    # 18-bit path: darken at 8-bit precision, quantise to 6 bits per channel.
    q = (np.asarray(a).astype(float) * k) // 4 * 4
    return q.astype(np.uint8)

# ------------------------------------------------------------------ meter
NSEG = 32
def seg_color(i):
    # Home's proportions (vertical-out-meter design 5): safe 20/32, warn 8/32, error top 4/32.
    if i >= NSEG - 4: return ERR
    if i >= NSEG - 12: return WARN
    return TP

def hseg_bounds(x0, x1):
    span = x1 - x0 + 1
    return [(x0 + round(i*span/NSEG), x0 + round((i+1)*span/NSEG) - 2) for i in range(NSEG)]

def hmeter(d, x0, x1, y, h, lit, hold):
    for i, (a, b) in enumerate(hseg_bounds(x0, x1)):
        col = seg_color(i) if i < lit else DIV
        if hold and i == hold - 1: col = ERR if i == NSEG-1 else BRB
        d.rectangle([a, y, b, y+h-1], fill=col)

def vmeter(d, x, w, ytop, ybot, lit, hold):
    span = ybot - ytop + 1
    for i in range(NSEG):
        b = ybot - round(i*span/NSEG); a = ybot - round((i+1)*span/NSEG) + 2
        col = seg_color(i) if i < lit else DIV
        if hold and i == hold - 1: col = ERR if i == NSEG-1 else BRB
        d.rectangle([x, a, x+w-1, b], fill=col)

# ------------------------------------------------------------------ cover
def glyph(d, x, y, col, state):
    if state == "pause":
        d.rectangle([x, y, x+2, y+8], fill=col); d.rectangle([x+5, y, x+7, y+8], fill=col)
    else:
        d.polygon([(x, y), (x, y+8), (x+7, y+4)], fill=col)

def cover(W, src, band=156, state="play", muted=False, title="Everything In Its Right Place",
          artist="Radiohead", prog=0.38, plate=None):
    base = cover_bg(W, src)
    a = np.asarray(base).astype(float)
    if state == "pause": a = keep(a, .5).astype(float)
    out = a.copy()
    out[band:band+3] = keep(a[band:band+3], .5)
    out[band+3:band+6] = keep(a[band+3:band+6], .25)
    out[band+6:] = keep(a[band+6:], .125)
    if plate:  # (x0, y0, x1, y1) darkened backing for option B
        x0, y0, x1, y1 = plate
        out[y0:y1+1, x0:x1+1] = keep(a[y0:y1+1, x0:x1+1], .125)
    im = Image.fromarray(out.astype(np.uint8)); d = ImageDraw.Draw(im); d.fontmode = "1"
    col = TP if state == "play" else TS
    d.text((12, 168), trunc(d, title, F_NAME, W-24), font=F_NAME, fill=col)
    d.text((12, 188), trunc(d, artist, F_R10, W-24), font=F_R10, fill=TS)
    by = 215; R = W - 12
    if muted: d.text((12, by-4), "MUTED", font=F_LBL, fill=WARN); bx = 52
    else: glyph(d, 12, by-3, col, state); bx = 26
    d.rectangle([bx, by, R, by+1], fill=DIV)
    d.rectangle([bx, by, bx+int((R-bx)*prog), by+1], fill=TP if state == "play" else TS)
    d.text((bx, by+6), "1:23", font=F_R8, fill=TS)
    d.text((R-tw(d, "-2:52", F_R8), by+6), "-2:52", font=F_R8, fill=TS)
    return im, d

LOUD = dict(l=(25, 28), r=(23, 27))     # (lit, hold) per channel
QUIET = dict(l=(14, 17), r=(12, 16))
CLIP = dict(l=(31, 32), r=(29, 32))

# Option A: stereo segmented rule at the band top. Band moves up 10 rows when on.
A_BAND = 146; A_L = 155; A_R = 159; A_H = 3
def opt_a(W, src, lv=LOUD, state="play", muted=False, **kw):
    im, d = cover(W, src, band=A_BAND, state=state, muted=muted, **kw)
    if state == "play" and not muted:
        hmeter(d, 12, W-13, A_L, A_H, *lv["l"]); hmeter(d, 12, W-13, A_R, A_H, *lv["r"])
    return im

# Option B: vertical stereo columns, Home's shape, at the right edge.
def opt_b(W, src, lv=LOUD, state="play", muted=False, **kw):
    x1 = W - 8; x0 = x1 - 27   # 2 x 10px columns, 4px gap, 3px plate margin
    plate = (x0, 8, x1, 146)
    live = state == "play" and not muted
    im, d = cover(W, src, plate=plate if live else None, state=state, muted=muted, **kw)
    if live:
        vmeter(d, x0+3, 10, 12, 142, *lv["l"]); vmeter(d, x0+17, 10, 12, 142, *lv["r"])
    return im

# Option C: mono "horizon" line from the centre outward, no zones.
C_BAND = 148; C_Y = 157
def opt_c(W, src, lv=LOUD, state="play", muted=False, **kw):
    im, d = cover(W, src, band=C_BAND, state=state, muted=muted, **kw)
    if state == "play" and not muted:
        lit = max(lv["l"][0], lv["r"][0]); hold = max(lv["l"][1], lv["r"][1])
        half = (W//2 - 12); cx = W//2
        hw = round(half*lit/NSEG); hh = round(half*hold/NSEG)
        d.rectangle([cx-hw, C_Y, cx+hw-1, C_Y+1], fill=TP)
        d.rectangle([cx-half, C_Y, cx-hw-1, C_Y+1], fill=DIV)
        d.rectangle([cx+hw, C_Y, cx+half-1, C_Y+1], fill=DIV)
        for xx in (cx-hh, cx+hh-2):
            d.rectangle([xx, C_Y-1, xx+1, C_Y+2], fill=ERR if hold >= NSEG else BRB)
    return im

def save(im, name): im.resize((im.width*3, im.height*3), Image.NEAREST).save(f"{OUT}/{name}.png")

def damage_sheet():
    """Rows each option re-blits per meter frame (full-width row bands)."""
    W = 320; tiles = []
    for name, fn, rows in (("A rule", opt_a, (A_L, A_R+A_H-1)), ("B columns", opt_b, (12, 142)), ("C horizon", opt_c, (C_Y-1, C_Y+2))):
        im = fn(W, art_dark); a = np.asarray(im).astype(float)
        y0, y1 = rows
        a[y0:y1+1] = a[y0:y1+1]*0.45 + np.array([255, 40, 40])*0.55
        t = Image.fromarray(a.astype(np.uint8)); d = ImageDraw.Draw(t)
        d.rectangle([0, 0, 150, 13], fill=(0, 0, 0)); d.text((3, 1), f"{name}: {y1-y0+1} rows", font=F_LBL, fill=(255, 255, 255))
        tiles.append(t)
    sheet = Image.new("RGB", (W*3 + 16, 240), (40, 40, 40))
    for i, t in enumerate(tiles): sheet.paste(t, (i*(W+8), 0))
    return sheet

for W, suf in ((320, "320x240"), (240, "240")):
    save(opt_a(W, art_dark), f"viz-A-rule-{suf}")
    save(opt_a(W, art_light, lv=QUIET), f"viz-A-rule-light-{suf}")
    save(opt_b(W, art_dark), f"viz-B-columns-{suf}")
    save(opt_b(W, art_light, lv=QUIET), f"viz-B-columns-light-{suf}")
    save(opt_c(W, art_dark), f"viz-C-horizon-{suf}")
    save(opt_c(W, art_light, lv=QUIET), f"viz-C-horizon-light-{suf}")
save(opt_a(320, art_dark, lv=CLIP), "viz-A-rule-clip-320x240")
save(opt_a(320, art_dark, state="pause", title="Bohemian Rhapsody - Remastered 2011", artist="Queen", prog=0.71), "viz-A-rule-paused-320x240")
save(opt_a(240, art_dark, muted=True), "viz-A-rule-muted-240")
save(cover(320, art_dark)[0], "viz-0-today-320x240")
damage_sheet().save(f"{OUT}/viz-damage-rows-320x240.png")
