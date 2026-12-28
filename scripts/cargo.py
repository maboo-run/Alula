"""Shared Cargo driver for native Windows, macOS and Linux development."""
from contextlib import nullcontext
import os
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
UNPATCHED = {"fmt", "clean", "fetch", "help", "--version", "-V"}
COMPILES = {"verify", "build", "b", "check", "c", "clippy", "test", "t", "run", "r", "bench"}


def cache_session(args):
    if not args or args[0] not in COMPILES:
        return nullcontext()
    # Custom targets belong to their caller. --no-run hands test paths to it.
    options = args[:args.index("--")] if "--" in args else args
    if any(arg.split("=", 1)[0] == "--target-dir" for arg in options):
        return nullcontext()
    build = ROOT / "build"
    if Path(os.environ["CARGO_TARGET_DIR"]).absolute() != build / "rust-target":
        return nullcontext()
    from build_cleanup import cargo_session
    return cargo_session(build, trim="--no-run" not in options)


def commands(args, config):
    if not args or args[0] in UNPATCHED:
        return [args]
    override = ["--config", config]
    if args[0] == "verify":
        if len(args) != 1:
            raise SystemExit("Usage: cargo.py verify")
        targets = ["--locked", "--workspace", "--all-targets"]
        return [
            ["fmt", "--all", "--", "--check"],
            [*override, "check", *targets],
            ["clippy", *override, *targets, "--", "-D", "warnings"],
            [*override, "test", "--locked", "--workspace"],
        ]
    # Clippy starts its own cargo process and needs the override after its name.
    if args[0] == "clippy":
        return [["clippy", *override, *args[1:]]]
    return [[*override, *args]]


def main(args):
    os.chdir(ROOT)
    tools = ROOT / "build/rust-tools"
    cargo_bin = tools / "cargo/bin"
    exe = "cargo.exe" if os.name == "nt" else "cargo"
    if (cargo_bin / exe).is_file() and os.access(cargo_bin / exe, os.X_OK):
        os.environ["CARGO_HOME"] = str(tools / "cargo")
        os.environ["RUSTUP_HOME"] = str(tools / "rustup")
        os.environ["PATH"] = str(cargo_bin) + os.pathsep + os.environ["PATH"]
    os.environ.setdefault("CARGO_TARGET_DIR", str(ROOT / "build/rust-target"))
    config = None
    if args and args[0] not in UNPATCHED:
        config = subprocess.check_output(
            [sys.executable, "-X", "utf8", ROOT / "scripts/editor-patch.py", *args],
            encoding="utf-8",
        ).strip()
    with cache_session(args):
        for command in commands(args, config):
            status = subprocess.call([exe, *command])
            if status:
                return status
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
