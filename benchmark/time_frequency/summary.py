"""Generate or verify the compact paired group tables from normalized predictions."""

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from common import read_rows
from score import evaluate

METHODS = ("cutoff", "shape", "sparsity", "combined")


def table(reports):
    columns = ("n", "tp", "fp", "tn", "fn", "negative_abstentions", "narrowed", "errors",
               "coverage", "recall", "fpr")
    rows = [["method", "group", *columns, "delta_pp", "lo95_pp", "hi95_pp"]]
    for method in ("baseline", *METHODS):
        report = reports[METHODS[0]] if method == "baseline" else reports[method]
        scores = report["baseline" if method == "baseline" else "candidate"]
        for name, item in scores.items():
            if name in ("synthetic", "unverified"):
                continue
            if name == "high_recall":
                item = {"recall": item}
            delta = report["paired"].get(name.removeprefix("pcm/")) if method != "baseline" else None
            bounds = (delta and delta["ci95_pp"]) or [None, None]
            rows.append([method, name, *(item.get(k) for k in columns),
                         delta and delta["delta_pp"], *bounds])

    def render(value):
        if value is None:
            return "NA"
        return f"{value:.6f}" if isinstance(value, float) else str(value)

    return "".join("\t".join(map(render, row)) + "\n" for row in rows)


def verify(split):
    src = HERE.parent / "results" / split
    out = HERE / "results" / split
    manifest = read_rows(src / "manifest.jsonl")
    baseline = read_rows(src / "baseline.jsonl")
    reports = {m: evaluate(manifest, baseline, read_rows(out / (m + ".jsonl"))) for m in METHODS}
    if (out / "groups.tsv").read_text() != table(reports):
        raise ValueError(f"{split} group table differs from the paired scores")


if __name__ == "__main__":
    for split in ("dev", "blind"):
        verify(split)
