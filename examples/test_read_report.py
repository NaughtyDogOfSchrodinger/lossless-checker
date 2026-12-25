"""Small fixtures exercising the PCM JSON migration example."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

from read_report import normalize


def report(*rows, **fields):
    return dict(root="音乐", scanned=len(rows), results=list(rows), **fields)


def reviewed(**changes):
    evidence = dict(history=dict(decision="alert", reason="model_signal"),
                    model=dict(status="ok", score=0.91, planned_coverage=1.0),
                    sample_rate_origin=dict(decision="not_assessed", basis="not_high_rate"))
    evidence.update(changes)
    return dict(path="track.flac", status="ok", reason=None, verdict="clean", evidence=evidence)


class ReadReport(unittest.TestCase):
    def test_v020_and_error_without_reason_code(self):
        ok = dict(path="song.flac", verdict="suspect", sample_rate=44100, cutoff_hz=16000.0)
        error = dict(path="bad.wav", error="decode failed")
        a, b = normalize(report(ok, error))
        self.assertEqual((a["mode"], a["status"], a["verdict"]), ("legacy", "ok", "suspect"))
        self.assertEqual((b["status"], b["error"], b["reason"]), ("error", "decode failed", None))
        self.assertIsNone(b["verdict"])
        self.assertIsNone(a["history"])

    def test_v2_with_or_without_mode(self):
        ok = dict(path="song.flac", status="ok", reason=None, verdict="clean")
        partial = dict(path="短.wav", status="partial", reason="decode", error="truncated")
        doc = report(ok, partial, schema_version=2)
        self.assertEqual(normalize(doc), normalize(dict(doc, mode="fast")))
        a, b = normalize(doc)
        self.assertIsNone(a["history"])
        self.assertEqual((b["status"], b["reason"], b["verdict"]), ("partial", "decode", None))

    def test_v3_keeps_history_separate(self):
        missing = reviewed(history=dict(decision="abstain", reason="model_missing"),
                           model=dict(status="unavailable", reason="model_missing", score=None))
        skipped = reviewed(history=dict(decision="skipped", reason="lossy_codec"),
                           model=dict(status="skipped", reason="known_lossy"))
        skipped.update(status="known_lossy", reason="lossy_codec", verdict=None)
        for mode in ("deep", "forensic"):
            a, b, c = normalize(report(reviewed(), missing, skipped, schema_version=3, mode=mode))
            self.assertEqual((a["verdict"], a["history"]["decision"]), ("clean", "alert"))
            self.assertEqual(b["history"], dict(decision="abstain", reason="model_missing"))
            self.assertEqual(c["history"], dict(decision="skipped", reason="lossy_codec"))

    def test_reject_malformed_and_mixed_schemas(self):
        ok = dict(path="a", status="ok", reason=None, verdict="clean")
        for doc in (dict(scanned=0, results=[], errors=[]), report(schema_version=None),
                    report(schema_version=4), report(schema_version=3, mode="fast"),
                    report(ok), report(ok, schema_version=3, mode="deep"),
                    report(reviewed(), schema_version=2), report(None), report(dict(path="a")),
                    report(dict(path="a", verdict="clean", error="bad")),
                    report(dict(ok, status="inconclusive", reason="silence"), schema_version=2),
                    report(reviewed(model=dict(status="unavailable", reason="model_missing")),
                           schema_version=3, mode="forensic")):
            with self.subTest(doc=doc), self.assertRaises(ValueError):
                normalize(doc)

    def test_cli_jsonl_validates_before_printing(self):
        def read(doc):
            return subprocess.run([sys.executable, str(Path(__file__).with_name("read_report.py")), "-"],
                                  input=json.dumps(doc).encode(), capture_output=True)

        row = dict(path="音乐.wav", verdict="upsampled")
        valid = read(report(row))
        self.assertEqual(valid.returncode, 0, valid.stderr)
        self.assertEqual(json.loads(valid.stdout)["path"], row["path"])
        invalid = read(report(row, {}))
        self.assertNotEqual(invalid.returncode, 0)
        self.assertFalse(invalid.stdout)
