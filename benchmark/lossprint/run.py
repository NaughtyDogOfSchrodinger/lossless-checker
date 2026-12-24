"""Score all eligible PCM in a frozen partition, independent of baseline predictions."""

import argparse
import json
import platform
import resource
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

from benchmark.common import PROTOCOL, digest, read_rows, save_rows

SPEC = PROTOCOL["lossprint"]
THRESHOLD = SPEC["threshold"]
VERSION = "lossprint 1.1.0"


def windows(total, rate):
    """Reconstruct v1.1 src/audio.rs window_plan in frames, including its 15s edge case."""
    length = rate * 29 // 2
    if total <= length:
        return [(0, total)]
    lo, hi = 0.04 * total, 0.96 * total - length
    if hi <= lo:
        start = int(lo)
        return [(start, min(length, total - start))]
    step = (hi - lo) / 5
    return [(int(lo + i * step), length) for i in range(6)]


def coverage(plan, total):
    """Count overlapping intervals once."""
    covered = end = 0
    for start, length in plan:
        covered += start + length - max(start, end)
        end = start + length
    return covered / total if total else 0


def skip_reason(row):
    if row["task"] != "pcm":
        return "other_task"
    if Path(row["path"]).suffix.lower() not in {".wav", ".aif", ".aiff", ".flac"}:
        return "container"
    if row["channels"] not in (1, 2):
        return "channel_count"
    if not 8000 <= row["sample_rate"] <= 384000:
        return "sample_rate"
    if row["frames"] < 2 * row["sample_rate"]:
        return "too_short"
    return None


def parse_result(process, paths):
    """lossprint omits failed paths from stdout and exits nonzero even for mixed success."""
    remaining = set(paths)
    scores = {}
    for line in process.stdout.splitlines():
        obj = json.loads(line)
        path = obj["path"]
        if path not in remaining:
            raise ValueError("Unexpected or duplicate lossprint result")
        remaining.remove(path)
        p = obj["transcode_probability"]
        if type(p) not in (float, int) or not 0 <= p <= 1:
            raise ValueError("Invalid lossprint score")
        positive = p >= THRESHOLD
        if obj["verdict"] != ("transcode" if positive else "clean"):
            raise ValueError("CLI verdict does not match frozen threshold")
        scores[path] = dict(status="ok", reason=None, verdict="suspect" if positive else "clean",
                            transcode_probability=p, estimated_encoder=obj["encoder"],
                            estimated_bitrate_kbps=obj["bitrate_kbps"])
    if process.returncode and not remaining:
        raise ValueError("Unexpected lossprint process failure")
    for path in remaining:
        prefix = f"lossprint: {path}: "
        detail = next((s[len(prefix):] for s in process.stderr.splitlines() if s.startswith(prefix)), "")
        if detail.startswith("model inference failed"):
            reason = "inference"
        elif detail:
            reason = "decode"
        else:
            reason = "process" if process.returncode else "missing_output"
        scores[path] = dict(status="error", reason=reason, verdict=None)
    return scores


def scan(binary, manifest):
    if (SPEC["cli"], SPEC["model"]) != ("1.1", "1.0") or (
        subprocess.check_output([binary, "--version"], text=True).strip() != VERSION
    ):
        raise ValueError("Expected lossprint 1.1.0 with model 1.0")
    # Fail closed on stale or mismatched data. Only CLI inputs, never source paths,
    # are passed to the subprocess. No truth, group or baseline is used to select PCM.
    root = manifest.resolve().parent
    results, inputs = {}, {}
    for row in read_rows(manifest):
        key = row["id"]
        path = (root / row["path"]).resolve()
        if key in results or not path.is_relative_to(root) or digest(path) != row["sha256"]:
            raise ValueError(f"Invalid or duplicate input {key}")
        reason = skip_reason(row)
        out = dict(id=key, sha256=row["sha256"], duration=row["duration"], threshold=THRESHOLD,
                   status="unsupported", reason=reason, verdict=None)
        results[key] = out
        if reason is None:
            if str(path) in inputs:
                raise ValueError("Duplicate input path")
            inputs[str(path)] = out
            plan = windows(row["frames"], row["sample_rate"])
            out.update(planned_windows=plan, planned_coverage=coverage(plan, row["frames"]))

    command = [binary, "-o", "jsonl", "--jobs", str(PROTOCOL["jobs"]),
               "--threshold", str(THRESHOLD), "--"]
    paths = list(inputs)
    start = time.perf_counter()
    for i in range(0, len(paths), 128):
        batch = paths[i:i + 128]
        proc = subprocess.run([*command, *batch], capture_output=True, encoding="utf8")
        for path, score in parse_result(proc, batch).items():
            inputs[path].update(score)
    elapsed = time.perf_counter() - start
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    seconds = sum(r["duration"] for r in inputs.values() if r["status"] == "ok")
    run = dict(cli=VERSION, binary_sha256=digest(binary), binary_bytes=binary.stat().st_size,
               machine=platform.machine(), system=platform.system(), jobs=PROTOCOL["jobs"],
               model=SPEC["model"], threshold=THRESHOLD, manifest_sha256=digest(manifest),
               file_counts=Counter(r["reason"] or "ok" for r in results.values()),
               elapsed_seconds=elapsed, scored_seconds=seconds, realtime=seconds / elapsed,
               peak_rss_bytes=rss if sys.platform == "darwin" else rss * 1024)
    return list(results.values()), run


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--out", type=Path, help="defaults to the manifest directory")
    args = parser.parse_args()
    binary = args.binary.resolve()
    out = args.out or args.manifest.parent
    out.mkdir(parents=True, exist_ok=True)
    if (out / "model.jsonl").exists() or (out / "model-run.json").exists():
        parser.error("choose a fresh output directory")
    results, run = scan(binary, args.manifest)
    save_rows(out / "model.jsonl", results)
    with (out / "model-run.json").open("x") as f:
        print(json.dumps(run, indent=2), file=f)
    print(json.dumps(run))


if __name__ == "__main__":
    main()
