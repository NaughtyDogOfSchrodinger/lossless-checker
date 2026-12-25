//! Frequency-domain feature extraction.
//!
//! One averaged power spectrum is computed per file and reused by every detector:
//! `detect_cutoff` (where the HF energy "cliff" sits), `hires_extension_db` (how much real
//! energy lives well above the CD Nyquist — the empty-HF / fake-hi-res signal), and
//! `detect_holes` (AAC/Vorbis-style notches below the cutoff; report-only).

use std::sync::{Arc, OnceLock};

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use serde::Serialize;

use crate::diagnostics::{DiagnosticReport, Diagnostics};

/// FFT window size. Frequency resolution = sample_rate / FFT_SIZE (~5-6 Hz/bin @44.1k).
pub const FFT_SIZE: usize = 8192;
/// Moving-average window (in bins) applied to the power spectrum so isolated bins don't
/// trip the detectors.
const SMOOTH_WIN: usize = 9;
/// Band floor for the hi-res extension check. Above the CD Nyquist (22.05k) plus a margin
/// for resampler transition bands, so an upsample's soft roll-off just past 22k doesn't read
/// as genuine hi-res energy. Real hi-res content extends comfortably past this.
const HIRES_BAND_LO_HZ: f32 = 26_000.0;

// Hole-detection parameters. Reasoned defaults, pending calibration against a labelled
// fixture set (none exists yet) — kept conservative so natural musical nulls don't trip it.
const HOLE_DEPTH_DB: f32 = 35.0; // dB below the local shoulder envelope to count as a notch
const HOLE_MIN_HZ: f32 = 300.0; // minimum width so narrow natural nulls are ignored
const HOLE_SCAN_LO_HZ: f32 = 1_000.0; // ignore the bass region where wide nulls are normal
const HOLE_ENV_HZ: f32 = 1_000.0; // half-window for the shoulder (running-max) envelope

/// A detected spectral notch: a band that sits far below its surrounding shoulders.
pub struct Hole {
    pub low_hz: f32,
    pub high_hz: f32,
    pub depth_db: f32,
}

/// Everything the verdict and the reports need from the frequency domain.
pub struct SpectralFeatures {
    pub cutoff_hz: f32,
    pub holes: Vec<Hole>,
    /// Only set for declared rate > 48k: loudest energy in [CD_NYQUIST..nyquist] relative
    /// to the spectral peak, in dB. Very negative => the hi-res band is empty.
    pub hires_ext_db: Option<f32>,
    pub stereo: Option<StereoFeatures>,
    pub diagnostics: Option<Box<DiagnosticReport>>,
}

/// Detection options. `peak_db = Some(db)` selects the default peak-relative cutoff
/// method; `None` selects the legacy noise-floor method (uses `threshold_mult`).
pub struct SpectrumOpts {
    pub peak_db: Option<f64>,
    pub threshold_mult: f64,
    pub diagnostics: bool,
}

/// Power and correlation are descriptive. Neither changes the verdict.
#[derive(Serialize)]
pub struct StereoFeatures {
    pub bands: Vec<StereoBand>,
}

#[derive(Serialize)]
pub struct StereoBand {
    pub low_hz: u32,
    pub high_hz: u32,
    pub correlation: Option<f64>,
    pub mid_share: Option<f64>,
    pub side_share: Option<f64>,
    pub reason: Option<&'static str>,
}

const BINS: usize = FFT_SIZE / 2;

/// For stereo, retain L until the same frame of R arrives. Accumulate the
/// signed real cross-spectrum so that out-of-phase highs remain detectable.
struct StereoPower {
    left: Vec<Complex<f32>>,
    cross: Vec<f64>,
    dual_mono: bool,
}

impl StereoPower {
    fn new() -> Self {
        Self {
            left: vec![Complex::default(); BINS],
            cross: vec![0.0; BINS],
            dual_mono: true,
        }
    }

    fn observe(&mut self, channel: usize, bins: &[Complex<f32>]) {
        if channel == 0 {
            self.left.copy_from_slice(bins);
        } else {
            for ((sum, l), r) in self.cross.iter_mut().zip(&self.left).zip(bins) {
                *sum += (l.re * r.re + l.im * r.im) as f64;
            }
            self.dual_mono &= self.left == bins;
        }
    }

    fn finish(self, sums: &[Vec<f64>], rate: u32) -> StereoFeatures {
        let total: f64 = sums.iter().flatten().sum();
        let mut bands = Vec::new();
        let mut low_hz = 0;
        let mut lo = 0;
        for edge in [4_000, 12_000, 16_000, 20_000, 24_000, rate / 2] {
            let high_hz = edge.min(rate / 2);
            let hi = if high_hz == rate / 2 {
                BINS
            } else {
                (high_hz as usize * FFT_SIZE).div_ceil(rate as usize)
            };
            let l: f64 = sums[0][lo..hi].iter().sum();
            let r: f64 = sums[1][lo..hi].iter().sum();
            let cross: f64 = self.cross[lo..hi].iter().sum();
            // Suppress unstable normalized quantities for bands 80 dB below
            // total power or with a >20 dB channel imbalance.
            let reason = if self.dual_mono {
                Some("dual_mono")
            } else if l + r <= total * 1e-8 {
                Some("weak_band")
            } else if l.min(r) < l.max(r) * 0.01 {
                Some("panned")
            } else {
                None
            };
            // |L ± R|² = |L|² + |R|² ± 2 Re(L R*). Normalize by M + S power.
            let mid_share = reason
                .is_none()
                .then(|| (0.5 + cross / (l + r)).clamp(0.0, 1.0));
            bands.push(StereoBand {
                low_hz,
                high_hz,
                correlation: reason
                    .is_none()
                    .then(|| (cross / (l * r).sqrt()).clamp(-1.0, 1.0)),
                mid_share,
                side_share: mid_share.map(|m| 1.0 - m),
                reason,
            });
            if hi == BINS {
                break;
            }
            lo = hi;
            low_hz = high_hz;
        }
        StereoFeatures { bands }
    }
}

/// Immutable plan shared among files and Rayon workers. Scratch and the
/// pending interleaved frame belong to the file being scanned.
struct Plan {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
}

pub struct Spectrum {
    rate: u32,
    plan: &'static Plan,
    pending: Vec<f32>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    windows: u64,
    sums: Vec<Vec<f64>>,
    stereo: Option<StereoPower>,
    diagnostics: Option<Diagnostics>,
    power: Vec<f64>,
}

impl Spectrum {
    pub fn new(rate: u32, channels: usize, diagnostics: bool) -> Self {
        static PLAN: OnceLock<Plan> = OnceLock::new();
        let plan = PLAN.get_or_init(|| Plan {
            fft: RealFftPlanner::new().plan_fft_forward(FFT_SIZE),
            window: blackman_harris(FFT_SIZE),
        });
        Self {
            rate,
            plan,
            pending: Vec::with_capacity(FFT_SIZE * channels),
            input: plan.fft.make_input_vec(),
            output: plan.fft.make_output_vec(),
            scratch: plan.fft.make_scratch_vec(),
            windows: 0,
            sums: vec![vec![0.0; BINS]; channels],
            stereo: (channels == 2).then(StereoPower::new),
            diagnostics: diagnostics.then(|| Diagnostics::new(rate, channels)),
            power: vec![0.0; BINS],
        }
    }

    /// Blocks can have arbitrary lengths. Only full non-overlapping windows
    /// are transformed. The final incomplete window is discarded at EOF.
    pub fn push(&mut self, mut samples: &[f32]) {
        let size = self.sums.len() * FFT_SIZE;
        while !samples.is_empty() {
            let n = (size - self.pending.len()).min(samples.len());
            self.pending.extend_from_slice(&samples[..n]);
            samples = &samples[n..];
            if self.pending.len() == size {
                self.transform();
                self.pending.clear();
            }
        }
    }

    fn transform(&mut self) {
        let channels = self.sums.len();
        for (ch, sums) in self.sums.iter_mut().enumerate() {
            let samples = self.pending[ch..].iter().step_by(channels);
            for ((dst, x), w) in self.input.iter_mut().zip(samples).zip(&self.plan.window) {
                *dst = x * w;
            }
            self.plan
                .fft
                .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
                .expect("FFT input/output sizes match");
            // Preserve the original bin convention [0, Nyquist).
            let bins = &self.output[..BINS];
            for ((sum, power), c) in sums.iter_mut().zip(&mut self.power).zip(bins) {
                *power = c.norm_sqr() as f64;
                *sum += *power;
            }
            if let Some(stereo) = &mut self.stereo {
                stereo.observe(ch, bins);
            }
            if let Some(diagnostics) = &mut self.diagnostics {
                diagnostics.observe(ch, &self.power);
            }
        }
        self.windows += 1;
    }

    pub fn finish(self, opts: SpectrumOpts) -> Result<SpectralFeatures, &'static str> {
        if self.windows == 0 {
            return Err("too_short");
        }
        let mut energy = vec![0.0; BINS];
        for sums in &self.sums {
            for (e, sum) in energy.iter_mut().zip(sums) {
                *e += sum;
            }
        }
        for e in &mut energy {
            *e /= self.windows as f64 * self.sums.len() as f64;
        }
        if energy.iter().any(|e| !e.is_finite()) {
            return Err("invalid_spectrum");
        }
        if energy.iter().all(|&e| e == 0.0) {
            return Err("silence");
        }
        let bin_hz = self.rate as f32 / FFT_SIZE as f32;
        let smooth = smooth_spectrum(&energy);
        let cutoff_hz = detect_cutoff(&energy, &smooth, bin_hz, &opts);
        let hires_ext_db = if self.rate > 48_000 {
            let nyquist = self.rate as f32 / 2.0;
            Some(hires_extension_db(&smooth, bin_hz, nyquist).ok_or("hires_band_unobservable")?)
        } else {
            None
        };

        Ok(SpectralFeatures {
            cutoff_hz,
            holes: detect_holes(&smooth, bin_hz, cutoff_hz),
            hires_ext_db,
            stereo: self.stereo.map(|s| s.finish(&self.sums, self.rate)),
            diagnostics: self.diagnostics.map(Diagnostics::finish).map(Box::new),
        })
    }
}

/// 4-term Blackman-Harris window of length `n` (periodic form, divisor `n`).
/// Sidelobes ~-92 dB vs Hann's ~-31 dB — keeps low-band leakage from masking the
/// lossy-cutoff cliff in the high-frequency region. Reused by the DSD Welch accumulator
/// (`crate::dsd::welch`) for the same low-leakage reason.
pub(crate) fn blackman_harris(n: usize) -> Vec<f32> {
    use std::f32::consts::PI;
    const A0: f32 = 0.35875;
    const A1: f32 = 0.48829;
    const A2: f32 = 0.14128;
    const A3: f32 = 0.01168;
    (0..n)
        .map(|i| {
            let t = 2.0 * PI * i as f32 / n as f32;
            A0 - A1 * t.cos() + A2 * (2.0 * t).cos() - A3 * (3.0 * t).cos()
        })
        .collect()
}

/// Small centered moving average over the power spectrum.
fn smooth_spectrum(energy: &[f64]) -> Vec<f64> {
    let half = energy.len();
    let mut smooth = vec![0.0f64; half];
    for (i, sm) in smooth.iter_mut().enumerate() {
        let lo = i.saturating_sub(SMOOTH_WIN / 2);
        let hi = (i + SMOOTH_WIN / 2 + 1).min(half);
        let slice = &energy[lo..hi];
        *sm = slice.iter().sum::<f64>() / slice.len() as f64;
    }
    smooth
}

/// Locate the high-frequency cutoff in Hz.
///
/// Default (peak-relative): the cutoff is the highest frequency whose smoothed energy stays
/// within `db` dB of the spectrum's own peak (the loudest, usually low-mid, bin). This is
/// robust to brickwall cuts: above a hard low-pass the energy collapses far below the strong
/// mid-band reference, so faint residue no longer masquerades as real signal. Calibrated to
/// db=65 against known-answer 128k/320k round-trip fakes.
///
/// Legacy (noise-floor, `--noise-floor`): references the cutoff against the top-band noise
/// floor times a multiplier. Kept for comparison; it false-negatives on clean cuts of
/// weak-HF (orchestral/vocal) content.
fn detect_cutoff(energy: &[f64], smooth: &[f64], bin_hz: f32, opts: &SpectrumOpts) -> f32 {
    let half = energy.len();

    if let Some(db) = opts.peak_db {
        let peak = smooth.iter().cloned().fold(0.0f64, f64::max);
        let thresh = peak * 10f64.powf(-db / 10.0); // dB below peak, in power
        let mut cutoff_bin = 0usize;
        for i in (0..half).rev() {
            if smooth[i] > thresh {
                cutoff_bin = i;
                break;
            }
        }
        return cutoff_bin as f32 * bin_hz;
    }

    // Legacy noise-floor method: estimate the floor from the top 5% of bins.
    let tail_start = half * 95 / 100;
    let noise_floor: f64 = {
        let tail = &energy[tail_start..];
        tail.iter().sum::<f64>() / tail.len().max(1) as f64
    };
    let threshold = noise_floor * opts.threshold_mult;

    let mut cutoff_bin = half - 1;
    for i in (0..half).rev() {
        if energy[i] > threshold {
            cutoff_bin = i;
            break;
        }
    }
    cutoff_bin as f32 * bin_hz
}

/// For hi-res files: the loudest smoothed energy in [HIRES_BAND_LO_HZ..nyquist], in dB
/// relative to the spectral peak. A genuine hi-res master has real content here
/// (e.g. -20..-50 dB); CD/lossy content upsampled into a hi-res container leaves only the
/// reconstruction floor (≪ -70 dB). The band starts above 22k so a resampler's transition
/// roll-off just past the CD wall isn't mistaken for real hi-res energy.
fn hires_extension_db(smooth: &[f64], bin_hz: f32, nyquist: f32) -> Option<f32> {
    let peak = smooth.iter().cloned().fold(0.0f64, f64::max);
    if peak <= 0.0 {
        return None;
    }
    let lo_bin = (HIRES_BAND_LO_HZ / bin_hz).ceil() as usize;
    let hi_bin = ((nyquist / bin_hz) as usize).min(smooth.len());
    if lo_bin >= hi_bin {
        return None;
    }
    let band_max = smooth[lo_bin..hi_bin]
        .iter()
        .cloned()
        .fold(0.0f64, f64::max);
    if band_max <= 0.0 {
        return Some(-120.0);
    }
    Some((10.0 * (band_max / peak).log10()) as f32)
}

/// Find spectral notches between `HOLE_SCAN_LO_HZ` and the cutoff: contiguous bands sitting
/// `HOLE_DEPTH_DB` below the surrounding shoulder envelope and wider than `HOLE_MIN_HZ`.
/// Report-only; never feeds the verdict (too false-positive-prone on real music).
fn detect_holes(smooth: &[f64], bin_hz: f32, cutoff_hz: f32) -> Vec<Hole> {
    let half = smooth.len();
    let lo = (HOLE_SCAN_LO_HZ / bin_hz) as usize;
    let hi = ((cutoff_hz / bin_hz) as usize).min(half);
    if lo + 2 >= hi {
        return Vec::new();
    }

    // Shoulder envelope = running max over a ~1kHz half-window, so the hole itself doesn't
    // drag the reference down.
    let env_w = ((HOLE_ENV_HZ / bin_hz) as usize).max(1);

    let mut holes = Vec::new();
    let mut run_start: Option<usize> = None;
    let mut run_depth = 0.0f32;

    for i in lo..hi {
        let elo = i.saturating_sub(env_w);
        let ehi = (i + env_w + 1).min(half);
        let env = smooth[elo..ehi].iter().cloned().fold(0.0f64, f64::max);
        let here = smooth[i];

        let below_db = if env > 0.0 && here > 0.0 {
            (10.0 * (env / here).log10()) as f32 // positive = how far below the shoulder
        } else if env > 0.0 {
            120.0
        } else {
            0.0
        };

        if below_db >= HOLE_DEPTH_DB {
            if run_start.is_none() {
                run_start = Some(i);
                run_depth = 0.0;
            }
            run_depth = run_depth.max(below_db);
        } else if let Some(start) = run_start.take() {
            push_hole(&mut holes, start, i, run_depth, bin_hz);
        }
    }
    if let Some(start) = run_start.take() {
        push_hole(&mut holes, start, hi, run_depth, bin_hz);
    }
    holes
}

fn push_hole(holes: &mut Vec<Hole>, start_bin: usize, end_bin: usize, depth_db: f32, bin_hz: f32) {
    let low_hz = start_bin as f32 * bin_hz;
    let high_hz = end_bin as f32 * bin_hz;
    if high_hz - low_hz >= HOLE_MIN_HZ {
        holes.push(Hole {
            low_hz,
            high_hz,
            depth_db,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blackman_harris_endpoint_and_symmetry() {
        let w = blackman_harris(FFT_SIZE);
        // i=0: A0 - A1 + A2 - A3 ≈ 0.00006.
        assert!((w[0] - 0.00006).abs() < 1e-4, "endpoint = {}", w[0]);
        // Periodic window is even about index 0: w[i] == w[n-i].
        for i in 1..FFT_SIZE / 2 {
            assert!(
                (w[i] - w[FFT_SIZE - i]).abs() < 1e-6,
                "asymmetry at {i}: {} vs {}",
                w[i],
                w[FFT_SIZE - i]
            );
        }
    }

    /// Sum of dense tones up to `cut_hz` and nothing above => the detector should place the
    /// cutoff near `cut_hz`, well below Nyquist. Guards against a coefficient/sign typo.
    #[test]
    fn detects_brickwall_cutoff() {
        const SR: u32 = 44_100;
        const CUT_HZ: f32 = 16_000.0;
        let n = FFT_SIZE * 12;
        let mut samples = vec![0.0f32; n];
        let mut f = 100.0;
        while f < CUT_HZ {
            let step = 2.0 * std::f32::consts::PI * f / SR as f32;
            for (i, s) in samples.iter_mut().enumerate() {
                *s += (i as f32 * step).sin();
            }
            f += 100.0;
        }
        let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        for s in samples.iter_mut() {
            *s /= peak;
        }

        let mut spectrum = Spectrum::new(SR, 1, false);
        spectrum.push(&samples);
        let feat = spectrum
            .finish(SpectrumOpts {
                peak_db: Some(40.0),
                threshold_mult: 10.0,
                diagnostics: false,
            })
            .unwrap();

        let nyquist = SR as f32 / 2.0;
        assert!(
            feat.cutoff_hz < nyquist - 2_000.0,
            "cutoff not detected: {}",
            feat.cutoff_hz
        );
        assert!(
            (feat.cutoff_hz - CUT_HZ).abs() < 2_000.0,
            "cutoff off target: {} (want ~{CUT_HZ})",
            feat.cutoff_hz
        );
    }

    const RATE: u32 = 44_100;

    fn options() -> SpectrumOpts {
        SpectrumOpts {
            peak_db: Some(65.0),
            threshold_mult: 10.0,
            diagnostics: false,
        }
    }

    fn tones(i: usize) -> (f32, f32) {
        let phase = std::f64::consts::TAU * i as f64 / RATE as f64;
        (
            (phase * 1000.0).sin() as f32 * 0.5,
            (phase * 20500.0).sin() as f32 * 0.25,
        )
    }

    #[test]
    fn arbitrary_packet_boundaries_and_tail_preserve_each_power_sum() {
        let samples: Vec<f32> = (0..FFT_SIZE * 7 + 391)
            .flat_map(|i| {
                let (low, high) = tones(i);
                [low + high, low - high]
            })
            .collect();
        let mut reference = Spectrum::new(RATE, 2, false);
        reference.push(&samples[..7 * FFT_SIZE * 2]);

        let mut stream = Spectrum::new(RATE, 2, false);
        let capacity = stream.pending.capacity();
        let mut rest = samples.as_slice();
        // Includes splits within an interleaved frame and within a single FFT window.
        for n in [1, 37, 8192, 3, 40961, 512, 93].into_iter().cycle() {
            let (chunk, next) = rest.split_at(n.min(rest.len()));
            stream.push(chunk);
            assert_eq!(stream.pending.capacity(), capacity);
            rest = next;
            if rest.is_empty() {
                break;
            }
        }
        assert_eq!(stream.windows, 7);
        assert_eq!(stream.pending.len(), 2 * 391);
        assert_eq!(stream.sums, reference.sums);
        assert_eq!(
            stream.stereo.unwrap().cross,
            reference.stereo.unwrap().cross
        );
    }

    #[test]
    fn quiet_intro_and_incomplete_last_window() {
        let mut stream = Spectrum::new(RATE, 2, false);
        let mut short = Spectrum::new(RATE, 2, false);
        let silence = vec![0.0; FFT_SIZE * 2];
        for _ in 0..25 {
            stream.push(&silence);
        }
        short.push(&silence);
        let burst: Vec<f32> = (0..FFT_SIZE)
            .flat_map(|i| {
                let (low, high) = tones(i);
                [low + high, low - high]
            })
            .collect();
        stream.push(&burst);
        short.push(&burst[..burst.len() - 2]);
        assert!(stream.finish(options()).unwrap().cutoff_hz > 20_500.0);
        assert!(matches!(short.finish(options()), Err("silence")));
    }

    #[test]
    fn band_guards_leave_the_cutoff_independent_of_stereo_statistics() {
        for (scale, reason) in [
            (1.0, Some("dual_mono")),
            (0.01, Some("panned")),
            (0.9, None),
        ] {
            let mut stream = Spectrum::new(RATE, 2, false);
            for i in 0..FFT_SIZE {
                let (low, high) = tones(i);
                stream.push(&[low + high, scale * (low + high)]);
            }
            let features = stream.finish(options()).unwrap();
            assert!(features.cutoff_hz > 20_500.0);
            let stereo = features.stereo.unwrap();
            let hi = stereo.bands.last().unwrap();
            assert_eq!(hi.reason, reason);
            if reason.is_some() {
                assert!(
                    hi.correlation.is_none() && hi.mid_share.is_none() && hi.side_share.is_none()
                );
            } else {
                assert!(hi.correlation.unwrap() > 0.999);
                assert_eq!(stereo.bands[1].reason, Some("weak_band"));
            }
        }
    }

    #[test]
    fn negligible_opposing_highs_cannot_produce_a_correlation() {
        let mut stream = Spectrum::new(RATE, 2, false);
        for i in 0..FFT_SIZE {
            let (low, high) = tones(i);
            stream.push(&[low + high * 1e-5, low - high * 1e-5]);
        }
        let stereo = stream.finish(options()).unwrap().stereo.unwrap();
        let high = stereo.bands.last().unwrap();
        assert_eq!(high.reason, Some("weak_band"));
        assert!(
            high.correlation.is_none() && high.mid_share.is_none() && high.side_share.is_none()
        );
    }

    #[test]
    fn more_than_two_channels_preserve_highs_without_assuming_a_stereo_pair() {
        let mut stream = Spectrum::new(RATE, 3, false);
        for i in 0..FFT_SIZE {
            let (low, high) = tones(i);
            stream.push(&[low, high, -high]);
        }
        let features = stream.finish(options()).unwrap();
        assert!(features.cutoff_hz > 20_500.0 && features.stereo.is_none());
    }
}
