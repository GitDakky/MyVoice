//! Deliberate, append-only exports. No key, audio or transcript is kept here.
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

/// Render the exact preview and store that same string on confirmation.
pub fn entry(unix: u64, text: &str) -> String {
    let mut days = unix / 86400;
    let cycle = days / 146097;
    days %= 146097;
    let mut year = 1970 + cycle * 400;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    loop {
        let n = 365 + u64::from(leap(year));
        if days < n {
            break;
        }
        days -= n;
        year += 1;
    }
    let mut month = 1;
    for n in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if days < n {
            break;
        }
        days -= n;
        month += 1;
    }
    let mut out = format!(
        "\n\n## {year:04}-{month:02}-{:02} {:02}:{:02}:{:02} UTC\n\n",
        days + 1,
        unix / 3600 % 24,
        unix / 60 % 60,
        unix % 60
    );
    for line in text.lines() {
        out.push_str("    ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

pub fn append(path: &Path, preview: &str) -> Result<()> {
    Destination::select(path, Mode::Append)?.confirm(preview)
}

pub fn create(path: &Path, preview: &str) -> Result<()> {
    Destination::select(path, Mode::Create)?.confirm(preview)
}

pub enum Mode {
    Append,
    Create,
}

enum Target {
    Existing(File),
    New,
    Spent,
}

/// A single confirmation, bound to open handles rather than a reusable name.
pub struct Destination {
    path: PathBuf,
    parent: File,
    target: Target,
}

fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn check_ancestors(dir: &Path) -> Result<Vec<File>> {
    // A link to a moved tree can preserve both handle identities. Inspect each
    // named component from the top down, before traversing it in a longer path.
    let dirs: Vec<_> = dir
        .ancestors()
        .filter(|p| p.file_name().is_some())
        .collect();
    #[cfg(windows)]
    {
        dirs.into_iter()
            .rev()
            .map(platform::guard_directory)
            .collect()
    }
    #[cfg(unix)]
    {
        for path in dirs.into_iter().rev() {
            let meta = fs::symlink_metadata(path)?;
            ensure!(
                meta.is_dir() && !meta.is_symlink(),
                "Choose a folder without links"
            );
        }
        Ok(Vec::new())
    }
}

impl Destination {
    pub fn select(path: &Path, mode: Mode) -> Result<Self> {
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("md")),
            "Choose a Markdown file (.md)"
        );
        let dir = parent_of(path);
        let _ancestors = check_ancestors(dir)?;
        let parent = platform::directory(dir)?;
        let _parent = platform::verify(dir, &parent, true)?;
        let target = match mode {
            Mode::Append => {
                ensure!(fs::symlink_metadata(path)?.is_file(), "{NOT_REGULAR}");
                let file = platform::open(path, &parent, false)?;
                platform::verify(path, &file, false)?;
                Target::Existing(file)
            }
            Mode::Create => match fs::symlink_metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Target::New,
                Err(e) => return Err(e.into()),
                Ok(_) => bail!("File already exists. Choose an existing journal to append."),
            },
        };
        Ok(Self {
            path: path.to_owned(),
            parent,
            target,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mode(&self) -> Option<Mode> {
        match self.target {
            Target::Existing(_) => Some(Mode::Append),
            Target::New => Some(Mode::Create),
            Target::Spent => None,
        }
    }

    pub fn confirm(&mut self, preview: &str) -> Result<()> {
        ensure!(!preview.trim().is_empty(), "No entry to save");
        let dir = parent_of(&self.path);
        // Keep the creation guards across the handoff to the locked write.
        let _creating;
        let mut file = match std::mem::replace(&mut self.target, Target::Spent) {
            Target::Existing(file) => file,
            Target::New => {
                _creating = check_ancestors(dir).context(CHANGED)?;
                let _parent = platform::verify(dir, &self.parent, true)?;
                platform::open(&self.path, &self.parent, true)?
            }
            Target::Spent => bail!("Choose the journal again"),
        };
        if let Err(e) = file.try_lock() {
            self.target = Target::Existing(file);
            return Err(e).context("Journal unavailable; close other writers and retry");
        }
        let result = self.write_locked(&mut file, preview);
        // Unlock explicitly in case a fork inherited the descriptor, then
        // close our sole handle even if unlock failed. Cleanup must not turn
        // a synced entry into a failed save that the user might repeat.
        let _ = file.unlock();
        drop(file);
        result
    }

    fn write_locked(&self, file: &mut File, preview: &str) -> Result<()> {
        let dir = parent_of(&self.path);
        let _ancestors = check_ancestors(dir).context(CHANGED)?;
        let _parent = platform::verify(dir, &self.parent, true).context(CHANGED)?;
        let _journal = platform::verify(&self.path, file, false).context(CHANGED)?;
        file.write_all(preview.as_bytes())
            .context("Write interrupted; check journal before retrying")?;
        file.sync_all()
            .context("Could not confirm write; check journal before retrying")?;
        Ok(())
    }
}

const NOT_REGULAR: &str = "Choose a regular file, not a link";
const CHANGED: &str = "Journal destination changed. Choose the file again.";

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{ffi::OsStrExt, fs::MetadataExt, fs::OpenOptionsExt},
        },
    };

    pub fn directory(path: &Path) -> Result<File> {
        Ok(OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?)
    }

    pub fn open(path: &Path, parent: &File, create: bool) -> Result<File> {
        let name = CString::new(path.file_name().context(NOT_REGULAR)?.as_bytes())?;
        let mut flags = libc::O_WRONLY
            | libc::O_APPEND
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | libc::O_NOCTTY;
        if create {
            flags |= libc::O_CREAT | libc::O_EXCL;
        }
        // SAFETY: parent and the NUL-terminated basename live through openat.
        // Use only that basename so a swapped directory cannot redirect creation.
        let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags, 0o600) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: openat returned a new, exclusively owned descriptor.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub fn verify(path: &Path, file: &File, directory: bool) -> Result<fs::Metadata> {
        let held = file.metadata()?;
        let named = fs::symlink_metadata(path)?;
        ensure!(
            if directory {
                held.is_dir() && named.is_dir()
            } else {
                held.is_file() && named.is_file() && named.nlink() == 1
            },
            "{NOT_REGULAR}"
        );
        ensure!(
            (held.dev(), held.ino()) == (named.dev(), named.ino()),
            CHANGED
        );
        Ok(named)
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    };
    use windows_sys::{
        Wdk::{Foundation::OBJECT_ATTRIBUTES, Storage::FileSystem as nt},
        Win32::{
            Foundation::{
                RtlNtStatusToDosError, INVALID_HANDLE_VALUE, OBJ_CASE_INSENSITIVE,
                OBJ_DONT_REPARSE, UNICODE_STRING,
            },
            Storage::FileSystem as win,
            System::IO::IO_STATUS_BLOCK,
        },
    };

    pub fn directory(path: &Path) -> Result<File> {
        Ok(OpenOptions::new()
            .access_mode(win::FILE_READ_ATTRIBUTES)
            .custom_flags(win::FILE_FLAG_BACKUP_SEMANTICS | win::FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?)
    }

    pub fn open(path: &Path, parent: &File, create: bool) -> Result<File> {
        let name = path.file_name().context(NOT_REGULAR)?;
        // Only a single filename, never a path or an NTFS alternate data stream.
        ensure!(
            !name
                .as_encoded_bytes()
                .iter()
                .any(|b| matches!(b, 0 | b':' | b'/' | b'\\')),
            NOT_REGULAR
        );
        let mut wide: Vec<_> = name.encode_wide().collect();
        let bytes = u16::try_from(std::mem::size_of_val(wide.as_slice()))
            .context("Journal filename is too long")?;
        let name = UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: wide.as_mut_ptr(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: parent.as_raw_handle(),
            ObjectName: &name,
            Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
            ..Default::default()
        };
        // Match read + append: LockFileEx needs read access, and writes must
        // always go to EOF. Keep sharing delete throughout the preview.
        let access = win::FILE_GENERIC_READ | (win::FILE_GENERIC_WRITE & !win::FILE_WRITE_DATA);
        let disposition = if create {
            nt::FILE_CREATE
        } else {
            nt::FILE_OPEN
        };
        let mut handle = std::ptr::null_mut();
        let mut io = IO_STATUS_BLOCK::default();
        // SAFETY: the borrowed directory, counted UTF-16 name and output buffers
        // live through this synchronous call. Never resolve the parent by name.
        let status = unsafe {
            nt::NtCreateFile(
                &mut handle,
                access,
                &attributes,
                &mut io,
                std::ptr::null(),
                win::FILE_ATTRIBUTE_NORMAL,
                win::FILE_SHARE_READ | win::FILE_SHARE_WRITE | win::FILE_SHARE_DELETE,
                disposition,
                nt::FILE_NON_DIRECTORY_FILE
                    | nt::FILE_OPEN_REPARSE_POINT
                    | nt::FILE_SYNCHRONOUS_IO_NONALERT,
                std::ptr::null(),
                0,
            )
        };
        if status < 0 {
            // SAFETY: NtCreateFile returns an NTSTATUS, not a Win32 last error.
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(std::io::Error::from_raw_os_error(code as i32).into());
        }
        ensure!(
            !handle.is_null() && handle != INVALID_HANDLE_VALUE,
            "Windows returned no journal handle"
        );
        // SAFETY: NtCreateFile succeeded and transfers sole ownership to File.
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    fn identity(file: &File, directory: bool) -> Result<(u64, [u8; 16])> {
        let handle = file.as_raw_handle();
        let mut info = win::BY_HANDLE_FILE_INFORMATION::default();
        let mut id = win::FILE_ID_INFO::default();
        // SAFETY: the borrowed handle remains open; each API receives its exact
        // writable output structure and FileIdInfo's size matches the buffer.
        unsafe {
            ensure!(win::GetFileType(handle) == win::FILE_TYPE_DISK, NOT_REGULAR);
            if win::GetFileInformationByHandle(handle, &mut info) == 0
                || win::GetFileInformationByHandleEx(
                    handle,
                    win::FileIdInfo,
                    std::ptr::from_mut(&mut id).cast(),
                    std::mem::size_of::<win::FILE_ID_INFO>() as u32,
                ) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        ensure!(
            info.dwFileAttributes & win::FILE_ATTRIBUTE_REPARSE_POINT == 0
                && (info.dwFileAttributes & win::FILE_ATTRIBUTE_DIRECTORY != 0) == directory
                && (directory || info.nNumberOfLinks == 1),
            NOT_REGULAR
        );
        Ok((id.VolumeSerialNumber, id.FileId.Identifier))
    }

    fn guard_name(path: &Path, directory: bool) -> Result<File> {
        // Attribute-only opens do not enforce sharing. Traverse participates in
        // sharing without requesting a listing of every ancestor. Deny write as
        // well as delete on directories to block ordinary write-data opens.
        let (access, share) = if directory {
            (win::FILE_TRAVERSE, win::FILE_SHARE_READ)
        } else {
            (
                win::FILE_READ_DATA,
                win::FILE_SHARE_READ | win::FILE_SHARE_WRITE,
            )
        };
        Ok(OpenOptions::new()
            .access_mode(win::FILE_READ_ATTRIBUTES | access)
            .share_mode(share)
            .custom_flags(win::FILE_FLAG_BACKUP_SEMANTICS | win::FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?)
    }

    pub fn guard_directory(path: &Path) -> Result<File> {
        let guard = guard_name(path, true)?;
        identity(&guard, true).context("Choose a folder without links")?;
        Ok(guard)
    }

    pub fn verify(path: &Path, file: &File, directory: bool) -> Result<File> {
        let named = guard_name(path, directory)?;
        ensure!(
            identity(file, directory)? == identity(&named, directory)?,
            CHANGED
        );
        Ok(named)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_create_cannot_follow_a_substituted_parent_at_open() {
        let root = std::env::temp_dir();
        #[cfg(unix)]
        let root = root.canonicalize().unwrap();
        let root = tempfile::tempdir_in(root).unwrap();
        let chosen = root.path().join("chosen");
        let moved = root.path().join("moved");
        fs::create_dir(&chosen).unwrap();
        let path = chosen.join("entry.md");
        let selected = Destination::select(&path, Mode::Create).unwrap();
        // Exercise the final open directly. A verification by name is not
        // sufficient if the directory changes just before the create call.
        fs::rename(&chosen, &moved).unwrap();
        fs::create_dir(&chosen).unwrap();
        let opened = platform::open(&path, &selected.parent, true);
        assert!(
            !path.try_exists().unwrap(),
            "created in a replacement directory"
        );
        if let Ok(file) = opened {
            assert!(moved.join("entry.md").is_file());
            assert_eq!(file.metadata().unwrap().len(), 0);
        }
    }

    #[test]
    fn journal_append_cannot_follow_a_substituted_parent_at_open() {
        let root = tempfile::tempdir().unwrap();
        let chosen = root.path().join("chosen");
        let moved = root.path().join("moved");
        fs::create_dir(&chosen).unwrap();
        let path = chosen.join("entry.md");
        fs::write(&path, "original").unwrap();
        let parent = platform::directory(&chosen).unwrap();
        // Swap the parent between acquiring its handle and opening the file.
        // Test the open itself, before the separate confirmation checks.
        fs::rename(&chosen, &moved).unwrap();
        fs::create_dir(&chosen).unwrap();
        fs::write(&path, "replacement").unwrap();
        let mut file = platform::open(&path, &parent, false).unwrap();
        file.try_lock().unwrap();
        file.write_all(b" marker").unwrap();
        file.sync_all().unwrap();
        drop(file);
        assert_eq!(fs::read_to_string(path).unwrap(), "replacement");
        let original = moved.join("entry.md");
        assert_eq!(fs::read_to_string(&original).unwrap(), "original marker");
        let next = File::options().write(true).open(original).unwrap();
        next.try_lock().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn journal_ancestor_guards_block_rename_at_each_level_only_while_held() {
        let root = tempfile::tempdir().unwrap();
        let outer = root.path().join("album");
        let inner = outer.join("日記");
        let parent = inner.join("notes");
        fs::create_dir_all(&parent).unwrap();
        let dirs = [&outer, &inner, &parent];
        {
            let _guards = check_ancestors(&parent).unwrap();
            for dir in dirs {
                let moved = dir.with_file_name("moved");
                assert!(fs::rename(dir, &moved).is_err(), "renamed {dir:?}");
                assert!(dir.is_dir());
                assert!(!moved.try_exists().unwrap());
            }
        }
        for dir in dirs {
            let moved = dir.with_file_name("moved");
            fs::rename(dir, &moved).unwrap();
            fs::rename(moved, dir).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn journal_ancestor_writer_excluded_at_selection_and_confirmation_not_preview() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem as win;

        let root = tempfile::tempdir().unwrap();
        let outer = root.path().join("album");
        let parent = outer.join("notes");
        fs::create_dir_all(&parent).unwrap();
        let book = parent.join("book.md");
        let new = parent.join("new.md");
        fs::write(&book, "original").unwrap();
        let mut append = Destination::select(&book, Mode::Append).unwrap();
        let mut create = Destination::select(&new, Mode::Create).unwrap();
        let writer = File::options()
            .access_mode(win::FILE_ADD_FILE)
            .custom_flags(win::FILE_FLAG_BACKUP_SEMANTICS | win::FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&outer)
            .unwrap();
        assert!(Destination::select(&book, Mode::Append).is_err());
        assert!(create.confirm("private").is_err());
        assert!(append.confirm("private").is_err());
        drop(writer);
        assert!(!new.try_exists().unwrap());
        assert_eq!(fs::read_to_string(&book).unwrap(), "original");
        Destination::select(&book, Mode::Append).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn journal_confirmation_guard_blocks_parent_delete_only_while_held() {
        let root = tempfile::tempdir().unwrap();
        let chosen = root.path().join("chosen");
        fs::create_dir(&chosen).unwrap();
        let selected = Destination::select(&chosen.join("entry.md"), Mode::Create).unwrap();
        let guard = platform::verify(&chosen, &selected.parent, true).unwrap();
        assert!(fs::remove_dir(&chosen).is_err(), "guard allowed deletion");
        assert!(chosen.is_dir());
        drop(guard);
        fs::remove_dir(&chosen).unwrap();
        // Deletion can remain pending until the last preview handle closes.
        drop(selected);
        assert!(!chosen.try_exists().unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn journal_confirmation_guard_blocks_file_delete_only_while_held() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("entry.md");
        fs::write(&path, "original").unwrap();
        let selected = Destination::select(&path, Mode::Append).unwrap();
        let Target::Existing(file) = &selected.target else {
            panic!("missing selected journal");
        };
        let guard = platform::verify(&path, file, false).unwrap();
        assert!(fs::remove_file(&path).is_err(), "guard allowed deletion");
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        drop(guard);
        fs::remove_file(&path).unwrap();
        drop(selected);
        assert!(!path.try_exists().unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn journal_confirmation_guard_blocks_parent_rename_only_while_held() {
        let root = tempfile::tempdir().unwrap();
        let chosen = root.path().join("chosen");
        let moved = root.path().join("moved");
        fs::create_dir(&chosen).unwrap();
        let selected = Destination::select(&chosen.join("entry.md"), Mode::Create).unwrap();
        let guard = platform::verify(&chosen, &selected.parent, true).unwrap();
        assert!(fs::rename(&chosen, &moved).is_err(), "guard allowed rename");
        assert!(chosen.is_dir());
        assert!(!moved.try_exists().unwrap());
        drop(guard);
        fs::rename(&chosen, &moved).unwrap();
        assert!(moved.is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn journal_confirmation_guard_blocks_file_rename_only_while_held() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("entry.md");
        let moved = root.path().join("moved.md");
        fs::write(&path, "original").unwrap();
        let selected = Destination::select(&path, Mode::Append).unwrap();
        let Target::Existing(file) = &selected.target else {
            panic!("missing selected journal");
        };
        let guard = platform::verify(&path, file, false).unwrap();
        assert!(fs::rename(&path, &moved).is_err(), "guard allowed rename");
        drop(guard);
        fs::rename(&path, &moved).unwrap();
        assert_eq!(fs::read_to_string(moved).unwrap(), "original");
    }

    #[cfg(windows)]
    #[test]
    fn journal_relative_open_rejects_stream_names_before_calling_windows() {
        let root = tempfile::tempdir().unwrap();
        let parent = platform::directory(root.path()).unwrap();
        let stream = root.path().join("book:entry.md");
        for create in [true, false] {
            let error = platform::open(&stream, &parent, create).unwrap_err();
            // An OS error on a filesystem without streams is not enough: the
            // basename must be rejected even where streams are supported.
            assert_eq!(error.to_string(), NOT_REGULAR);
        }
    }

    #[cfg(windows)]
    #[test]
    fn journal_relative_open_preserves_long_unicode_paths() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("a".repeat(120));
        fs::create_dir(&dir).unwrap();
        let path = dir.join(format!("{}日記🌍.md", "b".repeat(180)));
        create(&path, "first").unwrap();
        append(&path, " second").unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "first second");
    }
}
