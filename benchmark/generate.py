"""Generate paired excerpts. All sources are local and opened read-only."""

import argparse
import csv
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

from common import PROTOCOL, check_split, digest, read_rows, save_rows

SQAM = Path(__file__).with_name("sqam.csv")
ENCODERS = {
    "mp3": ("libmp3lame", "mp3", [128, 192, 256, 320]),
    "aac": ("aac", "m4a", [128, 256, 320]),
    "opus": ("libopus", "opus", [128, 192, 256]),
}
EFFECTS = {
    "gain": "volume=-6dB",
    "eq": "equalizer=f=6000:t=q:w=1:g=-6",
    "lowpass": "firequalizer=gain='if(lt(f,15000),0,-100)':delay=0.01:zero_phase=on",
    "resample": "aresample=48000",
}


def ffmpeg(src, dest, *options):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-n", "-xerror", "-i", src,
                    "-map", "0:a:0", "-map_metadata", "-1", *options, dest], check=True)


def probe(path):
    cmd = ["ffprobe", "-v", "error", "-select_streams", "a:0", "-show_entries",
           "stream=duration_ts,time_base,sample_rate,channels,codec_name", "-of", "json", path]
    info = json.loads(subprocess.check_output(cmd))["streams"][0]
    rate = int(info["sample_rate"])
    if info["time_base"] != f"1/{rate}":
        raise ValueError(f"Unexpected time base: {path}")
    frames = int(info["duration_ts"])
    return dict(sample_rate=rate, channels=info["channels"], frames=frames,
                duration=frames / rate, codec=info["codec_name"])


def variants(source, root, scratch):
    meta = {k: source[k] for k in ("album", "master", "genre", "partition", "source_kind",
                                   "source_sha256")}
    info = probe(source["file"])
    if info["codec"] not in {"flac", "alac", "pcm_s16le", "pcm_s24le"} or info["sample_rate"] != 44100:
        raise ValueError("This recipe expects a lossless 44.1 kHz master")
    if source["channel"] not in {"both", "left"}:
        raise ValueError("Specify both or left")
    excerpt = ["-ss", source["start"], "-t", str(PROTOCOL["excerpt_seconds"])]
    if source["channel"] == "left":
        excerpt += ["-af", "pan=mono|c0=c0"]

    def target(group, ext="flac"):
        name = f"{source['master']}:{group}".encode()
        return root / "audio" / (hashlib.sha256(name).hexdigest()[:20] + "." + ext)

    def record(group, chain, truth=False, task="pcm", ext="flac"):
        path = target(group, ext)
        return dict(meta, id=path.stem, path=path.relative_to(root).as_posix(),
                    sha256=digest(path), group=group, chain=chain, truth=truth,
                    task=task, **probe(path))

    original = target("original")
    ffmpeg(source["file"], original, *excerpt, "-c:a", "flac")
    first = record("original", [excerpt])
    if first["duration"] != PROTOCOL["excerpt_seconds"]:
        raise ValueError(f"Excerpt too short: {source['master']}")
    yield first

    def controls(src, chain, prefix):
        for name, effect in EFFECTS.items():
            group = prefix + name
            opts = ["-af", effect]
            ffmpeg(src, target(group), *opts, "-c:a", "flac")
            yield record(group, chain + [opts], bool(prefix))

    yield from controls(original, [excerpt], "")
    up = ["-ar", "96000"]
    ffmpeg(original, target("up_96"), *up, "-c:a", "flac")
    yield record("up_96", [excerpt, up], True, "upsampling")

    for codec, (encoder, ext, rates) in ENCODERS.items():
        for kbps in rates:
            group = f"{codec}_{kbps}"
            opts = ["-c:a", encoder, "-b:a", f"{kbps}k"]
            if codec == "opus":
                opts += ["-ar", "48000", "-vbr", "off"]
            direct = group == "aac_256"
            encoded = target("direct_aac", ext) if direct else scratch / f"{group}.{ext}"
            ffmpeg(original, encoded, *opts)
            if direct:
                yield record("direct_aac", [excerpt, opts], True, "known_lossy", ext)
            # Trim encoder padding and put Opus back on the same time grid as its parent.
            decode = ["-af", f"aresample=44100,atrim=end_sample={first['frames']}"]
            ffmpeg(encoded, target(group), *decode, "-c:a", "flac")
            chain = [excerpt, opts, decode]
            row = record(group, chain, True)
            if row["frames"] != first["frames"]:
                raise ValueError(f"Frame count changed for {group}")
            yield row
            if group == "mp3_320":
                yield from controls(target(group), chain, group + "_")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sources", type=Path, help="Local master directory")
    parser.add_argument("output", type=Path, help="New, empty destination")
    parser.add_argument("--plan", type=Path, default=SQAM)
    parser.add_argument("--lame", required=True, help="Linked libmp3lame version")
    parser.add_argument("--opus", required=True, help="Linked libopus version")
    args = parser.parse_args()
    with args.plan.open(encoding="utf8") as f:
        sources = list(csv.DictReader(f))
    for s in sources:
        s["file"] = (args.sources / s["file"]).resolve(strict=True)
        s["source_sha256"] = digest(s["file"])
    check_split(sources)
    if args.plan.resolve() == SQAM.resolve():
        frozen = {r["master"]: r["source_sha256"] for part in ("dev", "blind")
                  for r in read_rows(SQAM.parent / "results" / part / "manifest.jsonl")}
        if {s["master"]: s["source_sha256"] for s in sources} != frozen:
            raise ValueError("Unexpected SQAM masters, verify the archive or supply a custom --plan")
    if not sources or len({s["master"] for s in sources}) != len(sources):
        raise ValueError("Expected one row per master")
    version = subprocess.check_output(["ffmpeg", "-version"], text=True).splitlines()
    versions = dict(ffmpeg=version[0], libavcodec=next(v for v in version if v.startswith("libavcodec")),
                    libmp3lame=args.lame, libopus=args.opus, protocol=digest(Path(__file__).with_name("protocol.json")))
    args.output.mkdir()
    for part in ("dev", "blind"):
        root = args.output / part
        rows = []
        for source in sources:
            if source["partition"] == part:
                print(part, source["master"], flush=True)
                (root / "audio").mkdir(parents=True, exist_ok=True)
                with tempfile.TemporaryDirectory(dir=root) as tmp:
                    rows.extend(variants(source, root, Path(tmp)))
        if rows:
            save_rows(root / "manifest.jsonl", rows)
            (root / "versions.json").write_text(json.dumps(versions, indent=2) + "\n")


if __name__ == "__main__":
    main()
