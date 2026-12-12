use anyhow::{bail, Context, Result};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use myvoice::Mixer;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

pub const RATE: usize = 16_000;

pub struct Meter {
    pub paused: bool,
    pub quiet: bool,
    pub seconds: usize,
    pub level: f32,
}

#[derive(Default)]
struct Capture {
    samples: Vec<f32>,
    batch: Vec<f32>,
    mixer: Mixer,
    last_packet: Option<SystemTime>,
    last_signal: usize,
    paused: bool,
    level: f32,
    error: Option<String>,
}

impl Capture {
    // Check at poll, callback and stop: a resumed stream can beat the first
    // UI frame after sleep. Wall time includes sleep on systems where Instant
    // does not. A clock jump forward also stops capture conservatively.
    fn check_gap(&mut self, now: SystemTime) {
        if self.last_packet.is_some_and(|last| {
            now.duration_since(last).unwrap_or_default() >= Duration::from_secs(3)
        }) {
            self.error.get_or_insert_with(|| {
                "No audio packets for 3 seconds. Check the device after sleep or disconnect.".into()
            });
        }
    }

    fn push<T: SizedSample>(&mut self, data: &[T], channels: usize, rate: u32)
    where
        f32: FromSample<T>,
    {
        if data.is_empty() {
            return;
        }
        let now = SystemTime::now();
        self.check_gap(now);
        self.last_packet = Some(now);
        // Keep the same stream open. Never convert or mix paused callbacks,
        // and never let late packets resume an interrupted recording.
        if self.paused || self.error.is_some() {
            return;
        }
        self.batch.clear();
        self.batch.extend(data.iter().map(|&x| f32::from_sample(x)));
        if self.batch.iter().any(|x| !x.is_finite()) {
            self.error = Some("Invalid microphone sample.".into());
            return;
        }
        let peak = self
            .batch
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0f32, f32::max);
        self.level = peak.max(self.level * 0.88);
        let start = self.samples.len();
        if let Err(e) = self
            .mixer
            .push(&self.batch, channels, rate, &mut self.samples)
        {
            self.error = Some(e.to_string());
        } else if let Some(index) = self.samples[start..]
            .iter()
            .rposition(|x| x.abs() >= 0.0001)
        {
            // Same silence threshold as the recognition path.
            self.last_signal = start + index + 1;
        }
    }
}
type Buffer = Arc<Mutex<Capture>>;
pub struct Recording {
    pub samples: Vec<f32>,
    pub interruption: Option<String>,
}
pub struct Mic {
    stream: Option<Stream>,
    buffer: Buffer,
}

pub fn inputs() -> Result<Vec<String>> {
    Ok(cpal::default_host()
        .input_devices()?
        .filter_map(|d| d.name().ok())
        .collect())
}
fn stream<T: SizedSample>(
    device: &cpal::Device,
    config: &StreamConfig,
    buf: Buffer,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let err = buf.clone();
    let rate = config.sample_rate.0;
    let channels = config.channels as usize;

    Ok(device.build_input_stream(
        config,
        move |data: &[T], _| {
            if let Ok(mut b) = buf.lock() {
                b.push(data, channels, rate);
            }
        },
        move |e| {
            if let Ok(mut b) = err.lock() {
                b.error.get_or_insert_with(|| e.to_string());
            }
        },
        None,
    )?)
}
fn selected_device<T>(inputs: impl Iterator<Item = (String, T)>, name: &str) -> Result<T> {
    let mut matches = inputs.filter(|(label, _)| label == name);
    let (_, device) = matches
        .next()
        .context("Selected microphone not connected. Check the input in Settings.")?;
    if matches.next().is_some() {
        bail!("More than one microphone has this name. Choose a unique input in Settings.");
    }
    Ok(device)
}

impl Mic {
    pub fn begin(name: Option<&str>) -> Result<Self> {
        let host = cpal::default_host();
        let device = match name {
            Some(n) => selected_device(
                host.input_devices()?
                    .filter_map(|d| d.name().ok().map(|label| (label, d))),
                n,
            )?,
            None => host
                .default_input_device()
                .context("No default microphone. Connect one or import audio.")?,
        };
        let config = device
            .default_input_config()
            .context("Cannot access microphone. Check system privacy permissions.")?;
        let mut mic = Self {
            stream: None,
            buffer: Buffer::default(),
        };
        let cfg = config.config();
        macro_rules! build {($($format:ident => $t:ty),*)=>{match config.sample_format(){
            $(SampleFormat::$format=>stream::<$t>(&device,&cfg,mic.buffer.clone()),)*
            f=>bail!("Unsupported microphone sample type: {f}")
        }}}
        let built = build!(F32=>f32,F64=>f64,I8=>i8,I16=>i16,I32=>i32,I64=>i64,U8=>u8,U16=>u16,U32=>u32,U64=>u64);
        let started = built.and_then(|stream| {
            let result = stream.play();
            mic.stream = Some(stream);
            result.context("Microphone unavailable. Check privacy permissions.")
        });
        mic.after_start(started)
    }
    fn after_start(self, started: Result<()>) -> Result<Self> {
        // Some backends deliver input before build/play returns.
        let mut b = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = started {
            b.error.get_or_insert_with(|| format!("{e:#}"));
            if b.samples.is_empty() {
                return Err(e);
            }
        }
        b.last_packet.get_or_insert_with(SystemTime::now);
        drop(b);
        Ok(self)
    }
    pub fn meter(&self) -> Meter {
        let b = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        Meter {
            paused: b.paused,
            quiet: !b.paused && b.samples.len() - b.last_signal >= 3 * RATE,
            seconds: b.samples.len() / RATE,
            level: b.level,
        }
    }
    pub fn set_paused(&self, paused: bool) {
        if let Ok(mut b) = self.buffer.lock() {
            b.paused = paused;
            b.level = 0.;
        }
    }
    pub fn interrupted(&self) -> bool {
        let Ok(mut b) = self.buffer.lock() else {
            return true;
        };
        b.check_gap(SystemTime::now());
        b.error.is_some()
    }
    fn stop_stream(&mut self) {
        if let Some(stream) = self.stream.take() {
            self.set_paused(true);
            // Do not hold the callback mutex across driver calls or teardown.
            let _ = stream.pause();
        }
    }

    pub fn finish(mut self) -> Result<Recording> {
        let stop = SystemTime::now();
        self.stop_stream();
        let mut b = self.buffer.lock().unwrap_or_else(|poison| {
            let mut b = poison.into_inner();
            b.error = Some("Audio stream stopped".into());
            b
        });
        b.check_gap(stop);
        if b.samples.is_empty() {
            bail!(
                "No microphone audio. {}",
                b.error
                    .as_deref()
                    .unwrap_or("Check the input device and permissions.")
            );
        }
        if b.last_signal == 0 {
            b.error
                .get_or_insert_with(|| "No signal. Check mute and input level.".into());
        }
        Ok(Recording {
            samples: std::mem::take(&mut b.samples),
            interruption: b.error.take(),
        })
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop_stream();
        // A backend may outlive its stream handle. Release both audio vectors
        // even if a callback still owns a reference, and leave the gate shut.
        *self.buffer.lock().unwrap_or_else(|e| e.into_inner()) = Capture {
            paused: true,
            ..Capture::default()
        };
    }
}

#[cfg(test)]
mod tests;
