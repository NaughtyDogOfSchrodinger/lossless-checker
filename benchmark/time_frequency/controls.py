"""Matched rate-conversion and history controls, separate from the SQAM score."""

import argparse
import json
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from common import digest, save_rows
from generate import ffmpeg, probe
from scan import scan

HASHES = {
    "aria": "704caedb941d4263744a001c4d502ee3d5be69da4d50a62b8f3fe760776d3e61",
    "30": "99514f37a0cacb68e129c29a235230848f188353349c12a8ceb64f2c5d25283b",
    "31": "e90309f1c60f76d6b0a05fe273c2be88b449bebaa2ec3fa91aa4edcefb256575",
}


def synth(path, source):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-n", "-f", "lavfi",
                    "-i", source, "-sample_fmt", "s32", path], check=True)


def generate(root, aria, sqam):
    for name, sha in HASHES.items():
        if digest(aria if name == "aria" else sqam / (name + ".flac")) != sha:
            raise ValueError("Unexpected control source: " + name)
    audio = root / "audio"
    audio.mkdir()
    rows = []

    def add(master, chain, src, *args, up=False, lossy=False):
        key = master + "-" + chain
        dest = audio / (key + ".flac")
        if args:
            ffmpeg(src, dest, *args, "-sample_fmt", "s32")
        else:
            shutil.copyfile(src, dest)
        rows.append(dict(id=key, path="audio/" + dest.name, master=master, chain=chain,
                         task="control", up=up, lossy=lossy, sha256=digest(dest), **probe(dest)))
        return dest

    for master in ("30", "31"):
        add(master, "original", sqam / (master + ".flac"))
    tone = root / "tone.flac"
    synth(tone, "sine=f=1000:r=44100:d=6")
    add("tone", "original", tone)

    for name, rate in (("aria", 96000), ("noise96", 96000), ("noise192", 192000)):
        if name == "aria":
            native = aria
        else:
            native = root / (name + ".flac")
            synth(native, f"anoisesrc=r={rate}:d=6:a=0.25:seed=812")
            add(name, "gradual", native, "-af", "lowpass=f=10000,lowpass=f=10000")
        add(name, "original", native)
        if rate == 96000:
            add(name, "96-to-192", native, "-ar", "192000", up=True)
            add(name, "96-to-192-long", native, "-af",
                "aresample=192000:filter_size=256", up=True)
        for low, codec, enc, bitrate in [(44100, "mp3", "libmp3lame", "320k"),
                                          (48000, "m4a", "aac", "256k")]:
            down = root / f"{name}-{low}.flac"
            ffmpeg(native, down, "-ar", str(low), "-sample_fmt", "s32")
            if low == 44100:
                # A sharp low-pass alone is not evidence of perceptual coding.
                add(name, "filter-only", down, "-af",
                    "firequalizer=gain_entry='entry(0,0);entry(16000,0);entry(16200,-95)'")
            coded = down.with_suffix("." + codec)
            ffmpeg(down, coded, "-c:a", enc, "-b:a", bitrate)
            for high in ("96000", "192000"):
                up = add(name, f"{low}-to-{high}", down, "-ar", high, up=True)
                # Additional engineering check for sensitivity to transition width.
                add(name, f"{low}-to-{high}-long", down, "-af",
                    f"aresample={high}:filter_size=256", up=True)
                add(name, f"{low}-{enc}-to-{high}", coded, "-ar", high, up=True, lossy=True)
                if name == "noise96" and low == 44100 and high == "96000":
                    hiss = ("anoisesrc=r=96000:d=6:a=0.02:seed=951,highpass=f=30000[h];"
                            "[in][h]amix=inputs=2:duration=first:normalize=0[out]")
                    add(name, "up-with-hiss", up, "-af", hiss, up=True)
    return rows


def score(rows, truth, method):
    counts = Counter()
    for row in rows:
        value = row[method]
        label = ("positive" if row[truth] else "negative") + "_abstentions"
        if value is not None:
            label = ("t" if value == row[truth] else "f") + ("p" if value else "n")
        counts[label] += 1
    return dict(counts)


def run(binary, aria, sqam, out):
    with tempfile.TemporaryDirectory() as tmp:
        rows = generate(Path(tmp), aria, sqam)
        results, timing = scan(binary, Path(tmp), rows, diagnostics=True)
    for row, result in zip(rows, results):
        if result["status"] != "ok" or result["id"] != row["id"]:
            raise ValueError("Control failed: " + row["id"])
        history = result["diagnostics"]["lossy_history"]
        up = result["diagnostics"]["upsampling"]
        row.update(cutoff=result["cutoff_hz"], extension_db=result.get("hires_ext_db"),
                   legacy=result["verdict"] == "upsampled" if row["sample_rate"] > 48000 else None,
                   edge=up["candidate"], edges=up["edges"], edge_skip=up["reason"],
                   history_skip=history["reason"], **{k: history[k] for k in
                   ("shape", "sparsity", "combined", "valid", "dominant_edge_hz")})
    summary = {}
    for subset, group in [("piano", ["aria"]), ("percussion", ["30", "31"]),
                          ("synthetic", ["noise96", "noise192", "tone"])]:
        selected = [r for r in rows if r["master"] in group]
        hires = [r for r in selected if r["sample_rate"] > 48000]
        summary[subset] = dict(
            upsampling={m: score(hires, "up", m) for m in ("legacy", "edge")},
            history={m: score(selected, "lossy", m) for m in ("shape", "sparsity", "combined")})
    out.mkdir(parents=True, exist_ok=True)
    save_rows(out / "controls.jsonl", rows)
    with (out / "controls.json").open("x") as f:
        print(json.dumps(dict(summary=summary, timing=timing, binary=digest(binary)), indent=2), file=f)
    print(summary)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("aria", type=Path)
    p.add_argument("sqam", type=Path)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    run(args.binary.resolve(), args.aria, args.sqam, args.out)
