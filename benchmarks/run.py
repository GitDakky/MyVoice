"""Measure the local MyVoice release CLI. See benchmarks/README.md."""

import argparse
import hashlib
import json
import math
import os
import platform
import random
import re
import statistics
import struct
import sys
import tempfile
import time
import unicodedata
import wave
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "target/release/myvoice"
MODEL = ROOT / "models/ggml-base.bin"
MODEL_SHA256 = "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"
SOURCE = ROOT / "build/reference.wav"
SOURCE_SHA256 = "59dfb9a4acb36fe2a2affc14bacbee2920ff435cb13cc314a08c13f66ba7860e"
REFERENCE = ("And so, my fellow Americans, ask not what your country can do for you. "
             "Ask what you can do for your country.")


@dataclass(frozen=True)
class Case:
    name: str
    audio: Path
    language: str
    reference: str
    audio_sha256: str


def sha256(path, expected=None):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    value = digest.hexdigest()
    if expected is not None and value != expected:
        raise ValueError("Input SHA-256 mismatch")
    return value


def duration(path):
    with wave.open(str(path)) as wav:
        frames = wav.getnframes()
        if not frames or wav.getparams()[:3] != (1, 2, 16000):
            raise ValueError("Expected nonempty mono PCM16 WAV at 16 kHz")
        wav.setpos(frames - 1)
        if len(wav.readframes(1)) != 2:
            raise ValueError("Truncated WAV")
        return frames / wav.getframerate()


def standard_cases(source, folder, expected_sha256=None):
    source_hash = sha256(source, expected_sha256)
    with wave.open(str(source)) as wav:
        pcm = wav.readframes(wav.getnframes())

    def derived(name, data, reference, copies=1):
        path = folder / (name + ".wav")
        with wave.open(str(path), "wb") as out:
            out.setparams((1, 2, 16000, 0, "NONE", ""))
            for _ in range(copies):
                out.writeframesraw(data)
        return Case(name, path, "en", " ".join([reference] * copies), sha256(path))

    rng = random.Random(28)
    noisy = bytearray(len(pcm))
    for i, (sample,) in enumerate(struct.iter_unpack("<h", pcm)):
        mixed = sample + int(rng.random() * 5201) - 2600
        struct.pack_into("<h", noisy, i * 2, max(-32768, min(32767, mixed)))
    return [
        Case("clean", source, "en", REFERENCE, source_hash),
        derived("noisy", noisy, REFERENCE),
        derived("silence", bytes(len(pcm)), ""),
        derived("long", pcm, REFERENCE, copies=55),  # cross the 600 s block boundary
    ]


def load_manifest(path):
    rows = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(rows, list) or not rows:
        raise ValueError("Expected a nonempty list of speech fixtures")
    cases = []
    base = path.resolve().parent
    for index, row in enumerate(rows, 1):
        fields = ("wav", "sha256", "language", "reference", "license")
        if (not isinstance(row, dict) or row.get("cleared") is not True or
                not all(isinstance(row.get(k), str) and row[k].strip() for k in fields)):
            raise ValueError(f"Incomplete or uncleared fixture {index}")
        if not re.fullmatch("[a-z]{2,3}", row["language"]) or not words(row["reference"]):
            raise ValueError(f"Invalid language or reference for fixture {index}")
        rel = Path(row["wav"])
        if rel.is_absolute() or ".." in rel.parts or rel.suffix.lower() != ".wav":
            raise ValueError(f"Expected a relative WAV path for fixture {index}")
        audio = (base / rel).resolve()
        if not audio.is_relative_to(base) or not audio.is_file():
            raise ValueError(f"Expected a local WAV for fixture {index}")
        audio_hash = sha256(audio, row["sha256"])
        duration(audio)
        cases.append(Case(f"local-{index}", audio, row["language"], row["reference"], audio_hash))
    return cases


def distance(a, b):
    """Unit-cost Levenshtein distance, keeping only one previous row."""
    # Trim matching ends before the quadratic work on long recordings.
    start = 0
    while start < min(len(a), len(b)) and a[start] == b[start]:
        start += 1
    i, j = len(a), len(b)
    while min(i, j) > start and a[i - 1] == b[j - 1]:
        i -= 1
        j -= 1
    a, b = a[start:i], b[start:j]
    if len(a) < len(b):
        a, b = b, a
    row = list(range(len(b) + 1))
    for i, left in enumerate(a, 1):
        prev, row = row, [i]
        for j, right in enumerate(b, 1):
            row.append(min(prev[j] + 1, row[-1] + 1, prev[j - 1] + (left != right)))
    return row[-1]


def words(text):
    text = unicodedata.normalize("NFKC", text).casefold()
    return "".join(c if unicodedata.category(c)[0] in "LMN" else " " for c in text).split()


def score(reference, transcript):
    expected, actual = words(reference), words(transcript)
    chars = "".join(expected)
    word_edits = distance(expected, actual)
    char_edits = distance(chars, "".join(actual))
    return {
        "reference_words": len(expected), "word_edits": word_edits,
        "reference_chars": len(chars), "char_edits": char_edits,
        "wer": word_edits / len(expected) if expected else None,
        "cer": char_edits / len(chars) if chars else None,
        "false_positive": not expected and bool(transcript.strip()),
    }


def summarize(samples, seconds):
    times = sorted(s["latency_ms"] for s in samples)
    n = len(times)
    stats = {
        "runs": n, "audio_seconds": seconds,
        "latency_p50_ms": times[math.ceil(0.50 * n) - 1],
        "latency_p95_ms": times[math.ceil(0.95 * n) - 1],
        "rtf": statistics.fmean(times) / (1000 * seconds),
        "peak_rss_mib": max(s["peak_rss_bytes"] for s in samples) / 1024**2,
        "false_positives": sum(s["false_positive"] for s in samples),
        "latencies_ms": [s["latency_ms"] for s in samples],
    }
    # Never hide a recognition failure behind an average of successful trials.
    for key in ("reference_words", "reference_chars", "word_edits", "char_edits", "wer", "cer"):
        stats[key] = None if samples[0][key] is None else max(s[key] for s in samples)
    return stats


def measure(command):
    """Time a fresh process and collect only this invocation's wait4 result."""
    # Regular files can't fill a pipe while waiting; don't reap via subprocess.
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        actions = [(os.POSIX_SPAWN_OPEN, 0, os.devnull, os.O_RDONLY, 0),
                   (os.POSIX_SPAWN_DUP2, out.fileno(), 1),
                   (os.POSIX_SPAWN_DUP2, err.fileno(), 2)]
        start = time.perf_counter_ns()
        pid = os.posix_spawn(command[0], command, os.environ, file_actions=actions)
        _, status, usage = os.wait4(pid, 0)
        elapsed_ms = (time.perf_counter_ns() - start) / 1_000_000
        out.seek(0)
        err.seek(0)
        text = out.read().decode("utf-8").strip()
        code = os.waitstatus_to_exitcode(status)
        no_speech = b"MyVoice: No speech recognized. Check your audio and language."
        if code and not (code == 1 and not text and err.read().strip() == no_speech):
            raise RuntimeError(f"MyVoice failed (exit {code}); diagnostic withheld")
        rss_bytes = usage.ru_maxrss * (1024 if sys.platform == "linux" else 1)
        return text, elapsed_ms, rss_bytes


def benchmark_case(case, runs):
    cmd = [str(APP), "--transcribe", str(case.audio), "--model", str(MODEL),
           "--language", case.language]
    seconds = duration(case.audio)
    samples = []
    scores = {}
    for _ in range(runs):
        # Keep validation outside the timer and never adopt a new fixture mid-run.
        sha256(case.audio, case.audio_sha256)
        text, ms, rss = measure(cmd)
        sha256(case.audio, case.audio_sha256)
        if text not in scores:
            scores[text] = score(case.reference, text)
        samples.append(dict(scores[text], latency_ms=ms, peak_rss_bytes=rss))
    return {
        "name": case.name, "language": case.language,
        "audio_sha256": case.audio_sha256,
        "reference_sha256": hashlib.sha256(case.reference.encode("utf-8")).hexdigest(),
        **summarize(samples, seconds),
    }


ABSOLUTE_INCREASE = {"wer": 0.02, "cer": 0.01}
MAX_RATIO = {"rtf": 1.25, "latency_p50_ms": 1.25, "latency_p95_ms": 1.35, "peak_rss_mib": 1.15}


def regressions(report, baseline=None):
    cases = report["cases"]
    failed = [c["name"] + ":false_positives" for c in cases if c["false_positives"]]
    if baseline is None:
        return failed
    keys = ("schema", "os", "arch", "model_sha256")
    if any(report[k] != baseline[k] for k in keys) or len(cases) != len(baseline["cases"]):
        raise ValueError("Incompatible platform, model or suite")
    identity = ("name", "language", "audio_sha256", "reference_sha256", "runs")
    for case, previous in zip(cases, baseline["cases"]):
        if any(case[k] != previous[k] for k in identity):
            raise ValueError("Incompatible fixtures or repeat counts")
        limits = {k: previous[k] * factor for k, factor in MAX_RATIO.items()}
        for k, delta in ABSOLUTE_INCREASE.items():
            if case[k] is not None:
                limits[k] = previous[k] + delta
        for key, limit in limits.items():
            if not math.isfinite(limit) or limit < 0:
                raise ValueError("Invalid baseline metric")
            if case[key] > limit and not math.isclose(case[key], limit, rel_tol=1e-12):
                failed.append(case["name"] + ":" + key)
    return failed


def benchmark(args, folder):
    model_hash = sha256(MODEL, MODEL_SHA256)
    engine = ROOT / "build" / ("mac" if sys.platform == "darwin" else "linux") / "whisper-cli"
    # Match MyVoice's checkout fallback; a sibling executable would take precedence.
    if APP.resolve() != APP or APP.with_name("whisper-cli").is_file():
        raise ValueError("Expected a local release build with no adjacent engine")
    if args.manifest:
        cases = load_manifest(args.manifest)
    else:
        cases = standard_cases(SOURCE, folder, SOURCE_SHA256)
    report = {
        "schema": 1, "os": sys.platform, "arch": platform.machine(),
        "os_version": platform.mac_ver()[0] if sys.platform == "darwin" else platform.release(),
        "python": platform.python_version(), "unicode": unicodedata.unidata_version,
        "app_sha256": sha256(APP), "engine_sha256": sha256(engine), "model_sha256": model_hash,
        "memory_scope": "wait4 ru_maxrss, not summed concurrent RSS",
        "cases": [],
    }
    version, _, _ = measure([str(APP), "--version"])
    if not re.fullmatch(r"MyVoice \d+\.\d+\.\d+", version):
        raise ValueError("Unexpected MyVoice version response")
    report["app"] = version
    for case in cases:
        count = args.long_runs if duration(case.audio) > 600 else args.runs
        print(f"MyVoice: {case.name} × {count}", file=sys.stderr, flush=True)
        report["cases"].append(benchmark_case(case, count))
    sha256(MODEL, model_hash)
    sha256(engine, report["engine_sha256"])
    sha256(APP, report["app_sha256"])
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=20, help="trials per clip (default 20)")
    parser.add_argument("--long-runs", type=int, default=3, help="trials over 600 s (default 3)")
    parser.add_argument("--manifest", type=Path, help="local speech cases instead of built-ins")
    parser.add_argument("--baseline", type=Path, help="compare against a matching JSON report")
    parser.add_argument("--output", type=Path, help="new JSON file (default stdout)")
    args = parser.parse_args(argv)
    if sys.platform not in ("darwin", "linux"):
        parser.error("This runner requires macOS or Linux wait4 accounting")
    if min(args.runs, args.long_runs) < 1:
        parser.error("Trial counts must be positive")
    if args.output and args.output.exists():
        parser.error("Choose a new output file")
    try:
        baseline = baseline_hash = None
        if args.baseline:
            raw = args.baseline.read_bytes()
            baseline = json.loads(raw)
            if not isinstance(baseline, dict) or not isinstance(baseline.get("cases"), list):
                raise ValueError("Expected a MyVoice baseline report")
            baseline_hash = hashlib.sha256(raw).hexdigest()
        with tempfile.TemporaryDirectory(prefix="myvoice-bench-") as tmp:
            report = benchmark(args, Path(tmp))
        report["baseline_sha256"] = baseline_hash
        report["regressions"] = regressions(report, baseline)
        data = json.dumps(report, indent=2, allow_nan=False)
        if args.output:
            with args.output.open("x", encoding="utf-8") as stream:
                print(data, file=stream)
        else:
            print(data)
        return int(bool(report["regressions"]))
    except (OSError, EOFError, wave.Error, UnicodeError, KeyError, TypeError, json.JSONDecodeError):
        parser.error("Check the release build, local fixtures, JSON inputs and output location")
    except (RuntimeError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    sys.exit(main())
