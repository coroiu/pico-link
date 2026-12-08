#!/usr/bin/env python3
"""Design-language mockups (bead pico-link-pvly). Renders every mock as a real
pixel buffer at panel resolution, the way the panel could show it:

- text and icons are 4-bit coverage masks (what a baked A4 glyph atlas holds),
  blended in sRGB space and stored at RGB565, as a UI layer would;
- backdrops (blurred cover field, art, soft panels, scrims) are computed at
  source precision and ordered-dithered to the panel depth: 18-bit on the
  320x240 custom board, RGB565 on the 240x240 Pimoroni face.

Usage: design_language_mock.py OUTDIR FONTDIR [REPO]
FONTDIR holds the OFL fonts named in FONTS below (google/fonts, ofl/...).
REPO (optional) is the checkout whose committed 3x fixtures become today_*.png.
"""
import os, sys
import numpy as np
from PIL import Image, ImageDraw, ImageFont

OUT, FD = sys.argv[1], sys.argv[2]
REPO = sys.argv[3] if len(sys.argv) > 3 else None
os.makedirs(OUT, exist_ok=True)

FONTS = dict(geist="geist-Geist[wght].ttf", gmono="geistmono-GeistMono[wght].ttf",
             iserif="instrumentserif-InstrumentSerif-Regular.ttf", iserif_i="instrumentserif-InstrumentSerif-Italic.ttf",
             isans="instrumentsans-InstrumentSans[wdth,wght].ttf",
             bc5="barlowcondensed-BarlowCondensed-Medium.ttf", bc6="barlowcondensed-BarlowCondensed-SemiBold.ttf",
             plex="ibmplexmono-IBMPlexMono-Regular.ttf", plex5="ibmplexmono-IBMPlexMono-Medium.ttf")
_fc = {}
def F(name, size, w=None):
    k = (name, size, w)
    if k not in _fc:
        f = ImageFont.truetype(os.path.join(FD, FONTS[name]), size)
        if w is not None:
            ax = f.get_variation_axes()
            f.set_variation_by_axes([w if "eight" in str(a["name"]) else a["default"] for a in ax])
        _fc[k] = f
    return _fc[k]

BAYER = np.array([[0, 32, 8, 40, 2, 34, 10, 42], [48, 16, 56, 24, 50, 18, 58, 26], [12, 44, 4, 36, 14, 46, 6, 38],
                  [60, 28, 52, 20, 62, 30, 54, 22], [3, 35, 11, 43, 1, 33, 9, 41], [51, 19, 59, 27, 49, 17, 57, 25],
                  [15, 47, 7, 39, 13, 45, 5, 37], [63, 31, 55, 23, 61, 29, 53, 21]]) / 64.0

def lin(c): c = np.asarray(c, float) / 255; return np.where(c <= .04045, c / 12.92, ((c + .055) / 1.055) ** 2.4)
def unlin(l): l = np.clip(l, 0, 1); return np.where(l <= .0031308, l * 12.92, 1.055 * l ** (1 / 2.4) - .055) * 255
def lum(c): l = lin(c); return .2126 * l[..., 0] + .7152 * l[..., 1] + .0722 * l[..., 2]

class Cv:
    """A panel-sized canvas. Draw the backdrop, seal(), then draw the UI layer."""
    def __init__(s, W, H=240, bg=(0, 0, 0)):
        s.W, s.H = W, H
        s.a = np.empty((H, W, 3), float); s.a[:] = bg
        s.ui = np.zeros((H, W), bool); s.sealed = False
        s.bits = (6, 6, 6) if W == 320 else (5, 6, 5)
    def seal(s):
        th = np.tile(BAYER, (s.H // 8 + 1, s.W // 8 + 1))[:s.H, :s.W]
        for ch, b in enumerate(s.bits):
            n = (1 << b) - 1
            s.a[..., ch] = np.clip(np.floor(s.a[..., ch] / 255 * n + th), 0, n) * 255 / n
        s.sealed = True
    def _blend(s, cov, col, a=1.0):
        al = np.round(np.clip(cov, 0, 1) * 15) / 15 * a
        s.a = s.a * (1 - al[..., None]) + np.asarray(col, float) * al[..., None]
        if s.sealed: s.ui |= al > 0
    def _mask(s, fn):
        m = Image.new("L", (s.W * 4, s.H * 4)); fn(ImageDraw.Draw(m))
        return np.asarray(m.resize((s.W, s.H), Image.BOX), float) / 255
    def rect(s, x, y, w, h, col, a=1.0):
        cov = np.zeros((s.H, s.W)); cov[max(0, int(y)):int(y + h), max(0, int(x)):int(x + w)] = 1; s._blend(cov, col, a)
    def rrect(s, x, y, w, h, r, col, a=1.0):
        s._blend(s._mask(lambda d: d.rounded_rectangle([x * 4, y * 4, (x + w) * 4 - 1, (y + h) * 4 - 1], r * 4, fill=255)), col, a)
    def ring(s, x, y, w, h, r, col, a=1.0, wd=1):
        def fn(d):
            d.rounded_rectangle([x * 4, y * 4, (x + w) * 4 - 1, (y + h) * 4 - 1], r * 4, fill=255)
            d.rounded_rectangle([(x + wd) * 4, (y + wd) * 4, (x + w - wd) * 4 - 1, (y + h - wd) * 4 - 1], max(0, r - wd) * 4, fill=0)
        s._blend(s._mask(fn), col, a)
    def circle(s, cx, cy, r, col, a=1.0):
        s._blend(s._mask(lambda d: d.ellipse([(cx - r) * 4, (cy - r) * 4, (cx + r) * 4, (cy + r) * 4], fill=255)), col, a)
    def poly(s, pts, col, a=1.0):
        s._blend(s._mask(lambda d: d.polygon([(px * 4, py * 4) for px, py in pts], fill=255)), col, a)
    def line(s, pts, wd, col, a=1.0):
        s._blend(s._mask(lambda d: d.line([(px * 4, py * 4) for px, py in pts], width=round(wd * 4), fill=255, joint="curve")), col, a)
    def vgrad(s, y0, y1, col, a0, a1, x0=0, x1=None):
        x1 = s.W if x1 is None else x1
        al = np.zeros((s.H, s.W)); al[y0:y1, x0:x1] = np.linspace(a0, a1, y1 - y0)[:, None]
        s.a = s.a * (1 - al[..., None]) + np.asarray(col, float) * al[..., None]
    def text(s, x, y, t, f, col, a=1.0, anchor="ls", track=0.0):
        m = Image.new("L", (s.W, s.H)); d = ImageDraw.Draw(m)
        if track:
            w = sum(f.getlength(ch) for ch in t) + track * (len(t) - 1)
            cx = x - (w if anchor[0] == "r" else w / 2 if anchor[0] == "m" else 0)
            for ch in t:
                d.text((round(cx), y), ch, font=f, fill=255, anchor="l" + anchor[1]); cx += f.getlength(ch) + track
        else:
            d.text((x, y), t, font=f, fill=255, anchor=anchor); w = f.getlength(t)
        s._blend(np.asarray(m, float) / 255, col, a)
        return w
    def image(s, x, y, arr, r=0):
        h, w = arr.shape[:2]
        cov = s._mask(lambda d: d.rounded_rectangle([x * 4, y * 4, (x + w) * 4 - 1, (y + h) * 4 - 1], r * 4, fill=255))
        full = s.a.copy(); full[y:y + h, x:x + w] = arr
        s.a = s.a * (1 - cov[..., None]) + full * cov[..., None]
    def png(s, name):
        if not s.sealed: s.seal()
        o = s.a.copy()
        for ch, b in enumerate((5, 6, 5)):
            n = (1 << b) - 1
            q = np.round(o[..., ch] / 255 * n) * 255 / n
            o[..., ch] = np.where(s.ui, q, o[..., ch])
        im = Image.fromarray(np.clip(np.round(o), 0, 255).astype(np.uint8)); im.save(os.path.join(OUT, name + ".png")); return im

def ell(f, t, w):
    if f.getlength(t) <= w: return t
    while t and f.getlength(t.rstrip() + "…") > w: t = t[:-1]
    return t.rstrip() + "…"
def wrap(f, t, w, n):
    lines, cur = [], ""
    for word in t.split():
        if cur and f.getlength(cur + " " + word) > w: lines.append(cur); cur = word
        else: cur = (cur + " " + word).strip()
    lines.append(cur)
    if len(lines) > n: lines = lines[:n - 1] + [ell(f, " ".join(lines[n - 1:]), w)]
    return lines

# ---- synthetic covers (no real artwork) -------------------------------------
def _ss(fn, s):
    S = s * 4; yy, xx = np.mgrid[0:S, 0:S] / S
    a = fn(xx, yy)
    return np.asarray(Image.fromarray(np.clip(a, 0, 255).astype(np.uint8)).resize((s, s), Image.LANCZOS), float)
def cover_dusk(s):
    def fn(x, y):
        stops = [(0, (20, 16, 58)), (.34, (96, 30, 110)), (.52, (224, 72, 96)), (.63, (255, 158, 72))]
        a = np.zeros(x.shape + (3,))
        for (p0, c0), (p1, c1) in zip(stops, stops[1:]):
            t = np.clip((y - p0) / (p1 - p0), 0, 1)[..., None]
            a = np.where((y >= p0)[..., None], np.array(c0) * (1 - t) + np.array(c1) * t, a)
        sun = (x - .5) ** 2 + (y - .5) ** 2 < .19 ** 2
        a[sun] = (255, 232, 176)
        water = y > .63
        d = (y - .63) / .37
        w = np.array((14, 26, 54)) * (1 - d[..., None]) + np.array((6, 10, 24)) * d[..., None]
        glint = (np.abs(x - .5) < .2 * (1 - d * .7)) & ((np.floor(d * 14) % 2) == 0)
        w[glint] = np.array((255, 170, 110)) * (1 - d[glint][..., None] * .7) + np.array((14, 26, 54)) * d[glint][..., None] * .7
        a[water] = w[water]
        return a
    return _ss(fn, s)
def cover_kiln(s):
    def fn(x, y):
        a = np.empty(x.shape + (3,)); a[:] = (188, 78, 44)
        a[(x - .62) ** 2 + (y - .40) ** 2 < .30 ** 2] = (240, 222, 190)
        a[(x - .34) ** 2 + (y - .66) ** 2 < .21 ** 2] = (44, 26, 34)
        return a
    return _ss(fn, s)
def cover_paper(s):
    def fn(x, y):
        a = np.empty(x.shape + (3,)); a[:] = (230, 226, 214)
        for i, (x0, x1) in enumerate([(.08, .78), (.08, .52), (.08, .66)]):
            a[(np.abs(y - (.16 + .1 * i)) < .03) & (x > x0) & (x < x1)] = (22, 22, 26)
        a[(x - .74) ** 2 + (y - .72) ** 2 < .15 ** 2] = (214, 52, 40)
        return a
    return _ss(fn, s)
def cover_house(s):
    def fn(x, y):
        a = np.empty(x.shape + (3,))
        for ch, (c00, c10, c01, c11) in enumerate(zip((70, 64, 120), (40, 64, 104), (92, 58, 92), (128, 92, 72))):
            a[..., ch] = (c00 * (1 - x) + c10 * x) * (1 - y) + (c01 * (1 - x) + c11 * x) * y
        return a
    return _ss(fn, s)
_cov = {}
def cover(name, s):
    if (name, s) not in _cov: _cov[(name, s)] = dict(dusk=cover_dusk, kiln=cover_kiln, paper=cover_paper, house=cover_house)[name](s)
    return _cov[(name, s)]

def field(name, W, H, lmax=.035):
    """The blurred cover field: 10x10 block means, tent blur, bilinear cover-fill, capped luminance."""
    a = np.asarray(Image.fromarray(cover(name, 160).astype(np.uint8)).resize((10, 10), Image.BOX), float)
    for _ in range(2):
        p = np.pad(a, ((1, 1), (1, 1), (0, 0)), mode="edge")
        a = (p[:-2, 1:-1] + 2 * p[1:-1, 1:-1] + p[2:, 1:-1]) / 4
        p = np.pad(a, ((1, 1), (1, 1), (0, 0)), mode="edge")
        a = (p[1:-1, :-2] + 2 * p[1:-1, 1:-1] + p[1:-1, 2:]) / 4
    S = max(W, H)
    up = np.stack([np.asarray(Image.fromarray(a[..., c].astype(np.float32)).resize((S, S), Image.BILINEAR)) for c in range(3)], -1)
    up = up[(S - H) // 2:(S - H) // 2 + H, (S - W) // 2:(S - W) // 2 + W]
    l = lin(up); k = min(1.0, lmax / lum(up).max())
    return unlin(l * k)
def accent(name):
    """One accent per cover: its mean hue, lifted until it reads on the dark field."""
    import colorsys
    m = cover(name, 160).reshape(-1, 3)
    sat = m.max(1) - m.min(1); m = m[sat >= np.percentile(sat, 70)].mean(0) / 255
    h, s_, v = colorsys.rgb_to_hsv(*m)
    return tuple(round(c * 255) for c in colorsys.hsv_to_rgb(h, min(.58, max(.35, s_)), 1.0))

TRACK = ("Everything In Its Right Place", "Radiohead")
SLOT_Y = (44, 100, 156, 212)     # centres of the four button slots, unchanged from today's rail
RAIL = 34

# ---- shared icons -----------------------------------------------------------
def bt_rune(c, x, y, h, col, a=1.0):
    w = h * .3; cx = x + w
    c.line([(cx - w, y + h * .27), (cx + w, y + h * .73), (cx, y + h), (cx, y), (cx + w, y + h * .27), (cx - w, y + h * .73)], 1.25, col, a)
def play(c, x, y, s, col, a=1.0): c.poly([(x, y), (x + s * .9, y + s / 2), (x, y + s)], col, a)
def pause(c, x, y, s, col, a=1.0): c.rect(x, y, round(s * .3), s, col, a); c.rect(x + round(s * .55), y, round(s * .3), s, col, a)
def chev(c, x, y, s, col, a=1.0, left=False):
    k = -1 if left else 1
    c.line([(x, y), (x + k * s * .5, y + s / 2), (x, y + s)], 1.3, col, a)
def bars(c, x, y, level, col, off_a=.22):
    for i in range(4):
        h = 4 + i * 3; c.rect(x + i * 5, y + 13 - h, 3, h, col, 1.0 if i < level else off_a)
def battery(c, x, y, pct, col, a=.8):
    c.ring(x, y, 19, 10, 2.5, col, a); c.rect(x + 19, y + 3, 2, 4, col, a); c.rrect(x + 2, y + 2, max(2, round(15 * pct / 100)), 6, 1, col, a)

# =============================================================================
# Direction A: FIELD. The cover lights the room.
# =============================================================================
A_T = (244, 241, 234); A_WARN = (255, 186, 64); A_ERR = (255, 96, 84); A_OK = (110, 222, 150); A_HOUSE = (172, 160, 255)
def Ag(sz, w=500): return F("geist", sz, w)
def Am(sz, w=500): return F("gmono", sz, w)

def a_base(W, art=None):
    c = Cv(W); c.a[:] = field(art or "house", W, 240, .035 if art else .02)
    return c, (accent(art) if art else A_HOUSE)
def a_rail(c, labels):
    for k, cy in zip("ABXY", SLOT_Y):
        lab = labels.get(k); x = c.W - RAIL
        if lab:
            c.ring(x + 8, cy - 15, 18, 18, 6, A_T, .42); c.text(x + 17, cy - 6, k, Ag(11, 600), A_T, .95, anchor="mm")
            c.text(x + 17, cy + 16, lab, Ag(10, 500), A_T, .6, anchor="ms")
        else:
            c.circle(x + 17, cy - 6, 1.5, A_T, .2)
def a_meter(c, x, y, nseg, pitch, lit, hold, acc):
    for row, (lv, hd) in enumerate(zip(lit, hold)):
        for i in range(nseg):
            col, a = (A_ERR, 1) if i >= nseg - 3 else (A_WARN, 1) if i >= nseg - 9 else (A_T, .92)
            if i == hd: col, a = A_T, 1
            elif i >= lv: col, a = A_T, .13
            c.rect(x + i * pitch, y + row * 6, pitch - 2 if pitch > 5 else pitch - 1, 3, col, a)
def a_title(c, title, crumb=None, right=None, acc=A_T):
    x = 14
    if crumb:
        chev(c, x + 4, 8, 9, A_T, .5, left=True); x += 10
        x += c.text(x, 17, crumb, Ag(13, 500), A_T, .5) + 6
        c.text(x, 17, "/", Ag(13, 500), A_T, .3); x += 10
    c.text(x, 17, title, Ag(13, 600), A_T)
    if right: c.text(c.W - RAIL - 12, 17, right, Ag(11, 500), A_T, .5, anchor="rs")

def a_status(c, acc, name, vol=62, batt=70, linked=True):
    bt_rune(c, 14, 6, 13, acc if linked else A_T, 1 if linked else .4)
    c.text(30, 17, name, Ag(13, 500), A_T, .82 if linked else .5)
    x = c.W - RAIL - 12
    if vol is not None:
        x -= c.text(x, 17, str(vol), Ag(13, 600), A_T, .9, anchor="rs") + 4
        if c.W == 320: x -= c.text(x, 17, "VOL", Ag(9, 600), A_T, .45, anchor="rs", track=.8)
        x -= 10
    if batt is not None and linked: battery(c, x - 21, 7, batt, A_T, .6)

def a_home(W=320, v="playing", name=None):
    art = "dusk" if v in ("playing", "volume", "paused") else None
    c, acc = a_base(W, art); CW = W - RAIL; big = W == 320
    card = v in ("playing", "volume", "paused")
    if card:
        c.rrect(8, 140, CW - 16, 90, 10, A_T, .065); c.ring(8, 140, CW - 16, 90, 10, A_T, .09)
        ts = 66 if big else 0
        if big: c.image(20, 152, cover(art, ts), r=5)
    if v == "fault": c.rrect(8, 150, CW - 16, 80, 10, A_ERR, .07)
    c.seal()
    if v == "nolink":
        a_status(c, acc, "No headphones", vol=None, linked=False)
        c.text(14, 50, "NOT CONNECTED", Ag(11, 600), A_T, .5, track=1.2)
        c.text(13, 86, "Pair headphones", Ag(26 if big else 22, 600), A_T)
        for i, l in enumerate(wrap(Ag(13), "Press A to pick a saved pair, or to put a new one in pairing mode.", CW - 40, 3)):
            c.text(14, 110 + i * 18, l, Ag(13), A_T, .6)
        a_rail(c, dict(A="devs", Y="menu")); return c.png(name)
    a_status(c, acc, "WH-1000XM5", vol=None if v == "volume" else (0 if v == "muted" else 62))
    if v == "volume":
        c.text(14, 50, "VOLUME", Ag(11, 600), acc, track=1.2)
        w = c.text(12, 98, "62", Ag(50, 600), A_T); c.text(16 + w, 98, "%", Ag(20, 500), A_T, .5)
        c.rrect(14, 114, CW - 28, 6, 3, A_T, .14); c.rrect(14, 114, round((CW - 28) * .62), 6, 3, A_T)
    else:
        muted = v == "muted"
        c.text(14, 50, "MUTED ON THE COMPUTER" if muted else "LDAC", Ag(11, 600), A_WARN if muted else acc, track=1.2)
        if not muted:
            x = 14 + sum(Ag(11, 600).getlength(ch) + 1.2 for ch in "LDAC") + 8
            c.text(x, 50, "ADAPTIVE", Ag(11, 500), A_T, .4, track=1.2)
        w = c.text(12, 98, "990", Ag(50, 600), A_T, .35 if muted else 1); c.text(18 + w, 98, "kbps", Ag(15, 500), A_T, .3 if muted else .55)
        n, p = (32, 8) if big else (32, 5)
        if muted: c.text(14, 120, "Unmute on the computer to hear audio.", Ag(12), A_WARN, .9) if big else c.text(14, 120, "Unmute on the computer.", Ag(12), A_WARN, .9)
        elif v == "paused": a_meter(c, 14, 114, n, p, (0, 0), (-1, -1), acc)
        else: a_meter(c, 14, 114, n, p, (25, 22), (27, 25), acc)
    if card:
        tx = 20 + ts + 14 if big else 20; tw = CW - 20 - tx
        c.text(tx, 171, ell(Ag(15, 600), TRACK[0], tw), Ag(15, 600), A_T)
        c.text(tx, 189, TRACK[1], Ag(13), A_T, .62)
        c.rrect(tx, 201, tw, 3, 1.5, A_T, .16); c.rrect(tx, 201, round(tw * .33), 3, 1.5, A_T)
        (pause if v == "paused" else play)(c, tx, 211, 8, A_T, .8)
        c.text(tx + 13, 219, "1:23", Am(10), A_T, .6); c.text(tx + tw, 219, "-2:52", Am(10), A_T, .45, anchor="rs")
    if v == "fault":
        for i, (g, t, n_, col) in enumerate([("sq", "Air congested", "3", A_WARN), ("up", "Buffer overflow", "14", A_ERR), ("dn", "Buffer starved", "9", A_ERR)]):
            y = 172 + i * 22
            if g == "sq": c.rect(20, y - 8, 7, 7, col)
            elif g == "up": c.poly([(19, y - 1), (23.5, y - 9), (28, y - 1)], col)
            else: c.poly([(19, y - 9), (28, y - 9), (23.5, y - 1)], col)
            c.text(36, y, t, Ag(13, 500), col); c.text(CW - 20, y, "×" + n_, Am(11), col, .85, anchor="rs")
    a_rail(c, dict(A="devs", Y="menu", X="why?") if v == "fault" else dict(A="devs", Y="menu"))
    return c.png(name)

def a_split(W=320, state="play", art="dusk", name=None):
    c, acc = a_base(W, art)
    s = 164 if W == 320 else 136
    c.image(14, 14, cover(art, s), r=6); c.ring(14, 14, s, s, 6, (255, 255, 255), .10)
    c.seal()
    if state == "play": a_meter(c, 14, s + 22, 32, 5, (25, 22), (27, 25), acc) if W == 320 else a_meter(c, 14, s + 22, 27, 5, (21, 19), (23, 21), acc)
    if W == 320:
        x = s + 30; w = W - 14 - x
        f = Ag(19, 600); ls = wrap(f, TRACK[0], w, 3)
        for i, l in enumerate(ls): c.text(x, 34 + i * 23, l, f, A_T)
        c.text(x, 34 + len(ls) * 23, ell(Ag(14), TRACK[1], w), Ag(14), A_T, .62)
        c.ring(x, s - 6, 62, 19, 9.5, A_T, .35); c.text(x + 31, s + 7, "LDAC 990", Ag(10, 600), A_T, .8, anchor="ms", track=.4)
        py = 212
    else:
        c.text(14, s + 50, ell(Ag(16, 600), TRACK[0], W - 28), Ag(16, 600), A_T); c.text(14, s + 67, TRACK[1], Ag(13), A_T, .62)
        x = s + 26; c.text(x, 30, "LDAC", Ag(11, 600), acc, track=1.2); c.text(x, 58, "990", Ag(24, 600), A_T); c.text(x, 72, "kbps", Ag(11), A_T, .5)
        py = 222
    c.rrect(14, py, W - 28, 3, 1.5, A_T, .16); c.rrect(14, py, round((W - 28) * .33), 3, 1.5, A_T)
    if W == 320:
        (play if state == "play" else pause)(c, 14, py + 10, 8, A_T, .8)
        c.text(27, py + 18, "1:23", Am(10), A_T, .6); c.text(W - 14, py + 18, "-2:52", Am(10), A_T, .45, anchor="rs")
    return c.png(name)

def a_cover(W=320, art="dusk", name=None):
    c, acc = a_base(W, art)
    c.image((W - 240) // 2, 0, cover(art, 240))
    c.vgrad(118, 240, (6, 6, 8), 0, .93)
    c.seal()
    c.text(16, 196, ell(Ag(20, 600), TRACK[0], W - 32), Ag(20, 600), A_T); c.text(16, 215, TRACK[1], Ag(14), A_T, .68)
    c.rrect(16, 226, W - 32, 3, 1.5, A_T, .2); c.rrect(16, 226, round((W - 32) * .33), 3, 1.5, A_T)
    return c.png(name)

def a_list(W, title, rows, sel, rail, crumb=None, right=None, pitch=29, foot=None, art=None, name=None, scroll=None):
    """rows: (label, value, kind) with kind in None|'edit'|'nav'|'danger'|'off'; or (label, sub, extra) when pitch >= 38."""
    c, acc = a_base(W, art); CW = W - RAIL; y0 = 30; tall = pitch >= 38
    c.rrect(8, y0 + sel * pitch, CW - 16, pitch - 2, 8, A_T, .11)
    c.seal(); a_title(c, title, crumb, right)
    for i, (lab, val, kind) in enumerate(rows):
        y = y0 + i * pitch; on = i == sel; dim = kind == "off"
        col = A_ERR if kind == "danger" else A_T
        if tall:
            dot = val in ("Connected",)
            c.text(20, y + 18, lab, Ag(15, 600 if on else 500), col, 1 if on else .86)
            if val:
                sx = 20
                if dot: c.circle(23, y + 28, 2.5, A_OK); sx = 31
                c.text(sx, y + 32, val, Ag(11), A_OK if dot else A_T, .95 if dot else .5)
            if isinstance(kind, int): bars(c, CW - 40, y + 12, kind, A_T)
            elif kind == "nav" and on: chev(c, CW - 22, y + 14, 9, A_T, .6)
        else:
            c.text(20, y + 19, lab, Ag(14, 500), col, .35 if dim else (1 if on else .8))
            vx = CW - 18
            if kind == "edit" and on:
                chev(c, vx - 3, y + 10, 8, acc); vx -= 11
                vw = c.text(vx, y + 19, val, Ag(14, 500), A_T, anchor="rs")
                chev(c, vx - vw - 5, y + 10, 8, acc, left=True)
            elif kind == "nav":
                chev(c, vx - 4, y + 10, 8, A_T, .6 if on else .3)
                if val: c.text(vx - 12, y + 19, val, Ag(14), A_T, .55, anchor="rs")
            elif val: c.text(vx, y + 19, val, Ag(14), A_T, .3 if dim else (.95 if on else .55), anchor="rs")
    if scroll:
        c.rrect(CW - 5, y0, 2, 204, 1, A_T, .1); c.rrect(CW - 5, y0 + scroll[0], 2, scroll[1], 1, A_T, .45)
    if foot: c.text(20, 230, foot, Ag(11), A_T, .45)
    a_rail(c, rail); return c.png(name)

NP_ROWS = [("Home row", "On", "edit"), ("Idle view", "30 sec", "edit"), ("View style", "Cover", "edit"), ("View brightness", "30%", "edit"),
           ("Album art", "On", "edit"), ("Level meter", "Off", "edit"), ("Status bar", "Off", "edit")]
def a_settings(W=320, name=None):
    return a_list(W, "Now playing", NP_ROWS, 2, dict(A="edit", B="back"), crumb="Settings", scroll=(0, 150), name=name)
def a_pair(W=320, name=None):
    rows = [("WH-1000XM5", "Headphones", 4), ("Pixel Buds Pro", "Earbuds", 3), ("QC45", "Headphones", 2), ("Flip 6", "Speaker", 1)]
    return a_list(W, "Pair headphones", rows, 0, dict(A="pair", B="back"), right="Scanning…", pitch=42, foot="4 found" if W < 320 else "4 found  \u00b7  hold the pairing button if yours is missing", name=name)
def a_devices(W=320, name=None):
    rows = [("WH-1000XM5", "Connected", "nav"), ("Pixel Buds Pro", "Saved", "nav"), ("Desk Cans", "Needs pairing", "nav"), ("Pair new headphones", "", "nav")]
    return a_list(W, "Headphones", rows, 0, dict(A="open", B="back", X="forget"), pitch=42, art="dusk", name=name)
def a_menu(W=320, name=None):
    rows = [("Headphones", "WH-1000XM5", "nav"), ("Effects", "Meetings", "nav"), ("Settings", "", "nav")]
    return a_list(W, "Pico Link", rows, 0, dict(A="open", B="back"), pitch=34, name=name)
def a_device(W=320, name=None):
    rows = [("Codec", "LDAC", "edit"), ("Quality", "Adaptive", "edit"), ("Effect", "Meetings", "nav"), ("Address", "94:DB:56:54:7C:F2", "off"),
            ("Disconnect", "", None), ("Forget", "", "danger")]
    return a_list(W, "WH-1000XM5", rows, 1, dict(A="edit", B="back"), crumb="Headphones", name=name)
def a_effect(W=320, name=None):
    rows = [("Crossfeed", "Medium", "edit"), ("Band", "1 · low shelf", "edit"), ("Frequency", "100 Hz", "edit"), ("Gain", "0 dB", "edit"),
            ("Q", "0.71", "edit"), ("Mic boost", "+6 dB", "edit"), ("Name", "Meetings", "nav")]
    return a_list(W, "Meetings", rows, 0, dict(A="edit", B="back", X="off"), crumb="Effects", scroll=(0, 150), name=name)

def a_connect(W=320, step=2, fail=False, name=None):
    c, acc = a_base(W); CW = W - RAIL
    c.seal(); a_title(c, "Pair headphones")
    c.text(CW / 2, 82, "WH-1000XM5", Ag(22, 600), A_T, anchor="ms")
    steps = ["Link", "Pair", "Audio", "Codec"]; x0, x1 = 34, CW - 34; seg = (x1 - x0 - 3 * 6) / 4
    for i, s_ in enumerate(steps):
        x = x0 + i * (seg + 6); done = i < step; cur = i == step
        col = (A_ERR if fail else acc) if cur else A_T
        c.rrect(round(x), 112, round(seg), 4, 2, col, 1 if (done or cur) else .16)
        c.text(x + seg / 2, 134, s_, Ag(11, 600 if cur else 500), col, 1 if cur else (.7 if done else .35), anchor="ms")
    if fail:
        c.text(CW / 2, 172, "The headphones refused the audio link.", Ag(13), A_T, .85, anchor="ms")
        c.text(CW / 2, 190, "Put them back in pairing mode and try again.", Ag(12), A_T, .55, anchor="ms")
        a_rail(c, dict(X="retry", B="back"))
    else:
        c.text(CW / 2, 172, "Setting up audio…", Ag(13), A_T, .7, anchor="ms")
        a_rail(c, dict(B="cancel"))
    return c.png(name)

def a_confirm(W=320, name=None):
    c, acc = a_base(W); CW = W - RAIL
    c.rrect(18, 52, CW - 36, 140, 12, A_T, .08); c.ring(18, 52, CW - 36, 140, 12, A_T, .1)
    c.rrect(34, 148, (CW - 68 - 8) // 2, 30, 8, A_T, .10)
    c.rrect(34 + (CW - 68 - 8) // 2 + 8, 148, (CW - 68 - 8) // 2, 30, 8, A_ERR, .9)
    c.seal(); a_title(c, "WH-1000XM5", "Headphones")
    c.text(CW / 2, 86, "Forget WH-1000XM5?", Ag(17, 600), A_T, anchor="ms")
    c.text(CW / 2, 108, "Its pairing is removed. Its effect", Ag(12), A_T, .6, anchor="ms")
    c.text(CW / 2, 124, "and settings are kept.", Ag(12), A_T, .6, anchor="ms")
    bw = (CW - 68 - 8) // 2
    c.text(34 + bw / 2, 168, "Keep", Ag(13, 600), A_T, .9, anchor="ms")
    c.text(34 + bw + 8 + bw / 2, 168, "Forget", Ag(13, 600), (30, 8, 8), anchor="ms")
    a_rail(c, dict(A="forget", B="keep")); return c.png(name)

# =============================================================================
# Direction B: FACEPLATE. Serif names, hairlines, one brass accent, flat colour.
# =============================================================================
B_BG = (16, 12, 8); B_T = (238, 230, 214); B_ACC = (206, 166, 92)
def Bs(sz, w=500): return F("isans", sz, w)
def b_rail(c, labels):
    x = c.W - RAIL; c.rect(x, 12, 1, 216, B_T, .16)
    for k, cy in zip("ABXY", SLOT_Y):
        lab = labels.get(k)
        c.text(x + 18, cy + 1, k, F("iserif_i", 19), B_T, .95 if lab else .18, anchor="ms")
        if lab: c.text(x + 18, cy + 14, lab.upper(), Bs(8, 600), B_T, .55, anchor="ms", track=.7)
def b_label(c, x, y, t, col=B_ACC, a=1, anchor="ls"): return c.text(x, y, t, Bs(9, 600), col, a, anchor=anchor, track=1.5)
def b_home(W=320, vol=False, name=None):
    c = Cv(W, bg=B_BG); c.seal(); CW = W - RAIL
    b_label(c, 16, 22, "CONNECTED"); b_label(c, CW - 14, 22, "LDAC  990 KBPS", B_T, .6, anchor="rs")
    c.rect(16, 31, CW - 30, 1, B_T, .18)
    if vol:
        b_label(c, 16, 54, "VOLUME"); c.text(14, 132, "62", F("iserif", 96), B_T)
        c.rect(16, 150, CW - 30, 1, B_T, .2); c.rect(16, 149, round((CW - 30) * .62), 3, B_ACC)
        c.text(16, 180, "WH-1000XM5", F("iserif_i", 20), B_T, .6)
        b_rail(c, dict(A="devs", Y="menu")); return c.png(name)
    c.text(15, 70, "WH-1000XM5", F("iserif", 36), B_T)
    for r, (lv, hd) in enumerate([(.78, .86), (.70, .80)]):
        y = 90 + r * 7; w = CW - 30
        c.rect(16, y, w, 1, B_T, .16); c.rect(16, y - 1, round(w * lv), 3, B_T, .9); c.rect(16 + round(w * hd), y - 2, 2, 5, B_ACC)
    b_label(c, 16, 118, "OUT", B_T, .45); b_label(c, CW - 14, 118, "VOL 62", B_T, .6, anchor="rs")
    c.rect(16, 132, CW - 30, 1, B_T, .18)
    b_label(c, 16, 152, "NOW PLAYING")
    c.text(15, 180, ell(F("iserif_i", 24), TRACK[0], CW - 30), F("iserif_i", 24), B_T)
    c.text(16, 198, TRACK[1], Bs(12, 500), B_T, .65)
    c.rect(16, 213, CW - 30, 1, B_T, .2); c.rect(16, 212, round((CW - 30) * .33), 3, B_ACC)
    c.text(16, 230, "1:23", Bs(10, 500), B_T, .55); c.text(CW - 14, 230, "−2:52", Bs(10, 500), B_T, .45, anchor="rs")
    b_rail(c, dict(A="devs", Y="menu")); return c.png(name)
def b_split(W=320, name=None):
    c = Cv(W, bg=B_BG); c.image(22, 22, cover("dusk", 152)); c.seal()
    c.ring(17, 17, 162, 162, 0, B_T, .3)
    x = 196; w = W - 16 - x
    b_label(c, x, 30, "NOW PLAYING")
    f = F("iserif", 27); ls = wrap(f, TRACK[0], w, 3)
    for i, l in enumerate(ls): c.text(x - 1, 60 + i * 28, l, f, B_T)
    c.text(x - 1, 62 + len(ls) * 28, TRACK[1], F("iserif_i", 19), B_T, .7)
    b_label(c, x, 176, "LDAC  990", B_T, .55)
    c.rect(16, 205, W - 32, 1, B_T, .2); c.rect(16, 204, round((W - 32) * .33), 3, B_ACC)
    c.text(16, 226, "1:23", Bs(10, 500), B_T, .55); c.text(W - 16, 226, "−2:52", Bs(10, 500), B_T, .45, anchor="rs")
    return c.png(name)
def b_list(W, title, rows, sel, rail, right=None, pitch=27, name=None):
    c = Cv(W, bg=B_BG); c.seal(); CW = W - RAIL
    c.text(15, 30, title, F("iserif", 25), B_T)
    if right: b_label(c, CW - 14, 28, right, B_T, .5, anchor="rs")
    c.rect(16, 40, CW - 30, 1, B_T, .22); y0 = 42
    for i, (lab, val, extra) in enumerate(rows):
        y = y0 + i * pitch; on = i == sel
        if i: c.rect(16, y, CW - 30, 1, B_T, .08)
        if on: c.circle(20, y + pitch / 2 + 1, 2.5, B_ACC)
        if pitch >= 36:
            c.text(30, y + 22, lab, F("iserif", 21), B_T, 1 if on else .7)
            c.text(30, y + 34, val.upper(), Bs(8, 600), B_T, .45, track=1.2)
            for k in range(4): c.circle(CW - 44 + k * 8, y + pitch / 2, 2, B_ACC if k < extra else B_T, 1 if k < extra else .18)
        else:
            c.text(30, y + 18, lab, Bs(13, 600 if on else 500), B_T, 1 if on else .62)
            c.text(CW - 14, y + 19, val, F("iserif_i", 17), B_T, 1 if on else .6, anchor="rs")
    b_rail(c, rail); return c.png(name)

# =============================================================================
# Direction C: INSTRUMENT. Condensed caps, mono data, black, one signal orange.
# =============================================================================
C_T = (242, 242, 238); C_ACC = (255, 110, 34)
def Cb(sz, w=6): return F("bc6" if w == 6 else "bc5", sz)
def Cm(sz): return F("plex", sz)
def c_rail(c, labels):
    x = c.W - RAIL; c.rect(x, 0, 1, 240, C_T, .28)
    for i, (k, cy) in enumerate(zip("ABXY", SLOT_Y)):
        lab = labels.get(k)
        if i: c.rect(x, 16 + 56 * i, RAIL, 1, C_T, .28)
        c.text(x + 18, cy + 2, k, Cb(20), C_T, 1 if lab else .22, anchor="ms")
        if lab: c.text(x + 18, cy + 15, lab.upper(), Cb(11, 5), C_ACC, anchor="ms", track=.8)
def c_ticks(c, x, y, n, h, lit, hot, pitch=4):
    for i in range(n):
        col, a = (C_ACC, 1) if i >= hot else (C_T, 1)
        if i >= lit: col, a = C_T, .22
        c.rect(x + i * pitch, y, 2, h, col, a)
def c_home(W=320, vol=False, name=None):
    c = Cv(W); c.seal(); CW = W - RAIL
    c.text(12, 16, "WH-1000XM5", Cb(15), C_T, track=.8); c.text(CW - 10, 15, "BT:OK" if vol else "VOL 62", Cm(10), C_T, .7, anchor="rs")
    c.rect(0, 22, CW, 1, C_T, .28)
    if vol:
        w = c.text(8, 134, "62", Cb(132), C_T); c.text(16 + w, 62, "VOLUME", Cb(18), C_ACC, track=1); c.text(16 + w, 84, "PERCENT", Cb(18), C_T, .5, track=1)
        c_ticks(c, 12, 154, 65, 22, 40, 99); c.rect(12 + 40 * 4 - 4, 150, 2, 30, C_ACC)
        for t_, p in [("0", 0), ("50", 32), ("100", 64)]: c.text(12 + p * 4, 196, t_, Cm(9), C_T, .5, anchor="ms" if p else "ls")
        c_rail(c, dict(A="devs", Y="menu")); return c.png(name)
    w = c.text(8, 104, "990", Cb(100), C_T)
    c.text(16 + w, 56, "KBPS", Cb(20), C_ACC, track=1); c.text(16 + w, 80, "LDAC", Cb(20), C_T, track=1); c.text(16 + w, 100, "ADAPTIVE", Cb(12, 5), C_T, .5, track=1)
    for r, (ch, lit) in enumerate([("L", 47), ("R", 43)]):
        y = 118 + r * 13; c.text(12, y + 9, ch, Cm(10), C_T, .6); c_ticks(c, 26, y, 61, 10, lit, 50)
    for t_, i in [("-48", 0), ("-24", 24), ("-12", 40), ("-6", 50), ("0", 60)]: c.text(27 + i * 4, 156, t_, Cm(9), C_T, .5, anchor="ms" if i else "ls")
    c.rect(0, 164, CW, 1, C_T, .28)
    play(c, 12, 176, 10, C_ACC); c.text(28, 187, ell(Cb(18), TRACK[0].upper(), CW - 40), Cb(18), C_T, track=.4)
    c.text(28, 203, TRACK[1].upper(), Cm(10), C_T, .6)
    c.rect(12, 214, CW - 24, 3, C_T, .22); c.rect(12, 214, round((CW - 24) * .33), 3, C_ACC)
    c.text(12, 232, "01:23", Cm(10), C_T, .7); c.text(CW - 12, 232, "-02:52", Cm(10), C_T, .5, anchor="rs")
    c_rail(c, dict(A="devs", Y="menu")); return c.png(name)
def c_split(W=320, name=None):
    c = Cv(W); c.image(0, 0, cover("dusk", 176)); c.seal()
    c.rect(176, 0, 1, 176, C_T, .28); c.rect(0, 176, W, 1, C_T, .28)
    x = 188; w = W - 10 - x
    c.text(x, 20, "NOW PLAYING", Cb(13), C_ACC, track=1.2)
    ls = wrap(Cb(27), TRACK[0].upper(), w, 4)
    for i, l in enumerate(ls): c.text(x, 50 + i * 26, l, Cb(27), C_T)
    c.text(x, 46 + len(ls) * 26, TRACK[1].upper(), Cm(10), C_T, .6)
    c.text(x, 168, "LDAC 990", Cm(11), C_T, .8)
    c_ticks(c, 12, 190, 75, 14, 25, 0)
    c.text(12, 224, "01:23", Cm(11), C_T, .8); c.text(W - 12, 224, "-02:52", Cm(11), C_T, .5, anchor="rs")
    return c.png(name)
def c_list(W, title, rows, sel, rail, right=None, pitch=27, name=None):
    c = Cv(W); c.seal(); CW = W - RAIL
    c.text(12, 16, title.upper(), Cb(15), C_T, track=.8)
    if right: c.text(CW - 10, 15, right, Cm(10), C_ACC if "SCAN" in right else C_T, .9, anchor="rs")
    c.rect(0, 22, CW, 1, C_T, .28); y0 = 24
    for i, (lab, val, extra) in enumerate(rows):
        y = y0 + i * pitch; on = i == sel
        if on: c.rect(0, y, CW, pitch - 1, C_T)
        else: c.rect(0, y + pitch - 1, CW, 1, C_T, .14)
        ink = (0, 0, 0) if on else C_T
        if pitch >= 36:
            c.text(12, y + 20, lab.upper(), Cb(20), ink, track=.4); c.text(12, y + 33, val.upper(), Cm(9), ink, .6)
            for k in range(4): c.rect(CW - 34 + k * 5, y + 26 - (4 + k * 4), 3, 4 + k * 4, ink, 1 if k < extra else .22)
        else:
            c.text(12, y + 19, lab.upper(), Cb(17, 5), ink, 1 if on else .85, track=.6)
            c.text(CW - 12, y + 18, val.upper(), Cm(11), ink, 1 if on else .6, anchor="rs")
    c_rail(c, rail); return c.png(name)

PAIR3 = [("WH-1000XM5", "Headphones", 4), ("Pixel Buds Pro", "Earbuds", 3), ("QC45", "Headphones", 2), ("Flip 6", "Speaker", 1)]

# ---- specimen sheets and bookkeeping ----------------------------------------
def specimen(name):
    c = Cv(320, bg=(11, 12, 14)); c.a[:] = field("house", 320, 240, .02); c.seal()
    y = 14
    for lab, f, t, a, tr in [("HERO 50/600", Ag(50, 600), "990", 1, 0), ("TITLE 20/600", Ag(20, 600), "Everything In Its Right", 1, 0),
                             ("ROW 15/600", Ag(15, 600), "WH-1000XM5  Pixel Buds Pro", 1, 0), ("BODY 14/500", Ag(14, 500), "View brightness  30 sec", .85, 0),
                             ("META 11/500", Ag(11, 500), "Connected · Needs pairing · 4 found", .6, 0),
                             ("LABEL 11/600 +1.2", Ag(11, 600), "LDAC  VOLUME  NOT CONNECTED", 1, 1.2), ("TIME 10 MONO", Am(10), "1:23  -2:52  ×14  94:DB:56", .7, 0)]:
        h = f.size; y += max(h, 12) + 9
        c.text(12, y, t, f, A_HOUSE if "LABEL" in lab else A_T, a, track=tr)
    return c.png(name)

def atlas_bytes(specs):
    """Flash for A4 glyph atlases: ASCII + Latin-1, tight boxes, 4 bpp, 8 B of metrics per glyph."""
    chars = [chr(i) for i in list(range(32, 127)) + list(range(160, 256))] + ["…", "×", "−", "’", "“", "”", "–"]
    tot = {}
    for label, f, subset in specs:
        n = 0
        for ch in (subset or chars):
            b = f.getbbox(ch)
            if b: n += ((b[2] - b[0]) * (b[3] - b[1]) + 1) // 2 + 8
        tot[label] = n
    return tot

def today():
    src = {"home": "home-screenshots/320x240/15_track_playing.png", "home_meter": "home-screenshots/320x240/04_connected_with_out_level.png",
           "home_nolink": "home-screenshots/320x240/01_no_link.png", "home_muted": "home-screenshots/320x240/07_muted_banner_host.png",
           "home_volume": "home-screenshots/320x240/05_volume_62_percent.png", "home_fault": "home-screenshots/320x240/12_connected_with_fault_strip.png",
           "menu": "home-screenshots/320x240/14_menu_face_connected.png", "split": "idle-view-screenshots/320x240/split_meter_666.png",
           "cover": "idle-view-screenshots/320x240/cover_art_666.png", "settings": "idle-view-screenshots/320x240/settings_now_playing.png",
           "devices": "unbonded-screenshots/320x240_01a_devices_mixed_cursor_connected.png", "effect": "micboost-screenshots/320_01_editor_top.png",
           "repair": "unbonded-screenshots/320x240_02_repair_prompt.png", "connecting": "unbonded-screenshots/320x240_03_repair_connecting.png",
           "failed": "unbonded-screenshots/320x240_06_repair_fail_rejected.png", "forget": "unbonded-screenshots/320x240_08_forget_picker_with_keyless.png",
           "home_240": "home-screenshots/15_track_playing.png", "split_240": "idle-view-screenshots/split_meter.png",
           "scan_240": "wizard-screenshots/02_scanning_late_name_and_nameless.png", "devpage_240": "fixtures/device-page-effect/01_connected_ldac.png",
           "confirm_240": "fixtures/devices/06_forget_confirm.png"}
    for k, p in src.items():
        p = os.path.join(REPO, p)
        if not os.path.exists(p): print("missing", p); continue
        im = Image.open(p).convert("RGB"); im.resize((im.width // 3, im.height // 3), Image.NEAREST).save(os.path.join(OUT, "today_" + k + ".png"))

if __name__ == "__main__":
    # the three directions on five key screens
    a_home(name="a_home"); a_split(name="a_split"); a_settings(name="a_settings"); a_pair(name="a_pair"); a_home(v="volume", name="a_volume")
    b_home(name="b_home"); b_split(name="b_split"); b_home(vol=True, name="b_volume")
    b_list(320, "Now playing", [(l, v, 0) for l, v, _ in NP_ROWS], 2, dict(A="edit", B="back"), name="b_settings")
    b_list(320, "Pair headphones", PAIR3, 0, dict(A="pair", B="back"), right="SCANNING", pitch=46, name="b_pair")
    c_home(name="c_home"); c_split(name="c_split"); c_home(vol=True, name="c_volume")
    c_list(320, "Now playing", [(l, v, 0) for l, v, _ in NP_ROWS], 2, dict(A="edit", B="back"), right="03/09", name="c_settings")
    c_list(320, "Pair headphones", PAIR3, 0, dict(A="pair", B="back"), right="SCANNING", pitch=44, name="c_pair")
    # direction A carried through
    for v in ("nolink", "muted", "fault", "paused"): a_home(v=v, name="a_home_" + v)
    a_cover(name="a_cover"); a_split(state="pause", art="kiln", name="a_split_kiln"); a_split(art="paper", name="a_split_paper"); a_cover(art="kiln", name="a_cover_kiln")
    a_menu(name="a_menu"); a_devices(name="a_devices"); a_device(name="a_device"); a_effect(name="a_effect")
    a_connect(name="a_connect"); a_connect(step=2, fail=True, name="a_failed"); a_confirm(name="a_confirm")
    a_home(240, name="a_home_240"); a_split(240, name="a_split_240"); a_settings(240, name="a_settings_240"); a_pair(240, name="a_pair_240")
    specimen("a_specimen")
    for k in ("dusk", "kiln", "paper", "house"): print("accent", k, "#%02x%02x%02x" % accent(k))
    digits = list("0123456789%:-. ")
    sizes = atlas_bytes([("geist10m", Am(10), None), ("geist11", Ag(11, 500), None), ("geist11b", Ag(11, 600), None), ("geist13", Ag(13, 500), None),
                         ("geist14", Ag(14, 500), None), ("geist15b", Ag(15, 600), None), ("geist20b", Ag(20, 600), None), ("geist50b digits", Ag(50, 600), digits)])
    print("atlas bytes", sizes, "total", sum(sizes.values()))
    if REPO: today()
