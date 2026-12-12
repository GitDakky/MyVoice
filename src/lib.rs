//! MyVoice: offline dictation, media conversion and local recognition.
pub mod captions;
pub mod corrections;
pub mod journal;
pub mod styles;
pub mod vocabulary;
use anyhow::{bail, ensure, Context, Result};
use captions::{Format, Timeline};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use symphonia::core::{audio::SampleBuffer, errors::Error, io::MediaSourceStream, probe::Hint};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub language: String,
    pub translate: bool,
    pub remember: bool,
    pub copy: bool,
    pub rules: String,
    #[serde(skip_serializing_if = "vocabulary::Vocabulary::is_empty")]
    pub vocabulary: vocabulary::Vocabulary,
    pub model: Option<PathBuf>,
    pub microphone: Option<String>,
    pub paragraphs: bool,
    pub style: styles::Style,
    pub spoken_punctuation: bool,
    pub hold: bool,
    pub hotkey: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            translate: false,
            remember: false,
            copy: false,
            rules: String::new(),
            vocabulary: Default::default(),
            model: None,
            microphone: None,
            paragraphs: false,
            style: styles::Style::Plain,
            spoken_punctuation: false,
            hold: false,
            hotkey: "Ctrl+Shift+Space".into(),
        }
    }
}

pub fn format_text(text: &str, settings: &Settings) -> Result<String> {
    vocabulary::render(text, settings)
}

fn shape(mut result: String, settings: &Settings) -> String {
    if settings.paragraphs {
        let mut s = String::new();
        let mut count = 0;
        for word in result.split_whitespace() {
            if !s.is_empty() {
                s.push_str(if count == 0 { "\n\n" } else { " " });
            }
            s.push_str(word);
            count += 1;
            if count >= 40 && word.ends_with(['.', '?', '!']) {
                count = 0;
            }
        }
        result = s;
    }
    styles::shape(&result, settings.style, settings.spoken_punctuation)
}

/// Accumulate weighted source frames over exactly one output interval. Phase is
/// retained between decoder packets, including at non-integral ratios (44.1 kHz).
#[derive(Default)]
pub struct Mixer {
    used: u32,
    sum: f64,
    rate: u32,
}
impl Mixer {
    pub fn push(
        &mut self,
        input: &[f32],
        channels: usize,
        rate: u32,
        out: &mut Vec<f32>,
    ) -> Result<()> {
        ensure!(
            channels > 0 && (1000..=768000).contains(&rate) && input.len().is_multiple_of(channels),
            "Invalid audio format"
        );
        ensure!(
            self.rate == 0 || self.rate == rate,
            "Audio sample rate changed mid-stream"
        );
        self.rate = rate;
        for frame in input.chunks_exact(channels) {
            let sample = (frame.iter().sum::<f32>() / channels as f32).clamp(-1., 1.);
            let mut left = 16000;
            while left > 0 {
                let take = (rate - self.used).min(left);
                self.sum += sample as f64 * take as f64;
                self.used += take;
                left -= take;
                if self.used == rate {
                    out.push((self.sum / rate as f64) as f32);
                    self.used = 0;
                    self.sum = 0.;
                }
            }
        }
        Ok(())
    }
}
pub fn resample(input: &[f32], channels: usize, rate: u32) -> Result<Vec<f32>> {
    let mut v = Vec::new();
    Mixer::default().push(input, channels, rate, &mut v)?;
    Ok(v)
}

fn decode(path: &Path, mut accept: impl FnMut(&mut Vec<f32>, bool) -> Result<()>) -> Result<()> {
    ensure!(path.is_file(), "Select a local audio file");
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|p| p.to_str()) {
        hint.with_extension(ext);
    }
    let source = MediaSourceStream::new(Box::new(fs::File::open(path)?), Default::default());
    let mut reader = symphonia::default::get_probe()
        .format(&hint, source, &Default::default(), &Default::default())
        .context("Unsupported media. Try WAV, MP3, FLAC, Ogg Vorbis or M4A/AAC")?
        .format;
    let (id, mut decoder) = reader
        .tracks()
        .iter()
        .find_map(|track| {
            symphonia::default::get_codecs()
                .make(&track.codec_params, &Default::default())
                .ok()
                .map(|d| (track.id, d))
        })
        .context("No supported audio track")?;
    let mut mixer = Mixer::default();
    let mut pcm = Vec::new();
    loop {
        let packet = match reader.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != id {
            continue;
        }
        let decoded = decoder.decode(&packet).context("Audio decoding failed")?;
        let spec = *decoded.spec();
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        mixer.push(buf.samples(), spec.channels.count(), spec.rate, &mut pcm)?;
        if pcm.len() >= BLOCK {
            accept(&mut pcm, false)?;
        }
    }
    if !pcm.is_empty() {
        accept(&mut pcm, true)?;
    }
    Ok(())
}

const BLOCK: usize = 16000 * 600;
/// A partial final block belongs to the next packet unless we're at EOF.
pub fn split_point(samples: &[f32], limit: usize, lookback: usize, at_end: bool) -> Option<usize> {
    if samples.is_empty() || limit == 0 {
        return None;
    }
    if samples.len() < limit || (samples.len() == limit && at_end) {
        return at_end.then_some(samples.len());
    }
    let start = limit.saturating_sub(lookback);
    Some(
        samples[start..limit]
            .as_chunks::<1600>()
            .0
            .iter()
            .enumerate()
            .min_by_key(|(_, a)| (a.iter().map(|x| x.abs()).sum::<f32>() * 1000.) as u64)
            .map(|(i, _)| start + i * 1600 + 800)
            .unwrap_or(limit),
    )
}
pub enum Input {
    File(PathBuf),
    Microphone(Vec<f32>),
}
pub fn resources() -> Result<(PathBuf, PathBuf)> {
    let exe = env::current_exe()?;
    let dir = exe.parent().context("Cannot locate MyVoice directory")?;
    let engine = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };
    let mut runtime = dir.join(engine);
    let mut model = if cfg!(target_os = "macos") && dir.ends_with("Contents/MacOS") {
        dir.join("../Resources/ggml-base.bin")
    } else {
        dir.join("ggml-base.bin")
    };
    // Fallback only for binaries directly inside this checkout's Cargo output.
    if !runtime.is_file()
        && matches!(
            dir.file_name().and_then(|s| s.to_str()),
            Some("debug" | "release")
        )
        && dir.parent().is_some_and(|p| p.ends_with("target"))
    {
        let root = dir
            .parent()
            .and_then(Path::parent)
            .context("No project root")?;
        let platform = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "mac"
        } else {
            "linux"
        };
        runtime = root.join("build").join(platform).join(engine);
        model = root.join("models/ggml-base.bin");
    }
    Ok((runtime, model))
}

pub fn transcribe(input: Input, cfg: &Settings) -> Result<String> {
    transcribe_as(input, cfg, Format::Text)
}
pub fn transcribe_as(input: Input, cfg: &Settings, format: Format) -> Result<String> {
    let (engine, model) = resources()?;
    recognize_as(input, cfg, engine, model, format)
}

pub fn transcribe_with(
    input: Input,
    cfg: &Settings,
    engine: PathBuf,
    default_model: PathBuf,
) -> Result<String> {
    recognize_as(input, cfg, engine, default_model, Format::Text)
}
fn recognize_as(
    input: Input,
    cfg: &Settings,
    engine: PathBuf,
    default_model: PathBuf,
    format: Format,
) -> Result<String> {
    // Fail before decoding a file or draining microphone samples for inference.
    format_text("", cfg)?;
    let prompt = cfg.vocabulary.prompt();
    let lang = cfg.language.trim().to_ascii_lowercase();
    ensure!(
        lang == "auto"
            || ((2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_lowercase())),
        "Use auto or a language code like en or fr"
    );
    let model = cfg.model.as_ref().unwrap_or(&default_model);
    ensure!(
        engine.is_file(),
        "Missing bundled whisper-cli. Extract the entire package."
    );
    ensure!(
        model.is_file(),
        "Missing model. Choose a local GGML Whisper model in Settings."
    );
    let model = if model.is_absolute() {
        model.clone()
    } else {
        env::current_dir()?.join(model)
    };
    let scratch = tempfile::Builder::new().prefix("myvoice-").tempdir()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o700))?;
    }
    let model = if cfg!(windows) && !model.as_os_str().is_ascii() {
        let local = scratch.path().join("model.bin");
        fs::copy(&model, &local)?;
        PathBuf::from("model.bin")
    } else {
        model
    };
    let mut results = Vec::new();
    let mut timeline = Timeline::default();
    let mut samples = 0_u64;
    let mut recognize = |pcm: &mut Vec<f32>, at_end: bool| -> Result<()> {
        while let Some(size) = split_point(pcm, BLOCK, 16000 * 4, at_end) {
            let start_ms = samples / 16;
            samples += size as u64;
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 16000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(scratch.path().join("voice.wav"), spec)?;
            let mut peak = 0f32;
            for f in pcm.drain(..size) {
                peak = peak.max(f.abs());
                writer.write_sample((f * 32767.) as i16)?;
            }
            writer.finalize()?;
            if peak < 0.0001 {
                continue;
            }
            let mut cmd = Command::new(&engine);
            cmd.current_dir(scratch.path())
                .args(["-m"])
                .arg(&model)
                .args([
                    "-f",
                    "voice.wav",
                    "-l",
                    &lang,
                    "-ng",
                    "-np",
                    "-of",
                    "result",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null());
            let path = if format == Format::Text {
                cmd.args(["-nt", "-otxt"]);
                scratch.path().join("result.txt")
            } else {
                cmd.args(["-oj", "-ml", "42", "-sow"]);
                scratch.path().join("result.json")
            };
            if cfg.translate {
                cmd.arg("-tr");
            }
            // The bundled engine has no file option for the prompt. Only
            // explicit, non-sensitive hints belong in its argument list.
            if !prompt.is_empty() {
                cmd.arg("--prompt").arg(&prompt);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let output = cmd
                .output()
                .context("Cannot start the local Whisper engine")?;

            if !output.status.success() || !path.is_file() {
                if !prompt.is_empty() {
                    bail!(
                        "Recognition failed ({}). Check the model, language and hints.",
                        output.status
                    );
                }
                bail!(
                    "Whisper failed ({}). Check the model and language. {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                        .chars()
                        .take(250)
                        .collect::<String>()
                );
            }
            let block = fs::read_to_string(&path)?;
            fs::remove_file(path)?;
            if format == Format::Text {
                results.extend(block.split_whitespace().map(str::to_string));
            } else {
                timeline.add(&block, start_ms, samples / 16, cfg)?;
            }
        }
        Ok(())
    };
    match input {
        Input::File(file) => decode(&file, recognize)?,
        Input::Microphone(mut pcm) => recognize(&mut pcm, true)?,
    };
    if format != Format::Text {
        return timeline.render(format);
    }
    ensure!(
        !results.is_empty(),
        "No speech recognized. Check your audio and language."
    );
    format_text(&results.join(" "), cfg)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub options: Settings,
    pub items: Vec<(u64, String)>,
    /// Last successfully loaded or saved revision. Legacy profiles start at zero.
    pub generation: u64,
}
impl Profile {
    pub fn path() -> Option<PathBuf> {
        directories::ProjectDirs::from("org", "MyVoice", "MyVoice")
            .map(|p| p.data_local_dir().join("profile.json"))
    }
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(data) => {
                let mut profile: Self = serde_json::from_slice(&data)?;
                if !profile.options.remember {
                    profile.items.clear();
                }
                Ok(profile)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn record(&mut self, text: &str) {
        if self.options.remember {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            self.items.insert(0, (stamp, text.into()));
        }
    }
    pub fn save(&mut self, path: &Path) -> Result<()> {
        if !self.options.remember {
            self.items.clear()
        }
        let parent = path.parent().context("No profile directory")?;
        fs::create_dir_all(parent)?;
        // Lock a stable sidecar: persist replaces the profile file itself.
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_added_extension("lock"))?;
        lock.try_lock()
            .context("Another window is saving. Try again.")?;
        ensure!(
            Self::load(path)?.generation == self.generation,
            "Profile changed in another window. Reopen MyVoice before making changes."
        );
        let previous = self.generation;
        self.generation = previous
            .checked_add(1)
            .context("Profile revision limit reached")?;
        if let Err(e) = self.write_profile(parent, path) {
            self.generation = previous;
            return Err(e);
        }
        Ok(())
    }
    fn write_profile(&self, parent: &Path, path: &Path) -> Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Ignore,
}
pub fn shortcut(hold: bool, pressed: bool, recording: bool) -> Action {
    match (hold, pressed, recording) {
        (_, true, false) => Action::Start,
        (true, false, true) | (false, true, true) => Action::Stop,
        _ => Action::Ignore,
    }
}
