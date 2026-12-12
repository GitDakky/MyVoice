use myvoice::{
    format_text,
    vocabulary::{Dictionary, Replacement},
    Settings,
};
use serde_json::json;
use std::fs;

#[test]
fn export_is_lossless_and_excludes_unrelated_settings() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("词典.json");
    let mut cfg = Settings {
        language: "fr".into(),
        model: Some("do-not-export".into()),
        copy: true,
        rules: " thème, themes = thèmes  \r\n".into(),
        ..Default::default()
    };
    cfg.vocabulary.hints.push("Écho".into());
    cfg.vocabulary.aliases.push(Replacement {
        phrase: "[c=1,2]".into(),
        text: "$1".into(),
    });
    cfg.vocabulary.snippets.push(Replacement {
        phrase: "note".into(),
        text: "\n\t  Hello!\n\n".into(),
    });
    Dictionary::export(&cfg, &path).unwrap();
    let bytes = fs::read_to_string(&path).unwrap();
    let data: serde_json::Value = serde_json::from_str(&bytes).unwrap();
    assert_eq!(
        data,
        json!({"version":1,"rules":cfg.rules,"vocabulary":cfg.vocabulary})
    );
    assert!(Dictionary::export(&Settings::default(), &path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    let import = Dictionary::read(&path).unwrap();
    let restored = import.merge(&Settings::default()).unwrap();
    assert_eq!(restored.rules, cfg.rules);
    assert_eq!(restored.vocabulary, cfg.vocabulary);
    assert!(!restored.copy && restored.model.is_none());
    assert_eq!(format_text("note", &restored).unwrap(), "\n\t  Hello!\n\n");
    let existing = Settings {
        rules: "previous = HERE".into(),
        ..Default::default()
    };
    let merged = import.merge(&existing).unwrap();
    assert_eq!(merged.rules, format!("previous = HERE\n{}", cfg.rules));
    assert_eq!(format_text("previous [c=1,2]", &merged).unwrap(), "HERE $1");
    assert!(import.merge(&merged).is_err());
    assert_eq!(existing.rules, "previous = HERE");
}

#[test]
fn malformed_unknown_duplicate_oversize_or_conflicting_imports_are_not_partially_applied() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vocabulary.json");
    let sample = json!({"version":1, "rules":"one = un", "vocabulary":{
        "aliases":[],"snippets":[{"phrase":"end", "text":"a\nb"}],"hints":["Écho"]
    }});
    for (key, value) in [
        ("version", json!(2)),
        ("copy", json!(true)),
        ("rules", json!("bad")),
        ("rules", json!("a =")),
        ("rules", json!("one, ONE = 1")),
        ("rules", json!("end = also")),
        (
            "vocabulary",
            json!({"hints":[],"aliases":[],"snippets":[],"extra":0}),
        ),
    ] {
        let mut bad = sample.clone();
        bad[key] = value;
        fs::write(&path, bad.to_string()).unwrap();
        assert!(Dictionary::read(&path).is_err(), "{bad}");
    }
    for bad in [
        "{",
        "{}",
        &sample.to_string().replacen('{', "{\"version\":1,", 1),
        &"x".repeat(1048577),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(Dictionary::read(&path).is_err());
    }
    fs::write(&path, sample.to_string()).unwrap();
    let import = Dictionary::read(&path).unwrap();
    for existing in ["END = fin", "two, ONE = other"] {
        let cfg = Settings {
            rules: existing.into(),
            ..Default::default()
        };
        assert!(import.merge(&cfg).is_err());
        assert_eq!(cfg.rules, existing);
        assert!(cfg.vocabulary.is_empty());
    }
}
