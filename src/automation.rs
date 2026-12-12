//! Explicit, offline JSON Lines interface. This mode never loads the desktop profile.
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{self, BufRead, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{sync_channel, RecvTimeoutError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const MAX_FRAME: usize = 16 * 1024;
const MAX_INPUT: u64 = 64 * 1024 * 1024;
const MAX_TIMEOUT: u64 = 600_000;
fn default_timeout() -> u64 {
    120_000
}

#[derive(Deserialize)]
struct Request {
    v: u32,
    id: String,
    #[serde(flatten)]
    method: Method,
}

#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
enum Method {
    Capabilities {},
    Transcribe {
        path: String,
        #[serde(default = "default_timeout")]
        timeout_ms: u64,
    },
    Cancel {
        target: String,
    },
}

fn capabilities(id: &str) -> Value {
    json!({"v": 1, "id": id, "type": "result", "offline": true,
        "methods": ["capabilities", "transcribe", "cancel"], "max_frame_bytes": MAX_FRAME,
        "max_timeout_ms": MAX_TIMEOUT, "default_timeout_ms": default_timeout(),
        "progress": true, "max_concurrent": 1, "max_input_bytes": MAX_INPUT,
        "formats": ["wav", "flac", "mp3", "ogg"]})
}

fn error(id: Option<&str>, code: &str) -> Value {
    json!({"v":1, "id":id, "type":"error", "code":code})
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn parse(bytes: &[u8]) -> Result<Request, Value> {
    let invalid = || error(None, "invalid_request");
    let req: Request = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if !valid_id(&req.id) {
        return Err(invalid());
    }
    Ok(req)
}

// Only the supervisor knows which ID is in use. Check it before issuing
// any ID-bearing error, so a second request cannot appear to finish a job.
fn validate(req: Request, active: Option<&Job>) -> Result<Request, Value> {
    if active.is_some_and(|job| job.id == req.id) {
        return Err(error(None, "duplicate_id"));
    }
    if req.v != 1 {
        return Err(error(Some(&req.id), "unsupported_version"));
    }
    match &req.method {
        Method::Transcribe { timeout_ms, .. } if !(1..=MAX_TIMEOUT).contains(timeout_ms) => {
            Err(error(Some(&req.id), "invalid_timeout"))
        }
        Method::Cancel { target } if !valid_id(target) || target == &req.id => {
            Err(error(Some(&req.id), "invalid_request"))
        }
        _ => Ok(req),
    }
}

// Cap allocations even when the sender never supplies a newline. Report overflow
// immediately, then discard through the next LF without buffering the remainder.
fn read_frames(
    mut input: impl BufRead,
    mut send: impl FnMut(Result<Request, Value>) -> io::Result<()>,
) -> io::Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if input
            .by_ref()
            .take(MAX_FRAME as u64 + 1)
            .read_until(b'\n', &mut buf)?
            == 0
        {
            return Ok(());
        }
        if buf.last() == Some(&b'\n') {
            buf.pop();
        } else if buf.len() > MAX_FRAME {
            send(Err(error(None, "frame_too_large")))?;
            input.skip_until(b'\n')?;
            continue;
        }
        send(parse(&buf))?;
    }
}

// No canonicalize-then-open window: both the grant and each input are handles.
// The client's path is a relative name, never a URL, CLI argument or output name.
fn open_input(root: &File, path: &str) -> Option<File> {
    if path.contains(['\\', ':', '\0']) || path.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return None;
    }
    let file = local::open(root, path)?;
    file.metadata().ok()?.is_file().then_some(file)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod local {
    use super::*;
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::fs::{MetadataExt, OpenOptionsExt},
        },
    };

    pub fn root(dir: &Path) -> Option<File> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(dir)
            .ok()?;
        file.metadata().ok()?.is_dir().then_some(file)
    }

    pub fn open(root: &File, name: &str) -> Option<File> {
        let name = CString::new(name).ok()?;
        // Resolve every component in one kernel operation. Nonblocking opens
        // keep FIFOs from stalling request handling before the metadata check.
        let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOCTTY | libc::O_NONBLOCK;
        #[cfg(target_os = "macos")]
        let fd = {
            // SAFETY: both arguments live through openat; no O_CREAT mode required.
            unsafe {
                libc::openat(
                    root.as_raw_fd(),
                    name.as_ptr(),
                    flags | libc::O_NOFOLLOW_ANY,
                )
            }
        };
        #[cfg(target_os = "linux")]
        let fd = {
            // Fail closed on kernels lacking openat2.
            let resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
            let how = [flags as u64, 0, resolve];
            // SAFETY: live directory, NUL-terminated name and exact open_how layout.
            unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    root.as_raw_fd(),
                    name.as_ptr(),
                    how.as_ptr(),
                    size_of_val(&how),
                ) as i32
            }
        };
        if fd < 0 {
            return None;
        }
        // SAFETY: a successful open returns a new owned descriptor.
        let file = unsafe { File::from_raw_fd(fd) };
        let meta = file.metadata().ok()?;
        (meta.nlink() == 1 && meta.dev() == root.metadata().ok()?.dev()).then_some(file)
    }
}

#[cfg(windows)]
mod local {
    use super::*;
    use std::{
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::{AsRawHandle, FromRawHandle, RawHandle},
        },
        ptr::null_mut,
    };

    pub fn root(dir: &Path) -> Option<File> {
        // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
        let file = File::options()
            .read(true)
            .custom_flags(0x0220_0000)
            .open(dir)
            .ok()?;
        let meta = file.metadata().ok()?;
        (meta.is_dir() && meta.file_attributes() & 0x400 == 0).then_some(file)
    }

    // The Win32 path API has no root-handle parameter. Use the native read-only
    // open with OBJ_DONT_REPARSE rather than checking junctions by pathname.
    #[repr(C)]
    struct Name {
        len: u16,
        capacity: u16,
        data: *const u16,
    }
    #[repr(C)]
    struct Attributes {
        size: u32,
        root: RawHandle,
        name: *const Name,
        flags: u32,
        security: RawHandle,
        qos: RawHandle,
    }
    #[repr(C)]
    #[derive(Default)]
    struct StandardInfo {
        allocation: i64,
        end: i64,
        links: u32,
        deleting: u8,
        directory: u8,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtOpenFile(
            out: *mut RawHandle,
            access: u32,
            attrs: *const Attributes,
            status: *mut [usize; 2],
            sharing: u32,
            options: u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            handle: RawHandle,
            class: i32,
            out: *mut StandardInfo,
            size: u32,
        ) -> i32;
    }

    pub fn open(root: &File, name: &str) -> Option<File> {
        let data: Vec<_> = name.replace('/', "\\").encode_utf16().collect();
        let len = (data.len() * 2).try_into().ok()?;
        let name = Name {
            len,
            capacity: len,
            data: data.as_ptr(),
        };
        let attrs = Attributes {
            size: size_of::<Attributes>() as u32,
            root: root.as_raw_handle(),
            name: &name,
            flags: 0x1040,
            security: null_mut(),
            qos: null_mut(),
        };
        let mut handle = null_mut();
        let mut status = [0; 2];
        // SAFETY: live root and counted UTF-16 buffer, synchronous non-directory
        // open, FILE_GENERIC_READ with FILE_SHARE_READ. Take ownership on success.
        let file = unsafe {
            if NtOpenFile(&mut handle, 0x120089, &attrs, &mut status, 1, 0x60) != 0 {
                return None;
            }
            File::from_raw_handle(handle)
        };
        let mut info = StandardInfo::default();
        // SAFETY: FileStandardInfo matches the output buffer and size passed here.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                1,
                &mut info,
                size_of::<StandardInfo>() as u32,
            )
        };
        (ok != 0 && info.links == 1 && file.metadata().ok()?.file_attributes() & 0x400 == 0)
            .then_some(file)
    }
}

fn read_output(pipe: impl Read) -> io::Result<Vec<u8>> {
    // The extra byte proves overflow but may be only part of a UTF-8 character.
    let mut bytes = Vec::with_capacity(MAX_FRAME + 1);
    pipe.take(MAX_FRAME as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

struct Job {
    id: String,
    child: Child,
    reader: Option<JoinHandle<io::Result<Vec<u8>>>>,
    output: Vec<u8>,
    started: Instant,
    deadline: Instant,
    next_update: Instant,
}

impl Job {
    fn start(root: &File, path: &str, id: &str, timeout_ms: u64) -> Result<Self, &'static str> {
        let started = Instant::now();
        let file = open_input(root, path).ok_or("denied")?;
        if file.metadata().map_err(|_| "denied")?.len() > MAX_INPUT {
            return Err("input_too_large");
        }
        let (engine, model) = myvoice::resources().map_err(|_| "unavailable")?;
        if !engine.is_file() || !model.is_file() {
            return Err("unavailable");
        }
        // The recognizer gets the checked file as stdin, never its path.
        // With stdin input the pinned engine defaults to output name "-".
        // That disables its stdout callback, and -otxt would reopen CON on
        // Windows. Use a non-dash label with no file formats enabled so only
        // the callback writes, directly to our pipe, on every platform.
        let mut command = Command::new(engine);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let child = command
            .arg("-m")
            .arg(model)
            .args([
                "-f",
                "-",
                "-ng",
                "-np",
                "-nt",
                "-l",
                "auto",
                "-of",
                "pipe-result",
            ])
            .stdin(file)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "unavailable")?;
        let mut job = Self {
            id: id.to_owned(),
            child,
            reader: None,
            output: Vec::new(),
            started,
            deadline: started + Duration::from_millis(timeout_ms),
            next_update: started + Duration::from_secs(1),
        };
        let pipe = job.child.stdout.take().ok_or("unavailable")?;
        job.reader = Some(
            thread::Builder::new()
                .spawn(move || read_output(pipe))
                .map_err(|_| "unavailable")?,
        );
        Ok(job)
    }

    fn progress(&self) -> Value {
        json!({"v":1,"id":self.id,"type":"progress","phase":"recognizing",
            "elapsed_ms":self.started.elapsed().as_millis()})
    }

    fn poll(&mut self) -> Option<Value> {
        if Instant::now() >= self.deadline {
            return Some(error(Some(&self.id), "timeout"));
        }
        // The pipe may still have buffered bytes after exit, or reach its limit
        // while the engine is still running. Never block the supervisor on a read.
        if let Some(reader) = &self.reader {
            if !reader.is_finished() {
                return None;
            }
            let Ok(Ok(bytes)) = self.reader.take()?.join() else {
                return Some(error(Some(&self.id), "transcription_failed"));
            };
            self.output = bytes;
        }
        let success = match self.child.try_wait() {
            Ok(status) => status.map(|s| s.success()),
            Err(_) => Some(false),
        };
        output_result(&self.id, &self.output, success)
    }
}

fn output_result(id: &str, bytes: &[u8], success: Option<bool>) -> Option<Value> {
    // Closing a full pipe can itself make the engine exit unsuccessfully.
    if bytes.len() > MAX_FRAME {
        return Some(error(Some(id), "result_too_large"));
    }
    let failed = || Some(error(Some(id), "transcription_failed"));
    if !success? {
        return failed();
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return failed();
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return failed();
    }
    let row = json!({"v":1,"id":id,"type":"result","text":text});
    if row.to_string().len() > MAX_FRAME {
        return Some(error(Some(id), "result_too_large"));
    }
    Some(row)
}

impl Drop for Job {
    fn drop(&mut self) {
        // Child caches a collected exit status; kill never targets a recycled PID.
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

pub fn run(dir: &Path) -> Result<()> {
    let root = local::root(dir).context("--allow-dir requires an existing directory")?;
    // Neither a partial line on stdin nor a stalled stdout reader may hold up
    // the job supervisor. Bounded queues limit outstanding work per session.
    let (input, requests) = sync_channel(8);
    thread::Builder::new().spawn(move || {
        let _ = read_frames(io::stdin().lock(), |frame| {
            input
                .send(frame)
                .map_err(|_| io::ErrorKind::BrokenPipe.into())
        });
    })?;
    let (output, replies) = sync_channel::<Value>(64);
    let writer = thread::Builder::new().spawn(move || -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        for row in replies {
            writeln!(stdout, "{row}")?;
            stdout.flush()?;
        }
        Ok(())
    })?;
    let send = |row| {
        output
            .try_send(row)
            .map_err(|_| anyhow::anyhow!("Client not reading replies"))
    };
    let mut active: Option<Job> = None;
    loop {
        let frame = if let Some(job) = active.as_mut() {
            if let Some(row) = job.poll() {
                active = None; // kill and reap before reporting a terminal event
                send(row)?;
                continue;
            }
            if Instant::now() >= job.next_update {
                send(job.progress())?;
                job.next_update = Instant::now() + Duration::from_secs(1);
            }
            let delay = job
                .deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(10));
            match requests.recv_timeout(delay) {
                Ok(frame) => frame,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    let row = error(Some(&job.id), "cancelled");
                    drop(active.take());
                    send(row)?;
                    break;
                }
            }
        } else {
            let Ok(frame) = requests.recv() else {
                break;
            };
            frame
        };
        let req = match frame.and_then(|req| validate(req, active.as_ref())) {
            Ok(req) => req,
            Err(row) => {
                send(row)?;
                continue;
            }
        };
        let row = match req.method {
            Method::Capabilities {} => capabilities(&req.id),
            Method::Transcribe { .. } if active.is_some() => error(Some(&req.id), "busy"),
            Method::Transcribe { path, timeout_ms } => {
                match Job::start(&root, &path, &req.id, timeout_ms) {
                    Ok(job) => {
                        let row = job.progress();
                        active = Some(job);
                        row
                    }
                    Err(code) => error(Some(&req.id), code),
                }
            }
            Method::Cancel { target } if active.as_ref().is_some_and(|job| job.id == target) => {
                active = None;
                send(error(Some(&target), "cancelled"))?;
                json!({"v":1,"id":req.id,"type":"result","cancelled":target})
            }
            Method::Cancel { .. } => error(Some(&req.id), "not_running"),
        };
        send(row)?;
    }
    drop(output);
    writer
        .join()
        .map_err(|_| anyhow::anyhow!("Cannot write replies"))??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_precedes_utf8_even_when_the_last_character_is_split() {
        let input = "x".repeat(MAX_FRAME) + "界";
        let mut pipe = input.as_bytes();
        let output = read_output(&mut pipe).unwrap();
        assert_eq!(pipe.len(), input.len() - (MAX_FRAME + 1));
        assert_eq!(
            output_result("job", &output, Some(true)),
            Some(error(Some("job"), "result_too_large"))
        );
    }

    #[test]
    fn nonzero_exit_only_yields_to_raw_overflow() {
        let failed = Some(error(Some("job"), "transcription_failed"));
        assert_eq!(output_result("job", b"short", Some(false)), failed);
        let bytes = vec![b'x'; MAX_FRAME + 1];
        assert_eq!(
            output_result("job", &bytes, Some(false)),
            Some(error(Some("job"), "result_too_large"))
        );
    }

    #[test]
    fn only_overflow_is_terminal_before_exit() {
        let mut bytes = vec![b' '; MAX_FRAME - 2];
        bytes.extend_from_slice(b"ok");
        assert_eq!(output_result("job", &bytes, None), None);
        assert_eq!(
            output_result("job", &bytes, Some(true)),
            Some(json!({"v":1,"id":"job","type":"result","text":"ok"}))
        );
        bytes.push(b' ');
        for success in [Some(true), None] {
            assert_eq!(
                output_result("job", &bytes, success),
                Some(error(Some("job"), "result_too_large"))
            );
        }
    }

    #[test]
    fn in_limit_text_requires_valid_nonempty_utf8_and_a_fitting_json_frame() {
        assert_eq!(
            output_result("job", "  été\n 東京  ".as_bytes(), Some(true)),
            Some(json!({"v":1,"id":"job","type":"result","text":"été 東京"}))
        );
        for bytes in [b"".as_slice(), b" \t\n", b"\xff"] {
            assert_eq!(
                output_result("job", bytes, Some(true)),
                Some(error(Some("job"), "transcription_failed"))
            );
        }
        let quotes = vec![b'"'; MAX_FRAME / 2];
        assert_eq!(
            output_result("job", &quotes, Some(true)),
            Some(error(Some("job"), "result_too_large"))
        );
    }
}
