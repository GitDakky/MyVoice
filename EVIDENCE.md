# What the tests establish

MyVoice is alpha software. Check [CI runs](https://github.com/GitDakky/MyVoice/actions) and the notes on the [specific release](https://github.com/GitDakky/MyVoice/releases) for the evidence that applies to a build. A test described here is not itself a passing result.

| Layer | Reproduce | What it cannot tell you |
| --- | --- | --- |
| Rust | `cargo test --locked --all-targets` runs tests that do not require a model. It also renders each page offscreen at two window sizes. | Layout output does not prove accessible controls, working audio hardware or a visible window. |
| Journal | `cargo test --locked --lib --bin myvoice --test journal journal` checks selection, file and parent replacement, removal, lock retry, picker cancellation, Unicode paths and exclusive creation. | Use a private local directory. An open file can still be moved during a write on Unix. Journals are plain text. |
| Capture | [Recovery tests](docs/recovery.md#headless-verification) simulate interruption, pause and resume, export, and close with unsaved audio. The real-engine retry test uses a deliberately unusable model first. | Simulated packets do not test physical unplugging, sleep or a native file dialog. Recovery is not crash protection. |
| Dictionary | `cargo test --locked --test dictionary_files --test vocabulary --test corrections` checks validation, import, literal replacements and opt-in corrections. | Hints can appear in the local process list. A hint does not guarantee a spelling. |
| Automation | `cargo test --locked --test automation` checks protocol and file grants. With a release build and speech resources, run `python3 -B tests/automation_client.py -v` for a [separate client](docs/automation.md). | Linux requires `openat2`. Some CPU translators return `ENOSYS` even when the underlying kernel supports the call. The request is denied rather than opened with weaker checks. |
| Speech quality | See `benchmarks/README.md` in the source tree for fixture hashes, error rates, timing conditions and regression budgets. | The recorded Mac sample used a pre-integration build under load and one English speaker. It is not a multilingual or release performance baseline. |
| Real recognition | With the pinned engine, model and `build/reference.wav` in place, run `cargo test --locked --release -- --include-ignored`. The English speech fixture comes from the pinned engine source. | The phrase check is a regression test, not an accuracy benchmark. |
| macOS | `bash packaging/mac.sh` followed by `bash packaging/package.sh mac` checks the bundle, ad-hoc signature, engine, file recognition and window. | Not notarization or a physical microphone check. |
| Linux | The [isolated desktop recipe](BUILDING.md#isolated-desktop-test) uses Xvfb and a PulseAudio monitor. It checks the global shortcut, capture, inference, clipboard, editing safeguards during capture and microphone shutdown after cancellation with networking disabled. | Not Wayland or a physical microphone. |
| Windows | The portable x64 console and GUI can be exercised under Wine 10 on an isolated X11 desktop. The GitHub Actions Windows runner must create a real symlink for the journal test. | Wine can report success without creating a symlink. It does not validate native permissions, devices, SmartScreen or shortcuts. |
| Distribution | `python3 -B tests/release.py` verifies checksums, documentation, model digest, executable paths and offline installation of all three archives. Add `--require-source` in a Git checkout to compare the source ZIP with tracked files. | Installation checks do not run the other platforms' executables. A matching hash does not establish the identity of a publisher. |

## Test without sharing a recording

Run `--version`, `--doctor` and `--check-ui` on the CLI. The doctor checks whether bundled files exist; it does not execute the engine, test microphone access, or check model accuracy. Use a test recording for inference. `--smoke-ui` opens and closes a real window without loading the user profile or starting capture.

Real device coverage, signing, speech quality, safe insertion into other apps and optional assistant features have their own [acceptance checks](https://github.com/GitDakky/MyVoice/issues). Please keep recordings, screenshots of private apps and profile data out of public reports.
