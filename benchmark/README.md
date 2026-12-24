# Paired compression-history benchmark

The [frozen scanner](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/tree/29d1480b126a060c08f94f95594bcad7394e802d)
flagged 20 of 65 high-bitrate round trips and 4 of their 13 original excerpts on the
holdout. The **same four masters** triggered the strong alert on their originals
and all five high-rate versions. The cutoff test alone gave little information about
compression history in this group. A clean verdict cannot establish provenance.

## Inspect the results offline

Run from the repository root with Python 3.10+ and its standard library.
No audio, model, user paths or network access are needed to recompute metrics.

```sh
python3 -m unittest discover -s benchmark -v
for part in dev blind; do
  d=benchmark/results/$part
  python3 benchmark/score.py "$d/manifest.jsonl" "$d/baseline.jsonl"
done
```

The [development](results/dev/) and [holdout](results/blind/) directories contain the
anonymous manifests, per-file predictions, tool versions and timings. Each row below
counts **strong alerts**. Each group contains one example per master. The last column
shows the separate weak tier on the holdout.

| Transformation | Dev / 7 | Blind / 13 | Blind narrowed / 13 |
| --- | ---: | ---: | ---: |
| Original | 5 | 4 | 1 |
| Gain only | 5 | 4 | 1 |
| EQ only | 5 | 4 | 1 |
| Low-pass only | 7 | 13 | 0 |
| Resample only, 48 kHz | 5 | 4 | 1 |
| MP3 128 | 7 | 12 | 0 |
| MP3 192 | 5 | 4 | 8 |
| MP3 256 | 5 | 4 | 2 |
| MP3 320 | 5 | 4 | 1 |
| AAC 128 | 6 | 6 | 6 |
| AAC 256 | 6 | 4 | 1 |
| AAC 320 | 5 | 4 | 1 |
| Opus 128 | 4 | 1 | 2 |
| Opus 192 | 5 | 4 | 1 |
| Opus 256 | 6 | 4 | 1 |
| MP3 320 then gain | 5 | 4 | 1 |
| MP3 320 then EQ | 5 | 4 | 1 |
| MP3 320 then low-pass | 7 | 13 | 0 |
| MP3 320 then resample | 5 | 4 | 1 |

All 380 ordinary PCM files produced a verdict with no processing errors or abstentions.
The old scanner has no abstention state. Separate tasks yielded 20/20 upsampling
detections at 96 kHz and 0/20 explicit codec identifications for direct AAC in M4A.
The latter still got spectral verdicts from the old scanner. There are **zero verified
DSD references**. Keep native DSD tests and calibration separate from PCM scores.

Two independent generations matched all 420 hashes. Two scans produced identical
per-file JSONL, including all cutoffs. A separate PCM-only run agreed on every common
row. Timings below cover the full scans with one worker on an Apple M3 Pro, 12 cores,
18 GiB, macOS arm64, Rust 1.96.0 release build. Child wall time includes startup and
reporting. Data preparation and validation are excluded. Peak RSS is the maximum
across runs. See `pcm.run.json` for the comparable PCM-only cost.

| Split | Files | Seconds | Audio seconds / second | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Development | 147 | 1.94 / 1.40 | 1,099 / 1,522 | 350.5 MiB |
| Blind | 273 | 2.74 / 4.36 | 1,443 / 908 | 355.8 MiB |

## Source and split

Obtain the [EBU SQAM FLAC archive](https://qc.ebu.io/testmaterials/523/) for local
research and testing under the [EBU terms](https://tech.ebu.ch/publications/sqamcd).
The [handbook, pp. 8–12](https://tech.ebu.ch/docs/tech/tech3253.pdf) documents
studio recordings, analogue material and direct transfers from original CDs.
The archive is a distribution compilation. The grouping unit for transferred
excerpts is the **original album**, identified by the handbook's source notes.
Development groups the SQAM instruments, vocal sessions and older analogue item 68
conservatively into one cluster. Blind uses only transfers from separate 1980s
CDs. Tracks 56 and 57 share one source album and always travel together.
One left channel per split supplies mono controls. Other excerpts are stereo.
See [the exact track, start, channel and cluster assignments](sqam.csv).

[The protocol](protocol.json) and split were committed before scoring. This is a
small pilot with 13 blind masters in 12 album clusters, mostly classical and vocal
music. Short excerpts, derived mono, few pop recordings and one encoder per family
limit generalization. It cannot resolve a one-point population false-alert budget.
The data are now public test cases. Reserve fresh masters and albums before testing
any method tuned using these results. The development scores cannot fill those gaps.

## Generate and repeat

Use macOS or Linux, Cargo, FFmpeg with libmp3lame, native AAC and libopus, and
ffprobe. The measured versions are in [versions.json](results/blind/versions.json).
Set the library versions below to the ones linked by your FFmpeg build.
The following example starts from the downloaded ZIP and a checkout with history.
Use a fresh work directory on every run. After caching Cargo dependencies the entire
experiment runs offline.

```sh
set -eu
w=$(mktemp -d)
zip=/absolute/path/to/SQAM.FLAC.zip
expected=$(python3 -c 'import json; print(json.load(open("benchmark/protocol.json"))["sqam_zip_sha256"])')
printf '%s  %s\n' "$expected" "$zip" | shasum -a 256 -c -
unzip -q "$zip" '*.flac' -d "$w/input"
git worktree add --detach "$w/reference" 29d1480b126a060c08f94f95594bcad7394e802d
(cd "$w/reference" && cargo build --release --locked --offline)
bin="$w/reference/target/release/lossless-checker"
python3 benchmark/generate.py "$w/input" "$w/pilot" --lame 3.100 --opus 1.5.2
for part in dev blind; do
  d="$w/pilot/$part"
  python3 benchmark/scan.py "$bin" "$d/manifest.jsonl" --hardware "Apple M3 Pro, 12 cores, 18 GiB"
  python3 benchmark/scan.py "$bin" "$d/manifest.jsonl" --hardware "Apple M3 Pro, 12 cores, 18 GiB" --pcm-only --out pcm
  cmp "$d/manifest.jsonl" "benchmark/results/$part/manifest.jsonl"
  cmp "$d/baseline.jsonl" "benchmark/results/$part/baseline.jsonl"
done
```

Use your own hardware label. Different encoder builds may produce different bytes.
Regenerate **both** predictions on those new inputs if a hash differs. Use
`--out candidate` with the new checker binary, then run
`python3 benchmark/score.py "$d/manifest.jsonl" "$d/baseline.jsonl" "$d/candidate.jsonl"`.
Scan every eligible input, including baseline clean files. Keep truth and source
identifiers out of the audio directory. No application changes or audio uploads
are needed.

### Manifest and metrics

- A private `--plan` CSV follows [sqam.csv](sqam.csv). The default verifies source
  hashes against the frozen manifests. Supply opaque album and master IDs and use
  `unverified` for unknown chains. An album ID, master ID or identical source file
  in two splits aborts generation. Only `verified` material enters accuracy metrics.
  Synthetic and unverified files get distribution counts. Never commit private
  plans, recordings or generated audio.
- Each JSONL row has the split, genre, source kind, album and master IDs, source
  and output SHA-256, file ID, relative path, channels, rate, frames, duration,
  codec, transformation group, ordered FFmpeg options, task and boolean truth.
  The recipe strips tags, cuts 14.5 s to FLAC and encodes each variant from that
  same parent. CBR Opus uses 48 kHz. Decoding returns to 44.1 kHz and drops
  trailing padding. Effects are applied separately to the parent and MP3 320
  round trip. The 15 kHz FIR adds 20 ms to filtered clips.
- Each detector must return a unique row per ID with matching SHA-256, `status`
  and `verdict` (null on abstention). Results align by identity, independent of
  order. For ordinary PCM, `truth=true` means a lossy round trip. Only `suspect`
  counts as a strong alert. Abstentions and failures on positives count as misses.
  A negative abstention earns no true negative. FPR divides false alerts by all
  valid negatives. The script reports TP, FP, TN, FN, abstentions, coverage, errors
  and narrowed counts by transformation, genre and channels. Undefined rates are null.
- For other tasks, truth means an explicitly lossy codec, upsampling or suspicious
  native DSD respectively. Hits require `known_lossy` status, `upsampled` or
  `suspicious` verdict. Put DSF/DFF files in a separate flat `audio/` directory
  with a `task=dsd` manifest to invoke `check-dsd`. Synthetic stream regressions
  can be run with `cargo test --locked synthetic_`.
- High-bitrate recall averages MP3 320, AAC 256/320 and Opus 192/256 with 20%
  weight each. An incomplete target grid yields null. For each PCM group the paired
  statistic is the change in alert rate in percentage points (recall for round trips,
  FPR for controls). Draw whole albums with replacement 5,000 times using seed
  20261224, retaining both detectors and every derivative of each sampled album.
  Report the 2.5th and 97.5th percentiles. One cluster gives no interval.
  Proposed default-change gates are ≥+5 pp high-rate recall, ≤+1 pp original FPR
  and ≥−1 pp MP3 128 recall. Check uncertainty and subgroup regressions before adoption.
