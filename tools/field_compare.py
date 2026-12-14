#!/usr/bin/env python3
"""3x side-by-side sheets of the direction A fixtures against their mockups.

    python3 tools/field_compare.py OUT_DIR [name ...]

Writes OUT_DIR/<set>/<name>.png for every field-screenshots PNG that has a
mockup: fixture | mock | difference (amplified 4x). Needs Pillow.
"""

import pathlib
import sys

from PIL import Image, ImageChops, ImageDraw

ROOT = pathlib.Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "field-screenshots"
MOCKS = ROOT / ".planning" / "design" / "mockups" / "2026-12-08-design-language"
ZOOM = 3
GAP = 12


def sheet(fixture: Image.Image, mock: Image.Image) -> Image.Image:
    diff = ImageChops.difference(fixture, mock).point(lambda v: min(255, v * 4))
    w, h = fixture.width * ZOOM, fixture.height * ZOOM
    out = Image.new("RGB", (w * 3 + GAP * 2, h + 20), (255, 255, 255))
    draw = ImageDraw.Draw(out)
    for i, (label, im) in enumerate((("fixture", fixture), ("mock", mock), ("diff x4", diff))):
        x = i * (w + GAP)
        draw.text((x + 4, 4), label, fill=(0, 0, 0))
        out.paste(im.resize((w, h), Image.NEAREST), (x, 20))
    return out


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    out_root, wanted = pathlib.Path(sys.argv[1]), set(sys.argv[2:])
    written = 0
    for path in sorted(FIXTURES.glob("*/*.png")):
        mock_path = MOCKS / path.name
        if (wanted and path.stem not in wanted) or not mock_path.exists():
            continue
        fixture, mock = Image.open(path).convert("RGB"), Image.open(mock_path).convert("RGB")
        if fixture.size != mock.size:
            continue
        target = out_root / path.parent.name / path.name
        target.parent.mkdir(parents=True, exist_ok=True)
        sheet(fixture, mock).save(target)
        print(target)
        written += 1
    if not written:
        print("nothing to compare", file=sys.stderr)
    return 0 if written else 1


if __name__ == "__main__":
    sys.exit(main())
