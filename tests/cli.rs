use std::{fs, process::Command};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_myvoice"))
}

#[test]
#[ignore = "needs the packaged engine, model and English speech fixture"]
fn checklist_uses_the_real_cli_and_literal_substitutions() {
    let temp = tempfile::tempdir().unwrap();
    let rules = temp.path().join("rules.txt");
    fs::write(&rules, "country = Côte $42").unwrap();
    let run = cli()
        .args([
            "--transcribe",
            "build/reference.wav",
            "--language",
            "en",
            "--style",
            "checklist",
            "--spoken-punctuation",
            "--dictionary",
        ])
        .arg(rules)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let body = String::from_utf8(run.stdout).unwrap();
    assert!(
        body.starts_with("- [ ] ") && body.contains("Côte $42"),
        "{body}"
    );
}

#[test]
fn doctor_diagnoses_missing_resources_without_personal_data() {
    let root = tempfile::tempdir().unwrap();
    let dest = root.path().join(if cfg!(windows) {
        "myvoice.exe"
    } else {
        "myvoice"
    });
    fs::copy(env!("CARGO_BIN_EXE_myvoice"), &dest).unwrap();
    let result = Command::new(&dest).arg("--doctor").output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Extract"));
    let response = String::from_utf8(result.stdout).unwrap();
    assert!(!response.contains(&*root.path().to_string_lossy()));
    let obj: serde_json::Value = serde_json::from_str(&response).unwrap();
    assert_eq!(obj["ok"], false);
    assert_eq!(obj["engine"], false);
    assert_eq!(obj["model"], false);
    assert_eq!(obj["platform"], std::env::consts::OS);
}

#[test]
#[ignore = "requires the packaged model and engine"]
fn doctor_finds_installed_resources() {
    let result = cli().arg("--doctor").output().unwrap();
    assert!(result.status.success());
    let obj: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(obj["ok"], true);
    assert_eq!(obj["engine"], true);
    assert_eq!(obj["model"], true);
}

#[test]
fn repeated_files_require_an_output_folder() {
    let out = cli()
        .args(["--transcribe", "a.wav", "--transcribe", "b.wav"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--output-dir"));
}
#[test]
#[ignore = "requires real engine, model and fixture"]
fn batch_keeps_successes_and_refuses_collisions() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("results");
    let second = dir.path().join("reference.wav");
    fs::copy("build/reference.wav", &second).unwrap();
    let out = cli()
        .args([
            "--transcribe",
            "Cargo.toml",
            "--transcribe",
            "build/reference.wav",
            "--transcribe",
        ])
        .arg(&second)
        .arg("--output-dir")
        .arg(&dest)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(
        message.contains("Unsupported media") && message.contains("exists"),
        "{message}"
    );
    let txt = dest.join("reference.txt");
    assert!(fs::read_to_string(&txt).unwrap().contains("your country"));
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    fs::write(&txt, b"never replace").unwrap();
    let out = cli()
        .arg("--transcribe")
        .arg(second)
        .arg("--output-dir")
        .arg(&dest)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(fs::read(&txt).unwrap(), b"never replace");
}
