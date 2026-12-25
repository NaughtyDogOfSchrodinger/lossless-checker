"""Threshold, abstention and report matching tests without audio or lossprint."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from benchmark.modes.replay import compare, gaps, inputs, predict
from benchmark.modes.rules import decide


class Decisions(unittest.TestCase):
    def test_model_or_plan_missing(self):
        for mode in ("deep", "forensic"):
            self.assertIsNone(decide(mode, None, 1, True))
            self.assertIsNone(decide(mode, 1, None, True))
            self.assertIsNone(decide(mode, 0, None, False))
        self.assertIsNone(decide("no_model", 1, 1, True))

    def test_score_and_coverage_boundaries(self):
        for mode, threshold in (("deep", .50), ("forensic", .60)):
            self.assertIs(decide(mode, threshold, .1, False), True)
            self.assertIsNone(decide(mode, .1, .8999, False))
            self.assertIs(decide(mode, .1, .9, None), False)
        self.assertIs(decide("deep", .4999, .9, True), False)
        self.assertIsNone(decide("forensic", .5999, 1, False))
        self.assertIsNone(decide("forensic", .2001, 1, False))
        self.assertIs(decide("forensic", .2, 1, False), False)
        self.assertIsNone(decide("forensic", .2, 1, True))

    def test_ablation_isolation(self):
        self.assertIs(decide("no_conflict_guard", .1, 1, True), False)
        self.assertIsNone(decide("no_conflict_guard", .1, .5, True))
        self.assertIsNone(decide("no_coverage", .1, .5, True))
        self.assertIs(decide("no_coverage", .1, .5, False), False)
        self.assertIs(decide("no_margin", .5718, 1, False), True)
        self.assertIsNone(decide("forensic", .5718, 1, False))
        self.assertIs(decide("forensic", .01, 1, False, codec=True), False)
        self.assertIs(decide("plus_codec", .01, 1, False, codec=True), True)

    def test_invalid_numbers(self):
        for value in (True, -1, 2, float("nan"), float("inf"), "0.5"):
            with self.assertRaises(ValueError):
                decide("deep", value, 1, False)
            with self.assertRaises(ValueError):
                decide("forensic", .3, value, False)

    def test_overlapping_windows(self):
        self.assertEqual(list(gaps([[1, 4], [3, 1], [4, 3], [8, 1]], 12)),
                         [[0, 1], [7, 1], [9, 3]])

    def test_track_sets_and_tristate_decisions(self):
        for part, count in (("dev", 133), ("blind", 247)):
            _, data = inputs(part)
            rows = list(predict(data, "forensic"))
            self.assertEqual(len(rows), count)
            self.assertTrue(all(m["task"] == "pcm" for m, _, _ in rows))
            self.assertEqual({hit for _, _, hit in rows}, {True, False, None})
            self.assertTrue(all(r["verdict"] is None for _, r, hit in rows if hit is None))

    def test_reject_duplicate_or_incomplete_reports(self):
        with TemporaryDirectory() as tmp:
            report = Path(tmp) / "report.json"
            report.write_text(json.dumps(dict(results=[dict(path="u.flac")] * 133,
                                              scanned=133, schema_version=2)))
            with self.assertRaisesRegex(ValueError, "file set"):
                compare("dev", "fast", report)


if __name__ == "__main__":
    unittest.main()
