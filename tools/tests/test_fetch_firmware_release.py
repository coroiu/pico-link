"""Run: python3 -m unittest discover -s tools/tests -v"""
import hashlib
import importlib.util
import pathlib
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("fetch", pathlib.Path(__file__).resolve().parents[1] / "fetch-firmware-release.py")
fetch = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fetch)

FILES = {"esp32-bootloader.bin": b"boot", "esp32-partition-table.bin": b"table", "esp32-controller.bin": b"app" * 10}


def manifest():
    segs = [{"offset": o, "file": n, "size": len(FILES[n]), "sha256": hashlib.sha256(FILES[n]).hexdigest(), "md5": "0" * 32}
            for o, n in ((0x1000, "esp32-bootloader.bin"), (0x8000, "esp32-partition-table.bin"), (0x10000, "esp32-controller.bin"))]
    return {"release": "v1", "boards": {"pico_link_hw": {"file": "x.uf2", "esp32": {"version": "v", "segments": segs}}}}


def listing(names):
    return "# approved\n" + "".join(f"{hashlib.sha256(FILES[n]).hexdigest()}  {n}\n" for n in names)


class Publish(unittest.TestCase):
    def run_publish(self, text):
        downloaded = []
        with tempfile.TemporaryDirectory() as d:
            dest = pathlib.Path(d)

            def download(name):
                downloaded.append(name)
                (dest / name).write_bytes(FILES[name])
                return dest / name

            m = manifest()
            ok = fetch.publish_esp32(m, dest, download, text)
            return ok, m, downloaded, sorted(p.name for p in dest.iterdir())

    def test_committed_list_is_well_formed_and_gates_unapproved_images(self):
        text = fetch.APPROVED.read_text()
        pairs = fetch.approved_pairs(text)
        entries = [l for l in text.splitlines() if l.strip() and not l.lstrip().startswith("#")]
        self.assertEqual(len(pairs), len(entries))  # no malformed or duplicate lines
        for digest, name in pairs:
            self.assertRegex(digest, r"^[0-9a-f]{64}$")
            self.assertIn(name, FILES)
        # The test fixtures' images are not in the committed list, so they must not publish.
        self.assertFalse(any(hashlib.sha256(d).hexdigest() == h for d in FILES.values() for h, _ in pairs))
        ok, m, downloaded, files = self.run_publish(text)
        self.assertFalse(ok)
        self.assertNotIn("esp32", m["boards"]["pico_link_hw"])
        self.assertEqual((downloaded, files), ([], []))

    def test_partial_approval_publishes_nothing(self):
        ok, m, downloaded, files = self.run_publish(listing(list(FILES)[:2]))
        self.assertFalse(ok)
        self.assertNotIn("esp32", m["boards"]["pico_link_hw"])
        self.assertEqual((downloaded, files), ([], []))

    def test_wrong_hash_for_listed_name_publishes_nothing(self):
        bad = f"{'a' * 64}  esp32-controller.bin\n" + listing(list(FILES)[:2])
        ok, _, downloaded, _ = self.run_publish(bad)
        self.assertFalse(ok)
        self.assertEqual(downloaded, [])

    def test_full_approval_copies_the_files_and_the_list(self):
        text = listing(list(FILES))
        ok, m, downloaded, files = self.run_publish(text)
        self.assertTrue(ok)
        self.assertIn("esp32", m["boards"]["pico_link_hw"])
        self.assertEqual(sorted(downloaded), sorted(FILES))
        self.assertIn(fetch.APPROVED_COPY, files)


if __name__ == "__main__":
    unittest.main()
