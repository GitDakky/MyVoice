//! Session-only review of a change in the transcript editor.
use super::{small, MINT};
use eframe::egui::{Button, Ui};
use myvoice::{corrections::suggest, vocabulary::Replacement, Settings};

#[derive(Default)]
pub(super) struct Review {
    baseline: Option<String>,
    changed: bool,
    preview: Option<Replacement>,
    undo: Option<Replacement>,
    message: Option<&'static str>,
}

impl Review {
    pub(super) fn reset(&mut self, text: &str) {
        if let Some(old) = &mut self.baseline {
            *old = text.to_owned();
        }
        self.changed = false;
        self.preview = None;
        self.message = None;
    }

    pub(super) fn edited(&mut self) {
        self.changed = self.baseline.is_some();
        self.preview = None;
        self.message = None;
    }

    pub(super) fn dictionary_changed(&mut self) {
        self.preview = None;
        self.undo = None;
        self.message = None;
    }

    pub(super) fn show(&mut self, ui: &mut Ui, text: &str, cfg: &mut Settings, idle: bool) {
        ui.horizontal_wrapped(|ui| {
            if !idle { ui.disable(); }
            let mut enabled = self.baseline.is_some();
            if ui.checkbox(&mut enabled,"Learn from edits").on_hover_text(
                "This editor, this session only. Review one spelling change at a time. Nothing is saved without approval."
            ).changed() {
                *self = Self::default();
                if enabled { self.baseline = Some(text.into()); }
            }
            let Some(before) = &self.baseline else { return };
            if let Some(idea) = &self.preview {
                ui.colored_label(MINT, format!("{} → {}",idea.phrase,idea.text));
                if ui.button("Decline").clicked() {
                    self.reset(text);
                } else if ui.button("Save alias").on_hover_text("Apply to future transcripts. Does not change recognition hints.").clicked() {
                    let accepted = self.preview.take().unwrap();
                    cfg.vocabulary.aliases.push(accepted.clone());
                    self.undo = Some(accepted);
                    self.reset(text);
                }
            } else {
                if ui.add_enabled(self.changed,Button::new("Review edit")).clicked() {
                    self.preview = suggest(before,text,cfg);
                    if self.preview.is_none() {
                        self.reset(text);
                        self.message = Some("No clear correction. Try one new spelling edit.");
                    }
                }
                if self.undo.is_some() && ui.button("Undo alias").clicked() {
                    if let Some(accepted) = self.undo.take() {
                        if cfg.vocabulary.aliases.last() == Some(&accepted) {
                            cfg.vocabulary.aliases.pop();
                        }
                    }
                }
                if let Some(note) = self.message { ui.label(small(note)); }
            }
        });
    }
}
