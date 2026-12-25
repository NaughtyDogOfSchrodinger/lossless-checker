//! Single entry point for PCM checks. Only a complete and informative decode
//! can carry a verdict. Other outcomes are mutually exclusive.

use std::path::{Path, PathBuf};

use crate::decode::{decode_audio, Audio, DecodeError, TrackInfo};
use crate::spectrum::{SpectralFeatures, Spectrum, SpectrumOpts};
use crate::verdict::{check_band, classify, Verdict};

pub struct Outcome {
    pub path: PathBuf,
    pub info: TrackInfo,
    pub state: State,
    pub evidence: Option<Box<crate::evidence::Evidence>>,
}

pub enum State {
    Ok {
        verdict: Verdict,
        features: SpectralFeatures,
        nyquist: f32,
    },
    KnownLossy,
    Inconclusive(&'static str),
    Partial(DecodeError),
    Error(DecodeError),
}

impl State {
    pub fn status(&self) -> &'static str {
        match self {
            Self::Ok { .. } => "ok",
            Self::KnownLossy => "known_lossy",
            Self::Inconclusive(_) => "inconclusive",
            Self::Partial(_) => "partial",
            Self::Error(_) => "error",
        }
    }

    pub fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Ok { .. } => None,
            Self::KnownLossy => Some("lossy_codec"),
            Self::Inconclusive(reason) => Some(reason),
            Self::Partial(e) | Self::Error(e) => Some(e.reason),
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Partial(e) | Self::Error(e) => Some(&e.detail),
            _ => None,
        }
    }
}

pub fn analyze_file(path: &Path, opts: SpectrumOpts) -> Outcome {
    let mut info = TrackInfo::default();
    let mut spectrum = None;
    let decoded = decode_audio(path, &mut info, |samples, rate, channels| {
        spectrum
            .get_or_insert_with(|| Spectrum::new(rate, channels, opts.diagnostics))
            .push(samples);
    });
    let state = match decoded {
        Err(e) if info.valid_frames == 0 => State::Error(e),
        Err(e) => State::Partial(e),
        Ok(Audio::KnownLossy) => State::KnownLossy,
        Ok(Audio::Pcm { sample_rate }) => {
            match check_band(sample_rate).and_then(|()| spectrum.ok_or("too_short")?.finish(opts)) {
                Ok(features) => State::Ok {
                    verdict: classify(&features, sample_rate),
                    features,
                    nyquist: sample_rate as f32 / 2.0,
                },
                Err(reason) => State::Inconclusive(reason),
            }
        }
    };
    Outcome {
        path: path.to_path_buf(),
        info,
        state,
        evidence: None,
    }
}
