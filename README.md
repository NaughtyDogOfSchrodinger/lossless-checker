# lossless-checker

[中文说明](./README.zh-CN.md)

A heuristic detector for **fake lossless** audio — files transcoded from a lossy source
(e.g. 320k MP3) and then re-wrapped as FLAC/ALAC to masquerade as lossless, plus **fake Hi-Res** —
CD/lossy material upsampled into a 96/192 kHz container. Point it at one file for a verdict, or at a
whole library for a ranked report of the suspects.

- **Read-only** — it analyzes and reports; it never moves, renames, or deletes anything.
- **Default scans use only Rust** — FLAC/ALAC/WAV/AIFF/CAF via symphonia; DSD
  (`.dsf`/`.dff`) via the native [`check-dsd`](#dsd-authenticity-check-dsd) subcommand.
- **Hi-Res aware** — detects upsampling, empty high-frequency bands, and spectral holes.
- **Optional local model** — inspect compression history, sampling gaps and conflicting evidence.

## How it works

The selected track’s codec ID identifies already lossy audio. For PCM and lossless codecs,
[Symphonia](https://github.com/pdeljanov/Symphonia) streams samples to an 8,192-frame
Blackman-Harris FFT per channel. The detector averages channel powers across
complete windows over the whole track. Opposite-phase highs survive. A partial
window carries between packets and is discarded at EOF. Its frames still count
toward the decoded length. See the [phase tests and memory measurements](benchmark/stream/README.md).

**1. High-frequency cutoff (lossy transcode).** A lossy codec low-passes at a fixed frequency,
leaving an **energy cliff** whose location betrays the original bitrate:

| Source            | Typical cutoff |
|-------------------|----------------|
| Genuine lossless  | ~19–23 kHz     |
| 256k transcode    | ~18–19 kHz     |
| 128k transcode    | ~16 kHz        |
| lower bitrate     | ~12–15 kHz     |

The cutoff is the highest frequency whose energy still stays within ~65 dB of the track's own
spectral **peak** (a **peak-relative** threshold).

**2. Possible upsampling.** Above 48 kHz the checker measures the cutoff and
the strongest energy above 26 kHz relative to the peak. A naturally quiet
high band can trigger the alert. Ultrasonic noise can hide an upsampled source.
These observations alone cannot establish a lossy encode or a native master.

**3. Spectral holes (informational).** AAC/Vorbis transcodes can leave notches below the cutoff.
These are detected and reported, but — being false-positive-prone on real music — they **never
change the verdict**.

Two deliberate design points:

- **Peak-relative, not noise-floor-relative.** Referencing the loud mid-band peak (instead of the
  near-silent top of the spectrum) means a hard low-pass shows up as a true cliff even when the
  track has little high-frequency energy to begin with — orchestral and vocal transcodes that a
  noise-floor method reads as "full-band" are caught correctly.
- **Whole-track analysis.** Many songs open with a quiet intro and only bring in cymbals/percussion
  later, so sampling just the head would underestimate the cutoff and cause false positives.

## Install

Grab a prebuilt binary from the [latest release](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/releases/latest) — no toolchain required. Pick the asset for your platform:

| Platform                 | Asset                                                  |
|--------------------------|--------------------------------------------------------|
| macOS (Apple Silicon)    | `lossless-checker-<ver>-aarch64-apple-darwin.tar.gz`   |
| macOS (Intel)            | `lossless-checker-<ver>-x86_64-apple-darwin.tar.gz`    |
| Linux (most distros)     | `lossless-checker-<ver>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux (static / musl)    | `lossless-checker-<ver>-x86_64-unknown-linux-musl.tar.gz` |
| Windows (x64)            | `lossless-checker-<ver>-x86_64-pc-windows-msvc.zip`    |

**macOS / Linux:**

```bash
tar xzf lossless-checker-*.tar.gz
cd lossless-checker-*/
./lossless-checker check "path/to/song.flac"
```

On macOS, Gatekeeper quarantines binaries downloaded from the web. If you see *"cannot be opened because the developer cannot be verified"*, clear the quarantine flag once:

```bash
xattr -d com.apple.quarantine ./lossless-checker
```

To run it from anywhere, move it onto your `PATH`, e.g. `sudo mv lossless-checker /usr/local/bin/`.

**Windows:**

Unzip the archive and run `lossless-checker.exe` from PowerShell or `cmd`:

```powershell
.\lossless-checker.exe check "path\to\song.flac"
```

If SmartScreen warns about an unrecognized app, choose **More info → Run anyway**.

> The `<ver>` placeholder matches the release tag, e.g. `v0.3.0`. In the [Usage](#usage) examples below, substitute the binary path (`./lossless-checker`) wherever a command shows `cargo run --release --`.

## Build

To build from source instead (requires a [Rust toolchain](https://rustup.rs/)):

```bash
cargo build --release
# binary at ./target/release/lossless-checker
```

## Usage

Use `lossless-checker --version` to check the installed build.

- **`check`** — the PCM fake-lossless detector (FLAC/ALAC/WAV/…). Everything in this section.
- **`check-dsd`** — native **DSD authenticity** check (parses `.dsf`/`.dff` itself, no system
  dependencies). See [DSD authenticity](#dsd-authenticity-check-dsd) below.
- **`export-spectrum`** exports the spectrum of one DSD file as CSV.

> Logs and reports default to **Chinese**. Pass `--lang en` for English (as shown in the examples
> below). The machine-readable JSON report is the same regardless of language.

### PCM analysis modes

| `check --mode` | Output | Requirements |
| --- | --- | --- |
| `fast` (default) | Whole-track DSP verdict, optional `--diagnostics` | No model, JSON v2 |
| `deep` | DSP plus independent compression history | Local lossprint 1.1.0 for scores, JSON v3 |
| `forensic` | Deep evidence plus per-window diagnostics, conflicts and conservative history decisions | Same optional tool, JSON v3 |

```sh
lossless-checker check ~/Music --mode fast --lang en
lossless-checker check song.flac --mode deep --lang en --json deep.json
lossless-checker check ~/Music --mode forensic --lossprint /path/to/lossprint --json review.json --lang en
```

The two optional modes run a trusted local [lossprint v1.1 executable](https://github.com/maxdjohnson/lossprint/releases/tag/v1.1)
with its embedded model. Install it separately on `PATH` or specify the executable
with `--lossprint`. The checker never downloads it. Use the [pinned setup](benchmark/lossprint/README.md#pinned-offline-build)
if your platform has no matching upstream binary. Default builds require no model.
`--jobs` controls DSP. After DSP finishes, the adapter uses one model worker in
batches of up to 128 files. Allow roughly 1 GiB for the model on the measured
macOS system. The [paired evaluation](benchmark/modes/README.md) includes timings.

The adapter accepts successful mono/stereo FLAC or linear PCM WAV/AIFF, 44.1 or
48 kHz, at least two seconds long. Ineligible formats such as ALAC and high-rate
PCM retain their DSP results. A missing or incompatible executable, an unsupported
file or a failed inference leaves the score null. Check the per-file model status
and reason even if the scan exits successfully. Native DSD stays separate.

### Reading history evidence

Under `results[].evidence` in v3, read `history.decision` and `history.reason`
alongside `model.status`, `model.reason` and `model.score`. The score is uncalibrated.
`estimated_encoder` and `estimated_bitrate_kbps` are model estimates. The family
`aac` cannot identify the encoder implementation. The planned windows and
`unsampled_ranges` both use [start frame, frame count] at the original sample rate.
They reconstruct the sampling plan, not measured coverage. Long tracks may
have six short windows with substantial gaps.

* `alert` requires a score ≥0.50 in deep or ≥0.60 in forensic. A local signal
  can survive low coverage. `no_signal` needs at least 90% planned coverage.
  In forensic it also requires a score ≤0.20 and no positive time-frequency signal.
* `abstain` means the evidence is missing, ambiguous, conflicting or insufficient.
  `skipped` follows an ineligible processing status. `history_summary` counts all four.
* `conflicts` identifies disagreements. A low cutoff and the shape of the same
  filter never count as two votes. `sample_rate_origin` reports the high-rate
  extension check and any independent edge signal. `no_alert` cannot certify provenance.
* `summary` and `results[].verdict` keep the bandwidth semantics in both schemas.
  To read v0.2.0 unversioned PCM reports, v2 or v3, use
  `python3 examples/read_report.py scan.json` from a checkout or
  `python3 read_report.py scan.json` in the release directory. The reader emits
  one JSON object per track. Legacy reports have no history score.

**Single file** — detailed verdict:

```bash
cargo run --release -- check "path/to/song.flac" --lang en
```

```
Analysis mode: fast
File: song.flac
Format: FLAC
Sample rate: 48000 Hz
Status: ok  Reason: -  Valid frames: 12582912
Nyquist frequency: 24000 Hz
Estimated HF cutoff: 20795 Hz (86.6% of Nyquist)
Spectral holes: none significant

Verdict: ✅ No cutoff alert. Source provenance remains unknown.
```

This high-rate file triggers the extension check.

```
Analysis mode: fast
File: fake96.flac
Format: FLAC
Sample rate: 96000 Hz
Status: ok  Reason: -  Valid frames: 288000
Nyquist frequency: 48000 Hz
Estimated HF cutoff: 24598 Hz (51.2% of Nyquist)
HF extension (>26kHz): -114.3 dB (relative to spectral peak, lower = emptier highs)
Spectral holes: none significant

Verdict: 🔼 Limited high-frequency extension suggests possible upsampling. Lossy history remains unknown.
```

**Whole library** — pass a directory to scan it recursively, in parallel, and emit a ranked report:

```bash
cargo run --release -- check ~/Music --report scan.txt --json scan.json
```

Use **distinct, new paths** for `--report`, `--json` and `export-spectrum` CSV files.
An existing file or link, or two reports targeting the same path, causes a nonzero exit.
Choose a fresh name for each run.

After the summary and album review, the text report lists flagged tracks, clean tracks,
excluded files and traversal errors. Each file has a processing status.

```
== DSP and processing summary ==
  ✅ No cutoff alert (≥19 kHz)      2086
  ⚠️ Narrowed HF [16.8, 19) kHz     515
  🚩 Highly suspect (<16.8 kHz)     185
  🔼 Possible upsampling            12
  Known lossy codec  1
  Inconclusive  2
  Partial decode  1
  Decode failed  0

== Album review ==
Matches/eligible (share, excluded)  * Eligible tracks below 3
  Artist/Debut Album  (total 12)
    Similar cutoffs 15960–16110 Hz 8/10 (80.0%, excluded 2)  Low cutoff 8/10 (80.0%, excluded 2)  Narrowed 1/10 (10.0%, excluded 2)
    Transcode evidence 0/0* (—, excluded 12)  Upsampled 1/2* (50.0%, excluded 10)  Known lossy codec 0
  ...

== DSP flagged files (🚩/🔼 first, each by cutoff ascending) ==
   12672 Hz  🚩  Some Artist - Album/03. track.flac  Status: ok  Reason: -  Valid frames: 88200
   24598 Hz  🔼  Some Artist - Hi-Res Album/01. track.flac  Status: ok  Reason: -  Valid frames: 288000
   17800 Hz  ⚠️  Other Artist - Album/05. track.flac  Status: ok  Reason: -  Valid frames: 96000
   ...
```

### Optional diagnostics

```sh
cargo run --release -- check ~/Music --diagnostics --json details.json --lang en
```

Each successful stereo track includes `stereo.bands` in JSON with correlation and
Mid/Side power shares. A reason explains missing values for dual mono, weak
bands and strong panning. Mono and multichannel tracks omit this field.

With `--diagnostics`, read `results[].diagnostics.lossy_history` for cutoff shape,
local texture and persistent holes. The separate `upsampling` section reports
edges near 22.05, 24 and 48 kHz. A null decision includes a skip reason.
The text report summarizes both signals. Neither changes the track verdict.
Fast mode uses decided `lossy_history.combined` results for album transcode evidence.
See the [feature comparison](benchmark/time_frequency/README.md) and the separate
[offline AAC and MP3 experiment](benchmark/codecs/README.md).

### Album review

Directory scans show the same album order in text and the JSON `albums` array.
Each album has a `path` and a `total`. A single-file PCM check returns `albums: []`.
The review only affects which albums appear first. Every track keeps its individual verdict.

- The full parent path relative to the scan root identifies an album. This keeps
  `Artist/A`, `Artist/B` and `Other/A` separate. A final folder named CD, Disc or
  Disk followed by a positive number folds into its parent, ignoring case and
  allowing spaces and leading zeros. For example, `A/CD1` and `A/Disc 02` both become `A`.
  Root-level discs form the album `.`. Files directly under the root appear last
  as unranked loose tracks with `path: null`.
- Each signal reports `matched`, `eligible`, `excluded` (total minus eligible) and
  `ratio` (matched divided by eligible, null for zero eligible). A star marks
  `limited: true` when fewer than three tracks qualify. Partial, failed,
  inconclusive and directly lossy tracks contribute to no denominator.
  `known_lossy` counts directly identified lossy codecs separately.
- For eligible PCM up to 48 kHz, `low_cutoff` counts suspect tracks,
  `narrowed` counts the weaker tier and `same_cutoff` counts the largest group
  of suspect cutoffs spanning at most 200 Hz. The lower range wins ties.
  `cutoff_range_hz` reports its endpoints. `upsampled` uses only eligible
  higher-rate tracks. `transcode` requires an independent diagnostic result.
  Fast without diagnostics has zero eligible tracks. Deep and forensic count
  only history alerts and no-signal decisions. Abstentions stay excluded.
- Ranking uses the strongest of the similar-cutoff, transcode and upsampling
  signals. Hits with at least three eligible tracks take precedence, then higher
  share, then more matches. Low-cutoff and narrowed counts break ties, followed
  by path. For example, 8/10 similar cutoffs ranks ahead of 1/10.

### Processing status and JSON v2 example

`check` accepts `--json` and `--report` for one file or a directory. For one file the
report root is its parent directory. Each path contributes once to `summary`.
Only `status == "ok"` has a `verdict`, spectral metrics and eligibility for album ranking.
A `clean` result cannot prove a lossless source.

| Status | Meaning |
| --- | --- |
| `ok` | Complete decode with usable spectral evidence. `reason` is null. |
| `inconclusive` | Fewer than 8,192 frames, silence in the complete windows, invalid spectrum or an unobservable band. The highest FFT bin must reach 19 kHz for rates ≤48 kHz and 28 kHz for higher rates. This excludes 32 and 50 kHz inputs respectively. |
| `known_lossy` | The selected track uses a lossy codec such as AAC. The decoder is skipped, so `valid_frames` is zero. ALAC in the same M4A container proceeds through the PCM checks. |
| `partial` / `error` | Reading, decoding or integrity checks failed after some frames / before any frames. See `reason` and `error`. |

`valid_frames` counts decoded frames per channel. The checker stops at the first bad packet.
It compares frame counts when available in sample units, using AIFF COMM directly.
For streams without a reliable length, an early EOF can be indistinguishable from a normal end.
Single-file `partial` and `error` results exit nonzero after reporting. Directory scans preserve
per-file failures in the report. Traversal errors are separate from `scanned` and cause a nonzero exit.

**Migration from unversioned reports.** Select `schema_version == 2` and check `status`
before reading `verdict`. Filtering only on the absence of `error` would include skipped inputs.
The example selects strong PCM transcode alerts.

```json
{
  "schema_version": 2,
  "mode": "fast",
  "root": "/music",
  "scanned": 3,
  "summary": { "clean": 0, "narrowed": 0, "suspect": 1, "upsampled": 0, "known_lossy": 1, "inconclusive": 1, "partial": 0, "error": 0 },
  "albums": [{
    "path": null,
    "total": 3,
    "known_lossy": 1,
    "low_cutoff": { "matched": 1, "eligible": 1, "excluded": 2, "ratio": 1.0, "limited": true },
    "same_cutoff": { "matched": 1, "eligible": 1, "excluded": 2, "ratio": 1.0, "limited": true },
    "cutoff_range_hz": [12672, 12672],
    "narrowed": { "matched": 0, "eligible": 1, "excluded": 2, "ratio": 0.0, "limited": true },
    "transcode": { "matched": 0, "eligible": 0, "excluded": 3, "ratio": null, "limited": true },
    "upsampled": { "matched": 0, "eligible": 0, "excluded": 3, "ratio": null, "limited": true }
  }],
  "results": [
    { "path": "track.flac", "status": "ok", "reason": null, "format_label": "FLAC", "sample_rate": 44100, "valid_frames": 88200, "expected_frames": 88200, "cutoff_hz": 12672.0, "ratio": 0.5747, "holes": 0, "verdict": "suspect" },
    { "path": "short.wav", "status": "inconclusive", "reason": "too_short", "format_label": "PCM_S16LE", "sample_rate": 44100, "valid_frames": 4096, "expected_frames": 4096 },
    { "path": "song.m4a", "status": "known_lossy", "reason": "lossy_codec", "format_label": "AAC", "sample_rate": 44100, "valid_frames": 0 }
  ],
  "traversal_errors": []
}
```

```bash
jq -r 'select(.schema_version == 2) | .results[] | select(.status == "ok" and .verdict == "suspect") | .path' scan.json
```

### Options

| Flag           | Default                 | Description |
|----------------|-------------------------|-------------|
| `--mode` | `fast` | Select fast, deep or forensic. |
| `--lossprint` | `lossprint` on PATH | Trusted executable for deep or forensic only. |
| `--peak-db`    | `65`                    | Peak-relative threshold (dB below the spectral peak) for the default detector. Calibrated; override only for debugging. |
| `--noise-floor`| off                     | Use the legacy noise-floor detector (with `--threshold`) instead of peak-relative. Kept for comparison. |
| `--threshold`  | `10.0`                  | Noise-floor multiplier — only used with `--noise-floor`. |
| `--report`     | stdout                  | Write the text report to this file. |
| `--diagnostics` | off | Include experimental compression history and resampling signals. |
| `--json`       | —                       | Also write a JSON report to this file. |
| `--ext`        | `flac,wav,m4a,aif,aiff,caf,alac` | Directory scan filter. The selected audio track identifies the codec. Use `check-dsd` for DSD. |
| `--jobs`       | CPU cores               | Number of parallel worker threads. |
| `--lang`       | `zh`                    | Output language for logs and reports: `zh` (中文, default) or `en`. The JSON report is unaffected. |

### Verdict tiers

For **CD-rate** files (≤ 48 kHz) the verdict is based on the **absolute cutoff frequency in Hz**,
not a ratio of Nyquist, because lossy codecs low-pass at a fixed Hz regardless of the container's
sample rate. A ratio-of-Nyquist would wrongly flag perfectly good 48 kHz files (whose real content
also stops at ~21–22 kHz — only ~88% of their 24 kHz Nyquist).

| Cutoff           | Verdict |
|------------------|---------|
| `≥ 19 kHz`       | ✅ No cutoff alert |
| `[16.8, 19) kHz`  | ⚠️ Narrowed — possible high-bitrate transcode, check manually |
| `< 16.8 kHz`     | 🚩 Clear cliff — highly suspect fake lossless |

Above 48 kHz a cutoff below 28 kHz or an extension below −70 dB
triggers 🔼 **Possible upsampling**. Otherwise the file is marked ✅ Clean.

### Calibration

Tuned against a real library of ~2786 FLAC files **plus known-answer round-trip fakes** — a real
FLAC re-encoded through 128k/320k MP3 and back, which is a perfect "fake lossless" with a known
original bitrate:

- **Peak-db (65):** swept 45→75. Too low collapses even genuine weak-HF tracks; too high lets 128k
  residue read as full-band again. At 65, every 128k fake lands at **16.0–16.7 kHz** (caught) while
  genuine lossless clusters at **21–22 kHz**.
- **Verdict cutoffs:** genuine library files cluster at 19–22 kHz; 128k round-trips sit just under
  16.8 kHz, so that's the 🚩 line.

## DSD authenticity (`check-dsd`)

DSD (`.dsf`/`.dff`) has its own subcommand — the question for DSD isn't "lossy transcode?" but
**"is this a genuine DSD master, or PCM/CD washed into DSD?"**:

```bash
cargo run --release -- check-dsd ~/DSD --album-summary --lang en
cargo run --release -- check-dsd ~/DSD --album-summary --format json
```

`--album-summary` uses the same folder and ranking rules in both formats.
For multiple inputs, the common ancestor is the review root. Overlapping paths
to the same file count once. Reported track paths retain their input spelling.
The separate `dsd_suspicious` count uses only Pass and Suspicious
tracks. Unsupported inputs and parse errors are excluded.

`check-dsd` needs **no system dependencies**. It parses the `.dsf`/`.dff` container itself, pulls
the raw 1-bit stream, and measures its full-band power spectrum up to the DSD Nyquist (~1.41 MHz for
DSD64). That
exposes the one fingerprint a transcoder can't cheaply fake: **noise shaping** — the Sigma-Delta
quantization noise a genuine DSD master pushes up into 50–100 kHz (a strong positive slope). A
PCM/lossy source converted to DSD lacks that rise and often still carries a CD/lossy cutoff in the
baseband. The bitstream is processed streaming, so memory stays decoupled from file size.

Each file is judged **Pass** / **Suspicious** / **Unsupported** from three metrics: noise-shaping
slope (dB/oct), ultrasonic energy ratio (>50 kHz), and baseband cutoff (≤24 kHz only, so a DXD
workflow's 176 kHz corner is never mistaken for a CD wall). The **slope is primary** and gates how
the cutoff is read: when it confirms genuine SDM, a baseband cutoff is taken as natural master
roll-off and only a hard low cliff (<16.5 kHz) still convicts — a 2020 vocal/acoustic master rolling
off at ~19 kHz is *not* flagged. Only when the slope is flat does a mid-band cutoff count as
corroborating evidence of a PCM/lossy source.

Separately, a **sharp brick-wall step right at 22.05 kHz** (a `cd_wall` flag) convicts even with a
genuine slope: it is the digital-ADC fingerprint that survives a CD→DSD re-modulation, distinct from
a gentle analog roll-off. (In testing this flagged a 1993 CD-era album whose DSD reissue carries an
album-wide 22.05 kHz wall, while a 1977 analog-master DSD and a 2020 native DSD show no such step.)

```
== Summary ==
  ✅ Pass          124
  🚩 Suspicious    8
  ⛔ Unsupported   3
  ✖  Parse error   0
```

> **Status:** v1.0. It parses **DSF** and **DFF** (uncompressed); **DST-compressed** DSD reports
> `Unsupported`. The thresholds (`--min-slope 6.0`,
> `--min-hf-ratio 0.05`) are *starting* defaults — calibrate them against labelled real/fake/DXD
> samples before trusting borderline verdicts. Run `check-dsd --help` for all knobs (`--fft-size`,
> `--slope-lo/-hi`, `--hf-threshold`, `--format json`, `-v`).

> **Performance:** every frame is FFT-analyzed (no subsampling), but the per-file FFT work runs in
> parallel across CPU cores, and the result is bit-for-bit identical to a single-threaded sweep.
> The speedup holds as files grow, and libraries also fan out across files. Measured per file on a
> modern multi-core machine:
>
> | Rate | File size | Single-threaded | Parallel | Speedup |
> |------|-----------|-----------------|----------|---------|
> | DSD64  | 186 MB | 3.3 s  | 0.87 s | 3.8× |
> | DSD256 | 894 MB | 12.6 s | 4.1 s  | 3.1× |

**Export a spectrum** for plotting (the genuine-vs-fake comparison that drives calibration):

```bash
cargo run --release -- export-spectrum "track.dsf" -o track.csv   # or --channel 0
```

It writes `frequency_hz,power_db` rows (default `<file>.spectrum.csv`, all channels mixed). Feed it
to gnuplot/matplotlib/Excel — a genuine DSD shows the baseband, then a steep noise-shaping rise past
50 kHz; a PCM/lossy-sourced fake shows a flat ultrasonic region (and often a CD/lossy baseband
cutoff).

The thresholds and the calibration method (with a first verified real-DSD reference sample) are
documented in [`docs/calibration.md`](docs/calibration.md).

## Limitations

This is a **heuristic**, not proof. The 320k blind spot below is the clearest example — here is a
genuine lossless track next to a 320k MP3 transcode, both 48 kHz, viewed in Spek:

| Genuine lossless | 320k MP3 transcode |
|------------------|--------------------|
| ![Genuine lossless spectrogram — energy extends naturally to the top](docs/images/spectrogram-genuine-lossless.png) | ![320k transcode spectrogram — hard low-pass wall near 20 kHz](docs/images/spectrogram-fake-320k.png) |

The genuine file's energy extends naturally toward the top; the 320k transcode has a hard low-pass
**wall near ~20 kHz**. A human eye spots the wall instantly, but it sits right where plenty of real
lossless rolls off, so the cutoff metric can't separate them and reads the fake as ✅ — exactly why
you should eyeball suspect files in Spek.

The full set of caveats:

- **False positives:** classical, acoustic, vocal, ambient, and old recordings naturally have
  little high-frequency energy and may show up as ⚠️ or 🚩. Interludes, skits, and solo-piano
  tracks routinely do. Use album-wide patterns to prioritize manual review.
- **False negatives — high-bitrate and transparent codecs are the blind spot.** Round-trip tests
  show 128k fakes are caught reliably (~16.5 kHz), but the cliff heuristic only works against codecs
  that apply a low, hard lowpass. It cannot see:
  - **320k MP3** — low-passes at ~20 kHz, overlapping where genuine lossless naturally rolls off.
  - **High-bitrate AAC (256k+)** — soft lowpass at ~19–20 kHz, in that same overlap. AAC's
    sub-cutoff notches are *reported* (detector #3) but never drive the verdict — too noisy on
    natural musical nulls.
  - **Opus** — at fullband bitrates it has no lowpass wall at all and is transparent by design, so
    there is no cliff to find; it reads ✅ every time.

  No cutoff-based metric can separate these from genuine lossless. This tool catches obvious
  low-bitrate fakes, not transparent ones.
- **It assumes non-adversarial input — a cutoff cliff can be deliberately forged.** Every detector
  here is passive: it reads what the encoder happened to leave behind. Two adversarial cases defeat
  it outright:
  - **The low-pass is optional.** MP3/AAC do not *require* a hard high-frequency lowpass; some
    encoders and settings skip it. With no cliff to find, the cutoff metric has nothing to read and
    the file passes.
  - **The cliff can be synthesized back in.** Harmonic exciters / "air effect" processing regenerate
    high frequencies from the surviving lower harmonics, painting energy back above the original
    lowpass. A 128k file whose treble was gone can be made to *look* full-band again, reading ✅.
  Both are real techniques used in the "scene" specifically to pass automated quality control. This
  tool is built for the casual case — libraries of unknown provenance where fakes are lazy
  transcodes, not files deliberately processed to beat a detector. Defeating active forgery needs
  detectors that read what lossy compression *destroys* rather than what it leaves behind — transient
  precision and codec frame structure (see [ROADMAP.md](./ROADMAP.md)) — which are far harder to fake
  after the fact.
- **Hi-Res thresholds are heuristic too.** The upsample check assumes genuine Hi-Res content
  reaches past ~28 kHz; a legitimate master that genuinely rolls off below that (rare — usually an
  old analog source) can read 🔼. The thresholds ship as reasoned defaults pending calibration
  against a labelled Hi-Res fixture set.
- **DSD goes through [`check-dsd`](#dsd-authenticity-check-dsd)**, not `check` — it is analyzed
  natively from the 1-bit stream (no ffmpeg, no decode-to-PCM).
- **Performance:** it decodes every track in full, so a large library takes a few minutes (it runs
  on all CPU cores). Single-file checks are near-instant.

Its job is to **batch-flag the highly suspicious files** in a large library. Always confirm a
flagged file by eyeballing its spectrogram in a tool like [Spek](https://www.spek.cc/) before
drawing conclusions.

Planned mitigations for these limitations are tracked in [ROADMAP.md](./ROADMAP.md).

## License

GPL-3.0 — see [LICENSE](./LICENSE).
