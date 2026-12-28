"""Exercise the build entry points without running the desktop application."""
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
DRIVER = ROOT / "scripts/cargo.py"


class BuildDriver(unittest.TestCase):
    def test_verification_checks_the_patched_workspace(self):
        commands = runpy.run_path(str(DRIVER))["commands"]
        config = 'paths = ["C:/项目 文件/patch"]'
        self.assertEqual(commands(["verify"], config), [
            ["fmt", "--all", "--", "--check"],
            ["--config", config, "check", "--locked", "--workspace", "--all-targets"],
            ["clippy", "--config", config, "--locked", "--workspace", "--all-targets", "--", "-D", "warnings"],
            ["--config", config, "test", "--locked", "--workspace"],
        ])
        with self.assertRaises(SystemExit):
            commands(["verify", "--ignored"], config)
        args = ["test", "--locked", "-p", "alula-app", "--", "two words"]
        self.assertEqual(commands(args, config), [["--config", config, *args]])
        self.assertEqual(commands(["clippy", "--locked"], config),
                         [["clippy", "--config", config, "--locked"]])

    def test_git_and_indexing_do_not_enable_desktop_dependencies(self):
        tree = subprocess.check_output([
            sys.executable, DRIVER, "tree", "--locked", "-e", "normal,build",
            "-p", "alula-core", "-p", "alula-code", "--prefix", "none",
        ])
        packages = {line.split()[0] for line in tree.splitlines() if line.strip()}
        self.assertIn(b"alula-platform", packages)
        self.assertFalse(packages & {b"gpui", b"portable-pty", b"alacritty_terminal",
                                     b"objc2-app-kit", b"image"})

    def test_git_patch_is_confined_to_the_extracted_crate(self):
        apply_patch = runpy.run_path(str(ROOT / "scripts/editor-patch.py"))["apply_patch"]
        (ROOT / "build").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=ROOT / "build") as temp:
            package = Path(temp) / "临时 crate"
            package.mkdir()
            source = package / "lib.rs"
            source.write_bytes(b"old\n")
            patch = Path(temp) / "test.patch"
            patch.write_bytes(b"--- a/lib.rs\n+++ b/lib.rs\n@@ -1 +1 @@\n-old\n+new\n")
            apply_patch(package, patch, windows=True)
            self.assertEqual(source.read_bytes(), b"new\n")

    def test_cargo_version_from_outside_the_repository(self):
        version = subprocess.check_output([sys.executable, DRIVER, "--version"], cwd=ROOT.parent)
        self.assertTrue(version.startswith(b"cargo "))
        if sys.platform != "win32":
            self.assertEqual(version, subprocess.check_output(
                ["bash", ROOT / "scripts/cargo.sh", "--version"], cwd=ROOT.parent))


if __name__ == "__main__":
    unittest.main()
