# Streaming PCM checks

A stereo WAV with a 1 kHz tone and a 20.5 kHz tone in both channels exposed
phase cancellation. Inverting only the high tone in the right channel moved
the old cutoff from 20,537 Hz to 1,039 Hz. The streaming checker reports
**20,537 Hz** for both stereo variants and the mono reference. These are
smoothed cutoff estimates, rounded to the nearest Hz. The regression tolerance
is one FFT bin (5.38 Hz at 44.1 kHz) relative to the mono cutoff.

## What the checker retains

The [spectrum accumulator](../../src/spectrum.rs) uses non-overlapping
8,192-frame Blackman-Harris windows. Each channel contributes equally to
the average of squared FFT magnitudes across all complete windows, including
quiet passages. Each worker shares the immutable FFT plan and window and
reuses its file's FFT buffers. The decoder reuses space for the largest packet
seen. The accumulator retains at most 8,192 interleaved frames, 4,096 power
sums per channel and fixed FFT workspace. Stereo adds 4,096 left bins and
4,096 cross-spectrum sums. These sizes are independent of track duration.

A partial window carries over between packets. At EOF its samples count toward
`valid_frames` but contribute no spectral evidence. A track without a complete
window returns `too_short`. A decode failure invalidates the spectral results.
Tests compare power and cross-spectrum sums exactly under irregular splits,
including splits between channels, and check a burst after 25 quiet windows.

For stereo, `stereo.bands` partitions [0, Nyquist) at 4, 12, 16, 20 and
24 kHz where observable. Let A and B be left and right power sums and C
the summed real part of L × conjugate(R) over a band. Correlation is
C / √(AB), mid share is 0.5 + C / (A + B), and side share is 1 − mid share.
These values are descriptive only. Mono and multichannel inputs omit
`stereo`. Three conditions return nulls and a reason for a stereo band.

| Reason | Condition |
| --- | --- |
| `dual_mono` | Identical analyzed spectra in every window |
| `weak_band` | Combined band power at least 80 dB below total power |
| `panned` | More than 20 dB between channel powers in the band |

Two additional full [EBU SQAM recordings](https://tech.ebu.ch/docs/tech/tech3253.pdf)
serve as high-correlation controls outside the development scores. Track 28
(side drum) measured r = 0.92101 from 0–4 kHz. Track 49 (English speech,
a mono source with two slightly different channels) measured r = 0.99092
from 20–22.05 kHz. Both remained `clean`. These selected examples test that
high correlation alone does not trigger an alert.

## Cost with one worker

The two release binaries ran with `--jobs 1` on an Apple M3 Pro, 12 cores,
18 GiB, macOS arm64, Rust 1.96.0. Inputs were 44.1 kHz, stereo, signed 16-bit
PCM WAVs repeating the inverted high-tone example. Each row reports the median
wall time and maximum child RSS across three fresh processes, including startup,
decoding and JSON output. Throughput divides audio duration by median wall time.
File generation is excluded. These timings depend on machine load and caching.

| Audio | Build | Wall seconds | Audio seconds / second | Peak RSS (MiB) |
| ---: | --- | ---: | ---: | ---: |
| 1 min | P0 | 0.0208 | 2,884.2 | 15.58 |
| 1 min | Streaming | 0.0232 | 2,587.3 | 3.69 |
| 10 min | P0 | 0.1569 | 3,823.5 | 106.42 |
| 10 min | Streaming | 0.1899 | 3,158.8 | 3.69 |

Computing two spectra and stereo statistics reduced throughput in this run.
The streaming peak RSS stayed flat as audio duration increased tenfold.

## Paired development results

All 147 [development files](../results/dev/) kept the same decode status and
valid frame count as P0 (`6e705c9`). For the 133 ordinary PCM inputs, P0
reproduced the frozen `29d1480` verdicts and cutoffs exactly. The streaming
checker kept 130 of those verdicts. The median absolute cutoff shift was
231 Hz, the maximum was 5,738 Hz and all 19 mono cutoffs were unchanged.
The three changed verdicts were all on lossy round trips.

| Master | Transformation | Previous cutoff and verdict | Streaming cutoff and verdict |
| --- | --- | --- | --- |
| m10 | Opus 128 | 17,167 Hz narrowed | 16,376 Hz suspect |
| m47 | AAC 256 | 16,457 Hz suspect | 17,114 Hz narrowed |
| m47 | Opus 256 | 16,791 Hz suspect | 17,684 Hz narrowed |

High-bitrate strong alerts fell from 27/35 to 25/35 (−5.71 percentage points).
Original false alerts stayed at 5/7 and MP3 128 hits at 7/7. This small
development set contains one album cluster. The phase fix does not meet
the [protocol's](../protocol.json) proposed recall improvement target.

## Reproduce

Use Python 3.10+ on macOS or Linux. Run from the repository root in a checkout
with history. Both optional arguments below use the working directory `$w`
from [benchmark generation](../README.md#generate-and-repeat). Omit both to
run just the synthetic measurements with a fresh `w=$(mktemp -d)`. The script
checks input hashes and requires the frozen development manifest for paired
scoring. It writes a JSON summary to stdout.

```sh
cargo test --locked
git worktree add --detach "$w/p0" 6e705c9299895b5d8b6d791e33043cfb257725b3
(cd "$w/p0" && cargo build --release --locked)
cargo build --release --locked
python3 benchmark/stream/measure.py "$w/p0/target/release/lossless-checker" \
    target/release/lossless-checker --dev "$w/pilot/dev/manifest.jsonl" --sqam "$w/input"
```
