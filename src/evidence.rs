//! Optional provenance review. Never change the decoder status or the DSP verdict.
use std::path::Path;

use clap::ValueEnum;
use serde::Serialize;

use crate::check::{Outcome, State};
use crate::model::{self, ModelEvidence};
use crate::verdict::Verdict;

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Offline channel-power analysis. Never starts an external program.
    Fast,
    /// Also ask the local lossprint CLI for a compression-history score.
    Deep,
    /// Show time-frequency evidence, conflicts and a conservative history decision.
    Forensic,
}

#[derive(Serialize)]
pub struct Evidence {
    pub model: ModelEvidence,
    pub history: History,
    pub sample_rate_origin: RateOrigin,
    pub conflicts: Vec<&'static str>,
}

#[derive(Serialize)]
pub struct RateOrigin {
    pub decision: &'static str,
    pub basis: &'static str,
    pub edge: Option<bool>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Alert,
    NoSignal,
    Abstain,
    Skipped,
}

impl Decision {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Alert => "alert",
            Self::NoSignal => "no_signal",
            Self::Abstain => "abstain",
            Self::Skipped => "skipped",
        }
    }

    pub fn signal(&self) -> Option<bool> {
        match self {
            Self::Alert => Some(true),
            Self::NoSignal => Some(false),
            Self::Abstain | Self::Skipped => None,
        }
    }
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct History {
    pub decision: Decision,
    pub reason: &'static str,
}

// Frozen development rules in benchmark/modes. An uncalibrated score is not
// a probability. A positive local signal needs no assumption about the gaps.
const MIN_COVERAGE: f64 = 0.90;
const FORENSIC_HIGH: f64 = 0.60;
const FORENSIC_LOW: f64 = 0.20;
const DEEP_HIGH: f64 = 0.50;

fn decide(mode: Mode, score: f64, coverage: f64, texture: Option<bool>) -> History {
    use Decision::*;
    let threshold = if mode == Mode::Forensic {
        FORENSIC_HIGH
    } else {
        DEEP_HIGH
    };
    let (decision, reason) = if score >= threshold {
        (
            Alert,
            if coverage < MIN_COVERAGE {
                "local_model_signal"
            } else {
                "model_signal"
            },
        )
    } else if coverage < MIN_COVERAGE {
        (Abstain, "insufficient_coverage")
    } else if mode == Mode::Forensic && score > FORENSIC_LOW {
        (Abstain, "ambiguous_score")
    } else if mode == Mode::Forensic && texture == Some(true) {
        (Abstain, "conflicting_evidence")
    } else {
        (NoSignal, "below_threshold")
    };
    History { decision, reason }
}

impl Evidence {
    fn collect(mode: Mode, track: &Outcome, model: ModelEvidence) -> Self {
        let mut conflicts = Vec::new();
        let (history, rate) = match &track.state {
            State::Ok {
                verdict, features, ..
            } => {
                let diag = features.diagnostics.as_deref();
                let texture = diag.and_then(|d| d.lossy_history.combined);
                let edge = diag.and_then(|d| d.upsampling.candidate);
                let hires = track.info.sample_rate.is_some_and(|r| r > 48_000);
                let up = *verdict == Verdict::Upsampled;
                let rate = if hires {
                    if edge.is_some_and(|e| e != up) {
                        conflicts.push("extension_vs_rate_edge");
                    }
                    RateOrigin {
                        decision: if up {
                            "possible_upsampling"
                        } else {
                            "no_alert"
                        },
                        basis: "high_rate_extension",
                        edge,
                    }
                } else {
                    RateOrigin {
                        decision: "not_assessed",
                        basis: "not_high_rate",
                        edge,
                    }
                };
                let history = match (model.status, model.score, model.planned_coverage) {
                    ("ok", Some(score), Some(coverage)) => {
                        let decision = decide(mode, score, coverage, texture);
                        if mode == Mode::Forensic {
                            // The cutoff and texture can reflect the same filter.
                            // Surface disagreements, never sum bandwidth votes.
                            if (score >= FORENSIC_HIGH && *verdict == Verdict::Clean)
                                || (score <= FORENSIC_LOW && *verdict == Verdict::Suspect)
                            {
                                conflicts.push("cutoff_vs_model");
                            }
                            if (score <= FORENSIC_LOW && texture == Some(true))
                                || (score >= FORENSIC_HIGH && texture == Some(false))
                            {
                                conflicts.push("texture_vs_model");
                            }
                        }
                        decision
                    }
                    _ => History {
                        decision: Decision::Abstain,
                        reason: model.reason.unwrap_or("model_unavailable"),
                    },
                };
                (history, rate)
            }
            other => (
                History {
                    decision: Decision::Skipped,
                    reason: other.reason().unwrap_or("input_unavailable"),
                },
                RateOrigin {
                    decision: "not_assessed",
                    basis: "input_unavailable",
                    edge: None,
                },
            ),
        };
        Self {
            model,
            history,
            sample_rate_origin: rate,
            conflicts,
        }
    }
}

/// Share the decoder status gate between single-file and directory scans.
/// Model work is batched independently of the number of DSP workers.
pub fn analyze(mode: Mode, binary: Option<&Path>, tracks: &mut [Outcome]) {
    if mode == Mode::Fast {
        return;
    }
    let models = model::scan(binary, tracks);
    assert_eq!(models.len(), tracks.len());
    for (track, model) in tracks.iter_mut().zip(models) {
        track.evidence = Some(Box::new(Evidence::collect(mode, track, model)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_are_inclusive_and_coverage_only_limits_negative_claims() {
        use Decision::*;
        use Mode::*;
        for (mode, score, coverage, texture, expected, reason) in [
            (Deep, 0.5, 1.0, None, Alert, "model_signal"),
            (Deep, 0.499, 0.90, Some(true), NoSignal, "below_threshold"),
            (Deep, 0.499, 0.899, None, Abstain, "insufficient_coverage"),
            (Forensic, 0.6, 0.2, Some(false), Alert, "local_model_signal"),
            (Forensic, 0.6, 1.0, None, Alert, "model_signal"),
            (Forensic, 0.599, 1.0, Some(true), Abstain, "ambiguous_score"),
            (Forensic, 0.201, 1.0, None, Abstain, "ambiguous_score"),
            (
                Forensic,
                0.2,
                0.90,
                Some(true),
                Abstain,
                "conflicting_evidence",
            ),
            (Forensic, 0.2, 0.90, None, NoSignal, "below_threshold"),
            (
                Forensic,
                0.1,
                0.89,
                Some(false),
                Abstain,
                "insufficient_coverage",
            ),
        ] {
            assert_eq!(
                decide(mode, score, coverage, texture),
                History {
                    decision: expected,
                    reason
                }
            );
        }
    }
}
