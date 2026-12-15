"""Run: python3 -m unittest discover -s tools/tests -v"""
import importlib.util
import json
import pathlib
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
        self.assertEqual([e["version"] for e in r][:2], ["0.18.0", "0.17.2"])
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


if __name__ == "__main__":
    unittest.main()
