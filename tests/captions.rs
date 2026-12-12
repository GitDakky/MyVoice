use std::process::Command;

#[test]
#[ignore = "requires real speech resources; writes a ten-minute silent prefix in a temp directory"]
fn silent_block_does_not_reset_the_clock() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("pause.wav");
    let mut speech = hound::WavReader::open("build/reference.wav").unwrap();
    let mut file = hound::WavWriter::create(&input, speech.spec()).unwrap();
    for _ in 0..600 * 16000 {
        file.write_sample(0_i16).unwrap();
    }
    for sample in speech.samples::<i16>() {
        file.write_sample(sample.unwrap()).unwrap();
    }
    file.finalize().unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_myvoice"))
        .arg("--transcribe")
        .arg(&input)
        .args(["--language", "en", "--format", "json"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let obj: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    let segments = obj["segments"].as_array().unwrap();
    assert!(segments[0]["start_ms"].as_u64().unwrap() >= 596000);
    let end = segments.last().unwrap()["end_ms"].as_u64().unwrap();
    assert!((608000..=611000).contains(&end), "{obj}");
}

#[test]
fn unsupported_format_fails_before_accessing_inputs() {
    let run = Command::new(env!("CARGO_BIN_EXE_myvoice"))
        .args(["--transcribe", "missing.wav", "--format", "html"])
        .output()
        .unwrap();
    assert!(!run.status.success() && run.stdout.is_empty());
    assert!(String::from_utf8_lossy(&run.stderr).contains("txt, srt, vtt, json, md"));
}

#[test]
#[ignore = "requires packaged speech engine, model and reference recording"]
fn local_recognizer_exports_real_segments() {
    let out = tempfile::tempdir().unwrap();
    for fmt in ["srt", "vtt", "json", "md"] {
        let run = Command::new(env!("CARGO_BIN_EXE_myvoice"))
            .args([
                "--transcribe",
                "build/reference.wav",
                "--language",
                "en",
                "--format",
                fmt,
                "--output-dir",
            ])
            .arg(out.path())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let text = std::fs::read_to_string(out.path().join(format!("reference.{fmt}"))).unwrap();
        assert!(text.to_lowercase().contains("country"), "{text}");
        match fmt {
            "json" => {
                let obj: serde_json::Value = serde_json::from_str(&text).unwrap();
                let cues = obj["segments"].as_array().unwrap();
                assert!(cues.len() >= 2);
                assert_eq!(cues[0]["start_ms"], 0);
                assert!((9000..=11000).contains(&cues.last().unwrap()["end_ms"].as_u64().unwrap()));
                assert!(!text.contains("ggml") && !text.contains("reference.wav"));
            }
            "srt" => assert!(text.starts_with("1\n00:00:00,000 --> ")),
            "vtt" => assert!(text.starts_with("WEBVTT\n\n00:00:00.000 --> ")),
            _ => assert!(text.starts_with("# Transcript\n\n") && text.contains("00:00:00.000")),
        }
    }
}
