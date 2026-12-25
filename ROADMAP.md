# Roadmap

[Progress and tasks / 中文任务清单](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/issues/1) · [Current limitations](./README.md#limitations)

Can we find high-bitrate MP3, AAC and Opus transcodes without flagging more genuine recordings?
A 320 kbps MP3 can retain energy near 20 kHz. A genuine acoustic recording may have little
energy above 16 kHz. Moving one cutoff threshold trades one error for the other.

We measure traces of **prior lossy encoding** alongside the existing bandwidth check.
Each of these questions needs its own result and evaluation.

- **Compression history.** Does decoded PCM show evidence of a previous lossy encode?
- **Sample-rate history.** Does a high-rate container show evidence of upsampling?
- **DSD provenance.** Which noise-shaping and baseband features are present in the 1-bit stream?

A CD source can be upsampled without a lossy encode. Noise shaping can be present after
PCM-to-DSD conversion. A clean scan means we found no convincing artifact. It cannot certify
the recording chain.

## Work sequence

The table links each work item to its requirements. The CLI and defaults in the [README](./README.md#usage)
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

## P1 results

- [Channel analysis](benchmark/stream/README.md) retains the 20.5 kHz signal
  with either polarity. One- and ten-minute WAVs used the same peak RSS.
  Power averaging changes some cutoffs and costs throughput.
- [Time-frequency comparisons](benchmark/time_frequency/README.md) support
  keeping history and resampling signals behind `check --diagnostics`. The
  gain on the published holdout has a wide uncertainty interval. Sharp
  filters alone still trigger false alerts.
- [AAC and MP3 probes](benchmark/codecs/README.md) remain offline. Postprocessing
  can erase the signals. They add no high-rate hits to the lossprint reference
  on this pilot. Use fresh masters before deciding on integration.
- [Album review](README.md#album-review) ranks comparable evidence for PCM
  and DSD. The grouping and review order leave per-track results unchanged.

## Reporting and rollout

- Separate processing status and reason from the audio verdict. A truncated decode, silence,
  insufficient samples or an unobservable frequency band can leave a question unanswered.
  Distinguish AAC from ALAC in M4A. Keep stable machine keys and version the JSON format.
- Protect input audio from report and CSV path collisions. Align PCM text with the existing
  16.8 kHz boundary and keep DSD's 16.5 kHz rule separate.
- [P2 release decision](benchmark/modes/README.md) keeps `fast` as the offline
  default. The optional `deep` and `forensic` modes use a separate local model.
  The pilot met all three numerical targets for model evidence but exposed
  low-pass failures and sampling gaps. Scores remain uncalibrated.
  See [mode selection and JSON migration](README.md#pcm-analysis-modes).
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
