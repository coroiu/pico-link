# Split view: blurred cover field, meter A, status bar (bead pico-link-24wp.26, round 2).
# Uma, 2026-12-08. Usage: python3 split_meter_mock.py <outdir>
#
# The field pipeline here IS the spec (design doc section 2): 10x10 block means of
# the 160 tile, two [1,2,1] tent passes, bilinear onto a 16 px node grid that
# "cover"-fills the panel, brightness cap on node luminance, per-pixel bilinear
# from the nodes, local adaptive scrim under text, ordered 8x8 Bayer dither to the
# panel's bit depth (666, or 565 for the comparison tile).
#
# Geometry: idle_art.rs at 4886d60 plus the round-2 layout table in the doc. Text
# is placed by INK top (cap height), so margins in the PNG are the real margins.
# Fonts are TTF stand-ins for u8g2 helvB12 / helvR10 / helvR08 / helvB10.
import sys, colorsys
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

OUT = sys.argv[1]

def c565(r, g, b): return (round(r*255/31), round(g*255/63), round(b*255/31))
BG = c565(1, 2, 2); DIV = c565(6, 12, 8)
BRB = c565(18, 34, 31); TP = c565(30, 61, 30); TS = c565(20, 40, 23)
WARN = c565(31, 44, 4); ERR = c565(31, 22, 11)
HF = "/System/Library/Fonts/Helvetica.ttc"
def f(sz, b): return ImageFont.truetype(HF, sz, index=1 if b else 0)
F_NAME = f(16, True); F_R10 = f(13, False); F_R8 = f(10, False); F_LBL = f(10, True); F_TB = f(13, True); F_CAP = f(13, True)

def cap_off(fn): return fn.getbbox("H")[1]
def cap_h(fn): b = fn.getbbox("H"); return b[3]-b[1]
def tw(d, t, fn): return d.textlength(t, font=fn)
def text(d, x, top, s, fn, col, align="l"):
    """Draw with the cap top at `top`."""
    w = tw(d, s, fn); x = x - w if align == "r" else x - w/2 if align == "c" else x
    d.text((round(x), top - cap_off(fn)), s, font=fn, fill=col)
    return (round(x), top, round(x+w), top + cap_h(fn) + (3 if fn in (F_NAME, F_R10) else 2))
def trunc(d, t, fn, w):
    if tw(d, t, fn) <= w: return t
    while t and tw(d, t+"...", fn) > w: t = t[:-1]
    return t.rstrip()+"..."
def wrap(d, t, fn, w, n):
    lines, cur = [], ""
    for word in t.split():
        nxt = (cur+" "+word).strip()
        if tw(d, nxt, fn) <= w: cur = nxt
        else: lines.append(cur); cur = word
    lines.append(cur)
    if len(lines) > n: lines = lines[:n]; lines[-1] = trunc(d, lines[-1]+" ...", fn, w)
    return lines

# ------------------------------------------------------------------ colour maths
def lin(c): c = np.asarray(c, float)/255; return np.where(c <= .04045, c/12.92, ((c+.055)/1.055)**2.4)
def lum_arr(a): l = lin(a); return .2126*l[..., 0] + .7152*l[..., 1] + .0722*l[..., 2]
def lum(c): return float(lum_arr(np.asarray(c, float)[None, :])[0])
def contrast_l(lt, lb): a, b = max(lt, lb), min(lt, lb); return (a+.05)/(b+.05)

SCRIM_L = 0.032                      # target under text; dither adds <= ~0.004, so result <= 0.036: TS >= 4.7:1
LEVELS = {"Low": 0.035, "Mid": 0.08, "High": 0.18}   # max field luminance elsewhere

# ------------------------------------------------------------------ art
def grain(a, amt, seed):
    return np.clip(a + np.random.default_rng(seed).normal(0, amt, a.shape), 0, 255)

def art_dark(s):
    y, x = np.mgrid[0:s, 0:s].astype(float); t = y/s
    a = np.zeros((s, s, 3)); a[..., 0] = 14+70*t; a[..., 1] = 16+20*t; a[..., 2] = 48+60*t
    d = np.hypot(x-s*.72, y-s*.24); glow = np.clip(1-d/(s*.45), 0, 1)**2
    a += glow[..., None]*np.array([120, 90, 60]); a[d < s*.09] = (250, 236, 200)
    im = Image.fromarray(grain(a, 6, 1).astype(np.uint8)); dr = ImageDraw.Draw(im)
    r2 = np.random.default_rng(3)
    for _ in range(60):
        sx, sy = r2.integers(0, s, 2)
        if sy < s*.5: dr.point((int(sx), int(sy)), fill=(220, 220, 255))
    xx = 0
    while xx < s:
        bw = int(r2.integers(s//17, s//7)); bh = int(r2.integers(int(s*.25), int(s*.62))); top = s-bh
        dr.rectangle([xx, top, xx+bw-2, s], fill=(8, 8, 18))
        for wy in range(top+6, s-4, 7):
            for wx in range(xx+3, xx+bw-5, 6):
                if r2.random() < .33: dr.rectangle([wx, wy, wx+2, wy+3], fill=(255, int(r2.integers(170, 225)), 90))
        xx += bw
    dr.text((s*.05, s*.04), "NIGHT DRIVE", font=ImageFont.truetype("/System/Library/Fonts/Avenir Next.ttc", int(s*.075), index=2), fill=(235, 225, 250))
    return im

def art_light(s):
    a = np.zeros((s, s, 3)); a[...] = (238, 231, 214)
    im = Image.fromarray(grain(a, 7, 2).astype(np.uint8)); dr = ImageDraw.Draw(im)
    dr.ellipse([int(s*.30), int(s*.08), int(s*.92), int(s*.70)], fill=(232, 96, 52))
    for i in range(9): dr.line([0, int(s*.12)+i*s//17, s, int(s*.04)+i*s//17], fill=(40, 40, 46), width=1)
    serif = ImageFont.truetype("/System/Library/Fonts/Supplemental/Georgia Bold.ttf", int(s*.19))
    dr.text((s*.04, int(s*.60)), "Summer", font=serif, fill=(26, 24, 30))
    dr.text((s*.04, int(s*.78)), "Tapes", font=serif, fill=(26, 24, 30))
    return im.filter(ImageFilter.GaussianBlur(0.4))

def art_vivid(s):
    y, x = np.mgrid[0:s, 0:s].astype(float); t = (x+y)/(2*s)
    a = np.zeros((s, s, 3)); a[..., 0] = 230*(1-t)+10*t; a[..., 1] = 20*(1-t)+190*t; a[..., 2] = 160*(1-t)+180*t
    im = Image.fromarray(grain(a, 5, 4).astype(np.uint8)); dr = ImageDraw.Draw(im)
    dr.ellipse([int(s*.18), int(s*.18), int(s*.62), int(s*.62)], fill=(255, 214, 10))
    dr.text((s*.06, s*.80), "NEON", font=ImageFont.truetype("/System/Library/Fonts/Avenir Next.ttc", int(s*.13), index=2), fill=(255, 255, 255))
    return im

COVERS = {"dark": art_dark, "light": art_light, "vivid": art_vivid}
TRACK = {"dark": ("Everything In Its Right Place", "Radiohead"),
         "light": ("Bohemian Rhapsody - Remastered 2011", "Queen"),
         "vivid": ("Midnight City", "M83")}

# ------------------------------------------------------------------ the field (spec)
CELL = 16
def field_nodes(tile160, W):
    """Node grid (W/16+1) x 16 of RGB floats, sRGB scale. Built once per art."""
    t = np.asarray(tile160.convert("RGB"), float)
    b = t.reshape(10, 16, 10, 16, 3).mean(axis=(1, 3))            # 10x10 block means
    for _ in range(2):                                              # [1,2,1] tent, clamp edges
        p = np.pad(b, ((1, 1), (0, 0), (0, 0)), mode="edge"); b = (p[:-2] + 2*p[1:-1] + p[2:])/4
        p = np.pad(b, ((0, 0), (1, 1), (0, 0)), mode="edge"); b = (p[:, :-2] + 2*p[:, 1:-1] + p[:, 2:])/4
    s = max(W, 240)/160.0                                           # cover-fill scale
    nx, ny = W//CELL + 1, 240//CELL + 1
    px = np.arange(nx)*CELL; py = np.arange(ny)*CELL
    tx = (px - (W - 160*s)/2)/s; ty = (py - (240 - 160*s)/2)/s       # tile coords
    bx = np.clip(tx/16 - .5, 0, 9); by = np.clip(ty/16 - .5, 0, 9)
    x0 = np.floor(bx).astype(int).clip(0, 8); y0 = np.floor(by).astype(int).clip(0, 8)
    fx = (bx - x0)[None, :, None]; fy = (by - y0)[:, None, None]
    g = (b[y0][:, x0]*(1-fx)*(1-fy) + b[y0][:, x0+1]*fx*(1-fy) + b[y0+1][:, x0]*(1-fx)*fy + b[y0+1][:, x0+1]*fx*fy)
    return g

def cap_nodes(g, lmax):
    """Scale all nodes so the brightest node's luminance is <= lmax (sRGB factor)."""
    top = lum_arr(g).max()
    return g * min(1.0, (lmax/top)**(1/2.2)) if top > 0 else g

def upsample(g, W):
    ys, xs = np.arange(240)/CELL, np.arange(W)/CELL
    y0 = np.floor(ys).astype(int).clip(0, g.shape[0]-2); x0 = np.floor(xs).astype(int).clip(0, g.shape[1]-2)
    fy = (ys-y0)[:, None, None]; fx = (xs-x0)[None, :, None]
    return (g[y0][:, x0]*(1-fx)*(1-fy) + g[y0][:, x0+1]*fx*(1-fy) + g[y0+1][:, x0]*(1-fx)*fy + g[y0+1][:, x0+1]*fx*fy)

RAMP = 8
def scrim_mask(field, W, boxes):
    """Per-pixel sRGB factor: inside each padded box, enough to bring that box's
    brightest field pixel to SCRIM_L; linear ramp over RAMP px outside it."""
    m = np.ones((240, W))
    L = lum_arr(field)
    yy, xx = np.mgrid[0:240, 0:W]
    for (x0, y0, x1, y1) in boxes:
        x0, y0, x1, y1 = max(0, x0), max(0, y0), min(W-1, x1), min(239, y1)
        top = L[max(0, y0-RAMP):y1+RAMP+1, max(0, x0-RAMP):x1+RAMP+1].max()
        k = min(1.0, (SCRIM_L/top)**(1/2.2)) if top > 0 else 1.0
        dx = np.maximum(np.maximum(x0-xx, xx-x1), 0); dy = np.maximum(np.maximum(y0-yy, yy-y1), 0)
        d = np.maximum(dx, dy); t = np.clip(d/RAMP, 0, 1)
        m = np.minimum(m, k + (1-k)*t)
    return m

BAYER = np.array([[0, 32, 8, 40, 2, 34, 10, 42], [48, 16, 56, 24, 50, 18, 58, 26], [12, 44, 4, 36, 14, 46, 6, 38],
                  [60, 28, 52, 20, 62, 30, 54, 22], [3, 35, 11, 43, 1, 33, 9, 41], [51, 19, 59, 27, 49, 17, 57, 25],
                  [15, 47, 7, 39, 13, 45, 5, 37], [63, 31, 55, 23, 61, 29, 53, 21]])/64.0
def dither(a, bits=(6, 6, 6)):
    H, W, _ = a.shape; th = np.tile(BAYER, (H//8+1, W//8+1))[:H, :W]
    out = np.empty_like(a)
    for c, bt in enumerate(bits):
        lv = (1 << bt) - 1
        out[..., c] = np.clip(np.floor(a[..., c]/255*lv + th), 0, lv)*255/lv
    return out.astype(np.uint8)

# ------------------------------------------------------------------ widgets
NSEG = 32
def seg_color(i): return ERR if i >= NSEG-4 else WARN if i >= NSEG-12 else TP
def hmeter(d, x0, x1, y, h, lit, hold, unlit):
    span = x1-x0+1
    for i in range(NSEG):
        a = x0+round(i*span/NSEG); b = x0+round((i+1)*span/NSEG)-2
        col = seg_color(i) if i < lit else unlit
        if hold and i == hold-1: col = ERR if i == NSEG-1 else BRB
        d.rectangle([a, y, b, y+h-1], fill=col)
def glyph(d, x, y, col, state):
    if state == "pause": d.rectangle([x, y, x+2, y+8], fill=col); d.rectangle([x+5, y, x+7, y+8], fill=col)
    else: d.polygon([(x, y), (x, y+8), (x+7, y+4)], fill=col)
def bt_rune(d, x, y, col):
    d.line([(x+3, y), (x+3, y+10)], fill=col); d.line([(x+3, y), (x+6, y+3)], fill=col)
    d.line([(x+6, y+3), (x, y+8)], fill=col); d.line([(x+3, y+10), (x+6, y+7)], fill=col); d.line([(x+6, y+7), (x, y+2)], fill=col)

BAR_H = 24
def status_bar(d, W, muted=False, vol=62, batt=7, codec="LDAC 990"):
    """24-row idle status bar: cap top at row 8 (>= 8 px from the edge), 12 px side margins."""
    top = 9; mid = top + cap_h(F_TB)//2   # TTF stand-in renders 1 row above its cap box; ink lands on row 8
    r = W-12
    bt_rune(d, r-7, mid-5, BRB); r -= 7+6
    vt, vc = ("MUTE", WARN) if muted else (f"{vol}%", TP)
    text(d, r, top, vt, F_TB, vc, "r"); r -= int(tw(d, vt, F_TB)) + 10
    x0 = r-15
    d.rectangle([x0, mid-4, x0+13, mid+3], outline=TS); d.rectangle([x0+14, mid-2, x0+14, mid+1], fill=TS)
    d.rectangle([x0+2, mid-2, x0+1+batt, mid+1], fill=TS)
    text(d, 12, top, codec, F_TB, TP)
    return (0, 0, W-1, BAR_H-1)

# ------------------------------------------------------------------ layout (round 2)
def split_layout(W, bar, meter):
    top = BAR_H + 6 if bar else 12
    if W > 240:
        S = 160; ax, ay = 12, top
        L = dict(S=S, ax=ax, ay=ay, text_x=188, text_top=ay)
        my = ay+S+4 if meter else None
        bar_y = {(0, 0): 200, (0, 1): 200, (1, 0): 206, (1, 1): 214}[(int(bar), int(meter))]
        L.update(meter=(ax, ax+S-1, my) if meter else None, bar_y=bar_y, inline=False)
    else:
        S = {(0, 0): 160, (0, 1): 148, (1, 0): 144, (1, 1): 132}[(int(bar), int(meter))]
        ax, ay = (W-S)//2, top
        y = ay+S
        my = None
        if meter: my = y+4; y = my+7+7
        else: y += 8
        L = dict(S=S, ax=ax, ay=ay, meter=(ax, ax+S-1, my) if meter else None, title_top=y, artist_top=y+19, prog_top=y+40, inline=True)
    return L

def split(W, cover, level="Mid", meter=True, bar=False, state="play", muted=False, bits=(6, 6, 6),
          lv=dict(l=(25, 28), r=(23, 27)), prog=0.38, show_scrim=False, guides=False, field_only=False):
    L = split_layout(W, bar, meter)
    tile160 = COVERS[cover](160); tile = COVERS[cover](L["S"])
    g = cap_nodes(field_nodes(tile160, W), LEVELS[level]); fld = upsample(g, W)
    # Pass 1: lay out text to learn the scrim boxes (draw on a scratch image).
    scratch = Image.new("RGB", (W, 240)); sd = ImageDraw.Draw(scratch); sd.fontmode = "1"
    boxes = layout_text(sd, W, L, cover, bar, state, muted, meter, lv, prog, unlit=DIV, dry=True)
    m = scrim_mask(fld, W, [] if field_only else [pad(b, 6) for b in boxes])
    lit = fld*m[..., None]
    under = lum_arr(lit)[np.ix_(*[np.arange(0)]*0)] if False else None
    im = Image.fromarray(dither(lit, bits)); im.paste(tile, (L["ax"], L["ay"]))
    d = ImageDraw.Draw(im); d.fontmode = "1"
    # Unlit segments / progress track: 22% from the scrim's mean colour toward TS.
    sm = lit[m < 0.999].mean(axis=0) if (m < 0.999).any() else lit.mean(axis=(0, 1))
    unlit = tuple(int(sm[i] + (TS[i]-sm[i])*.22) for i in range(3))
    if not field_only: layout_text(d, W, L, cover, bar, state, muted, meter, lv, prog, unlit=unlit, dry=False)
    if show_scrim:
        for b in boxes: d.rectangle(pad(b, 6), outline=(255, 0, 255))
    if guides: edge_guides(d, W)
    # worst-case luminance under text boxes
    worst = max([lum_arr(lit[b[1]:b[3]+1, b[0]:b[2]+1]).max() for b in boxes]) if boxes else 0
    return im, worst, lum_arr(fld).max()

def pad(b, p): return (b[0]-p, b[1]-p, b[2]+p, b[3]+p)

def edge_guides(d, W):
    # Guides on the last FORBIDDEN row/column: ink must sit strictly inside them.
    for x in (7, W-8): d.line([(x, 0), (x, 239)], fill=(0, 255, 255))
    for y in (7, 232): d.line([(0, y), (W-1, y)], fill=(0, 255, 255))

def layout_text(d, W, L, cover, bar, state, muted, meter, lv, prog, unlit, dry):
    boxes = []
    title, artist = TRACK[cover]; col = TP if state == "play" else TS
    live = state == "play" and not muted
    if W > 240:
        x = L["text_x"]; bw = W-x-12; y = L["text_top"]; bb = []
        for ln in wrap(d, title, F_NAME, bw, 4): bb.append(text(d, x, y, ln, F_NAME, col)); y += 16
        y += 6
        for ln in wrap(d, artist, F_R10, bw, 2): bb.append(text(d, x, y, ln, F_R10, TS)); y += 14
        if muted and not bar: bb.append(text(d, W-12, L["ay"]+L["S"]-10, "MUTED", F_LBL, WARN, "r"))
        boxes.append((min(b[0] for b in bb), min(b[1] for b in bb), max(b[2] for b in bb), max(b[3] for b in bb)))
        by = L["bar_y"]; R = W-12
        glyph(d, 12, by-4, col, state)
        d.rectangle([26, by, R, by+1], fill=unlit); d.rectangle([26, by, 26+int((R-26)*prog), by+1], fill=col)
        t1 = text(d, 26, by+6, "1:23", F_R8, TS); text(d, R, by+6, "-2:52", F_R8, TS, "r")
        pb = (12, by-4, R, t1[3])
    else:
        bb = []
        bb.append(text(d, W//2, L["title_top"], trunc(d, title, F_NAME, W-24), F_NAME, col, "c"))
        bb.append(text(d, W//2, L["artist_top"], trunc(d, artist, F_R10, W-24), F_R10, TS, "c"))
        if muted and not bar: bb.append(text(d, W-12, L["artist_top"]+1, "MUTED", F_LBL, WARN, "r"))
        boxes.append((min(b[0] for b in bb), min(b[1] for b in bb), max(b[2] for b in bb), max(b[3] for b in bb)))
        y = L["prog_top"]; R = W-12
        glyph(d, 12, y, col, state)
        e = text(d, 26, y+1, "1:23", F_R8, TS); r = text(d, R, y+1, "-2:52", F_R8, TS, "r")
        bx0, bx1 = e[2]+6, r[0]-6
        d.rectangle([bx0, y+4, bx1, y+5], fill=unlit); d.rectangle([bx0, y+4, bx0+int((bx1-bx0)*prog), y+5], fill=col)
        pb = (12, y, R, y+9)
    boxes.append(pb)
    if L["meter"]:
        x0, x1, my = L["meter"]
        if live and not dry:
            hmeter(d, x0, x1, my, 3, *lv["l"], unlit=unlit); hmeter(d, x0, x1, my+4, 3, *lv["r"], unlit=unlit)
        boxes.append((x0, my, x1, my+6))
    if bar: boxes.append(status_bar(d, W, muted=muted) if not dry else (0, 0, W-1, BAR_H-1))
    return boxes

# ------------------------------------------------------------------ Cover (today's method + bar)
def keep(a, k): return ((np.asarray(a).astype(float)*k)//4*4)
def cover_bg(W, cover):
    sq = COVERS[cover](240)
    if W == 240: return sq
    fill = sq.resize((320, 320)).crop((0, 40, 320, 280)).filter(ImageFilter.GaussianBlur(14))
    fill = Image.fromarray((np.asarray(fill)*0.5).astype(np.uint8)); fill.paste(sq, (40, 0)); return fill
def cover(W, cvr, meter=True, bar=False, muted=False, lv=dict(l=(25, 28), r=(23, 27)), guides=False):
    a = np.asarray(cover_bg(W, cvr)).astype(float); out = a.copy()
    band = 146 if meter else 156
    out[band:band+3] = keep(a[band:band+3], .5); out[band+3:band+6] = keep(a[band+3:band+6], .25); out[band+6:] = keep(a[band+6:], .125)
    if bar:
        out[0:BAR_H] = keep(a[0:BAR_H], .125); out[BAR_H:BAR_H+3] = keep(a[BAR_H:BAR_H+3], .25); out[BAR_H+3:BAR_H+6] = keep(a[BAR_H+3:BAR_H+6], .5)
    im = Image.fromarray(out.astype(np.uint8)); d = ImageDraw.Draw(im); d.fontmode = "1"
    title, artist = TRACK[cvr]
    text(d, 12, 168, trunc(d, title, F_NAME, W-24), F_NAME, TP)
    text(d, 12, 189, trunc(d, artist, F_R10, W-24-(44 if muted and not bar else 0)), F_R10, TS)
    if muted and not bar: text(d, W-12, 190, "MUTED", F_LBL, WARN, "r")
    by = 215; R = W-12; glyph(d, 12, by-4, TP, "play")
    d.rectangle([26, by, R, by+1], fill=DIV); d.rectangle([26, by, 26+int((R-26)*.38), by+1], fill=TP)
    text(d, 26, by+6, "1:23", F_R8, TS); text(d, R, by+6, "-2:52", F_R8, TS, "r")
    if meter and not muted:
        hmeter(d, 12, W-13, 155, 3, *lv["l"], unlit=DIV); hmeter(d, 12, W-13, 159, 3, *lv["r"], unlit=DIV)
    if bar: status_bar(d, W, muted=muted)
    if guides: edge_guides(d, W)
    return im

# ------------------------------------------------------------------ sheets
def damage(im, bands):
    a = np.asarray(im).astype(float)
    for (y0, y1), col in bands: a[y0:y1+1] = a[y0:y1+1]*.45 + np.array(col)*.55
    return Image.fromarray(a.astype(np.uint8))

def zoom(im, box, k, W):
    c = im.crop(box).resize(((box[2]-box[0])*k, (box[3]-box[1])*k), Image.NEAREST)
    canvas = Image.new("RGB", (W, 240), (20, 20, 20)); canvas.paste(c.crop((0, 0, min(W, c.width), min(240, c.height))), (0, 0)); return canvas

def sheet(W, tiles, cols, scale, name, title):
    tw_, th_ = W*scale, 240*scale; cap = 34; padd = 14
    rows = (len(tiles)+cols-1)//cols
    S = Image.new("RGB", (padd + cols*(tw_+padd), 44 + rows*(th_+cap+padd)), (52, 52, 56))
    d = ImageDraw.Draw(S); d.text((padd, 12), title, font=f(20, True), fill=(240, 240, 240))
    for i, (im, label) in enumerate(tiles):
        x = padd + (i % cols)*(tw_+padd); y = 44 + (i//cols)*(th_+cap+padd)
        S.paste(im.resize((tw_, th_), Image.NEAREST), (x, y)); d.text((x, y+th_+6), label, font=F_CAP, fill=(230, 230, 230))
    S.save(f"{OUT}/{name}")

RED, BLUE, GREEN = (255, 40, 40), (40, 120, 255), (40, 220, 90)
report = []
for W, suf in ((240, "240"), (320, "320x240")):
    t = []
    def add(res, label):
        im, worst, fmax = res
        report.append(f"{W} {label}: field max L {fmax:.3f}, worst under text L {worst:.4f} -> TS {contrast_l(lum(TS), worst):.1f}:1, TP {contrast_l(lum(TP), worst):.1f}:1")
        t.append((im, label))
    for lvl in LEVELS: add(split(W, "dark", lvl), f"{lvl} field (dark)")
    add(split(W, "dark", "High", show_scrim=True), "High: scrim boxes (magenta)")
    for lvl in LEVELS: add(split(W, "light", lvl, lv=dict(l=(14, 17), r=(12, 16))), f"{lvl} field (light)")
    add(split(W, "vivid", "Mid"), "Mid field (vivid)")
    add(split(W, "dark", "Mid", meter=False), "Mid: meter Off, bar Off")
    add(split(W, "dark", "Mid", meter=True, guides=True), "Mid: meter On (8px edge guides)")
    add(split(W, "dark", "Mid", meter=False, bar=True, guides=True), "Mid: bar On, meter Off (guides)")
    add(split(W, "dark", "Mid", meter=True, bar=True, guides=True), "Mid: bar + meter (guides)")
    add(split(W, "light", "Mid", bar=True, lv=dict(l=(14, 17), r=(12, 16))), "Mid: bar + meter (light)")
    add(split(W, "vivid", "Mid", bar=True), "Mid: bar + meter (vivid)")
    add(split(W, "dark", "Mid", bar=True, muted=True), "Mid: bar, muted (MUTE in bar)")
    add(split(W, "dark", "Mid", bar=True, state="pause"), "Mid: bar, paused (meter absent)")
    t.append((cover(W, "dark", bar=False, guides=True), "Cover today, meter On (guides)"))
    t.append((cover(W, "dark", bar=True, guides=True), "Cover + bar (guides)"))
    t.append((cover(W, "light", bar=True, lv=dict(l=(14, 17), r=(12, 16))), "Cover + bar (light)"))
    t.append((cover(W, "vivid", bar=True, muted=True), "Cover + bar, muted"))
    base = split(W, "dark", "Mid", bar=True)[0]
    L = split_layout(W, True, True); my = L["meter"][2]
    prog = (L["bar_y"]-4, L["bar_y"]+14) if W > 240 else (L["prog_top"], L["prog_top"]+9)
    t.append((damage(base, [((my, my+6), RED)]), f"Meter tick: {7} rows (red)"))
    t.append((damage(base, [((prog[0], prog[1]), GREEN), ((0, BAR_H-1), BLUE)]), f"Progress {prog[1]-prog[0]+1} rows (1 Hz), bar {BAR_H} (event)"))
    fo = split(W, "vivid", "High", field_only=True, bits=(5, 6, 5))[0]; fo6 = split(W, "vivid", "High", field_only=True)[0]
    zb = (200, 110, 260, 170) if W > 240 else (0, 40, 40, 100)
    t.append((zoom(fo, zb, 4, W), "565 field, 4x zoom (vivid, High)"))
    t.append((zoom(fo6, zb, 4, W), "666 field, 4x zoom (vivid, High)"))
    sheet(W, t, 4, 2, f"2026-12-08-split-meter-{suf}.png",
          f"Split round 2, {W}x240 (2x nearest): blurred cover field Low/Mid/High, local scrim, meter A, 24-row status bar. Recommended: Mid")
print("\n".join(report))
