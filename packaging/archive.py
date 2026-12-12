"""Package only ordinary staging files without owner names or OS metadata."""

import sys
import tarfile
import zipfile
from pathlib import Path


def neutral(info: tarfile.TarInfo) -> tarfile.TarInfo:
    if not (info.isfile() or info.isdir()):
        raise ValueError(f"Unexpected member {info.name}")
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    info.pax_headers = {}
    return info


def bundle(root: Path, dest: Path) -> None:
    files = [root, *sorted(root.rglob("*"))]
    if any(p.is_symlink() or not (p.is_dir() or p.is_file()) for p in files):
        raise ValueError("Only package regular files and directories")
    if dest.suffix == ".zip":
        with zipfile.ZipFile(dest, "x", compression=zipfile.ZIP_DEFLATED) as z:
            for path in files:
                z.write(path, path.relative_to(root.parent))
    else:
        with tarfile.open(dest, "x:gz", format=tarfile.USTAR_FORMAT) as tar:
            for path in files:
                tar.add(path, str(path.relative_to(root.parent)), recursive=False, filter=neutral)


if __name__ == "__main__":
    bundle(Path(sys.argv[1]), Path(sys.argv[2]))
