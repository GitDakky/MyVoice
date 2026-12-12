use serde_json::{json, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_myvoice"))
}

fn exchange(dir: &Path, input: &[u8]) -> Vec<Value> {
    let mut child = cli()
        .args(["--stdio", "--allow-dir"])
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn opt_in_requires_one_directory_and_no_other_cli_mode() {
    for args in [
        &["--stdio"][..],
        &["--allow-dir", "."],
        &["--stdio", "--allow-dir", "Cargo.toml"],
        &["--stdio", "--allow-dir", ".", "--allow-dir", "."],
        &["--version", "--stdio", "--allow-dir", "."],
        &["--stdio", "--allow-dir", ".", "--model", "a"],
    ] {
        let out = cli().args(args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(out.stdout.is_empty());
    }
    let root = tempfile::tempdir().unwrap();
    let rows = exchange(
        root.path(),
        b"{\"v\":1,\"id\":\"discover\",\"method\":\"capabilities\"}\n",
    );
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["v"], 1);
    assert_eq!(row["id"], "discover");
    assert_eq!(row["type"], "result");
    assert_eq!(
        row["methods"],
        json!(["capabilities", "transcribe", "cancel"])
    );
    assert_eq!(row["offline"], true);
    assert_eq!(row["max_frame_bytes"], 16384);
    assert!(!row.to_string().contains(&*root.path().to_string_lossy()));
}

#[test]
fn bad_frames_recover_without_interpreting_extra_fields() {
    let root = tempfile::tempdir().unwrap();
    let mut input = vec![b'x'; 65536];
    input.extend_from_slice(b"\n\xff\nnot json\n");
    input.extend_from_slice(
        br#"{"v":2,"id":"next","method":"capabilities"}
{"v":1,"id":"","method":"capabilities"}
{"v":1,"id":"a","id":"b","method":"capabilities"}
{"v":1,"id":"a","method":"capabilities","path":"x"}
{"v":1,"id":"a","method":"run"}
{"v":1,"id":"a","method":"transcribe","path":"x.wav","model":"other"}
{"v":1,"id":"a","method":"transcribe","path":"x.wav","timeout_ms":0}
{"v":1,"id":"a","method":"transcribe","path":"x.wav","timeout_ms":600001}
{"v":1,"id":"ok","method":"capabilities"}
"#,
    );
    let rows = exchange(root.path(), &input);
    let codes = [
        "frame_too_large",
        "invalid_request",
        "invalid_request",
        "unsupported_version",
        "invalid_request",
        "invalid_request",
        "invalid_request",
        "invalid_request",
        "invalid_request",
        "invalid_timeout",
        "invalid_timeout",
    ];
    assert_eq!(rows.len(), codes.len() + 1);
    for (row, code) in rows.iter().zip(codes) {
        assert_eq!(row["v"], 1);
        assert_eq!(row["type"], "error");
        assert_eq!(row["code"], code, "{row}");
    }
    assert_eq!(rows[3]["id"], "next");
    assert_eq!(rows.last().unwrap()["id"], "ok");
}

#[test]
fn only_regular_files_inside_the_selected_root_are_candidates() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("inbox");
    let other = dir.path().join("outside.wav");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(root.join("folder.wav")).unwrap();
    std::fs::write(&other, "not audio").unwrap();
    std::fs::hard_link(&other, root.join("hard.wav")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&other, root.join("link.wav")).unwrap();
        symlink(dir.path(), root.join("redirect")).unwrap();
    }
    let denied = [
        "",
        ".",
        "..",
        "../outside.wav",
        "x/../outside.wav",
        "x/./a.wav",
        "x//a.wav",
        "x/",
        "\\\\host\\share\\a.wav",
        "C:/x.wav",
        "x.wav:stream",
        "a\0.wav",
        "missing.wav",
        "folder.wav",
        "hard.wav",
        "link.wav",
        "redirect/outside.wav",
        other.to_str().unwrap(),
    ];
    let mut lines = Vec::new();
    for (n, path) in denied.iter().enumerate() {
        writeln!(
            lines,
            "{}",
            json!({"v":1,"id":n.to_string(),"method":"transcribe","path":path})
        )
        .unwrap();
    }
    let rows = exchange(&root, &lines);
    assert_eq!(rows.len(), denied.len());
    for (n, row) in rows.iter().enumerate() {
        assert_eq!(
            *row,
            json!({"v":1,"id":n.to_string(),"type":"error","code":"denied"}),
            "{}",
            denied[n]
        );
    }
}

#[test]
fn usable_nested_path_is_checked_for_size_before_engine_launch() {
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    std::fs::File::create(nested.join("big.wav"))
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    let rows = exchange(
        root.path(),
        br#"{"v":1,"id":"x","method":"transcribe","path":"nested/big.wav"}
"#,
    );
    assert_eq!(
        rows,
        [json!({"v":1,"id":"x","type":"error","code":"input_too_large"})]
    );
}

#[cfg(unix)]
#[test]
fn live_overflow_reaps_the_worker_and_frees_the_session() {
    use std::{
        fs,
        io::{BufRead, BufReader},
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };

    let app = tempfile::tempdir().unwrap();
    let root = app.path().join("grant");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("large.wav"), b"large\n").unwrap();
    fs::write(root.join("next.wav"), b"next\n").unwrap();
    let exe = app.path().join("myvoice");
    fs::copy(env!("CARGO_BIN_EXE_myvoice"), &exe).unwrap();
    fs::write(app.path().join("ggml-base.bin"), b"").unwrap();
    let engine = app.path().join("whisper-cli");
    // Write exactly one byte past the limit. Keep the same PID and the pipe
    // open well past both the expected response and the job deadline.
    fs::write(
        &engine,
        br#"#!/bin/sh
set -e
read -r mode
if [ "$mode" = large ]; then
    printf '%s' "$$" > worker.pid
    printf '%16385s' x
    exec /bin/sleep 30
fi
printf ready
"#,
    )
    .unwrap();
    fs::set_permissions(&engine, fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(exe)
        .current_dir(app.path())
        .args(["--stdio", "--allow-dir", "grant"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut transcribe = |id: &str| {
        writeln!(
            input,
            "{}",
            json!({"v":1,"id":id,"method":"transcribe","path":format!("{id}.wav"),"timeout_ms":10000})
        )
        .unwrap();
        let mut progress = false;
        loop {
            let row: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            assert_eq!(row["id"], id);
            if row["type"] != "progress" {
                assert!(progress, "worker did not start: {row}");
                break row;
            }
            progress = true;
        }
    };
    let start = Instant::now();
    let row = transcribe("large");
    assert_eq!(
        row,
        json!({"v":1,"id":"large","type":"error","code":"result_too_large"})
    );
    assert!(start.elapsed() < Duration::from_secs(5));
    let pid: libc::pid_t = fs::read_to_string(app.path().join("worker.pid"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(pid > 0);
    // SAFETY: signal zero only probes for existence, including a zombie.
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "worker not reaped");
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    assert_eq!(
        transcribe("next"),
        json!({"v":1,"id":"next","type":"result","text":"ready"})
    );
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stderr.is_empty());
    assert!(lines.next().is_none());
}

#[test]
#[ignore = "requires the bundled engine, model and build/reference.wav"]
fn speech_reaches_the_pipe_without_a_console_or_output_file() {
    use std::io::{BufRead, BufReader};

    let root = tempfile::tempdir().unwrap();
    std::fs::copy("build/reference.wav", root.path().join("sample.wav")).unwrap();
    let mut command = cli();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .current_dir(root.path())
        .args(["--stdio", "--allow-dir", "."])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(
        input,
        "{}",
        json!({"v":1,"id":"voice","method":"transcribe",
        "path":"sample.wav","timeout_ms":240000})
    )
    .unwrap();
    let response = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap())
        .find(|row| row["type"] != "progress");
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stderr.is_empty());
    let row = response.unwrap();
    assert_eq!(row["type"], "result", "{row}");
    assert_eq!(row["id"], "voice");
    assert!(row["text"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .contains("your country"));
    assert_eq!(root.path().read_dir().unwrap().count(), 1);
}
