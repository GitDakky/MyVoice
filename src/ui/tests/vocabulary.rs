use super::*;
use myvoice::format_text;

fn press(ctx: &Context, desk: &mut Desk, name: &str) {
    let frame = frame(ctx, desk, vec![]);
    let pos = label(&frame, name).unwrap_or_else(|| panic!("missing {name}"));
    click(ctx, desk, pos);
}

fn enter(ctx: &Context, desk: &mut Desk, field: &str, text: &str) {
    press(ctx, desk, field);
    frame(ctx, desk, vec![Event::Paste(text.into())]);
}

#[test]
fn dictionary_import_preview_can_be_cancelled_and_collisions_block_merge() {
    use myvoice::{vocabulary::Dictionary, Settings};
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("words.json");
    let mut imported = Settings {
        rules: "voiz = Voice".into(),
        ..Default::default()
    };
    imported.vocabulary.hints.push("Écho".into());
    Dictionary::export(&imported, &path).unwrap();
    press(&ctx, &mut d, "Dictionary");
    press(&ctx, &mut d, "Files");
    d.dictionary.review_file(&path);
    let out = frame(&ctx, &mut d, vec![]);
    assert!(label(&out, "Hints go to local recognition").is_some());
    assert_eq!(d.profile.options, Settings::default());
    press(&ctx, &mut d, "Cancel");
    assert_eq!(d.profile.options, Settings::default());
    d.dictionary.review_file(&path);
    press(&ctx, &mut d, "Confirm merge");
    assert_eq!(d.profile.options, imported);
    d.dictionary.review_file(&path);
    let out = frame(&ctx, &mut d, vec![]);
    assert!(label(&out, "Duplicate").is_some());
    assert!(label(&out, "Confirm merge").is_none());
    assert_eq!(d.profile.options, imported);
}

#[test]
fn multiline_paste_into_alias_is_not_silently_flattened() {
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    press(&ctx, &mut d, "Dictionary");
    enter(&ctx, &mut d, "Phrase to match", "signature");
    enter(&ctx, &mut d, "Literal replacement", "hello\nworld");
    press(&ctx, &mut d, "Add alias");
    assert!(d.profile.options.vocabulary.aliases.is_empty());
    assert!(label(&frame(&ctx, &mut d, vec![]), "Invalid output").is_some());
}

#[test]
fn settings_line_rules_require_a_valid_explicit_save() {
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    d.page = Page::Settings;
    d.profile.options.rules = "existing = old".into();
    let render = |desk: &mut Desk, events| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 1100.))),
                events,
                ..Default::default()
            },
            |c| desk.render(c),
        )
    };
    let hit = |desk: &mut Desk, name: &str| {
        let pos = label(&render(desk, vec![]), name).unwrap_or_else(|| panic!("missing {name}"));
        for pressed in [true, false] {
            render(
                desk,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    };
    for value in [
        "missing delimiter",
        "same, SAME = word",
        "valid = replacement",
    ] {
        hit(&mut d, "existing = old");
        render(
            &mut d,
            vec![
                Event::Key {
                    key: Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers {
                        command: true,
                        ..Modifiers::NONE
                    },
                },
                Event::Paste(value.into()),
            ],
        );
        assert_eq!(d.profile.options.rules, "existing = old");
        hit(&mut d, "Apply rules");
        if value.starts_with("valid") {
            assert_eq!(d.profile.options.rules, value);
        } else {
            assert_eq!(d.profile.options.rules, "existing = old");
            hit(&mut d, "Discard draft");
        }
    }
}

#[test]
fn review_is_invalidated_by_edit_clear_or_a_new_result() {
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    d.text = "Call Zoe".into();
    press(&ctx, &mut d, "Learn from edits");
    edit(&ctx, &mut d, "Call Zoe", "Call Zoë");
    press(&ctx, &mut d, "Review edit");
    edit(&ctx, &mut d, "Call Zoë", "Call Jo");
    assert!(label(&frame(&ctx, &mut d, vec![]), "Save alias").is_none());
    press(&ctx, &mut d, "Review edit");
    let (tx, rx) = mpsc::channel();
    d.pending = Some(rx);
    tx.send(Ok("New result".into())).unwrap();
    assert!(label(&frame(&ctx, &mut d, vec![]), "Save alias").is_none());
    edit(&ctx, &mut d, "New result", "New results");
    press(&ctx, &mut d, "Review edit");
    assert!(label(&frame(&ctx, &mut d, vec![]), "Save alias").is_some());
    press(&ctx, &mut d, "Clear");
    assert!(label(&frame(&ctx, &mut d, vec![]), "Save alias").is_none());
    assert!(d.text.is_empty() && d.profile.options.vocabulary.is_empty());
}

#[test]
fn dictionary_controls_drive_real_preview_validation_and_removal() {
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    d.text = "untouched".into();
    press(&ctx, &mut d, "Dictionary");
    enter(&ctx, &mut d, "Phrase to match", "my voyce");
    enter(&ctx, &mut d, "Literal replacement", "MyVoice");
    press(&ctx, &mut d, "Add alias");
    assert_eq!(
        format_text("My Voyce", &d.profile.options).unwrap(),
        "MyVoice"
    );
    enter(&ctx, &mut d, "Try a phrase", "MY VOYCE!");
    assert!(label(&frame(&ctx, &mut d, vec![]), "MyVoice!").is_some());
    enter(&ctx, &mut d, "Phrase to match", "MY VOYCE");
    enter(&ctx, &mut d, "Literal replacement", "other");
    press(&ctx, &mut d, "Add alias");
    assert!(label(&frame(&ctx, &mut d, vec![]), "Duplicate").is_some());
    assert_eq!(d.profile.options.vocabulary.aliases.len(), 1);
    press(&ctx, &mut d, "Delete");
    assert!(d.profile.options.vocabulary.aliases.is_empty());
    press(&ctx, &mut d, "Snippet");
    enter(&ctx, &mut d, "Phrase to match", "closing");
    enter(&ctx, &mut d, "Literal text", "Hello\n  世界 $1");
    press(&ctx, &mut d, "Add snippet");
    assert_eq!(
        format_text("closing", &d.profile.options).unwrap(),
        "Hello\n  世界 $1"
    );
    press(&ctx, &mut d, "Hint");
    enter(&ctx, &mut d, "Recognition spelling", "Zélie");
    press(&ctx, &mut d, "Add hint");
    assert_eq!(d.profile.options.vocabulary.hints, ["Zélie"]);
    press(&ctx, &mut d, "Files");
    let out = frame(&ctx, &mut d, vec![]);
    assert!(label(&out, "Import").is_some() && label(&out, "Export").is_some());
    assert_eq!(d.text, "untouched");
}

#[test]
fn dictionary_is_reachable_at_minimum_window_width() {
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    let out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(590., 505.))),
            ..Default::default()
        },
        |c| d.render(c),
    );
    let dict = label(&out, "Dictionary").unwrap();
    let brand = label(&out, "MyVoice").unwrap();
    assert!(dict.x > brand.x + 85.);
    assert!(label(&out, "Settings").is_some());
}

fn edit(ctx: &Context, d: &mut Desk, from: &str, to: &str) {
    press(ctx, d, from);
    let mods = Modifiers {
        command: true,
        ..Modifiers::NONE
    };
    frame(
        ctx,
        d,
        vec![
            Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            },
            // Each edit starts a new Select All, not a repeat held across results.
            Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: mods,
            },
            Event::Paste(to.into()),
        ],
    );
    assert_eq!(d.text, to);
}

#[test]
fn editor_learning_requires_explicit_review_and_save_and_is_reversible() {
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    d.path = Some(path.clone());
    d.text = "Call Zoe again".into();
    edit(&ctx, &mut d, "Call Zoe", "Call Zoë again");
    assert!(label(&frame(&ctx, &mut d, vec![]), "Review edit").is_none());
    press(&ctx, &mut d, "Learn from edits");
    edit(&ctx, &mut d, "Call Zoë", "Call Rosa again");
    assert!(label(&frame(&ctx, &mut d, vec![]), "Save alias").is_none());
    press(&ctx, &mut d, "Review edit");
    let out = frame(&ctx, &mut d, vec![]);
    assert!(label(&out, "Zoë → Rosa").is_some());
    press(&ctx, &mut d, "Decline");
    assert!(d.profile.options.vocabulary.is_empty());
    assert_eq!(d.text, "Call Rosa again");
    d.persist();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("Rosa") && !saved.contains("Zoë") && !saved.contains("Call"));
    edit(&ctx, &mut d, "Call Rosa", "Call Rósa again");
    press(&ctx, &mut d, "Review edit");
    press(&ctx, &mut d, "Save alias");
    d.persist();
    let cfg = Profile::load(&path).unwrap().options;
    assert_eq!(format_text("Rosa", &cfg).unwrap(), "Rósa");
    assert!(cfg.vocabulary.hints.is_empty());
    assert!(!std::fs::read_to_string(&path).unwrap().contains("Call"));
    press(&ctx, &mut d, "Undo alias");
    d.persist();
    assert!(Profile::load(&path).unwrap().options.vocabulary.is_empty());
    assert_eq!(d.text, "Call Rósa again");
    press(&ctx, &mut d, "Learn from edits");
    assert!(label(&frame(&ctx, &mut d, vec![]), "Review edit").is_none());
}
