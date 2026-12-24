"""Offline adapter tests. No model or music required."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from benchmark.common import digest, save_rows
from benchmark.lossprint.review import review
from benchmark.lossprint.run import VERSION, coverage, parse_result, scan, skip_reason, windows


class Adapter(unittest.TestCase):
    def test_disagreements_are_paired_by_id_and_hash(self):
        rows = [dict(id=str(i), sha256=str(i), task="pcm", master="a", group="original",
                     truth=False, source_kind="verified", status="ok", verdict="clean")
                for i in range(3)]
        model = [rows[2] | dict(status="error", verdict=None), rows[1],
                 rows[0] | dict(verdict="suspect")]
        self.assertEqual([(r["id"], r["outcome"]) for r in review(rows, rows, model)],
                         [("0", "model_only"), ("2", "unscored")])
        model[0]["sha256"] = "different"
        with self.assertRaises(ValueError):
            list(review(rows, rows, model))

    def test_planned_coverage(self):
        rate = 44100
        self.assertEqual(windows(639450, rate), [(0, 639450)])
        self.assertEqual(windows(15 * rate, rate), [(26460, 635040)])
        plan = windows(20 * rate, rate)
        self.assertEqual(len(plan), 6)
        self.assertAlmostEqual(coverage(plan, 20 * rate), 0.92, places=5)
        self.assertAlmostEqual(coverage(windows(180 * rate, rate), 180 * rate), 87 / 180)

    def test_unsupported(self):
        pcm = dict(task="pcm", path="track.FLAC", sample_rate=48000, channels=1, frames=96000)
        self.assertIsNone(skip_reason(pcm))
        for change, reason in [({"path": "track.m4a"}, "container"),
                               ({"channels": 6}, "channel_count"),
                               ({"frames": 95999}, "too_short"),
                               ({"sample_rate": 7999}, "sample_rate"),
                               ({"task": "known_lossy"}, "other_task")]:
            self.assertEqual(skip_reason(pcm | change), reason)

    def test_mixed_batch(self):
        good = dict(path="b", transcode_probability=0.5, verdict="transcode",
                    encoder="mp3", bitrate_kbps=311.0)
        proc = subprocess.CompletedProcess([], 1, json.dumps(good),
                                           "lossprint: a: model inference failed: example\n"
                                           "lossprint: c: could not decode audio: example\n")
        results = parse_result(proc, ["a", "b", "c"])
        self.assertEqual(results["b"]["verdict"], "suspect")
        self.assertEqual(results["b"]["estimated_bitrate_kbps"], 311.0)
        for name, reason in [("a", "inference"), ("c", "decode")]:
            self.assertIsNone(results[name]["verdict"])
            self.assertEqual(results[name]["reason"], reason)
        proc.stdout += "\n" + json.dumps(good)
        with self.assertRaises(ValueError):
            parse_result(proc, ["a", "b", "c"])

    def test_bad_or_missing_result(self):
        bad = dict(path="a", transcode_probability=0.7, verdict="clean")
        with self.assertRaises(ValueError):
            parse_result(subprocess.CompletedProcess([], 0, json.dumps(bad), ""), ["a"])
        for code in (0, 1):
            row = parse_result(subprocess.CompletedProcess([], code, "", ""), ["a"])["a"]
            self.assertEqual(row["status"], "error")
            self.assertIsNone(row["verdict"])

    @patch("benchmark.lossprint.run.subprocess.check_output", return_value=VERSION)
    @patch("benchmark.lossprint.run.subprocess.run")
    def test_baseline_clean_included_and_hash_checked(self, run, _version):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            audio = root / "control.wav"
            audio.write_bytes(b"synthetic")
            manifest = root / "manifest.jsonl"
            row = dict(id="id", path=audio.name, sha256=digest(audio), task="pcm", channels=2,
                       sample_rate=44100, frames=88200, duration=2, verdict="clean")
            save_rows(manifest, [row])
            output = dict(path=str(audio), transcode_probability=0.9, verdict="transcode",
                          encoder="mp3", bitrate_kbps=320.0)
            run.return_value = subprocess.CompletedProcess([], 0, json.dumps(output), "")
            result, _ = scan(Path(__file__), manifest)
            self.assertIn(str(audio), run.call_args.args[0])
            self.assertEqual(result[0]["verdict"], "suspect")
            audio.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                scan(Path(__file__), manifest)
            run.assert_called_once()


if __name__ == "__main__":
    unittest.main()
