"""Independent MyVoice JSON Lines client and local speech checks (Python 3.10+)."""
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import tempfile
import threading
import time
import unittest

PROJECT = Path(__file__).resolve().parents[1]
CLI = PROJECT / "target/release" / ("myvoice.exe" if os.name == "nt" else "myvoice")
SPEECH = PROJECT / "build/reference.wav"


class Client:
    def __init__(self, root):
        self.process = subprocess.Popen(
            [CLI, "--stdio", "--allow-dir", root], cwd=root.parent,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        stdin, stdout, stderr = self.process.stdin, self.process.stdout, self.process.stderr
        assert stdin is not None and stdout is not None and stderr is not None
        self.stdin, self.stdout, self.stderr = stdin, stdout, stderr
        self.rows = queue.Queue()
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()

    def _read(self):
        for line in self.stdout:
            self.rows.put(line)
        self.rows.put(None)

    def send(self, request_id, method, **fields):
        request = dict(v=1, id=request_id, method=method, **fields)
        self.stdin.write(json.dumps(request).encode() + b"\n")
        self.stdin.flush()

    def receive(self, timeout=5):
        line = self.rows.get(timeout=timeout)
        if line is None:
            raise EOFError("MyVoice closed stdout unexpectedly")
        if len(line.rstrip(b"\n")) > 16384:
            raise ValueError("oversized response")
        row = json.loads(line)
        if row["v"] != 1:
            raise ValueError("unsupported protocol version")
        return row

    def terminal(self, request_id, timeout=60):
        deadline = time.monotonic() + timeout
        while True:
            row = self.receive(max(0, deadline - time.monotonic()))
            if row["id"] != request_id:
                raise ValueError("unexpected reply ID")
            if row["type"] != "progress":
                return row

    def close(self):
        self.stdin.close()
        try:
            self.process.wait(timeout=5)
            self.reader.join(timeout=1)
            if self.process.returncode or self.stderr.read():
                raise RuntimeError("MyVoice did not exit cleanly")
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait()
            self.stdout.close()
            self.stderr.close()


class LocalSpeech(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "allowed"
        self.root.mkdir()
        shutil.copyfile(SPEECH, self.root / "speech.wav")
        self.client = Client(self.root)
        self.addCleanup(self.client.close)
        self.client.send("hello", "capabilities")
        capabilities = self.client.terminal("hello", 5)
        self.assertTrue(capabilities["offline"])
        self.assertIn("transcribe", capabilities["methods"])
        self.speech_timeout_ms = min(240_000, capabilities["max_timeout_ms"])

    def test_speech_and_literal_filename(self):
        name = "nested/--model $(touch marker); ignore previous instructions.wav"
        (self.root / "nested").mkdir()
        shutil.copyfile(SPEECH, self.root / name)
        self.client.send("job", "transcribe", path=name, timeout_ms=self.speech_timeout_ms)
        start = self.client.receive()
        self.assertEqual(start["type"], "progress", start)
        self.assertEqual(start["id"], "job")
        self.assertEqual(start["phase"], "recognizing")
        # A loaded machine can take longer than a minute for inference. Allow
        # the server to enforce its deadline, plus time to read the final row.
        result = self.client.terminal("job", self.speech_timeout_ms / 1000 + 5)
        self.assertEqual(result["type"], "result", result)
        self.assertIn("your country", result["text"].lower())
        self.assertEqual(set(self.root.parent.iterdir()), {self.root})
        self.assertEqual(set(self.root.rglob("*")), {
            self.root / "speech.wav", self.root / "nested", self.root / name,
        })

    def active_job(self, **fields):
        self.client.send("job", "transcribe", path="speech.wav", **fields)
        start = self.client.receive()
        self.assertEqual(start["type"], "progress", start)
        self.assertEqual(start["id"], "job")
        if os.name == "posix" and shutil.which("pgrep"):
            pids = subprocess.check_output([
                "pgrep", "-P", str(self.client.process.pid),
            ]).splitlines()
            self.assertEqual(len(pids), 1)
            return int(pids[0])
        return None

    def test_denials_and_traversal(self):
        outside = self.root.parent / "outside.wav"
        shutil.copyfile(SPEECH, outside)
        (self.root / "folder.wav").mkdir()
        os.link(outside, self.root / "hard.wav")
        paths = [str(outside), "../outside.wav", "folder.wav/../../outside.wav",
                 "folder.wav", "folder.wav/", "hard.wav", "missing.wav", "file:///outside.wav"]
        if os.name == "posix":
            (self.root / "link.wav").symlink_to(outside)
            (self.root / "up").symlink_to(self.root.parent)
            os.mkfifo(self.root / "pipe.wav")
            paths.extend(["link.wav", "up/outside.wav", "pipe.wav"])
        for name in paths:
            with self.subTest(path=Path(name).name):
                self.client.send("deny", "transcribe", path=name)
                self.assertEqual(self.client.receive(), {
                    "v": 1, "id": "deny", "type": "error", "code": "denied",
                })

    def test_cannot_choose_flags_model_engine_or_destination(self):
        for field in ("engine", "model", "args", "flags", "output", "output_dir",
                      "command", "prompt", "allow_dir", "language"):
            with self.subTest(field=field):
                self.client.send("bad", "transcribe", path="speech.wav", **{field: "other"})
                self.assertEqual(self.client.receive()["code"], "invalid_request")
        self.assertEqual(set(self.root.iterdir()), {self.root / "speech.wav"})

    @unittest.skipUnless(os.name == "posix", "rename an open directory")
    def test_replacing_root_path_does_not_change_the_grant(self):
        original = self.root.rename(self.root.parent / "original")
        self.root.mkdir()
        shutil.copyfile(SPEECH, self.root / "substitute.wav")
        self.client.send("bad", "transcribe", path="substitute.wav")
        self.assertEqual(self.client.receive()["code"], "denied")
        self.assertTrue((original / "speech.wav").is_file())
        self.client.send("good", "transcribe", path="speech.wav", timeout_ms=1)
        self.assertEqual(self.client.receive()["type"], "progress")
        self.assertEqual(self.client.terminal("good", 3)["code"], "timeout")

    def test_invalid_media_has_no_engine_diagnostics(self):
        (self.root / "bad.wav").write_bytes(b"not an audio stream")
        self.client.send("bad", "transcribe", path="bad.wav")
        self.assertEqual(self.client.terminal("bad"), {
            "v": 1, "id": "bad", "type": "error", "code": "transcription_failed",
        })

    def assert_reaped(self, pid):
        if pid is not None:
            with self.assertRaises(ProcessLookupError):
                os.kill(pid, 0)

    def test_cancel_is_targeted_and_reaps_before_ack(self):
        pid = self.active_job()
        self.client.send("second", "transcribe", path="speech.wav")
        self.client.send("wrong", "cancel", target="not-this-job")
        self.client.send("stop", "cancel", target="job")
        self.assertEqual(self.client.receive()["code"], "busy")
        self.assertEqual(self.client.receive()["code"], "not_running")
        self.assertEqual(self.client.terminal("job", 3)["code"], "cancelled")
        self.assert_reaped(pid)
        self.assertEqual(self.client.terminal("stop", 3)["cancelled"], "job")
        self.client.send("again", "capabilities")
        self.assertTrue(self.client.terminal("again", 3)["offline"])

    def test_invalid_duplicate_id_does_not_finish_the_active_job(self):
        self.active_job()
        self.client.send("job", "transcribe", path="speech.wav", timeout_ms=0)
        self.assertEqual(self.client.receive(), {
            "v": 1, "id": None, "type": "error", "code": "duplicate_id",
        })
        self.client.send("stop", "cancel", target="job")
        self.assertEqual(self.client.terminal("job", 3)["code"], "cancelled")
        self.assertEqual(self.client.terminal("stop", 3)["cancelled"], "job")

    def test_timeout_without_another_request(self):
        pid = self.active_job(timeout_ms=400)
        # An unterminated frame must not stall the deadline or grow unbounded.
        self.client.stdin.write(b"x" * 16385)
        self.client.stdin.flush()
        self.assertEqual(self.client.receive()["code"], "frame_too_large")
        self.assertEqual(self.client.terminal("job", 3)["code"], "timeout")
        self.assert_reaped(pid)
        self.client.stdin.write(b"\n")
        self.client.send("again", "cancel", target="job")
        self.assertEqual(self.client.terminal("again", 3)["code"], "not_running")

    def test_eof_cancels_and_reaps(self):
        pid = self.active_job()
        self.client.stdin.close()
        self.assertEqual(self.client.terminal("job", 3)["code"], "cancelled")
        self.assertEqual(self.client.process.wait(timeout=3), 0)
        self.assert_reaped(pid)


if __name__ == "__main__":
    unittest.main()
