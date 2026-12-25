"""No binary or recordings required to validate the replay contract."""

import json
import unittest
from pathlib import Path

from controls import score
from run import prediction
from common import read_rows


class Replay(unittest.TestCase):
    def test_independent_tasks_and_abstentions(self):
        row = dict(id="x", sha256="abc", status="ok", verdict="upsampled",
                   diagnostics=dict(lossy_history=dict(shape=True, sparsity=None, combined=False),
                                    upsampling=dict(candidate=None)))
        self.assertEqual(prediction(row, "cutoff", "upsampling")["verdict"], "upsampled")
        self.assertEqual(prediction(row, "combined", "upsampling")["status"], "inconclusive")
        self.assertEqual(prediction(row, "combined", "pcm")["verdict"], "clean")
        self.assertEqual(prediction(row, "shape", "pcm")["verdict"], "suspect")
        self.assertIsNone(prediction(row, "sparsity", "pcm")["verdict"])
        self.assertEqual(row["verdict"], "upsampled")

    def test_skips_need_no_spectrum(self):
        for status in ("partial", "error", "inconclusive", "known_lossy"):
            row = dict(id="x", sha256="abc", status=status, verdict=None)
            self.assertEqual(prediction(row, "combined", "pcm"), row)

    def test_control_totals_by_source_and_task(self):
        root = Path(__file__).parent / "results"
        summary = json.loads((root / "controls.json").read_text())["summary"]
        rows = read_rows(root / "controls.jsonl")
        self.assertEqual(len({r["id"] for r in rows}), 52)
        self.assertEqual(len(rows), 52)
        for subset, names in {"piano": {"aria"}, "percussion": {"30", "31"},
                              "synthetic": {"tone", "noise96", "noise192"}}.items():
            tracks = [r for r in rows if r["master"] in names]
            hires = [r for r in tracks if r["sample_rate"] > 48000]
            for method in ("shape", "sparsity", "combined"):
                self.assertEqual(score(tracks, "lossy", method), summary[subset]["history"][method])
            for method in ("legacy", "edge"):
                self.assertEqual(score(hires, "up", method), summary[subset]["upsampling"][method])
