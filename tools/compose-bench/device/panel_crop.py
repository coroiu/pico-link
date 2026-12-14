#!/usr/bin/env python3
"""usage: panel_crop.py <in.png> <out.png> -- crop webcam still to the panel, 4x nearest."""
import sys
from PIL import Image
im = Image.open(sys.argv[1]).crop((850, 550, 1060, 740))
im.resize((im.width * 4, im.height * 4), Image.NEAREST).save(sys.argv[2])
