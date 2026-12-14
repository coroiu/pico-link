#!/usr/bin/env python3
"""usage: grain.py img.png... -- high-frequency noise metric on the panel region (crop 760,520..1000,560, blank-ish area)."""
import sys, numpy as np
from PIL import Image, ImageFilter
for f in sys.argv[1:]:
    im = Image.open(f).convert("L").crop((730, 600, 1000, 680))
    a = np.asarray(im, float); b = np.asarray(im.filter(ImageFilter.GaussianBlur(2)), float)
    print(f"{f}: grain={np.std(a-b):.2f}")
