"""Compare matched results without fitting or selecting on predictions."""

import argparse
import json
import random
from collections import Counter, defaultdict
from statistics import quantiles

from common import PROTOCOL, check_split, read_rows

TARGET = PROTOCOL["high_bitrate"]
ALERT = {"pcm": "suspect", "upsampling": "upsampled", "dsd": "suspicious",
         "known_lossy": "known_lossy"}


def align(manifest, results):
    index = {r["id"]: r for r in results}
    if len(index) != len(results) or index.keys() != {m["id"] for m in manifest}:
        raise ValueError("Missing, extra or duplicate prediction IDs")
    paired = []
    for m in manifest:
        r = index[m["id"]]
        if m["sha256"] != r["sha256"]:
            raise ValueError(f"Content mismatch: {m['id']}")
        if m["task"] not in ALERT or type(m["truth"]) is not bool:
            raise ValueError("Invalid task or truth")
        status = r["status"]
        if status == "known_lossy" and m["task"] == "known_lossy":
            prediction = True
        elif status == "ok":
            valid = {"pass", "suspicious"} if m["task"] == "dsd" else {
                "suspect", "clean", "narrowed", "upsampled"
            }
            if r["verdict"] not in valid:
                raise ValueError(f"Invalid verdict: {m['id']}")
            prediction = r["verdict"] == ALERT[m["task"]]
        elif status in {"error", "partial", "unsupported", "inconclusive", "known_lossy"}:
            prediction = None
        else:
            raise ValueError(f"Invalid status: {status}")
        paired.append((m, r, prediction))
    return paired


def fraction(a, b):
    return a / b if b else None


def confusion(rows):
    positives = sum(m["truth"] for m, _, _ in rows)
    negatives = len(rows) - positives
    tp = sum(m["truth"] and hit is True for m, _, hit in rows)
    fp = sum(not m["truth"] and hit is True for m, _, hit in rows)
    tn = sum(not m["truth"] and hit is False for m, _, hit in rows)
    skipped = sum(hit is None for _, _, hit in rows)
    counts = Counter(r["status"] for _, r, _ in rows)
    return dict(n=len(rows), tp=tp, fp=fp, tn=tn, fn=positives - tp,
                negative_abstentions=negatives - tn - fp, statuses=counts,
                narrowed=sum(r["verdict"] == "narrowed" and hit is not None for _, r, hit in rows),
                errors=counts["error"] + counts["partial"],
                coverage=fraction(len(rows) - skipped, len(rows)),
                abstention=fraction(skipped, len(rows)), recall=fraction(tp, positives),
                fpr=fraction(fp, negatives))


def breakdown(rows):
    groups = defaultdict(list)
    for row in rows:
        m = row[0]
        if m["source_kind"] != "verified":
            continue
        groups[m["task"] + "/" + m["group"]].append(row)
        if m["task"] == "pcm":
            for key in ("genre", "channels"):
                groups[f"{key}/{m[key]}"].append(row)
    result = {k: confusion(v) for k, v in sorted(groups.items())}
    strata = [result.get("pcm/" + name) for name in TARGET]
    if all(s and s["recall"] is not None for s in strata):
        result["high_recall"] = sum(w * s["recall"] for w, s in zip(TARGET.values(), strata))
    else:
        result["high_recall"] = None
    # No truth-based metric may be computed from unknown provenance or fixtures.
    for kind in ("synthetic", "unverified"):
        result[kind] = Counter(r["verdict"] if hit is not None else r["status"]
                               for m, r, hit in rows if m["source_kind"] == kind)
    return result


def by_album(rows):
    # Numerator and denominator for each stratum in each independent cluster.
    albums = defaultdict(lambda: defaultdict(Counter))
    for m, _, hit in rows:
        if m["source_kind"] == "verified" and m["task"] == "pcm":
            counts = albums[m["album"]][m["group"]]
            counts["n"] += 1
            counts["hits"] += hit is True
    return albums


def paired(before, after, weights):
    """Album bootstrap, same draw for both detectors and all component rates."""
    a, b = by_album(before), by_album(after)
    keys = sorted(k for k in a if weights.keys() & a[k].keys())
    if not keys or any(not weights.keys() <= a[k].keys() for k in keys):
        return None
    strata = []
    for group, weight in weights.items():
        strata.append((weight, [(a[k][group]["n"], a[k][group]["hits"], b[k][group]["hits"])
                                for k in keys]))

    def rates(draw):
        old = new = 0.0
        for weight, counts in strata:
            n = total_a = total_b = 0
            for i in draw:
                size, x, y = counts[i]
                n += size
                total_a += x
                total_b += y
            old += weight * total_a / n
            new += weight * total_b / n
        return old, new, 100 * (new - old)

    indices = range(len(keys))
    old, new, delta = rates(indices)
    ci = None
    if len(keys) >= 2:
        spec = PROTOCOL["bootstrap"]
        rng = random.Random(spec["seed"])
        draws = [rates(rng.choices(indices, k=len(keys)))[2] for _ in range(spec["draws"])]
        q = quantiles(draws, n=40, method="inclusive")
        ci = [q[0], q[-1]]
    return dict(albums=len(keys), baseline=old, candidate=new, delta_pp=delta, ci95_pp=ci)


def evaluate(manifest, base, candidate=None):
    check_split(manifest)
    if (len({m["partition"] for m in manifest}) != 1
            or len({m["id"] for m in manifest}) != len(manifest)):
        raise ValueError("Use one nonempty partition with unique IDs")
    pairs = {(m["master"], m["task"], m["group"]) for m in manifest}
    if len(pairs) != len(manifest):
        raise ValueError("Duplicate master and variant")
    for m in manifest:
        if m["task"] == "pcm" and (m["group"] in TARGET or m["group"] in {"original", "mp3_128"}):
            if m["truth"] != (m["group"] != "original"):
                raise ValueError("Incorrect reference label")
    before = align(manifest, base)
    report = dict(partition=manifest[0]["partition"], n=len(manifest),
                  source_counts=Counter(m["source_kind"] for m in manifest),
                  baseline=breakdown(before))
    verified = [m for m in manifest if m["source_kind"] == "verified" and m["task"] == "pcm"]
    report["masters"] = len({m["master"] for m in verified})
    report["albums"] = len({m["album"] for m in verified})
    report["tasks"] = {t: sum(m["task"] == t and m["source_kind"] == "verified"
                              for m in manifest) for t in ALERT}
    by_master = defaultdict(set)
    for m in verified:
        by_master[m["master"]].add(m["group"])
    complete = bool(by_master) and all(TARGET.keys() <= groups for groups in by_master.values())
    if not complete:
        report["baseline"]["high_recall"] = None
    if candidate is None:
        return report
    after = align(manifest, candidate)
    report["candidate"] = breakdown(after)
    if not complete:
        report["candidate"]["high_recall"] = None
    report["paired"] = {}
    for group in sorted({m["group"] for m in verified}):
        report["paired"][group] = paired(before, after, {group: 1})
    report["paired"]["high_recall"] = paired(before, after, TARGET) if complete else None
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest")
    p.add_argument("baseline")
    p.add_argument("candidate", nargs="?")
    args = p.parse_args()
    result = evaluate(read_rows(args.manifest), read_rows(args.baseline),
                      read_rows(args.candidate) if args.candidate else None)
    print(json.dumps(result, indent=2, allow_nan=False))
