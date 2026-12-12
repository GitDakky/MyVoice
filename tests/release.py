"""Check completed archives, not intermediate build trees. Run after packaging."""
import argparse
import hashlib
import re
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root))
import install  # noqa: E402

common = ['README.md', 'LICENSE', 'docs/banner.svg', 'docs/install.md', 'docs/dictation.png',
          'docs/recovery.md', 'docs/vocabulary.md', 'docs/automation.md',
          'BUILDING.md', 'EVIDENCE.md', 'notices/Whisper.txt', 'notices/whisper.cpp.txt']
model = '60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe'

def check(archive, folder, entries, read):
    for name in common:
        assert read(folder + name) == (root / name).read_bytes(), name
    assert hashlib.sha256(read(folder + 'ggml-base.bin')).hexdigest() == model
    for name in entries:
        data = read(name)
        assert b'/Users/' not in data and b'/home/' + bytes(Path.home().name, 'utf8') + b'/' not in data, name
        assert len(data) > 100000, name
    print(archive.name, 'documentation, speech model and executable checks passed')

def verify_manifest(dist: Path, require_source: bool) -> None:
    names = {p.asset for p in install.PACKAGES.values()}
    manifest = (dist / 'SHA256SUMS.txt').read_bytes()
    assert 0 < len(manifest) <= install.MAX_MANIFEST, 'Invalid release manifest size'
    lines = manifest.decode('ascii').splitlines()
    if require_source or any(line.endswith('  MyVoice-source.zip') for line in lines):
        names.add('MyVoice-source.zip')
    assert len(lines) == len(names), 'Missing, duplicated or unexpected release assets'
    for name in sorted(names):
        expected = install.checksum(manifest, name)
        assert f'{expected}  {name}' in lines, f'Invalid checksum line for {name}'
        path = dist / name
        assert not path.is_symlink() and path.is_file(), name
        digest = hashlib.sha256()
        with path.open('rb') as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b''):
                digest.update(chunk)
        assert digest.hexdigest() == expected, f'Stale SHA-256 for {name}'
    print('Release checksums match:', ', '.join(sorted(names)))


def verify_source(dist: Path) -> None:
    files = subprocess.check_output(['git', 'ls-files', '-z'], cwd=root).decode().rstrip('\0').split('\0')
    assert files and files[0], 'Run the source check from the release checkout'
    match = re.fullmatch(r'v(\d+\.\d+\.\d+)(?:-[a-zA-Z0-9.]+)?', install.TAG)
    assert match, 'Unexpected installer version'
    prefix = f'MyVoice-{match[1]}/'
    with zipfile.ZipFile(dist / 'MyVoice-source.zip') as source:
        members = [m for m in source.infolist() if not m.is_dir()]
        assert sorted(m.filename for m in members) == sorted(prefix + f for f in files), 'Source file set differs'
        for member in members:
            path = root / member.filename.removeprefix(prefix)
            assert not path.is_symlink() and source.read(member) == path.read_bytes(), member.filename
    print(len(files), 'source files match the checkout')


def install_bundles(dist: Path) -> None:
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp).resolve()
        for pkg in install.PACKAGES.values():
            dest = base / pkg.root
            install.install(pkg, dest, dist)
            assert hashlib.sha256((dest / pkg.model).read_bytes()).hexdigest() == model
            for program in pkg.programs:
                path = dest / program
                assert path.is_file() and path.stat().st_size > 100000, program
            print(pkg.asset, 'offline installation passed')


if __name__ == '__main__':
    if not __debug__:
        raise SystemExit('Release checks require assertions. Disable Python optimization.')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--dist', type=Path, default=root / 'dist')
    parser.add_argument('--require-source', action='store_true', help='also compare the source ZIP to this Git checkout')
    options = parser.parse_args()
    dist = options.dist
    verify_manifest(dist, options.require_source)
    if options.require_source:
        verify_source(dist)
    mac = dist / 'MyVoice-macOS-arm64.zip'
    with zipfile.ZipFile(mac) as z:
        assert all(not member.extra for member in z.infolist()), 'Mac ZIP metadata'
        check(mac, 'MyVoice.app/Contents/Resources/', ['MyVoice.app/Contents/MacOS/' + n for n in ('myvoice', 'whisper-cli')], z.read)
    win = dist / 'MyVoice-windows-x86_64.zip'
    with zipfile.ZipFile(win) as z:
        assert all(not member.extra for member in z.infolist()), 'Windows ZIP metadata'
        check(win, win.stem + '/', [win.stem + '/' + n for n in ('MyVoice.exe', 'myvoice-cli.exe', 'whisper-cli.exe')], z.read)
    linux = dist / 'MyVoice-linux-x86_64.tar.gz'
    prefix = 'MyVoice-linux-x86_64/'
    with tarfile.open(linux, 'r:gz') as t:
        assert all(not (m.uid or m.gid or m.uname or m.gname or m.pax_headers) for m in t), 'Linux tar metadata'
        def read_linux(name):
            stream = t.extractfile(name)
            assert stream is not None, name
            return stream.read()
        check(linux, prefix, [prefix + n for n in ('myvoice', 'whisper-cli')], read_linux)
    install_bundles(dist)