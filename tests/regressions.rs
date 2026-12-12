use myvoice::{transcribe_with, Input, Profile, Settings};

#[test]
fn legacy_profiles_upgrade_without_dropping_entries() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("profile.json");
    std::fs::write(
        &file,
        r#"{"options":{"remember":true},"items":[[42,"old text"]]}"#,
    )
    .unwrap();
    let mut profile = Profile::load(&file).unwrap();
    assert_eq!(profile.generation, 0);
    profile.save(&file).unwrap();
    let saved = Profile::load(&file).unwrap();
    assert_eq!(saved.generation, 1);
    assert_eq!(saved.items[0].1, "old text");
}

#[test]
fn invalid_dictionary_precedes_microphone_processing() {
    let options = Settings {
        rules: "valid = replacement\nmissing delimiter".into(),
        ..Settings::default()
    };
    let err = transcribe_with(
        Input::Microphone(vec![0.0; 16000]),
        &options,
        "Cargo.toml".into(),
        "Cargo.lock".into(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("Dictionary line 2"), "{err:#}");
}

#[test]
fn stale_save_cannot_restore_erased_or_disabled_history() {
    for remember in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let mut current = Profile::load(&path).unwrap();
        current.options.remember = true;
        current.record("old entry");
        current.save(&path).unwrap();
        let mut stale = Profile::load(&path).unwrap();

        current.options.remember = remember;
        if remember {
            current.items.clear();
        }
        current.save(&path).unwrap();
        stale.options.translate = true;
        assert!(stale.save(&path).is_err());
        assert!(stale.save(&path).is_err(), "retry must not bypass conflict");
        let saved = Profile::load(&path).unwrap();
        assert_eq!(saved.options.remember, remember);
        assert!(saved.items.is_empty());
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("old entry"));
    }
}
