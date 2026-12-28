#!/usr/bin/env python3
"""Collect notices for the locked application dependency graph."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
NOTICE = re.compile(
    r"^(license|licence|copying|notice|copyright|unlicense|ofl|patents)(?:$|[._-])",
    re.IGNORECASE,
)


def dependencies(metadata):
    packages = {package["id"]: package for package in metadata["packages"]}
    graph = {node["id"]: node["deps"] for node in metadata["resolve"]["nodes"]}
    pending = [
        package_id
        for package_id in metadata["workspace_members"]
        if packages[package_id]["name"] == "alula-app"
    ]
    if len(pending) != 1:
        raise ValueError("expected exactly one alula-app workspace package")
    visited = set()
    while pending:
        package_id = pending.pop()
        if package_id in visited:
            continue
        visited.add(package_id)
        pending.extend(
            edge["pkg"]
            for edge in graph[package_id]
            if any(kind["kind"] != "dev" for kind in edge["dep_kinds"])
        )
    # Cargo paths overrides are third-party code too, even with a null source.
    for key in visited:
        package = packages[key]
        if not package["source"] and key not in metadata["workspace_members"]:
            package["source"] = package["repository"] or "local dependency"
    return sorted(
        (packages[key] for key in visited if packages[key]["source"]),
        key=lambda package: (package["name"], package["version"], package["source"]),
    )


def notices(package):
    source = Path(package["manifest_path"]).parent
    files = {
        path.relative_to(source).as_posix(): path
        for path in source.rglob("*")
        if NOTICE.match(path.name) and path.is_file() and not path.is_symlink()
    }
    if package["license_file"]:
        explicit = Path(package["license_file"])
        path = source / explicit
        if not path.is_file():
            raise FileNotFoundError(f"{package['name']} declares missing license file {explicit}")
        files[explicit.as_posix()] = path
    supplemental = ROOT / "resources/licenses/upstream" / f"{package['name']}-{package['version']}"
    if supplemental.is_dir():
        files.update(
            (f"upstream/{path.name}", path)
            for path in supplemental.iterdir()
            if path.is_file() and (NOTICE.match(path.name) or path.name == "SOURCES.txt")
        )
    return sorted(files.items())


def generate(target, output):
    metadata = json.loads(subprocess.check_output([
        sys.executable, str(ROOT / "scripts/cargo.py"), "metadata", "--locked", "--offline",
        "--format-version", "1", "--filter-platform", target,
    ]))
    packages = []
    documents = {}
    for package in dependencies(metadata):
        entry = {key: package[key] for key in ("name", "version", "license", "source", "repository")}
        entry["files"] = []
        for name, path in notices(package):
            content = path.read_bytes()
            digest = hashlib.sha256(content).hexdigest()
            documents[digest] = content
            entry["files"].append({"name": name, "sha256": digest})
        packages.append(entry)

    output.mkdir(parents=True, exist_ok=True)
    inventory = {"target": target, "packages": packages}
    with tempfile.TemporaryDirectory(dir=output) as temporary:
        directory = Path(temporary)
        # The signed bundle includes the machine-readable index and the full text report.
        (directory / "inventory.json").write_text(
            json.dumps(inventory, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8"
        )
        with (directory / "THIRD-PARTY-NOTICES.txt").open("wb") as report:
            # Keep the full digest on each notice and in the JSON index.
            # Short, deterministic references are easier to follow in plain text.
            numbers = {digest: i for i, digest in enumerate(sorted(documents), 1)}
            report.write(b"Alula third-party notices\n\n")
            report.write(f"Cargo target: {target}\n\n".encode())
            report.write(f"Default source unless listed below: {CRATES_IO}\n\n".encode())
            for entry in packages:
                report.write(f"{entry['name']} {entry['version']} | {entry['license']}\n".encode())
                if entry["source"] != CRATES_IO:
                    report.write(f"  Source: {entry['source']}\n".encode())
                if entry["repository"]:
                    report.write(f"  Repository: {entry['repository']}\n".encode())
                if not entry["files"]:
                    report.write(b"  No standalone notice file was found in the published crate or supplements.\n")
                for file in entry["files"]:
                    report.write(f"  {file['name']} -> [{numbers[file['sha256']]}]\n".encode())
                report.write(b"\n")
            for digest, number in numbers.items():
                report.write(f"\n===== [{number}] SHA-256 {digest} =====\n\n".encode())
                report.write(documents[digest])
                report.write(b"\n")
        for artifact in directory.iterdir():
            artifact.replace(output / artifact.name)
    missing = sum(not entry["files"] for entry in packages)
    print(f"Collected {len(documents)} notice texts for {len(packages)} packages ({missing} without a notice file).")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    default_target = "aarch64" if platform.machine() == "arm64" else "x86_64"
    parser.add_argument("--target", default=f"{default_target}-apple-darwin")
    parser.add_argument("--output", type=Path, default=ROOT / "resources/licenses")
    arguments = parser.parse_args()
    generate(arguments.target, arguments.output)


if __name__ == "__main__":
    main()
