"""Materialize a Cargo path override without changing the shared registry."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

root = Path(__file__).resolve().parents[1]
packages = {
    'gpui-0.2.2': '979b45cfa6ec723b6f42330915a1b3769b930d02b2d505f9697f8ca602bee707',
    'gpui-component-0.5.1': 'd021d46b4088d3d93a57ccdf443da85695a77272108caca2f6fe5369f584966a',
}
# zed-async-tar uses xattr 0.2, which still references the removed Linux
# ENOATTR alias. Linux reports missing extended attributes as ENODATA.
if sys.platform == 'linux':
    packages['xattr-0.2.3'] = '6d1526bbe5aaeb5eb06885f4d987bcdfa5e23187055de9b83fe00156a821fabc'

cache = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo')) / 'registry/cache'


def apply_patch(source, patch, *, windows):
    if windows:
        # Git for Windows provides apply even without a Unix patch.exe.
        # Do not let it discover the enclosing Alula working tree.
        env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(source.parent.resolve()))
        env.pop('GIT_DIR', None)
        env.pop('GIT_WORK_TREE', None)
        subprocess.run(['git', 'apply', '--whitespace=nowarn', patch], cwd=source, env=env, check=True)
    else:
        subprocess.run(['patch', '-s', '-p1', '-i', patch], stdout=subprocess.DEVNULL, cwd=source, check=True)


def prepare(package, checksum):
    patch = root / 'patches' / (package + '.patch')
    revision = hashlib.sha256(patch.read_bytes()).hexdigest()[:16]
    target = root / 'build/rust-patches' / f'{package}-{revision}'
    if f'checksum = "{checksum}"' not in (root / 'Cargo.lock').read_text():
        raise RuntimeError(f'Review {patch.name} when changing dependency versions')
    if target.is_dir():
        return str(target)
    archives = list(cache.glob('*/' + package + '.crate'))
    if not archives and not {'--offline', '--frozen'}.intersection(sys.argv[1:]):
        host = subprocess.check_output(['rustc', '-vV'], text=True).split('host: ')[1].splitlines()[0]
        subprocess.run(['cargo', 'fetch', '--locked', '--target', host], cwd=root, check=True)
        archives = list(cache.glob('*/' + package + '.crate'))
    archive = next((p for p in archives if hashlib.sha256(p.read_bytes()).hexdigest() == checksum), None)
    if not archive:
        raise RuntimeError(f'Expected the locked {package} archive under {cache}')
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        subprocess.run(['tar', '-xzf', archive, '-C', tmp], check=True)
        source = Path(tmp) / package
        apply_patch(source, patch, windows=os.name == 'nt')
        try:
            source.rename(target)
        except OSError:
            if not target.is_dir():
                raise
    return str(target)


if __name__ == '__main__':
    print('paths = ' + json.dumps([prepare(*item) for item in packages.items()], ensure_ascii=False))
