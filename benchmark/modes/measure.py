"""Time the shipped CLI on the frozen pilot. Reports stay in a fresh local directory."""
import argparse
import json
import os
import platform
import subprocess
import sys
import time
from pathlib import Path

from benchmark.common import PROTOCOL, digest, read_rows, save_rows


def measure(binary, model, root, out):
    reference = Path(__file__).resolve().parents[1] / "results"
    hashes = {"checker_sha256": digest(binary), "model_cli_sha256": digest(model)}
    out.mkdir(parents=True, exist_ok=False)
    timings = []
    for split in ("dev", "blind"):
        src = root / split
        manifest = src / "manifest.jsonl"
        rows = read_rows(manifest)
        if (digest(manifest) != digest(reference / split / "manifest.jsonl")
                or {src / row["path"] for row in rows} != set((src / "audio").iterdir())
                or any(digest(src / row["path"]) != row["sha256"] for row in rows)):
            raise ValueError("Inputs must match the frozen manifest")
        for mode in ("fast", "deep", "forensic"):
            report = out / f"{split}-{mode}.json"
            cmd = [binary, "check", src / "audio", "--mode", mode, "--lang", "en",
                   "--json", report, "--jobs", str(PROTOCOL["jobs"])]
            if mode != "fast":
                cmd.extend(["--lossprint", model])
            start = time.monotonic()
            with subprocess.Popen(cmd, stdout=subprocess.DEVNULL) as child:
                _, status, usage = os.wait4(child.pid, 0)
                child.returncode = os.waitstatus_to_exitcode(status)
                if child.returncode:
                    raise subprocess.CalledProcessError(child.returncode, cmd)
            seconds = time.monotonic() - start
            data = json.loads(report.read_text())
            if (data["mode"] != mode or len(data["results"]) != len(rows)
                    or data["traversal_errors"]):
                raise ValueError("Incomplete scan")
            scored = sum(r["evidence"]["model"]["status"] == "ok" for r in data["results"]
                         if "evidence" in r)
            if mode != "fast" and scored != sum(row["task"] == "pcm" for row in rows):
                raise ValueError("Missing model scores")
            timing = dict(split=split, mode=mode, model_scored=scored, seconds=seconds,
                          files=len(rows), jobs=PROTOCOL["jobs"], system=platform.system(),
                          arch=platform.machine(), audio_seconds=sum(r["duration"] for r in rows),
                          peak_rss_bytes=usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
                          **hashes)
            timings.append(timing)
            print(timing, flush=True)
    save_rows(out / "timings.jsonl", timings)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("lossprint", type=Path)
    p.add_argument("pilot", type=Path)
    p.add_argument("out", type=Path)
    args = p.parse_args()
    measure(args.binary.resolve(), args.lossprint.resolve(), args.pilot, args.out)
