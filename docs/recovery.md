# Recovering a microphone recording

**Pause** skips incoming audio and freezes the recorded duration. The microphone stays open; the system’s microphone indicator may stay on. **Resume** continues the same stream, without inserting silence. You can stop and transcribe while paused. **Discard** or **Esc** while recording (including paused) releases the take without transcribing it.

If input stops or transcription fails, look in **Dictate** for **Recording kept in memory**. The recording may be partial. Your previous transcript stays visible and available to copy or export. It is read-only until you resolve the recording. A profile save warning and **Retry save** are separate from audio recovery.

- **Retry transcription** uses the buffered audio, not a live microphone. You can change the model or spoken language code in **Settings**, or review spelling rules in **Dictionary**, then return to **Dictate**. A successful result replaces the editor text and releases the recording. Save important edits before retrying. Failed retries leave both intact.
- **Export WAV…** saves a separate, unencrypted, mono 16 kHz, 16-bit PCM file. Choose a *new* `.wav` name. Even if a dialog offers to replace a file, MyVoice won’t overwrite it. Cancel, failure and success all leave the take available. To finish after exporting, discard the in-memory take; the exported file remains.
- **Discard recording** releases the in-memory take without creating a file. **Esc** does not dismiss recovery. A shortcut, dropped file or new recording cannot replace it. A normal close request stops live capture and protects nonempty audio; retry or discard before closing. If you received no samples there is nothing to recover.

## What the app can detect

- A stream or conversion error stops collection. A gap of at least three seconds without nonempty callbacks also stops it, including while paused. The gap is checked on the next packet, on screen updates and at stop, so the first packet following a long sleep is not appended. This is a wall-clock heuristic, not a system sleep notification; a clock jump forward can trigger it.
- **No signal** after three seconds of near silence suggests checking mute or input level. Silence alone does not disconnect a device or end a take. Stopping a completely silent take offers recovery instead of running recognition automatically. Muted speech cannot be reconstructed.
- MyVoice does not reconnect or switch inputs during a take. A named input must match exactly one listed device. **System default** resolves on a new recording. Device names are not permanent identifiers; a driver or system-managed route can change the physical source without reporting a fault.

## Privacy and limits

The recovery buffer is not part of the profile or transcript history. It is not a crash backup: a forced quit, crash or restart can lose it. Inference needs a working copy in RAM and uses the existing engine’s temporary local files, normally removed after the job. Explicit WAV export stages the file in the destination folder before publishing it without replacement. A crash can leave temporary files behind. Discard is not secure erasure and does not remove past exports. Imported files are not copied into microphone recovery.

## Headless verification

With cached dependencies, run from the isolated source directory:

```sh
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=3
cargo test --release --offline --locked
cargo clippy --release --offline --locked --all-targets -- -D warnings
```

The microphone tests inject packets and errors without opening a device. Headless UI tests use synthetic events, a disabled profile or temporary directory, and no desktop automation. The discard test runs in an empty working/profile directory and checks it remains empty. Export tests exercise the writer without opening a native dialog.

With the local reference WAV, platform engine and base model available, this additional test runs a real failed transcription with an empty model, checks the original samples, then retries with the local base model:

```sh
cargo test --release --offline --locked --bin myvoice real_engine_failure_after_drain_then_retry -- --ignored
```

Physical unplug, hardware mute, system sleep, platform routing and native file dialogs still require platform-specific validation. The tests simulate these input conditions rather than changing system settings or recording audio.
