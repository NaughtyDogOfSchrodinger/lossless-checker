# Roadmap

[Progress and tasks / 中文任务清单](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/1) · [Current limitations](./README.md#limitations)

Can we find high-bitrate MP3, AAC and Opus transcodes without flagging more genuine recordings?
A 320 kbps MP3 can retain energy near 20 kHz. A genuine acoustic recording may have little
energy above 16 kHz. Moving one cutoff threshold trades one error for the other.

We plan to measure traces of **prior lossy encoding** alongside the existing bandwidth check.
Each of these questions needs its own result and evaluation.

- **Compression history.** Does decoded PCM show evidence of a previous lossy encode?
- **Sample-rate history.** Does a high-rate container show evidence of upsampling?
- **DSD provenance.** Which noise-shaping and baseband features are present in the 1-bit stream?

A CD source can be upsampled without a lossy encode. Noise shaping can be present after
PCM-to-DSD conversion. A clean scan means we found no convincing artifact. It cannot certify
the recording chain.

## Work sequence

The table describes proposed work. The CLI and defaults in the [README](./README.md#usage)
remain current. Research tasks can finish with a documented decision to drop a detector.

| Priority | Task | Deliverable | Depends on |
| --- | --- | --- | --- |
| P0 | [#2 Benchmark](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/2) | Frozen baseline, paired test data and reproducible metrics | Start here |
| P0 | [#3 Model comparison](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/3) | Independent evaluation of lossprint and a decision on integration | #2 for scoring |
| P0 | [#4 Input checks](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/4) | Explicit handling of partial, uninformative and already lossy inputs | Independent |
| P0 | [#10 Maintenance](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/10) | Output path protection, consistent cutoff labels and regression CI | Independent |
| P1 | [#5 Channel analysis](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/5) | Bounded-memory, whole-track power spectra per channel | #4 for decoding |
| P1 | [#6 Spectral features](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/6) | Short-time artifacts and a separate upsampling evaluation | #5 |
| P1 | [#7 Quantization study](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/7) | AAC and MP3 prototypes, failure cases and runtime | #2 |
| P1 | [#9 Album review](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/9) | Review order based on the share of comparable tracks | #4 |
| P2 | [#8 Combined results](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/8) | Calibrated evidence, CLI modes and a release decision | Findings from #2–#7 |

## First experiment

The [paired pilot and frozen baseline](benchmark/README.md) include all per-file
results and commands to reproduce the measurements locally. The [lossprint
comparison](benchmark/lossprint/README.md) supports keeping that CLI optional.
It detected all 65 high-rate round trips on this small holdout, but missed 12 of
13 MP3 320 round trips after low-pass filtering.

Freeze the [current classifier](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/blob/29d1480b126a060c08f94f95594bcad7394e802d/src/verdict.rs#L78-L100)
and compare it with [lossprint](https://github.com/maxdjohnson/lossprint) on the **same files**.
Include files that pass the cutoff test. Preselecting only flagged tracks would hide precisely the
misses we want to measure.

Start with the standalone CLI on local audio. Record the model version, threshold, window coverage,
unsupported inputs, elapsed time and peak memory. Inspect disagreements between the model and the
cutoff rule. Check the Rust toolchain, license, binary size and offline builds across our release
targets before proposing a library dependency. The [model card](https://huggingface.co/maxdj/lossprint)
provides a comparison point. Its results need independent replication here.

### Test design

- Pair verified masters with MP3 (128/192/256/320 kbps), AAC (128/256/320 kbps) and Opus
  round trips. Include mono, stereo, quiet acoustic material, older masters and bright recordings.
  Record the encoder, version, settings and processing chain. The existing library is useful for
  observing distributions. Only verified sources count as ground truth.
- Keep each album, master and all its derivatives in one partition. Use development data to
  select thresholds and freeze them before scoring the blind set. Reserve fresh holdouts for
  later iterations. Publish reproducible recipes and only audio we have rights to share.
- Add controls for filtering alone, resampling alone, gain changes, EQ and regenerated highs.
  Use generated signals for regression tests. Estimate music-library error rates on real music.
- For ordinary PCM, compare strong transcode alerts with the baseline `suspect` verdict.
  Report `narrowed` separately. Keep directly detected lossy codecs out of the round-trip score.
  Count abstentions on valid transcodes as misses and disclose coverage and failures.

### Proposed criteria for a default change

Fix the high-bitrate groups and weights before testing. Report per-codec and per-bitrate counts,
confusion matrices, abstention rates, paired differences and 95% intervals from resampling albums.
These are proposed targets in **percentage points**, relative to the frozen baseline.

| Metric | Target change |
| --- | --- |
| High-bitrate transcode recall | At least +5 pp |
| False alerts on genuine lossless tracks | At most +1 pp |
| Recall on 128 kbps MP3 round trips | At least −1 pp |

If uncertainty is too wide to support the decision or a key subgroup regresses, keep the
candidate optional. Publish the trade-offs and the sample gaps.

## Independent DSP work

**Preserve channel evidence.** [Waveform averaging](./src/decode.rs) can cancel a high-frequency
component present in both channels with opposite polarity. Test a 1 kHz common tone plus a
20.5 kHz tone with either polarity. Accumulate per-channel powers across decoder blocks and
verify that changing block boundaries preserves results. Evaluate mid/side energy and correlation
only where stereo evidence is informative. Natural mono and heavily panned mixes need controls.

**Measure local structure.** Extend [spectral analysis](./src/spectrum.rs) with transition width,
slope, persistence of cutoff edges and the duration and area of low-energy regions. Compare each
feature with natural roll-off and deliberate low-pass controls. For Hi-Res, test observable edges
near 22.05, 24 and 48 kHz against the current 28 kHz and −70 dB rules. Include native high-rate,
upsampled and transcoded-then-upsampled material. Ultrasonic noise alone cannot establish origin.

**Look for codec-specific traces.** Start with [AAC quantization residuals](https://aes.org/publications/elibrary/elibrary-page/?id=19892)
across candidate frame offsets and window types. MP3 needs its own hybrid filter bank. Compare
candidate frame periods with off-grid controls, musical rhythms and tones. Measure sensitivity to
trimming, gain, resampling and high-frequency enhancement. Record when a trace disappears.

## Reporting and rollout

- Separate processing status and reason from the audio verdict. A truncated decode, silence,
  insufficient samples or an unobservable frequency band can leave a question unanswered.
  Distinguish AAC from ALAC in M4A. Keep stable machine keys and version the JSON format.
- Protect input audio from report and CSV path collisions. Align PCM text with the existing
  16.8 kHz boundary and keep DSD's 16.5 kHz rule separate.
- Candidate modes are `fast` for DSP, `deep` for optional model scoring and `forensic` for
  combined evidence. Explain conflicts, skipped analysis, coverage and estimated codec family.
  Keep offline operation and the model-free build. Calibrate any reported probability.
- Use album consensus to rank manual review. Separate sibling albums, specify multi-disc handling
  and show matching, eligible and excluded track counts. Preserve each track's own result.

## Further research

- Test onset sharpness and pre-echo only on tracks with enough attacks. Include legato and ambient
  controls. Consider training a custom model if the comparison exposes repeatable gaps.
- Keep [native DSD calibration](./docs/calibration.md) independent. Collect DSD64/128/256, DXD
  and high-order CD-to-DSD references for slope and `cd_wall` evaluation. DST decoding and a
  possible DSD-to-PCM analysis path remain separate follow-ups.
- Preserve the [parallel DSD FFT](./src/dsd/welch.rs) across complete frames. Earlier frame
  subsampling changed narrow-band measurements and slope estimates.
