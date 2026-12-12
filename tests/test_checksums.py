"""Exercise packaging with tiny, local fixtures, never the checkout's build or dist."""

import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import install

PACKAGING = Path(__file__).resolve().parents[1] / "packaging"
MAC = install.PACKAGES["Darwin", "arm64"]
LINUX = install.PACKAGES["Linux", "x86_64"]
WINDOWS = install.PACKAGES["Windows", "x86_64"]
SOURCE = "MyVoice-source.zip"
COMMAND = [sys.executable, str(PACKAGING / "checksums.py"), "dist"]


def fixture(root: Path) -> None:
    (root / "packaging").mkdir(parents=True)
    for script in ("package.sh", "archive.py", "checksums.py"):
        shutil.copy(PACKAGING / script, root / "packaging")
    for name in (
        "LICENSE README.md BUILDING.md EVIDENCE.md docs/banner.svg docs/dictation.png "
        "docs/recovery.md docs/vocabulary.md docs/automation.md "
        "docs/install.md notices/test.txt models/ggml-base.bin packaging/Info.plist "
        "packaging/MyVoice.icns packaging/icon.png build/mac/whisper-cli build/linux/myvoice "
        "build/linux/whisper-cli build/windows/MyVoice.exe build/windows/myvoice-cli.exe "
        "build/windows/whisper-cli.exe"
    ).split():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"fixture")
        path.chmod(0o755)
    # Stand in for the model check, signing tools and native smoke tests only.
    for name, command in {
        "bin/shasum": "read -r line",
        "bin/codesign": "exit 0",
        "bin/plutil": "exit 0",
        "target/release/myvoice": "echo 'your country'",
    }.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"#!/bin/sh\n{command}\n")
        path.chmod(0o755)


@unittest.skipUnless(os.name == "posix", "Packaging requires macOS or Linux")
class ChecksumTests(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve(strict=True)
        self.dist = self.root / "dist"
        self.dist.mkdir()
        self.manifest = self.dist / "SHA256SUMS.txt"

    def regenerate(self, *args: str, reject: bool = False) -> str:
        result = subprocess.run(
            [*COMMAND, *args], cwd=self.root, capture_output=True, text=True, timeout=10
        )
        if reject:
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(self.manifest.read_bytes(), b"previous")
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_writer_waits_for_lock_before_discovering_archives(self) -> None:
        if sys.platform == "win32":
            self.skipTest("Package generation uses POSIX file locks")
        import fcntl

        (self.dist / MAC.asset).write_bytes(b"mac")
        fd = os.open(self.dist, os.O_RDONLY)
        self.addCleanup(os.close, fd)
        fcntl.flock(fd, fcntl.LOCK_EX)
        with subprocess.Popen(COMMAND, cwd=self.root) as writer:
            try:
                with self.assertRaises(subprocess.TimeoutExpired):
                    writer.wait(timeout=0.5)
                (self.dist / LINUX.asset).write_bytes(b"linux")
            finally:
                fcntl.flock(fd, fcntl.LOCK_UN)
            self.assertEqual(writer.wait(timeout=10), 0)
        for package in (MAC, LINUX):
            data = (self.dist / package.asset).read_bytes()
            digest = install.checksum(self.manifest.read_bytes(), package.asset)
            self.assertEqual(digest, hashlib.sha256(data).hexdigest())

    def test_release_requires_three_platforms_and_explicit_source(self) -> None:
        self.manifest.write_bytes(b"previous")
        names = [LINUX.asset, MAC.asset, WINDOWS.asset, SOURCE]
        for name in names:
            (self.dist / name).write_bytes(name.encode())
        for missing in (SOURCE, MAC.asset):
            (self.dist / missing).unlink()
            self.regenerate("--include-source", reject=True)
            (self.dist / missing).write_bytes(missing.encode())
        self.regenerate("--include-source")
        expected = [f"{hashlib.sha256(n.encode()).hexdigest()}  {n}" for n in names]
        self.assertCountEqual(self.manifest.read_text().splitlines(), expected)
        help_text = self.regenerate("--help")
        self.assertIn("python3 packaging/checksums.py dist --include-source", help_text)
        self.assertIn(SOURCE, help_text)

    def test_empty_or_nonregular_inputs_preserve_previous_manifest(self) -> None:
        self.manifest.write_bytes(b"previous")
        self.regenerate(reject=True)
        (self.dist / MAC.asset).write_bytes(b"valid")
        other = self.dist / WINDOWS.asset
        other.symlink_to(MAC.asset)
        self.regenerate(reject=True)
        other.unlink()
        other.mkdir()
        self.regenerate(reject=True)

    def test_atomic_refresh_only_lists_present_platform_archives(self) -> None:
        self.manifest.write_bytes(b"stale")
        (self.dist / SOURCE).write_bytes(b"old source")
        (self.dist / "MyVoice-extra.zip").write_bytes(b"other")
        data = b"x" * (1024 * 1024 + 1)
        (self.dist / WINDOWS.asset).write_bytes(data)
        with self.manifest.open("rb") as old:
            self.regenerate()
            self.assertEqual(old.read(), b"stale")
        expected = f"{hashlib.sha256(data).hexdigest()}  {WINDOWS.asset}\n"
        self.assertEqual(self.manifest.read_text(), expected)

    def test_fresh_builds_support_offline_install(self) -> None:
        builds: list[tuple[list[str], list[install.Package]]] = [
            (["mac"], [MAC]),
            (["cross"], [LINUX, WINDOWS]),
            ([], [MAC, LINUX, WINDOWS]),
        ]
        for args, packages in builds:
            with self.subTest(args=args):
                root = self.root / (args[0] if args else "all")
                fixture(root)
                path = f"{root}/bin:{Path(sys.executable).parent}:{os.environ['PATH']}"
                result = subprocess.run(
                    ["bash", "packaging/package.sh", *args],
                    cwd=root,
                    env=dict(os.environ, PATH=path),
                    capture_output=True,
                    timeout=30,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                dist = root / "dist"
                manifest = dist / "SHA256SUMS.txt"
                self.assertTrue(manifest.is_file(), "missing SHA256SUMS.txt")
                self.assertEqual(len(manifest.read_text().splitlines()), len(packages))
                for package in packages:
                    dest = root / package.root
                    with patch.object(install, "elevated", return_value=False):
                        install.install(package, dest, dist)
                    self.assertEqual((dest / package.model).read_bytes(), b"fixture")
                    docs = (dest / package.model).parent / "docs"
                    for guide in ("automation.md", "recovery.md", "vocabulary.md"):
                        self.assertEqual((docs / guide).read_bytes(), b"fixture")
