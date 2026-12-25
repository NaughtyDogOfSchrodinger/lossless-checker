"""Offline comparison of the streaming checker and the P0 release build."""

import argparse
import json
import math
import os
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import wave
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from common import PROTOCOL, digest, read_rows
from scan import scan

RATE = 44_100
FROZEN = Path(__file__).resolve().parents[1] / "results" / "dev"
CONTROLS = {
    "28.flac": (0, "0b021f2e8e8e70276b19e9d5435d2ee0856002d1fd92628ec7b5f9d8b5ce5f0a"),
    "49.flac": (-1, "c5bfb443cb6b08d0e5664a52aa2ffb7d290cf3f4362e7c00065d67d5e1211c36"),
}


def write_wav(path, duration, polarity):
    """Build a one-second integer PCM pattern and repeat it without buffering the track."""
    pattern = bytearray()
    for i in range(RATE):
        phase = math.tau * i / RATE
        low = int(16_000 * math.sin(1_000 * phase))
        high = int(8_000 * math.sin(20_500 * phase))
        pattern.extend(struct.pack("<h", low + high))
        if polarity:
            pattern.extend(struct.pack("<h", low + polarity * high))

    with wave.open(str(path), "wb") as out:
        out.setparams((2 if polarity else 1, 2, RATE, duration * RATE, "NONE", ""))
        for _ in range(duration):
            out.writeframesraw(pattern)


def timed_scan(binary, path, report):
    cmd = [binary, "check", path, "--jobs", str(PROTOCOL["jobs"]), "--json", report]
    start = time.perf_counter()
    with subprocess.Popen(cmd, stdout=subprocess.DEVNULL) as child:
        _, status, usage = os.wait4(child.pid, 0)
        elapsed = time.perf_counter() - start
        child.returncode = os.waitstatus_to_exitcode(status)
        if child.returncode:
            raise subprocess.CalledProcessError(child.returncode, cmd)
    rss = usage.ru_maxrss / (1024 ** 2 if sys.platform == "darwin" else 1024)
    row, = json.loads(report.read_text())["results"]
    if row["status"] != "ok":
        raise RuntimeError(row["reason"])
    return elapsed, rss, row


def synthetic(before, after):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        for seconds, polarity in [(1, 0), (1, 1), (1, -1), (60, -1), (600, -1)]:
            path = root / f"{seconds}-{polarity}.wav"
            write_wav(path, seconds, polarity)
            for label, binary in [("p0", before), ("stream", after)]:
                trials = 3 if seconds > 1 else 1
                runs = [timed_scan(binary, path, root / f"{path.stem}-{label}-{i}.json")
                        for i in range(trials)]
                elapsed, rss, rows = zip(*runs)
                cutoffs = [r["cutoff_hz"] for r in rows]
                if len(set(cutoffs)) != 1:
                    raise RuntimeError("Non-reproducible cutoff")
                if label == "stream" and abs(cutoffs[0] - 20_537) > RATE / 8192:
                    raise ValueError(f"High-frequency component lost: {path.name}")
                median = statistics.median(elapsed)
                yield dict(version=label, duration=seconds, polarity=polarity,
                           cutoff_hz=cutoffs[0], median_seconds=round(median, 4),
                           max_rss_mib=round(max(rss), 2), realtime=round(seconds / median, 1))


def controls(before, after, sqam):
    with tempfile.TemporaryDirectory() as directory:
        for name, (index, expected) in CONTROLS.items():
            if digest(sqam / name) != expected:
                raise ValueError(f"Unexpected SQAM source: {name}")
            _, _, a = timed_scan(before, sqam / name, Path(directory) / f"{name}-before.json")
            _, _, b = timed_scan(after, sqam / name, Path(directory) / f"{name}-after.json")
            band = b["stereo"]["bands"][index]
            r = band["correlation"]
            if r is None or r < 0.9 or a["verdict"] != "clean" or b["verdict"] != "clean":
                raise ValueError(f"High-correlation control failed: {name}")
            yield dict(track=name, low_hz=band["low_hz"], high_hz=band["high_hz"],
                       correlation=round(r, 5), previous=a["verdict"], current=b["verdict"])


def compare_dev(before, after, manifest):
    rows = read_rows(manifest)
    if rows != read_rows(FROZEN / "manifest.jsonl"):
        raise ValueError("Use the frozen development inputs")
    frozen = {r["id"]: r for r in read_rows(FROZEN / "baseline.jsonl")}
    previous, _ = scan(before, manifest.parent, rows)
    current, _ = scan(after, manifest.parent, rows)
    transitions = Counter()
    shifts, mono, changes = [], [], []
    alerts = {"original": [0, 0], "high_bitrate": [0, 0], "mp3_128": [0, 0]}
    for m, a, b in zip(rows, previous, current, strict=True):
        if a["status"] != b["status"] or a["valid_frames"] != b["valid_frames"]:
            raise ValueError(f"Decode changed: {m['id']}")
        if m["task"] != "pcm":
            continue
        if any(a[key] != frozen[m["id"]][key] for key in ("sha256", "status", "verdict", "cutoff_hz")):
            raise ValueError(f"P0 differs from the frozen PCM baseline: {m['id']}")
        transitions[f"{a['verdict']}->{b['verdict']}"] += 1
        if a["verdict"] != b["verdict"]:
            changes.append(dict(master=m["master"], group=m["group"],
                                previous=a["verdict"], current=b["verdict"],
                                previous_hz=a["cutoff_hz"], current_hz=b["cutoff_hz"]))
        group = "high_bitrate" if m["group"] in PROTOCOL["high_bitrate"] else m["group"]
        if group in alerts:
            for i, result in enumerate((a, b)):
                alerts[group][i] += int(result["verdict"] == "suspect")
        delta = b["cutoff_hz"] - a["cutoff_hz"]
        if m["channels"] == 1:
            if abs(delta) > m["sample_rate"] / 8192:
                raise ValueError(f"Mono shifted beyond one bin: {m['id']}")
            mono.append(abs(delta))
        shifts.append(abs(delta))
    return dict(files=len(rows), transitions=transitions, changes=changes, alerts=alerts,
                median_abs_hz=statistics.median(shifts), max_abs_hz=max(shifts),
                mono_count=len(mono), mono_max_abs_hz=max(mono))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--dev", type=Path)
    parser.add_argument("--sqam", type=Path, help="directory containing original SQAM FLAC files")
    args = parser.parse_args()
    before, after = args.before.resolve(), args.after.resolve()
    summary = {"jobs": PROTOCOL["jobs"], "rate": RATE, "synthetic": list(synthetic(before, after))}
    if args.dev:
        summary["dev"] = compare_dev(before, after, args.dev.resolve())
    if args.sqam:
        summary["controls"] = list(controls(before, after, args.sqam.resolve()))
    print(json.dumps(summary, indent=2))
