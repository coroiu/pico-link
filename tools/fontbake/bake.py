#!/usr/bin/env python3
"""Bakes Geist / Geist Mono into the committed A4F1 atlases (bead pico-link-isko.2).

Usage: bake.py            (writes core/assets/fonts; the firmware build never runs this)

Needs the pinned Pillow (requirements.txt) with FreeType 2.13.3. The fonts in
fonts/ are the unmodified variable TTFs of the upstream release named in
UPSTREAM; neither family declares a Reserved Font Name.

Design: .planning/design/2026-12-08-field-impl.md section 2. Glyph rendering
mirrors the mock generator (design_language_mock.py): its F() for the variable
weight axis, basic layout (whole-pixel advances, no kerning), 4-bit coverage,
and 4x box-downsampled icons.

A4F1, little-endian: "A4F1", u8 size_px, u8 ascent, u8 descent, u8 line_height,
u16 glyph_count, u16 0; then 12-byte records sorted by codepoint (u16 cp,
u8 advance, u8 w, u8 h, i8 x_off, i8 y_off, u8 0, u32 bitmap_offset from the
start of the file); then bitmaps of h rows of ceil(w/2) bytes, high nibble left.
"""
import hashlib
import pathlib
import shutil
import struct

import PIL
from PIL import Image, ImageDraw, ImageFont, features

HERE = pathlib.Path(__file__).resolve().parent
FONTS_DIR = HERE / "fonts"
OUT = HERE.parent.parent / "core" / "assets" / "fonts"
PILLOW, FREETYPE = "11.3.0", "2.13.3"
UPSTREAM = "https://github.com/vercel/geist-font/releases/download/v1.9.2/geist-font-v1.9.2.zip"
FONTS = {"geist": "Geist[wght].ttf", "gmono": "GeistMono[wght].ttf"}

# role: (family, size, weight, tracking in 1/16 px). Keep in step with
# `Role` in core/src/render/text/mod.rs.
ROLES = {
    "Hero": ("geist", 50, 600, 0),
    "Headline": ("geist", 26, 600, 0),
    "Display": ("geist", 22, 600, 0),
    "Title": ("geist", 20, 600, 0),
    "Heading": ("geist", 16, 600, 0),
    "Row": ("geist", 15, 600, 0),
    "RowLight": ("geist", 15, 500, 0),
    "Body": ("geist", 14, 500, 0),
    "Meta": ("geist", 13, 500, 0),
    "MetaStrong": ("geist", 13, 600, 0),
    "Small": ("geist", 12, 500, 0),
    "Caption": ("geist", 11, 500, 0),
    "Label": ("geist", 11, 600, 19),  # 1.2 px
    "Rail": ("geist", 10, 500, 0),
    "Tag": ("geist", 10, 600, 6),  # 0.4 px
    "Micro": ("geist", 9, 600, 13),  # 0.8 px
    "Mono": ("gmono", 10, 500, 0),
    "MonoL": ("gmono", 11, 500, 0),
}

CHARSET = sorted(
    set(map(chr, range(32, 127))) | set(map(chr, range(160, 256))) | set("…×−‘’“”–—·")
)
HERO_CHARSET = sorted(set("0123456789%.:-–"))
# The one string set at this size: core/src/render/hero.rs NO_LINK_HEADLINE.
HEADLINE = "Pair headphones"
SUBSETS = {"Hero": HERO_CHARSET, "Headline": sorted(set(HEADLINE))}


def font(family, size, weight):
    """The generator's F()."""
    f = ImageFont.truetype(str(FONTS_DIR / FONTS[family]), size, layout_engine=ImageFont.Layout.BASIC)
    ax = f.get_variation_axes()
    f.set_variation_by_axes([weight if "eight" in str(a["name"]) else a["default"] for a in ax])
    return f


def quantise(mask):
    """8-bit coverage to the generator's round(cov * 15)."""
    return mask.point(lambda m: (m + 8) // 17)


def pack4(img):
    """A quantised "L" image to rows of nibbles, high nibble = left pixel."""
    w, h = img.size
    px = img.load()
    out = bytearray()
    for y in range(h):
        for x in range(0, w, 2):
            lo = px[x + 1, y] if x + 1 < w else 0
            out.append(px[x, y] << 4 | lo)
    return bytes(out)


def cropped(mask, origin):
    """(w, h, x_off, y_off, bits) of a quantised mask's inked box, relative to origin."""
    q = quantise(mask)
    box = q.getbbox()
    if not box:
        return 0, 0, 0, 0, b""
    c = q.crop(box)
    return c.width, c.height, box[0] - origin[0], box[1] - origin[1], pack4(c)


def atlas(size_px, ascent, descent, line_height, glyphs):
    """glyphs: [(codepoint, advance, w, h, x_off, y_off, bits)]."""
    glyphs = sorted(glyphs)
    head = struct.pack("<4sBBBBHH", b"A4F1", size_px, ascent, descent, line_height, len(glyphs), 0)
    offset = len(head) + 12 * len(glyphs)
    records, bitmaps = bytearray(), bytearray()
    for cp, adv, w, h, xo, yo, bits in glyphs:
        records += struct.pack("<HBBBbbBI", cp, adv, w, h, xo, yo, 0, offset + len(bitmaps))
        bitmaps += bits
    return head + bytes(records) + bytes(bitmaps)


def glyph(f, ch):
    size = f.size
    origin = (size, 2 * size)
    canvas = Image.new("L", (4 * size, 3 * size))
    ImageDraw.Draw(canvas).text(origin, ch, font=f, fill=255, anchor="ls")
    adv = f.getlength(ch)
    assert adv == int(adv), (ch, adv)
    return (ord(ch), int(adv)) + cropped(canvas, origin)


def has_glyph(f, ch):
    def shape(c):
        return f.getbbox(c, anchor="ls"), f.getlength(c), bytes(f.getmask(c))

    return shape(ch) != shape("￿")


def bake_face(role):
    family, size, weight, _ = ROLES[role]
    f = font(family, size, weight)
    charset = SUBSETS.get(role, CHARSET)
    missing = [c for c in charset if not has_glyph(f, c)]
    ascent, descent = f.getmetrics()
    data = atlas(size, ascent, descent, f.font.height, [glyph(f, c) for c in charset if c not in missing])
    return data, missing


# ---- icons (the generator's _mask: draw at 4x, box-downsample) -------------

PAD = 8


def icon(draw_fn):
    """draw_fn(ImageDraw, P) draws at 4x; P maps icon coordinates to canvas ones."""
    side = 48
    m = Image.new("L", (side * 4, side * 4))
    draw_fn(ImageDraw.Draw(m), lambda x, y: ((x + PAD) * 4, (y + PAD) * 4))
    return cropped(m.resize((side, side), Image.BOX), (PAD, PAD))


def line(pts, wd):
    return lambda d, p: d.line([p(*q) for q in pts], width=round(wd * 4), fill=255, joint="curve")


def poly(pts):
    return lambda d, p: d.polygon([p(*q) for q in pts], fill=255)


def chev(s, k):
    x = 0 if k > 0 else s * .5
    return line([(x, 0), (x + k * s * .5, s / 2), (x, s)], 1.3)


def play(s):
    return poly([(0, 0), (s * .9, s / 2), (0, s)])


def play_outline(s):
    return line([(.5, .5), (s * .9 - .5, s / 2), (.5, s - .5), (.5, .5)], 1.0)


def pause(s):
    def fn(d, p):
        for x in (0, round(s * .55)):
            d.rectangle([p(x, 0), (p(x + round(s * .3), s)[0] - 1, p(x, s)[1] - 1)], fill=255)

    return fn


def bt_rune(h):
    w = h * .3
    cx = w
    return line([(cx - w, h * .27), (cx + w, h * .73), (cx, h), (cx, 0), (cx + w, h * .27), (cx - w, h * .73)], 1.25)


def fault_square(d, p):
    # Origin (19, baseline) in the generator's fault rows, as for the triangles.
    d.rectangle([p(1, -8), (p(8, -1)[0] - 1, p(8, -1)[1] - 1)], fill=255)


def rail_dot(d, p):
    # Origin = the dot's centre.
    d.ellipse([p(-1.5, -1.5), p(1.5, 1.5)], fill=255)


def battery(d, p):
    # Origin = top left. 19x10 ring (radius 2.5, 1 px) plus the 2x4 nub.
    def box(x, y, w, h):
        a, b = p(x, y), p(x + w, y + h)
        return [a, (b[0] - 1, b[1] - 1)]

    d.rounded_rectangle(box(0, 0, 19, 10), 10, fill=255)
    d.rounded_rectangle(box(1, 1, 17, 8), 6, fill=0)
    d.rectangle(box(19, 3, 2, 4), fill=255)


def padlock(d, p):
    # Origin = top left of an 8x9 box: shackle over a solid body.
    line([(2.2, 4.5), (2.2, 2.2), (3.2, 1), (4.8, 1), (5.8, 2.2), (5.8, 4.5)], 1.1)(d, p)
    d.rectangle([p(1, 4), (p(7, 9)[0] - 1, p(7, 9)[1] - 1)], fill=255)


# Codepoints from U+E000, in this order. Keep in step with `Icon` in
# core/src/render/text/mod.rs. Chevron origins are the left edge of the box.
ICONS = [
    chev(8, 1), chev(8, -1), chev(9, 1), chev(9, -1),
    play(8), play_outline(8), pause(8), bt_rune(13),
    fault_square,
    poly([(0, -1), (4.5, -9), (9, -1)]),  # fault up
    poly([(0, -9), (9, -9), (4.5, -1)]),  # fault down
    rail_dot, battery,
    line([(.7, 4), (3, 6.3), (7.5, 1.5)], 1.4),  # check
    padlock,
]


def bake_icons():
    glyphs = []
    for i, fn in enumerate(ICONS):
        w, h, xo, yo, bits = icon(fn)
        glyphs.append((0xE000 + i, w, w, h, xo, yo, bits))
    return atlas(0, 0, 0, 0, glyphs)


# ---- goldens ----------------------------------------------------------------

CORPUS = [
    "WH-1000XM5", "Pixel Buds Pro", "QC45", "Desk Cans", "Everything In Its Right Place", "Radiohead",
    "Scanning…", "94:DB:56:54:7C:F2", "0123456789", "Björk – Jóga", "“Quoted” ‘n’ ×14 −3 ·", "Rock ‘n’ Roll — Live…",
    "LDAC", "aptX HD", "NOT CONNECTED", "AVATAR To fjord, y/j", " ",
]
HERO_CORPUS = ["990", "328", "62", "0", "100%", "1:23", "-2.5", "–", "0123456789"]
# (anchor, text). Pillow composites a whole string before it is quantised; the
# device quantises per glyph. They differ by one level only where two glyphs'
# faint edges overlap (e.g. "XY" at 22 px), so these strings avoid such pairs.
MASKS = [("ls", "WH-1000XM5 gy"), ("ms", "Keep Link"), ("rs", "Scanning… 4:32"), ("mm", "A B X Y Björk")]
HERO_MASKS = [("ls", "990"), ("ms", "100%"), ("rs", "62%"), ("mm", "1:23")]


def advance16(f, text, track):
    if not text:
        return 0
    return sum(int(f.getlength(c)) for c in text) * 16 + track * (len(text) - 1)


def width(f, text, track):
    if not track:
        w = f.getlength(text)
        assert w == int(w) and w == sum(f.getlength(c) for c in text), ("kerning", text)
        return int(w)
    return (advance16(f, text, track) + 8) // 16


def golden_mask(f, text, track, anchor):
    asc, desc = f.getmetrics()
    w = width(f, text, track)
    cw, ch = w + 8, asc + desc + 6
    x = {"l": 4, "m": cw // 2, "r": cw - 4}[anchor[0]]
    y = 3 + asc if anchor[1] == "s" else ch // 2
    m = Image.new("L", (cw, ch))
    d = ImageDraw.Draw(m)
    if track:
        total = advance16(f, text, track)
        left = x * 16 - {"l": 0, "m": total // 2, "r": total}[anchor[0]]
        pen = 0
        for c in text:
            d.text(((left + pen + 8) // 16, y), c, font=f, fill=255, anchor="l" + anchor[1])
            pen += int(f.getlength(c)) * 16 + track
    else:
        d.text((x, y), text, font=f, fill=255, anchor=anchor)
    return x, y, quantise(m)


def goldens():
    widths, masks = [], []
    for role, (family, size, weight, track) in ROLES.items():
        f = font(family, size, weight)
        corpus, mask_set = {"Hero": (HERO_CORPUS, HERO_MASKS), "Headline": ([HEADLINE], [(a, HEADLINE) for a in ("ls", "ms", "rs", "mm")])}.get(role, (CORPUS, MASKS))
        for t in corpus:
            widths.append(f"{role}\t{width(f, t, track)}\t{t}\n")
        for anchor, t in mask_set:
            x, y, m = golden_mask(f, t, track, anchor)
            masks.append(f"{role}\t{anchor}\t{m.width}\t{m.height}\t{x}\t{y}\t{t}\n")
            px = m.load()
            for row in range(m.height):
                masks.append("".join(f"{px[col, row]:x}" for col in range(m.width)) + "\n")
    return "".join(widths), "".join(masks)


def main():
    have = (PIL.__version__, features.version("freetype2"))
    if have != (PILLOW, FREETYPE):
        raise SystemExit(f"need Pillow {PILLOW} / FreeType {FREETYPE}, have {have[0]} / {have[1]}")
    (OUT / "golden").mkdir(parents=True, exist_ok=True)
    (OUT / "LICENSES").mkdir(exist_ok=True)

    files, missing = {}, {}
    for role in ROLES:
        files[f"{role.lower()}.a4f"], missing[role] = bake_face(role)
    files["icons.a4f"] = bake_icons()
    for name, data in files.items():
        (OUT / name).write_bytes(data)

    widths, masks = goldens()
    (OUT / "golden" / "widths.txt").write_text(widths, encoding="utf-8")
    (OUT / "golden" / "masks.txt").write_text(masks, encoding="utf-8")
    for lic in sorted(FONTS_DIR.glob("OFL-*.txt")):
        shutil.copyfile(lic, OUT / "LICENSES" / lic.name)

    manifest = [
        "Generated by tools/fontbake/bake.py. Do not edit.\n",
        f"Pillow {PILLOW}, FreeType {FREETYPE}, basic layout\n",
        f"upstream {UPSTREAM}\n",
    ]
    for ttf in FONTS.values():
        manifest.append(f"sha256 {hashlib.sha256((FONTS_DIR / ttf).read_bytes()).hexdigest()} {ttf}\n")
    for name, data in files.items():
        manifest.append(f"{len(data):7d} {name}\n")
    total = sum(map(len, files.values()))
    manifest.append(f"{total:7d} total\n")
    for role, chars in missing.items():
        if chars:
            manifest.append(f"missing {role}: {' '.join(f'U+{ord(c):04X}' for c in chars)}\n")
    (OUT / "MANIFEST.txt").write_text("".join(manifest))
    print("".join(manifest))


if __name__ == "__main__":
    main()
