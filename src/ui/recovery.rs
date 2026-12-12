use super::*;
mod wav;

impl Desk {
    pub(super) fn finish_recording(&mut self, ctx: &Context, mic: Mic) {
        self.hot_recording = false;
        match mic.finish() {
            Ok(take) => {
                self.recording = Some(Arc::new(take.samples));
                if let Some(reason) = take.interruption {
                    self.fail(format!("Microphone interrupted: {reason}"));
                } else if !ctx.input(|i| i.viewport().close_requested()) {
                    self.retry(ctx);
                }
            }
            Err(e) => self.fail(e.to_string()),
        }
    }

    pub(super) fn recoverable(&self) -> Option<&Arc<Vec<f32>>> {
        self.recording.as_ref().filter(|_| self.pending.is_none())
    }

    fn retry(&mut self, ctx: &Context) {
        let Some(samples) = self.recoverable().cloned() else {
            return;
        };
        // Inference drains its input. Keep the original even if the worker exits
        // before sending a result, and allocate its working copy off the UI thread.
        self.start_job(ctx, move || {
            let mut copy = Vec::new();
            copy.try_reserve_exact(samples.len())?;
            copy.extend_from_slice(&samples);
            Ok(Input::Microphone(copy))
        });
    }

    pub(super) fn guard_recording_on_close(&mut self, ctx: &Context) {
        if let Some(mic) = self.mic.take() {
            self.finish_recording(ctx, mic);
        }
        if self.pending.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.report("Finishing transcription before closing. Close again when ready.");
        } else if self.recording.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.page = Page::Studio;
            self.report("Recording stopped. Retry or discard the audio before closing.");
            ctx.request_repaint();
        }
    }

    pub(super) fn live_controls(&mut self, ui: &mut Ui, paused: bool) {
        if ui.button(if paused { "Resume" } else { "Pause" }).clicked() {
            if let Some(mic) = &self.mic {
                mic.set_paused(!paused);
                self.report(if paused {
                    "Listening on the same microphone. Stop to transcribe."
                } else {
                    "Paused. The microphone stays open, but its audio is ignored."
                });
            }
        } else if ui.button("Discard").clicked() {
            self.discard();
        }
    }

    pub(super) fn discard(&mut self) {
        self.mic = None;
        self.hot_recording = false;
        self.recording = None;
        self.report("Recording discarded.");
    }

    fn export_recording(&mut self, destination: Option<PathBuf>) {
        if let (Some(path), Some(samples)) = (destination, self.recoverable()) {
            match wav::export(&path, samples) {
                Ok(()) => self.report("WAV exported. Retry or discard the in-memory recording."),
                Err(e) => self.fail(format!("WAV not saved: {e:#}")),
            }
        }
    }

    pub(super) fn recovery_controls(&mut self, ui: &mut Ui, seconds: usize) {
        ui.heading(format!(
            "Recording kept in memory · {:02}:{:02}",
            seconds / 60,
            seconds % 60
        ));
        ui.label(small(
            "Check Settings before retrying. Success replaces the transcript.",
        ));
        ui.horizontal_wrapped(|ui| {
            if ui.button("Retry transcription").clicked() {
                self.retry(ui.ctx());
            } else if ui.button("Export WAV…").clicked() {
                self.export_recording(
                    rfd::FileDialog::new()
                        .add_filter("WAV", &["wav"])
                        .set_file_name("MyVoice.wav")
                        .save_file(),
                );
            } else if ui.button("Discard recording").clicked() {
                self.discard();
            }
        });
    }
}

#[cfg(test)]
mod tests;
