# MyVoice file benchmarks

This measures the release **CLI**, not the desktop UI, a microphone, or time to first word. The [native Mac report](macos-arm64.json) uses one public English speech excerpt. It tests regressions on these inputs, not general recognition accuracy. No audio is included here.

## Reproduce offline

Use Python 3.10+ (standard library only), a cached Rust toolchain and dependencies, and the local resources described in [BUILDING.md](../BUILDING.md). For the Mac run:

- `build/mac/whisper-cli` — native engine, pinned source revision `4979e04f5dcaccb36057e059bbaed8a2f5288315`, CPU mode. Leave no engine beside the release executable.
- `models/ggml-base.bin` — multilingual Base, SHA-256 `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe`.
- `build/reference.wav` — the pinned revision's `samples/jfk.wav`, SHA-256 `59dfb9a4acb36fe2a2affc14bacbee2920ff435cb13cc314a08c13f66ba7860e`.

From the project root, with those files already in place:

```sh
CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=3 cargo build --release --offline --locked --bin myvoice
python3 -B -m unittest discover -s tests -p test_benchmarks.py -v
TMPDIR="$PWD/target" python3 -B benchmarks/run.py --runs 20 --long-runs 3 --output build/measurements.json
# Repeat on matched hardware, comparing to a reviewed report:
TMPDIR="$PWD/target" python3 -B benchmarks/run.py --baseline benchmarks/macos-arm64.json --output build/comparison.json
```

`--output` must be a new file; omit it for JSON on stdout. The runner checks the model and source digests, explicitly passes the measured model and language to `--transcribe`, and checks binary and model hashes again after the run. It checks each WAV against its original SHA-256 immediately before and after every trial, outside the timer. A mismatch stops the run without writing a report. Keep the files unchanged: these checks cannot detect a change that is reversed between checks.

The runner does not fetch files, record audio or read a desktop profile. Generated WAVs and captured output use temporary files. Reports contain hashes and metrics, not transcripts, filenames, usernames or hostnames. Only run trusted local builds on public or license-cleared nonpersonal fixtures.

## Native measurement conditions

The recorded run predates integration and the per-trial WAV checks. The CLI came from Git **tree** `bd1b19ea25a4da59032e76af9c5990188b3b2487` (a local source snapshot, not a release commit). Its executable SHA-256 was `b8ada920ed51253a9b0943f262dadfb30deb130aeb4c825171c62727500af42c`. The measurements below describe that executable, not the current build.

| Input | Trials | Worst WER | Worst CER | Mean RTF | p50 ms | p95 ms | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Clean | 20 | 0% | 0% | 0.73978 | 4,145.24 | 16,291.89 | 288.77 |
| Noisy | 20 | 0% | 0% | 0.33030 | 2,883.80 | 5,769.96 | 289.59 |
| Silence | 20 | — | — | 0.00145 | 13.72 | 23.59 | 8.45 |
| Long | 3 | 5.289% | 5.214% | 0.51322 | 201,137.22 | 559,926.38 | 517.67 |

Silence produced **0 false positives in 20 trials**. The long clip had up to 64 word edits and 238 character edits. A perfect match on these short clips does not imply the same accuracy on new speech.

The December 11, 2026 run used MyVoice 0.1.0 built with Rust 1.100.1 on an Apple M3 (8 CPU cores, 16 GiB), macOS 27.2.1 arm64, Python 3.15.3. The host was **under heavy concurrent load**, with a one-minute load average above 70 observed during the run. All trials contribute to the results, including latency outliers. This is a contention-affected sample, not an idle-machine speed claim. For performance decisions collect a fresh baseline and candidate on the same quiet machine; do not treat this sample as a portable speed target.

## Workload and scoring

- **clean**: 11 seconds, 16 kHz mono PCM16, explicit `en`. The fixed reference in `run.py` has 22 words and 83 normalized non-space characters.
- **noisy**: same speech, adding `int(Random(28).random() * 5201) - 2600` with one generator advanced once per sample, saturating to signed 16-bit. The resulting signal-to-added-noise power ratio is about 9.82 dB. This is synthetic uniform noise, not a real environment.
- **silence**: 11 seconds of zero samples. MyVoice skips inference for a silent block. This measures rejection and file handling, not engine inference latency. Only the exact no-speech diagnostic with exit 1 and empty stdout is interpreted as an empty recognition on error; other nonzero exits abort the run. Any nonblank output, even punctuation, on silence counts as a false positive. WER/CER are `null` because their denominators are zero. No speech on a speech case counts as deletions.
- **long**: 55 contiguous copies of the excerpt and reference (605 seconds), crossing the 600-second block boundary. This is a repetition and segmentation stress test, not a natural conversation.

Normalize both texts with Unicode NFKC and case folding. Keep letters, marks and numbers; treat all other characters as word boundaries. WER is unit-cost edit distance on word tokens divided by reference word count. CER is the corresponding ratio on Unicode code points after removing separators. Use CER preferentially for scripts without whitespace-delimited words; no language-specific segmentation is applied. Ratios can exceed 1. Report the worst WER and CER independently across trials, alongside their edit counts.

Each trial launches a fresh process. Monotonic wall time runs from immediately before spawn through exit, including startup, file conversion, model loading when needed, inference and cleanup. Hashing, fixture preparation and scoring are excluded. There is no cache flush or discarded trial. RTF is mean wall seconds divided by audio seconds. Latency p50/p95 use nearest rank (`ceil(p × n)` in ascending order), with raw milliseconds in run order. For three long trials p95 is the maximum, **not** a stable tail estimate.

Peak RSS is the maximum per-invocation `wait4` `ru_maxrss` (bytes on macOS, KiB on Linux) converted to MiB. This is the OS high-water mark for the CLI including waited-for child accounting on the tested Mac. It is **not** the sum of simultaneous app and engine memory, system memory pressure, GPU memory, or Python harness memory.

## Regression budgets

With `--baseline`, each case must meet all limits below. Use the same machine, operating conditions, OS version and toolchain for comparisons. The runner checks schema, OS family, architecture, model digest, ordered fixture identities, languages, audio/reference digests and trial counts. It records app and engine hashes but permits changes to those binaries.

| Metric | Maximum increase over baseline |
| --- | ---: |
| Worst WER | 2 percentage points |
| Worst CER | 1 percentage point |
| Mean RTF and p50 latency | 25% each |
| p95 latency | 35% |
| Peak RSS | 15% |
| Silence false positives | Zero allowed, even without a baseline |

Exit 0 means no applicable budget failed, 1 means a regression (see `regressions`), 2 means the run or comparison was invalid. Without `--baseline` only the silence gate applies; use that mode to collect a reference, not to claim a performance pass.

## Additional languages

`python3 -B benchmarks/run.py --manifest build/fixtures/cases.json` replaces the built-ins with a UTF-8 JSON array of speech cases. Add one row per recording and language. The example is a template, not evidence of a run:

```json
[
  {
    "wav": "fr-01.wav",
    "sha256": "<lowercase SHA-256 of this WAV>",
    "language": "fr",
    "reference": "<verified transcript in the spoken language>",
    "license": "<license and provenance for audio and transcript>",
    "cleared": false
  }
]
```

Set `cleared` to `true` only after verifying permission for the audio, transcript and intended use. The flag records your assertion; the runner cannot establish rights. Use nonempty mono PCM16 WAVs at 16 kHz, beneath the manifest directory, and a supported two- or three-letter lowercase language code. `--long-runs` applies above 600 seconds. Results use `local-1`, `local-2`, … in manifest order. Keep the manifest, attribution and source media local; review any report before sharing. Compare against a separately reviewed baseline for the same manifest.

The included measurements do not cover non-English speech, auto-detection, translation, live capture, other Mac hardware, Linux or Windows. The Linux runner path expects `build/linux/whisper-cli` and is unverified. The runner does not implement Windows resource accounting.
