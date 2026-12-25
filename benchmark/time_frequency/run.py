"""Replay the frozen SQAM pilot and compare the four PCM rules on identical inputs."""

import argparse
import json
import sys
from pathlib import Path
from statistics import median

BENCH = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(BENCH))

from common import PROTOCOL, digest, read_rows, save_rows
from scan import scan
from score import evaluate
from summary import METHODS, table


def prediction(row, method, task):
    item = {k: row[k] for k in ("id", "sha256", "status", "verdict")}
    if item["status"] != "ok":
        return item
    if task == "upsampling" and method != "cutoff":
        value = row["diagnostics"]["upsampling"]["candidate"]
        alert = "upsampled"
    elif method == "cutoff":
        return item
    else:
        value = row["diagnostics"]["lossy_history"][method]
        alert = "suspect"
    if value is None:
        item.update(status="inconclusive", verdict=None)
    else:
        item["verdict"] = alert if value else "clean"
    return item


def features(rows, results, out):
    """Track medians give each master equal weight regardless of duration."""
    fields = ("mean_slope_db_per_khz", "mean_width_hz", "mean_drop_db", "edge_share",
              "local_entropy", "flatness", "low_fraction", "hole_fraction", "hole_area_hz_s",
              "longest_hole_s")
    groups = {}
    for m, r in zip(rows, results):
        if m["task"] == "pcm" and r["status"] == "ok":
            groups.setdefault(m["group"], []).append(r["diagnostics"]["lossy_history"])
    with (out / "features.tsv").open("x") as f:
        print("group", "metric", "available", "median", sep="\t", file=f)
        for name, tracks in sorted(groups.items()):
            for key in fields:
                xs = [t[key] for t in tracks if t[key] is not None]
                print(name, key, len(xs), f"{median(xs):.6f}" if xs else "NA", sep="\t", file=f)


def measure(binary, manifest, out):
    rows = read_rows(manifest)
    ref = BENCH / "results" / rows[0]["partition"]
    if digest(manifest) != digest(ref / "manifest.jsonl"):
        raise ValueError("The pilot must match the frozen #2 manifest")
    baseline = read_rows(ref / "baseline.jsonl")
    times = {"default": [], "diagnostics": []}
    previous = {}
    for enabled in (False, True, True, False):
        results, timing = scan(binary, manifest.parent, rows, diagnostics=enabled)
        if previous.setdefault(enabled, results) != results:
            raise ValueError("Per-file results changed on repeat")
        times["diagnostics" if enabled else "default"].append(timing)
    for default, detailed in zip(previous[False], previous[True]):
        if default != {k: v for k, v in detailed.items() if k != "diagnostics"}:
            raise ValueError("Diagnostics changed an ordinary result")

    out.mkdir(parents=True, exist_ok=True)
    features(rows, previous[True], out)
    reports = {}
    for method in METHODS:
        scores = [prediction(r, method, m["task"]) for r, m in zip(previous[True], rows)]
        reports[method] = report = evaluate(rows, baseline, scores)
        save_rows(out / (method + ".jsonl"), scores)
        with (out / (method + ".json")).open("x") as f:
            print(json.dumps(report, indent=2, allow_nan=False), file=f)
        print(method, report["paired"]["high_recall"])
    with (out / "groups.tsv").open("x") as f:
        f.write(table(reports))
    save_rows(out / "details.jsonl", previous[True])
    with (out / "run.json").open("x") as f:
        print(json.dumps(dict(jobs=PROTOCOL["jobs"], binary=digest(binary),
                              manifest=digest(manifest), runs=times), indent=2), file=f)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("manifest", type=Path)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    measure(args.binary.resolve(), args.manifest, args.out)
