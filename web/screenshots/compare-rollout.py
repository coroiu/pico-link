#!/usr/bin/env python3
"""Pixel-compare two rollout shot dirs (bead pico-link-e5td.1). Usage: compare-rollout.py <before> <after>
Prints per-screen differing-pixel count and the bounding box of the differences; exit 1 on a size mismatch or a
missing shot. Pass --tol N to ignore per-channel deltas <= N (default 0)."""
import sys, os
from PIL import Image, ImageChops
args = [a for a in sys.argv[1:] if not a.startswith("--")]
tol = int(sys.argv[sys.argv.index("--tol") + 1]) if "--tol" in sys.argv else 0
if "--tol" in sys.argv: args.remove(str(tol))
a_dir, b_dir = args
bad = 0
for f in sorted(os.listdir(a_dir)):
    if not f.endswith((".png", ".jpg")): continue
    p = os.path.join(b_dir, f)
    if not os.path.exists(p): print(f, "MISSING"); bad = 1; continue
    a, b = Image.open(os.path.join(a_dir, f)).convert("RGB"), Image.open(p).convert("RGB")
    if a.size != b.size: print(f, "SIZE", a.size, b.size); bad = 1; continue
    d = ImageChops.difference(a, b).convert("L").point(lambda v: 255 if v > tol else 0)
    n = sum(1 for v in d.getdata() if v)
    print(f, n, d.getbbox() if n else "-")
sys.exit(bad)
