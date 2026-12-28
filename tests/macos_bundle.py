"""Run against a signed, unpacked, optimized macOS test bundle, without a GUI."""
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
APP = Path(os.environ.get("ALULA_TEST_APP", ROOT / "build/rust-macos/Alula.app")).absolute()
HELPER = APP / "Contents/MacOS/alula-index"


class Bundle(unittest.TestCase):
    def test_installed_size(self):
        size = sum(p.lstat().st_size for p in APP.rglob("*") if p.is_file() or p.is_symlink())
        print(f"{APP.name}: {size:,} bytes")
        self.assertGreater(size, 0)
        self.assertLess(size, 40_000_000, f"{size:,} bytes in {APP}")

    def test_signed_contents(self):
        subprocess.run(["codesign", "--verify", "--deep", "--strict", APP], check=True)
        self.assertEqual(os.readlink(HELPER), "Alula")
        for name in ["Alula", "alula-index"]:
            binary = APP / "Contents/MacOS" / name
            self.assertTrue(os.access(binary, os.X_OK))
            self.assertIn(APP.resolve(), binary.resolve().parents)
        for name, original in [("Info.plist", "resources/Info.plist"),
                               ("Resources/AppIcon.icns", "resources/AppIcon.icns"),
                               ("Resources/Cargo.lock", "Cargo.lock")]:
            self.assertEqual((APP / "Contents" / name).read_bytes(), (ROOT / original).read_bytes())
        for name in ["inventory.json", "THIRD-PARTY-NOTICES.txt"]:
            self.assertGreater((APP / "Contents/Resources/Licenses" / name).stat().st_size, 0)

    def test_worker_protocol_and_snapshot(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "临时 项目"
            root.mkdir()
            db = root.parent / "index.sqlite"
            subprocess.run(["git", "init", "-q", root], check=True)
            source = root / "服务.go"
            source.write_text("package demo\n/*字*/ func Serve() {}\n")
            (root / "other.php").write_text("<?php function paint() {}")
            (root / "other.json").write_text('{"name":"Serve"}')

            def refresh(expected, *limit, disconnect=False):
                with subprocess.Popen([HELPER, root, db, "git", *limit], stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                    if disconnect:
                        child.stdin.close()
                    # Keeping stdin open tells the worker that its owner is alive.
                    try:
                        status = child.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        raise
                    if disconnect:
                        self.assertNotEqual(status, 0)
                    else:
                        self.assertEqual(status, 0, child.stderr.read())
                        self.assertEqual(child.stdout.read(), f"{expected}\n".encode())

            def definitions():
                with sqlite3.connect(db) as con:
                    self.assertEqual(con.execute("PRAGMA integrity_check").fetchone(), ("ok",))
                    return con.execute("SELECT name, path, line, column FROM symbol "
                                       "WHERE kind=0 ORDER BY name").fetchall()

            refresh(2)
            refresh(0, "4")
            previous = definitions()
            self.assertIn(("Serve", source.name.encode(), 2, len("/*字*/ func ".encode()) + 1), previous)
            for i in range(400):
                (root / f"job{i}.rs").write_text("fn later() {}")
            refresh(None, disconnect=True)
            self.assertEqual(definitions(), previous)
            source.rename(root / "moved.go")
            (root / "other.php").unlink()
            refresh(401, "4")
            current = definitions()
            self.assertEqual([row for row in current if row[0] != "later"], [
                ("Serve", b"moved.go", 2, len("/*字*/ func ".encode()) + 1)])
            self.assertEqual(len(current), 401)

    def test_worker_rejects_bad_arguments(self):
        result = subprocess.run([HELPER], capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, b"")
        self.assertIn(b"expected root, database and git paths", result.stderr)


if __name__ == "__main__":
    unittest.main()
