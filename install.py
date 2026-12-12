#!/usr/bin/env python3
"""Install a portable MyVoice release for the current user (Python 3.10+)."""

import argparse
import ctypes
import hashlib
import http.client
import os
import platform
import re
import secrets
import shutil
import stat
import sys
import tarfile
import urllib.request
import zipfile
import zlib
from contextlib import ExitStack, contextmanager, suppress
from functools import partial
from pathlib import Path, PureWindowsPath
from typing import NamedTuple

if sys.version_info < (3, 10):
    raise SystemExit("MyVoice installation requires Python 3.10 or newer")

TAG = "v0.1.0-alpha.1"
RELEASE = f"https://github.com/GitDakky/MyVoice/releases/download/{TAG}/"
MAX_MANIFEST = 64 * 1024
MAX_ARCHIVE = 256 * 1024 * 1024
FILE_ATTRIBUTE_REPARSE_POINT = 0x400  # Windows filesystem and ZIP attributes.
NOTICE = (
    "Unsigned release: SHA-256 from the same source checks integrity, not publisher identity. "
    "Only use a trusted installer and release. Respect your operating system's warnings."
)


class Package(NamedTuple):
    asset: str
    root: str
    programs: tuple[str, ...]
    model: str = "ggml-base.bin"


PACKAGES = {
    ("Darwin", "arm64"): Package(
        "MyVoice-macOS-arm64.zip",
        "MyVoice.app",
        ("Contents/MacOS/myvoice", "Contents/MacOS/whisper-cli"),
        "Contents/Resources/ggml-base.bin",
    ),
    ("Windows", "x86_64"): Package(
        "MyVoice-windows-x86_64.zip",
        "MyVoice-windows-x86_64",
        ("MyVoice.exe", "myvoice-cli.exe", "whisper-cli.exe"),
    ),
    ("Linux", "x86_64"): Package(
        "MyVoice-linux-x86_64.tar.gz", "MyVoice-linux-x86_64", ("myvoice", "whisper-cli")
    ),
}


def default_dest(system: str) -> Path:
    home = Path.home()
    if system == "Darwin":
        return home / "Applications/MyVoice.app"
    if system == "Windows":
        local = Path(os.environ.get("LOCALAPPDATA") or home / "AppData/Local")
        if not local.is_absolute():
            raise ValueError("LOCALAPPDATA must be absolute")
        return local / "Programs/MyVoice"
    return home / ".local/opt/MyVoice"


def local_path(path: Path) -> Path:
    """Anchor relative input without resolving links or collapsing '..'."""
    if not path.anchor:
        path = Path.cwd() / path
    if not path.is_absolute() or path.anchor == "//" or ".." in path.parts or "\0" in str(path):
        raise ValueError(f"Ambiguous installation path: {path}")
    if isinstance(path, PureWindowsPath):
        # Only local drives; reject device paths, streams and Win32 aliases.
        if not re.fullmatch(r"[A-Za-z]:\\", path.anchor) or any(
            part.endswith((".", " "))
            or re.search(r'[<>:"|?*\x00-\x1f]', part)
            or re.match(
                r"(?i)^(con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[0-9¹²³]) *(\.|$)", part
            )
            for part in path.parts[1:]
        ):
            raise ValueError(f"Ambiguous Windows path: {path}")
    return path


def checked_lstat(path: Path) -> os.stat_result:
    if sys.platform == "win32":
        # lstat can follow reparse points other than name surrogates.
        attributes = ctypes.windll.kernel32.GetFileAttributesW(str(path))
        if attributes == -1:
            raise ctypes.WinError()
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError(f"Refusing Windows reparse point: {path}")
    info = path.lstat()
    if getattr(info, "st_file_attributes", 0) & FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError(f"Refusing Windows reparse point: {path}")
    return info


def check_directory(directory: Path) -> os.stat_result:
    """Read-only preflight. Mutations additionally require a bound directory."""
    for part in (*reversed(directory.parents), directory):
        info = checked_lstat(part)
        if not stat.S_ISDIR(info.st_mode):
            raise ValueError(f"Expected a directory, not a symlink or special file: {part}")
    return info


def check_file(path: Path) -> os.stat_result:
    check_directory(path.parent)
    info = checked_lstat(path)
    if not stat.S_ISREG(info.st_mode):
        raise ValueError(f"Expected a regular file, not a symlink or special file: {path}")
    return info


def open_regular(path: Path):
    before = check_file(path)

    def opener(name: str, flags: int) -> int:
        # Also avoid blocking if a FIFO is substituted between lstat and open.
        nofollow = getattr(os, "O_NOFOLLOW_ANY", getattr(os, "O_NOFOLLOW", 0))
        return os.open(name, flags | nofollow | getattr(os, "O_NONBLOCK", 0))

    stream = open(path, "rb", opener=opener)
    try:
        opened = os.fstat(stream.fileno())
        if not os.path.samestat(before, opened) or not os.path.samestat(opened, check_file(path)):
            raise ValueError(f"File changed during open: {path}")
        return stream
    except BaseException:
        stream.close()
        raise


def check_destination(dest: Path) -> None:
    check_directory(dest.parent)
    try:
        checked_lstat(dest)
    except FileNotFoundError:
        return
    raise FileExistsError(f"Destination already exists: {dest}")


def _windows_guard(path: Path, stack: ExitStack) -> None:
    """Pin a single component while all its parents are already guarded."""
    if sys.platform != "win32":
        raise OSError("Windows directory guards unavailable")
    from ctypes import wintypes as w

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    create = kernel.CreateFileW
    create.argtypes = (w.LPCWSTR, w.DWORD, w.DWORD, w.LPVOID, w.DWORD, w.DWORD, w.HANDLE)
    create.restype = w.HANDLE
    # FILE_LIST_DIRECTORY participates in share checks; FILE_READ_ATTRIBUTES alone
    # does not. Share only reads, denying both rename/delete and write handles.
    handle = create(str(path), 0x01 | 0x80, 1, None, 3, 0x02000000 | 0x00200000, None)
    if handle == w.HANDLE(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    stack.callback(kernel.CloseHandle, w.HANDLE(handle))
    # OPEN_REPARSE_POINT | BACKUP_SEMANTICS: inspect the directory itself, not
    # its target, even if it changed between the preflight and CreateFileW.
    attributes = (w.DWORD * 2)()  # FILE_ATTRIBUTE_TAG_INFO
    if not kernel.GetFileInformationByHandleEx(
        w.HANDLE(handle), 9, attributes, ctypes.sizeof(attributes)
    ):
        raise ctypes.WinError(ctypes.get_last_error())
    if attributes[0] & FILE_ATTRIBUTE_REPARSE_POINT or not attributes[0] & 0x10:
        raise ValueError(f"Expected a directory, not a reparse point: {path}")


class _Directory(NamedTuple):
    path: Path
    fd: int | None  # None only on Windows, with the entire chain held open.
    info: os.stat_result

    def check(self) -> None:
        if not os.path.samestat(self.info, check_directory(self.path)):
            raise ValueError(f"Directory changed: {self.path}")

    def child(self, path: Path):
        if path.parent != self.path or not path.name or path.name == "..":
            raise ValueError(f"Expected a direct child of {self.path}: {path}")
        return path.name if self.fd is not None else path

    def stat(self, path: Path) -> os.stat_result:
        name = self.child(path)
        if self.fd is None:
            return checked_lstat(path)
        return os.stat(name, dir_fd=self.fd, follow_symlinks=False)

    def mkdir(self, path: Path) -> os.stat_result:
        os.mkdir(self.child(path), mode=0o700, dir_fd=self.fd)
        self.check()
        created = self.stat(path)
        if not stat.S_ISDIR(created.st_mode):
            raise ValueError(f"Expected a directory, not a symlink or special file: {path}")
        return created

    def remove(self, path: Path, original: os.stat_result) -> None:
        self.check()
        if not os.path.samestat(original, self.stat(path)):
            raise ValueError(f"Refusing to remove a changed staging entry: {path}")
        remove = os.rmdir if stat.S_ISDIR(original.st_mode) else os.unlink
        remove(self.child(path), dir_fd=self.fd)


def _bind(stack: ExitStack, path: Path, before: os.stat_result, parent=None) -> _Directory:
    """Open the anchor or a single child and keep it selected until stack exit."""
    if not stat.S_ISDIR(before.st_mode):
        raise ValueError(f"Expected a directory, not a symlink or special file: {path}")
    if os.name == "nt":
        _windows_guard(path, stack)
        fd = None
        opened = checked_lstat(path)
    else:
        flags = getattr(os, "O_PATH", os.O_RDONLY) | os.O_DIRECTORY | os.O_NOFOLLOW
        name = parent.child(path) if parent else path.anchor
        fd = os.open(name, flags, dir_fd=parent.fd if parent else None)
        stack.callback(os.close, fd)
        opened = os.fstat(fd)
    if not os.path.samestat(before, opened):
        raise ValueError(f"Directory changed during open: {path}")
    return _Directory(path, fd, opened)


def _existing(stack: ExitStack, path: Path, *, allow_missing=False) -> _Directory:
    """Bind the existing prefix before preflight; never restart from a path later."""
    anchor = Path(path.anchor)
    parent = _bind(stack, anchor, checked_lstat(anchor))
    for name in path.parts[1:]:
        child = parent.path / name
        try:
            info = parent.stat(child)
        except FileNotFoundError:
            if allow_missing:
                break
            raise
        parent = _bind(stack, child, info, parent)
    parent.check()
    return parent


class _Stage:
    def __init__(self, work: _Directory):
        self.work = work
        self.entries: dict[Path, os.stat_result] = {}

    @contextmanager
    def directory(self, path: Path, *, create=True):
        # Traverse only directories we created. Reopen by identity so handle use
        # scales with path depth, not the number of entries in an archive.
        with ExitStack() as stack:
            parent = self.work
            for name in path.relative_to(parent.path).parts:
                child = parent.path / name
                if child not in self.entries:
                    if not create:
                        raise ValueError(f"Unknown staging directory: {child}")
                    self.entries[child] = parent.mkdir(child)
                parent = _bind(stack, child, self.entries[child], parent)
            parent.check()
            yield parent

    @contextmanager
    def new_file(self, path: Path):
        with self.directory(path.parent) as parent:
            flags = os.O_RDWR | os.O_CREAT | os.O_EXCL
            flags |= os.O_BINARY if os.name == "nt" else os.O_NOFOLLOW
            fd = os.open(parent.child(path), flags, 0o600, dir_fd=parent.fd)
            with os.fdopen(fd, "w+b") as stream:
                self.entries[path] = os.fstat(fd)
                yield stream

    def cleanup(self) -> None:
        # No recursive deletion or discovery of children by name. An unexpected
        # entry makes rmdir fail rather than authorizing deletion of its contents.
        for path, original in reversed(self.entries.items()):
            with self.directory(path.parent, create=False) as parent:
                parent.remove(path, original)


def members(path: Path, src):
    """Yield metadata and deferred readers for directories and regular files only."""
    if path.suffix == ".zip":
        with zipfile.ZipFile(src) as z:
            for entry in z.infolist():
                mode = entry.external_attr >> 16
                kind = stat.S_IFDIR if entry.is_dir() else stat.S_IFREG
                reparse = entry.external_attr & FILE_ATTRIBUTE_REPARSE_POINT
                if stat.S_IFMT(mode) not in (0, kind) or reparse:
                    raise ValueError("Unsupported archive member (link or special file)")
                reader = None if entry.is_dir() else partial(z.open, entry)
                yield entry.orig_filename.removesuffix("/"), mode, entry.file_size, reader
    else:
        with tarfile.open(fileobj=src, mode="r:gz") as tar:
            for item in tar:
                if item.type not in (tarfile.DIRTYPE, tarfile.REGTYPE, tarfile.AREGTYPE):
                    raise ValueError("Unsupported archive member (link or special file)")
                read_tar = None if item.isdir() else partial(tar.extractfile, item)
                yield item.name, item.mode, item.size, read_tar


def safe_component(part: str) -> bool:
    # Portable release names only: no separators, drives, streams, dot segments or devices.
    return bool(
        re.fullmatch(r"[a-zA-Z0-9_.+-]{1,128}", part)
        and not part.endswith(".")
        and not re.match(r"(?i)^(con|prn|aux|nul|com\d|lpt\d)(\.|$)", part)
    )


def extract(archive: Path, package: Package, *, stage=None, stream=None) -> Path:
    archive = local_path(archive)
    if stage is None:
        with ExitStack() as stack:
            work = _existing(stack, archive.parent)
            src = stack.enter_context(open_regular(archive))
            return _extract(archive, package, _Stage(work), src)
    return _extract(archive, package, stage, stream)


def _extract(archive: Path, package: Package, stage: _Stage, stream) -> Path:
    root = archive.parent / package.root
    with stage.directory(root):
        if not os.path.samestat(os.fstat(stream.fileno()), check_file(archive)):
            raise ValueError(f"Staged archive changed: {archive}")
    modes = {}
    seen = set()
    remaining = 512 * 1024 * 1024
    for name, mode, size, reader in members(archive, stream):
        parts = name.split("/")
        if parts[0] != package.root or len(parts) > 16 or not all(map(safe_component, parts)):
            raise ValueError(f"Unsafe archive path: {name!r}")
        if name.lower() in seen:
            raise ValueError(f"Duplicate archive path: {name!r}")
        seen.add(name.lower())
        if len(seen) > 1024 or not 0 <= size <= remaining:
            raise ValueError("Archive exceeds installation limits")
        remaining -= size
        out = archive.parent.joinpath(*parts)
        if reader is None:
            with stage.directory(out):
                pass
            continue
        with reader() as src, stage.new_file(out) as dst:
            shutil.copyfileobj(src, dst)
            if dst.tell() != size:
                raise ValueError(f"Invalid file size: {name}")
            if os.name != "nt":
                os.fchmod(dst.fileno(), 0o600 | (mode & 0o155))  # No set-id or shared write.
        if not os.path.samestat(stage.entries[out], check_file(out)):
            raise ValueError(f"Extracted file changed: {out}")
        modes[out.relative_to(root).as_posix()] = mode
    for name in (*package.programs, package.model):
        if name not in modes or not check_file(root / name).st_size:
            raise ValueError(f"Missing or empty file: {name}")
        if name != package.model and not name.endswith(".exe") and not modes[name] & stat.S_IXUSR:
            raise ValueError(f"Not executable: {name}")
    return root


def checksum(manifest: bytes, asset: str) -> str:
    if len(manifest) > MAX_MANIFEST:
        raise ValueError("Checksum manifest exceeds size limit")
    pattern = r"^([0-9a-fA-F]{64}) [ *]" + re.escape(asset) + r"\r?$"
    matches = re.findall(pattern, manifest.decode("ascii"), re.MULTILINE)
    if len(matches) != 1:
        raise ValueError(f"Expected exactly one SHA-256 checksum for {asset}")
    return matches[0].lower()


def publish(root: Path, dest: Path, *, stage=None, parent=None) -> None:
    """Rename atomically without replacing even an empty directory created mid-install."""
    root, dest = local_path(root), local_path(dest)
    with ExitStack() as stack:
        if stage is None:
            source = _existing(stack, root.parent)
            original = source.stat(root)
        else:
            source = stage.work
            original = stage.entries[root]
        if parent is None:
            parent = _existing(stack, dest.parent)
        source.check()
        parent.check()
        if not os.path.samestat(original, check_directory(root)):
            raise ValueError(f"Staged root changed: {root}")
        _rename(source, root, parent, dest)


def _rename(source: _Directory, root: Path, parent: _Directory, dest: Path) -> None:
    check_destination(dest)
    src, dst = source.child(root), parent.child(dest)
    if os.name == "nt":
        os.rename(src, dst)  # Windows rename never replaces an existing destination.
        return
    libc = ctypes.CDLL(None, use_errno=True)
    args = source.fd, os.fsencode(src), parent.fd, os.fsencode(dst)
    if sys.platform == "darwin":
        result = libc.renameatx_np(*args, 4)  # RENAME_EXCL
    elif hasattr(libc, "renameat2"):
        result = libc.renameat2(*args, 1)  # RENAME_NOREPLACE
    else:
        raise OSError("System lacks a safe no-replace rename")
    if result:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), str(dest))


class HTTPSRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not newurl.lower().startswith("https://"):
            raise ValueError("Refusing a non-HTTPS redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def open_asset(source: Path | None, name: str):
    if source is None:
        return urllib.request.build_opener(HTTPSRedirect()).open(RELEASE + name, timeout=60)
    return open_regular(local_path(source / name))


def elevated() -> bool:
    if sys.platform == "win32":
        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    else:
        return os.geteuid() == 0


@contextmanager
def _install_cleanup():
    cleanup = ExitStack()
    try:
        yield cleanup
    except BaseException:
        # Refusing to remove a changed or nonempty directory must not mask
        # the installation error. Still run every callback in reverse order.
        try:
            cleanup.close()
        except (OSError, ValueError):
            with suppress(OSError, ValueError):  # stderr may itself be closed.
                print("Warning: staging cleanup incomplete; files may remain.", file=sys.stderr)
        raise
    else:
        cleanup.close()  # A cleanup failure on its own must still propagate.


def install(package: Package, dest: Path, source: Path | None) -> None:
    if elevated():
        raise PermissionError("Run the installer as an ordinary user, without elevation")
    dest = local_path(dest)
    with _install_cleanup() as cleanup:
        parent = _existing(cleanup, dest.parent, allow_missing=True)
        if parent.path == dest.parent:
            check_destination(dest)
        if source is not None:
            source = local_path(source)
            for name in ("SHA256SUMS.txt", package.asset):
                check_file(source / name)
        parent.check()
        for name in dest.parent.relative_to(parent.path).parts:
            child = parent.path / name
            parent = _bind(cleanup, child, parent.mkdir(child), parent)
        check_destination(dest)
        work = parent.path / (".myvoice-" + secrets.token_hex(12))
        original = parent.mkdir(work)
        # Clean known children while work is pinned, close the handle (required
        # before rmdir on Windows), then remove only the original empty work dir.
        cleanup.callback(parent.remove, work, original)
        bound = _bind(cleanup, work, original, parent)
        stage = _Stage(bound)
        cleanup.callback(stage.cleanup)
        archive = work / package.asset
        with open_asset(source, "SHA256SUMS.txt") as manifest:
            expected = checksum(manifest.read(MAX_MANIFEST + 1), package.asset)
        digest = hashlib.sha256()
        with stage.new_file(archive) as dst:
            with open_asset(source, package.asset) as src:
                while chunk := src.read(1024 * 1024):
                    if dst.tell() + len(chunk) > MAX_ARCHIVE:
                        raise ValueError("Archive exceeds size limit")
                    digest.update(chunk)
                    dst.write(chunk)
            if digest.hexdigest() != expected:
                raise ValueError("SHA-256 verification failed")
            # Extract from the verified open file, never reopen a replaceable name.
            dst.seek(0)
            root = extract(archive, package, stage=stage, stream=dst)
        publish(root, dest, stage=stage, parent=parent)
        stage.entries = {archive: stage.entries[archive]}  # Published files are no longer ours.


def main(argv=None):
    parser = argparse.ArgumentParser(description=f"{__doc__} GitDakky/MyVoice {TAG}", epilog=NOTICE)
    parser.add_argument("--version", action="version", version=f"MyVoice installer {TAG}")
    parser.add_argument(
        "--from-dir", type=Path, help="use local SHA256SUMS.txt and archive instead of HTTPS"
    )
    parser.add_argument(
        "--dest", type=Path, help="exact new install directory or .app path (default: per-user)"
    )
    args = parser.parse_args(argv)
    machine = platform.machine().lower()
    host = platform.system(), {"amd64": "x86_64", "aarch64": "arm64"}.get(machine, machine)
    if host not in PACKAGES:
        parser.error(f"Unsupported host: {host}")
    try:
        if host[0] == "Darwin":
            version = platform.mac_ver()[0]
            if not version or int(version.split(".")[0]) < 15:
                parser.error("MyVoice requires macOS 15 or later")
        if host[0] == "Linux":
            libc, version = platform.libc_ver()
            match = re.match(r"^(\d+)\.(\d+)", version)
            if libc != "glibc" or not match or tuple(map(int, match.groups())) < (2, 35):
                parser.error("MyVoice requires glibc 2.35 or later on Linux")
        dest = args.dest.expanduser() if args.dest else default_dest(host[0])
        print(NOTICE)
        install(PACKAGES[host], dest, args.from_dir.expanduser() if args.from_dir else None)
    except (
        OSError,
        ValueError,
        tarfile.TarError,
        zipfile.BadZipFile,
        EOFError,
        RuntimeError,
        http.client.HTTPException,
        zlib.error,
    ) as exc:
        parser.exit(1, f"Installation failed: {exc}\n")
    print(f"Installed MyVoice at {dest}")


if __name__ == "__main__":
    main()
