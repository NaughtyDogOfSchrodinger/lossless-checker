"""Score frozen votes and compare with #3/#6 on #2's paired PCM examples."""

import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
from statistics import median
import sys

from benchmark.codecs.rules import predict, VOTES
from benchmark.common import digest, read_rows, save_rows

# Use the same scorer and album bootstrap as benchmark/score.py.
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from score import align, evaluate, paired, TARGET


def summarize(group, rows):
    traces = defaultdict(list)
    for r in rows:
        for name, t in r["aac"].items():
            traces["aac_" + name].append(t)
        for name in ("lattice", "zero"):
            traces["mp3_" + name].append(r["mp3"][name])
        for name in ("576", "1152"):
            traces["period_" + name].append((r["mp3"]["periodicity"] or {}).get(name))
    for name, all_rows in traces.items():
        valid = [r for r in all_rows if r]
        row = dict(group=group, probe=name, n=len(all_rows), available=len(valid))
        if valid:
            keys = (("peak", "random", "ratio") if name.startswith("period_")
                    else ("frames", "valid_fraction", "gap", "runner_gap", "hit_rate"))
            row["medians"] = {k: round(median(r[k] for r in valid), 8) for k in keys}
            if "neighbors" in valid[0]:
                row["neighbor_medians"] = {
                    k: round(median(r["neighbors"][k] for r in valid), 8)
                    for k in valid[0]["neighbors"]
                }
            else:
                row["offset_counts"] = Counter(r["offset"] for r in valid)
            if "rms_histogram" in valid[0]:
                row["rms_histogram"] = {
                    band: list(map(sum, zip(*(r["rms_histogram"][band] for r in valid))))
                    for band in valid[0]["rms_histogram"]
                }
        yield row


def compare(reference, probe):
    # Both inputs have already been aligned to the same manifest.
    changes = Counter(added_tp=0, lost_tp=0, added_fp=0, removed_fp=0,
                      added_high=0, lost_high=0, added_original=0, removed_original=0)
    union = []
    for (m, row, old), (_, _, new) in zip(reference, probe, strict=True):
        union.append((m, row, True if new is True else old))
        if (old is True) == (new is True):
            continue
        if m["truth"]:
            changes["added_tp" if new else "lost_tp"] += 1
            if m["group"] in TARGET:
                changes["added_high" if new else "lost_high"] += 1
        else:
            changes["added_fp" if new else "removed_fp"] += 1
            if m["group"] == "original":
                changes["added_original" if new else "removed_original"] += 1
    weights = dict(high_recall=TARGET, mp3_128={"mp3_128": 1}, original={"original": 1})
    return dict(changes=changes, **{
        mode: {k: paired(reference, candidate, w) for k, w in weights.items()}
        for mode, candidate in (("standalone", probe), ("union", union))
    })


def verified_pcm(manifest, predictions):
    return [(m, row, hit) for m, row, hit in align(manifest, predictions)
            if m["task"] == "pcm" and m["source_kind"] == "verified"]


def score_votes(manifest, joint, references):
    evaluate(manifest, joint)  # Includes split, truth, ID and content checks.
    base = {k: verified_pcm(manifest, rows) for k, rows in references.items()}
    pcm = verified_pcm(manifest, joint)
    for m, row, hit in pcm:
        votes = row.get("votes", {})
        if (votes.get("joint") is not hit
                or (votes and set(votes) != set(VOTES))
                or any(v is not None and type(v) is not bool for v in votes.values())):
            raise ValueError(f"Invalid votes for {m['id']}")
    for name in VOTES:
        rows = [(m, row, row.get("votes", {}).get(name)) for m, row, _ in pcm]
        by_group = defaultdict(lambda: dict(n=0, alerts=0, abstentions=0))
        for m, _, hit in rows:
            counts = by_group[m["group"]]
            counts["n"] += 1
            counts["alerts"] += hit is True
            counts["abstentions"] += hit is None
        yield dict(probe=name, groups=by_group,
                   comparisons={k: compare(ref, rows) for k, ref in base.items()})


def report(args):
    manifest = read_rows(args.manifest)
    references = {"lossprint": read_rows(args.lossprint), "time_frequency": read_rows(args.time_frequency)}
    if args.measurements:
        data = args.measurements
        output = args.results
        run = json.loads((data / "run.json").read_text())
        if run["manifest_sha256"] != digest(args.manifest):
            raise ValueError("Measurements from a different manifest")
        features = read_rows(data / "features.jsonl")
        joint = [predict(row) for row in features]
        grouped = defaultdict(list)
        for (m, _, _), row in zip(align(manifest, joint), features, strict=True):
            if m["id"] != row["id"]:
                raise ValueError("Expected features in manifest order")
            if m["task"] == "pcm" and m["source_kind"] == "verified" and row["status"] == "ok":
                grouped[m["group"]].append(row)
        scores = list(score_votes(manifest, joint, references))
        output.mkdir(parents=True, exist_ok=True)
        save_rows(output / "joint.jsonl", joint)
        save_rows(output / "signals.jsonl", (row for k, v in grouped.items() for row in summarize(k, v)))
        save_rows(output / "comparison.jsonl", scores)
        with (output / "run.json").open("x") as f:
            print(json.dumps(run, indent=2), file=f)
    else:
        joint = read_rows(args.results / "joint.jsonl")
        scores = list(score_votes(manifest, joint, references))
        if scores != read_rows(args.results / "comparison.jsonl"):
            raise ValueError("Comparison differs from committed results")
    for score in scores:
        for name, result in score["comparisons"].items():
            print(score["probe"], name, dict(result["changes"]), result["union"]["high_recall"])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest", type=Path)
    p.add_argument("lossprint", type=Path)
    p.add_argument("time_frequency", type=Path)
    p.add_argument("results", type=Path)
    p.add_argument("--measurements", type=Path, help="Write a fresh report from measure.py output")
    report(p.parse_args())
