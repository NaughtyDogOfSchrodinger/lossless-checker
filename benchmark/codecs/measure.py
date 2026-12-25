"""Measure features independently of reference verdicts or truth."""
import os

for variable in ("OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS", "OMP_NUM_THREADS", "VECLIB_MAXIMUM_THREADS"):
    os.environ[variable] = "1"

import argparse
import json
from pathlib import Path
import resource
import sys
import time

import soundfile as sf

from benchmark.common import digest, read_rows, save_rows
from benchmark.codecs.probe import extract


def scan(manifest, out):
    rows = read_rows(manifest)
    results = []
    elapsed = 0
    seconds = 0
    for row in rows:
        path = (manifest.parent / row["path"]).resolve()
        if not path.is_relative_to(manifest.resolve().parent) or digest(path) != row["sha256"]:
            raise ValueError(f"Unexpected input {row['id']}")
        result = dict(id=row["id"], sha256=row["sha256"])
        results.append(result)
        if row["task"] != "pcm":
            result.update(status="unsupported", reason="other_task")
            continue
        start = time.perf_counter()
        with sf.SoundFile(path) as f:
            if (f.channels, f.samplerate, len(f)) != (row["channels"], row["sample_rate"], row["frames"]):
                raise ValueError("Metadata differs from manifest")
            if f.samplerate not in (44100, 48000) or f.channels > 2 or len(f) < f.samplerate:
                result.update(status="unsupported", reason="outside_scope")
                continue
            audio = f.read(frames=int(14.5 * f.samplerate), always_2d=True).mean(axis=1)
            result.update(status="ok", **extract(audio, f.samplerate))
            seconds += len(audio) / f.samplerate
        elapsed += time.perf_counter() - start
    rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    out.mkdir(parents=True, exist_ok=True)
    save_rows(out / "features.jsonl", results)
    metadata = dict(seconds=elapsed, audio_seconds=seconds, realtime=seconds / elapsed if elapsed else None,
                    peak_rss_bytes=rss if sys.platform == "darwin" else rss * 1024,
                    manifest_sha256=digest(manifest), jobs=1, libsndfile=sf.__libsndfile_version__)
    with (out / "run.json").open("x") as f:
        print(json.dumps(metadata, indent=2), file=f)
    print(metadata)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest", type=Path)
    p.add_argument("out", type=Path)
    args = p.parse_args()
    scan(args.manifest, args.out)
