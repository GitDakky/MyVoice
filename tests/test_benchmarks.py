"""Offline tests with synthetic fixtures and the published report; no model or engine required."""

import hashlib
import io
import json
import math
import sys
import tempfile
import unittest
import wave
from pathlib import Path
from unittest.mock import patch

from benchmarks import run


class MetricsTests(unittest.TestCase):
    def test_silence_is_not_a_zero_error_rate(self):
        for transcript, false_positive in [("\n", False), ("hello", True), ("...", True)]:
            with self.subTest(transcript=transcript):
                result = run.score("", transcript)
                self.assertIsNone(result["wer"])
                self.assertIsNone(result["cer"])
                self.assertEqual(result["false_positive"], false_positive)

    def test_preserve_marks_and_normalize_equivalent_spelling(self):
        self.assertEqual(run.score("Été, 東京!", "e\u0301té 東京")["cer"], 0)
        self.assertEqual(run.score("कि", "क")["cer"], 1 / 2)

    def test_insertions_deletions_and_denominators(self):
        self.assertEqual(run.score("a", "a b c")["wer"], 2)
        self.assertEqual(run.score("a b", "")["cer"], 1)
        result = run.score("a b c", "a d c")
        self.assertEqual(result["word_edits"], 1)
        self.assertEqual(result["reference_words"], 3)
        self.assertEqual(result["char_edits"], 1)
        self.assertEqual(result["reference_chars"], 3)

    def test_known_word_and_character_substitutions(self):
        result = run.score("one two three", "One, two THERE!")
        self.assertEqual(result["wer"], 1 / 3)
        self.assertEqual(result["cer"], 2 / 11)

    def test_nearest_rank_mean_rtf_peak_and_worst_accuracy(self):
        samples = [dict(run.score("a b", "a" if n == 20 else "a b"),
                        latency_ms=n * 100, peak_rss_bytes=n * 1024**2)
                   for n in range(20, 0, -1)]
        stats = run.summarize(samples, seconds=10)
        self.assertEqual(stats["latency_p50_ms"], 1000)
        self.assertEqual(stats["latency_p95_ms"], 1900)
        self.assertEqual(stats["rtf"], 0.105)
        self.assertEqual(stats["peak_rss_mib"], 20)
        self.assertEqual(stats["wer"], 0.5)
        self.assertEqual(stats["cer"], 0.5)
        self.assertEqual(stats["false_positives"], 0)

    def test_silent_summary_counts_actual_false_positives(self):
        samples = [dict(run.score("", s), latency_ms=5, peak_rss_bytes=1024)
                   for s in ("", "noise", "")]
        stats = run.summarize(samples, seconds=1)
        self.assertEqual(stats["false_positives"], 1)
        self.assertIsNone(stats["wer"])
        self.assertIsNone(stats["cer"])


class BudgetTests(unittest.TestCase):
    def test_published_report_matches_pins_and_raw_timings(self):
        path = Path(run.__file__).with_name("macos-arm64.json")
        self.assertTrue(path.is_file(), "missing native Mac measurements")
        report = json.loads(path.read_text(encoding="utf-8"))
        self.assertEqual(report["model_sha256"], run.MODEL_SHA256)
        self.assertEqual(report["cases"][0]["audio_sha256"], run.SOURCE_SHA256)
        self.assertEqual([case["name"] for case in report["cases"]],
                         ["clean", "noisy", "silence", "long"])
        for case in report["cases"]:
            times = sorted(case["latencies_ms"])
            self.assertEqual(len(times), case["runs"])
            self.assertGreater(min(times), 0)
            self.assertGreater(case["peak_rss_mib"], 0)
            self.assertEqual(case["latency_p50_ms"], times[math.ceil(len(times) / 2) - 1])
            self.assertEqual(case["latency_p95_ms"], times[math.ceil(len(times) * .95) - 1])
            self.assertAlmostEqual(case["rtf"], sum(times) / len(times) / 1000 / case["audio_seconds"])
        self.assertEqual(run.regressions(report, report), [])

    def test_budgets_enforced_per_case_and_identity_checked(self):
        sample = dict(run.score("a", "a"), latency_ms=100, peak_rss_bytes=100 * 1024**2)
        row = dict(run.summarize([sample], seconds=1), name="test", language="en",
                   audio_sha256="a", reference_sha256="b")
        baseline = dict(schema=1, os="test", arch="test", model_sha256="model", cases=[row])
        self.assertEqual(run.regressions(baseline, baseline), [])
        for key, value in [("wer", 0.021), ("cer", 0.011), ("latency_p50_ms", 126),
                           ("latency_p95_ms", 136), ("peak_rss_mib", 116), ("rtf", 0.126)]:
            with self.subTest(key=key):
                current = dict(baseline, cases=[dict(row, **{key: value})])
                self.assertEqual(run.regressions(current, baseline), ["test:" + key])
        with self.assertRaises(ValueError):
            run.regressions(dict(baseline, model_sha256="other"), baseline)
        with self.assertRaises(ValueError):
            run.regressions(dict(baseline, cases=[dict(row, language="de")]), baseline)
        with self.assertRaises(ValueError):
            run.regressions(dict(baseline, cases=[]), baseline)

    def test_false_positives_fail_even_without_baseline(self):
        row = dict(name="silence", false_positives=1)
        self.assertEqual(run.regressions({"cases": [row]}), ["silence:false_positives"])


class FixtureTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        self.source = self.folder / "input.wav"
        with wave.open(str(self.source), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", ""))
            wav.writeframes(b"\x01\x10" * 16000 * 11)
        self.digest = hashlib.sha256(self.source.read_bytes()).hexdigest()
        self.manifest = self.folder / "cases.json"
        self.row = dict(wav=self.source.name, sha256=self.digest, language="fr",
                        reference="Ça va ?", license="test signal", cleared=True)

    @unittest.skipUnless(sys.platform in ("darwin", "linux"), "POSIX resource accounting")
    def test_cli_checks_model_digest_before_running_and_rejects_zero_trials(self):
        with (patch.object(run, "MODEL", self.source),
              patch.object(run, "measure", side_effect=AssertionError("should not run")),
              patch("sys.stderr", new_callable=io.StringIO) as err):
            with self.assertRaises(SystemExit) as failure:
                run.main([])
            self.assertEqual(failure.exception.code, 2)
            self.assertIn("SHA-256", err.getvalue())
            self.assertNotIn(self.source.name, err.getvalue())
            with self.assertRaises(SystemExit):
                run.main(["--runs", "0"])
            self.assertIn("positive", err.getvalue())

    @unittest.skipUnless(sys.platform in ("darwin", "linux"), "POSIX resource accounting")
    def test_null_baseline_cannot_disable_regression_gate(self):
        self.manifest.write_text("null", encoding="utf-8")
        with (patch.object(run, "benchmark", side_effect=AssertionError("should not run")),
              patch("sys.stderr", new_callable=io.StringIO) as err,
              self.assertRaises(SystemExit) as failure):
            run.main(["--baseline", str(self.manifest)])
        self.assertEqual(failure.exception.code, 2)
        self.assertIn("baseline", err.getvalue())

    def test_manifest_uses_per_case_language_and_reference(self):
        rows = [self.row, dict(self.row, language="ja", reference="こんにちは")]
        self.manifest.write_text(json.dumps(rows), encoding="utf-8")
        cases = run.load_manifest(self.manifest)
        self.assertEqual([(c.name, c.language, c.reference) for c in cases],
                         [("local-1", "fr", "Ça va ?"), ("local-2", "ja", "こんにちは")])

    def test_manifest_requires_cleared_pinned_local_speech(self):
        for changes in [dict(cleared=False), dict(cleared="yes"), dict(license="  "),
                        dict(wav="../other.wav"), dict(wav=str(self.source)),
                        dict(language="auto"), dict(sha256="f" * 64), dict(reference="...")]:
            self.manifest.write_text(json.dumps([dict(self.row, **changes)]), encoding="utf-8")
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                run.load_manifest(self.manifest)

    @staticmethod
    def change_sample(path):
        # Keep the WAV valid with the same size and duration.
        with path.open("r+b") as stream:
            stream.seek(-1, 2)
            previous = stream.read(1)[0]
            stream.seek(-1, 2)
            stream.write(bytes([previous ^ 1]))

    def test_manifest_input_changed_after_validation_is_never_measured(self):
        self.manifest.write_text(json.dumps([self.row]), encoding="utf-8")
        case, = run.load_manifest(self.manifest)
        self.change_sample(case.audio)
        with patch.object(run, "measure", return_value=("test", 1, 1024)) as invoke:
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                run.benchmark_case(case, 1)
            invoke.assert_not_called()

    def test_changed_fixture_invalidates_the_trial_before_another_run(self):
        self.assert_mutation_stops_benchmark(runs=2)

    def test_fixture_change_during_the_only_trial_is_detected(self):
        # No next trial can catch the change in its preflight check.
        self.assert_mutation_stops_benchmark(runs=1)

    def assert_mutation_stops_benchmark(self, runs):
        self.manifest.write_text(json.dumps([self.row]), encoding="utf-8")
        local, = run.load_manifest(self.manifest)
        noisy = run.standard_cases(self.source, self.folder)[1]
        for case in (local, noisy):
            def measure(command):
                self.change_sample(Path(command[command.index("--transcribe") + 1]))
                return "test", 1, 1024

            with self.subTest(name=case.name), patch.object(run, "measure", side_effect=measure) as invoke:
                with self.assertRaisesRegex(ValueError, "SHA-256"):
                    run.benchmark_case(case, runs)
                self.assertEqual(invoke.call_count, 1)

    def test_duration_rejects_truncated_audio(self):
        self.source.write_bytes(self.source.read_bytes()[:-2])
        with self.assertRaisesRegex(ValueError, "Truncated"):
            run.duration(self.source)

    @unittest.skipUnless(sys.platform in ("darwin", "linux"), "POSIX resource accounting")
    def test_local_report_uses_explicit_model_language_and_no_transcripts_or_paths(self):
        case = run.Case("local-1", self.source, "fr", "Essai", self.digest)
        command = [sys.executable, "-B", "-c", "print('Essai')"]
        # Use a real child for timing; don't require the release build to run unit tests.
        measure = run.measure
        with patch.object(run, "measure", side_effect=lambda args: measure(command)) as invoke:
            result = run.benchmark_case(case, 2)
        self.assertEqual(invoke.call_count, 2)
        args = invoke.call_args.args[0]
        self.assertEqual(args[args.index("--language") + 1], "fr")
        self.assertEqual(args[args.index("--model") + 1], str(run.MODEL))
        self.assertEqual(args[args.index("--transcribe") + 1], str(self.source))
        self.assertEqual(result["runs"], 2)
        self.assertEqual(result["wer"], 0)
        self.assertEqual(result["audio_sha256"], self.digest)
        self.assertNotIn("Essai", json.dumps(result))
        self.assertNotIn(self.source.name, json.dumps(result))
        self.assertNotIn(str(self.folder), json.dumps(result))

    def test_reproducible_generated_conditions(self):
        cases = {c.name: c for c in run.standard_cases(self.source, self.folder)}
        self.assertEqual(cases["clean"].audio, self.source)
        self.assertEqual(cases["noisy"].reference, cases["clean"].reference)
        noisy = run.sha256(cases["noisy"].audio)
        self.assertNotEqual(noisy, self.digest)
        self.assertEqual(run.duration(cases["noisy"].audio), 11)
        self.assertEqual(run.duration(cases["long"].audio), 605)
        self.assertEqual(cases["long"].reference.split(), cases["clean"].reference.split() * 55)
        self.assertEqual(cases["silence"].reference, "")
        with wave.open(str(cases["silence"].audio)) as wav:
            self.assertEqual(wav.readframes(wav.getnframes()), bytes(2 * 16000 * 11))
        run.standard_cases(self.source, self.folder)
        self.assertEqual(run.sha256(cases["noisy"].audio), noisy)
        self.assertEqual(run.sha256(self.source), self.digest)


@unittest.skipUnless(sys.platform in ("darwin", "linux"), "POSIX resource accounting")
class ProcessTests(unittest.TestCase):
    def test_real_child_stdout_and_per_invocation_memory(self):
        text, ms, rss = run.measure([sys.executable, "-B", "-c", "print('ok')"])
        self.assertEqual(text.strip(), "ok")
        self.assertGreater(ms, 0)
        self.assertGreater(rss, 1024**2)

    def test_only_exact_no_speech_exit_counts_as_empty(self):
        message = "MyVoice: No speech recognized. Check your audio and language."
        cmd = [sys.executable, "-B", "-c"]
        self.assertEqual(run.measure(cmd + [f"raise SystemExit({message!r})"])[0], "")
        for code in ["raise SystemExit('other diagnostic')",
                     f"print('words'); raise SystemExit({message!r})",
                     f"raise SystemExit({message!r} + ' extra')"]:
            with self.subTest(code=code), self.assertRaises(RuntimeError) as error:
                run.measure(cmd + [code])
            self.assertEqual(str(error.exception), "MyVoice failed (exit 1); diagnostic withheld")
