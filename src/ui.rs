mod corrections;
mod dictionary;
mod recovery;
use crate::audio::{self, Mic};
use anyhow::{ensure, Result};
use eframe::egui::{Color32 as C, RichText as T, *};
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use myvoice::journal::{Destination, Mode as JournalMode};
use myvoice::{shortcut, transcribe, Action, Input, Profile};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    time::{Duration, Instant},
};

const BG: C = C::from_rgb(17, 22, 27);
const TILE: C = C::from_rgb(27, 34, 42);
const SOFT: C = C::from_rgb(158, 177, 193);
const INK: C = C::from_rgb(237, 244, 249);
const MINT: C = C::from_rgb(101, 226, 192);
const RED: C = C::from_rgb(255, 138, 124);
const SHORTCUTS: [&str; 5] = [
    "Ctrl+Shift+Space",
    "Ctrl+Alt+M",
    "Ctrl+Shift+F9",
    "Alt+Shift+D",
    "Off",
];
fn skin(ctx: &Context) {
    let mut v = Visuals::dark();
    v.panel_fill = BG;
    v.override_text_color = Some(INK);
    v.extreme_bg_color = C::from_rgb(19, 26, 33);
    v.widgets.inactive.bg_fill = C::from_rgb(49, 62, 74);
    v.widgets.inactive.weak_bg_fill = C::from_rgb(40, 52, 64);
    v.widgets.hovered.weak_bg_fill = C::from_rgb(54, 72, 84);
    v.selection.bg_fill = C::from_rgb(23, 95, 86);
    v.selection.stroke.color = MINT;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(10., 10.);
        s.spacing.button_padding = vec2(12., 7.);
        s.spacing.interact_size.y = 30.;
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(15.));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
    });
}
fn panel() -> Frame {
    Frame::new().fill(TILE).inner_margin(18).corner_radius(14)
}
fn small(s: impl Into<String>) -> T {
    T::new(s).size(13.).color(SOFT)
}
fn button(name: &str, color: C) -> Button<'static> {
    Button::new(T::new(name.to_string()).strong().size(15.).color(BG))
        .fill(color)
        .corner_radius(9)
        .min_size(vec2(139., 41.))
}
fn right(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}
fn bars(ui: &mut Ui, width: f32, level: f32, active: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 40.), Sense::hover());
    let now = if active {
        ui.input(|i| i.time) as f32 * 6.
    } else {
        0.
    };
    let n = (width / 6.).floor() as usize;
    for i in 0..n {
        let x = i as f32;
        let wave = ((x * 0.27 + now).cos() * (x * 1.4 - now).sin()).abs();
        let y = 2. + wave * (4. + level * 13.);
        let mid = pos2(rect.left() + x * 6. + 3., rect.center().y);
        ui.painter().rect_filled(
            Rect::from_center_size(mid, vec2(3., y * 2.)),
            2.,
            if active {
                RED
            } else {
                MINT.gamma_multiply(0.75)
            },
        );
    }
}
#[derive(PartialEq, Clone, Copy)]
enum Page {
    Studio,
    History,
    Dictionary,
    Settings,
}
struct JournalDraft {
    preview: String,
    destination: Option<Destination>,
}
impl JournalDraft {
    fn select(&mut self, path: Option<PathBuf>, mode: JournalMode) -> Result<()> {
        // Never fall back to a previous journal on a failed or cancelled pick.
        self.destination = None;
        if let Some(path) = path {
            self.destination = Some(Destination::select(&path, mode)?);
        }
        Ok(())
    }
}

/// A press belongs to the view it started on. egui can keep its click target
/// across passes, even when we consume the current pass's pointer events.
#[derive(Default)]
struct GestureGate {
    held: [bool; NUM_POINTER_BUTTONS],
    draining: bool,
    suppressed_keys: std::collections::HashSet<Key>,
}

impl GestureGate {
    fn can_emit_text(key: Key, modifiers: Modifiers) -> bool {
        use Key::*;
        if modifiers.ctrl || modifiers.command || modifiers.mac_cmd {
            return false;
        }
        // egui-winit can fall back to a physical key on non-Latin layouts,
        // so classify the key without trying to match the text itself.
        match key {
            Space => true,
            Colon | Comma | Backslash | Slash | Pipe | Questionmark | Exclamationmark
            | OpenBracket | CloseBracket | OpenCurlyBracket | CloseCurlyBracket | Backtick
            | Minus | Period | Plus | Equals | Semicolon | Quote => true,
            Num0 | Num1 | Num2 | Num3 | Num4 | Num5 | Num6 | Num7 | Num8 | Num9 => true,
            A | B | C | D | E | F | G | H | I | J | K | L | M | N | O | P | Q | R | S | T | U
            | V | W | X | Y | Z => true,
            ArrowDown | ArrowLeft | ArrowRight | ArrowUp | Escape | Tab | Backspace | Enter
            | Insert | Delete | Home | End | PageUp | PageDown | Copy | Cut | Paste => false,
            F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12 | F13 | F14 | F15
            | F16 | F17 | F18 | F19 | F20 | F21 | F22 | F23 | F24 | F25 | F26 | F27 | F28 | F29
            | F30 | F31 | F32 | F33 | F34 | F35 => false,
        }
    }

    fn before_panels(&mut self, ctx: &Context, handoff: bool) -> bool {
        let captured = ctx.is_using_pointer();
        let mut block = handoff || self.draining;
        ctx.input_mut(|input| {
            // Track physical edges independently of the state exposed to widgets.
            // A second button can join the gesture on a later repaint.
            for event in &input.raw.events {
                match *event {
                    Event::PointerButton {
                        button, pressed, ..
                    } => {
                        let down = &mut self.held[button as usize];
                        // An orphan release must not borrow another button's press.
                        block |= !pressed && !*down;
                        *down = pressed;
                    }
                    // The OS may never send a release outside the window.
                    Event::PointerGone | Event::WindowFocused(false) => {
                        block |= self.held.contains(&true);
                        self.held.fill(false);
                    }
                    _ => {}
                }
            }
            if !input.focused && self.held.contains(&true) {
                self.held.fill(false);
                block = true;
            }
            if block {
                // A focused widget can read Paste or keys throughout the drain.
                // Include keys already down at handoff and any that join later.
                self.suppressed_keys.clone_from(&input.keys_down);
                input.events.clear();
                // Consume the final release too. After loss of focus egui may
                // still need a neutral pass to retire the old capture.
                self.draining = self.held.contains(&true) || captured;
                input.pointer = Default::default();
            } else if !self.suppressed_keys.is_empty() {
                // Neither focus nor modifier changes release a held key. Process
                // edges in order so a new press in the same batch still works.
                let mut skip_text = false;
                input.events.retain(|event| {
                    // egui-winit puts printable text immediately after its key.
                    let after_repeat = std::mem::take(&mut skip_text);
                    match *event {
                        Event::Key {
                            key,
                            pressed,
                            repeat,
                            modifiers,
                            ..
                        } => {
                            if pressed && repeat && self.suppressed_keys.contains(&key) {
                                // A fresh keypad press can send Text without a Key.
                                skip_text = Self::can_emit_text(key, modifiers);
                                return false;
                            }
                            self.suppressed_keys.remove(&key);
                            true
                        }
                        Event::Text(_) => !after_repeat,
                        _ => true,
                    }
                });
            }
        });
        if block {
            ctx.stop_dragging();
            // Labels track their own drag and won't see the consumed release.
            text_selection::LabelSelectionState::default().store(ctx);
            if handoff || !self.held.contains(&true) {
                ctx.request_repaint();
            }
        }
        block
    }
}

fn transcript_editor_id() -> Id {
    Id::new("transcript-editor")
}

struct Desk {
    gestures: GestureGate,
    profile: Profile,
    dictionary: dictionary::Editor,
    corrections: corrections::Review,
    path: Option<PathBuf>,
    page: Page,
    text: String,
    note: String,
    error: bool,
    save_warning: Option<String>,
    profile_dirty: bool,
    journal: Option<JournalDraft>,
    filter: String,
    mic: Option<Mic>,
    recording: Option<Arc<Vec<f32>>>,
    devices: Vec<String>,
    pending: Option<Receiver<Result<String>>>,
    recognize: fn(Input, &myvoice::Settings) -> Result<String>,
    manager: Option<GlobalHotKeyManager>,
    bound: Option<HotKey>,
    hot_events: Option<Receiver<GlobalHotKeyEvent>>,
    hot_down: bool,
    hot_recording: bool,
    smoke: bool,
    frame: u32,
    last_save: Option<Instant>,
}
impl Desk {
    fn new(ctx: &Context, smoke: bool) -> Self {
        skin(ctx);
        let mut d = Self {
            gestures: GestureGate::default(),
            profile: Profile::default(),
            dictionary: Default::default(),
            corrections: Default::default(),
            path: None,
            page: Page::Studio,
            text: String::new(),
            note: "Drop a recording here or use your microphone.".into(),
            error: false,
            save_warning: None,
            profile_dirty: false,
            journal: None,
            filter: String::new(),
            mic: None,
            recording: None,
            devices: Vec::new(),
            pending: None,
            recognize: transcribe,
            manager: None,
            bound: None,
            hot_events: None,
            hot_down: false,
            hot_recording: false,
            smoke,
            frame: 0,
            last_save: None,
        };
        if !smoke {
            if let Some(path) = Profile::path() {
                match Profile::load(&path) {
                    Ok(p) => {
                        d.profile = p;
                        d.path = Some(path)
                    }
                    Err(e) => {
                        d.save_warning =
                            Some(format!("Could not read profile. Saving disabled: {e}"));
                    }
                }
            } else {
                d.save_warning = Some("No profile directory. Saving disabled.".into());
            }
            let (tx, rx) = mpsc::channel();
            let wake = ctx.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |event| {
                let _ = tx.send(event);
                wake.request_repaint();
            }));
            d.hot_events = Some(rx);
            if !(cfg!(target_os = "linux")
                && (std::env::var_os("WAYLAND_DISPLAY").is_some()
                    || std::env::var_os("DISPLAY").is_none()))
            {
                d.manager = GlobalHotKeyManager::new().ok();
            }
            d.bind();
        }
        d
    }
    fn bind(&mut self) {
        let Some(m) = &self.manager else { return };
        if let Some(h) = self.bound.take() {
            let _ = m.unregister(h);
        }
        self.hot_down = false;
        let k = &self.profile.options.hotkey;
        if k == "Off" {
            return;
        }
        if SHORTCUTS.contains(&k.as_str()) {
            if let Ok(h) = k.parse::<HotKey>() {
                if m.register(h).is_ok() {
                    self.bound = Some(h);
                    return;
                }
            }
        }
        self.fail("Shortcut unavailable. Choose another in Settings.");
    }
    fn fail(&mut self, s: impl Into<String>) {
        self.error = true;
        self.note = s.into();
    }
    fn report(&mut self, s: impl Into<String>) {
        self.error = false;
        self.note = s.into();
    }
    fn persist(&mut self) {
        self.last_save = None;
        if let Some(p) = &self.path {
            self.save_warning =
                self.profile.save(p).err().map(|e| {
                    format!("Profile not saved. Previous history may remain on disk. {e}")
                });
            self.profile_dirty = self.save_warning.is_some();
        }
    }
    fn idle(&self) -> bool {
        self.mic.is_none()
            && self.pending.is_none()
            && self.journal.is_none()
            && self.recording.is_none()
    }
    fn import(&mut self, ctx: &Context, path: PathBuf) {
        // A drop on the close frame must not replace a just-completed job.
        if self.idle() && !ctx.input(|i| i.viewport().close_requested()) {
            self.start_job(ctx, move || Ok(Input::File(path)));
        }
    }
    fn start_job(&mut self, ctx: &Context, input: impl FnOnce() -> Result<Input> + Send + 'static) {
        self.page = Page::Studio;
        self.report("Transcribing locally. You can keep using other apps.");
        let options = self.profile.options.clone();
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        let recognize = self.recognize;
        match std::thread::Builder::new().spawn(move || {
            let _ = tx.send(input().and_then(|data| recognize(data, &options)));
            wake.request_repaint();
        }) {
            Ok(_) => self.pending = Some(rx),
            Err(e) => self.fail(format!("Could not start transcription: {e}")),
        }
    }
    fn toggle(&mut self, ctx: &Context, hot: bool) {
        if self.pending.is_some() || self.journal.is_some() || self.recording.is_some() {
            return;
        }
        if let Some(mic) = self.mic.take() {
            self.finish_recording(ctx, mic);
        } else {
            if let Err(e) = myvoice::format_text("", &self.profile.options) {
                self.fail(e.to_string());
                return;
            }
            self.page = Page::Studio;
            match Mic::begin(self.profile.options.microphone.as_deref()) {
                Ok(m) if m.interrupted() => self.finish_recording(ctx, m),
                Ok(m) => {
                    self.mic = Some(m);
                    self.hot_recording = hot;
                    self.report(
                        "Listening on this device. Stop to transcribe, or press Esc to discard.",
                    )
                }
                Err(e) => self.fail(format!("{e:#}")),
            }
        }
    }
    fn tick(&mut self, ctx: &Context) -> bool {
        if self
            .last_save
            .is_some_and(|t| t.elapsed() > Duration::from_millis(450))
        {
            self.persist();
        }
        while let Some(ev) = self.hot_events.as_ref().and_then(|rx| rx.try_recv().ok()) {
            if !self.bound.is_some_and(|h| h.id() == ev.id) {
                continue;
            }
            let down = ev.state == HotKeyState::Pressed;
            if down == self.hot_down {
                continue;
            }
            self.hot_down = down;
            let hold = self.profile.options.hold;
            let act = shortcut(hold, down, self.mic.is_some());
            if act == Action::Start || (act == Action::Stop && (!hold || self.hot_recording)) {
                self.toggle(ctx, true);
            }
        }
        if self.mic.as_ref().is_some_and(Mic::interrupted) {
            self.toggle(ctx, false);
        }
        if self.mic.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.discard();
        }
        let had_worker = self.pending.is_some();
        if let Some(result) = self.pending.as_ref().map(|r| r.try_recv()) {
            match result {
                Ok(Ok(s)) if self.recording.is_some() && s.trim().is_empty() => {
                    self.pending = None;
                    self.fail("Empty transcript. Check your language and dictionary in Settings.");
                }
                Ok(Ok(s)) => {
                    self.pending = None;
                    self.recording = None;
                    self.text = s;
                    self.corrections.reset(&self.text);
                    self.profile.record(&self.text);
                    if self.profile.options.remember {
                        self.profile_dirty = true;
                        self.persist();
                    }
                    if self.profile.options.copy {
                        ctx.copy_text(self.text.clone());
                        self.report("Copied. Paste in any app.");
                    } else {
                        self.report("Transcript ready. Edit, copy or export it below.");
                    }
                }
                Ok(Err(e)) => {
                    self.pending = None;
                    self.fail(format!("{e:#}"))
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.fail("Local transcription stopped unexpectedly.");
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        // A simultaneous drop can immediately start a different worker.
        let worker_finished = had_worker && self.pending.is_none();
        if worker_finished {
            // TextEdit stores a range and undo history independently of pointer
            // capture. Keep the draft's undo history only if it is still the draft.
            let id = transcript_editor_id();
            if self.error {
                if let Some(mut state) = TextEdit::load_state(ctx, id) {
                    state.cursor.set_char_range(None);
                    state.store(ctx, id);
                }
            } else {
                TextEdit::store_state(ctx, id, Default::default());
            }
        }
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.first().and_then(|x| x.path.clone()))
        {
            self.import(ctx, path);
        }
        if self.mic.is_some() || self.pending.is_some() || self.last_save.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        worker_finished
    }
    fn review_journal(&mut self, ui: &mut Ui) {
        let Some(draft) = self.journal.as_mut() else {
            return;
        };
        ui.heading("Journal entry");
        ui.label(small(
            "Review the Markdown below. The journal is separate from history.",
        ));
        let mut cancel = ui.input(|i| i.key_pressed(Key::Escape));
        let mut save = false;
        let mut selection = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Choose existing").clicked() {
                let file = rfd::FileDialog::new()
                    .add_filter("Markdown", &["md"])
                    .pick_file();
                selection = Some(draft.select(file, JournalMode::Append));
            }
            if ui.button("New file").clicked() {
                let file = rfd::FileDialog::new()
                    .add_filter("Markdown", &["md"])
                    .set_file_name("Journal.md")
                    .save_file();
                selection = Some(draft.select(file, JournalMode::Create));
            }
            let mode = draft.destination.as_ref().and_then(Destination::mode);
            save = ui
                .add_enabled(
                    mode.is_some(),
                    Button::new(if matches!(mode, Some(JournalMode::Create)) {
                        "Create journal"
                    } else {
                        "Append entry"
                    }),
                )
                .clicked();
            cancel |= ui.button("Cancel").clicked();
        });
        if let Some(destination) = &draft.destination {
            ui.add(Label::new(destination.path().display().to_string()).wrap());
        }
        ScrollArea::vertical()
            .id_salt("entry-review")
            .show(ui, |ui| {
                ui.add(
                    Label::new(T::new(&draft.preview).monospace())
                        .wrap()
                        .selectable(true),
                );
            });
        if cancel {
            self.journal = None;
            self.report("Journal preview closed.");
        } else if let Some(result) = selection {
            match result {
                Ok(()) => self.report("Review the destination and entry before saving."),
                Err(e) => self.fail(format!("Could not select journal: {e:#}")),
            }
        } else if save {
            if let Some(destination) = &mut draft.destination {
                match destination.confirm(&draft.preview) {
                    Ok(()) => {
                        self.journal = None;
                        self.report("Journal entry saved.");
                    }
                    Err(e) => self.fail(format!("{e:#}")),
                }
            }
        }
    }
    fn studio(&mut self, ui: &mut Ui) {
        if self.journal.is_some() {
            return self.review_journal(ui);
        }
        let ctx = ui.ctx().clone();
        let busy = self.pending.is_some();
        let meter = self.mic.as_ref().map(Mic::meter);
        let rec = meter.is_some();
        panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(samples) = self.recoverable() {
                return self.recovery_controls(ui, samples.len() / audio::RATE);
            }
            ui.horizontal(|ui| {
                let label = if let Some(m) = &meter {
                    let s = m.seconds;
                    let state = if m.paused { "Paused" } else { "Recording" };
                    format!("{state}   {:02}:{:02}", s / 60, s % 60)
                } else if busy {
                    "Transcribing…".into()
                } else {
                    "Ready to dictate".into()
                };
                ui.label(T::new(label).size(21.).strong());
                right(ui, |ui| {
                    if let Some(m) = &meter {
                        bars(ui, 156., (m.level.sqrt() * 1.5).min(1.), !m.paused)
                    } else if busy {
                        ui.spinner();
                    } else {
                        bars(ui, 156., 0., false)
                    }
                });
            });
            if meter.as_ref().is_some_and(|m| m.quiet) {
                ui.colored_label(RED, "No signal. Check mute and input level.");
            }
            ui.add_space(3.);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !busy,
                        button(
                            if rec {
                                "Stop & transcribe"
                            } else {
                                "Start recording"
                            },
                            if rec { RED } else { MINT },
                        ),
                    )
                    .clicked()
                {
                    self.toggle(&ctx, false);
                }
                if let Some(m) = &meter {
                    self.live_controls(ui, m.paused);
                } else if ui
                    .add_enabled(!busy, Button::new("Import audio").min_size(vec2(109., 40.)))
                    .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            "Audio",
                            &[
                                "wav", "mp3", "flac", "m4a", "aac", "ogg", "mp4", "aiff", "mkv",
                            ],
                        )
                        .add_filter("All files", &["*"])
                        .pick_file()
                    {
                        self.import(&ctx, path);
                    }
                }
                if self.bound.is_some() {
                    ui.label(small(format!(
                        "{} {}",
                        if self.profile.options.hold {
                            "Hold"
                        } else {
                            "Toggle"
                        },
                        self.profile.options.hotkey
                    )));
                }
            });
        });
        // The recording/import buttons above can change state during this frame.
        let idle = self.idle();
        ui.horizontal_wrapped(|ui| {
            if !idle {
                ui.disable();
            }
            ui.label(small("SPEECH"));
            let cfg = &mut self.profile.options;
            ComboBox::from_id_salt("language")
                .width(108.)
                .selected_text(if cfg.language == "auto" {
                    "Auto detect"
                } else {
                    &cfg.language
                })
                .show_ui(ui, |ui| {
                    if !idle {
                        ui.disable();
                    }
                    for (code, label) in [
                        ("auto", "Auto detect"),
                        ("en", "English"),
                        ("fr", "French"),
                        ("de", "German"),
                        ("es", "Spanish"),
                        ("it", "Italian"),
                        ("pt", "Portuguese"),
                        ("pl", "Polish"),
                        ("nl", "Dutch"),
                        ("ja", "Japanese"),
                        ("zh", "Chinese"),
                        ("hi", "Hindi"),
                        ("ar", "Arabic"),
                    ] {
                        ui.selectable_value(&mut cfg.language, code.into(), label);
                    }
                });
            ui.checkbox(&mut cfg.translate, "Translate to English");
            ui.checkbox(&mut cfg.paragraphs, "Paragraphs");
        });
        ui.horizontal(|ui| {
            ui.label(T::new("Transcript").size(18.).strong());
            ui.label(small(format!(
                "{} words",
                self.text.split_whitespace().count()
            )));
            right(ui, |ui| {
                ui.add_enabled_ui(!self.text.is_empty(), |ui| {
                    if ui.button("Copy").clicked() {
                        ctx.copy_text(self.text.clone());
                        self.report("Copied to the clipboard.");
                    }
                    if ui.button("Export").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("MyVoice.txt")
                            .save_file()
                        {
                            match std::fs::write(path, &self.text) {
                                Ok(_) => self.report("Transcript exported."),
                                Err(e) => self.fail(e.to_string()),
                            }
                        }
                    }
                    if ui
                        .add_enabled(idle && !self.text.trim().is_empty(), Button::new("Journal"))
                        .clicked()
                    {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default();
                        self.journal = Some(JournalDraft {
                            preview: myvoice::journal::entry(now.as_secs(), &self.text),
                            destination: None,
                        });
                        self.report("Choose a local Markdown file. Nothing has been written yet.");
                    }
                    if ui.add_enabled(idle, Button::new("Clear")).clicked() {
                        self.text.clear();
                        self.corrections.reset(&self.text);
                    }
                });
            });
        });
        self.corrections
            .show(ui, &self.text, &mut self.profile.options, idle);
        panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let h = ui.available_height().max(48.);
            ScrollArea::vertical().max_height(h).show(ui, |ui| {
                ui.set_min_height(h);
                let edit = ui.add_enabled(
                    idle,
                    TextEdit::multiline(&mut self.text)
                        .id(transcript_editor_id())
                        .interactive(idle)
                        .font(FontId::proportional(17.))
                        .desired_width(f32::INFINITY)
                        .desired_rows(7)
                        .hint_text("Your transcript will appear here.")
                        .frame(false),
                );
                if idle && edit.changed() {
                    self.corrections.edited();
                }
            });
        });
    }
    fn history(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading("Local history");
            right(ui, |ui| {
                if ui
                    .add_enabled(!self.profile.items.is_empty(), Button::new("Erase history"))
                    .clicked()
                {
                    self.profile.items.clear();
                    self.profile_dirty = true;
                    self.persist();
                }
            });
        });
        if !self.profile.options.remember {
            ui.label("History is off. Enable it in Settings to keep transcripts on this device.");
            return;
        }
        if self.profile.items.is_empty() {
            ui.label("No saved transcripts yet.");
            return;
        }
        ui.add(
            TextEdit::singleline(&mut self.filter)
                .hint_text("Find a phrase")
                .desired_width(f32::INFINITY),
        );
        let q = self.filter.to_lowercase();
        let mut open = None;
        ScrollArea::vertical().show(ui, |ui| {
            for (i, (stamp, text)) in self.profile.items.iter().enumerate() {
                if !text.to_lowercase().contains(&q) {
                    continue;
                }
                panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let secs = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs()
                        .saturating_sub(*stamp);
                    let when = if secs < 60 {
                        "Just now".into()
                    } else if secs < 3600 {
                        format!("{} min ago", secs / 60)
                    } else if secs < 86400 {
                        format!("{} h ago", secs / 3600)
                    } else {
                        format!("{} days ago", secs / 86400)
                    };
                    ui.horizontal(|ui| {
                        ui.label(small(format!(
                            "{when}   /   {} words",
                            text.split_whitespace().count()
                        )));
                        right(ui, |ui| {
                            if ui.button("Open").clicked() {
                                open = Some(i)
                            }
                            if ui.button("Copy").clicked() {
                                ui.ctx().copy_text(text.clone());
                            }
                        });
                    });
                    ui.add(Label::new(text.as_str()).truncate());
                });
            }
        });
        if let Some(i) = open {
            self.text = self.profile.items[i].1.clone();
            self.corrections.reset(&self.text);
            self.page = Page::Studio;
            self.report("Opened a copy. Edits will not change the saved transcript.");
        }
    }
    fn settings(&mut self, ui: &mut Ui) {
        let mut err = None;
        ScrollArea::vertical().show(ui, |ui| {
            let opt = &mut self.profile.options;
            ui.heading("Dictation");
            panel().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    use myvoice::styles::Style;
                    ui.label("Writing");
                    ui.selectable_value(&mut opt.style, Style::Plain, "Plain");
                    ui.selectable_value(&mut opt.style, Style::Clean, "Clean prose");
                    ui.selectable_value(&mut opt.style, Style::Checklist, "Checklist");
                    ui.checkbox(&mut opt.spoken_punctuation, "Spoken punctuation")
                        .on_hover_text(
                            "English only. Try saying comma, full stop or new paragraph.",
                        );
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Shortcut");
                    ComboBox::from_id_salt("shortcut")
                        .selected_text(&opt.hotkey)
                        .width(165.)
                        .show_ui(ui, |ui| {
                            for k in SHORTCUTS {
                                ui.selectable_value(&mut opt.hotkey, k.into(), k);
                            }
                        });
                    ui.checkbox(&mut opt.hold, "Push to talk");
                });
                if self.manager.is_none() {
                    ui.label(small(
                        "Use the Record button. Global shortcuts require macOS, Windows or X11.",
                    ));
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("Microphone");
                    ComboBox::from_id_salt("mic")
                        .width(230.)
                        .selected_text(opt.microphone.as_deref().unwrap_or("System default"))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut opt.microphone, None, "System default");
                            for n in &self.devices {
                                ui.selectable_value(&mut opt.microphone, Some(n.to_owned()), n);
                            }
                        });
                    if ui.button("List inputs").clicked() {
                        match audio::inputs() {
                            Ok(list) => self.devices = list,
                            Err(e) => err = Some(e.to_string()),
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Spoken language code");
                    ui.add(TextEdit::singleline(&mut opt.language).desired_width(70.));
                    ui.label(small("auto, en, fr, …"));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Whisper");
                    ui.label(small(
                        opt.model
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Base · multilingual".into()),
                    ));
                    if ui.button("Choose model").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Whisper GGML", &["bin"])
                            .pick_file()
                        {
                            opt.model = Some(p);
                        }
                    }
                    if opt.model.is_some() && ui.button("Reset").clicked() {
                        opt.model = None;
                    }
                });
            });
            ui.heading("Privacy");
            ui.checkbox(
                &mut opt.copy,
                "Copy completed transcripts to the system clipboard",
            );
            ui.checkbox(&mut opt.remember, "Keep transcript history on this device");
            ui.label(small(
                "History holds plain text, not audio. Turning it off erases saved entries.",
            ));
            self.dictionary.line_rules(ui, opt);
            ui.label(small("MyVoice  0.1.0    /    GPL-3.0    /    whisper.cpp"));
        });
        if let Some(msg) = err {
            self.fail(msg);
        }
    }
    fn render(&mut self, ctx: &Context) {
        let worker_finished = self.tick(ctx);
        let blocked = self.gestures.before_panels(ctx, worker_finished);
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing && self.pending.is_none() && self.last_save.is_some() {
            self.persist();
        }
        let prev = self.profile.options.clone();
        TopBottomPanel::top("top")
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    bars(ui, 32., 0., false);
                    ui.label(T::new("MyVoice").size(23.).strong());
                    right(ui, |ui| {
                        for (name, page) in [
                            ("Settings", Page::Settings),
                            ("Dictionary", Page::Dictionary),
                            ("History", Page::History),
                            ("Dictate", Page::Studio),
                        ] {
                            if ui
                                .add_enabled(
                                    self.idle()
                                        || (self.recoverable().is_some() && page != Page::History),
                                    Button::new(name)
                                        .selected(self.page == page)
                                        .corner_radius(8),
                                )
                                .clicked()
                            {
                                self.page = page;
                            }
                        }
                    });
                });
            });
        TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(24, 14)),
            )
            .show(ctx, |ui| {
                if let Some(warning) = &self.save_warning {
                    let (retry, discard) = ui
                        .horizontal(|ui| {
                            let retry = self.path.is_some() && ui.button("Retry save").clicked();
                            let discard =
                                self.idle() && ui.button("Close without saving").clicked();
                            ui.add(Label::new(T::new(warning).size(13.).color(RED)).wrap());
                            (retry, discard)
                        })
                        .inner;
                    if retry {
                        self.persist();
                        ctx.request_repaint();
                    } else if discard && !worker_finished {
                        // Neither the resulting close event nor on_exit should retry this write.
                        self.last_save = None;
                        self.profile_dirty = false;
                        // If close is canceled, a missing profile path still disables saving.
                        if self.path.is_some() {
                            self.save_warning = None;
                        }
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    } else if closing
                        && !worker_finished
                        && self.profile_dirty
                        && self.path.is_none()
                        && self.idle()
                    {
                        self.fail(
                            "Saving disabled. Choose “Close without saving” to discard changes.",
                        );
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(T::new("●  OFFLINE").size(12.).strong().color(MINT));
                    ui.label(T::new(&self.note).size(13.).color(if self.error {
                        RED
                    } else {
                        SOFT
                    }));
                });
            });
        CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(24, 4)))
            .show(ctx, |ui| match self.page {
                Page::Studio => self.studio(ui),
                Page::History => self.history(ui),
                Page::Dictionary => self.dictionary.show(ui, &mut self.profile.options),
                Page::Settings => self.settings(ui),
            });
        if blocked {
            // A cached button-down response can rearm label dragging during paint.
            text_selection::LabelSelectionState::default().store(ctx);
        }
        if prev != self.profile.options {
            self.profile_dirty = true;
            if self.page != Page::Studio
                && (prev.vocabulary != self.profile.options.vocabulary
                    || prev.rules != self.profile.options.rules)
            {
                self.corrections.dictionary_changed();
            }
            if prev.hotkey != self.profile.options.hotkey {
                self.bind();
            }
            if closing || prev.remember != self.profile.options.remember {
                self.persist();
            } else {
                self.last_save = Some(Instant::now());
                ctx.request_repaint();
            }
        }
        if closing {
            // Keep tick's result or error visible instead of replacing it with a recovery prompt.
            if !worker_finished || self.mic.is_some() {
                self.guard_recording_on_close(ctx);
            }
            if worker_finished || (self.profile_dirty && self.save_warning.is_some()) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        }
    }
}
impl eframe::App for Desk {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.render(ctx);
        if self.smoke {
            self.frame += 1;
            if self.frame >= 4 {
                println!("MyVoice window rendered");
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.last_save.is_some() {
            self.persist()
        }
    }
}
pub fn launch(smoke: bool) -> Result<()> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../packaging/icon.png"))?;
    let viewport = ViewportBuilder::default()
        .with_inner_size([780., 610.])
        .with_min_inner_size([590., 505.])
        .with_icon(icon);
    eframe::run_native(
        "MyVoice",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(Desk::new(&cc.egui_ctx, smoke)))),
    )
    .map_err(|e| anyhow::anyhow!("Window error: {e}"))
}
pub fn check() -> Result<()> {
    let ctx = Context::default();
    let mut d = Desk::new(&ctx, true);
    for size in [vec2(780., 610.), vec2(590., 505.)] {
        for page in [
            Page::Studio,
            Page::History,
            Page::Dictionary,
            Page::Settings,
        ] {
            d.page = page;
            let result = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    ..Default::default()
                },
                |c| d.render(c),
            );
            ensure!(!result.shapes.is_empty(), "No UI output");
        }
    }
    println!("MyVoice UI OK: Dictate, History, Dictionary, Settings at both window sizes");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    mod vocabulary;

    fn raw_input(events: Vec<Event>) -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 610.))),
            events,
            ..Default::default()
        }
    }

    pub(super) fn frame(ctx: &Context, desk: &mut Desk, events: Vec<Event>) -> FullOutput {
        ctx.run(raw_input(events), |c| desk.render(c))
    }

    fn close_input(events: Vec<Event>) -> RawInput {
        let mut input = raw_input(events);
        input
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .events
            .push(ViewportEvent::Close);
        input
    }

    fn request_close(ctx: &Context, desk: &mut Desk, events: Vec<Event>) -> FullOutput {
        ctx.run(close_input(events), |c| desk.render(c))
    }

    fn sent(output: &FullOutput, command: ViewportCommand) -> bool {
        output.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&command)
    }

    pub(super) fn label(output: &FullOutput, prefix: &str) -> Option<Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            Shape::Text(t) if t.galley.text().starts_with(prefix) => {
                let pos = t.pos + t.galley.size() * 0.5;
                shape.clip_rect.contains(pos).then_some(pos)
            }
            _ => None,
        })
    }

    fn pointer(pos: Pos2, pressed: bool) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]
    }

    pub(super) fn click(ctx: &Context, desk: &mut Desk, pos: Pos2) -> FullOutput {
        frame(ctx, desk, pointer(pos, true));
        frame(ctx, desk, pointer(pos, false))
    }

    #[test]
    fn profile_discard_cannot_close_over_a_live_or_recoverable_recording() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        let root = tempfile::tempdir().unwrap();
        desk.path = Some(root.path().join("profile.json"));
        desk.save_warning = Some("Profile not saved".into());
        desk.mic = Some(Mic::simulated(vec![0.25], None));
        let live = frame(&ctx, &mut desk, vec![]);
        assert!(label(&live, "Close without saving").is_none());
        let close = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&close, ViewportCommand::CancelClose));
        let recovered = frame(&ctx, &mut desk, vec![]);
        assert!(label(&recovered, "Retry save").is_some());
        assert!(label(&recovered, "Close without saving").is_none());
        assert_eq!(desk.recoverable().unwrap().as_slice(), &[0.25]);
        click(
            &ctx,
            &mut desk,
            label(&recovered, "Discard recording").unwrap(),
        );
        let idle = frame(&ctx, &mut desk, vec![]);
        assert!(label(&idle, "Close without saving").is_some());
    }

    #[test]
    fn pending_transcription_freezes_speech_and_transcript_edits() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "existing draft".into();
        let output = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&output, "existing draft").unwrap());
        let (_tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let output = frame(&ctx, &mut desk, vec![Event::Text("change".into())]);
        let kept_draft = desk.text == "existing draft";
        click(
            &ctx,
            &mut desk,
            label(&output, "Translate to English").unwrap(),
        );
        click(&ctx, &mut desk, label(&output, "Clear").unwrap());
        assert!(kept_draft, "the focused editor accepted input while busy");
        assert!(!desk.profile.options.translate);
        assert_eq!(desk.text, "existing draft");

        desk.pending = None;
        let output = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&output, "Clear").unwrap());
        assert!(desk.text.is_empty());
    }

    #[test]
    fn close_on_completion_ignores_clear_pressed_on_the_old_draft() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        assert!(!desk.profile.options.remember && !desk.profile.options.copy);
        desk.text = "Old draft".into();
        let out = frame(&ctx, &mut desk, vec![]);
        let clear = label(&out, "Clear").unwrap();
        frame(&ctx, &mut desk, pointer(clear, true));
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("New transcript".into())).unwrap();
        let out = request_close(&ctx, &mut desk, pointer(clear, false));
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        assert_eq!(desk.text, "New transcript");
        assert!(label(&out, "Transcript ready").is_some());
        let visible = frame(&ctx, &mut desk, vec![]);
        assert!(label(&visible, "New transcript").is_some());
        click(&ctx, &mut desk, label(&visible, "Clear").unwrap());
        assert!(desk.text.is_empty());
        let next = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&next, ViewportCommand::CancelClose));
    }

    fn key_input(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false, // egui derives repeats from the held keys at pass start.
            modifiers: Modifiers::NONE,
        }
    }

    fn focus_copy(ctx: &Context, desk: &mut Desk) -> Pos2 {
        for _ in 0..32 {
            let out = frame(
                ctx,
                desk,
                vec![key_input(Key::Tab, true), key_input(Key::Tab, false)],
            );
            let pos = label(&out, "Copy").unwrap();
            if ctx
                .memory(|m| m.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|r| r.rect.contains(pos) && r.sense.senses_click())
            {
                return pos;
            }
        }
        panic!("Copy was not reachable by Tab");
    }

    #[test]
    fn gesture_reengaging_command_cannot_replay_a_held_activation_key() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Draft".into();
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        frame(&ctx, &mut desk, vec![]);
        let pos = focus_copy(&ctx, &mut desk);
        let command_enter = || Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        let first = frame(&ctx, &mut desk, vec![command_enter()]);
        assert_eq!(
            first.platform_output.commands,
            [OutputCommand::CopyText("Draft".into())]
        );
        // Only the modifier went up; Enter has not been released.
        tx.send(Ok("Result".into())).unwrap();
        let out = request_close(&ctx, &mut desk, pointer(pos, true));
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        frame(&ctx, &mut desk, pointer(pos, false));
        let repeat = frame(&ctx, &mut desk, vec![command_enter()]);
        assert!(ctx.input(|i| i
            .raw
            .events
            .iter()
            .any(|ev| matches!(ev, Event::Key { repeat: true, .. }))));
        assert!(
            repeat.platform_output.commands.is_empty(),
            "modifier reactivated held Enter"
        );
        assert!(desk.note.starts_with("Transcript ready"));
        let fresh = frame(
            &ctx,
            &mut desk,
            vec![
                key_input(Key::Enter, false),
                command_enter(),
                key_input(Key::Enter, false),
            ],
        );
        assert_eq!(
            fresh.platform_output.commands,
            [OutputCommand::CopyText("Result".into())]
        );
    }

    fn check_mixed_activation(key: Key, release_first: bool, release_together: bool) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old draft".into();
        assert!(!desk.profile.options.copy);
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        frame(&ctx, &mut desk, vec![]);
        let pos = focus_copy(&ctx, &mut desk);
        frame(&ctx, &mut desk, pointer(pos, true));
        tx.send(Ok("Result".into())).unwrap();
        let done = request_close(&ctx, &mut desk, vec![key_input(key, true)]);
        assert!(sent(&done, ViewportCommand::CancelClose));
        assert!(!sent(&done, ViewportCommand::Close));
        assert!(done.platform_output.commands.is_empty());
        assert!(desk.note.starts_with("Transcript ready"));
        if release_first {
            let out = frame(&ctx, &mut desk, pointer(pos, false));
            assert!(out.platform_output.commands.is_empty());
            frame(&ctx, &mut desk, vec![]);
        }
        let mut events = if release_together {
            pointer(pos, false)
        } else {
            vec![]
        };
        events.push(key_input(key, true));
        if key == Key::Space {
            events.push(Event::Text(" ".into()));
        }
        let out = frame(&ctx, &mut desk, events);
        assert!(ctx.input(|i| i
            .raw
            .events
            .iter()
            .any(|ev| matches!(ev, Event::Key { repeat: true, .. }))));
        let replay = out
            .platform_output
            .commands
            .contains(&OutputCommand::CopyText("Result".into()));
        assert!(
            out.platform_output.commands.is_empty() && desk.note.starts_with("Transcript ready"),
            "held key replayed Copy: {replay}"
        );
        if !release_first && !release_together {
            frame(&ctx, &mut desk, pointer(pos, false));
        }
        frame(&ctx, &mut desk, vec![key_input(key, false)]);
        let fresh = frame(
            &ctx,
            &mut desk,
            vec![key_input(key, true), key_input(key, false)],
        );
        assert_eq!(
            fresh.platform_output.commands,
            [OutputCommand::CopyText("Result".into())]
        );
    }

    #[test]
    fn gesture_space_repeat_is_inert_while_the_mouse_is_held() {
        check_mixed_activation(Key::Space, false, false);
    }

    #[test]
    fn gesture_enter_repeat_is_inert_on_final_mouse_release() {
        check_mixed_activation(Key::Enter, false, true);
    }

    #[test]
    fn gesture_space_held_past_mouse_release_needs_a_fresh_press() {
        check_mixed_activation(Key::Space, true, false);
    }

    #[test]
    fn gesture_paste_is_inert_on_release_but_works_afterwards() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old draft".into();
        let first = frame(&ctx, &mut desk, vec![]);
        let pos = label(&first, "Old draft").unwrap();
        click(&ctx, &mut desk, pos);
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("Result".into())).unwrap();
        frame(&ctx, &mut desk, pointer(pos, true));
        let mut release = pointer(pos, false);
        release.push(Event::Paste("stale".into()));
        frame(&ctx, &mut desk, release);
        assert_eq!(desk.text, "Result");
        frame(&ctx, &mut desk, vec![Event::Paste("fresh".into())]);
        assert!(desk.text.contains("fresh"));
    }

    #[test]
    fn gesture_key_repeat_cannot_edit_a_new_transcript() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old draft".into();
        let first = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&first, "Old draft").unwrap());
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("Result".into())).unwrap();
        let space = || vec![key_input(Key::Space, true), Event::Text(" ".into())];
        frame(&ctx, &mut desk, space());
        frame(&ctx, &mut desk, vec![]);
        frame(&ctx, &mut desk, space());
        assert_eq!(desk.text, "Result");
        frame(&ctx, &mut desk, vec![key_input(Key::Space, false)]);
        frame(&ctx, &mut desk, space());
        assert_eq!(desk.text, "Result ");
        frame(&ctx, &mut desk, space());
        assert_eq!(desk.text, "Result  ");
    }

    fn check_independent_text(key: Key, modifiers: Modifiers, paired: Option<&str>) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Draft".into();
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let pending = frame(&ctx, &mut desk, vec![]);
        let copy = label(&pending, "Copy").unwrap();
        frame(&ctx, &mut desk, pointer(copy, true));
        let press = || {
            let mut events = vec![Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false, // Let egui derive repeat from the held key.
                modifiers,
            }];
            if let Some(text) = paired {
                events.push(Event::Text(text.into()));
            }
            events
        };
        tx.send(Ok("Result".into())).unwrap();
        frame(&ctx, &mut desk, press());
        frame(&ctx, &mut desk, pointer(copy, false));
        let ready = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&ready, "Result").unwrap());
        assert!(ctx.memory(|m| m.has_focus(transcript_editor_id())));
        assert_eq!(desk.text, "Result");

        // Keypad multiply can emit just Text. A modifier can also be released
        // between keystrokes without an intervening egui Key event.
        assert!(Key::from_name("*").is_none());
        let mut batch = press();
        batch.push(Event::Text("*".into()));
        let out = frame(&ctx, &mut desk, batch);
        assert!(
            ctx.input(|i| matches!(i.raw.events.first(), Some(Event::Key { repeat: true, .. })))
        );
        assert!(out.platform_output.commands.is_empty());
        assert_eq!(desk.text.matches('*').count(), 1, "fresh keypad input lost");
        assert_eq!(desk.text.replace('*', ""), "Result");
        frame(&ctx, &mut desk, vec![key_input(key, false)]);
    }

    #[test]
    fn gesture_independent_text_after_enter_repeat() {
        check_independent_text(Key::Enter, Modifiers::NONE, None);
    }

    #[test]
    fn gesture_independent_text_after_backspace_repeat() {
        check_independent_text(Key::Backspace, Modifiers::NONE, None);
    }

    #[test]
    fn gesture_independent_text_after_shortcut_repeat() {
        // Control alone on macOS, Control elsewhere, and Command on macOS.
        for modifiers in [
            Modifiers::CTRL,
            Modifiers {
                command: true,
                ..Modifiers::CTRL
            },
            Modifiers {
                mac_cmd: true,
                ..Modifiers::COMMAND
            },
        ] {
            check_independent_text(Key::A, modifiers, None);
        }
    }

    #[test]
    fn gesture_independent_text_after_printable_repeat_pair() {
        check_independent_text(Key::Space, Modifiers::NONE, Some(" "));
        // A non-Latin layout can fall back to the physical letter key.
        check_independent_text(Key::A, Modifiers::NONE, Some("ф"));
    }

    fn check_copy_across_close(success: bool, on_copy: bool, secondary: bool) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        assert!(!desk.profile.options.copy && !desk.profile.options.remember);
        desk.text = "Old draft".into();
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let pending = frame(&ctx, &mut desk, vec![]);
        let copy = label(&pending, "Copy").unwrap();
        let away = pos2(8., 8.);
        assert!(copy.distance(away) > 100.);
        let (result, expected, status) = if success {
            (
                Ok("New transcript".into()),
                "New transcript",
                "Transcript ready",
            )
        } else {
            (
                Err(anyhow::anyhow!("Decode failed")),
                "Old draft",
                "Decode failed",
            )
        };
        tx.send(result).unwrap();
        let out = request_close(
            &ctx,
            &mut desk,
            pointer(if on_copy { copy } else { away }, true),
        );
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        assert!(label(&out, status).is_some());
        assert_eq!(desk.text, expected);
        assert_eq!(desk.error, !success);
        let copy_count = |o: &FullOutput| {
            o.platform_output
                .commands
                .iter()
                .filter(|cmd| matches!(cmd, OutputCommand::CopyText(_)))
                .count()
        };
        assert_eq!(copy_count(&out), 0);
        let button = |button, pressed| Event::PointerButton {
            pos: away,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut input = vec![Event::PointerMoved(away)];
        if secondary {
            input.push(button(PointerButton::Secondary, true));
        }
        input.push(button(PointerButton::Primary, false));
        let released = frame(&ctx, &mut desk, input);
        let copies = copy_count(&released);
        let copied_current = released
            .platform_output
            .commands
            .contains(&OutputCommand::CopyText(expected.into()));
        let visible = frame(
            &ctx,
            &mut desk,
            if secondary {
                vec![button(PointerButton::Secondary, false)]
            } else {
                vec![]
            },
        );
        assert_eq!(desk.text, expected);
        assert_eq!(copy_count(&visible), 0);
        let status_survives = label(&visible, status).is_some() && desk.error != success;
        assert!(copies == 0 && status_survives, "unexpected copies={copies}, copied_current={copied_current}, status_survives={status_survives}, clipboard_status={}", label(&visible, "Copied to the clipboard.").is_some());
        let deliberate = click(&ctx, &mut desk, label(&visible, "Copy").unwrap());
        assert_eq!(copy_count(&deliberate), 1);
        assert!(deliberate
            .platform_output
            .commands
            .contains(&OutputCommand::CopyText(expected.into())));
    }

    #[test]
    fn close_chord_error_does_not_copy_the_draft() {
        check_copy_across_close(false, true, true);
    }

    #[test]
    fn close_chord_success_does_not_copy_the_result() {
        check_copy_across_close(true, true, true);
    }

    #[test]
    fn close_chord_release_without_secondary_is_inert() {
        for success in [false, true] {
            check_copy_across_close(success, true, false);
        }
    }

    #[test]
    fn close_chord_press_away_from_copy_is_inert() {
        for success in [false, true] {
            check_copy_across_close(success, false, true);
        }
    }

    fn check_editor_selection_handoff(close: bool, action: Event, failed: bool) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old text being selected before handoff".into();
        let first = frame(&ctx, &mut desk, vec![]);
        let start = label(&first, "Old text being selected").unwrap() - vec2(76., 0.);
        let end = start + vec2(46., 0.);
        let has_fragment = |out: &FullOutput, source: &str| {
            out.platform_output.commands.iter().any(|c| {
                matches!(c, OutputCommand::CopyText(t) if !t.is_empty() && t != source && source.contains(t))
            })
        };
        frame(&ctx, &mut desk, pointer(start, true));
        frame(&ctx, &mut desk, vec![Event::PointerMoved(end)]);
        let selected = frame(&ctx, &mut desk, vec![Event::Copy]);
        assert!(has_fragment(&selected, &desk.text));
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let replacement = if failed {
            tx.send(Err(anyhow::anyhow!("Recognition failed"))).unwrap();
            "Old text being selected before handoff"
        } else {
            let text = "Replacement text with a different meaning";
            tx.send(Ok(text.into())).unwrap();
            text
        };
        let done = if close {
            request_close(&ctx, &mut desk, pointer(end, false))
        } else {
            frame(&ctx, &mut desk, pointer(end, false))
        };
        assert_eq!(sent(&done, ViewportCommand::CancelClose), close);
        assert!(!sent(&done, ViewportCommand::Close));
        assert_eq!(desk.error, failed);
        assert_eq!(desk.text, replacement);
        frame(
            &ctx,
            &mut desk,
            vec![Event::PointerMoved(end + vec2(18., 0.))],
        );
        let output = frame(&ctx, &mut desk, vec![action]);
        let copied = has_fragment(&output, replacement);
        let changed = desk.text != replacement;
        assert!(
            !copied && !changed,
            "stale selection: copied={copied} changed={changed}"
        );
        assert!(!output
            .platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd, OutputCommand::CopyText(_))));
        frame(&ctx, &mut desk, pointer(start, true));
        frame(&ctx, &mut desk, vec![Event::PointerMoved(end)]);
        frame(&ctx, &mut desk, pointer(end, false));
        let fresh = frame(&ctx, &mut desk, vec![Event::Copy]);
        assert!(has_fragment(&fresh, replacement));
    }

    #[test]
    fn gesture_editor_drag_cannot_copy_from_the_replacement() {
        check_editor_selection_handoff(false, Event::Copy, false);
    }

    #[test]
    fn gesture_editor_drag_cannot_cut_the_replacement_after_canceled_close() {
        check_editor_selection_handoff(true, Event::Cut, false);
    }

    #[test]
    fn gesture_editor_drag_cannot_cut_the_draft_after_worker_error() {
        check_editor_selection_handoff(false, Event::Cut, true);
    }

    fn check_status_selection_at_handoff(close: bool) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        assert!(!desk.profile.options.copy);
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        desk.report("Transcribing locally. You can keep using other apps.");
        let pending = frame(&ctx, &mut desk, vec![]);
        let start = label(&pending, "Transcribing locally").unwrap() - vec2(70., 0.);
        frame(&ctx, &mut desk, pointer(start, true));
        assert!(text_selection::LabelSelectionState::load(&ctx).has_selection());
        tx.send(Ok("New transcript".into())).unwrap();
        let release = pointer(start, false);
        let done = if close {
            request_close(&ctx, &mut desk, release)
        } else {
            frame(&ctx, &mut desk, release)
        };
        assert_eq!(sent(&done, ViewportCommand::CancelClose), close);
        assert!(!sent(&done, ViewportCommand::Close));
        let end = label(&done, "Transcript ready").unwrap() + vec2(60., 0.);
        frame(&ctx, &mut desk, vec![Event::PointerMoved(end)]);
        let copied = frame(&ctx, &mut desk, vec![Event::Copy]);
        let copies = |out: &FullOutput| {
            out.platform_output
                .commands
                .iter()
                .filter(|c| matches!(c, OutputCommand::CopyText(_)))
                .count()
        };
        let copied_fragment = copied.platform_output.commands.iter().any(|cmd| {
            matches!(cmd, OutputCommand::CopyText(text) if !text.is_empty() && text != &desk.note && desk.note.contains(text))
        });
        assert_eq!(
            copies(&copied),
            0,
            "stale replacement status fragment: {copied_fragment}"
        );
        assert_eq!(desk.text, "New transcript");
        assert!(!text_selection::LabelSelectionState::load(&ctx).has_selection());
        // A deliberate new label drag must still be selectable and copyable.
        frame(&ctx, &mut desk, pointer(start, true));
        frame(&ctx, &mut desk, vec![Event::PointerMoved(end)]);
        frame(&ctx, &mut desk, pointer(end, false));
        let fresh = frame(&ctx, &mut desk, vec![Event::Copy]);
        assert_eq!(copies(&fresh), 1);
        assert!(fresh.platform_output.commands.iter().any(|cmd| {
            matches!(cmd, OutputCommand::CopyText(text) if !text.is_empty() && text != &desk.note && desk.note.contains(text))
        }));
    }

    #[test]
    fn gesture_status_drag_ends_on_worker_completion() {
        check_status_selection_at_handoff(false);
    }

    #[test]
    fn gesture_status_drag_ends_on_completion_during_close() {
        check_status_selection_at_handoff(true);
    }

    #[test]
    fn gesture_lost_before_completion_cannot_block_future_clicks() {
        for loss in [Event::PointerGone, Event::WindowFocused(false)] {
            let ctx = Context::default();
            let mut desk = Desk::new(&ctx, true);
            desk.text = "Old draft".into();
            let (tx, rx) = mpsc::channel();
            desk.pending = Some(rx);
            let pending = frame(&ctx, &mut desk, vec![]);
            let pos = label(&pending, "Copy").unwrap();
            frame(
                &ctx,
                &mut desk,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Extra1,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            // No corresponding release is delivered when capture is lost.
            frame(&ctx, &mut desk, vec![loss.clone()]);
            frame(&ctx, &mut desk, vec![Event::WindowFocused(true)]);
            tx.send(Ok("New transcript".into())).unwrap();
            let done = request_close(&ctx, &mut desk, vec![]);
            assert!(sent(&done, ViewportCommand::CancelClose));
            assert!(!sent(&done, ViewportCommand::Close));
            let visible = frame(&ctx, &mut desk, vec![]);
            let copied = click(&ctx, &mut desk, label(&visible, "Copy").unwrap());
            assert!(
                copied
                    .platform_output
                    .commands
                    .contains(&OutputCommand::CopyText("New transcript".into())),
                "lost input after {loss:?}"
            );
        }
    }

    #[test]
    fn gesture_started_on_the_draft_cannot_copy_an_ordinary_worker_result() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old draft".into();
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let pending = frame(&ctx, &mut desk, vec![]);
        let copy = label(&pending, "Copy").unwrap();
        frame(&ctx, &mut desk, pointer(copy, true));
        tx.send(Ok("New transcript".into())).unwrap();
        let done = frame(&ctx, &mut desk, pointer(copy, false));
        assert!(done.platform_output.commands.is_empty());
        assert!(desk.note.starts_with("Transcript ready"));
        assert_eq!(desk.text, "New transcript");
        let deliberate = click(&ctx, &mut desk, label(&done, "Copy").unwrap());
        assert!(deliberate
            .platform_output
            .commands
            .contains(&OutputCommand::CopyText("New transcript".into())));
    }

    #[test]
    fn close_chord_held_across_repaints_cannot_clear_the_result() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old draft".into();
        let initial = frame(&ctx, &mut desk, vec![]);
        let clear = label(&initial, "Clear").unwrap();
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("New transcript".into())).unwrap();
        let out = request_close(&ctx, &mut desk, pointer(clear, true));
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        for _ in 0..3 {
            frame(&ctx, &mut desk, vec![]);
        }
        let middle = |pressed| Event::PointerButton {
            pos: clear,
            button: PointerButton::Middle,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&ctx, &mut desk, vec![middle(true)]);
        frame(&ctx, &mut desk, pointer(clear, false));
        let visible = frame(&ctx, &mut desk, vec![middle(false)]);
        assert_eq!(desk.text, "New transcript");
        click(&ctx, &mut desk, label(&visible, "Clear").unwrap());
        assert!(desk.text.is_empty());
    }

    #[test]
    fn close_on_completion_ignores_copy_pressed_before_worker_error() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old draft".into();
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let out = frame(&ctx, &mut desk, vec![]);
        let copy = label(&out, "Copy").unwrap();
        frame(&ctx, &mut desk, pointer(copy, true));
        tx.send(Err(anyhow::anyhow!("Decode failed"))).unwrap();
        let out = request_close(&ctx, &mut desk, pointer(copy, false));
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        assert!(desk.error, "worker error replaced: {}", desk.note);
        assert!(!out
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, OutputCommand::CopyText(_))));
        let visible = frame(&ctx, &mut desk, vec![]);
        assert!(label(&visible, "Decode failed").is_some());
        assert_eq!(desk.text, "Old draft");
        let copied = click(&ctx, &mut desk, label(&visible, "Copy").unwrap());
        assert!(copied
            .platform_output
            .commands
            .contains(&OutputCommand::CopyText("Old draft".into())));
    }

    #[test]
    fn close_on_completion_ignores_paste_into_previously_focused_draft() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Old draft".into();
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Old draft").unwrap());
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("New transcript".into())).unwrap();
        let out = request_close(&ctx, &mut desk, vec![Event::Paste("stale".into())]);
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        assert_eq!(desk.text, "New transcript");
        let visible = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&visible, "New transcript").unwrap());
        frame(&ctx, &mut desk, vec![Event::Paste("fresh".into())]);
        assert!(desk.text.contains("fresh"));
    }

    #[test]
    fn close_on_completion_ignores_a_simultaneous_profile_discard() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.save_warning = Some("No profile directory. Saving disabled.".into());
        desk.profile.options.remember = true;
        let out = frame(&ctx, &mut desk, vec![]);
        let discard = label(&out, "Close without saving").unwrap();
        frame(&ctx, &mut desk, pointer(discard, true));

        // Releasing an old button press must not discard a newly arrived result.
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("New history".into())).unwrap();
        let out = request_close(&ctx, &mut desk, pointer(discard, false));
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        assert!(label(&out, "Transcript ready").is_some());
        assert_eq!(desk.profile.items[0].1, "New history");
        assert!(desk.profile_dirty);
        let next = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&next, ViewportCommand::CancelClose));
        let discard = label(&next, "Close without saving").unwrap();
        assert!(sent(
            &click(&ctx, &mut desk, discard),
            ViewportCommand::Close
        ));
    }

    fn drop_frame(ctx: &Context, desk: &mut Desk, mut input: RawInput) -> FullOutput {
        input.dropped_files.push(DroppedFile {
            path: Some("next.wav".into()),
            ..Default::default()
        });
        desk.recognize = |input, _| match input {
            Input::File(path) => Ok(path.display().to_string()),
            _ => panic!("expected a dropped file"),
        };
        ctx.run(input, |c| desk.render(c))
    }

    fn check_close_with_drop(result: Option<Result<String>>, status: &str, text: &str) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "draft".into();
        let failed = !matches!(result, Some(Ok(_)));
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        if let Some(result) = result {
            tx.send(result).unwrap();
        }
        drop(tx);

        let out = drop_frame(&ctx, &mut desk, close_input(vec![]));
        assert!(sent(&out, ViewportCommand::CancelClose));
        assert!(!sent(&out, ViewportCommand::Close));
        assert!(
            label(&out, status).is_some(),
            "status replaced: {}",
            desk.note
        );
        assert!(desk.pending.is_none());
        assert_eq!(desk.error, failed);
        assert_eq!(desk.text, text);
        let visible = frame(&ctx, &mut desk, vec![]);
        assert!(label(&visible, status).is_some());
        assert!(label(&visible, text).is_some());
        let next = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&next, ViewportCommand::CancelClose));
    }

    #[test]
    fn close_with_drop_keeps_queued_success() {
        check_close_with_drop(
            Some(Ok("Earlier words".into())),
            "Transcript ready",
            "Earlier words",
        );
    }

    #[test]
    fn close_with_drop_keeps_queued_failure() {
        check_close_with_drop(
            Some(Err(anyhow::anyhow!("Decode failed"))),
            "Decode failed",
            "draft",
        );
    }

    #[test]
    fn close_with_drop_keeps_worker_disconnect() {
        check_close_with_drop(None, "Local transcription stopped unexpectedly", "draft");
    }

    #[test]
    fn idle_drop_only_starts_a_job_without_close() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        let out = drop_frame(&ctx, &mut desk, close_input(vec![]));
        assert!(desk.pending.is_none());
        assert!(!sent(&out, ViewportCommand::CancelClose));

        drop_frame(&ctx, &mut desk, raw_input(vec![]));
        let result = desk
            .pending
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(result.unwrap(), "next.wav");
    }

    #[test]
    fn close_on_completion_keeps_the_transcript_until_a_second_close() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        assert!(!desk.profile.options.remember && !desk.profile.options.copy);
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("Last words of the recording".into())).unwrap();

        let first = request_close(&ctx, &mut desk, vec![]);
        assert!(desk.pending.is_none());
        assert_eq!(desk.text, "Last words of the recording");
        assert!(
            sent(&first, ViewportCommand::CancelClose),
            "close discarded a result received during the close frame"
        );
        assert!(!sent(&first, ViewportCommand::Close));
        let visible = frame(&ctx, &mut desk, vec![]);
        assert!(label(&visible, "Last words of the recording").is_some());
        let second = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&second, ViewportCommand::CancelClose));
    }

    #[test]
    fn close_on_failed_completion_keeps_the_error_and_recoverable_audio() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.recording = Some(Arc::new(vec![0.25]));
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Err(anyhow::anyhow!("Inference failed"))).unwrap();

        let first = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&first, ViewportCommand::CancelClose));
        assert!(!sent(&first, ViewportCommand::Close));
        let visible = frame(&ctx, &mut desk, vec![]);
        assert!(desk.error && label(&visible, "Inference failed").is_some());
        assert!(label(&visible, "Retry transcription").is_some());
        let second = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&second, ViewportCommand::CancelClose));
        assert_eq!(desk.recoverable().unwrap().as_slice(), &[0.25]);
    }

    #[test]
    fn unavailable_profile_only_blocks_close_while_transcribing() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.save_warning = Some("No profile directory. Saving disabled.".into());
        let (_tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let output = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&output, ViewportCommand::CancelClose));
        assert!(label(&output, "Close without saving").is_none());
        desk.pending = None;
        let output = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&output, ViewportCommand::CancelClose));
        assert!(label(&output, "Retry save").is_none());
    }

    fn lock_profile(path: &std::path::Path) -> std::fs::File {
        let lock = std::fs::File::options()
            .read(true)
            .write(true)
            .open(path.with_added_extension("lock"))
            .unwrap();
        lock.try_lock().unwrap();
        lock
    }

    fn edit_setting(ctx: &Context, desk: &mut Desk) {
        let output = frame(ctx, desk, vec![]);
        click(ctx, desk, label(&output, "Translate to English").unwrap());
        assert!(desk.profile.options.translate);
        assert!(desk.last_save.unwrap().elapsed() < Duration::from_millis(450));
    }

    fn check_changes_after_canceled_discard(remember: bool) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.save_warning = Some("Could not read profile. Saving disabled.".into());
        desk.profile.options.remember = remember;
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Paragraphs").unwrap());
        assert!(desk.profile_dirty);
        let out = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&out, ViewportCommand::CancelClose));
        let discard = label(&out, "Close without saving").unwrap();
        let out = click(&ctx, &mut desk, discard);
        assert!(sent(&out, ViewportCommand::Close));
        assert!(!desk.profile_dirty && desk.last_save.is_none());

        // A pending job cancels the close requested by the discard button.
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        let canceled = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&canceled, ViewportCommand::CancelClose));
        assert!(!sent(&canceled, ViewportCommand::Close));
        tx.send(Ok("Later transcript".into())).unwrap();
        frame(&ctx, &mut desk, vec![]);
        if remember {
            assert_eq!(desk.profile.items[0].1, "Later transcript");
        } else {
            edit_setting(&ctx, &mut desk);
            desk.last_save = Some(Instant::now() - Duration::from_secs(1));
            frame(&ctx, &mut desk, vec![]);
        }
        assert!(desk.profile_dirty && desk.last_save.is_none());
        let next = request_close(&ctx, &mut desk, vec![]);
        assert!(
            sent(&next, ViewportCommand::CancelClose),
            "remember: {remember}"
        );
        assert!(!sent(&next, ViewportCommand::Close));
        assert!(desk.path.is_none());
        assert!(label(&canceled, "Could not read profile").is_some());
        assert!(label(&next, "Could not read profile").is_some());
        assert!(label(&next, "Retry save").is_none());
        let discard = label(&next, "Close without saving").unwrap();
        assert!(sent(
            &click(&ctx, &mut desk, discard),
            ViewportCommand::Close
        ));
        let final_close = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&final_close, ViewportCommand::CancelClose));
    }

    #[test]
    fn unavailable_profile_protects_debounced_edit_after_canceled_discard() {
        check_changes_after_canceled_discard(false);
    }

    #[test]
    fn unavailable_profile_protects_history_after_canceled_discard() {
        check_changes_after_canceled_discard(true);
    }

    #[test]
    fn unavailable_profile_keeps_worker_error_on_close_before_discard() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.save_warning = Some("No profile directory. Saving disabled.".into());
        edit_setting(&ctx, &mut desk);
        desk.page = Page::Studio;
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Err(anyhow::anyhow!("Audio file could not be decoded")))
            .unwrap();
        let first = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&first, ViewportCommand::CancelClose));
        assert!(!sent(&first, ViewportCommand::Close));
        let visible = frame(&ctx, &mut desk, vec![]);
        assert!(label(&visible, "Audio file could not be decoded").is_some());
        assert!(label(&visible, "No profile directory").is_some());
        let second = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&second, ViewportCommand::CancelClose));
        assert!(label(&second, "Retry save").is_none());
        let discard = label(&second, "Close without saving").unwrap();
        assert!(sent(
            &click(&ctx, &mut desk, discard),
            ViewportCommand::Close
        ));
    }

    #[test]
    fn unavailable_profile_keeps_completion_then_requires_history_discard() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.save_warning = Some("Could not read profile. Saving disabled.".into());
        desk.profile.options.remember = true;
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("Last private words".into())).unwrap();
        let first = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&first, ViewportCommand::CancelClose));
        assert!(!sent(&first, ViewportCommand::Close));
        assert_eq!(desk.profile.items[0].1, "Last private words");
        let visible = frame(&ctx, &mut desk, vec![]);
        assert!(label(&visible, "Last private words").is_some());
        assert!(label(&visible, "Transcript ready").is_some());
        let second = request_close(&ctx, &mut desk, vec![]);
        assert!(sent(&second, ViewportCommand::CancelClose));
        assert!(label(&second, "Could not read profile").is_some());
        assert!(label(&second, "Retry save").is_none());
        let discard = label(&second, "Close without saving").unwrap();
        assert!(sent(
            &click(&ctx, &mut desk, discard),
            ViewportCommand::Close
        ));
        let final_close = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&final_close, ViewportCommand::CancelClose));
    }

    #[test]
    fn unavailable_profile_requires_discard_for_edited_settings() {
        for elapsed in [false, true] {
            let ctx = Context::default();
            let mut desk = Desk::new(&ctx, true);
            desk.save_warning = Some("No profile directory. Saving disabled.".into());
            edit_setting(&ctx, &mut desk);
            if elapsed {
                desk.last_save = Some(Instant::now() - Duration::from_secs(1));
                frame(&ctx, &mut desk, vec![]);
                assert!(desk.last_save.is_none());
            }
            let out = request_close(&ctx, &mut desk, vec![]);
            assert!(
                sent(&out, ViewportCommand::CancelClose),
                "edit lost, debounce expired: {elapsed}"
            );
            assert!(desk.profile.options.translate);
            assert!(label(&out, "Retry save").is_none());
            assert!(label(&out, "Saving disabled").is_some());
            let discard = label(&out, "Close without saving").unwrap();
            let out = click(&ctx, &mut desk, discard);
            assert!(sent(&out, ViewportCommand::Close));
            let out = request_close(&ctx, &mut desk, vec![]);
            assert!(!sent(&out, ViewportCommand::CancelClose));
            assert!(desk.path.is_none());
        }
    }

    #[test]
    fn unavailable_profile_preserves_unsaved_history_after_completion() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.save_warning = Some("Could not read profile. Saving disabled.".into());
        desk.profile.options.remember = true;
        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("Local transcript".into())).unwrap();
        frame(&ctx, &mut desk, vec![]);
        assert!(desk.pending.is_none());
        assert_eq!(desk.text, "Local transcript");
        let out = request_close(&ctx, &mut desk, vec![]);
        assert!(
            sent(&out, ViewportCommand::CancelClose),
            "unsaved history discarded"
        );
        assert!(label(&out, "Close without saving").is_some());
        assert!(label(&out, "Retry save").is_none());
        assert!(label(&out, "Local transcript").is_some());
        assert!(desk.path.is_none());
    }

    #[test]
    fn close_saves_the_last_edit_once_before_exit() {
        for same_frame in [false, true] {
            let ctx = Context::default();
            let mut desk = Desk::new(&ctx, true);
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("profile.json");
            desk.path = Some(path.clone());
            let events = if same_frame {
                let output = frame(&ctx, &mut desk, vec![]);
                let pos = label(&output, "Translate to English").unwrap();
                frame(&ctx, &mut desk, pointer(pos, true));
                pointer(pos, false)
            } else {
                edit_setting(&ctx, &mut desk);
                vec![]
            };
            let output = request_close(&ctx, &mut desk, events);
            assert!(!sent(&output, ViewportCommand::CancelClose));
            assert!(
                Profile::load(&path).unwrap().options.translate,
                "same frame: {same_frame}"
            );
            eframe::App::on_exit(&mut desk, None);
            assert_eq!(Profile::load(&path).unwrap().generation, 1);
        }
    }

    #[test]
    fn close_during_debounce_keeps_failed_write_visible_until_retry() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        desk.path = Some(path.clone());
        desk.profile.save(&path).unwrap();
        let lock = lock_profile(&path);
        edit_setting(&ctx, &mut desk);

        let output = request_close(&ctx, &mut desk, vec![]);
        assert!(
            sent(&output, ViewportCommand::CancelClose),
            "close accepted before reporting the locked profile"
        );
        assert!(label(&output, "Profile not saved").is_some());
        assert!(label(&output, "Close without saving").is_some());
        let retry = label(&output, "Retry save").unwrap();
        assert!(!Profile::load(&path).unwrap().options.translate);
        drop(lock);
        click(&ctx, &mut desk, retry);
        assert!(Profile::load(&path).unwrap().options.translate);
        let output = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&output, ViewportCommand::CancelClose));
        assert!(label(&output, "Profile not saved").is_none());
    }

    #[test]
    fn close_without_saving_discards_even_a_new_debounced_edit() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        desk.path = Some(path.clone());
        desk.profile.save(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        let lock = lock_profile(&path);
        desk.profile.options.hold = true;
        desk.persist();
        drop(lock);

        let output = request_close(&ctx, &mut desk, vec![]);
        assert!(
            sent(&output, ViewportCommand::CancelClose),
            "a previous failed save still needs a decision"
        );
        assert!(label(&output, "Retry save").is_some());
        edit_setting(&ctx, &mut desk);
        let output = frame(&ctx, &mut desk, vec![]);
        let discard = label(&output, "Close without saving").expect("explicit exit");
        let output = click(&ctx, &mut desk, discard);
        assert!(sent(&output, ViewportCommand::Close));
        assert!(!sent(&output, ViewportCommand::CancelClose));
        let output = request_close(&ctx, &mut desk, vec![]);
        assert!(!sent(&output, ViewportCommand::CancelClose));
        assert!(!sent(&output, ViewportCommand::Close));
        eframe::App::on_exit(&mut desk, None);
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn save_failure_survives_transcription_success_until_retry() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        desk.path = Some(path.clone());
        desk.profile.options.remember = true;
        desk.profile.save(&path).unwrap();
        let lock = lock_profile(&path);

        let (tx, rx) = mpsc::channel();
        desk.pending = Some(rx);
        tx.send(Ok("test transcript".into())).unwrap();
        let output = frame(&ctx, &mut desk, vec![]);
        assert_eq!(desk.text, "test transcript");
        assert!(Profile::load(&path).unwrap().items.is_empty());
        assert!(label(&output, "Profile not saved").is_some());
        desk.report("Copied.");
        let output = frame(&ctx, &mut desk, vec![]);
        assert!(label(&output, "Profile not saved").is_some());
        let retry = label(&output, "Retry save").unwrap();
        drop(lock);
        click(&ctx, &mut desk, retry);
        let output = frame(&ctx, &mut desk, vec![]);
        assert!(label(&output, "Profile not saved").is_none());
        assert_eq!(Profile::load(&path).unwrap().items[0].1, "test transcript");
    }

    fn journal_sandbox() -> tempfile::TempDir {
        // Resolve only the test harness's temporary root, never the chosen path.
        let root = std::env::temp_dir();
        #[cfg(unix)]
        let root = root.canonicalize().unwrap();
        tempfile::tempdir_in(root).unwrap()
    }

    fn changed_journal_after_selection(replace: bool) {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Private entry".into();
        let dir = journal_sandbox();
        let path = dir.path().join("journal.md");
        let prior = dir.path().join("original.md");
        std::fs::write(&path, "original").unwrap();
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Journal").unwrap());
        let draft = desk.journal.as_mut().unwrap();
        let preview = draft.preview.clone();
        draft
            .select(Some(path.clone()), JournalMode::Append)
            .unwrap();
        let out = frame(&ctx, &mut desk, vec![]);
        std::fs::rename(&path, &prior).unwrap();
        if replace {
            std::fs::write(&path, "replacement").unwrap();
        }
        click(&ctx, &mut desk, label(&out, "Append entry").unwrap());
        assert_eq!(std::fs::read_to_string(&prior).unwrap(), "original");
        if replace {
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "replacement");
        } else {
            assert!(!path.exists(), "Append recreated a missing journal");
        }
        assert!(desk.error);
        assert_eq!(desk.journal.as_ref().unwrap().preview, preview);
        assert_eq!(desk.text, "Private entry");
    }

    #[test]
    fn journal_rejects_replacement_after_selection() {
        changed_journal_after_selection(true);
    }

    #[test]
    fn journal_rejects_removal_after_selection() {
        changed_journal_after_selection(false);
    }

    #[test]
    fn journal_preview_survives_lock_failure_then_appends_exactly_once() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "My note: 树".into();
        let dir = journal_sandbox();
        let path = dir.path().join("book.md");
        std::fs::write(&path, "previous").unwrap();
        let lock = std::fs::File::options().write(true).open(&path).unwrap();
        lock.try_lock().unwrap();
        let out = frame(&ctx, &mut desk, vec![]);
        click(
            &ctx,
            &mut desk,
            label(&out, "Journal").expect("journal action"),
        );
        assert!(!desk.idle());
        let draft = desk.journal.as_mut().unwrap();
        let entry = draft.preview.clone();
        assert!(entry.contains("My note: 树") && entry.contains("UTC"));
        draft
            .select(Some(path.clone()), JournalMode::Append)
            .unwrap();
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Append entry").unwrap());
        assert!(desk.error && desk.journal.is_some());
        assert_eq!(desk.text, "My note: 树");
        drop(lock);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous");
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Append entry").unwrap());
        assert!(desk.idle() && !desk.error);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("previous{entry}")
        );
        assert_eq!(desk.text, "My note: 树");
    }

    #[test]
    fn journal_failed_pick_never_falls_back_to_previous_selection() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Private entry".into();
        let dir = journal_sandbox();
        let path = dir.path().join("journal.md");
        std::fs::write(&path, "original").unwrap();
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Journal").unwrap());
        let draft = desk.journal.as_mut().unwrap();
        let preview = draft.preview.clone();
        draft
            .select(Some(path.clone()), JournalMode::Append)
            .unwrap();
        let missing = dir.path().join("missing.md");
        assert!(draft
            .select(Some(missing.clone()), JournalMode::Append)
            .is_err());
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Append entry").unwrap());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
        assert!(!missing.exists());
        assert_eq!(desk.journal.as_ref().unwrap().preview, preview);
        assert_eq!(desk.text, "Private entry");
    }

    #[test]
    fn journal_cancelling_a_second_picker_clears_the_previous_destination() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Private entry".into();
        let dir = journal_sandbox();
        let path = dir.path().join("journal.md");
        std::fs::write(&path, "original").unwrap();
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Journal").unwrap());
        let draft = desk.journal.as_mut().unwrap();
        let preview = draft.preview.clone();
        draft
            .select(Some(path.clone()), JournalMode::Append)
            .unwrap();
        assert!(draft.destination.is_some());
        draft.select(None, JournalMode::Create).unwrap();
        assert!(draft.destination.is_none());
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Append entry").unwrap());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
        assert_eq!(desk.journal.as_ref().unwrap().preview, preview);
        assert_eq!(desk.text, "Private entry");
    }

    #[test]
    fn journal_cancel_never_creates_the_selected_file() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.text = "Private entry".into();
        let dir = journal_sandbox();
        let path = dir.path().join("journal.md");
        let out = frame(&ctx, &mut desk, vec![]);
        click(&ctx, &mut desk, label(&out, "Journal").unwrap());
        desk.journal
            .as_mut()
            .unwrap()
            .select(Some(path.clone()), JournalMode::Create)
            .unwrap();
        let out = frame(&ctx, &mut desk, vec![]);
        assert!(label(&out, "Create journal").is_some());
        assert!(!path.exists());
        click(&ctx, &mut desk, label(&out, "Cancel").unwrap());
        assert!(!path.exists());
        assert!(desk.idle());
        assert_eq!(desk.text, "Private entry");
    }

    #[test]
    fn desktop_writing_choices_are_opt_in() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.page = Page::Settings;
        let output = frame(&ctx, &mut desk, vec![]);
        let text = "um, do not pay 3.50 full stop new paragraph call Zoë";
        assert_eq!(
            myvoice::format_text(text, &desk.profile.options).unwrap(),
            text
        );
        click(
            &ctx,
            &mut desk,
            label(&output, "Clean prose").expect("style chooser"),
        );
        click(
            &ctx,
            &mut desk,
            label(&output, "Spoken punctuation").expect("command toggle"),
        );
        assert_eq!(
            myvoice::format_text(text, &desk.profile.options).unwrap(),
            "Do not pay 3.50.\n\nCall Zoë"
        );
    }

    #[test]
    fn invalid_dictionary_blocks_recording_before_device_selection() {
        let ctx = Context::default();
        let mut desk = Desk::new(&ctx, true);
        desk.profile.options.rules = "missing delimiter".into();
        desk.profile.options.microphone = Some("\0".into());
        desk.toggle(&ctx, true);
        assert!(
            desk.error && desk.note.contains("Dictionary line 1"),
            "{}",
            desk.note
        );
        assert!(desk.mic.is_none() && desk.pending.is_none());
    }
}
