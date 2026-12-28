"""Check a repeat build in an isolated output directory without opening Alula."""
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest
import zipfile


ROOT = Path(__file__).resolve().parents[1]


class Repackage(unittest.TestCase):
    def test_rebuild_replaces_bundle_and_omits_stale_resources(self):
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder)
            app = output / "Alula.app"
            archive = output / f"Alula-macOS-{platform.machine()}.zip"
            env = dict(os.environ, ALULA_RUST_BUILD_ROOT=folder)

            def build(profile):
                return subprocess.run(["bash", "scripts/build-macos.sh", profile],
                                      cwd=ROOT, env=env, check=True, text=True,
                                      stdout=subprocess.PIPE).stdout

            build("release")
            old = app.stat()
            old_archive = archive.stat()
            build("debug")
            self.assertTrue((output / "debug" / app.name / "Contents/MacOS/Alula").is_file())
            self.assertTrue((output / "debug" / archive.name).is_file())
            self.assertEqual(app.stat().st_ino, old.st_ino)
            self.assertEqual(archive.stat().st_ino, old_archive.st_ino)

            stale = app / "Contents/Resources/obsolete.txt"
            stale.write_text("previous build")
            os.utime(app, (946684800, 946684800))
            report = build("release")

            self.assertNotEqual(app.stat().st_ino, old.st_ino)
            self.assertGreaterEqual(app.stat().st_mtime, old.st_mtime)
            self.assertFalse(stale.exists())
            with zipfile.ZipFile(archive) as package:
                self.assertNotIn(stale.relative_to(output).as_posix(), package.namelist())
                self.assertIn("Alula.app/Contents/MacOS/Alula", package.namelist())
                size = sum(entry.file_size for entry in package.infolist()
                           if entry.filename.startswith("Alula.app/"))
                self.assertIn(f"Alula.app: {size:,} bytes", report)


if __name__ == "__main__":
    unittest.main()
