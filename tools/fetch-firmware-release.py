#!/usr/bin/env python3
"""Copies the newest firmware release into the web site (bead pico-link-zj1c.7).

GitHub release assets send no CORS headers, so the web installer can only read
them from its own origin. Uses `gh` (GH_TOKEN, GH_REPO from the environment).
Usage: fetch-firmware-release.py DEST

Takes the newest vX.Y.Z release that has a manifest. If none has one, that is not
an error: the site then offers the file picker only. A failing `gh` or a bad download IS an error, so
the previous deployment (with its firmware) stays up.
"""
from __future__ import annotations

import hashlib
import json
import pathlib
import re
import subprocess
import sys
from collections.abc import Callable

MANIFEST = "firmware-manifest.json"
# Hardware-checked ESP32 controller images (sha256sum format). The web page reads
# the copy written beside the manifest as its own second gate (bead pico-link-zj1c.18).
ROOT = pathlib.Path(__file__).resolve().parent.parent
APPROVED = ROOT / "firmware/esp32-controller/approved.sha256"
APPROVED_COPY = "esp32-approved.sha256"
# Firmware tags only: helper-v* releases share the repo (and hold "Latest").
TAG = re.compile(r"v(\d+)\.(\d+)\.(\d+)")


def gh(*args: str) -> str:
    return subprocess.run(["gh", "release", *args], check=True, capture_output=True, text=True).stdout


def release_tags() -> list[str]:
    """Published firmware releases, newest version first."""
    releases = json.loads(gh("list", "--limit", "200", "--json", "tagName,isPrerelease,isDraft"))
    found = []
    for r in releases:
        m = TAG.fullmatch(r["tagName"])
        if m and not r["isPrerelease"] and not r["isDraft"]:
            found.append((tuple(map(int, m.groups())), r["tagName"]))
    return [tag for _, tag in sorted(found, reverse=True)]


def has_manifest(tag: str) -> bool:
    return any(a["name"] == MANIFEST for a in json.loads(gh("view", tag, "--json", "assets"))["assets"])


def approved_pairs(listing: str) -> set[tuple[str, str]]:
    pairs = set()
    for line in listing.splitlines():
        parts = line.split()
        if parts and not line.lstrip().startswith("#") and len(parts) == 2:
            pairs.add((parts[0].lower(), parts[1].lstrip("*")))
    return pairs


def publish_esp32(manifest: dict, dest: pathlib.Path, download: Callable[[str], pathlib.Path], listing: str) -> bool:
    """Keeps an `esp32` manifest entry, and copies its files into the site, only if
    EVERY segment's (sha256, file) is in the approved list. Otherwise the entry is
    removed from `manifest` and no ESP32 file is downloaded. Returns whether it was published.
    The caller writes `manifest` back."""
    pairs = approved_pairs(listing)
    keep = True
    for board in manifest["boards"].values():
        entry = board.get("esp32")
        if entry is None:
            continue
        segments = entry.get("segments") or []
        ok = bool(segments) and all((str(s.get("sha256", "")).lower(), s.get("file")) in pairs for s in segments)
        for s in segments:
            if pathlib.Path(str(s.get("file"))).name != s.get("file"):
                sys.exit(f"Bad file name in manifest: {s.get('file')!r}")
        if not ok:
            del board["esp32"]
            print("ESP32 controller is not in approved.sha256; not published")
            keep = False
            continue
        for s in segments:
            data = download(s["file"]).read_bytes()
            if hashlib.sha256(data).hexdigest() != s["sha256"].lower() or len(data) != s["size"]:
                sys.exit(f"{s['file']} does not match the manifest")
            print(f"ESP32 {s['file']} ({len(data)} bytes)")
        (dest / APPROVED_COPY).write_text(listing)
    return keep


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    tag = next((t for t in release_tags() if has_manifest(t)), None)
    if tag is None:
        print(f"No firmware release with a {MANIFEST}; the site ships without firmware.")
        return

    dest = pathlib.Path(sys.argv[1])
    dest.mkdir(parents=True, exist_ok=True)

    def download(name: str) -> pathlib.Path:
        gh("download", tag, "--pattern", name, "--dir", str(dest), "--clobber")
        return dest / name

    manifest = json.loads(download(MANIFEST).read_text())
    # Releases made before the licence bundle existed have no "licenses" key.
    licenses = manifest.get("licenses")
    if licenses is not None:
        if pathlib.Path(licenses).name != licenses:
            sys.exit(f"Bad file name in manifest: {licenses!r}")
        if not download(licenses).stat().st_size:
            sys.exit(f"{licenses} is empty")
    for entry in manifest["boards"].values():
        name = entry["file"]
        if pathlib.Path(name).name != name:
            sys.exit(f"Bad file name in manifest: {name!r}")
        data = download(name).read_bytes()
        if hashlib.sha256(data).hexdigest() != entry["sha256"]:
            sys.exit(f"{name} does not match the manifest sha256")
        print(f"{tag}: {name} ({len(data)} bytes)")
    # Unapproved ESP32 entries are stripped from the served manifest and their files never copied.
    publish_esp32(manifest, dest, download, APPROVED.read_text())
    # Keys this tool does not know (e.g. "changelog", bead pico-link-isl3) pass through unchanged.
    (dest / MANIFEST).write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    main()
