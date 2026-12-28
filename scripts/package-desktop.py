"""Package a native release build for Windows x64 or Linux x86-64."""
import hashlib
import platform
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile

root = Path.cwd()
version, target = sys.argv[1:]
windows = target == "x86_64-pc-windows-msvc"
if not windows and target != "x86_64-unknown-linux-gnu":
    raise SystemExit(f"Unsupported target: {target}")
if platform.machine().lower() not in {"x86_64", "amd64"} or windows != (sys.platform == "win32"):
    raise SystemExit("A native x86-64 build is required")

name = "Windows-x64" if windows else "Linux-x86_64"
stem = f"Alula-{version}-{name}"
output = root / "build/releases" / version
output.mkdir(parents=True, exist_ok=True)
suffix = ".exe" if windows else ""
source = root / "build/rust-target/release" / ("alula-app" + suffix)
with tempfile.TemporaryDirectory() as tmp:
    folder = Path(tmp) / stem
    folder.mkdir()
    binary = folder / ("Alula" + suffix)
    shutil.copy2(source, binary)
    for file in ("LICENSE", "Cargo.lock", "README.md", "README.en.md"):
        shutil.copy2(root / file, folder)
    subprocess.run([sys.executable, "scripts/collect-licenses.py", "--target", target,
                    "--output", folder / "Licenses"], check=True)
    if not windows:
        deps = subprocess.check_output(["ldd", binary], text=True)
        print(deps)
        if "not found" in deps:
            raise SystemExit("Missing shared libraries")
    archive = Path(shutil.make_archive(str(output / stem), "zip" if windows else "gztar",
                                       root_dir=tmp, base_dir=stem))
    with (zipfile.ZipFile(archive) if windows else tarfile.open(archive)) as package:
        package.extractall(Path(tmp) / "check", **({} if windows else {"filter": "data"}))
    extracted = Path(tmp) / "check" / stem
    for file in folder.rglob("*"):
        if file.is_file() and file.read_bytes() != (extracted / file.relative_to(folder)).read_bytes():
            raise SystemExit(f"Damaged archive entry: {file.name}")
    if not windows and not (extracted / binary.name).stat().st_mode & 0o111:
        raise SystemExit("Missing execute permission")
    digest = hashlib.file_digest(archive.open("rb"), "sha256").hexdigest()
    Path(str(archive) + ".sha256").write_text(f"{digest}  {archive.name}\n", newline="\n")
    print(archive.name, digest)
