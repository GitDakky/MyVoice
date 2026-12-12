use myvoice::{format_text, resample, Settings};
#[test]
fn unicode_replacements_are_literal_and_do_not_cascade() {
    let cfg=Settings {rules: "voice, voyce = speech\nvoice note, voice notes = MyVoice\nMyVoice = wrong\nforty = $40\ncafé = CAFE".into(),..Default::default()};
    assert_eq!(
        format_text(
            "VOICE NOTE and voice notes, voiceover voyce forty Café.",
            &cfg
        )
        .unwrap(),
        "MyVoice and MyVoice, voiceover speech $40 CAFE."
    );
}
#[test]
fn downmix_and_resample() {
    let stereo = [0.25, 0.75].repeat(44100);
    let mono = resample(&stereo, 2, 44100).unwrap();
    assert_eq!(mono.len(), 16000);
    assert!((mono[5] - 0.5).abs() < 0.001);
    assert!(resample(&stereo, 0, 48000).is_err());
    assert!(resample(&stereo, 2, 0).is_err());
}
#[test]
fn offline_defaults() {
    let s = Settings::default();
    assert!(!s.remember && !s.copy && !s.translate);
    assert_eq!(s.language, "auto");
}

#[test]
fn mixed_packets_and_capture_match_file() {
    let samples = [0.4, 0.6].repeat(44100);
    let mut mixer = myvoice::Mixer::default();
    let mut out = Vec::new();
    for packet in samples.chunks(1024) {
        mixer.push(packet, 2, 44100, &mut out).unwrap()
    }
    assert_eq!(out, resample(&samples, 2, 44100).unwrap());
}
#[test]
fn invalid_rules_are_actionable() {
    let cfg = Settings {
        rules: "alias = name\nnot a replacement".into(),
        ..Default::default()
    };
    assert!(format_text("test", &cfg)
        .unwrap_err()
        .to_string()
        .contains("line 2"));
}
#[test]
fn history_privacy_roundtrip() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("settings.json");
    let mut data = myvoice::Profile::default();
    data.record("private speech");
    data.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path)
        .unwrap()
        .contains("private speech"));
    data.options.remember = true;
    data.record("visible");
    data.save(&path).unwrap();
    assert_eq!(myvoice::Profile::load(&path).unwrap().items[0].1, "visible");
    data.options.remember = false;
    data.save(&path).unwrap();
    assert!(myvoice::Profile::load(&path).unwrap().items.is_empty());
}

#[test]
fn shortcut_toggle_and_hold() {
    use myvoice::{shortcut, Action::*};
    assert_eq!(shortcut(false, true, false), Start);
    assert_eq!(shortcut(false, false, true), Ignore);
    assert_eq!(shortcut(false, true, true), Stop);
    assert_eq!(shortcut(true, true, true), Ignore);
    assert_eq!(shortcut(true, true, false), Start);
    assert_eq!(shortcut(true, false, true), Stop);
    assert_eq!(shortcut(true, false, false), Ignore);
}

#[test]
fn long_file_carries_tail_into_next_packet() {
    let mut small = vec![0.25_f32; 32000];
    small[15900..17800].fill(0.0);
    assert_eq!(
        myvoice::split_point(&small, 32000, 16000, false),
        Some(16800)
    );
    assert_eq!(
        myvoice::split_point(&small[16800..], 32000, 16000, false),
        None
    );
    assert_eq!(
        myvoice::split_point(&small[16800..], 32000, 16000, true),
        Some(15200)
    );
}
