# lossprint as a local diagnostic

**Keep the standalone CLI optional.** On this small SQAM holdout, lossprint caught all
65 high-bitrate round trips, including files the cutoff rule passed. It missed 12 of 13
MP3 320 round trips followed by a low-pass filter. A negative result cannot establish
provenance. There is no change to the default scanner, build or release artifacts.
If a library experiment proceeds, share one initialized `Scanner` across a bounded
pool, start with one model worker, and expose inference failures as unavailable.
The existing DSP path can still run if the model is absent or fails to initialize.

## Reproduce the comparison

The [frozen protocol](../protocol.json) fixes the CLI tag, model, threshold, one worker
and five equally weighted high-bitrate groups before scoring. Use the
[paired benchmark](../README.md) to prepare the manifests and baseline. Run from the
repository root on macOS or Linux with Python 3.10+ and the pinned CLI below.
Only the initial tool and data acquisition needs network access. The adapter reads
local files, uses no network and refuses to overwrite prior outputs.

```sh
python3 -B -m unittest benchmark.lossprint.test_run
BIN=/absolute/path/to/lossprint
for split in dev blind; do
  d=/path/to/pilot/$split
  python3 -B -m benchmark.lossprint.run "$d/manifest.jsonl" "$BIN"
  python3 benchmark/score.py "$d/manifest.jsonl" "$d/baseline.jsonl" "$d/model.jsonl"
  python3 -B -m benchmark.lossprint.review "$d/manifest.jsonl" "$d/baseline.jsonl" "$d/model.jsonl"
done
python3 -B -m benchmark.lossprint.gap /path/to/pilot/dev/manifest.jsonl "$BIN"
```

To check the published comparisons without audio or the CLI, run the last two commands
inside the loop with `d=benchmark/results/$split` and the third argument set to
`benchmark/lossprint/results/$split/model.jsonl`. The review emits one JSON object per
strong-alert disagreement or unscored PCM file. The [development](results/dev/model.jsonl)
and [blind](results/blind/model.jsonl) scores join on both anonymous ID and SHA-256.

- The adapter verifies file hashes and calls `lossprint -o jsonl --jobs 1 --threshold 0.5`
  in batches of up to 128 paths. It sees no baseline verdicts. Every eligible PCM file
  is scored, including all 15 development and 116 blind files labeled `clean` by the DSP.
- `transcode_probability` is the raw track score. Values at or above 0.5 map to
  `suspect`. Treat the score as uncalibrated for this collection. `estimated_encoder`
  and `estimated_bitrate_kbps` are estimates only. The model's `ffmpeg_aac` label
  covers AAC generally and cannot identify the encoder implementation.
- Other tasks, unsupported containers, channel counts outside 1–2, rates outside
  8–384 kHz and clips under 2 s have separate skip reasons and null verdicts.
  The supported formats are FLAC and linear PCM WAV/AIFF. The CLI can exit nonzero
  with partial JSONL. Paths absent from the output get errors for decode, inference,
  process or missing output. No skip or failure earns a clean verdict.
- Planned windows are `[start_frame, length]` from the pinned
  [window planner](https://github.com/maxdjohnson/lossprint/blob/28b72da94e596f81a0155797c32af11c6e0bfa17/src/audio.rs#L25-L48).
  Coverage counts overlapping samples once. This is a plan inferred from exact
  manifest lengths, since the CLI omits actual coverage. The 340 ordinary 14.5 s
  PCM files each have one whole window. The filter adds 20 ms to the other 40
  files, giving one offset window over 96.0% of each 14.52 s clip.

## Results on the frozen excerpts

The development set contains seven masters in one source cluster. The blind set has
13 masters in 12 clusters. All 133 development and 247 blind PCM files were scored,
with zero abstentions and errors. Each master also has a direct AAC and an upsampling
control. Those 40 rows carry `other_task` and stay outside this comparison.

| Strong alerts / files | Dev DSP | Dev model | Blind DSP | Blind model | Blind change in pp, paired 95% interval |
| --- | ---: | ---: | ---: | ---: | ---: |
| MP3 320, AAC 256/320, Opus 192/256 | 27/35 | 35/35 | 20/65 | 65/65 | +69.2 [46.2, 91.7] |
| Original false alerts | 5/7 | 0/7 | 4/13 | 0/13 | −30.8 [−53.8, −8.3] |
| MP3 128 | 7/7 | 7/7 | 12/13 | 13/13 | +7.7 [0.0, 20.0] |
| MP3 320 then low-pass | 7/7 | 1/7 | 13/13 | 1/13 | −92.3 [−100.0, −75.0] |
| MP3 320 then 48 kHz conversion | 5/7 | 7/7 | 4/13 | 12/13 | +61.5 [33.3, 91.7] |

Intervals use 5,000 paired album draws. Development has only one cluster, so it has
no interval. The 65 high-bitrate files share 13 underlying excerpts. Results cannot
resolve a one-point population error budget, establish independence from model
training data, or establish performance on full tracks and other encoders. Use a
fresh holdout for any future threshold or integration decision.

**Disagreements.** On development, 22 alerts appeared only in the model (11 DSP
clean, 11 narrowed). Of the 32 DSP-only alerts, 26 were negatives and six were
low-passed transcodes. The development m40 MP3 320 retained a 20,139 Hz cutoff
and passed the DSP, but scored 0.9999981. The weak-high-frequency m10 original
at 15,671 Hz triggered the DSP and scored 0.006016. On blind, 109 model-only alerts
were transcodes (83 DSP clean, 26 narrowed). Of 41 DSP-only alerts, 29 were negatives
and 12 were low-passed transcodes.

**Processing sensitivity.** The model detected all MP3 320 copies after −6 dB gain
and after EQ in both splits. Gain alone tipped development mono m23 from 0.0655
to 0.5718, producing a false alert. The other standalone effects had no model
false alerts. Blind mono m57 went from 0.999873 to 0.002335 after MP3 320 and
resampling. Both detectors missed that resampled file. The cutoff rule flagged
all 13 blind low-pass-only controls along with all 13 low-passed MP3s. A cutoff
is ambiguous even when the model misses compression.

**Local edit.** The gap command repeats the development m40 pair nine times and
substitutes MP3 320 audio only from 20 to 25 seconds. Six windows see 87 of
130.5 seconds and miss that entire edit. Both the original and edited WAV scored
0.000016525388. The same five seconds scored alone gave 0.99999774. This constructed
probe is separate from music accuracy metrics.

## Cost and distribution

Apple M3 Pro, 12 cores, 18 GiB, macOS arm64, one job. Measurements include CLI startup,
decoding and scoring. They exclude data preparation and hash verification. Peak RSS
is the child high-water mark. DSP timings cover the same PCM files over two runs.
Development model timing was repeated after the compiler exited to avoid contention.

| Split | DSP seconds, max RSS | Model seconds, peak RSS | Model audio seconds per second |
| --- | ---: | ---: | ---: |
| [Development](results/dev/model-run.json) | 1.17–1.78, 315 MiB | 44.40, 1,057 MiB | 43.4 |
| [Blind](results/blind/model-run.json) | 2.45–2.89, 318 MiB | 81.44, 968 MiB | 44.0 |

The [upstream release](https://github.com/maxdjohnson/lossprint/releases/tag/v1.1)
is CLI 1.1.0. All four archives matched its SHA256SUMS. The adapter checks
the version and logs the executable hash. Use a checksum-verified release or
the source build below to pin the embedded weights. The unpacked macOS arm64
binary was 27,006,608 bytes versus 4,025,776 for the local DSP baseline. Other
verified sizes were Linux glibc x86-64 33,345,296 bytes, Linux glibc arm64
28,259,136 and Windows MSVC x86-64 33,423,360. Only macOS arm64 was run here.
The [checker release matrix](../../.github/workflows/release.yml) also needs macOS
x86-64 and Linux musl x86-64, both absent from that release. No combined binary
was built. Keep distribution separate pending those checks and broader evaluation.

### Pinned offline build

The [manifest](https://github.com/maxdjohnson/lossprint/blob/28b72da94e596f81a0155797c32af11c6e0bfa17/Cargo.toml)
declares Rust 1.97. The upstream toolchain and this test use 1.97.1. The lock
file pins tract-onnx 0.23.4, Symphonia 0.6.1 and all transitive dependencies. Its
SHA-256 is `16f15838f36ff3b6218cf3584083e5da3457c645172012a0baf5b62397a4e8e2`.

```sh
git clone --branch v1.1 https://github.com/maxdjohnson/lossprint.git
cd lossprint
test "$(git rev-parse HEAD)" = 28b72da94e596f81a0155797c32af11c6e0bfa17 || exit 1
python3 tools/fetch_model.py
cargo +1.97.1 fetch --locked
# Disconnect after caching the compiler, crates and model.
cargo +1.97.1 build --release --locked --offline --features cli
target/release/lossprint --version
```

The [source](https://github.com/maxdjohnson/lossprint/blob/28b72da94e596f81a0155797c32af11c6e0bfa17/LICENSE)
and [1.0 model](https://huggingface.co/maxdj/lossprint/tree/v1.0) are MIT.
The [dependency notices](https://github.com/maxdjohnson/lossprint/blob/28b72da94e596f81a0155797c32af11c6e0bfa17/THIRD_PARTY.md)
list Symphonia under MPL-2.0 and tract under MIT or Apache-2.0. Their old v0.7
model reference is stale. The verified ONNX digest matches the
[build check](https://github.com/maxdjohnson/lossprint/blob/28b72da94e596f81a0155797c32af11c6e0bfa17/build.rs)
and [model card](https://huggingface.co/maxdj/lossprint),
`ca86c67b4035485a9c1a3b3120b4a555cb7af87b4dd28837c46b297f82c48e7d`.
The offline release build succeeded on macOS arm64 (27,089,280 bytes).
Its predictions matched the official binary byte for byte across both JSONL files.
No model, third-party binary or audio is bundled here.
