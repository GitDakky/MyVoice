use std::process::Command;
#[test]
fn invalid_input_is_rejected_before_inference() {
    // Existing stand-ins pass resource checks; invalid media must never run the engine.
    let err = myvoice::transcribe_with(
        myvoice::Input::File("Cargo.toml".into()),
        &Default::default(),
        "Cargo.toml".into(),
        "Cargo.lock".into(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("Unsupported media"), "{err:#}");
}
#[test]
#[ignore = "Needs bundled whisper-cli, multilingual base and a real speech recording"]
fn offline_recognition() {
    let run = Command::new(env!("CARGO_BIN_EXE_myvoice"))
        .args(["--transcribe", "build/reference.wav"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let s = String::from_utf8(run.stdout).unwrap().to_lowercase();
    assert!(s.contains("your country") && !s.contains("trial"), "{s}");
}

#[test]
fn gui_layout_smoke() {
    let output = Command::new(env!("CARGO_BIN_EXE_myvoice"))
        .arg("--check-ui")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("MyVoice UI OK"));
}
#[test]
#[ignore = "requires local model and fixture"]
fn microphone_samples_transcribe() {
    let mut wav = hound::WavReader::open("build/reference.wav").unwrap();
    let data = wav
        .samples::<i16>()
        .map(|v| v.unwrap() as f32 / 32768.)
        .collect::<Vec<_>>();
    let platform = if cfg!(windows) {
        "windows/whisper-cli.exe"
    } else if cfg!(target_os = "macos") {
        "mac/whisper-cli"
    } else {
        "linux/whisper-cli"
    };
    let engine = std::env::current_dir()
        .unwrap()
        .join("build")
        .join(platform);
    let transcript = myvoice::transcribe_with(
        myvoice::Input::Microphone(data),
        &Default::default(),
        engine,
        "models/ggml-base.bin".into(),
    )
    .unwrap();
    assert!(transcript.to_lowercase().contains("your country"));
}
