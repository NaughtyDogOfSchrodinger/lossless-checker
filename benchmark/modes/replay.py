"""Replay the published PCM comparisons and cross-check local CLI reports."""

import argparse
import json
from math import isclose
from pathlib import Path
import sys

from benchmark.common import PROTOCOL, check_split, read_rows
from benchmark.lossprint.run import coverage, windows
from benchmark.modes.rules import MODES, decide

HERE = Path(__file__).resolve().parent
BENCH = HERE.parent
sys.path.insert(0, str(BENCH))
from score import TARGET, align, confusion, evaluate, paired


def inputs(part):
    """Check every prediction ID and hash before restricting the comparison to PCM."""
    src = BENCH / "results" / part
    manifest = read_rows(src / "manifest.jsonl")
    if any(m["partition"] != part for m in manifest):
        raise ValueError(f"Unexpected partition in {part}")
    evaluate(manifest, read_rows(src / "baseline.jsonl"))
    spectral = BENCH / "time_frequency" / "results" / part
    paths = {
        "baseline": src / "baseline.jsonl",
        "fast": spectral / "cutoff.jsonl",
        "model": BENCH / "lossprint" / "results" / part / "model.jsonl",
        "combined": spectral / "combined.jsonl",
        "shape": spectral / "shape.jsonl",
        "sparsity": spectral / "sparsity.jsonl",
        "codec": BENCH / "codecs" / "results" / part / "joint.jsonl",
    }
    data = {name: align(manifest, read_rows(path)) for name, path in paths.items()}
    for name, rows in data.items():
        data[name] = [row for row in rows if row[0]["task"] == "pcm"
                      and row[0]["source_kind"] == "verified"]
    for m, row, hit in data["model"]:
        if row["status"] == "ok":
            plan = windows(m["frames"], m["sample_rate"])
            if (row["threshold"] != PROTOCOL["lossprint"]["threshold"]
                    or (row["transcode_probability"] >= row["threshold"]) != hit
                    or row["planned_windows"] != [list(w) for w in plan]
                    or not isclose(row["planned_coverage"], coverage(plan, m["frames"]))):
                raise ValueError(f"Model reference drift: {m['id']}")
    return manifest, data


def predict(data, mode):
    for i, (m, row, _) in enumerate(data["model"]):
        score = row["transcode_probability"] if row["status"] == "ok" else None
        hit = decide(mode, score, row.get("planned_coverage"), data["combined"][i][2],
                     shape=data["shape"][i][2], sparsity=data["sparsity"][i][2],
                     codec=data["codec"][i][2])
        # Scoring labels only. The CLI's processing status and DSP verdict are separate.
        item = dict(status="inconclusive" if hit is None else "ok",
                    verdict={True: "suspect", False: "clean", None: None}[hit])
        yield m, item, hit


def groups(rows, detail):
    yield "all", rows, None
    yield "high_rate", [r for r in rows if r[0]["group"] in TARGET], TARGET
    names = sorted({m["group"] for m, _, _ in rows}) if detail else ("original", "mp3_128")
    for name in names:
        yield name, [r for r in rows if r[0]["group"] == name], {name: 1}
    if detail:
        for key in ("genre", "channels"):
            for value in sorted({m[key] for m, _, _ in rows}):
                yield f"{key}/{value}", [r for r in rows if r[0][key] == value], None


def table(data):
    fields = ("n", "tp", "fp", "tn", "fn", "narrowed", "negative_abstentions",
              "coverage", "recall", "fpr")
    lines = [["rule", "group", *fields, "abstentions", "delta_pp", "lo95_pp", "hi95_pp"]]
    for name in ("baseline", "fast", "model", "combined", "codec", *MODES):
        rows = list(predict(data, name)) if name in MODES else data[name]
        detail = name in ("baseline", "fast", "deep", "forensic")
        for group, subset, weights in groups(rows, detail):
            scores = confusion(subset)
            stats = None
            if weights and name != "baseline":
                stats = paired(data["baseline"], rows, weights)
                if not stats:
                    raise ValueError(f"Incomplete paired group {group}")
                if group == "high_rate":
                    scores["recall"] = stats["candidate"]
            lines.append([name, group, *(scores[k] for k in fields),
                          sum(hit is None for _, _, hit in subset), stats and stats["delta_pp"],
                          *((stats and stats["ci95_pp"]) or [None, None])])

    def display(x):
        if x is None:
            return "NA"
        return f"{x:.6f}" if isinstance(x, float) else str(x)

    return "".join("\t".join(map(display, row)) + "\n" for row in lines)


def gaps(plan, frames):
    start = 0
    for first, length in sorted(plan):
        if first > start:
            yield [start, first - start]
        start = max(start, first + length)
    if frames > start:
        yield [start, frames - start]


def compare(part, mode, path):
    """Match CLI JSON from the pilot audio folder, or from its PCM-only subset."""
    if mode not in ("fast", "deep", "forensic"):
        raise ValueError("Expected fast, deep or forensic")
    manifest, data = inputs(part)
    report = json.loads(Path(path).read_text(encoding="utf8"))
    actual = {r["path"]: r for r in report["results"]}
    pcm = {Path(m["path"]).name for m, _, _ in data["fast"]}
    all_files = {Path(m["path"]).name for m in manifest}
    if (set(actual) not in (pcm, all_files) or len(actual) != len(report["results"])
            or report["scanned"] != len(actual) or report.get("traversal_errors")
            or report.get("mode", "fast") != mode
            or report["schema_version"] != (2 if mode == "fast" else 3)):
        raise ValueError("Unexpected schema, traversal errors or file set")
    decisions = data["fast"] if mode == "fast" else predict(data, mode)
    for (m, reference, _), (_, model, _), (_, _, hit) in zip(
            data["fast"], data["model"], decisions, strict=True):
        row = actual[Path(m["path"]).name]
        if (row["status"] != reference["status"] or row["verdict"] != reference["verdict"]
                or row["valid_frames"] != m["frames"]):
            raise ValueError(f"DSP mismatch: {m['id']}")
        if mode == "fast":
            continue
        evidence = row["evidence"]
        out = evidence["model"]
        decision = {True: "alert", False: "no_signal", None: "abstain"}[hit]
        family = model["estimated_encoder"]
        expected = dict(status="ok", estimated_encoder="aac" if family == "ffmpeg_aac" else family,
                        planned_windows=model["planned_windows"],
                        unsampled_ranges=list(gaps(model["planned_windows"], m["frames"])))
        for key, value in expected.items():
            if out[key] != value:
                raise ValueError(f"{key} mismatch: {m['id']}")
        for key, value in (("score", model["transcode_probability"]),
                           ("estimated_bitrate_kbps", model["estimated_bitrate_kbps"]),
                           ("planned_coverage", model["planned_coverage"])):
            if out[key] != value and (out[key] is None or value is None or
                                      not isclose(out[key], value, rel_tol=1e-6, abs_tol=1e-8)):
                raise ValueError(f"{key} mismatch: {m['id']}")
        if evidence["history"]["decision"] != decision:
            raise ValueError(f"History mismatch: {m['id']}, expected {decision}")
    print(f"{part}: {len(pcm)} PCM reports match {mode}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--write", type=Path, help="Write fresh tables to a new directory")
    options.add_argument("--compare", nargs=3, metavar=("PART", "MODE", "REPORT"))
    args = parser.parse_args()
    if args.compare:
        if args.compare[0] not in ("dev", "blind"):
            parser.error("Use dev or blind")
        compare(*args.compare)
        return
    splits = {part: inputs(part) for part in ("dev", "blind")}
    check_split([m for manifest, _ in splits.values() for m in manifest])
    if args.write:
        args.write.mkdir(parents=True)
    for part, (_, data) in splits.items():
        result = table(data)
        if args.write:
            with (args.write / f"{part}.tsv").open("x") as file:
                file.write(result)
        elif (HERE / "results" / f"{part}.tsv").read_text() != result:
            raise ValueError(f"{part} replay differs from committed results")
        print(f"{part}: {len(data['fast'])} verified PCM rows")


if __name__ == "__main__":
    main()
