use journal::{append, entry, Destination, Mode};
use myvoice::journal;
use std::{fs, path::Path};

fn sandbox() -> tempfile::TempDir {
    let root = std::env::temp_dir();
    // macOS commonly supplies /var/... via a symlink. Resolve only the fixture
    // root, never a journal path or any link under test.
    #[cfg(unix)]
    let root = root.canonicalize().unwrap();
    tempfile::tempdir_in(root).unwrap()
}

#[test]
fn new_journal_never_changes_a_file_that_appeared_after_preview() {
    let root = sandbox();
    let path = root.path().join("journal.md");
    journal::create(&path, "first").unwrap();
    assert!(journal::create(&path, "late").is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "first");
}
#[test]
fn journal_formats_utc_and_quotes_markdown() {
    assert_eq!(
        entry(0, "café\n# header\n\nend"),
        "\n\n## 1970-01-01 00:00:00 UTC\n\n    café\n    # header\n    \n    end\n"
    );
    assert!(entry(951782400, "x").contains("2000-02-29"));
    assert!(entry(1709251199, "x").contains("2024-02-29 23:59:59"));
}
#[test]
fn journal_never_truncates_and_respects_file_locks() {
    let d = sandbox();
    let p = d.path().join("book.md");
    fs::write(&p, "Earlier🌍").unwrap();
    let keep = fs::File::options().write(true).open(&p).unwrap();
    keep.try_lock().unwrap();
    assert!(append(&p, "blocked").is_err());
    drop(keep);
    assert_eq!(fs::read_to_string(&p).unwrap(), "Earlier🌍");
    append(&p, "\n\n## entry\n").unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), "Earlier🌍\n\n## entry\n");
    assert!(append(&d.path().join("not-a-journal.wav"), "no").is_err());
}
#[test]
fn journal_create_then_append_preserves_unicode_names_and_preview_bytes() {
    let root = sandbox();
    let parent = root.path().join("日誌 – notes");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("café 📖.md");
    let first = entry(0, "Première ligne\n東京");
    let second = entry(1, "مرحبا 🌍");
    let mut selected = Destination::select(&path, Mode::Create).unwrap();
    assert!(!path.try_exists().unwrap());
    selected.confirm(&first).unwrap();
    assert_eq!(fs::read(&path).unwrap(), first.as_bytes());
    append(&path, &second).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        [first, second].concat().as_bytes()
    );
    assert_eq!(fs::read_dir(parent).unwrap().count(), 1);
}

#[test]
fn journal_append_never_creates_a_missing_book() {
    let root = sandbox();
    let path = root.path().join("absent.md");
    assert!(append(&path, "private").is_err());
    assert!(!path.exists());
}

#[test]
fn journal_rejects_a_hard_link_to_another_file() {
    let root = sandbox();
    let path = root.path().join("journal.md");
    let other = root.path().join("other.md");
    fs::write(&other, "other").unwrap();
    fs::hard_link(&other, &path).unwrap();
    assert!(append(&path, "private").is_err());
    assert_eq!(fs::read_to_string(other).unwrap(), "other");
}

#[test]
fn journal_lock_retry_cannot_switch_to_an_identical_replacement() {
    let root = sandbox();
    let path = root.path().join("journal.md");
    let prior = root.path().join("prior.md");
    fs::write(&path, "same").unwrap();
    let mut selected = Destination::select(&path, Mode::Append).unwrap();
    let lock = fs::File::options().write(true).open(&path).unwrap();
    lock.try_lock().unwrap();
    assert!(selected.confirm("private").is_err());
    assert!(matches!(selected.mode(), Some(Mode::Append)));
    drop(lock);

    fs::rename(&path, &prior).unwrap();
    fs::write(&path, "same").unwrap();
    assert!(selected.confirm("private").is_err());
    // The failed validation must not leave the original locked in the draft.
    let writer = fs::File::options().write(true).open(&prior).unwrap();
    writer.try_lock().unwrap();
    drop(writer);
    assert_eq!(fs::read_to_string(prior).unwrap(), "same");
    assert_eq!(fs::read_to_string(path).unwrap(), "same");
}

#[test]
fn journal_tracks_identity_not_contents_and_confirms_only_once() {
    let root = sandbox();
    let path = root.path().join("journal.md");
    fs::write(&path, "original").unwrap();
    let mut selected = Destination::select(&path, Mode::Append).unwrap();
    append(&path, " plus another entry").unwrap();
    selected.confirm(" private").unwrap();
    assert!(selected.confirm(" private").is_err());
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "original plus another entry private"
    );
}

#[test]
fn journal_reports_a_synced_append_once_and_releases_the_lock() {
    let root = sandbox();
    let path = root.path().join("book.md");
    fs::write(&path, "earlier").unwrap();
    let mut selected = Destination::select(&path, Mode::Append).unwrap();
    let result = selected.confirm(" note");
    // A second independent writer must be able to lock the book immediately,
    // even while the UI still owns the confirmed selection.
    let next = fs::File::options().write(true).open(&path).unwrap();
    next.try_lock().unwrap();
    drop(next);
    assert_eq!(fs::read_to_string(&path).unwrap(), "earlier note");
    result.expect("a synced entry was incorrectly reported as a failed save");
    assert!(selected.confirm(" note").is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "earlier note");
}

#[test]
fn journal_create_is_exclusive_at_confirmation() {
    let root = sandbox();
    let path = root.path().join("journal.md");
    let mut selected = Destination::select(&path, Mode::Create).unwrap();
    assert!(!path.exists());
    fs::write(&path, "late arrival").unwrap();
    assert!(selected.confirm("private").is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "late arrival");
}

#[test]
fn journal_create_rejects_a_replaced_parent_before_creation() {
    let root = sandbox();
    let parent = root.path().join("selected");
    let prior = root.path().join("prior");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("journal.md");
    let mut selected = Destination::select(&path, Mode::Create).unwrap();
    fs::rename(&parent, &prior).unwrap();
    fs::create_dir(&parent).unwrap();
    assert!(selected.confirm("private").is_err());
    assert!(!path.exists());
    assert!(!prior.join("journal.md").exists());
}

#[test]
fn journal_rejects_symlink_even_when_it_points_to_the_selected_file() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file as symlink;

    let root = sandbox();
    let path = root.path().join("journal.md");
    let prior = root.path().join("prior.md");
    fs::write(&path, "original").unwrap();
    let mut selected = Destination::select(&path, Mode::Append).unwrap();
    fs::rename(&path, &prior).unwrap();
    let linked = symlink(&prior, &path);
    #[cfg(windows)]
    if linked
        .as_ref()
        .is_err_and(|e| e.raw_os_error() == Some(1314))
        && std::env::var_os("GITHUB_ACTIONS").is_none()
    {
        eprintln!("Symlink check not exercised: this account cannot create symlinks");
        return;
    }
    linked.expect("journal test requires symlink creation permission");
    // Some compatibility layers report success without creating anything.
    assert!(fs::symlink_metadata(&path)
        .expect("symlink fixture was not created")
        .file_type()
        .is_symlink());
    assert!(selected.confirm("private").is_err());
    assert!(Destination::select(&path, Mode::Append).is_err());
    assert!(journal::create(&path, "private").is_err());
    assert_eq!(fs::read_to_string(prior).unwrap(), "original");
}

#[cfg(unix)]
#[test]
fn journal_rejects_a_fifo_without_waiting_for_a_reader() {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let root = sandbox();
    let path = root.path().join("pipe.md");
    // Don't spawn a subprocess that could inherit the other tests' locks.
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: name is a live NUL-terminated string in the test directory.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(append(&path, "private")).unwrap());
    assert!(rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("opening FIFO blocked")
        .is_err());
}

#[must_use]
fn link_directory(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(target, link);
    #[cfg(windows)]
    if linked
        .as_ref()
        .is_err_and(|e| e.raw_os_error() == Some(1314))
        && std::env::var_os("GITHUB_ACTIONS").is_none()
    {
        // Write directly so the reason is visible even with test output capture.
        use std::io::Write;
        writeln!(
            std::io::stderr(),
            "Directory symlink check not exercised: this account lacks symlink privilege (1314)"
        )
        .unwrap();
        return false;
    }
    linked.expect("journal test requires directory symlink creation permission");
    assert!(fs::symlink_metadata(link)
        .expect("directory symlink fixture was not created")
        .is_symlink());
    assert!(link.is_dir());
    true
}

#[test]
fn journal_rejects_linked_ancestor_at_selection() {
    let root = sandbox();
    let direct = root.path().join("café");
    let link = root.path().join("alias");
    let notes = Path::new("日記").join("notes");
    let book = notes.join("🌍.md");
    fs::create_dir_all(direct.join(&notes)).unwrap();
    journal::create(&direct.join(&book), "first").unwrap();
    append(&direct.join(&book), " second").unwrap();
    if !link_directory(&direct, &link) {
        return;
    }
    let linked_book = link.join(book);
    assert_eq!(fs::read_to_string(&linked_book).unwrap(), "first second");
    assert!(Destination::select(&linked_book, Mode::Append).is_err());
    let missing = notes.join("new.md");
    assert!(Destination::select(&link.join(&missing), Mode::Create).is_err());
    assert!(!direct.join(missing).try_exists().unwrap());
}

#[cfg(windows)]
#[test]
fn journal_rejects_a_junction_above_the_parent() {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    let root = sandbox();
    let direct = root.path().join("real").join("notes");
    let alias = root.path().join("alias");
    fs::create_dir_all(&direct).unwrap();
    let book = direct.join("book.md");
    fs::write(&book, "original").unwrap();
    Destination::select(&book, Mode::Append).unwrap();

    // No interpolated paths or AutoRun commands; only the working directory varies.
    let cmd = Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
    assert!(cmd.is_absolute());
    let output = std::process::Command::new(cmd)
        .current_dir(root.path())
        .args(["/D", "/C", "mklink", "/J", "alias", "real"])
        .output()
        .unwrap();
    assert!(output.status.success(), "mklink /J failed: {output:?}");
    let meta = fs::symlink_metadata(&alias).unwrap();
    assert_ne!(meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT, 0);
    let linked = alias.join("notes");
    let linked_book = linked.join("book.md");
    assert_eq!(fs::read_to_string(&linked_book).unwrap(), "original");
    assert!(Destination::select(&linked_book, Mode::Append).is_err());
    assert!(Destination::select(&linked.join("new.md"), Mode::Create).is_err());
    assert!(!direct.join("new.md").try_exists().unwrap());
    assert_eq!(fs::read_to_string(book).unwrap(), "original");
}

fn swap_ancestor_during_preview(create: bool, retry: bool) {
    let root = sandbox();
    let physical = root.path().canonicalize().unwrap();
    let ancestor = physical.join("album");
    let moved = physical.join("moved");
    let parent = ancestor.join("notes");
    fs::create_dir_all(&parent).unwrap();
    let path = parent.join("book.md");
    let mode = if create {
        Mode::Create
    } else {
        fs::write(&path, "original").unwrap();
        Mode::Append
    };
    let mut selected = Destination::select(&path, mode).unwrap();
    if retry {
        let lock = fs::File::options().write(true).open(&path).unwrap();
        lock.try_lock().unwrap();
        assert!(selected.confirm("private").is_err());
        assert!(matches!(selected.mode(), Some(Mode::Append)));
        drop(lock);
    }
    // Keep the immediate directory and file identities unchanged.
    fs::rename(&ancestor, &moved).unwrap();
    if !link_directory(&moved, &ancestor) {
        return;
    }
    assert!(parent.is_dir());
    let result = selected.confirm("private");
    let original = moved.join("notes").join("book.md");
    if create {
        assert!(!original.try_exists().unwrap(), "created via ancestor link");
    } else {
        assert_eq!(fs::read_to_string(original).unwrap(), "original");
    }
    assert!(result.is_err(), "accepted a linked ancestor");
    assert!(selected.mode().is_none(), "retained a stale selection");
}

#[test]
fn journal_rejects_linked_ancestor_on_append() {
    swap_ancestor_during_preview(false, false);
}

#[test]
fn journal_rejects_linked_ancestor_on_lock_retry() {
    swap_ancestor_during_preview(false, true);
}

#[test]
fn journal_rejects_linked_ancestor_on_create() {
    swap_ancestor_during_preview(true, false);
}

#[test]
fn journal_concurrent_writers_cannot_interleave_entries() {
    let root = sandbox();
    let path = root.path().join("journal.md");
    fs::write(&path, "").unwrap();
    let mut jobs = vec![];
    for i in 0..10 {
        let p = path.clone();
        jobs.push(std::thread::spawn(move || {
            let msg = format!("{i}:{}\n", "♥".repeat(8192));
            append(&p, &msg).is_ok().then_some(msg)
        }));
    }
    let mut good: Vec<_> = jobs.into_iter().filter_map(|j| j.join().unwrap()).collect();
    assert!(!good.is_empty());
    good.sort();
    let mut lines: Vec<_> = fs::read_to_string(&path)
        .unwrap()
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect();
    lines.sort();
    assert_eq!(lines, good);
}
