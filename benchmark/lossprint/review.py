"""List divergent alerts and unscored PCM after predictions have been frozen."""

import argparse
import json

from benchmark.common import read_rows


def indexed(rows):
    result = {(r["id"], r["sha256"]): r for r in rows}
    if len({key for key, _ in result}) != len(rows):
        raise ValueError("Duplicate IDs")
    return result


def review(manifest, base, model):
    inputs, before, after = map(indexed, (manifest, base, model))
    if inputs.keys() != before.keys() or inputs.keys() != after.keys():
        raise ValueError("Input sets or hashes differ")
    for key, row in inputs.items():
        if row["task"] != "pcm":
            continue
        a, b = before[key], after[key]
        if a["status"] != "ok" or b["status"] != "ok":
            outcome = "unscored"
        elif (a["verdict"] == "suspect") == (b["verdict"] == "suspect"):
            continue
        else:
            outcome = "baseline_only" if a["verdict"] == "suspect" else "model_only"
        yield dict(id=row["id"], master=row["master"], group=row["group"], outcome=outcome,
                   source_kind=row["source_kind"], truth=row["truth"], baseline=a["verdict"],
                   cutoff_hz=a.get("cutoff_hz"), model=b["verdict"], reason=b.get("reason"),
                   transcode_probability=b.get("transcode_probability"))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest")
    p.add_argument("baseline")
    p.add_argument("model")
    args = p.parse_args()
    for item in review(*map(read_rows, (args.manifest, args.baseline, args.model))):
        print(json.dumps(item))
