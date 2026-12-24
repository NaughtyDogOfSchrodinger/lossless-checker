import json
import unittest
from pathlib import Path

from common import PROTOCOL, check_split, digest, read_rows
from score import TARGET, evaluate


def sample(i, group="mp3_320", **overrides):
    row = dict(id=str(i), sha256=str(i), master=str(i), album=str(i), source_sha256=str(i),
               group=group, partition="blind", task="pcm", truth=True, genre="test",
               source_kind="verified", channels=2)
    return {**row, **overrides}


def result(i, verdict=None, status="ok"):
    return dict(id=str(i), sha256=str(i), verdict=verdict, status=status)


class Scoring(unittest.TestCase):
    def test_no_partition_leaks(self):
        for key in ("master", "album", "source_sha256"):
            with self.assertRaises(ValueError):
                check_split([sample(0), sample(1, partition="dev", **{key: "0"})])
        with self.assertRaises(ValueError):
            evaluate([sample(1), sample(2, partition="dev")], [])

    def test_exact_pairing(self):
        bad = [[], [result(1)], [result(0), result(0)], [dict(result(0), sha256="stale")]]
        for rows in bad:
            with self.assertRaises(ValueError):
                evaluate([sample(0)], [result(0, "clean")], rows)

    def test_abstentions_and_failures(self):
        rows = [sample(i) for i in range(5)] + [sample(5, "original", truth=False)]
        pred = [result(0, "suspect"), result(1, "narrowed"), result(2, status="error"),
                result(3, status="partial"), result(4, status="unsupported"),
                result(5, status="inconclusive")]
        report = evaluate(rows, pred[::-1], pred)
        scores = report["baseline"]["pcm/mp3_320"]
        self.assertEqual((scores["tp"], scores["fn"], scores["narrowed"]), (1, 4, 1))
        self.assertEqual((scores["errors"], scores["recall"], scores["coverage"]), (2, .2, .4))
        self.assertEqual(report["baseline"]["pcm/original"]["tn"], 0)
        self.assertIsNone(report["paired"]["high_recall"])

    def test_separate_tasks_and_observations(self):
        rows = [sample(0, task="upsampling"), sample(1, task="known_lossy"),
                sample(2, task="dsd"), sample(3, source_kind="unverified"),
                sample(4, source_kind="synthetic")]
        pred = [result(0, "upsampled"), result(1, status="known_lossy"),
                result(2, "suspicious"), result(3, "clean"), result(4, "suspect")]
        report = evaluate(rows, pred)
        self.assertEqual(report["tasks"]["pcm"], 0)
        for task in ("known_lossy", "upsampling", "dsd"):
            self.assertEqual(report["baseline"][task + "/mp3_320"]["tp"], 1)
        self.assertEqual(report["baseline"]["unverified"], {"clean": 1})
        self.assertEqual(report["baseline"]["synthetic"], {"suspect": 1})

    def test_paired_cluster_resampling(self):
        rows = [sample(i, group, album=str(i // 5), master=str(i // 5))
                for i, group in enumerate(list(TARGET) * 2)]
        base = [result(i, "clean") for i in range(10)]
        other = [result(i, "suspect" if i < 5 else "clean") for i in range(10)]
        r = evaluate(rows, base, other)["paired"]["high_recall"]
        self.assertEqual((r["albums"], r["delta_pp"], r["ci95_pp"]), (2, 50, [0, 100]))
        self.assertIsNone(evaluate(rows[:5], base[:5], other[:5])["paired"]["high_recall"]["ci95_pp"])

    def test_frozen_benchmark(self):
        root = Path(__file__).parent
        all_rows = []
        for split, n in [("dev", 147), ("blind", 273)]:
            path = root / "results" / split
            rows = read_rows(path / "manifest.jsonl")
            all_rows.extend(rows)
            base = read_rows(path / "baseline.jsonl")
            report = evaluate(rows, base)
            self.assertEqual((report["partition"], report["n"]), (split, n))
            self.assertEqual(json.loads((path / "versions.json").read_text())["protocol"],
                             digest(root / "protocol.json"))
            run = json.loads((path / "baseline.run.json").read_text())
            self.assertEqual(run["manifest_sha256"], digest(path / "manifest.jsonl"))
            self.assertAlmostEqual(report["baseline"]["high_recall"], 27 / 35 if split == "dev" else 20 / 65)
            self.assertEqual(sum(TARGET.values()), 1)
            self.assertEqual(PROTOCOL["jobs"], 1)
        check_split(all_rows)
