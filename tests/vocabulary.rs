use myvoice::vocabulary::Replacement;
use myvoice::{format_text, Settings};
use serde_json::json;

fn pair(phrase: &str, text: &str) -> Replacement {
    Replacement {
        phrase: phrase.into(),
        text: text.into(),
    }
}

#[test]
fn reject_invalid_entries_and_collisions_before_inference() {
    let mut cfg = Settings {
        rules: "one, ÉTÉ = summer".into(),
        ..Default::default()
    };
    for bad in [
        " ",
        "\n",
        "a\0b",
        " a",
        "a ",
        "a\tb",
        "\u{202e}abc",
        "a\u{2028}b",
    ] {
        cfg.vocabulary.hints = vec![bad.into()];
        assert!(format_text("", &cfg).is_err(), "hint {bad:?}");
        cfg.vocabulary.hints.clear();
        cfg.vocabulary.aliases = vec![pair(bad, "ok")];
        assert!(format_text("", &cfg).is_err(), "alias {bad:?}");
        cfg.vocabulary.aliases.clear();
    }
    for bad in ["", "\n", "first\nsecond", "nul\0"] {
        cfg.vocabulary.aliases = vec![pair("phrase", bad)];
        assert!(format_text("", &cfg).is_err());
    }
    cfg.vocabulary.aliases = vec![pair("été", "collision")];
    assert!(format_text("", &cfg).is_err());
    cfg.vocabulary.aliases = vec![pair("Σ", "ok")];
    cfg.vocabulary.snippets = vec![pair("ς", "duplicate")];
    assert!(format_text("", &cfg).is_err());
    cfg.vocabulary.snippets = vec![pair("note", " \n\t")];
    assert!(format_text("", &cfg).is_err());
    cfg.vocabulary.snippets.clear();
    for hints in [vec!["Zoë".into(), "ZOË".into()], vec!["a".repeat(201)]] {
        cfg.vocabulary.hints = hints;
        let message = myvoice::transcribe_with(
            myvoice::Input::Microphone(vec![]),
            &cfg,
            "absent".into(),
            "absent".into(),
        )
        .unwrap_err()
        .to_string();
        assert!(message.to_lowercase().contains("hint"), "{message}");
    }
    cfg.vocabulary.hints = vec!["Σ".into()];
    assert_eq!(format_text("Σ", &cfg).unwrap(), "ok");
}

#[test]
fn untouched_profiles_keep_legacy_rule_semantics_and_storage() {
    let rules = "a, A = first\r\na = second\r\ndrop =\r\n";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    std::fs::write(
        &path,
        json!({"options":{"rules":rules,"remember":true},"items":[[1,"old"]]}).to_string(),
    )
    .unwrap();
    let mut profile = myvoice::Profile::load(&path).unwrap();
    assert_eq!(format_text("a drop", &profile.options).unwrap(), "first ");
    profile.save(&path).unwrap();
    assert!(!std::fs::read_to_string(&path)
        .unwrap()
        .contains("vocabulary"));
    let loaded = myvoice::Profile::load(&path).unwrap();
    assert_eq!(loaded.options.rules, rules);
    assert_eq!(loaded.items[0].1, "old");
}

#[cfg(unix)]
#[test]
fn engine_gets_only_explicit_hints_and_cannot_echo_them_in_errors() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let probe = dir.path().join("check-arguments");
    std::fs::write(
        &probe,
        r#"#!/bin/sh
printf '%s\n' "$@" > "$0.args"
printf '%s' "$*" >&2
exit 1
"#,
    )
    .unwrap();
    std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut cfg = Settings {
        rules: "old = legacy".into(),
        ..Default::default()
    };
    cfg.vocabulary.aliases.push(pair("alias", "word"));
    cfg.vocabulary.snippets.push(pair("paste", "body\ntext"));
    for hints in [vec![], vec!["Écho+".into(), "名字".into()]] {
        cfg.vocabulary.hints = hints;
        let err = myvoice::transcribe_with(
            myvoice::Input::Microphone(vec![0.5; 16000]),
            &cfg,
            probe.clone(),
            "Cargo.lock".into(),
        )
        .unwrap_err();
        let args = std::fs::read_to_string(probe.with_extension("args")).unwrap();
        for private in ["legacy", "alias", "paste", "body"] {
            assert!(!args.contains(private));
        }
        if cfg.vocabulary.hints.is_empty() {
            assert!(!args.contains("--prompt"));
        } else {
            assert!(args.contains("--prompt\nÉcho+, 名字\n"));
        }
        assert!(!format!("{err:#}").contains("Écho"));
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs the local engine, base model and speech fixture"]
fn hinted_speech_expands_literal_snippet_after_recognition() {
    let mut cfg = Settings {
        language: "en".into(),
        ..Default::default()
    };
    cfg.vocabulary.hints.push("your country".into());
    cfg.vocabulary
        .snippets
        .push(pair("your country", "Écho\n  $1"));
    let text = myvoice::transcribe_with(
        myvoice::Input::File("build/reference.wav".into()),
        &cfg,
        std::env::current_dir()
            .unwrap()
            .join("build/mac/whisper-cli"),
        "models/ggml-base.bin".into(),
    )
    .unwrap();
    assert!(
        text.contains("Écho\n  $1") && text.contains("ask"),
        "{text}"
    );
}

#[test]
fn longest_phrase_uses_unicode_characters_not_the_byte_length_of_a_spelling() {
    let mut cfg = Settings::default();
    cfg.vocabulary.aliases = vec![pair("K", "short"), pair("K+", "long")];
    assert_eq!(format_text("K+ and K+", &cfg).unwrap(), "long and long");
}

#[test]
fn cleanup_treats_protected_literals_as_words_without_touching_contents() {
    let mut cfg = Settings {
        style: myvoice::styles::Style::Clean,
        ..Default::default()
    };
    cfg.vocabulary.snippets = vec![pair("note", "um, \u{e000}\n\tMyVoice")];
    assert_eq!(
        format_text("um, note", &cfg).unwrap(),
        "um, \u{e000}\n\tMyVoice"
    );
    assert_eq!(
        format_text("\u{e000} note", &cfg).unwrap(),
        "\u{e000} um, \u{e000}\n\tMyVoice"
    );
}

#[test]
fn expansion_limits_also_protect_dictionaries_imported_as_line_rules() {
    let cfg = Settings {
        rules: format!("x = {}", "y".repeat(16384)),
        ..Default::default()
    };
    let sample = "x ".repeat(1025);
    assert!(format_text(&sample, &cfg).is_err());
}

#[test]
fn hints_do_not_replace_words_and_literals_do_not_cascade() {
    let cfg: Settings = serde_json::from_value(json!({
        "rules": "my = mine\nMyVoice = other",
        "vocabulary": {
            "hints": ["Zélie"],
            "aliases": [{"phrase":"my voice", "text":"MyVoice"}],
            "snippets": [{"phrase":"sign off", "text":"Thanks,\n  my voice $1\n"}]
        }
    }))
    .unwrap();
    assert_eq!(
        format_text("zélie: MY VOICE, my! Sign off", &cfg).unwrap(),
        "zélie: MyVoice, mine! Thanks,\n  my voice $1\n"
    );
}

#[test]
fn literal_names_match_punctuation_at_both_edges_but_not_inside_words() {
    let cfg: Settings = serde_json::from_value(json!({"vocabulary": {
        "hints": [], "snippets": [],
        "aliases": [
            {"phrase":"#écho", "text":"#Écho"}, {"phrase":"Δ++", "text":"delta"},
            {"phrase":"[Æ=æ,.*]", "text":"$1"}, {"phrase":"蓝天", "text":"空"},
            {"phrase":"cafe\u{301}","text":"café"}
        ]
    }}))
    .unwrap();
    assert_eq!(
        format_text(
            "#ÉCHO, x#écho (δ++), δ++s [Æ=Æ,.*]! 蓝天 蓝天空 CAFE\u{301}.",
            &cfg
        )
        .unwrap(),
        "#Écho, x#écho (delta), δ++s $1! 空 蓝天空 café."
    );
}

#[test]
fn styles_never_change_structured_literals() {
    let cfg: Settings = serde_json::from_value(json!({
        "style":"clean", "spoken_punctuation":true, "paragraphs":true,
        "vocabulary": {"hints": [], "aliases": [{"phrase":"a name", "text":"éLan"}],
            "snippets":[{"phrase":"note", "text":"  um, comma $1\n\n  second line\t\n"}]}
    }))
    .unwrap();
    assert_eq!(
        format_text("a name comma note", &cfg).unwrap(),
        "éLan,   um, comma $1\n\n  second line\t\n"
    );
}
