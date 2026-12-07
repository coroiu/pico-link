#!/usr/bin/env python3
"""Writes firmware-manifest.json for a release (bead pico-link-zj1c.7).

Read by web/src/update/sources.ts and tools/fetch-firmware-release.py.
Usage: make-firmware-manifest.py --release v1.2.3 DIR
DIR holds the release UF2s; the manifest is written into it.
"""
import argparse
import hashlib
import json
import pathlib

# Board id (web/src/update/binaryInfo.ts BoardId) -> release asset name.
# Release builds only: the debug UF2 is never offered by the web.
BOARDS = {
    "pimoroni_plus2w": "pico_link.uf2",
    "pico_link_hw": "pico_link-hw.uf2",
}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", required=True, help="release tag; also the embedded firmware version")
    parser.add_argument("dir", type=pathlib.Path)
    args = parser.parse_args()
    if not args.release:
        parser.error("--release must not be empty")

    boards = {}
    for board, name in BOARDS.items():
        data = (args.dir / name).read_bytes()  # a missing board fails the release
        if not data:
            parser.error(f"{name} is empty")
        boards[board] = {
            "file": name,
            "sha256": hashlib.sha256(data).hexdigest(),
            "size": len(data),
            "version": args.release,
        }
    out = args.dir / "firmware-manifest.json"
    out.write_text(json.dumps({"release": args.release, "boards": boards}, indent=2) + "\n")
    print(out.read_text(), end="")


if __name__ == "__main__":
    main()
