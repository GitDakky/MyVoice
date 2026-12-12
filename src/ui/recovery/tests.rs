use crate::ui::{
    tests::{click, frame, label},
    *,
};

// Wait for the real worker without sleeping or relying on scheduler timing.
fn queue_completion(desk: &mut Desk) {
    let result = desk
        .pending
        .take()
        .unwrap()
        .recv_timeout(Duration::from_secs(180))
        .unwrap();
    let (tx, rx) = mpsc::channel();
    tx.send(result).unwrap();
    desk.pending = Some(rx);
}

fn finish_job(ctx: &Context, desk: &mut Desk) -> FullOutput {
    queue_completion(desk);
    frame(ctx, desk, vec![])
}

#[test]
fn failed_inference_and_repeated_retry_keep_samples_and_editor() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.text = "pending edits".into();
    desk.save_warning = Some("Profile not saved".into());
    desk.profile.options.language = "!".into();
    desk.profile.options.remember = true;
    desk.mic = Some(Mic::simulated(vec![0.75, -0.25], None));
    desk.toggle(&ctx, false);
    let out = finish_job(&ctx, &mut desk);
    assert!(desk.error && desk.note.contains("language code"));
    assert!(label(&out, "Retry transcription").is_some());
    assert_eq!(desk.recording.as_ref().unwrap().as_slice(), &[0.75, -0.25]);
    click(&ctx, &mut desk, label(&out, "Retry transcription").unwrap());
    let out = finish_job(&ctx, &mut desk);
    assert!(desk.error && desk.pending.is_none());
    assert_eq!(desk.recording.as_ref().unwrap().as_slice(), &[0.75, -0.25]);
    assert!(desk.profile.items.is_empty());
    assert_eq!(desk.text, "pending edits");
    assert!(label(&out, "Profile not saved").is_some());
    click(&ctx, &mut desk, label(&out, "Settings").unwrap());
    assert!(
        desk.page == Page::Settings,
        "must be able to fix language or model"
    );
    let out = frame(&ctx, &mut desk, vec![]);
    click(&ctx, &mut desk, label(&out, "Dictate").unwrap());
    assert!(desk.page == Page::Studio && desk.recording.is_some());
}

#[test]
fn worker_disconnect_and_empty_result_preserve_audio_until_one_successful_retry() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.mic = Some(Mic::simulated(vec![0.125, -0.5], Some("unplugged")));
    desk.profile.options.remember = true;
    desk.text = "old draft".into();
    desk.save_warning = Some("Saving disabled".into());
    frame(&ctx, &mut desk, vec![]);
    let (tx, rx) = mpsc::channel();
    desk.pending = Some(rx);
    drop(tx);
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(desk.error && desk.note.contains("unexpectedly"));
    desk.recognize = |_, _| Ok("  ".into());
    click(&ctx, &mut desk, label(&out, "Retry transcription").unwrap());
    let out = finish_job(&ctx, &mut desk);
    assert!(desk.error && desk.profile.items.is_empty());
    assert_eq!(desk.text, "old draft");
    desk.recognize = |input, settings| {
        let Input::Microphone(samples) = input else {
            panic!("not microphone input")
        };
        assert_eq!(samples, [0.125, -0.5]);
        assert_eq!(settings.language, "en");
        Ok("new transcript".into())
    };
    desk.profile.options.language = "en".into();
    click(&ctx, &mut desk, label(&out, "Retry transcription").unwrap());
    let out = finish_job(&ctx, &mut desk);
    assert!(desk.idle() && desk.recording.is_none());
    assert_eq!(desk.text, "new transcript");
    assert_eq!(desk.profile.items.len(), 1);
    assert!(label(&out, "Saving disabled").is_some());
}

#[test]
#[ignore = "requires the local speech fixture, engine and base model"]
fn real_engine_failure_after_drain_then_retry() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.recognize = |input, options| {
        let binary = if cfg!(windows) {
            "windows/whisper-cli.exe"
        } else if cfg!(target_os = "macos") {
            "mac/whisper-cli"
        } else {
            "linux/whisper-cli"
        };
        myvoice::transcribe_with(
            input,
            options,
            std::env::current_dir()?.join("build").join(binary),
            "models/ggml-base.bin".into(),
        )
    };
    let mut wav = hound::WavReader::open("build/reference.wav").unwrap();
    let samples: Vec<_> = wav
        .samples::<i16>()
        .map(|x| x.unwrap() as f32 / 32768.)
        .collect();
    desk.mic = Some(Mic::simulated(samples.clone(), None));
    let empty_model = tempfile::NamedTempFile::new().unwrap();
    desk.profile.options.model = Some(empty_model.path().into());
    desk.toggle(&ctx, false);
    let out = finish_job(&ctx, &mut desk);
    assert!(desk.error && desk.note.contains("Whisper failed"));
    assert_eq!(desk.recording.as_ref().unwrap().as_slice(), samples);
    desk.profile.options.model = None;
    click(&ctx, &mut desk, label(&out, "Retry transcription").unwrap());
    finish_job(&ctx, &mut desk);
    assert!(desk.text.to_lowercase().contains("your country"));
    assert!(desk.idle());
}

#[test]
fn unplug_offers_recovery_instead_of_dropping_or_transcribing() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.text = "unsaved draft".into();
    desk.save_warning = Some("Profile not saved".into());
    desk.mic = Some(Mic::simulated(vec![0.5, -0.25], Some("disconnected")));
    desk.hot_recording = true;
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(desk.mic.is_none() && desk.pending.is_none());
    assert!(label(&out, "Retry transcription").is_some());
    assert!(label(&out, "Profile not saved").is_some());
    assert!(desk.error && desk.note.contains("disconnected"));
    assert!(!desk.hot_recording && !desk.idle());
    assert_eq!(desk.text, "unsaved draft");
}

#[test]
fn discard_writes_nothing_in_isolated_working_and_profile_dir() {
    // A child isolates the working directory without racing other tests.
    if std::env::var_os("MYVOICE_DISCARD_CHILD").is_none() {
        let dir = tempfile::tempdir().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(std::thread::current().name().unwrap())
            .current_dir(dir.path())
            .env("MYVOICE_DISCARD_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{stdout}"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        return;
    }
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.path = Some(std::env::current_dir().unwrap().join("profile.json"));
    desk.text = "still editing".into();
    desk.save_warning = Some("Save failed".into());
    for fault in [Some("unplugged"), None] {
        desk.hot_recording = true;
        desk.mic = Some(Mic::simulated(vec![0.5], fault));
        let out = frame(&ctx, &mut desk, vec![]);
        click(
            &ctx,
            &mut desk,
            label(&out, "Discard").expect("discard control"),
        );
        assert!(desk.idle() && !desk.hot_recording);
        assert_eq!(desk.text, "still editing");
        assert_eq!(desk.save_warning.as_deref(), Some("Save failed"));
    }
}

#[test]
fn wav_export_is_explicit_and_never_replaces_existing_files() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recording.wav");
    desk.mic = Some(Mic::simulated(vec![1., 0., -1.], Some("unplugged")));
    desk.text = "draft".into();
    desk.save_warning = Some("Profile not saved".into());
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(label(&out, "Export WAV").is_some());
    desk.export_recording(None);
    assert!(!path.exists());
    desk.export_recording(Some(dir.path().join("wrong.txt")));
    assert!(desk.error);
    desk.export_recording(Some(dir.path().join("missing/sub.wav")));
    assert!(desk.error && desk.recording.is_some());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    std::fs::write(&path, b"original").unwrap();
    desk.export_recording(Some(path.clone()));
    assert!(desk.error && desk.note.contains("exists"));
    assert_eq!(std::fs::read(&path).unwrap(), b"original");
    let fresh = dir.path().join("音.WAV");
    desk.export_recording(Some(fresh.clone()));
    assert!(!desk.error && desk.recording.is_some());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    let mut reader = hound::WavReader::open(fresh).unwrap();
    let spec = reader.spec();
    assert_eq!(
        (spec.channels, spec.sample_rate, spec.bits_per_sample),
        (1, 16000, 16)
    );
    assert_eq!(
        reader
            .samples::<i16>()
            .collect::<hound::Result<Vec<_>>>()
            .unwrap(),
        [32767, 0, -32767]
    );
    assert_eq!(desk.text, "draft");
    assert_eq!(desk.save_warning.as_deref(), Some("Profile not saved"));
}

#[test]
fn pause_resume_excludes_paused_frames_and_freezes_the_timer() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.mic = Some(Mic::simulated(vec![0.5; 16_000], None));
    let out = frame(&ctx, &mut desk, vec![]);
    click(
        &ctx,
        &mut desk,
        label(&out, "Pause").expect("pause control"),
    );
    desk.mic.as_ref().unwrap().feed(&[0.75; 32_000]);
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(label(&out, "Paused   00:01").is_some());
    assert!(label(&out, "Stop & transcribe").is_some());
    click(
        &ctx,
        &mut desk,
        label(&out, "Resume").expect("resume control"),
    );
    desk.mic.as_ref().unwrap().feed(&[-0.5; 16_000]);
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(label(&out, "Recording   00:02").is_some());
    click(&ctx, &mut desk, label(&out, "Pause").unwrap());
    let out = frame(&ctx, &mut desk, vec![]);
    desk.recognize = |input, _| {
        let Input::Microphone(data) = input else {
            panic!("wrong input")
        };
        assert_eq!(data.len(), 32_000);
        assert!(data[..16_000].iter().all(|&x| x == 0.5));
        assert!(data[16_000..].iter().all(|&x| x == -0.5));
        Ok("resumed audio".into())
    };
    click(&ctx, &mut desk, label(&out, "Stop & transcribe").unwrap());
    finish_job(&ctx, &mut desk);
    assert!(desk.idle() && desk.text == "resumed audio");
}

#[test]
fn stalled_microphone_while_paused_surfaces_recovery_without_reopening() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    let mic = Mic::simulated(vec![0.5], None);
    mic.set_paused(true);
    mic.simulate_suspend();
    desk.mic = Some(mic);
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(desk.error && desk.mic.is_none() && desk.pending.is_none());
    assert!(label(&out, "Retry transcription").is_some());
    assert_eq!(desk.recording.unwrap().as_slice(), &[0.5]);
}

#[test]
fn mute_warns_without_ending_capture_and_clears_on_signal() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.mic = Some(Mic::simulated(vec![0.; 3 * audio::RATE], None));
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(label(&out, "No signal").is_some());
    desk.mic.as_ref().unwrap().feed(&[0.5]);
    let out = frame(&ctx, &mut desk, vec![]);
    assert!(label(&out, "No signal").is_none());
    let take = desk.mic.take().unwrap().finish().unwrap();
    assert_eq!(take.samples.len(), 3 * audio::RATE + 1);
    assert!(take.interruption.is_none());
}

#[test]
fn fully_muted_stop_does_not_run_inference_or_replace_draft() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.mic = Some(Mic::simulated(vec![0.; audio::RATE], None));
    desk.text = "draft".into();
    desk.toggle(&ctx, false);
    assert!(desk.pending.is_none() && desk.recording.is_some());
    assert!(desk.error && desk.note.contains("mute"));
    assert_eq!(desk.text, "draft");
}

#[test]
fn recovery_at_minimum_size_blocks_replacement_and_shows_duration() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.mic = Some(Mic::simulated(vec![0.5; audio::RATE], Some("disconnected")));
    desk.text = "draft in editor".into();
    desk.save_warning = Some("Profile not saved".into());
    let out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(590., 505.))),
            dropped_files: vec![DroppedFile {
                path: Some("missing.wav".into()),
                ..Default::default()
            }],
            events: vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        },
        |c| desk.render(c),
    );
    // An invalid dictionary also prevents hardware access if the guard regresses.
    desk.profile.options.rules = "invalid".into();
    desk.toggle(&ctx, true);
    assert!(desk.note.contains("disconnected"));
    assert!(desk.mic.is_none() && desk.pending.is_none() && !desk.idle());
    for text in [
        "Retry transcription",
        "Export WAV",
        "Discard recording",
        "Profile not saved",
        "draft in editor",
        "Recording kept in memory · 00:01",
    ] {
        assert!(label(&out, text).is_some(), "not visible: {text}");
    }
}

#[test]
fn failed_import_never_offers_microphone_recovery() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.text = "draft".into();
    desk.import(&ctx, "missing.wav".into());
    let out = finish_job(&ctx, &mut desk);
    assert!(desk.error && desk.idle());
    assert_eq!(desk.text, "draft");
    assert!(label(&out, "Retry transcription").is_none());
}

fn close_frame(ctx: &Context, desk: &mut Desk) -> FullOutput {
    let mut input = RawInput::default();
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .events
        .push(ViewportEvent::Close);
    ctx.run(input, |c| desk.render(c))
}

#[test]
fn close_on_microphone_retry_completion_keeps_the_transcript_visible() {
    let ctx = Context::default();
    let mut desk = Desk::new(&ctx, true);
    desk.profile.options.remember = false;
    desk.profile.options.copy = false;
    desk.mic = Some(Mic::simulated(vec![0.25, -0.5], Some("unplugged")));
    frame(&ctx, &mut desk, vec![]);
    assert_eq!(desk.recoverable().unwrap().as_slice(), &[0.25, -0.5]);
    desk.recognize = |input, _| {
        let Input::Microphone(samples) = input else {
            panic!("retry lost the recording");
        };
        assert_eq!(samples, [0.25, -0.5]);
        Ok("Recovered words".into())
    };
    desk.retry(&ctx);
    queue_completion(&mut desk);
    assert!(desk.recording.is_some());
    let close = close_frame(&ctx, &mut desk);
    assert!(desk.pending.is_none() && desk.recording.is_none());
    assert!(desk.profile.items.is_empty());
    assert_eq!(desk.text, "Recovered words");
    let commands = &close.viewport_output[&ViewportId::ROOT].commands;
    assert!(
        commands.contains(&ViewportCommand::CancelClose),
        "retry result lost on close"
    );
    assert!(!commands.contains(&ViewportCommand::Close));
    let visible = frame(&ctx, &mut desk, vec![]);
    assert!(label(&visible, "Recovered words").is_some());
    let second = close_frame(&ctx, &mut desk);
    assert!(!second.viewport_output[&ViewportId::ROOT]
        .commands
        .contains(&ViewportCommand::CancelClose));
}

#[test]
fn close_does_not_silently_discard_audio() {
    for fault in [Some("unplugged"), None] {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.mic = Some(Mic::simulated(vec![0.25], fault));
        let out = close_frame(&ctx, &mut desk);
        assert!(out.viewport_output[&ViewportId::ROOT]
            .commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::CancelClose)));
        assert!(!desk.idle());
    }
}
