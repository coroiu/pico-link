#!/usr/bin/env python3
"""Builds the review page for the design-language proposal (bead pico-link-pvly).
Usage: build_page.py MOCKDIR OUT.html   (MOCKDIR holds the PNGs design_language_mock.py wrote)."""
import base64, io, os, sys
from PIL import Image

D, OUTF = sys.argv[1], sys.argv[2]

def uri(im):
    b = io.BytesIO(); im.save(b, "PNG", optimize=True)
    return "data:image/png;base64," + base64.b64encode(b.getvalue()).decode()
def img(name, crop=None):
    im = Image.open(os.path.join(D, name + ".png")).convert("RGB")
    return im.crop(crop) if crop else im
def fig(name, cap, kind="new", scale=2, crop=None, note=""):
    im = img(name, crop)
    return (f'<figure class="m {kind}"><div class="bz"><img alt="{cap}" src="{uri(im)}" width="{im.width}" height="{im.height}" '
            f'style="--w:{im.width};--s:{scale}"></div><figcaption><b>{cap}</b>{(" " + note) if note else ""}</figcaption></figure>')
def pair(title, why, today, new, tnote="", today_cap="Today"):
    t = fig(today, today_cap, "old", note=tnote) if today else '<figure class="m old none"><div class="bz ph">No screen today</div><figcaption><b>Today</b></figcaption></figure>'
    return f'<section class="pair"><div class="ptx"><h3>{title}</h3><p>{why}</p></div><div class="pim">{t}{fig(new, "Proposed")}</div></section>'
def direction(key, letter, name, pitch, facts, shots):
    f = "".join(f"<li><b>{a}</b> {b}</li>" for a, b in facts)
    s = "".join(fig(f"{key}_{n}", c) for n, c in shots)
    return f'<section class="dir" id="direction-{key}"><div class="dhead"><span class="dl">{letter}</span><div><h3>{name}</h3><p>{pitch}</p></div></div><ul class="facts">{f}</ul><div class="gal">{s}</div></section>'

SHOTS = [("home", "Home, playing"), ("split", "Album view"), ("settings", "Settings list"), ("pair", "Pairing"), ("volume", "Volume")]
strip = "".join(fig("today_" + n, c, "old", scale=1) for n, c in [("home", "Home"), ("menu", "Menu"), ("devices", "Headphones"), ("settings", "Settings"), ("effect", "Effect editor"), ("home_fault", "Faults"), ("split", "Album view")])

CSS = """
:root{--ink0:#0b0a0f;--ink1:#14121a;--ink2:#1e1b26;--line:rgba(244,241,234,.12);--text:#f4f1ea;--dim:#a8a2b4;--acc:#ff9c8f;--lilac:#ac9fff;--warn:#ffba40;--err:#ff6054;
--sans:"Geist",ui-sans-serif,system-ui,sans-serif;--mono:"Geist Mono",ui-monospace,Menlo,monospace;color-scheme:dark}
/* layout: one column of prose at 68ch; mockups break out to the full 1380px so two 640px panels sit side by side */
*{box-sizing:border-box}html{background:var(--ink0)}
body{margin:0;background:radial-gradient(1200px 520px at 18% -80px,#3a1d4d 0,#24142e 38%,transparent 72%),radial-gradient(900px 420px at 88% -120px,#5a2a2a 0,transparent 70%),var(--ink0);background-repeat:no-repeat;color:var(--text);font:400 17px/1.55 var(--sans)}
main{max-width:1420px;margin:0 auto;padding:0 28px 120px}
header{padding:84px 0 28px}
.kick{font:500 12px var(--mono);letter-spacing:.16em;text-transform:uppercase;color:var(--acc)}
h1{font:600 clamp(44px,7.4vw,92px)/.98 var(--sans);letter-spacing:-.035em;margin:18px 0 22px;text-wrap:balance;max-width:14ch}
.lede{font-size:21px;line-height:1.45;max-width:62ch;color:#e4dfe9}
nav{display:flex;flex-wrap:wrap;gap:6px 18px;margin-top:30px;font:500 12px var(--mono);letter-spacing:.08em;text-transform:uppercase}
a{color:var(--lilac);text-decoration:none}a:hover,a:focus-visible{color:var(--text);text-decoration:underline;outline:none}
h2{font:600 38px/1.05 var(--sans);letter-spacing:-.025em;margin:108px 0 10px;padding-top:22px;border-top:1px solid var(--line);text-wrap:balance}
h2 small{display:block;font:500 12px var(--mono);letter-spacing:.16em;text-transform:uppercase;color:var(--dim);margin-bottom:12px}
h3{font:600 22px/1.2 var(--sans);letter-spacing:-.01em;margin:0 0 8px}
p{max-width:68ch;margin:0 0 14px}p.wide{max-width:86ch}.dim{color:var(--dim)}
.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(290px,1fr));gap:14px;margin-top:22px}
.card{background:var(--ink1);border:1px solid var(--line);border-radius:14px;padding:18px 20px}
.card h4{font:600 16px/1.3 var(--sans);margin:0 0 6px}.card p{font-size:15px;color:#cfc9d8;margin:0}
.card .n{font:500 12px var(--mono);color:var(--acc);letter-spacing:.1em;display:block;margin-bottom:10px}
.strip{display:flex;gap:14px;overflow-x:auto;padding:6px 0 14px;margin-top:20px}
figure{margin:0}.m{flex:none}.bz{background:#000;border:1px solid rgba(244,241,234,.16);border-radius:12px;padding:10px;display:inline-block;line-height:0}
.m.new .bz{border-color:rgba(255,156,143,.5)}
.m img{display:block;width:calc(var(--w)*var(--s)*1px);height:auto;image-rendering:pixelated;image-rendering:crisp-edges;border-radius:2px}
figcaption{font:500 11px var(--mono);letter-spacing:.12em;text-transform:uppercase;color:var(--dim);margin-top:8px;max-width:calc(var(--w,320)*2px)}
figcaption b{font-weight:600;color:#d9d3e2}.m.new figcaption b{color:var(--acc)}
.ph{width:660px;height:500px;display:grid;place-items:center;color:var(--dim);font:500 12px var(--mono);border-style:dashed;line-height:1.4}
.dir{margin-top:54px;padding-top:26px;border-top:1px solid var(--line)}
.dhead{display:flex;gap:18px;align-items:flex-start}.dl{font:600 54px/1 var(--sans);color:var(--acc);letter-spacing:-.04em;min-width:44px}
.facts{list-style:none;padding:0;margin:10px 0 22px;display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:8px 28px;font-size:15px;color:#cfc9d8}
.facts b{font:500 11px var(--mono);letter-spacing:.1em;text-transform:uppercase;color:var(--dim);display:block}
.gal,.pim{display:flex;flex-wrap:wrap;gap:22px 20px}
.pair{margin-top:48px;padding-top:24px;border-top:1px solid var(--line)}.ptx{margin-bottom:14px}.ptx p{color:#cfc9d8;font-size:16px}
.rec{background:linear-gradient(135deg,rgba(255,156,143,.14),rgba(172,159,255,.10));border:1px solid rgba(255,156,143,.4);border-radius:16px;padding:24px 26px;margin-top:22px}
.rec p{max-width:80ch}
table{border-collapse:collapse;width:100%;font-size:15px;margin-top:16px}th{font:500 11px var(--mono);letter-spacing:.12em;text-transform:uppercase;color:var(--dim);text-align:left;padding:10px 14px 10px 0;border-bottom:1px solid var(--line)}
td{padding:11px 14px 11px 0;border-bottom:1px solid rgba(244,241,234,.07);vertical-align:top;color:#ddd7e6}td:first-child{color:var(--text);font-weight:500;white-space:nowrap}
td.num,th.num{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap}.tw{overflow-x:auto}
.sw{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:12px;margin-top:18px}
.sw div{display:flex;gap:12px;align-items:center;font-size:14px}.sw i{width:44px;height:44px;border-radius:10px;border:1px solid var(--line);flex:none}
.sw span{display:block;font:500 11px var(--mono);color:var(--dim);letter-spacing:.06em}
.two{display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:26px 40px;align-items:start}
.warn{border:1px solid rgba(255,96,84,.5);background:rgba(255,96,84,.06);border-radius:14px;padding:20px 24px;margin-top:20px}
.warn li{margin:0 0 9px;max-width:86ch;color:#f0dcd8}.warn ul{margin:0;padding-left:18px}
ol.dec{padding-left:22px}ol.dec li{margin:0 0 12px;max-width:80ch}
code{font:500 .88em var(--mono);color:#e6defa}
@media(max-width:760px){.m img{width:calc(var(--w)*1px)}figcaption{max-width:calc(var(--w,320)*1px)}.ph{width:340px;height:260px}h2{font-size:30px;margin-top:80px}main{padding:0 16px 80px}}
@media(prefers-reduced-motion:no-preference){html{scroll-behavior:smooth}}
"""

def page():
    P = []
    P.append(f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Pico Link design language</title>
<meta name="claude:search" content="A design language proposal for the screen of a small USB to Bluetooth audio dongle. It shows three visual directions on five key screens, recommends one, and carries it through the product with today's screens beside the proposed ones, all drawn as pixel-exact mockups at 320 by 240. It also lists type, colour, spacing and motion rules, build cost and open decisions. A dark review page, also called a UI overhaul or visual refresh proposal.">
<link rel="preconnect" href="https://fonts.googleapis.com"><link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Geist:wght@400;500;600&family=Geist+Mono:wght@500;600&display=swap" rel="stylesheet">
<style>{CSS}</style></head><body><main>
<header>
<div class="kick">Pico Link // design language // proposal for review</div>
<h1>Let the cover light the room.</h1>
<p class="lede">The album views already look like a finished product. Everything else still looks like the bring-up build it grew from. This proposal takes what works in the album views, the blurred cover field, generous type and calm layout, and makes it the language of the whole device.</p>
<p class="dim">Every mockup below is a real pixel buffer at panel resolution, shown at 2&times; with hard pixels. Text is a 4-bit coverage mask, as a baked glyph atlas would hold it. Backdrops are dithered to the panel's depth. What you see is what the ST7789 can be sent.</p>
<nav><a href="#why">Why it reads cheap</a><a href="#principles">Principles</a><a href="#directions">Three directions</a><a href="#recommendation">Recommendation</a><a href="#language">The language</a><a href="#screens">Before and after</a><a href="#small-face">240 face</a><a href="#cost">Cost and order</a><a href="#not-real">What is not real</a><a href="#decisions">Decisions</a></nav>
</header>

<h2 id="why"><small>01 Diagnosis</small>Why it reads cheap today</h2>
<p>These are captures from the emulator on current <code>main</code>, at the custom board's 320&times;240. The product works. The surface says prototype, for six specific reasons.</p>
<div class="strip">{strip}</div>
<div class="cards">
<div class="card"><span class="n">01</span><h4>One-bit Helvetica</h4><p>Every glyph is a 1-bit bitmap from the X11 Helvetica set. Curves stair-step, bold and regular differ by one pixel of stroke, and the largest size is a scaled-up look at the same jaggies. This is the biggest single cause.</p></div>
<div class="card"><span class="n">02</span><h4>A sixth of the panel is chrome</h4><p>The title bar and button rail take 16.6% of the pixels. The title usually says "Pico Link". The rail draws boxes and letters for buttons that do nothing on that screen.</p></div>
<div class="card"><span class="n">03</span><h4>Labels shout, values whisper</h4><p>Settings rows are ALL CAPS in a light weight at the same size as their values. Nothing leads the eye, so every row reads as equally loud.</p></div>
<div class="card"><span class="n">04</span><h4>Lines do the work of space</h4><p>Every row has a full-width divider and the selection is a flat grey bar with a purple stub. Structure is drawn, not composed.</p></div>
<div class="card"><span class="n">05</span><h4>Home is mostly empty</h4><p>The connected Home uses the top left third and a meter ladder. The codec name is the hero, though it never changes; the number that does change is small.</p></div>
<div class="card"><span class="n">06</span><h4>Two products in one box</h4><p>The album views have colour, depth and a considered layout. Press a button and you fall back into a flat navy terminal. The contrast makes the menus look worse than they are.</p></div>
</div>

<h2 id="principles"><small>02 Principles</small>Five rules the recommended language follows</h2>
<div class="cards">
<div class="card"><span class="n">01</span><h4>The cover lights the room</h4><p>The blurred cover field sits behind every screen, not only the album views. With nothing playing, a fixed house field takes its place. Menus inherit the colour of the music.</p></div>
<div class="card"><span class="n">02</span><h4>One typeface, real weights</h4><p>Geist at seven sizes and two weights, anti-aliased. Hierarchy comes from size, weight and opacity. No second family, no capitals for emphasis.</p></div>
<div class="card"><span class="n">03</span><h4>The number that moves is the hero</h4><p>Bitrate, volume, time. The thing that changes gets the size; the thing that names it becomes a small tracked label above.</p></div>
<div class="card"><span class="n">04</span><h4>Soft panels, no rules</h4><p>Grouping is a faint lifted panel with a radius, or just space. Dividers are gone. Selection is a lifted row, not an inverted one.</p></div>
<div class="card"><span class="n">05</span><h4>Calm by construction</h4><p>Nothing slides or fades across the panel. Every change repaints a small fixed rectangle, so the 75&nbsp;MHz scan is never visible as motion.</p></div>
</div>

<h2 id="directions"><small>03 Options</small>Three directions on five key screens</h2>
<p>Same content, same hardware, same button positions. They differ in typeface, colour, depth and what they cost to build.</p>
""")
    P.append(direction("a", "A", "Field", "The album-cover look, everywhere. Anti-aliased Geist over the blurred cover field, soft lifted panels, sentence case, one accent taken from the cover.",
        [("Type", "Geist and Geist Mono, SIL OFL 1.1"), ("Colour", "Cover-derived field and accent; warm white ink; amber and red only for state"),
         ("Needs", "AA glyph atlas, alpha fills, the field as a general backdrop"), ("Cost", "Highest of the three: about 16 to 18 beads")], SHOTS))
    P.append(direction("b", "B", "Faceplate", "A hi-fi front panel. Serif names and titles, tracked small caps, hairlines and one brass accent on flat warm black. Editorial, quiet, a little formal.",
        [("Type", "Instrument Serif and Instrument Sans, SIL OFL 1.1"), ("Colour", "Flat: warm black, cream, brass. No gradients"),
         ("Needs", "AA glyph atlas only; no compositor change"), ("Cost", "Middle: about 10 to 12 beads")], SHOTS))
    P.append(direction("c", "C", "Instrument", "Test equipment. Condensed capitals, huge numerals, mono data, tick-mark meters, inverse-video selection, one signal orange on black.",
        [("Type", "Barlow Condensed and IBM Plex Mono, SIL OFL 1.1"), ("Colour", "Flat: black, white, orange"),
         ("Needs", "AA atlas shown here; the style survives 1-bit fonts, so it could ship with no blending at all"), ("Cost", "Lowest: about 7 to 9 beads")], SHOTS))
    P.append("""
<h2 id="recommendation"><small>04 Recommendation</small>Build A, in an order that pays early</h2>
<div class="rec"><p><b>Direction A, Field.</b> It is the only one that extends the thing you said you like. The album views stop being an island: the same field, type and panels run from Home to the deepest settings row, and the device changes colour with the music.</p>
<p>B is handsome on track titles but fights the content: most of what this device shows is model numbers and values, and a display serif makes <code>WH-1000XM5</code> fussy. It also has no answer for the album views beyond a frame. C is honest and cheap and would look right on a bench, but it reads as a tool, and it turns its back on the cover.</p>
<p>A costs the most, but two thirds of its look arrives in the first three build steps, which need no compositor work. If anti-aliased text over the field proves expensive on hardware, steps 1 to 3 on a flat dark ground are a complete, shippable result on their own.</p></div>

<h2 id="language"><small>05 Specification</small>The language</h2>
<div class="two"><div>
<h3>Type</h3>
<p>One family. Sizes are pixel sizes at the panel; each is one baked atlas. Sentence case everywhere except the 11px tracked label.</p>
<div class="tw"><table><tr><th>Role</th><th>Face</th><th>Used for</th></tr>
<tr><td>Hero</td><td>50 / 600, digits only</td><td>Bitrate, volume</td></tr>
<tr><td>Title</td><td>20 / 600</td><td>Track title in album views, wizard device name</td></tr>
<tr><td>Row</td><td>15 / 600</td><td>Device names, card title</td></tr>
<tr><td>Body</td><td>14 / 500</td><td>Setting rows and values</td></tr>
<tr><td>Chrome</td><td>13 / 500, 600</td><td>Status line, breadcrumb, artist</td></tr>
<tr><td>Meta</td><td>11 / 500</td><td>Row subtitles, hints, rail labels at 10</td></tr>
<tr><td>Label</td><td>11 / 600, caps, +1.2px</td><td>The one line above a hero number</td></tr>
<tr><td>Time</td><td>Geist Mono 10</td><td>Elapsed, remaining, counts, addresses</td></tr></table></div>
<p class="dim" style="margin-top:14px">Measured atlas size for all eight faces, ASCII plus Latin-1, 4 bits per pixel with tight boxes: <b>76 KB</b> of the 16 MB flash.</p>
</div>""")
    P.append(fig("a_specimen", "Type specimen", note="at panel resolution, 2&times;") + "</div>")
    P.append("""
<h3 style="margin-top:44px">Type, close up</h3>
<p>The same corner of Home at 5&times;. Left is today's 1-bit bitmap. Right is 16-level coverage blended into RGB565.</p>
<div class="gal">""" + fig("today_home", "Today, 5&times;", "old", scale=5, crop=(8, 22, 136, 72)) + fig("a_home", "Proposed, 5&times;", "new", scale=5, crop=(8, 36, 136, 106)) + """</div>

<h3 style="margin-top:44px">Colour</h3>
<p>The ground is never a flat colour: it is the cover field, capped at the luminance already agreed for the Split view (0.035 linear), so text contrast holds on any cover. With no cover, the house field is used at 0.02. Ink is one warm white at four opacities. The accent is computed from the cover and used for three things only: the hero label, the edit arrows and the current step.</p>
<div class="sw">
<div><i style="background:linear-gradient(135deg,#2a2440,#1a1a2e 50%,#2e2220)"></i><div>House field<span>generated, L &le; 0.020</span></div></div>
<div><i style="background:linear-gradient(135deg,#2a1338,#3a1626 55%,#101626)"></i><div>Cover field<span>generated, L &le; 0.035</span></div></div>
<div><i style="background:#f4f1ea"></i><div>Ink<span>#F4F1EA at 100 / 82 / 60 / 40%</span></div></div>
<div><i style="background:rgba(244,241,234,.11)"></i><div>Lift<span>ink at 6.5% panel, 11% selected</span></div></div>
<div><i style="background:#ac9fff"></i><div>House accent<span>#AC9FFF, no cover</span></div></div>
<div><i style="background:#ff9c8f"></i><div>Cover accent<span>hue of the cover, S &le; 0.58, V 1</span></div></div>
<div><i style="background:#ffba40"></i><div>Caution<span>#FFBA40 muted, meter 9 dB zone</span></div></div>
<div><i style="background:#ff6054"></i><div>Fault<span>#FF6054 faults, clip, forget</span></div></div>
<div><i style="background:#6ede96"></i><div>Connected<span>#6EDE96, one dot only</span></div></div>
</div>

<div class="two" style="margin-top:44px"><div>
<h3>Space and shape</h3>
<div class="tw"><table><tr><th>Token</th><th>Value</th></tr>
<tr><td>Grid</td><td>2px base; text margins at 14 and 20</td></tr>
<tr><td>Status line</td><td>24 rows, baseline at 17. Replaces the 16-row title bar</td></tr>
<tr><td>Rail</td><td>34px, unchanged, so labels stay beside the physical buttons. No boxes, no dividers; idle buttons are a 3px dot</td></tr>
<tr><td>Row pitch</td><td>29 for settings (7 rows), 42 for two-line rows (4 rows + footer)</td></tr>
<tr><td>Radii</td><td>Art 6, selection 8, panel 10, dialog 12, key cap 6</td></tr>
<tr><td>Meter</td><td>Two 3px rules, 32 segments, same zones and hold as today</td></tr></table></div>
</div><div>
<h3>Motion</h3>
<div class="tw"><table><tr><th>Event</th><th>What repaints</th><th>How</th></tr>
<tr><td>Focus moves</td><td>Two rows, about 58 lines</td><td>Cut</td></tr>
<tr><td>Value edited</td><td>One row</td><td>Cut</td></tr>
<tr><td>Knob turns on Home</td><td>Hero block, about 80 lines</td><td>Number, label and bar swap in place; reverts after 1.5 s</td></tr>
<tr><td>Level meter</td><td>9 lines</td><td>20 Hz</td></tr>
<tr><td>Progress</td><td>3 lines</td><td>1 Hz</td></tr>
<tr><td>Connect step</td><td>4 lines</td><td>Current segment alternates two opacities at 2 Hz</td></tr>
<tr><td>Screen change</td><td>Content area once</td><td>Cut. The field does not change between screens, so only ink moves</td></tr>
<tr><td>Track change</td><td>Full frame once</td><td>Cut when the new field is ready. No cross-fade: a fade is eight visible scans</td></tr></table></div>
</div></div>

<h2 id="screens"><small>06 Before and after</small>Direction A through the product</h2>
<p>Today on the left, from the emulator. Proposed on the right. Same states, same data, same buttons.</p>
""")
    for a in [
        ("Home, playing", "Bitrate is the hero and the codec is its label. The meter turns on its side and spans the width, which frees the right edge. The track gets a card with its cover. The title bar is gone; its row now carries the headphones' name, battery and volume.", "today_home", "a_home", ""),
        ("Volume", "Turning the knob swaps the hero in place: label, number and bar. Nothing else on the screen moves, and it reverts on its own.", "today_home_volume", "a_volume", ""),
        ("Home, not connected", "An empty state that says what to do next, in a sentence.", "today_home_nolink", "a_home_nolink", ""),
        ("Home, muted on the computer", "The reason takes the label's place in amber and the number dims. The meter is absent, as today.", "today_home_muted", "a_home_muted", ""),
        ("Home, faults", "The fault strip becomes a tinted panel with readable names. Glyph shapes and the counts keep their meaning.", "today_home_fault", "a_home_fault", ""),
        ("Menu", "Rows preview what is behind them, so the menu answers questions without being opened.", "today_menu", "a_menu", ""),
        ("Headphones", "Letter chips are dropped; they carried no information. Connection state is a green dot and a word. Shown while playing, so the field is the cover's.", "today_devices", "a_devices", ""),
        ("One pair of headphones", "Sentence-case labels, dimmed read-only rows, and the destructive row in red at the bottom. The row set is abbreviated here.", "today_devpage_240", "a_device", "240 face capture"),
        ("Effect editor", "The editable row shows arrows around its value in the accent colour. A thin scroll thumb replaces the cut-off last row as the cue that there is more.", "today_effect", "a_effect", ""),
        ("Settings", "Seven rows fit where today has seven and a half. The breadcrumb says where B goes.", "today_settings", "a_settings", ""),
        ("Pairing, scanning", "Two-line rows with the device class under the name. Signal bars are drawn with the same ink as the text.", "today_scan_240", "a_pair", "240 face capture"),
        ("Pairing, connecting", "The four stages the firmware already reports become a stepper, so progress is visible instead of a changing word.", "today_connecting", "a_connect", ""),
        ("Pairing, failed", "The failed stage is marked in red where it stopped. One line says why, one says what to do.", "today_failed", "a_failed", ""),
        ("Confirm", "A dialog panel over the field. The buttons repeat the rail, so either reading works. The A and B bindings drawn here are a suggestion; today this is a two-row list.", "today_confirm_240", "a_confirm", "240 face capture"),
        ("Album view, Split", "Already close. Rounded art with a keyline, anti-aliased type, the codec as a quiet chip, a rounded progress track.", "today_split", "a_split", ""),
        ("Album view, Cover", "The hard band under the title becomes a gradient scrim, so the art runs to the bottom edge.", "today_cover", "a_cover", ""),
    ]:
        P.append(pair(a[0], a[1], a[2], a[3], a[4]))
    P.append("""<h3 style="margin-top:54px">Other covers</h3><p>The field and the accent follow the art. A light cover is the hard case for contrast; the luminance cap handles it.</p><div class="gal">""" +
             fig("a_split_kiln", "Split, paused") + fig("a_split_paper", "Split, light cover") + fig("a_cover_kiln", "Cover") + fig("a_home_paused", "Home, paused") + "</div>")
    P.append("""
<h2 id="small-face"><small>07 Pimoroni board</small>The 240 face</h2>
<p>The same rules on 240&times;240 at RGB565. The field dithers more visibly at 16 bits, which is why this board is not where the look is judged. The Home card drops its thumbnail to keep the title readable.</p>
<div class="gal">""" + fig("today_home_240", "Today", "old") + fig("a_home_240", "Proposed") + fig("today_split_240", "Today", "old") + fig("a_split_240", "Proposed") + fig("a_settings_240", "Proposed") + fig("a_pair_240", "Proposed") + """</div>

<h2 id="cost"><small>08 Build</small>What it costs and the order to build it</h2>
<p class="wide">Bead counts are estimates from reading <code>core/src/render</code>; CPU figures are estimates until measured on the board. Flash figures are measured from the mock generator. Each step ends in something you can look at on the custom board.</p>
<div class="tw"><table>
<tr><th>#</th><th>Step</th><th>What changes</th><th class="num">Beads</th><th>Flash / CPU</th><th>Risk</th></tr>
<tr><td>1</td><td>Anti-aliased type</td><td>A host tool bakes Geist into 4-bit atlases. A small renderer in <code>core</code> blends glyphs into the RGB565 framebuffer, which it can read back. Swap the eight roles in <code>theme::font</code>. Flat background, layouts untouched.</td><td class="num">3</td><td>76 KB. About 1 ms for a full screen of text (estimate)</td><td>Low. Row heights are tuned to Helvetica metrics; some fixtures shift</td></tr>
<tr><td>2</td><td>Tokens and chrome</td><td>New palette, sentence-case labels, rounded lifted selection, no dividers, status line in place of the title bar, quiet rail with key caps.</td><td class="num">3</td><td>Rounded fills need per-pixel alpha at corners only</td><td>Low</td></tr>
<tr><td>3</td><td>Home</td><td>Hero number with label, horizontal meter, track card with thumbnail, volume in place, empty and muted states, fault panel.</td><td class="num">3</td><td>Thumbnail: 66&times;66 scaled from the 160 tile already in PSRAM</td><td>Medium. Home is the most tested screen; the fault and banner rules must carry over</td></tr>
<tr><td>4</td><td>The field everywhere</td><td>The navigator owns a backdrop: cover field or house field, plus soft panel lifts, composed and dithered by the existing line compositor. Text blends against a backdrop sampler instead of a flat colour.</td><td class="num">3-4</td><td>Field is about 2 KB SRAM. A moved selection recomposes two rows of backdrop (estimate under 2 ms)</td><td>Highest. Needs a Fern design first, and a hardware look at scrolling a list over the field</td></tr>
<tr><td>5</td><td>Wizard and dialogs</td><td>Connect stepper, failure wording, confirm dialog, scan rows.</td><td class="num">2</td><td>None</td><td>Low</td></tr>
<tr><td>6</td><td>Album views</td><td>Rounded art corners and keyline in the compositor, gradient scrim, codec chip, new type.</td><td class="num">1-2</td><td>Corner blend is 4 &times; 36 pixels</td><td>Low</td></tr>
<tr><td>7</td><td>240 face and fixtures</td><td>Width-conditional layouts, regenerate every committed screenshot, zoomed review, one pass on both boards.</td><td class="num">1-2</td><td>None</td><td>Low</td></tr>
</table></div>
<p class="wide" style="margin-top:18px">Total: about 16 to 18 beads. Steps 1 to 3 need no compositor change and deliver most of the visible improvement. Step 4 is the one that makes it feel like one product, and the one to stop before if the hardware says no.</p>

<h2 id="not-real"><small>09 Honesty</small>What the mockups show that is not real</h2>
<div class="warn"><ul>
<li><b>Nothing here has run on the device.</b> These are pictures from a Python generator, not the Rust renderer. The pixel values are what the panel could be sent; the panel's gamma, viewing angle and backlight are not modelled.</li>
<li><b>Text over the field is the unproven part.</b> Today the framebuffer holds a key colour where the field shows, and the compositor fills it in. Anti-aliased text needs to know the colour under it. The mockups assume a sampler that provides it. That is a design task, not a known quantity.</li>
<li><b>CPU costs are estimates.</b> Only the atlas size is measured. The repaint line counts in the motion table come from the layouts, not from a trace.</li>
<li><b>Motion is described, not shown.</b> There are no animations on this page. Whether a cut feels abrupt on the real panel has to be judged on the board.</li>
<li><b>Covers are synthetic.</b> Three drawn covers stand in for real artwork. Busy photographic covers will give flatter, greyer fields than these.</li>
<li><b>Some data is assumed.</b> The battery icon depends on the HFP battery work on the custom board. Device class under a scan result uses the class-of-device the scan already filters on. Menu row previews (current headphones, current effect) are new.</li>
<li><b>Three "today" captures are from the 240 face</b> because no 320 fixture exists for that state. They are labelled.</li>
<li><b>The rail keeps its 34px and four slot positions</b> on the assumption that the labels line up with the physical buttons on the custom board. If they do not, the rail can go and the hints can move to the bottom edge.</li>
</ul></div>

<h2 id="decisions"><small>10 For you</small>Decisions needed</h2>
<ol class="dec">
<li><b>Direction.</b> A, B or C. My recommendation is A.</li>
<li><b>The field behind menus.</b> Should settings and lists sit on the cover field while music plays (as drawn), or always on the neutral house field, keeping the cover's colour for Home and the album views only?</li>
<li><b>Bitrate as the hero.</b> Home leads with <code>990 kbps</code> and labels it LDAC. Today it leads with the codec. Under Adaptive the number moves, which is the argument for it; if you would rather the codec stays large, the layout swaps cleanly.</li>
<li><b>The horizontal Home meter.</b> It replaces the vertical ladder that was designed with some care. The dBFS behaviour is unchanged. Say so if the ladder should stay.</li>
<li><b>Accent from the cover.</b> It makes each album feel different, and it means the accent is never a brand colour. The alternative is the fixed lilac everywhere.</li>
<li><b>Typeface.</b> Geist is proposed. Any OFL sans drops into the same atlas pipeline, so this can be changed after step 1 at the cost of a re-bake and a fixture pass.</li>
<li><b>Where to stop.</b> Steps 1 to 3 first and judge on the board, or commit to all seven now.</li>
</ol>
</main></body></html>""")
    open(OUTF, "w").write("".join(P))

page()
print(os.path.getsize(OUTF))
