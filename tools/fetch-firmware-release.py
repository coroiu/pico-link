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

MANIFEST = "firmware-manifest.json"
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


if __name__ == "__main__":
    main()
