use myvoice::{corrections::suggest, format_text, vocabulary::Replacement, Settings};

#[test]
fn one_clear_unicode_edit_yields_a_preview_not_a_profile_change() {
    for (source, corrected) in [
        ("Zoe", "Zoë"),
        ("Eloise", "Éloïse"),
        ("青天", "蓝天"),
        ("René", "Rene\u{301}"),
        ("o'neil", "O’Neil"),
    ] {
        let cfg = Settings::default();
        let before = format!("Call {source}, tomorrow.");
        let after = format!("Call {corrected}, tomorrow.");
        let idea = suggest(&before, &after, &cfg).unwrap();
        assert_eq!(idea.phrase, source);
        assert_eq!(idea.text, corrected);
        assert!(cfg.vocabulary.is_empty());
        assert_eq!(format_text(&before, &cfg).unwrap(), before);
    }
}

#[test]
fn reject_ambiguous_edits_numbers_and_sensitive_identifiers() {
    for (before, after) in [
        ("a name", "a name"),
        ("a name", "a name now"),
        ("a name", "a"),
        ("fix two words", "move two items"),
        ("two words", "one term"),
        ("Name Name", "Name Nome"),
        ("name NAME", "new NAME"),
        ("call Zoe.", "call Zoë!"),
        ("Zoe  now", "Zoë now"),
        ("3.5", "3.7"),
        ("one", "two"),
        ("use nine", "use mine"),
        ("第３期", "第４期"),
        ("A1", "B1"),
        ("١٢", "٣"),
        ("X4B", "X4C"),
        ("a@site.test", "b@site.test"),
        ("word/path", "word/name"),
        ("#secret", "#other"),
        ("alpha_beta", "alpha_other"),
        ("🔵", "⚫"),
        ("a", "b"),
        ("", "paste"),
    ] {
        assert!(
            suggest(before, after, &Settings::default()).is_none(),
            "{before} => {after}"
        );
    }
}

#[test]
fn never_shadow_an_existing_rule_or_learn_its_output() {
    let mut cfg = Settings {
        rules: "other, ZOE = Zoë\nfriday = special day".into(),
        ..Default::default()
    };
    cfg.vocabulary.aliases.push(Replacement {
        phrase: "tom".into(),
        text: "Tomas".into(),
    });
    cfg.vocabulary.snippets.push(Replacement {
        phrase: "bye".into(),
        text: "See you\nsoon".into(),
    });
    for source in ["Zoe", "Zoë", "tom", "Tomas", "BYE", "soon", "special"] {
        assert!(suggest(source, "different", &cfg).is_none(), "{source}");
    }
    assert!(suggest("call Anna", "call Ana", &cfg).is_some());
    assert!(suggest("call Zoe", "call Ana", &cfg).is_none());
}
