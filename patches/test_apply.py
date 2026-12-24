"""Exercises patches/apply.py against a small local repository, offline."""

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("apply", Path(__file__).with_name("apply.py"))
tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tool)


class ApplyTest(unittest.TestCase):
    def setUp(self):
        holder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(holder.cleanup)
        base = Path(holder.name).resolve()
        upstream = base / "upstream"
        upstream.mkdir()
        tool.git(upstream, "init", "--quiet")
        (upstream / "song.txt").write_bytes(b"one\ntwo\nthree\n")
        tool.git(upstream, "add", ".")
        tool.git(upstream, "commit", "--quiet", "-m", "First")
        self.spec = {"url": str(upstream), "rev": tool.git(upstream, "rev-parse", "HEAD")}
        # Inside another repository, as .patched/ is: git must not reach it.
        self.root = base / "app"
        (self.root / "patches/dep").mkdir(parents=True)
        tool.git(self.root, "init", "--quiet")
        self.write_series("")
        self.target = self.root / ".patched/dep"

    def write_series(self, text):
        (self.root / "patches/dep/series").write_text(text)

    def commit(self, old, new, message):
        """One more commit in the editing checkout."""
        folder = self.root / ".cache/patches/dep"
        song = folder / "song.txt"
        song.write_bytes(song.read_bytes().replace(old, new))
        tool.git(folder, "commit", "--quiet", "-am", message)

    def export_two(self):
        tool.edit(self.root, "dep", self.spec)
        self.commit(b"two", b"TWO", "Shout two")
        self.commit(b"TWO", b"TWO!", "[dep] Shout it louder")
        return tool.export(self.root, "dep", self.spec)

    def song(self):
        return (self.target / "song.txt").read_bytes()

    def test_without_patches_the_source_is_upstreams(self):
        self.assertTrue(tool.prepare(self.root, "dep", self.spec))
        self.assertEqual(self.song(), b"one\ntwo\nthree\n")
        self.assertFalse((self.target / ".git").exists())
        self.assertFalse(tool.prepare(self.root, "dep", self.spec), "already current")

    def test_exported_patches_apply_in_order(self):
        names = self.export_two()
        self.assertEqual(names, ["0001-Shout-two.patch", "0002-dep-Shout-it-louder.patch"])
        self.assertTrue(tool.prepare(self.root, "dep", self.spec))
        self.assertEqual(self.song(), b"one\nTWO!\nthree\n")

    def test_exporting_again_changes_nothing(self):
        names = self.export_two()
        texts = [(self.root / "patches/dep" / name).read_bytes() for name in names]
        tool.remove(self.root / ".cache")
        tool.edit(self.root, "dep", self.spec)
        self.assertEqual(tool.export(self.root, "dep", self.spec), names)
        self.assertEqual([(self.root / "patches/dep" / name).read_bytes() for name in names], texts)

    def test_windows_line_endings_in_a_patch_still_apply(self):
        names = self.export_two()
        wanted = tool.digest(self.spec, tool.series(self.root, "dep"))
        for name in names:
            path = self.root / "patches/dep" / name
            path.write_bytes(path.read_bytes().replace(b"\n", b"\r\n"))
        self.assertEqual(tool.digest(self.spec, tool.series(self.root, "dep")), wanted)
        tool.prepare(self.root, "dep", self.spec)
        self.assertEqual(self.song(), b"one\nTWO!\nthree\n")

    def test_a_patch_that_fails_leaves_the_last_good_source(self):
        tool.prepare(self.root, "dep", self.spec)
        broken = "--- a/song.txt\n+++ b/song.txt\n@@ -1 +1 @@\n-not there\n+at all\n"
        (self.root / "patches/dep/0001-broken.patch").write_text(broken)
        self.write_series("0001-broken.patch\n")
        with self.assertRaisesRegex(tool.PatchError, "0001-broken.patch does not apply"):
            tool.prepare(self.root, "dep", self.spec)
        self.assertEqual(self.song(), b"one\ntwo\nthree\n")
        self.assertFalse(tool.current(self.target, tool.digest(self.spec, tool.series(self.root, "dep"))))

    def test_the_series_and_the_files_must_agree(self):
        self.write_series("0001-gone.patch\n")
        with self.assertRaisesRegex(tool.PatchError, "not there"):
            tool.series(self.root, "dep")
        self.write_series("# nothing\n")
        (self.root / "patches/dep/0001-stray.patch").write_text("")
        with self.assertRaisesRegex(tool.PatchError, "does not list"):
            tool.series(self.root, "dep")

    def test_a_source_fetched_beforehand_needs_no_network(self):
        self.export_two()
        source = Path(self.spec["url"])
        self.assertTrue(tool.prepare(self.root, "dep", self.spec | {"url": "https://invalid/"}, source))
        self.assertEqual(self.song(), b"one\nTWO!\nthree\n")
        self.assertEqual((source / "song.txt").read_bytes(), b"one\ntwo\nthree\n")


class PackagingTest(unittest.TestCase):
    def test_flatpak_fetches_the_pinned_commits(self):
        manifest = (tool.ROOT / "packaging/flatpak/rocks.spotifast.Spotifast.yml").read_text(encoding="utf-8")
        for name, spec in tool.upstreams(tool.ROOT).items():
            self.assertIn(f"--source {name}=.cache/upstream/{name}", manifest)
            self.assertIn(f"url: {spec['url']}\n        commit: {spec['rev']}\n", manifest)

    def test_every_listed_patch_is_there(self):
        for name in tool.upstreams(tool.ROOT):
            tool.series(tool.ROOT, name)


if __name__ == "__main__":
    unittest.main()
