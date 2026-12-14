#!/usr/bin/env python3
"""Compare compose_bench runs (bead pico-link-ey4q).

usage: ab.py BASE.tsv[,BASE2.tsv...] VARIANT.tsv[,VARIANT2.tsv...]

Each side is one or more `compose_bench --tsv` outputs of the same build. A
case's figure is the median of its per-run medians; the spread is the range of
those medians over the figure. Giving the same build on both sides (different
runs) is the control that shows the noise floor.
"""
import statistics
import sys


def load(paths):
    runs = {}
    for path in paths.split(","):
        for line in open(path):
            parts = line.rstrip("\n").split("\t")
            if len(parts) >= 2:
                runs.setdefault(parts[0], []).append(float(parts[1]))
    return runs


def main():
    base, variant = load(sys.argv[1]), load(sys.argv[2])
    print(f"{'case':<34} {'base us':>9} {'var us':>9} {'delta':>8}  {'spread b/v':>12}")
    for name, b in base.items():
        v = variant.get(name)
        if not v:
            continue
        mb, mv = statistics.median(b), statistics.median(v)
        sb, sv = (max(b) - min(b)) / mb * 100, (max(v) - min(v)) / mv * 100
        print(f"{name:<34} {mb / 1e3:>9.1f} {mv / 1e3:>9.1f} {(mv / mb - 1) * 100:>+7.1f}%  {sb:>5.1f}/{sv:<5.1f}%")


if __name__ == "__main__":
    main()
