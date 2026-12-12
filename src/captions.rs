//! Read only offsets and text. Engine JSON may also include private model paths.
use crate::{format_text, Settings};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{fmt::Write, str::FromStr};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    #[default]
    Text,
    Srt,
    Vtt,
    Json,
    Markdown,
}
impl FromStr for Format {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "txt" => Self::Text,
            "srt" => Self::Srt,
            "vtt" => Self::Vtt,
            "json" => Self::Json,
            "md" => Self::Markdown,
            _ => bail!("Use --format with one of: txt, srt, vtt, json, md"),
        })
    }
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Text => "txt",
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Json => "json",
            Self::Markdown => "md",
        }
    }
}
#[derive(Deserialize)]
struct Block {
    transcription: Vec<Raw>,
}
#[derive(Deserialize)]
struct Raw {
    offsets: Offsets,
    text: String,
}
#[derive(Deserialize)]
struct Offsets {
    from: u64,
    to: u64,
}
#[derive(Serialize)]
struct Cue {
    start_ms: u64,
    end_ms: u64,
    text: String,
}
#[derive(Default, Serialize)]
pub(crate) struct Timeline {
    segments: Vec<Cue>,
}

fn clock(ms: u64, decimal: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{decimal}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
impl Timeline {
    pub fn add(
        &mut self,
        raw: &str,
        start_ms: u64,
        end_ms: u64,
        settings: &Settings,
    ) -> Result<()> {
        let block: Block = serde_json::from_str(raw).context("Invalid Whisper segment data")?;
        for item in block.transcription {
            let text = format_text(&item.text, settings)?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if text.is_empty() {
                continue;
            }
            let absolute = |t| start_ms.checked_add(t).context("Timestamp overflow");
            let from = absolute(item.offsets.from)?;
            // A recognizer may pad its last frame. Never time a cue beyond actual audio.
            let to = absolute(item.offsets.to)?.min(end_ms);
            ensure!(
                from < to
                    && self
                        .segments
                        .last()
                        .is_none_or(|prev| prev.start_ms <= from),
                "Invalid segment timing at {from} ms"
            );
            self.segments.push(Cue {
                start_ms: from,
                end_ms: to,
                text,
            });
        }
        Ok(())
    }
    pub fn render(&self, format: Format) -> Result<String> {
        ensure!(
            !self.segments.is_empty(),
            "No speech recognized. Check your audio and language."
        );
        let mut out = match format {
            Format::Json => return Ok(serde_json::to_string_pretty(self)?),
            Format::Vtt => String::from("WEBVTT\n\n"),
            Format::Srt => String::new(),
            Format::Markdown => String::from("# Transcript\n\n"),
            Format::Text => bail!("Not a timed format"),
        };
        let sep = if format == Format::Srt { ',' } else { '.' };
        for (i, cue) in self.segments.iter().enumerate() {
            let from = clock(cue.start_ms, sep);
            let to = clock(cue.end_ms, sep);
            if format == Format::Markdown {
                writeln!(out, "**{from} – {to}**\n\n    {}\n", cue.text)?;
            } else {
                if format == Format::Srt {
                    writeln!(out, "{}", i + 1)?;
                }
                let safe = cue
                    .text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                writeln!(out, "{from} --> {to}\n{safe}\n")?;
            }
        }
        Ok(out.trim_end().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absolute_offsets_escaping_and_stable_json() {
        let raw = r#"{"transcription":[{"offsets":{"from":990,"to":1610},"text":" Zoë <i> & -->\n\nnext"}]}"#;
        let mut timeline = Timeline::default();
        for start in [0, 596050, 3600000] {
            timeline
                .add(raw, start, start + 1600, &Settings::default())
                .unwrap();
        }
        let vtt = timeline.render(Format::Vtt).unwrap();
        assert!(vtt.contains("00:09:57.040 --> 00:09:57.650"));
        assert!(vtt.contains("Zoë &lt;i&gt; &amp; --&gt; next"));
        let srt = timeline.render(Format::Srt).unwrap();
        assert!(srt.contains("3\n01:00:00,990 --> 01:00:01,600"));
        let json = timeline.render(Format::Json).unwrap();
        assert_eq!(json, timeline.render(Format::Json).unwrap());
        let data: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(data["segments"][1]["text"], "Zoë <i> & --> next");
    }
    #[test]
    fn malformed_or_reversed_times_are_rejected() {
        for raw in [
            "{}",
            r#"{"transcription":[{"offsets":{"from":500,"to":5},"text":"words"}]}"#,
        ] {
            assert!(Timeline::default()
                .add(raw, 0, 1000, &Settings::default())
                .is_err());
        }
    }
}
