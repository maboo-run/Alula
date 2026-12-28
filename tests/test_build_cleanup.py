"""Exercise build retention in disposable trees. Never touch real packages."""
import hashlib
import os
from pathlib import Path
import plistlib
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import build_cleanup as cleanup


class Retention(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.build = Path(temp.name).resolve() / "build"
        self.apps = self.build / "rust-macos"
        self.target = self.build / "rust-target"
        self.file(self.target / "CACHEDIR.TAG", b"Signature: 8a477f597d28d172789f06886806bc55\n")

    def file(self, path, data=b"x"):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def bundle(self, folder, version="0.4.0"):
        app = self.apps / folder / "Alula.app"
        self.file(app / "Contents/Info.plist", plistlib.dumps({
            "CFBundleIdentifier": "com.alula.desktop", "CFBundleShortVersionString": version}))
        self.file(app / "Contents/MacOS/Alula")
        archive = self.file(app.parent / "Alula-macOS-arm64.zip")
        return app, archive

    def release(self, version):
        dmg = self.file(self.build / "releases" / version / f"Alula-{version}-macOS-arm64.dmg")
        self.file(dmg.with_suffix(".dmg.sha256"),
                  f"{hashlib.sha256(dmg.read_bytes()).hexdigest()}  {dmg.name}\n".encode())
        return (*self.bundle(version, version), dmg)

    def test_successful_test_build_preserves_releases_and_unrelated_files(self):
        release = self.release("0.4.0")
        current = self.bundle("")
        old = self.bundle("20261221-104050-test")
        note = self.file(old[0].parent / "notes.md")
        custom = self.bundle("personal")
        cleanup.prune_tests(self.build, self.apps, "arm64")
        self.assertTrue(all(p.exists() for p in (*current, *release, *custom, note)))
        self.assertFalse(any(p.exists() for p in old))

    def test_external_or_incomplete_build_never_triggers_cleanup(self):
        old = self.bundle("")
        external = self.bundle(self.build.parent / "other")
        new, archive = self.bundle("20261221-104050-test")
        archive.unlink()
        cleanup.prune_tests(self.build, external[0].parent, "arm64")
        cleanup.prune_tests(self.build, new.parent, "arm64")
        self.assertTrue(all(p.exists() for p in old))

    def test_release_requires_complete_matching_image_and_compares_numbers(self):
        old = self.release("0.9.0")
        new = self.release("0.10.0")
        temp = self.bundle("")
        note = self.file(old[2].parent / "notes.md")
        other = self.file(old[2].parent / "Alula-0.9.0-macOS-x86_64.dmg")
        new[2].write_bytes(b"corrupt")
        with self.assertRaises(ValueError):
            cleanup.prune_release(self.build, "0.10.0", "arm64")
        self.assertTrue(all(p.exists() for p in (*old, *temp)))
        new[2].write_bytes(b"x")
        cleanup.prune_release(self.build, "0.9.0", "arm64")
        self.assertTrue(all(p.exists() for p in new))
        cleanup.prune_release(self.build, "0.10.0", "arm64")
        self.assertFalse(any(p.exists() for p in (*old, *temp, old[2].with_suffix(".dmg.sha256"))))
        self.assertTrue(all(p.exists() for p in (*new, note, other)))

    def profile(self, name):
        folder = self.target / name
        self.file(folder / ".cargo-lock", b"")
        return folder

    def test_trim_incremental_first_then_stale_profiles_keep_final_binaries(self):
        debug = self.profile("debug")
        binary = self.file(debug / "alula-app")
        deps = self.file(debug / "deps/lib.rlib", b"a" * 65536)
        incr = self.file(debug / "incremental/unit/cache.bin", b"b" * 65536)
        cleanup.trim_cache(self.build, 200000)
        self.assertTrue(incr.exists())
        cleanup.trim_cache(self.build, 100000)
        self.assertFalse(incr.exists())
        self.assertTrue(deps.exists())
        cross = self.profile("x86_64-unknown-linux-gnu/release")
        stale = self.file(cross / "deps/old", b"a" * 65536)
        for p in [cross, stale.parent, cross / ".cargo-lock"]:
            os.utime(p, (1, 1))
        cleanup.trim_cache(self.build, 100000)
        self.assertFalse(stale.exists())
        self.assertTrue(deps.exists())
        cleanup.trim_cache(self.build, 1)
        self.assertFalse(deps.exists())
        self.assertTrue(binary.exists())

    def test_busy_profile_and_non_cargo_directory_are_preserved(self):
        debug = self.profile("debug")
        deps = self.file(debug / "deps/lib.rlib")
        unrelated = self.file(self.target / "other/deps/data")
        with cleanup.profile_lock(debug) as acquired:
            self.assertTrue(acquired)
            cleanup.trim_cache(self.build, 1)
            self.assertTrue(deps.exists())
        (self.target / "CACHEDIR.TAG").unlink()
        cleanup.trim_cache(self.build, 1)
        self.assertTrue(deps.exists() and unrelated.exists())

    def test_parallel_build_waits_for_the_last_test_process(self):
        with patch.object(cleanup, "trim_cache") as trim:
            with cleanup.cargo_session(self.build):
                with cleanup.cargo_session(self.build):
                    pass
                trim.assert_not_called()
            trim.assert_called_once()

    def test_cargo_entry_point_limits_maintenance_to_owned_outputs(self):
        driver = runpy.run_path(str(Path(cleanup.__file__).with_name("cargo.py")))
        session = driver["cache_session"]
        with patch.dict(session.__globals__, ROOT=self.build.parent), \
                patch.dict(os.environ, CARGO_TARGET_DIR=str(self.target)), \
                patch.object(cleanup, "trim_cache") as trim:
            for args in (["metadata"], ["fmt"], ["build", "--target-dir=elsewhere"],
                         ["check", "--target-dir", "elsewhere"], ["test", "--no-run"]):
                with session(args):
                    pass
            with patch.dict(os.environ, CARGO_TARGET_DIR=str(self.build.parent / "external")):
                with session(["verify"]):
                    pass
            trim.assert_not_called()
            for command in ("verify", "build", "check", "test", "clippy"):
                with session([command]):
                    pass
                trim.assert_called_once_with(self.build, cleanup.cache_limit())
                trim.reset_mock()

    def test_custom_output_and_unrecognized_app_stay_intact(self):
        app, archive = self.bundle("20261221-104050-test")
        (app / "Contents/Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier": "other"}))
        custom = self.bundle("personal")
        current, _ = self.bundle("20261222-114050-test")
        old = self.bundle("")
        cleanup.prune_tests(self.build, current.parent, "arm64")
        self.assertFalse(any(p.exists() for p in old))
        self.assertTrue(all(p.exists() for p in (*custom, app, archive, current)))

    @unittest.skipIf(os.name == "nt", "creating symlinks may need Windows developer mode")
    def test_symlinks_do_not_escape_the_build_directory(self):
        outside = self.build.parent / "outside"
        app, archive = self.bundle(outside)
        (self.apps).mkdir()
        (self.apps / "20261221-104050-test").symlink_to(outside)
        self.bundle("")
        cleanup.prune_tests(self.build, self.apps, "arm64")
        self.assertTrue(app.exists() and archive.exists())
        (self.target / "debug").symlink_to(outside)
        self.file(outside / ".cargo-lock")
        cache = self.file(outside / "deps/valuable")
        cleanup.trim_cache(self.build, 1)
        self.assertTrue(cache.exists())

    def test_cache_limit_can_be_changed_or_disabled(self):
        with patch.dict(os.environ, ALULA_CACHE_LIMIT_GIB="2"):
            self.assertEqual(cleanup.cache_limit(), 2 * 1024**3)
        for value in ["0", "-1", "nan", "bad"]:
            with patch.dict(os.environ, ALULA_CACHE_LIMIT_GIB=value):
                self.assertEqual(cleanup.cache_limit(), 0)


if __name__ == "__main__":
    unittest.main()
