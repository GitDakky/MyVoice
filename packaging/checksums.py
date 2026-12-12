"""Regenerate SHA256SUMS.txt for the platform archives present in a build directory."""

import argparse
import fcntl
import hashlib
import os
import stat
import tempfile
from pathlib import Path

PLATFORMS = (
    "MyVoice-linux-x86_64.tar.gz",
    "MyVoice-macOS-arm64.zip",
    "MyVoice-windows-x86_64.zip",
)
SOURCE = "MyVoice-source.zip"


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    # Don't follow links or block on a FIFO before checking the opened file.
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise ValueError(f"Expected a regular archive: {path}")
        while chunk := os.read(fd, 1024 * 1024):
            digest.update(chunk)
    finally:
        os.close(fd)
    return digest.hexdigest()


def manifest_text(dist: Path, include_source: bool) -> str:
    lines = []
    names = (*PLATFORMS, SOURCE) if include_source else PLATFORMS
    for name in sorted(names):
        try:
            digest = sha256(dist / name)
        except FileNotFoundError:
            if include_source:
                raise
            continue
        lines.append(f"{digest}  {name}\n")
    if not lines:
        raise ValueError(f"No platform archives found in {dist}")
    return "".join(lines)


def generate(dist: Path, include_source: bool = False) -> None:
    # Lock the stable directory, not the manifest inode that each writer replaces.
    fd = os.open(dist, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        text = manifest_text(dist, include_source)
        with tempfile.TemporaryDirectory(dir=dist, prefix=".checksums-") as tmp:
            manifest = Path(tmp) / "SHA256SUMS.txt"
            manifest.write_text(text, encoding="ascii")
            manifest.replace(dist / manifest.name)
    finally:
        os.close(fd)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="Before release: python3 packaging/checksums.py dist --include-source",
        formatter_class=argparse.RawTextHelpFormatter,
    )
    parser.add_argument("dist", type=Path)
    parser.add_argument(
        "--include-source",
        action="store_true",
        help=f"Require {SOURCE} and all three platform archives.\n"
        "Use only after rebuilding all four.",
    )
    args = parser.parse_args()
    try:
        generate(args.dist, args.include_source)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
