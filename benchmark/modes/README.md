# Release decision for PCM review modes

**Keep fast as the default. Offer deep and forensic explicitly.** The two
model-assisted modes meet all three numerical gates on the published
holdout. Both miss 12 of 13 MP3 320 round trips after low-pass filtering.
Both depend on a separate executable and sample only part of longer tracks.
A new album split and full tracks are needed before reconsidering the
default. This release adds a way to inspect the evidence, with no claim
of a default recall improvement.

## Paired results

Use the [frozen pilot](../README.md) and [development rules](calibration.md).
The pilot has 7 development masters in one album cluster and 13 holdout
masters in 12 clusters. The holdout was isolated when the pilot was built.
Its component results are public, so this replay is **not a fresh blind
test**. The 65 high-rate examples are five encodes of each of 13 sources.
Neither their count nor zero false alerts on 13 originals establishes a
one-point population false-alert bound.

The [development](results/dev.tsv) and [holdout](results/blind.tsv) tables
report each transformation, genre and channel count for the baseline and CLI
modes. Every score below uses the same 247 verified holdout PCM files.
Directly lossy containers, rate conversion to Hi-Res and native DSD have
separate tasks. Fast and the baseline use the strong DSP alert for this
comparison. Model-assisted modes use the separate history decision. The CLI
always retains the individual DSP verdict.

| Holdout | High-rate hits /65 | Original false alerts /13 | MP3 128 hits /13 | All true alerts /182 | All false alerts /65 | Abstentions /247 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Frozen #2 | 20 | 4 | 12 | 72 | 29 | 0 |
| Fast | 18 | 4 | 12 | 66 | 29 | 0 |
| Deep | 65 | 0 | 13 | 169 | 0 | 0 |
| Forensic | 65 | 0 | 13 | 169 | 0 | 18 |

Forensic abstained on five positives and thirteen negatives, including two
originals. It returned no signal on eleven originals. A missed positive
includes an abstention. Negative abstentions contribute to the false-alert
denominator but never count as true negatives. The separate coverage column
reports the share with a decision, distinct from the model's planned
fraction of each recording. `narrowed` is a weak bandwidth warning.

| Change vs frozen #2, percentage points | Required | Fast, paired 95% interval | Deep and forensic, paired 95% interval |
| --- | ---: | ---: | ---: |
| High-rate recall | ≥+5 | −3.08 [−10.00, 0.00] | +69.23 [+46.15, +91.67] |
| Original false-alert rate | ≤+1 | 0.00 [0.00, 0.00] | −30.77 [−53.85, −8.33] |
| MP3 128 recall | ≥−1 | 0.00 [0.00, 0.00] | +7.69 [0.00, +20.00] |
| MP3 320 then low-pass recall | Review | 0.00 [0.00, 0.00] | −92.31 [−100.00, −75.00] |

The [#2 scorer](../score.py) computes the change in strong-alert rate per
transformation. Each high-rate group has 20% weight. All 5,000 bootstrap
draws resample entire albums, pairing the methods and preserving the
transformations of every master. A single development cluster yields no
interval. NA also marks undefined rates and pooled rows without a paired
statistic. A zero-width interval reflects agreement on these few sources.

## Which evidence matters?

On development, fast, deep and forensic found 25, 35 and 35 of 35 high-rate
encodes. Deep flagged one of 35 negative controls. Forensic withheld that
decision and three others. These are the same masters used for threshold
selection.

The following variants each change one part of forensic. All numbers use
the same files and the rules were fixed before the combined replay. Except
for removing the model, every variant found 169/182 holdout positives with
zero new false alerts. The differences are chiefly in withheld decisions.

| Variant | Dev abstentions /133 | Holdout abstentions /247 | Effect |
| --- | ---: | ---: | --- |
| Forensic | 4 | 18 | Reference for the ablations |
| `no_model` | 133 | 247 | No history decision. DSP remains available. |
| `no_coverage` | 4 | 18 | All excerpts have 96–100% planned coverage. |
| `no_margin` | 2 | 18 | A single 0.50 boundary restores the m23 gain false alert on dev. |
| `no_conflict_guard` | 2 | 0 | Treats all 18 holdout conflicts as no signal. |
| `shape_guard` | 12 | 32 | Uses the cliff alone as the conflict check. |
| `sparsity_guard` | 8 | 21 | Uses time-frequency sparsity alone. |
| `plus_codec` | 4 | 18 | Permits the offline #7 vote as an extra alert. No incremental hits. |

The individual [#3 model](../lossprint/README.md), [#6 history signal](../time_frequency/README.md)
and [#7 joint probe](../codecs/README.md) detected 65, 30 and 33 of 65 high-rate
examples, respectively. They flagged 0, 13 and 0 of 65 negative controls.
The codec experiment stays offline. A positive #6 signal can veto a low
model result in forensic. Neither it nor the cutoff contributes an extra
alert vote. Both can react to the same low-pass operation.

## Cases worth reviewing

* **False alerts.** Fast flagged original masters m55, m56, m62 and m67
  and all 13 low-pass-only controls. Deep flagged development m23 after
  −6 dB gain. Its score rose from 0.06548 to 0.57177. Forensic abstained.
* **Misses.** The model missed twelve filtered MP3 320 examples. Forensic
  withheld four of those decisions. On m57 after MP3 320 and resampling,
  fast passed the file, deep returned no signal at 0.00234 and forensic
  withheld judgment because the #6 signal disagreed.
* **Attribution.** The model called m57 AAC 128 WMA and the filtered m70
  MP3 320 AAC. Family and bitrate estimates do not establish the exact chain.
* **Sampling gaps.** In the [local edit control](../lossprint/README.md#results-on-the-frozen-excerpts)
  a five-second transcode fell between sampled windows. Removing the
  coverage guard yields no signal at 0.0000165 on 66.7% planned coverage.
  Both shipped model modes abstain at that score and coverage. A positive
  observation can still identify evidence localized to sampled windows.

## Reproduce

From the repository root, Python 3.10 or newer can recompute these tables
with the standard library alone. No recordings, executable or model are
needed. The replay joins every input by ID and SHA-256 before selecting
verified PCM. It validates the original split and model sampling plans.

```sh
python3 -m unittest benchmark.modes.test_replay -v
python3 -m benchmark.modes.replay
```

Use `--write NEW_DIRECTORY` to inspect fresh tables separately. To compare a
locally generated report with the published predictions, supply the split,
mode and report path. The input should be the pilot's flat audio directory
or its verified PCM subset. The comparison checks file membership, DSP
verdict and frame counts, model estimates and score, planned windows,
unsampled ranges and history decisions for each verified PCM input.

```sh
python3 -m benchmark.modes.replay --compare dev forensic "$w/reports/dev-forensic.json"
```

## End-to-end runtime

One run per mode on a 12-core Apple M3 Pro with 18 GiB, macOS arm64, Rust
1.96.0 release build and the checksum-verified lossprint 1.1.0 executable.
The [timings](results/timings.jsonl) cover all 147 development and 273
holdout files, including direct AAC and high-rate controls. Both model
modes scored exactly 133 and 247 ordinary PCM files, respectively. Each
scan used one DSP worker and at most one model process with one worker.
Times include startup, decoding, optional inference and JSON output.
Peak RSS is the child high-water mark reported by wait4, including model
work on this host. Timing noise and other activity affect small differences.

| Split | Mode | Seconds | Audio seconds per second | Peak RSS MiB |
| --- | --- | ---: | ---: | ---: |
| Dev | fast | 2.29 | 929.5 | 5.27 |
| Dev | deep | 44.47 | 47.9 | 943.19 |
| Dev | forensic | 52.01 | 41.0 | 990.80 |
| Holdout | fast | 4.26 | 928.8 | 5.59 |
| Holdout | deep | 87.55 | 45.2 | 1093.42 |
| Holdout | forensic | 84.38 | 46.9 | 1134.19 |

After [fixture generation](../README.md#generate-and-repeat), point `BIN` to
the [local lossprint executable](../lossprint/README.md) and use a fresh
directory for the reports. This measurement script runs on macOS and Linux.
All six reports matched the stored predictions. Raw reports stay local.

```sh
cargo build --release --locked
python3 -m benchmark.modes.measure target/release/lossless-checker "$BIN" "$w/pilot" "$w/reports"
for part in dev blind; do
  for mode in fast deep forensic; do
    python3 -m benchmark.modes.replay --compare "$part" "$mode" "$w/reports/$part-$mode.json"
  done
done
```
