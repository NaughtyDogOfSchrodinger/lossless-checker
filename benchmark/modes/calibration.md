# History rules for the #2 replay

The seven development masters supply 133 eligible PCM files from one
album cluster. The scorer keeps all 19 transformations per master.
These are operational thresholds for a score, without probability calibration.

* **Fast** retains the channel-power cutoff. Only `suspect` counts as a
  strong alert in this comparison. The bandwidth verdict is always separate.
* **Deep** uses lossprint's threshold of 0.50. Accept a positive score even
  for a short sampled region. A lower score requires at least 90% planned
  coverage to return no signal. Otherwise abstain.
* **Forensic** uses the same sampling guard. Scores ≥0.60 alert. Scores
  ≤0.20 can return no signal except when #6's combined diagnostic flags
  a possible transcode. In that conflict or in the open (0.20, 0.60) band,
  abstain. #6 cannot promote a negative or a missing score to an alert.
  If #6 is unavailable, a covered low score can still stand alone.
* A missing model score or sampling plan always causes abstention on eligible PCM in deep
  and forensic. A failure of the shared input checks skips history inference.
  Both the effective cutoff and #6 can reflect the same filtering operation.
  The rules never add them together. Upsampling is a separate question.

## Choosing the thresholds

At 0.50 the only false model alert among the 35 development negatives is
m23 after −6 dB gain (0.571773). The two weakest true model alerts are
m23 AAC 320 and AAC 256 (0.61981 and 0.62014). A 0.60 cutoff separates
these on development. The largest other negative is m23 EQ (0.06971),
while m60 MP3 320 after low-pass scores 0.45766. We picked 0.20 inside
this gap to withhold a negative decision on the latter. Filtering can
still drive a true transcode well below 0.20.

Coverage is a guard, not a fitted threshold. All development excerpts
cover 96–100% of their frames. The 90% minimum keeps those usable and
abstains on the [documented local edit](../lossprint/README.md#results-on-the-frozen-excerpts)
with 66.7% planned coverage and no positive score. The model's actual
sampling is not reported by its CLI.

The [rules](rules.py) freeze these choices before the combined replay.
A subsequent input validation fix rejects a missing sampling plan even
for high scores. Every scored reference includes a plan, so the change
leaves all reported measurements unchanged. Individual methods and the
#2 holdout have already been published. This
exercise cannot provide independent confirmation on fresh albums.
For a default change, use the [original gates](../protocol.json) and
check paired intervals, transformations and coverage as well as the
three point estimates. Keep fast as the default if evidence is inadequate.
