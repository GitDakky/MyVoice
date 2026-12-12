use super::{small, MINT, RED};
use eframe::egui::{Button, Label, RichText, ScrollArea, TextEdit, Ui};
use myvoice::{
    format_text,
    vocabulary::{Dictionary, Replacement},
    Settings,
};
use rfd::FileDialog;

const PROMPT_WARNING: &str = "Hints go to local recognition before transcription. They may appear in the process list. Don't include sensitive text.";

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Tab {
    #[default]
    Alias,
    Snippet,
    Hint,
    Files,
}

#[derive(Default)]
struct Draft {
    phrase: String,
    text: String,
}

#[derive(Default)]
pub(super) struct Editor {
    tab: Tab,
    alias: Draft,
    snippet: Draft,
    hint: Draft,
    sample: String,
    lines: Option<String>,
    incoming: Option<Dictionary>,
    error: Option<String>,
    exported: bool,
}

fn literal(ui: &mut Ui, text: &str) {
    ui.add(
        Label::new(RichText::new(text).monospace())
            .wrap()
            .selectable(true),
    );
}

impl Editor {
    pub(super) fn line_rules(&mut self, ui: &mut Ui, cfg: &mut Settings) {
        ui.heading("Personal dictionary · line rules");
        ui.label(small("One rule per line. Commas separate spellings. Use Dictionary for literal aliases, snippets, hints and previews."));
        let mut draft = self.lines.take().unwrap_or_else(|| cfg.rules.clone());
        ui.add(
            TextEdit::multiline(&mut draft)
                .desired_width(f32::INFINITY)
                .desired_rows(5)
                .hint_text("my voice, my voyce = MyVoice\nopen source = open-source")
                .margin(10),
        );
        let mut proposed = cfg.clone();
        proposed.rules = draft;
        let check = Dictionary::check(&proposed);
        if proposed.rules != cfg.rules {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(check.is_ok(), Button::new("Apply rules"))
                    .clicked()
                {
                    cfg.rules = proposed.rules;
                } else if !ui.button("Discard draft").clicked() {
                    self.lines = Some(proposed.rules);
                    ui.label(small("Draft only · not saved"));
                }
            });
        }
        if let Err(e) = check {
            ui.colored_label(RED, e.to_string());
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, cfg: &mut Settings) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("Dictionary");
            for (tab, name) in [
                (Tab::Alias, "Alias"),
                (Tab::Snippet, "Snippet"),
                (Tab::Hint, "Hint"),
                (Tab::Files, "Files"),
            ] {
                if ui.selectable_value(&mut self.tab, tab, name).changed() {
                    self.error = None;
                    self.exported = false;
                }
            }
        });
        ScrollArea::vertical()
            .id_salt(("dictionary", self.tab))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if self.tab == Tab::Files {
                    self.files(ui, cfg);
                } else {
                    self.entries(ui, cfg);
                }
            });
    }

    fn entries(&mut self, ui: &mut Ui, cfg: &mut Settings) {
        let (draft, help, add) = match self.tab {
            Tab::Alias => (&mut self.alias,"After recognition · one literal phrase, ignoring case. For old line rules, see Settings.","Add alias"),
            Tab::Snippet => (&mut self.snippet,"After recognition · expand one phrase into literal text. Line breaks and spacing are kept.","Add snippet"),
            Tab::Hint => (&mut self.hint,PROMPT_WARNING,"Add hint"),
            Tab::Files => unreachable!(),
        };
        ui.label(small(help));
        let is_hint = self.tab == Tab::Hint;
        ui.add(
            TextEdit::singleline(&mut draft.phrase)
                .id_salt((self.tab, "phrase"))
                .hint_text(if is_hint {
                    "Recognition spelling"
                } else {
                    "Phrase to match"
                })
                .desired_width(f32::INFINITY),
        );
        if !is_hint {
            let field = if self.tab == Tab::Snippet {
                TextEdit::multiline(&mut draft.text)
                    .desired_rows(3)
                    .hint_text("Literal text, including line breaks")
            } else {
                TextEdit::singleline(&mut draft.text).hint_text("Literal replacement")
            };
            ui.add(
                field
                    .id_salt((self.tab, "body"))
                    .desired_width(f32::INFINITY),
            );
        }
        let mut proposed = cfg.clone();
        let entry = Replacement {
            phrase: draft.phrase.clone(),
            text: draft.text.clone(),
        };
        match self.tab {
            Tab::Alias => proposed.vocabulary.aliases.push(entry),
            Tab::Snippet => proposed.vocabulary.snippets.push(entry),
            Tab::Hint => proposed.vocabulary.hints.push(entry.phrase),
            Tab::Files => unreachable!(),
        }
        let pending = !draft.phrase.is_empty() || !draft.text.is_empty();
        let problem = pending
            .then(|| Dictionary::check(&proposed).err())
            .flatten();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(pending && problem.is_none(), Button::new(add))
                .clicked()
            {
                *cfg = proposed.clone();
                *draft = Draft::default();
            }
            if pending && ui.button("Clear draft").clicked() {
                *draft = Draft::default();
            }
            if let Some(e) = &problem {
                ui.colored_label(RED, e.to_string());
            }
        });
        if !is_hint {
            let preview = if pending && problem.is_none() {
                &proposed
            } else {
                &*cfg
            };
            ui.label(small(if pending && problem.is_none() {
                "Preview · includes this draft"
            } else {
                "Preview · saved rules"
            }));
            ui.add(
                TextEdit::singleline(&mut self.sample)
                    .hint_text("Try a phrase")
                    .desired_width(f32::INFINITY),
            );
            if !self.sample.is_empty() {
                match format_text(&self.sample, preview) {
                    Ok(value) => literal(ui, &value),
                    Err(e) => {
                        ui.colored_label(RED, e.to_string());
                    }
                }
            }
        }
        ui.separator();
        let words = &mut cfg.vocabulary;
        let mut remove = None;
        let mut row = |index: usize, phrase: &str, text: Option<&str>| {
            ui.horizontal(|ui| {
                if ui.button("Delete").clicked() {
                    remove = Some(index);
                }
                ui.vertical(|ui| {
                    ui.colored_label(MINT, phrase);
                    if let Some(body) = text {
                        literal(ui, body);
                    }
                });
            });
        };
        if is_hint {
            for (i, hint) in words.hints.iter().enumerate() {
                row(i, hint, None);
            }
            if let Some(i) = remove {
                words.hints.remove(i);
            }
        } else {
            let list = if self.tab == Tab::Alias {
                &mut words.aliases
            } else {
                &mut words.snippets
            };
            for (i, entry) in list.iter().enumerate() {
                row(i, &entry.phrase, Some(&entry.text));
            }
            if let Some(i) = remove {
                list.remove(i);
            }
        }
    }

    pub(super) fn review_file(&mut self, path: &std::path::Path) {
        self.exported = false;
        self.incoming = None;
        self.error = None;
        match Dictionary::read(path) {
            Ok(data) => self.incoming = Some(data),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn files(&mut self, ui: &mut Ui, cfg: &mut Settings) {
        ui.label(small("Local JSON · includes hints, aliases, snippets and old line rules, not transcripts or other settings. Exports are plain text. Choose a new file."));
        ui.horizontal_wrapped(|ui| {
            let dialog = || FileDialog::new().add_filter("MyVoice dictionary", &["json"]);
            if ui.button("Import…").clicked() {
                if let Some(path) = dialog().pick_file() {
                    self.review_file(&path);
                }
            }
            if ui.button("Export…").clicked() {
                if let Some(path) = dialog()
                    .set_file_name("MyVoice-dictionary.json")
                    .save_file()
                {
                    self.error = Dictionary::export(cfg, &path).err().map(|e| e.to_string());
                    self.exported = self.error.is_none();
                }
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(RED, e);
        }
        if self.exported {
            ui.colored_label(MINT, "Dictionary exported.");
        }
        if let Some(data) = &self.incoming {
            ui.heading("Review before merging");
            if !data.vocabulary.hints.is_empty() {
                ui.label(PROMPT_WARNING);
            }
            let candidate = if self.lines.is_some() {
                Err(anyhow::anyhow!(
                    "Apply or discard the line rule draft in Settings before importing."
                ))
            } else {
                data.merge(cfg)
            };
            if let Err(e) = &candidate {
                ui.colored_label(RED, e.to_string());
            }
            literal(
                ui,
                &serde_json::to_string_pretty(data)
                    .expect("dictionary contains only strings and a version"),
            );
            ui.horizontal_wrapped(|ui| {
                if ui.button("Cancel").clicked() {
                    self.incoming = None;
                }
                if let Ok(next) = candidate {
                    if ui.button("Confirm merge").clicked() {
                        *cfg = next;
                        self.incoming = None;
                    }
                }
            });
        }
    }
}
