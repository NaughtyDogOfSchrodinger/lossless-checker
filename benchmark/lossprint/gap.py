"""Demonstrate a missed local MP3 segment using only the development partition."""

import argparse
import json
import subprocess
import tempfile
import wave
from pathlib import Path

from benchmark.common import digest, read_rows, save_rows
from benchmark.lossprint.run import coverage, scan, windows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    pair = {r["group"]: r for r in read_rows(args.manifest)
            if r["master"] == "m40" and r["partition"] == "dev"}
    rate = 44100
    start, stop = 20 * rate, 25 * rate

    def pcm(group):
        row = pair[group]
        source = args.manifest.parent / row["path"]
        if digest(source) != row["sha256"] or (row["sample_rate"], row["channels"]) != (rate, 2):
            raise ValueError("Expected the frozen stereo development pair")
        return subprocess.check_output(["ffmpeg", "-v", "error", "-nostdin", "-i", source,
                                        "-f", "s16le", "-"]) * 9

    original = pcm("original")
    mp3 = pcm("mp3_320")[4 * start:4 * stop]
    spliced = original[:4 * start] + mp3 + original[4 * stop:]
    total = len(original) // 4
    plan = windows(total, rate)
    if original == spliced or any(s < stop and s + n > start for s, n in plan):
        raise ValueError("Expected a real edit entirely outside scored windows")
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        rows = []
        for name, data in [("original", original), ("spliced", spliced), ("isolated", mp3)]:
            path = root / (name + ".wav")
            with wave.open(str(path), "wb") as f:
                f.setparams((2, 2, rate, 0, "NONE", ""))
                f.writeframes(data)
            frames = len(data) // 4
            rows.append(dict(id=name, task="pcm", path=path.name, channels=2, sample_rate=rate,
                             frames=frames, duration=frames / rate, sha256=digest(path)))
        manifest = root / "gap.jsonl"
        save_rows(manifest, rows)
        results, _ = scan(args.binary.resolve(), manifest)
    print(json.dumps(dict(coverage=coverage(plan, total), planned_windows=plan,
                          probabilities={r["id"]: r["transcode_probability"] for r in results})))


if __name__ == "__main__":
    main()
