# Can a decoded signal reveal the codec's time grid?

**Keep this experiment offline.** On the [paired SQAM pilot](../README.md),
the AAC-LC probe found 20 additional high-rate transcodes beyond [#6](../time_frequency/).
The entire MP3 path added another two. No probe added any detections to
[lossprint](../lossprint/). An arbitrary trim, added noise or sample-rate conversion
can erase the evidence. A miss gives no assurance about a recording's history.
Consider testing AAC separately on fresh albums and arbitrary sample offsets before
adding it to a scanner. The MP3 results do not justify the extra work in the product.

## Holdout comparison

We chose windows, phase grids and thresholds on seven development masters and
froze [the implementation](probe.py) and [votes](rules.py) before extracting
holdout features. The existing holdout is public and limited to 13 masters in
12 album clusters. Only verified PCM enters the following counts. There were
182 positives, 65 negatives including 13 originals, and no PCM abstentions.
Upsampling and container inspection have separate tasks.

Each row is an independent comparison. **Added** means an alert where the reference
missed. **Lost** means a reference alert the probe alone missed. Keeping all #6
alerts and adding the probe gives the union column. Joint votes use logical OR.

| Probe | TP alone | High rate alone / 65 | TP added / lost vs #6 | High-rate added vs #6 | High-rate union with #6 / 65 | TP added / lost vs #3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| AAC residuals | 39 | 26 | 21 / 96 | 20 | 50 | 0 / 130 |
| MP3 residuals | 0 | 0 | 0 / 114 | 0 | 30 | 0 / 169 |
| MP3 near-zero lines | 48 | 6 | 8 / 74 | 1 | 31 | 0 / 121 |
| MP3 periodicity | 12 | 1 | 3 / 105 | 1 | 31 | 0 / 157 |
| All except periodicity | 87 | 32 | 29 / 56 | 21 | 51 | 0 / 82 |
| All four | 91 | 33 | 32 / 55 | 22 | 52 | 0 / 78 |

- **No probe added false alerts** to either reference. There were 0/65 alone,
  0/65 for #3 and 13/65 for #6, including 2/13 on originals. OR preserves those
  false alerts. Even 0/13 cannot establish a one-point population FPR budget.
- With all four added to #6, high-rate recall went from 30/65 to 52/65
  (+33.85 percentage points, 95% paired album bootstrap +22.86 to +45.00).
  AAC alone contributed +30.77 points (+21.43 to +40.00). MP3 128 rose from
  12/13 to 13/13. With #3, high-rate and MP3 128 stayed at 65/65 and 13/13.
  Replacing #6 outright with the joint probe would give +4.62 points on high
  rates (−12.86 to +23.36). None of the probes detected Opus.
- On development the joint probe found 19/35 high-rate, 7/7 MP3 128 and
  flagged 0/35 negatives. Adding it to #6 gave 26/35 high-rate, up from 12/35.
  Development has one album cluster, so there is no interval.

The [development](results/dev/) and [holdout](results/blind/) outputs include
per-ID votes in `joint.jsonl`, per-group signal statistics in `signals.jsonl` and
component counts, paired intervals and changes in `comparison.jsonl`. The
[protocol](../protocol.json) gives equal weight to MP3 320, AAC 256/320 and
Opus 192/256. The [scorer](../score.py) draws 5,000 matched album samples with
replacement. Scores use every positive in the denominator, including abstentions.

## What was measured

Use at most 14.5 s of mono or stereo mid PCM at 44.1 or 48 kHz. Require at least
one second and finite samples. The extractor sees no IDs, tags or reference
predictions. Per-file raw traces are available from the measurement command.

### AAC-LC

The experiment follows the quantization-error idea in
[Derrien, JAES 2019](https://aes.org/publications/elibrary-page/?id=19892).
It uses a simplified independent estimator. Search 32 offsets for each sine and
Kaiser–Bessel derived (KBD) window, with hops of 1,024 and 128 samples. Strides
are 32 and 4 samples respectively. Take 24 evenly distributed windows per
candidate, 3,072 MDCTs per excerpt. Short blocks use phase modulo 128. We do
not reconstruct transition windows, stereo coding decisions or the switching
sequence. See [Seichter et al. on window switching](https://www.tu-ilmenau.de/fileadmin/Bereiche/IA/neurob/Publikationen/conferences_int/2016/Seichter-ICASSP-2016.pdf).

For each selected scalefactor band fit the nearest integers to
`|X|^(3/4) × 2^(3k/16)` over 18 successive integer k values starting where the
band peak maps to at least 3. Ignore lines below the larger of 2.5% of peak
and 1e−7. Require at least six active lines and at least floor(width/3).
Score the fraction of valid band/window pairs with fitted RMS error below 0.10.
Each phase needs eight usable windows and 32 pairs. Require at least two such
phases. The winner must beat the median of the other eligible phases by ≥0.05
and the runner-up by ≥0.03. Missing evidence is null.

On AAC 256 the winning long KBD offset was zero on all 13 holdout excerpts.
Median usable frames were 24/24. Median separations from other phases and
runner-up were 0.732 and 0.730. On originals they were 0.00164 and 0.00160.
The long KBD vote alone recovered all 39 AAC files. Short sine fired on two
of the same files. Long sine and short KBD had no alerts on this split.

Pooled winning long KBD band/window counts illustrate the residual distribution.
The stored histograms use band centers and edges 0, 0.05, 0.10, 0.15 and 0.50.

| Source | Below 6 kHz, RMS < 0.10 | 6–12 kHz | Above 12 kHz |
| --- | ---: | ---: | ---: |
| Original | 16 / 3,345 | 0 / 2,429 | 0 / 2,159 |
| AAC 256 | 2,078 / 3,347 | 1,737 / 2,317 | 1,381 / 2,005 |

### MPEG-1 Layer III

Use a 512-tap polyphase analysis bank, 32 subbands, odd-band sign correction,
36-slot long-block MDCT with 18-slot hop and inverse decoder alias rotation.
The [MPEG-1 audio standard, Annex C](https://csclub.uwaterloo.ca/~pbarfuss/digitalocean/ISO11172-3.pdf)
defines the filter bank. Read the related synthesis table from Cargo's cached
Symphonia 0.5.5 source and scale by 1/32. The implementation only searches
18 granule offsets at 16 + 32k samples, fixed from development. It skips
short and mixed blocks as separate hypotheses. The same lattice test as AAC
produced no MP3 votes.

A second test counts lines below 1e−6 in indices 80–319 after hybrid analysis,
using windows with at least 20 lines above 1e−5. Require eight such windows,
two eligible phases, gap ≥0.010 and runner-up gap ≥0.005. The median gap was
0.0023 on originals, 0.3663 at MP3 128 and 0.0087 at MP3 320. At 128 all
13 winners were offset 48. At 320 the count was 12/13, with only six meeting
both thresholds. The absolute floor makes this test level dependent.

For the period test, average absolute log-magnitude changes across subbands
8–27, subtract a 73-slot moving mean and fold the residual flux by phase.
Divide the variance of phase means by total flux variance. Compare each peak
to the strongest of four neighboring periods (±32, ±64 samples) and a control
with each block independently rotated (seed 20261224). A ratio ≥2 at either
target votes positive. PCM autocorrelation plays no role.

| Holdout | 576 peak / shuffled | 576 ratio | 1,152 peak / shuffled | 1,152 ratio | Period alerts |
| --- | ---: | ---: | ---: | ---: | ---: |
| Originals | .00086 / .00075 | .71 | .00159 / .00188 | .78 | 0/13 |
| MP3 128 | .00264 / .00092 | 1.98 | .00322 / .00182 | 1.45 | 5/13 |
| MP3 320 | .00130 / .00080 | 1.06 | .00216 / .00177 | .91 | 1/13 |

Each column reports medians across files. Ratios use each file's own controls.
The small 320 kb/s contrast and occasional 128 kb/s peaks make this a weak
standalone indicator.

## Fixed controls and failure cases

[Supplementary rows](results/controls.jsonl) stay outside the holdout.
We used seconds 1–9 of [SQAM](https://tech.ebu.ch/docs/tech/tech3253.pdf)
tracks 30 (kettle drums), 31 (cymbal), 40 (harpsichord) and 44 (soprano).
The original kettle drums measured −94.32 dBFS after an eighth-order
16 kHz high-pass. None of the four originals, a synthetic 997 Hz tone or
seeded noise bursts at 120 BPM triggered the joint vote. The tone lacked
enough evidence for the MP3 lattice and near-zero votes.

At each of 128, 256 and 320 kb/s all four FFmpeg native AAC-LC and all four
Apple AudioToolbox AAC-LC examples triggered. All 12 native encodes had the
largest AAC gap with long KBD. All 12 Apple encodes preferred long sine.
MP3 trials use LAME 3.100 only. Additional MP3 encoders remain untested.

Each effect below starts independently from the same seven development
masters or their #2 round trips. Counts are joint alerts out of seven.
Effects operate in floating point at 44.1 kHz unless stated otherwise.

| Effect | Original | AAC 256 | MP3 320 |
| --- | ---: | ---: | ---: |
| Unchanged | 0 | 7 | 5 |
| Remove first 32 samples | 0 | 7 | 7 |
| Remove first 137 samples | 0 | 0 | 0 |
| −6 dB | 0 | 7 | 6 |
| White noise, −60 dBFS nominal | 0 | 0 | 0 |
| Resample to 48 kHz | 0 | 0 | 0 |
| Add a copy high-passed at 12 kHz (about +6 dB at high frequencies) | 0 | 7 | 5 |
| Add noise above 16 kHz at −60 dBFS | 0 | 7 | 5 |

High-band refill leaves many lower bands untouched. This simple stress test
does not establish robustness to arbitrary restoration. Trims can move the
true phase off the tested grid, and even aligned trims change the sampled
windows. The small test cannot rule out false alerts on other rhythmic music.

## Reproduce

Run from the repository root. To **verify counts and paired comparisons** from
committed rows alone use Python 3.10+ and its standard library.

```sh
set -eu
for part in dev blind; do
  python3 -m benchmark.codecs.report "benchmark/results/$part/manifest.jsonl" \
    "benchmark/lossprint/results/$part/model.jsonl" \
    "benchmark/time_frequency/results/$part/combined.jsonl" \
    "benchmark/codecs/results/$part"
done
```

To **re-extract** use the [#2 recipe](../README.md#generate-and-repeat) to
create `$w/input` and `$w/pilot`. The report verifies manifest identity and both
references' per-file hashes. Regenerate all predictions if the audio changes.
Use a fresh output directory. The measured environment was macOS arm64,
Python 3.14.7, libsndfile 1.2.2 and [FFmpeg 7.0.2](../results/blind/versions.json).

```sh
set -eu
cargo fetch --locked
python3 -m venv "$w/env"
py="$w/env/bin/python"
"$py" -m pip install -r benchmark/codecs/requirements.txt
"$py" -m unittest benchmark.codecs.test_probe -v
for part in dev blind; do
  m="$w/pilot/$part/manifest.jsonl"
  "$py" -m benchmark.codecs.measure "$m" "$w/features/$part"
  "$py" -m benchmark.codecs.report "$m" \
    "benchmark/lossprint/results/$part/model.jsonl" \
    "benchmark/time_frequency/results/$part/combined.jsonl" \
    "$w/report/$part" --measurements "$w/features/$part"
  for file in joint signals comparison; do
    cmp "$w/report/$part/$file.jsonl" "benchmark/codecs/results/$part/$file.jsonl"
  done
done
```

Recreate the supplementary controls on macOS with FFmpeg's `aac_at` encoder.
For native AAC only, omit the loop and the `--apple` argument. Different
system encoder builds can change the encoded hashes and measurements.

```sh
mkdir -p "$w/apple"
for n in 30 31 40 44; do
  for kbps in 128 256 320; do
    ffmpeg -nostdin -n -v error -i "$w/input/$n.flac" -ss 1 -t 8 \
      -map_metadata -1 -c:a aac_at -b:a "${kbps}k" "$w/apple/$n-$kbps.m4a"
  done
done
"$py" -m benchmark.codecs.controls "$w/input" "$w/pilot/dev/manifest.jsonl" \
  "$w/controls.jsonl" --apple "$w/apple"
```

### Processing budget

On one worker on an Apple M3 Pro (12 cores, 18 GiB), decoding and extraction
took 15.41 s for 133 development files (125× real time) and 26.07 s for 247
holdout files (137×). Peak process RSS was 229.1 and 227.7 MiB. This excludes
source hashing, interpreter startup, serialization and scoring. A separate
development timing around the four AAC searches and MP3 function calls gave
9.73 s and 2.73 s respectively, excluding decode. Both complete feature
files were byte-identical on a second run. All audio stays local.
