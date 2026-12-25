# Short-time history and resampling diagnostics

**Keep both signals optional.** On the published SQAM holdout, the combined
history rule catches 30 of 65 high-rate encodes. That is 10 more than the
frozen cutoff baseline, with a paired change of +15.38 percentage points
and a 95% interval of −20.00 to +45.73. The direction reverses on development
data. A filter alone can trigger the history rule. The rate-edge rule misses
many gradual transitions. Neither rule should decide provenance.

## Replaying the pilot

These are the [#2](../README.md) files and their original partitions. This is a
replay of published test cases, with 7 development masters (one cluster) and
13 holdout masters (12 clusters). Thresholds were selected on development data
and fixed before replaying the holdout. A later correctness fix counts distinct
time windows toward minimum support, even when a channel is duplicated, and
isolates ultrasonic energy. This removed one combined hit on m65 MP3 320
followed by resampling. The five high-rate groups were unchanged. A fresh
album split is needed before making release decisions.

| Strong alerts | High-rate dev /35 | High-rate holdout /65 | Original false alerts /13 | Filter-only false alerts /13 | MP3 128 hits /13 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Frozen #2 | 27 | 20 | 4 | 13 | 12 |
| [Channel power](../stream/README.md) cutoff | 25 | 18 | 4 | 13 | 12 |
| Shape | 10 | 27 | 2 | 12 | 11 |
| Sparsity | 4 | 15 | 3 | 5 | 8 |
| Combined | 12 | 30 | 2 | 5 | 12 |

The last three columns use the holdout. Original false alerts changed by
−15.38 pp (95% interval −46.15 to +15.38), and MP3 128 recall by 0 pp
(−25 to +20) for combined vs #2. The combined rule detected 9 MP3 320,
4 AAC 256, 2 AAC 320, 7 Opus 192 and 8 Opus 256 files out of 13 each.
All four methods covered all 380 ordinary PCM files. The 20 direct AAC
files are reported as known lossy. Upsampling is scored separately.

The [dev](results/dev/groups.tsv) and [holdout](results/blind/groups.tsv)
tables give counts, abstentions, errors, coverage, genre, channels and
paired album bootstrap intervals (5,000 draws). Missing intervals use NA.
The four JSONL files in each directory map diagnostic booleans to the
benchmark's alert and clean codes for scoring only. A null becomes an
abstention. A positive abstention counts as a miss.

### What the measurements show

The median of each per-track statistic on the holdout illustrates why edge
strength alone can mislead. The low-pass control has the steepest transition.
AAC 256 entropy and flatness are close to those of the originals.

| Group | Drop dB | Slope dB/kHz | Width Hz | Edge share | Entropy | Flatness | Low fraction | Hole area Hz·s | Longest hole s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Original | 10.6 | 17.4 | 1000 | .006 | .850 | .750 | .006 | 0 | 0 |
| Filter only | 52.4 | 156.5 | 521 | .460 | .841 | .732 | .036 | 46 | .186 |
| MP3 320 | 19.6 | 59.7 | 808 | .117 | .826 | .698 | .022 | 46 | .186 |
| AAC 256 | 12.1 | 25.9 | 910 | .026 | .857 | .757 | .008 | 139 | .186 |
| Opus 256 | 15.1 | 28.2 | 885 | .106 | .853 | .753 | .015 | 0 | 0 |

See [dev feature medians](results/dev/features.tsv) and [holdout feature
medians](results/blind/features.tsv) for availability and all groups.

## Reading the optional JSON

Run `lossless-checker check FILE --diagnostics --json new-report.json`.
Each successful result includes two independent sections under `diagnostics`.
The text summary reports the history signal, valid channel-window count and
resampling signal. In JSON, nulls and reason codes identify missing support.
The [implementation](../../src/diagnostics.rs) reads the same full, nonoverlapping
8,192-frame FFTs as the streaming checker. It retains fixed-size summaries.

* **History eligibility.** Use 125 Hz cells up to 21.5 kHz. Skip windows below
  approximately −85 dBFS RMS in that range. Require at least eight cells above
  6 kHz within 60 dB of the peak and three usable windows in one channel.
  `quiet`, `insufficient_band` and `valid` partition `channel_windows`.
* **Shape.** Locate the largest drop over 6 dB between adjacent 500 Hz
  shoulders from 11 to 21.5 kHz. Estimate width and slope from the local
  −5 and −25 dB crossings within 1 kHz either side, clipping to the search
  limits. A drop of at least 20 dB within 500 Hz votes for an edge. The
  strongest three-cell neighborhood needs at least four distinct time
  windows and 10% of valid channel-windows. Its share measures stability.
* **Sparsity.** Average normalized Shannon entropy and geometric-to-arithmetic
  power ratio over supported 1 kHz tiles. Count cells 20 dB below the louder
  shoulder as low. A hole needs two adjacent cells 20 dB below both supported
  shoulders. Area sums cell width × duration across channels. Longest duration
  tracks consecutive windows in one channel and cell, resetting on gaps.
  The candidate needs hole fraction ≥0.0005, low fraction ≥0.02 and mean
  flatness ≤0.70.
* **Combined.** Require both measurements to be available. Accept a persistent
  shape at or above 16 kHz, or sparsity plus an edge with at least four time
  windows and ≥5% share. This flag can inform album review only.
* **Resampling.** At rates above 48 kHz test 22.05, 24 and 48 kHz where
  observable. Compare 1 kHz shoulders starting 2 kHz below and 250 Hz above
  the grid edge. The lower shoulder must be within 75 dB of the peak.
  Require support in three distinct windows. At least half of supported
  channel-windows must show a ≥25 dB drop and a local step of ≥15 dB near
  the edge. Missing upper bands are unobservable. A lack of lower support
  yields an abstention when no edge can be judged. A detected edge does
  not identify the exact source rate.

## Rate and negative controls

[Measurements](results/controls.jsonl) and [counts](results/controls.json) cover
52 related files outside the paired score. We used the 24-bit 96 kHz
[Open Goldberg Aria excerpt published by SoniqTools](https://soniqtools.com/test-audio-files)
as the native piano reference, relying on the publisher's source description.
The other real recordings are full EBU SQAM tracks [30 and 31](https://tech.ebu.ch/docs/tech/tech3253.pdf).
Native 192 kHz controls are synthesized broadband signals. No inference about
native 192 kHz music follows from this set.

| Upsampling checks | Original false alerts | Conversions detected |
| --- | ---: | ---: |
| Piano, default 28 kHz / −70 dB rule | 1/1 | 14/14 |
| Piano, rate edge | 0/1 | 7/14 |
| Synthetic, default | 0/4 | 24/27 |
| Synthetic, rate edge | 0/4 | 12/27 |

For each source we downsampled to 44.1 or 48 kHz, then returned to 96 or
192 kHz with FFmpeg's default converter. A second series used a 256-tap
filter setting on the return step to test sensitivity to transition width.
The rate diagnostic detected 0/12 of the default conversions and 12/12
of the longer-filter counterparts. It missed all four direct 96→192 tests
near 48 kHz. We also tested MP3 320 and AAC 256 before raising the rate.
Added high-frequency hiss masked one upsample for both rules. In the
separate SQAM 96 kHz conversions the default found 20/20 and the edge
test found 2/20 with one abstention. Weak natural extension can trigger the
default rule and ultrasonic noise can mask it.

The **history** test stayed negative on the unmodified piano and two
percussion recordings. It abstained on a pure tone and falsely alerted on
all three sharp 16 kHz filter-only controls. It caught 2/4 coded piano
and 4/8 coded noise derivatives. These are engineering controls with
shared sources. They are excluded from music-library error estimates.

## Cost and reproduction

Apple M3 Pro, 12 cores, 18 GiB, macOS arm64, Rust 1.96.0 release,
FFmpeg 7.0.2, one worker. Each invocation includes decoding and JSON.
Order was default, diagnostics, diagnostics, default. The numbers below
are mean wall time and maximum child RSS. The two repeats and machine
load limit precision. In particular, the inverted dev timing is noisy.
See the individual [dev](results/dev/run.json) and [holdout](results/blind/run.json) runs.

| Files | Default seconds | Diagnostics seconds | Change | Peak RSS MiB, default → diagnostics |
| --- | ---: | ---: | ---: | ---: |
| 147 dev | 2.334 | 2.156 | −7.6% | 5.59 → 5.91 |
| 273 holdout | 4.497 | 5.347 | +18.9% | 5.50 → 5.45 |

Recompute the paired tables without audio with
`python3 benchmark/time_frequency/summary.py`. For a fresh measurement,
follow [the pilot recipe](../README.md#generate-and-repeat) through fixture
generation, retaining the shell variable `w`. Download the
[Aria FLAC](https://soniqtools.com/assets/audio/test-audio-flac-24bit-96khz.flac)
to a local path. The script verifies all three recording hashes. Run from
the repository root with Python 3.10 or newer on macOS or Linux.

```sh
cargo build --release --locked
bin=target/release/lossless-checker
aria=/absolute/path/to/test-audio-flac-24bit-96khz.flac
for part in dev blind; do
  python3 benchmark/time_frequency/run.py "$bin" "$w/pilot/$part/manifest.jsonl" --out "$w/results/$part"
done
python3 benchmark/time_frequency/controls.py "$bin" "$aria" "$w/input" --out "$w/results"
```

The replay checks the frozen manifests, content hashes, repeatability and
equality of per-file fields with diagnostics off and on. Raw detail files
stay local. No audio or additional runtime dependencies ship with the CLI.
