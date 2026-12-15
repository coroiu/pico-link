#!/usr/bin/env python3
"""Writes firmware-manifest.json for a release (bead pico-link-zj1c.7).

Read by web/src/update/sources.ts and tools/fetch-firmware-release.py.
Usage: make-firmware-manifest.py --release v1.2.3 [--changelog CHANGELOG.md] DIR
DIR holds the release UF2s and the licence bundle; the manifest is written into it.
The "changelog" key carries the parsed CHANGELOG.md (bead pico-link-isl3); the web
wizard shows the entries between the installed and the new version. Optional: a
missing or empty file just leaves the key out.

       make-firmware-manifest.py --add-esp32 SRC DIR
SRC is the CI `esp32-controller` artifact. If its images are listed in
firmware/esp32-controller/approved.sha256, copies them into DIR, swaps in the
licence bundle with the ESP32 section and adds the `esp32` manifest entry.
Writes nothing unless every check passes.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re
import shutil
import struct
import sys

# Board id (web/src/update/binaryInfo.ts BoardId) -> release asset name.
# Release builds only: the debug UF2 is never offered by the web.
BOARDS = {
    "pimoroni_plus2w": "pico_link.uf2",
    "pico_link_hw": "pico_link-hw.uf2",
    "pico2_w": "pico_link-pico2w.uf2",
}
# Made by tools/make-license-bundle.py; the web must serve it beside the UF2s.
LICENSES = "pico-link-licenses.txt"

ROOT = pathlib.Path(__file__).resolve().parent.parent
CHANGELOG = ROOT / "CHANGELOG.md"
# Newest releases kept in the manifest; older ones are no use to a wizard run.
CHANGELOG_MAX_RELEASES = 30
APPROVED = ROOT / "firmware/esp32-controller/approved.sha256"
RP_BAUD_HEADER = ROOT / "firmware/src/bt_transport_esp32.h"
# Flash offset -> asset, as in ESP-IDF's flash_args for this project.
ESP32_SEGMENTS = (
    (0x1000, "esp32-bootloader.bin"),
    (0x8000, "esp32-partition-table.bin"),
    (0x10000, "esp32-controller.bin"),
)
ESP32_EXTRAS = ("esp32-flash_args", "esp32-sdkconfig", "esp32-SHA256SUMS", "esp32-MD5SUMS")
ESP32_LICENSES = "licenses-with-esp32.txt"


_HEADING = re.compile(r"##\s+\[?v?(\d+\.\d+\.\d+[0-9A-Za-z.-]*)\]?(?:\s+-\s+(\d{4}-\d{2}-\d{2}))?\s*")


def parse_changelog(text: str) -> list[dict]:
    """Keep a Changelog markdown -> [{version, date?, sections: [{title, items}]}], newest first.

    `## [x.y.z] - date` opens a release, `### Title` a section, `- item` an item
    (indented continuation lines join the item). Anything else is ignored, and
    a release with no items is dropped."""
    releases: list[dict] = []
    release = section = None
    for line in text.splitlines():
        if line.startswith("## "):
            m = _HEADING.fullmatch(line)
            section = None
            release = None
            if m:
                release = {"version": m.group(1), "sections": []}
                if m.group(2):
                    release["date"] = m.group(2)
                releases.append(release)
        elif line.startswith("### ") and release is not None:
            section = {"title": line[4:].strip(), "items": []}
            if section["title"]:
                release["sections"].append(section)
            else:
                section = None
        elif section is not None and re.match(r"[-*] \S", line):
            section["items"].append(line[2:].strip())
        elif section is not None and section["items"] and re.match(r"\s+\S", line):
            section["items"][-1] += " " + line.strip()
    out = []
    for r in releases:
        r["sections"] = [s for s in r["sections"] if s["items"]]
        if r["sections"]:
            out.append(r)
    return out[:CHANGELOG_MAX_RELEASES]


def read_changelog(path: pathlib.Path, release: str) -> list[dict]:
    if not path.is_file():
        print(f"::warning::no changelog at {path}; manifest has no notes")
        return []
    entries = parse_changelog(path.read_text(encoding="utf-8"))
    if not any(e["version"] == release.lstrip("v") for e in entries):
        print(f"::warning::{path.name} has no entry for {release}")
    return entries


def release_notes(path: pathlib.Path, release: str) -> str:
    """Markdown body of the CHANGELOG entry for `release` (no heading). Raises
    SystemExit if the file or the entry is missing, so a release is never published blank."""
    if not path.is_file():
        raise SystemExit(f"error: no changelog at {path}")
    version = release.lstrip("v")
    for entry in parse_changelog(path.read_text(encoding="utf-8")):
        if entry["version"] == version:
            blocks = ["### " + s["title"] + "\n" + "\n".join("- " + i for i in s["items"]) for s in entry["sections"]]
            return "\n\n".join(blocks) + "\n"
    raise SystemExit(f"error: {path.name} has no section with items for {version}")


def rp_hci_baud() -> int | None:
    """The HCI baud the released pico_link_hw UF2 uses (built with no override)."""
    m = re.search(r"^#define PL_ESP32_HCI_BAUD (\d+)$", RP_BAUD_HEADER.read_text(), re.M)
    return int(m.group(1)) if m else None


def esp32_entry(src: pathlib.Path, rp_baud: int) -> dict:
    segments = []
    for offset, name in ESP32_SEGMENTS:
        data = (src / name).read_bytes()
        if not data:
            raise SystemExit(f"{name} is empty")
        segments.append({
            "offset": offset,
            "file": name,
            "size": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "md5": hashlib.md5(data).hexdigest(),
        })
    # esp_app_desc_t follows the image and first segment headers (offset 0x20).
    app = (src / "esp32-controller.bin").read_bytes()
    if len(app) < 0x120 or app[0] != 0xE9 or struct.unpack_from("<I", app, 0x20)[0] != 0xABCD5432:
        raise SystemExit("esp32-controller.bin has no ESP32 app description")

    def text(offset: int) -> str:
        return app[offset:offset + 32].split(b"\0")[0].decode("ascii")

    version, project, idf = text(0x30), text(0x50), text(0x90)
    if project != "controller_hci_uart":
        raise SystemExit(f"unexpected ESP32 project {project!r}")
    m = re.fullmatch(r"pl-ctrl \d+\.\d+\.\d+ b(\d+) sco(\d+)", version)
    if not m:
        raise SystemExit(f"unparseable ESP32 version {version!r}")
    baud = int(m.group(1))
    if baud != rp_baud:
        raise SystemExit(f"ESP32 baud {baud} does not match the RP2350 build's {rp_baud}")
    return {"version": version, "hci_baud": baud, "sco": int(m.group(2)), "idf": idf, "segments": segments}


def approved(entry: dict, listing: str) -> bool:
    pairs = {tuple(line.split()) for line in listing.splitlines() if line.strip() and not line.startswith("#")}
    return all((s["sha256"], s["file"]) in pairs for s in entry["segments"])


def add_esp32(src: pathlib.Path, dest: pathlib.Path) -> None:
    baud = rp_hci_baud()
    if baud is None:
        raise SystemExit(f"no PL_ESP32_HCI_BAUD in {RP_BAUD_HEADER}")
    entry = esp32_entry(src, baud)
    if not approved(entry, APPROVED.read_text()):
        hashes = ", ".join(f"{s['file']} {s['sha256']}" for s in entry["segments"])
        print(f"::warning::ESP32 image not in approved.sha256, not published: {hashes}")
        return
    for name in (*ESP32_EXTRAS, ESP32_LICENSES):
        if not (src / name).read_bytes():
            raise SystemExit(f"{name} is empty")
    manifest_path = dest / "firmware-manifest.json"
    manifest = json.loads(manifest_path.read_text())
    manifest["boards"]["pico_link_hw"]["esp32"] = entry
    for name in (*(s["file"] for s in entry["segments"]), *ESP32_EXTRAS):
        shutil.copyfile(src / name, dest / name)
    shutil.copyfile(src / ESP32_LICENSES, dest / LICENSES)
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    print(manifest_path.read_text(), end="")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--release", help="release tag; also the embedded firmware version")
    mode.add_argument("--add-esp32", type=pathlib.Path, metavar="SRC")
    mode.add_argument("--notes", metavar="TAG", help="print the CHANGELOG body for TAG (GitHub release notes); fails if absent")
    parser.add_argument("--changelog", type=pathlib.Path, default=CHANGELOG, help="CHANGELOG.md to embed (default: the repo's)")
    parser.add_argument("dir", type=pathlib.Path, nargs="?")
    args = parser.parse_args()
    if args.notes:
        sys.stdout.write(release_notes(args.changelog, args.notes))
        return
    if args.dir is None:
        parser.error("DIR is required")
    if args.add_esp32:
        add_esp32(args.add_esp32, args.dir)
        return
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
    # The web refuses an ESP32 image whose baud differs from this.
    baud = rp_hci_baud()
    if baud is None:
        print(f"::warning::no PL_ESP32_HCI_BAUD in {RP_BAUD_HEADER}; manifest has no hci_baud")
    else:
        boards["pico_link_hw"]["hci_baud"] = baud
    if not (args.dir / LICENSES).read_bytes():  # no binaries without their licences
        parser.error(f"{LICENSES} is empty")
    out = args.dir / "firmware-manifest.json"
    manifest = {"release": args.release, "boards": boards, "licenses": LICENSES}
    changelog = read_changelog(args.changelog, args.release)
    if changelog:
        manifest["changelog"] = changelog
    out.write_text(json.dumps(manifest, indent=2) + "\n")
    print(out.read_text(), end="")


if __name__ == "__main__":
    main()
