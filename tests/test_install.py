"""Offline installer tests: python3 -B -m unittest discover -s tests."""

import ctypes
import hashlib
import io
import os
import stat
import sys
import tarfile
import tempfile
import unittest
import urllib.request
import zipfile
from contextlib import contextmanager
from pathlib import Path, PureWindowsPath
from types import SimpleNamespace
from typing import cast
from unittest.mock import patch

import install

LINUX = "MyVoice-linux-x86_64"


def link_directory(link, target):
    if os.name == "nt":
        import _winapi

        _winapi.CreateJunction(str(target), str(link))
    else:
        link.symlink_to(target, target_is_directory=True)


class InstallerTests(unittest.TestCase):
    def setUp(self):
        privileges = patch.object(install, "elevated", return_value=False)
        self.elevated = privileges.start()
        self.addCleanup(privileges.stop)
        libc = patch("platform.libc_ver", return_value=("glibc", "2.36"))
        self.libc = libc.start()
        self.addCleanup(libc.stop)
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        # macOS may spell the temporary root via /var -> /private/var.
        self.sandbox = Path(temp.name).resolve(strict=True)
        self.source = self.sandbox / "release"
        self.source.mkdir()
        self.dest = self.sandbox / "user installs" / "custom"
        self.sums = self.source / "SHA256SUMS.txt"

    def checksum(self, archive):
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.sums.write_text(f"{digest}  {archive.name}\n", encoding="ascii")

    def linux(self, extra=None, mode=0o755):
        archive = self.source / f"{LINUX}.tar.gz"
        with tarfile.open(archive, "w:gz") as bundle:
            for name in ("myvoice", "whisper-cli", "ggml-base.bin"):
                info = tarfile.TarInfo(f"{LINUX}/{name}")
                info.mode = 0o644 if name.endswith(".bin") else mode
                info.size = len(name)
                bundle.addfile(info, io.BytesIO(name.encode()))
            if extra is not None:
                bundle.addfile(extra)
        self.checksum(archive)
        return archive

    def run_local(self, system="Linux", machine="x86_64"):
        with (
            patch("platform.system", return_value=system),
            patch("platform.machine", return_value=machine),
            patch("urllib.request.OpenerDirector.open", side_effect=AssertionError("network")),
            patch("sys.stdout", new_callable=io.StringIO),
        ):
            install.main(["--from-dir", str(self.source), "--dest", str(self.dest)])

    def test_offline_install_into_exact_destination(self):
        self.linux()
        self.run_local()
        for name in ("myvoice", "whisper-cli", "ggml-base.bin"):
            self.assertEqual((self.dest / name).read_text(), name)
        self.assertEqual(list(self.dest.parent.iterdir()), [self.dest])

    def test_relative_source_and_nested_destination(self):
        self.linux()
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(self.sandbox)
        self.source = Path("release")
        self.dest = Path("user installs/MyVoice/custom")
        self.run_local()
        self.assertEqual((self.dest / "myvoice").read_text(), "myvoice")

    def assert_refused(self, match, *host):
        with (
            patch("sys.stderr", new_callable=io.StringIO) as err,
            self.assertRaises(SystemExit) as failure,
        ):
            self.run_local(*host)
        self.assertNotEqual(failure.exception.code, 0)
        self.assertRegex(err.getvalue(), match)
        self.assertFalse(self.dest.exists())
        if self.dest.parent.exists():
            self.assertEqual(list(self.dest.parent.iterdir()), [])

    def test_manifest_requires_one_exact_digest_and_filename(self):
        archive = self.linux()
        good = self.sums.read_text()
        for line in (
            good * 2,
            good.replace(archive.name, "./" + archive.name),
            good.rstrip() + ".bak",
            "a" + good,
            good.upper(),
        ):
            with self.subTest(line=line):
                self.sums.write_text(line)
                self.assert_refused("SHA-256")

    def test_tampering_detected_before_unpacking(self):
        self.linux().write_bytes(b"not a tar file")
        with patch("tarfile.open", side_effect=AssertionError("unverified archive")):
            self.assert_refused("SHA-256")

    def test_tar_traversal_links_and_devices(self):
        for name in (f"{LINUX}/../escape", "/absolute", "wrong/root", f"{LINUX}/C:drive"):
            with self.subTest(name=name):
                self.linux(tarfile.TarInfo(name))
                self.assert_refused("Unsafe")
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.CHRTYPE, tarfile.FIFOTYPE):
            with self.subTest(kind=kind):
                item = tarfile.TarInfo(f"{LINUX}/other")
                item.type = kind
                item.linkname = f"{LINUX}/myvoice"
                self.linux(item)
                self.assert_refused("Unsupported")

    def test_reject_non_executable_programs(self):
        self.linux(mode=0o644)
        self.assert_refused("executable")

    @unittest.skipIf(os.name == "nt", "POSIX permission bits")
    def test_execution_bits_but_no_privileged_modes(self):
        self.linux(mode=0o6775)
        self.run_local()
        for name in ("myvoice", "whisper-cli"):
            self.assertEqual(stat.S_IMODE((self.dest / name).stat().st_mode), 0o755)
        self.assertFalse((self.dest / "ggml-base.bin").stat().st_mode & 0o111)

    def test_zip_unsafe_members(self):
        archive = self.source / "MyVoice-windows-x86_64.zip"
        for name, attributes in (
            ("../escape", 0),
            (r"..\escape", 0),
            ("C:/escape", 0),
            ("NUL.txt", 0),
            ("tool:stream", 0),
            ("link", stat.S_IFLNK << 16),
            ("reparse", 0x400),
        ):
            with self.subTest(name=name):
                item = zipfile.ZipInfo(f"{archive.stem}/{name}")
                item.external_attr = attributes
                with zipfile.ZipFile(archive, "w") as bundle:
                    bundle.writestr(item, b"../../escape")
                self.checksum(archive)
                self.assert_refused("Unsafe archive|Unsupported archive", "Windows", "AMD64")

    def test_no_overwrite_including_empty_directory_at_commit(self):
        self.linux()
        self.dest.mkdir(parents=True)
        with patch("sys.stderr", new_callable=io.StringIO), self.assertRaises(SystemExit):
            self.run_local()
        with self.assertRaises(FileExistsError):
            install.publish(self.source, self.dest)
        self.assertEqual(list(self.dest.iterdir()), [])
        self.assertTrue(self.sums.is_file())

    @unittest.skipIf(os.name == "nt", "Windows symlinks may require elevation")
    def test_reject_staged_link_and_dangling_destination(self):
        archive = self.linux()
        original = archive.rename(self.source / "original")
        archive.symlink_to(original)
        self.assert_refused("regular file")
        self.assertFalse(self.dest.parent.exists())
        self.dest.parent.mkdir()
        self.dest.symlink_to(self.source / "missing")
        with patch("sys.stderr", new_callable=io.StringIO) as err, self.assertRaises(SystemExit):
            self.run_local()
        self.assertIn("already exists", err.getvalue())
        self.assertTrue(self.dest.is_symlink())

    def test_https_release_urls_and_integrity_notice(self):
        archive = self.linux()
        base = "https://github.com/GitDakky/MyVoice/releases/download/v0.1.0-alpha.1/"
        streams = [io.BytesIO(f.read_bytes()) for f in (self.sums, archive)]
        with (
            patch("platform.system", return_value="Linux"),
            patch("platform.machine", return_value="x86_64"),
            patch("urllib.request.OpenerDirector.open", side_effect=streams) as fetch,
            patch("sys.stdout", new_callable=io.StringIO) as output,
        ):
            install.main(["--dest", str(self.dest)])
        self.assertEqual(
            [call.args[0] for call in fetch.call_args_list],
            [base + "SHA256SUMS.txt", base + archive.name],
        )
        self.assertIn("not publisher identity", output.getvalue())
        self.assertTrue((self.dest / "myvoice").is_file())

    def test_no_insecure_redirects(self):
        req = urllib.request.Request("https://example.invalid/source")
        for scheme in ("http", "ftp", "file"):
            with self.subTest(scheme=scheme), self.assertRaisesRegex(ValueError, "HTTPS"):
                install.HTTPSRedirect().redirect_request(
                    req, None, 302, "", {}, f"{scheme}://example.invalid/asset"
                )

    def test_bounded_manifest_and_archive(self):
        archive = self.linux()
        with self.sums.open("ab") as stream:
            stream.write(b"x" * 65536)
        self.assert_refused("limit")
        self.checksum(archive)
        with patch.object(install, "MAX_ARCHIVE", 1):
            self.assert_refused("limit")

    def test_ambiguous_paths_and_incomplete_bundle(self):
        archive = self.linux(tarfile.TarInfo(f"{LINUX}/MYVOICE"))
        self.assert_refused("Duplicate")
        with tarfile.open(archive, "w:gz") as bundle:
            bundle.addfile(tarfile.TarInfo(f"{LINUX}/myvoice"))
        self.checksum(archive)
        self.assert_refused("Missing or empty")

    def test_elevated_process_cannot_install(self):
        self.linux()
        self.elevated.return_value = True
        self.assert_refused("ordinary user")
        self.assertFalse(self.dest.parent.exists())

    def test_macos_minimum_version_before_file_access(self):
        with patch("platform.mac_ver", return_value=("14.7", (), "arm64")):
            self.assert_refused("macOS 15", "Darwin", "arm64")
        self.assertFalse(self.dest.parent.exists())

    def test_linux_requires_compatible_glibc_before_file_access(self):
        for libc in [("musl", "1.2"), ("glibc", "2.34"), ("", "")]:
            with self.subTest(libc=libc):
                self.libc.return_value = libc
                self.assert_refused("glibc 2.35")
                self.assertFalse(self.dest.parent.exists())

    @unittest.skipIf(os.name == "nt", "Windows symlinks may require elevation")
    def test_symlinked_install_directory_parent(self):
        self.linux()
        other = self.source.parent / "other"
        other.mkdir()
        self.dest.parent.symlink_to(other, target_is_directory=True)
        self.assert_refused("symlink")
        self.assertEqual(list(other.iterdir()), [])

    def test_open_asset_rejects_linked_source(self):
        self.linux()
        alias = self.sandbox / "alias"
        link_directory(alias, self.source)
        with self.assertRaisesRegex(ValueError, "symlink|reparse"):
            with install.open_asset(alias, self.sums.name):
                self.fail("opened a manifest via a symlink")

    def test_open_asset_rejects_file_changed_during_open(self):
        self.linux()
        lstat = Path.lstat
        changed = False

        def swap_file(path):
            nonlocal changed
            info = lstat(path)
            if path == self.sums and not changed:
                changed = True
                path.rename(self.sandbox / "original")
                path.write_bytes(b"replacement")
            return info

        with patch.object(Path, "lstat", swap_file), self.assertRaisesRegex(ValueError, "changed"):
            with install.open_asset(self.source, self.sums.name):
                self.fail("accepted a substituted manifest")

    def test_linked_source_ancestor_before_mkdir(self):
        self.linux()
        real = self.sandbox / "real"
        real.mkdir()
        self.source.rename(real / "release")
        alias = self.sandbox / "alias"
        link_directory(alias, real)
        self.source = alias / "release"
        self.assert_refused("symlink|reparse")
        self.assertFalse(self.dest.parent.exists())

    def test_linked_destination_ancestor_before_mkdir(self):
        self.linux()
        other = self.sandbox / "other"
        other.mkdir()
        alias = self.sandbox / "alias"
        link_directory(alias, other)
        self.dest = alias / "missing" / "nested" / "MyVoice"
        self.assert_refused("symlink|reparse")
        self.assertEqual(list(other.iterdir()), [])

    def test_reparse_points_in_directories_and_regular_files(self):
        archive = self.linux()
        ancestor = self.dest.parent
        ancestor.mkdir()
        lstat = Path.lstat

        def metadata(path):
            info = lstat(path)
            if path == reparse:
                return SimpleNamespace(st_mode=info.st_mode, st_file_attributes=0x400)
            return info

        for reparse in (self.source, self.sums, archive, ancestor):
            with self.subTest(reparse=reparse), patch.object(Path, "lstat", metadata):
                self.dest = ancestor / reparse.name / "MyVoice"
                self.assert_refused("reparse")
                self.assertFalse(self.dest.parent.exists())

    def test_windows_reparse_attribute_checked_before_lstat_can_follow(self):
        self.linux()
        lstat = Path.lstat

        def attributes(name):
            return 0x400 if Path(name) == self.source else 0x10

        def guarded(path):
            if path == self.source:
                self.fail("queried a reparse point with lstat")
            return lstat(path)

        with (
            patch.object(install.sys, "platform", "win32"),
            patch.object(install.ctypes, "windll", create=True) as dll,
            patch.object(Path, "lstat", guarded),
            self.assertRaisesRegex(ValueError, "reparse"),
        ):
            dll.kernel32.GetFileAttributesW.side_effect = attributes
            install.open_asset(self.source, self.sums.name)

    def test_parent_traversal_is_not_normalized_away(self):
        self.linux()
        source, dest = self.source, self.dest
        with self.subTest(option="--from-dir"):
            self.source = source / ".." / source.name
            self.assert_refused("[Aa]mbiguous|[Uu]nsafe")
            self.assertFalse(dest.parent.exists())
        with self.subTest(option="--dest"):
            self.source = source
            self.dest = self.sandbox / "missing" / ".." / "nested" / "MyVoice"
            self.assert_refused("[Aa]mbiguous|[Uu]nsafe")
            self.assertFalse((self.sandbox / "missing").exists())

    def test_ambiguous_windows_paths_rejected_before_filesystem_access(self):
        for name in (
            r"D:relative",
            r"\rooted",
            r"\\?\C:\dir",
            r"\\server\share\dir",
            r"C:\dir.\MyVoice",
            r"C:\dir \MyVoice",
            r"C:\file:stream",
            r"C:\NUL.txt",
        ):
            with self.subTest(path=name), self.assertRaisesRegex(ValueError, "[Aa]mbiguous"):
                # Exercise Windows spelling on any host; no filesystem operation is valid.
                install.open_asset(cast(Path, PureWindowsPath(name)), self.sums.name)

    def test_inaccessible_ancestor_is_not_missing(self):
        self.linux()
        ancestor = self.sandbox / "restricted"
        ancestor.mkdir()
        self.dest = ancestor / "nested" / "MyVoice"
        lstat = Path.lstat

        def denied(path):
            if path == ancestor:
                raise PermissionError("denied")
            return lstat(path)

        with patch.object(Path, "lstat", denied):
            self.assert_refused("denied")
        self.assertEqual(list(ancestor.iterdir()), [])

    def test_source_rechecked_between_manifest_and_archive(self):
        self.linux()
        checksum = install.checksum

        def swap_source(manifest, asset):
            moved = self.source.rename(self.sandbox / "moved")
            link_directory(self.source, moved)
            return checksum(manifest, asset)

        with patch.object(install, "checksum", swap_source):
            self.assert_refused("symlink|reparse")

    @contextmanager
    def assert_redirect_refused(self):
        self.redirect_attempted = False
        if os.name == "nt":
            with self.assertRaises(PermissionError) as refusal:
                yield
            self.assertIn(refusal.exception.winerror, (5, 32))
            self.assertFalse((self.sandbox / "moved").exists())
        else:
            with self.assertRaisesRegex(ValueError, "symlink|reparse"):
                yield
        self.assertTrue(self.redirect_attempted, "did not attempt the directory swap")

    def redirect(self, path, target=None):
        self.redirect_attempted = True
        moved = path.rename(self.sandbox / "moved")
        link_directory(path, target or moved)

    def test_new_parent_rechecked_before_next_mkdir(self):
        self.linux()
        ancestor = self.dest.parent
        ancestor.mkdir()
        self.dest = ancestor / "first" / "second" / "MyVoice"
        mkdir = os.mkdir

        def swap_after_mkdir(path, *args, **kwargs):
            mkdir(path, *args, **kwargs)
            if Path(path).name == "first":
                self.redirect(ancestor)

        with patch.object(os, "mkdir", swap_after_mkdir):
            if os.name == "nt":
                with self.assert_redirect_refused():
                    install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
            else:
                self.redirect_attempted = False
                self.assert_refused("symlink|reparse")
                self.assertTrue(self.redirect_attempted)
        self.assertFalse(self.dest.exists())
        self.assertFalse(self.dest.parent.exists())

    def test_redirected_staging_tree_is_not_written_or_deleted(self):
        self.linux()
        other = self.sandbox / "other"
        other.mkdir()
        checksum = install.checksum

        def redirect(manifest, asset):
            (work,) = self.dest.parent.iterdir()
            self.redirect(self.dest.parent, other)
            replacement = other / work.name
            replacement.mkdir()
            (replacement / "keep").touch()
            return checksum(manifest, asset)

        with patch.object(install, "checksum", redirect), self.assert_redirect_refused():
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        self.assertEqual([p.name for p in other.glob("*/*")], [] if os.name == "nt" else ["keep"])

    def test_extract_rejects_redirected_archive_before_mkdir(self):
        archive = self.linux()
        alias = self.sandbox / "alias"
        link_directory(alias, self.source)
        with self.assertRaisesRegex(ValueError, "symlink|reparse"):
            install.extract(alias / archive.name, install.PACKAGES["Linux", "x86_64"])
        self.assertFalse((self.source / LINUX).exists())

    def install_and_track_archive(self, package):
        new_file = install._Stage.new_file
        archives = []

        @contextmanager
        def track(stage, path):
            with new_file(stage, path) as stream:
                if path.name == package.asset:
                    archives.append(stream)
                yield stream

        with patch.object(install._Stage, "new_file", track):
            install.install(package, self.dest, self.source)
        self.assertEqual(list(self.dest.parent.iterdir()), [self.dest])
        (verified,) = archives
        return verified

    def test_tar_reads_the_verified_stream(self):
        self.linux()
        with patch.object(tarfile, "open", wraps=tarfile.open) as read:
            verified = self.install_and_track_archive(install.PACKAGES["Linux", "x86_64"])
        read.assert_called_once_with(fileobj=verified, mode="r:gz")
        self.assertEqual((self.dest / "myvoice").read_bytes(), b"myvoice")

    def test_zip_reads_the_verified_stream(self):
        package = install.PACKAGES["Windows", "x86_64"]
        archive = self.source / package.asset
        with zipfile.ZipFile(archive, "w") as bundle:
            for name in (*package.programs, package.model):
                bundle.writestr(f"{package.root}/{name}", name.encode())
        self.checksum(archive)
        with patch.object(zipfile, "ZipFile", wraps=zipfile.ZipFile) as read:
            verified = self.install_and_track_archive(package)
        read.assert_called_once_with(verified)
        self.assertEqual((self.dest / "MyVoice.exe").read_bytes(), b"MyVoice.exe")

    def test_staged_archive_rechecked_after_root_mkdir(self):
        archive = self.linux()
        mkdir = os.mkdir

        def swap_after_mkdir(path, *args, **kwargs):
            mkdir(path, *args, **kwargs)
            if Path(path).name == LINUX:
                self.redirect(self.source)

        with (
            patch.object(os, "mkdir", swap_after_mkdir),
            patch("tarfile.open", side_effect=AssertionError("opened redirected archive")),
            self.assert_redirect_refused(),
        ):
            install.extract(archive, install.PACKAGES["Linux", "x86_64"])

    @unittest.skipUnless(os.name == "posix", "POSIX directory handle checks")
    def test_member_creation_stays_in_selected_directory_at_open(self):
        archive = self.linux()
        other = self.sandbox / "other"
        shadow = other / LINUX
        shadow.mkdir(parents=True)
        original_open = Path.open
        original_os_open = os.open
        swapped = False

        def swap(name):
            nonlocal swapped
            if not swapped and Path(name).name == "myvoice":
                swapped = True
                self.source.rename(self.sandbox / "moved")
                link_directory(self.source, other)

        def path_open(path, mode="r", *args, **kwargs):
            if "x" in mode:
                swap(path)
            return original_open(path, mode, *args, **kwargs)

        def os_open(name, flags, *args, **kwargs):
            if flags & os.O_CREAT:
                swap(name)
            return original_os_open(name, flags, *args, **kwargs)

        with patch.object(Path, "open", path_open), patch.object(os, "open", os_open):
            try:
                install.extract(archive, install.PACKAGES["Linux", "x86_64"])
            except (OSError, ValueError):
                pass
        self.assertTrue(swapped, "test did not reach the member open")
        self.assertEqual(list(shadow.iterdir()), [], "wrote into replacement directory")

    @unittest.skipUnless(os.name == "posix", "POSIX directory handle checks")
    def test_cleanup_never_removes_a_substituted_tree_at_delete(self):
        self.linux()
        other = self.sandbox / "other"
        other.mkdir()
        original_rmtree = install.shutil.rmtree
        original_unlink = os.unlink
        marker = None

        def swap():
            nonlocal marker
            if marker is not None:
                return
            work, = (p for p in self.dest.parent.iterdir() if p != self.dest)
            self.dest.parent.rename(self.sandbox / "moved")
            link_directory(self.dest.parent, other)
            shadow = other / work.name
            shadow.mkdir()
            marker = shadow / f"{LINUX}.tar.gz"
            marker.write_bytes(b"unrelated")

        def rmtree(path, *args, **kwargs):
            swap()
            return original_rmtree(path, *args, **kwargs)

        def unlink(path, *args, **kwargs):
            if Path(path).name == f"{LINUX}.tar.gz":
                swap()
            return original_unlink(path, *args, **kwargs)

        with patch.object(install.shutil, "rmtree", rmtree), patch.object(os, "unlink", unlink):
            try:
                install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
            except (OSError, ValueError):
                pass
        if marker is None:
            self.fail("test did not reach staging cleanup")
        self.assertTrue(marker.is_file(), "deleted an unrelated tree")
        self.assertEqual(marker.read_bytes(), b"unrelated")

    def test_destination_parent_stays_selected_at_mkdir(self):
        self.linux()
        other = self.sandbox / "other"
        other.mkdir()
        ancestor = self.dest.parent
        ancestor.mkdir()
        self.dest = ancestor / "create" / "MyVoice"
        mkdir = os.mkdir

        def swap(path, *args, **kwargs):
            if Path(path).name == "create":
                self.redirect(ancestor, other)
            return mkdir(path, *args, **kwargs)

        with patch.object(os, "mkdir", swap), self.assert_redirect_refused():
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        self.assertEqual(list(other.iterdir()), [])

    def test_exchanged_destination_parent_during_source_preflight(self):
        self.linux()
        self.dest.parent.mkdir()
        other = self.sandbox / "other"
        other.mkdir()
        check = install.check_file
        attempted = False

        def exchange(path):
            nonlocal attempted
            info = check(path)
            if path == self.sums and not attempted:
                attempted = True
                self.dest.parent.rename(self.sandbox / "moved")
                other.rename(self.dest.parent)
            return info

        with patch.object(install, "check_file", exchange), self.assertRaises((OSError, ValueError)):
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        self.assertTrue(attempted)
        self.assertEqual(list(self.dest.parent.iterdir()), [])

    def test_staging_archive_stays_in_selected_work_directory_at_open(self):
        archive = self.linux()
        other = self.sandbox / "other"
        other.mkdir()
        create = os.open
        self.redirect_attempted = False

        def swap(path, flags, *args, **kwargs):
            if flags & os.O_CREAT and Path(path).name == archive.name:
                (work,) = self.dest.parent.iterdir()
                self.redirect(work, other)
            return create(path, flags, *args, **kwargs)

        with patch.object(os, "open", swap), self.assertRaises((OSError, ValueError)):
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        self.assertTrue(self.redirect_attempted)
        if os.name == "nt":
            self.assertFalse((self.sandbox / "moved").exists())
        self.assertEqual(list(other.iterdir()), [])
        self.assertFalse(self.dest.exists())

    @unittest.skipUnless(os.name == "nt", "Windows directory sharing")
    def test_windows_parent_guards_at_member_open_publication_and_cleanup(self):
        archive = self.linux()
        create, rename, unlink = os.open, os.rename, os.unlink
        attempts = []

        def probe(path, label):
            with self.assertRaises(PermissionError) as refusal:
                rename(Path(path).parent, self.sandbox / "moved")
            self.assertIn(getattr(refusal.exception, "winerror", None), (5, 32))
            attempts.append(label)

        def open_file(path, flags, *args, **kwargs):
            if flags & os.O_CREAT and Path(path).name == "myvoice":
                probe(path, "member")
            return create(path, flags, *args, **kwargs)

        def publish(root, dest):
            probe(root, "source")
            probe(dest, "destination")
            return rename(root, dest)

        def remove(path, *args, **kwargs):
            if Path(path).name == archive.name:
                probe(path, "cleanup")
            return unlink(path, *args, **kwargs)

        with (
            patch.object(os, "open", open_file),
            patch.object(os, "rename", publish),
            patch.object(os, "unlink", remove),
        ):
            self.run_local()
        self.assertEqual(attempts, ["member", "source", "destination", "cleanup"])
        self.assertEqual(list(self.dest.parent.iterdir()), [self.dest])
        self.assertEqual((self.dest / "myvoice").read_bytes(), b"myvoice")

    @unittest.skipUnless(os.name == "posix", "POSIX permissions")
    def test_permissions_stay_on_created_file_at_chmod(self):
        archive = self.linux()
        other = self.sandbox / "other"
        marker = other / LINUX / "myvoice"
        marker.parent.mkdir(parents=True)
        marker.touch()
        marker.chmod(0o600)
        chmod, fchmod = os.chmod, os.fchmod
        self.redirect_attempted = False

        def swap(file, mode, **kwargs):
            if not self.redirect_attempted and mode == 0o755:
                self.redirect(self.source, other)
            return (fchmod if isinstance(file, int) else chmod)(file, mode, **kwargs)

        with patch.object(os, "chmod", swap), patch.object(os, "fchmod", swap):
            try:
                install.extract(archive, install.PACKAGES["Linux", "x86_64"])
            except (OSError, ValueError):
                pass
        self.assertTrue(self.redirect_attempted)
        self.assertEqual(stat.S_IMODE(marker.stat().st_mode), 0o600)

    @unittest.skipUnless(os.name == "posix", "POSIX exclusive rename")
    def test_publication_binds_both_parents_at_rename(self):
        self.dest.parent.mkdir()
        root = self.source / LINUX
        root.mkdir()
        shadow = self.sandbox / "shadow"
        (shadow / LINUX).mkdir(parents=True)
        other = self.sandbox / "other"
        other.mkdir()
        libc = ctypes.CDLL(None, use_errno=True)
        swapped = False

        def swap(*args):
            nonlocal swapped
            swapped = True
            self.source.rename(self.sandbox / "original")
            link_directory(self.source, shadow)
            self.dest.parent.rename(self.sandbox / "selected")
            link_directory(self.dest.parent, other)
            if sys.platform == "darwin":
                return (libc.renameatx_np if len(args) == 5 else libc.renamex_np)(*args)
            return libc.renameat2(*args)

        with patch.object(ctypes, "CDLL") as load:
            api = load.return_value
            for function in (api.renameatx_np, api.renamex_np, api.renameat2):
                function.side_effect = swap
            try:
                install.publish(root, self.dest)
            except (OSError, ValueError):
                pass
        self.assertTrue(swapped)
        self.assertTrue((shadow / LINUX).is_dir())
        self.assertEqual(list(other.iterdir()), [])
        self.assertTrue((self.sandbox / "selected" / self.dest.name).is_dir())

    def test_cleanup_preserves_unowned_contents_after_extraction_failure(self):
        self.linux(mode=0o644)
        marker = None
        checksum = install.checksum

        def add_unrelated(manifest, asset):
            nonlocal marker
            (work,) = self.dest.parent.iterdir()
            marker = work / "unrelated" / "keep"
            marker.parent.mkdir()
            marker.write_bytes(b"unrelated")
            return checksum(manifest, asset)

        with (
            patch.object(install, "checksum", add_unrelated),
            patch("sys.stderr", new_callable=io.StringIO) as err,
            self.assertRaisesRegex(ValueError, "Not executable: myvoice"),
        ):
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        self.assertIn("cleanup incomplete", err.getvalue())
        if marker is None:
            self.fail("did not inject unrelated contents")
        self.assertTrue(marker.is_file(), "deleted unowned contents")
        self.assertEqual(marker.read_bytes(), b"unrelated")
        self.assertEqual(list(marker.parent.parent.iterdir()), [marker.parent])
        self.assertFalse(self.dest.exists())

    def test_checksum_failure_survives_failed_cleanup(self):
        archive = self.linux()
        archive.write_bytes(b"changed")
        with (
            patch.object(install._Stage, "cleanup", side_effect=ValueError("entry changed")) as clean,
            patch("sys.stderr", new_callable=io.StringIO) as err,
            self.assertRaises(SystemExit) as failed,
        ):
            self.run_local()
        clean.assert_called_once_with()
        self.assertEqual(failed.exception.code, 1)
        self.assertIn("Installation failed: SHA-256 verification failed", err.getvalue())
        self.assertIn("cleanup incomplete", err.getvalue())
        self.assertFalse(self.dest.exists())

    def fail_after_cleanup(self, refusal):
        cleanup = install._Stage.cleanup

        def fail(stage):
            # Leave the work directory empty so rmdir cannot mask this error.
            cleanup(stage)
            raise refusal

        return patch.object(install._Stage, "cleanup", autospec=True, side_effect=fail)

    def test_permission_failure_survives_cleanup_refusal(self):
        self.linux()
        denied = PermissionError("publication denied")
        with (
            patch.object(install, "publish", side_effect=denied) as publish,
            self.fail_after_cleanup(ValueError("entry changed")) as clean,
            patch("sys.stderr", new_callable=io.StringIO) as err,
            self.assertRaises(PermissionError) as failed,
        ):
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        publish.assert_called_once()
        clean.assert_called_once()
        self.assertIs(failed.exception, denied)
        self.assertEqual(err.getvalue().count("cleanup incomplete"), 1)
        self.assertEqual(list(self.dest.parent.iterdir()), [])

    def test_cleanup_failure_alone_is_not_silenced(self):
        self.linux()
        refusal = OSError("cleanup failed")
        with (
            self.fail_after_cleanup(refusal) as clean,
            self.assertRaisesRegex(OSError, "^cleanup failed$") as failed,
        ):
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        clean.assert_called_once()
        self.assertIs(failed.exception, refusal)
        self.assertEqual(list(self.dest.parent.iterdir()), [self.dest])
        self.assertEqual((self.dest / "myvoice").read_bytes(), b"myvoice")

    def test_destination_ancestor_rechecked_after_extraction(self):
        self.linux()
        ancestor = self.dest.parent
        self.dest = ancestor / "nested" / "MyVoice"
        extract = install.extract

        def swap_ancestor(archive, package, **kwargs):
            root = extract(archive, package, **kwargs)
            self.redirect(ancestor)
            return root

        with patch.object(install, "extract", swap_ancestor), self.assert_redirect_refused():
            install.install(install.PACKAGES["Linux", "x86_64"], self.dest, self.source)
        self.assertFalse(self.dest.exists())
