"""Collect a paired lossless-checker run on macOS or Linux."""

import argparse
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
from contextlib import nullcontext
from pathlib import Path

from common import PROTOCOL, digest, read_rows, save_rows


def scan(binary, root, rows, *, diagnostics=False):
    audio = root / "audio"
    expected = {row["path"] for row in rows}
    paths = {p.relative_to(root).as_posix() for p in audio.iterdir()}
    if paths != expected or len(rows) != len(paths):
        raise ValueError("Input directory must match manifest exactly")
    for row in rows:
        if digest(root / row["path"]) != row["sha256"]:
            raise ValueError(f"Input changed: {row['id']}")
    dsd = all(row["task"] == "dsd" for row in rows)
    if not dsd and any(row["task"] == "dsd" for row in rows):
        raise ValueError("Keep native DSD in its own directory and manifest")
    with tempfile.TemporaryDirectory() as tmp:
        dest = Path(tmp) / "scan.json"
        cmd = [binary, "check-dsd" if dsd else "check", audio,
               "--jobs", str(PROTOCOL["jobs"]), "--lang", "en"]
        cmd.extend(["--format", "json"] if dsd else ["--json", dest])
        if diagnostics and not dsd:
            cmd.append("--diagnostics")
        output = dest.open("xb") if dsd else nullcontext(subprocess.DEVNULL)
        start = time.monotonic()
        with output as out, subprocess.Popen(cmd, stdout=out) as proc:
            _, status, usage = os.wait4(proc.pid, 0)
            proc.returncode = os.waitstatus_to_exitcode(status)
            if proc.returncode:
                raise subprocess.CalledProcessError(proc.returncode, cmd)
        elapsed = time.monotonic() - start
        data = json.loads(dest.read_text())
    if dsd:
        data["results"].extend(data["errors"])
        for item in data["results"]:
            item["path"] = Path(item.pop("file")).relative_to(audio).as_posix()
            if item.get("status") in {"pass", "suspicious"}:
                item["verdict"] = item["status"]
                item["status"] = "ok"
    result = {"audio/" + item["path"]: item for item in data["results"]}
    if (set(result) != paths or len(data["results"]) != len(paths)
            or data.get("traversal_errors")):
        raise ValueError("Missing, extra or duplicate files in CLI output")
    for row in rows:
        item = result[row["path"]]
        item.update(id=row["id"], sha256=row["sha256"])
        item.setdefault("status", "error" if "error" in item else "ok")
        item.setdefault("verdict", None)
        del item["path"]
    duration = sum(r["duration"] for r in rows)
    timing = dict(seconds=elapsed, audio_seconds=duration, realtime=duration / elapsed,
                  peak_rss_bytes=usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024))
    return [result[r["path"]] for r in rows], timing


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--hardware", required=True, help="CPU and memory, no host names")
    parser.add_argument("--out", default="baseline", help="New result name inside partition")
    parser.add_argument("--pcm-only", action="store_true", help="Time a matched PCM-only batch")
    parser.add_argument("--repeat", type=int, default=2)
    args = parser.parse_args()
    if args.repeat < 1 or Path(args.out).name != args.out:
        parser.error("Invalid repeat or output name")
    root = args.manifest.parent
    rows = read_rows(args.manifest)
    runs = []
    reference = None
    with tempfile.TemporaryDirectory() as tmp:
        inputs = root
        if args.pcm_only:
            inputs = Path(tmp)
            (inputs / "audio").mkdir()
            rows = [r for r in rows if r["task"] == "pcm"]
            for row in rows:
                filename = Path(row["path"]).name
                if row["path"] != "audio/" + filename:
                    raise ValueError("Expected a flat audio directory")
                shutil.copyfile(root / row["path"], inputs / row["path"])
        for _ in range(args.repeat):
            results, timing = scan(args.binary.resolve(), inputs, rows)
            if reference is not None and results != reference:
                raise ValueError("Non-reproducible per-file result")
            runs.append(timing)
            reference = results
    metadata = dict(binary_sha256=digest(args.binary), jobs=PROTOCOL["jobs"],
                    pcm_only=args.pcm_only, hardware=args.hardware, system=platform.system(), arch=platform.machine(),
                    manifest_sha256=digest(args.manifest), runs=runs)
    save_rows(root / (args.out + ".jsonl"), reference)
    with (root / (args.out + ".run.json")).open("x") as f:
        print(json.dumps(metadata, indent=2), file=f)


if __name__ == "__main__":
    main()
