"""Run: python3 -m unittest discover -s tools/tests -v"""
import importlib.util
import json
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest

TOOLS = pathlib.Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("mk", TOOLS / "make-firmware-manifest.py")
mk = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(mk)

SAMPLE = """# Changelog

Intro text with a `## [9.9.9]` mention and - a dash.

## [1.2.0] - 2026-01-02

### Added
- First thing.
- Second thing that
  wraps onto a line.

### Fixed
- A bug.

## [1.1.0]

### Changed
- Only one.

## Unreleased

### Added
- Not a release.

## [1.0.0] - 2025-12-01

### Added
"""


class Parse(unittest.TestCase):
    def test_releases_sections_items(self):
        r = mk.parse_changelog(SAMPLE)
        self.assertEqual([e["version"] for e in r], ["1.2.0", "1.1.0"])
        self.assertEqual(r[0]["date"], "2026-01-02")
        self.assertNotIn("date", r[1])
        self.assertEqual([s["title"] for s in r[0]["sections"]], ["Added", "Fixed"])
        self.assertEqual(r[0]["sections"][0]["items"], ["First thing.", "Second thing that wraps onto a line."])

    def test_empty_release_and_unreleased_are_dropped(self):
        r = mk.parse_changelog(SAMPLE)
        self.assertNotIn("1.0.0", [e["version"] for e in r])
        self.assertNotIn("Not a release.", json.dumps(r))

    def test_empty_text(self):
        self.assertEqual(mk.parse_changelog(""), [])

    def test_repo_changelog_parses_and_has_no_internal_jargon(self):
        r = mk.parse_changelog((mk.ROOT / "CHANGELOG.md").read_text())
        versions = [e["version"] for e in r]
        # Newest first; the released history stays in order whatever sits above it.
        self.assertIn("0.18.0", versions)
        self.assertEqual(versions[versions.index("0.18.0") :][:2], ["0.18.0", "0.17.2"])
        self.assertNotRegex(json.dumps(r), r"pico-link-|\b[a-z0-9]{4}\.\d+\b")


class Cli(unittest.TestCase):
    def make(self, changelog):
        with tempfile.TemporaryDirectory() as d:
            dist = pathlib.Path(d)
            for name in (*mk.BOARDS.values(), mk.LICENSES):
                (dist / name).write_bytes(b"x")
            args = [sys.executable, str(TOOLS / "make-firmware-manifest.py"), "--release", "v1.2.0"]
            if changelog:
                args += ["--changelog", str(changelog)]
            subprocess.run(args + [str(dist)], check=True, capture_output=True)
            return json.loads((dist / "firmware-manifest.json").read_text())

    def test_embeds_changelog(self):
        with tempfile.TemporaryDirectory() as d:
            p = pathlib.Path(d) / "C.md"
            p.write_text(SAMPLE)
            m = self.make(p)
        self.assertEqual([e["version"] for e in m["changelog"]], ["1.2.0", "1.1.0"])

    def test_missing_changelog_leaves_key_out(self):
        m = self.make(pathlib.Path("/nonexistent/CHANGELOG.md"))
        self.assertNotIn("changelog", m)
        self.assertEqual(m["release"], "v1.2.0")


def fake_esp_src(d, version="pl-ctrl 1.1.0 b3000000 sco1"):
    """A directory shaped like the CI esp32-controller artifact; the app carries esp_app_desc_t."""
    src = pathlib.Path(d)
    app = bytearray(0x200)
    app[0] = 0xE9
    struct.pack_into("<I", app, 0x20, 0xABCD5432)
    for off, text in ((0x30, version), (0x50, "controller_hci_uart"), (0x90, "v5.4")):
        app[off:off + len(text)] = text.encode()
    (src / "esp32-controller.bin").write_bytes(bytes(app))
    (src / "esp32-bootloader.bin").write_bytes(b"boot")
    (src / "esp32-partition-table.bin").write_bytes(b"table")
    for name in (*mk.ESP32_EXTRAS, mk.ESP32_LICENSES):
        (src / name).write_bytes(b"x")
    return src


class Esp32Version(unittest.TestCase):
    """The manifest's esp32.version is read from the image itself (bead pico-link-hf74)."""

    def test_version_comes_from_the_image(self):
        with tempfile.TemporaryDirectory() as d:
            entry = mk.esp32_entry(fake_esp_src(d), 3_000_000)
        self.assertEqual(entry["version"], "pl-ctrl 1.1.0 b3000000 sco1")
        self.assertEqual((entry["hci_baud"], entry["sco"]), (3_000_000, 1))

    def test_version_baud_must_match_rp_build(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(SystemExit):
                mk.esp32_entry(fake_esp_src(d), 921_600)

    def test_unparseable_version_refused(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(SystemExit):
                mk.esp32_entry(fake_esp_src(d, "v5.4-dirty"), 3_000_000)

    def test_add_esp32_writes_version_only_for_approved_image(self):
        with tempfile.TemporaryDirectory() as d, tempfile.TemporaryDirectory() as o:
            src, dest = fake_esp_src(d), pathlib.Path(o)
            (dest / "firmware-manifest.json").write_text(json.dumps({"boards": {"pico_link_hw": {}}}))
            entry = mk.esp32_entry(src, mk.rp_hci_baud())
            listing = pathlib.Path(o) / "approved"
            listing.write_text("".join(f"{s['sha256']}  {s['file']}\n" for s in entry["segments"]))
            saved = mk.APPROVED
            try:
                mk.APPROVED = listing
                mk.add_esp32(src, dest)
                m = json.loads((dest / "firmware-manifest.json").read_text())
                self.assertEqual(m["boards"]["pico_link_hw"]["esp32"]["version"], "pl-ctrl 1.1.0 b3000000 sco1")
                # A different image (different version) is not in the list: not published.
                (dest / "firmware-manifest.json").write_text(json.dumps({"boards": {"pico_link_hw": {}}}))
                other = fake_esp_src(tempfile.mkdtemp(), "pl-ctrl 1.2.0 b3000000 sco1")
                mk.add_esp32(other, dest)
                m = json.loads((dest / "firmware-manifest.json").read_text())
                self.assertNotIn("esp32", m["boards"]["pico_link_hw"])
            finally:
                mk.APPROVED = saved


class ReleaseNotesTest(unittest.TestCase):
    def _cl(self, d):
        p = pathlib.Path(d) / "CHANGELOG.md"
        p.write_text(SAMPLE, encoding="utf-8")
        return p

    def test_body_without_heading(self):
        with tempfile.TemporaryDirectory() as d:
            out = mk.release_notes(self._cl(d), "v1.2.0")
        self.assertTrue(out.startswith("### Added\n- First thing.\n- Second thing that wraps onto a line.\n"))
        self.assertIn("### Fixed\n- A bug.", out)
        self.assertNotIn("## [", out)
        self.assertNotIn("1.1.0", out)

    def test_missing_version_fails(self):
        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(SystemExit):
                mk.release_notes(self._cl(d), "v7.7.7")

    def test_missing_file_fails(self):
        with self.assertRaises(SystemExit):
            mk.release_notes(pathlib.Path("/nonexistent/CHANGELOG.md"), "v1.2.0")

if __name__ == "__main__":
    unittest.main()
