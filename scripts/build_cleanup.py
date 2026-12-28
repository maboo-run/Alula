"""Retain verified Alula packages and bound the workspace's Cargo caches."""
import argparse
from contextlib import contextmanager, ExitStack
import hashlib
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import sys

BUILD = Path(__file__).resolve().parents[1] / "build"
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+")
TEST_OUTPUT = re.compile(r"(?:alula-test-[0-9]{8}|[0-9]{8}-[0-9]{6})(?:-[\w.-]+)?")
GIB = 1024**3


def directory(path):
    # Reject redirected ancestors too, including Windows directory junctions.
    return path.is_dir() and path.resolve() == path and not os.path.ismount(path)


def regular(path):
    return not path.is_symlink() and path.is_file() and path.stat().st_size > 0


def cache_limit():
    value = os.environ.get("ALULA_CACHE_LIMIT_GIB", "8")
    try:
        limit = int(value)
        if limit >= 0:
            return limit * GIB
    except ValueError:
        pass
    print("Invalid ALULA_CACHE_LIMIT_GIB, skipping cache cleanup.", file=sys.stderr)
    return 0


def lock_file(file, *, shared=False):
    if os.name == "nt":
        import msvcrt
        # Give each reader a byte. Cleanup needs the entire range at once.
        if shared:
            file.seek((os.getpid() + id(file)) % 0x7fffffff)
        msvcrt.locking(file.fileno(), msvcrt.LK_LOCK if shared else msvcrt.LK_NBLCK,
                       1 if shared else 0x7fffffff)
    else:
        import fcntl
        fcntl.flock(file, fcntl.LOCK_SH if shared else fcntl.LOCK_EX | fcntl.LOCK_NB)


@contextmanager
def cargo_session(build, *, trim=True):
    # Cargo releases its own locks before it finishes running test binaries.
    # Keep a shared lock through the whole command, including all verify steps.
    build.mkdir(exist_ok=True)
    lock = build / ".cargo-activity.lock"
    with lock.open("a+b") as file:
        lock_file(file, shared=True)
        yield
    if trim:
        try:
            with lock.open("r+b") as file:
                lock_file(file)
                trim_cache(build, cache_limit())
        except BlockingIOError:
            pass  # Another build is still using the cache.
        except OSError as error:
            print(f"Skipping Cargo cache cleanup: {error}", file=sys.stderr)


@contextmanager
def profile_lock(profile):
    """Don't wait for or unlink a lock that belongs to Cargo."""
    with ExitStack() as stack:
        try:
            for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
                path = profile / name
                if name != ".cargo-lock" and not path.exists():
                    continue
                if path.is_symlink() or not path.is_file():
                    raise OSError("Missing Cargo lock")
                lock_file(stack.enter_context(path.open("r+b")))
        except OSError:
            yield False
            return
        yield True


def tree_size(folder):
    size = 0
    with os.scandir(folder) as entries:
        for entry in entries:
            info = entry.stat(follow_symlinks=False)
            if getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                continue
            if stat.S_ISDIR(info.st_mode):
                size += tree_size(entry.path)
            else:
                size += info.st_size
    return size


def trim_cache(build, limit):
    target = build / "rust-target"
    tag = target / "CACHEDIR.TAG"
    if not limit or not directory(target) or not regular(tag):
        return
    if not tag.read_bytes().startswith(b"Signature: 8a477f597d28d172789f06886806bc55"):
        return

    # Never remove the target root, exported binaries, examples or lock files.
    # Take non-blocking locks across measurement and eviction to avoid races.
    roots = [target] + [p for p in target.iterdir() if "-" in p.name and directory(p)]
    groups = []
    with ExitStack() as locks:
        for root in roots:
            for name in ("debug", "release"):
                folder = root / name
                if not directory(folder) or not locks.enter_context(profile_lock(folder)):
                    continue
                for priority, names in enumerate([("incremental",), ("build", "deps", ".fingerprint")]):
                    paths = [folder / part for part in names if directory(folder / part)]
                    if paths:
                        groups.append((priority, max(p.stat().st_mtime_ns for p in paths),
                                       paths, sum(tree_size(p) for p in paths)))
        size = sum(group[3] for group in groups)
        for _, _, paths, amount in sorted(groups):
            if size <= limit:
                break
            if amount:
                for path in paths:
                    shutil.rmtree(path)
                size -= amount
                print(f"Trimmed {paths[0].parent.relative_to(build)} "
                      f"({', '.join(p.name for p in paths)}, {amount / GIB:.2f} GiB)", file=sys.stderr)


def bundle(folder, arch, version=None):
    app = folder / "Alula.app"
    archive = folder / f"Alula-macOS-{arch}.zip"
    info = app / "Contents/Info.plist"
    if not (directory(folder) and directory(app) and directory(info.parent)
            and regular(info) and regular(archive)):
        return None
    try:
        metadata = plistlib.loads(info.read_bytes())
    except (ValueError, plistlib.InvalidFileException):
        return None
    if metadata.get("CFBundleIdentifier") != "com.alula.desktop":
        return None
    if version and metadata.get("CFBundleShortVersionString") != version:
        return None
    return app, archive


def remove_bundle(folder, arch, version=None):
    pair = bundle(folder, arch, version)
    if pair:
        app, archive = pair
        shutil.rmtree(app)
        archive.unlink()
        print(f"Removed previous package in {folder}", file=sys.stderr)


def remove_empty(folder):
    if directory(folder) and not any(folder.iterdir()):
        folder.rmdir()


def discard_tests(apps, arch, keep=None):
    for folder in [apps] + [p for p in apps.iterdir() if TEST_OUTPUT.fullmatch(p.name)]:
        if folder != keep:
            remove_bundle(folder, arch)
            if folder != apps:
                remove_empty(folder)


def prune_tests(build, current, arch):
    apps = build / "rust-macos"
    if current != apps and not (current.parent == apps and TEST_OUTPUT.fullmatch(current.name)):
        return
    if bundle(current, arch):
        discard_tests(apps, arch, current)


def prune_release(build, version, arch):
    if not VERSION.fullmatch(version):
        raise ValueError("Expected a numeric release version")
    apps, releases = build / "rust-macos", build / "releases"
    image = releases / version / f"Alula-{version}-macOS-{arch}.dmg"
    digest = image.with_suffix(".dmg.sha256")
    if not (directory(image.parent) and regular(image) and regular(digest)
            and bundle(apps / version, arch, version)):
        raise ValueError("Incomplete release, keeping prior packages")
    expected = hashlib.sha256(image.read_bytes()).hexdigest()
    if digest.read_text().split() != [expected, image.name]:
        raise ValueError("DMG checksum mismatch, keeping prior packages")

    latest = tuple(map(int, version.split(".")))
    for root in (apps, releases):
        for folder in root.iterdir():
            if not VERSION.fullmatch(folder.name) or not directory(folder):
                continue
            if tuple(map(int, folder.name.split("."))) >= latest:
                continue
            if root == apps:
                remove_bundle(folder, arch, folder.name)
            else:
                stem = re.escape(f"Alula-{folder.name}-macOS-{arch}")
                for path in folder.iterdir():
                    if re.fullmatch(stem + r"(?:-r[0-9]+)?\.dmg(?:\.sha256)?", path.name) and regular(path):
                        path.unlink()
            remove_empty(folder)
    discard_tests(apps, arch)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("test", "release"))
    parser.add_argument("output")
    parser.add_argument("arch", choices=("arm64", "x86_64"))
    args = parser.parse_args()
    if args.action == "test":
        prune_tests(BUILD, Path(args.output).absolute(), args.arch)
    else:
        prune_release(BUILD, args.output, args.arch)
