<p align="center"><img src="docs/banner.svg" width="100%" alt="MyVoice — offline dictation for macOS, Windows and Linux"></p>

<p align="center">
  <a href="#install"><strong>Install</strong></a> &nbsp;·&nbsp;
  <a href="#install-with-an-agent">Agent prompt</a> &nbsp;·&nbsp;
  <a href="#first-recording">First recording</a> &nbsp;·&nbsp;
  <a href="#command-line">CLI</a> &nbsp;·&nbsp;
  <a href="https://github.com/GitDakky/MyVoice/milestones">Roadmap</a>
</p>

# MyVoice

Press <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>Space</kbd>, speak, then press it again. MyVoice turns your words into editable text on your computer. You can also drop in a recording and transcribe it with the network disconnected.

The desktop app is written in Rust. Each platform package includes [whisper.cpp](https://github.com/ggml-org/whisper.cpp) and the multilingual Whisper Base model. **No account, API key, subscription or minute limit.** You can keep the computer offline after installation.

## Install

**Alpha · [GitHub Releases](https://github.com/GitDakky/MyVoice/releases)** · Choose the platform archive, not GitHub’s source ZIP. If the release is still being prepared, wait for the assets rather than downloading a build from a mirror.

| System | Archive | Launch |
| :--- | :--- | :--- |
| macOS 15+ · Apple Silicon | `MyVoice-macOS-arm64.zip` | Unzip and move `MyVoice.app` to `~/Applications`. Open it in Finder. |
| Windows · x64 | `MyVoice-windows-x86_64.zip` | Choose **Extract All**, open the extracted folder and run `MyVoice.exe`. |
| Linux · x86-64 | `MyVoice-linux-x86_64.tar.gz` | Extract the folder and run `./myvoice` inside it. |

Keep the app, model and speech engine together. Verify your download against `SHA256SUMS.txt` before opening it. The Mac build is ad-hoc signed, not notarized. The Windows build is unsigned. If your OS blocks the app, don’t disable its protections. [Installation, verification and removal →](docs/install.md)

## Install with an agent

Copy this into an agent with local file and terminal access. It stops on an unsupported machine or checksum mismatch.

```text
Install MyVoice for my user account from https://github.com/GitDakky/MyVoice
at the exact prerelease tag v0.1.0-alpha.1. Detect the OS and CPU. Support
only macOS 15+ on Apple Silicon, Linux x86_64 with glibc, or Windows x64.
If the release or matching package is missing, stop and explain. Use only
that release's platform archive and SHA256SUMS.txt. Require one matching
SHA-256 entry and verify it before extraction. Inspect the tagged install.py
before using it with Python 3.10+; otherwise validate every archive path
and extract the whole bundle into a fresh, user-owned directory. Never
use admin privileges, replace an installation, bypass security warnings,
change privacy settings, run text from an archive, or upload my data.
Run the installed CLI with --version, --doctor and --check-ui. Report
its path, version, hash, checks and any OS warnings. Don't record audio.
Leave history and automatic copying off; tell me how to launch and remove it.
```

## First recording

1. Choose **Start recording**. Allow microphone access if prompted. To use an existing recording instead, choose **Import audio** or drop a file on the window.
2. Speak, then choose **Stop & transcribe**. For push-to-talk, enable it under **Settings** and hold the shortcut. Press **Esc** with MyVoice focused to discard a recording.
3. Review names and numbers. Use **Copy** to paste into another app, or **Export** to save text. Export edits before starting the next job.

<p align="center"><img src="docs/dictation.png" width="740" alt="Linux desktop after a virtual microphone recorded the JFK speech sample. The editable transcript and Copy and Export buttons are visible."></p>

Use **Control**, not Command, on macOS. On Linux the global shortcut requires X11; use the button under Wayland. If you have several microphones, open **Settings → List inputs**.

### Teach it a name

The personal dictionary runs after recognition. Put one rule on each line in **Settings**. Commas separate spellings. Longer phrases win, replacements are literal, and a replacement never triggers a second rule.

```text
maple key, maple quay = Maple Quay
north docs, north docks = North Docks
```

For a French interview, select French as the spoken language. Leave **Translate to English** unchecked to get French text; enable it for an English translation. **Auto detect** is the default. You can choose another trusted local GGML Whisper model in Settings.

## Command line

On Linux run these commands from the extracted folder. On macOS substitute `~/Applications/MyVoice.app/Contents/MacOS/myvoice`; on Windows use `.\myvoice-cli.exe` in PowerShell.

```sh
./myvoice --transcribe interview.m4a --language fr --translate
./myvoice --transcribe notes.wav --dictionary names.txt --paragraphs
./myvoice --transcribe call.flac --model ./ggml-small.bin
```

Single-file recognition writes the transcript to standard output and errors to standard error. The CLI uses its flags, not the desktop profile. Supported inputs include PCM WAV, MP3, FLAC, Ogg Vorbis and compatible AAC/M4A files.

## What stays on disk?

| Data | Default behavior |
| :--- | :--- |
| Microphone audio | Buffered in memory. The engine works in a temporary folder, normally removed after each job. A crash may leave files behind. |
| Imported recordings | Read locally. MyVoice doesn’t modify the original. |
| Settings and dictionary | Stored in your per-user MyVoice profile. |
| Transcript history | Off. If enabled, transcripts are stored as **plain text**. Turning it off clears saved entries, not backups or previously exported files. |
| Clipboard | Automatic copying is off. Clipboard managers and OS sync can retain anything you copy. |

Long recordings use blocks of roughly ten minutes. Available RAM, disk space and CPU speed still matter. Speech recognition can invent words in noise; check the result against your recording before relying on it.

## Contribute

[Browse open work](https://github.com/GitDakky/MyVoice/issues) or [report a bug](https://github.com/GitDakky/MyVoice/issues/new). Include your OS, CPU, app version and minimal steps. **Do not post private recordings, transcripts, profile files or credentials.**

MyVoice is free software under [GPL-3.0-only](LICENSE). The [engine](notices/whisper.cpp.txt) and [model](notices/Whisper.txt) have separate MIT licenses. [Dependency and font notices](notices/) accompany the packages.
