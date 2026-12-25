"""Fixed negative, independent encoder and paired robustness controls for #7."""

import argparse
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import numpy as np
from scipy.signal import butter, resample_poly, sosfilt
import soundfile as sf

from benchmark.common import digest, read_rows, save_rows
from benchmark.codecs.probe import extract
from benchmark.codecs.rules import decide


SQAM = {
    "30": "99514f37a0cacb68e129c29a235230848f188353349c12a8ceb64f2c5d25283b",
    "31": "e90309f1c60f76d6b0a05fe273c2be88b449bebaa2ec3fa91aa4edcefb256575",
    "40": "776de68b7c4c56c04cfd3e6a30cae73816cc351834826fc67c0c47d3c94dfc6c",
    "44": "7fc632e21c41ae1a941ecaf46c44dbd1a9813a4317ccfd5eee06027d33d5ffab",
}
RATE = 44100
FFMPEG = ["ffmpeg", "-nostdin", "-n", "-v", "error"]


def inspect(source, group, effect, pcm, rate=RATE):
    features = extract(pcm, rate)
    traces = {k: v for k, v in features["aac"].items() if v}
    best = max(traces, key=lambda name: traces[name]["gap"], default=None)
    zero = features["mp3"]["zero"]
    period = features["mp3"]["periodicity"] or {}
    high = sosfilt(butter(8, 16000, "high", fs=rate, output="sos"), pcm)
    return dict(source=source, group=group, effect=effect, votes=decide(features),
                high_dbfs=round(10 * np.log10(max(1e-20, np.mean(high ** 2))), 2),
                aac_window=best, aac_gap=round(traces[best]["gap"], 6) if best else None,
                mp3_gap=round(zero["gap"], 6) if zero else None,
                ratios={k: round(v["ratio"], 5) for k, v in period.items()})


def synthetic():
    scale = np.arange(RATE * 8) / RATE
    yield "997Hz", .2 * np.sin(2 * np.pi * 997 * scale)
    noise = np.random.default_rng(20261224).standard_normal(len(scale))
    yield "120bpm", .1 * noise * np.exp(-25 * np.mod(scale, .5))


def encoders(sqam, apple):
    for number, expected in SQAM.items():
        src = sqam / f"{number}.flac"
        if digest(src) != expected:
            raise ValueError(f"Unexpected SQAM source {number}")
        pcm, rate = sf.read(src, start=RATE, frames=8 * RATE)
        if rate != RATE or pcm.shape != (8 * RATE, 2):
            raise ValueError(f"Unexpected dimensions for {number}")
        yield inspect(number, "original", "none", pcm.mean(axis=1))
        for kbps in (128, 256, 320):
            with TemporaryDirectory() as temp:
                name = f"{number}-{kbps}.m4a"
                files = {"aac": Path(temp) / name}
                subprocess.run(FFMPEG + ["-i", src, "-ss", "1", "-t", "8", "-map_metadata", "-1",
                                         "-c:a", "aac", "-b:a", f"{kbps}k", files["aac"]], check=True)
                if apple:
                    files["aac_at"] = apple / name
                for encoder, path in files.items():
                    profile = subprocess.check_output([
                        "ffprobe", "-loglevel", "error", "-select_streams", "a:0", "-show_entries",
                        "stream=codec_name,profile,sample_rate,channels", "-of", "csv=p=0", path
                    ], text=True).strip()
                    if profile != f"aac,LC,{RATE},2":
                        raise ValueError(f"Unexpected encoder output {profile}")
                    raw = subprocess.check_output(FFMPEG + ["-i", path, "-t", "8", "-f", "f32le", "-"])
                    decoded = np.frombuffer(raw, dtype="<f4").reshape(-1, 2)
                    if decoded.shape != pcm.shape:
                        raise ValueError("Unexpected decoded length")
                    result = inspect(number, f"{encoder}_{kbps}", "none",
                                     decoded.mean(axis=1, dtype=np.float64))
                    yield dict(result, encoded_sha256=digest(path))


def effects(pcm):
    yield "none", pcm, RATE
    for n in (32, 137):
        yield f"cut_{n}", pcm[n:], RATE
    yield "gain", pcm * 10 ** (-6 / 20), RATE
    noise = np.random.default_rng(20261224).standard_normal(len(pcm))
    yield "noise", pcm + .001 * noise, RATE
    yield "resample", resample_poly(pcm, 160, 147), 48000
    # Linear-phase high shelf proxy and synthetic high-band refill.
    shelf = butter(6, 12000, "high", fs=RATE, output="sos")
    high = sosfilt(shelf, sosfilt(shelf, pcm)[::-1])[::-1]
    yield "shelf", pcm + high, RATE
    refill = sosfilt(butter(12, 16000, "high", fs=RATE, output="sos"), noise)
    yield "refill", pcm + .001 * refill / refill.std(), RATE


def paired(manifest):
    for row in read_rows(manifest):
        if row["partition"] != "dev":
            raise ValueError("Supplementary controls require development sources")
        if row["task"] != "pcm" or row["group"] not in ("original", "aac_256", "mp3_320"):
            continue
        path = (manifest.parent / row["path"]).resolve()
        if not path.is_relative_to(manifest.resolve().parent) or digest(path) != row["sha256"]:
            raise ValueError(f"Unexpected source {row['id']}")
        audio, rate = sf.read(path, always_2d=True)
        if rate != RATE:
            raise ValueError("Expected 44.1 kHz")
        for name, pcm, rate in effects(audio.mean(axis=1)):
            yield inspect(row["master"], row["group"], name, pcm, rate)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("sqam", type=Path)
    p.add_argument("dev_manifest", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--apple", type=Path, help="Optional folder of AudioToolbox encodes")
    args = p.parse_args()
    rows = [inspect(name, "synthetic", "none", pcm) for name, pcm in synthetic()]
    rows.extend(encoders(args.sqam, args.apple))
    rows.extend(paired(args.dev_manifest))
    save_rows(args.out, rows)
