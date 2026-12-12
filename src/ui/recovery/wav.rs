use anyhow::{bail, ensure, Context, Result};
use std::{
    io::{BufWriter, ErrorKind},
    path::Path,
};

/// Publish only a finalized, synced WAV. Never truncate the chosen destination,
/// even if another writer creates it while the dialog is open.
pub(super) fn export(path: &Path, samples: &[f32]) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav")),
        "Choose a new file with a .wav extension."
    );
    ensure!(!samples.is_empty(), "Nothing to export.");
    ensure!(
        samples.len() <= (u32::MAX as usize - 36) / 2,
        "Recording is too long for a single PCM WAV."
    );
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("No output folder")?)?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(BufWriter::new(tmp.as_file_mut()), spec)?;
    for &sample in samples {
        writer.write_sample((sample.clamp(-1., 1.) * 32767.) as i16)?;
    }
    writer.finalize()?;
    tmp.as_file().sync_all()?;
    if let Err(e) = tmp.persist_noclobber(path) {
        if e.error.kind() == ErrorKind::AlreadyExists {
            bail!("File already exists. Choose a new WAV name.");
        }
        return Err(e.error.into());
    }
    Ok(())
}
