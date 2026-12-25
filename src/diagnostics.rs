//! Optional per-channel measurements. None of these statistics feeds classify().
//! Keep only fixed frequency grids and online summaries, never the spectrogram.

use serde::Serialize;

use crate::spectrum::FFT_SIZE;

const CELL: usize = 125;
const HISTORY_END: usize = 21_500 / CELL;
const MAX_CELLS: usize = 50_000 / CELL;
const EDGES: [usize; 3] = [22_050, 24_000, 48_000];
const MIN_WINDOWS: u64 = 3;

#[derive(Serialize)]
pub struct DiagnosticReport {
    pub lossy_history: History,
    pub upsampling: Upsampling,
}

#[derive(Serialize)]
pub struct History {
    pub channel_windows: u64,
    pub quiet: u64,
    pub insufficient_band: u64,
    pub valid: u64,
    pub transitions: u64,
    pub dominant_edge_hz: Option<usize>,
    pub edge_share: Option<f64>,
    pub edge_windows: u64,
    pub mean_slope_db_per_khz: Option<f64>,
    pub mean_width_hz: Option<f64>,
    pub mean_drop_db: Option<f64>,
    pub local_entropy: Option<f64>,
    pub flatness: Option<f64>,
    pub low_fraction: Option<f64>,
    pub hole_fraction: Option<f64>,
    pub hole_area_hz_s: f64,
    pub longest_hole_s: f64,
    pub reason: Option<&'static str>,
    pub shape: Option<bool>,
    pub sparsity: Option<bool>,
    pub combined: Option<bool>,
}

#[derive(Serialize)]
pub struct Upsampling {
    pub edges: Vec<RateEdge>,
    pub candidate: Option<bool>,
    pub reason: Option<&'static str>,
}

#[derive(Serialize)]
pub struct RateEdge {
    pub hz: usize,
    pub supported: u64,
    pub supported_windows: u64,
    pub sharp: u64,
    pub mean_drop_db: Option<f64>,
    pub reason: Option<&'static str>,
}

#[derive(Default)]
struct WindowCount {
    last: Option<u64>,
    count: u64,
}

impl WindowCount {
    // Channel powers contribute to the ratios. A duplicated channel must
    // never satisfy a minimum duration on its own.
    fn record(&mut self, frame: u64) {
        if self.last != Some(frame) {
            self.count += 1;
            self.last = Some(frame);
        }
    }
}

#[derive(Default)]
struct EdgeStats {
    windows: WindowCount,
    observed: u64,
    sharp: u64,
    drop: f64,
}

#[derive(Default)]
struct Texture {
    tiles: u64,
    entropy: f64,
    flatness: f64,
    tested: u64,
    low: u64,
    holes: u64,
    longest: u64,
}

#[derive(Default)]
struct Shape {
    count: u64,
    slope: f64,
    width: f64,
    drop: f64,
    histogram: Vec<u64>,
    windows: Vec<WindowCount>,
}

pub struct Diagnostics {
    rate: u32,
    bounds: Vec<usize>,
    cells: Vec<f64>,
    total: u64,
    quiet: u64,
    usable: Vec<u64>,
    runs: Vec<Vec<u64>>,
    shape: Shape,
    texture: Texture,
    edges: [EdgeStats; 3],
}

fn ratio(sum: f64, count: u64) -> Option<f64> {
    (count > 0).then(|| sum / count as f64)
}

fn mean(p: &[f64]) -> f64 {
    p.iter().sum::<f64>() / p.len() as f64
}

fn db_drop(before: f64, after: f64) -> f64 {
    (10.0 * (before.max(1e-100) / after.max(1e-100)).log10()).clamp(-120.0, 120.0)
}

impl Diagnostics {
    pub fn new(rate: u32, channels: usize) -> Self {
        let n = MAX_CELLS.min(rate as usize / (2 * CELL));
        let bounds = (0..=n)
            .map(|i| (i * CELL * FFT_SIZE).div_ceil(rate as usize))
            .collect();
        Self {
            rate,
            bounds,
            cells: vec![0.0; n],
            total: 0,
            quiet: 0,
            usable: vec![0; channels],
            runs: vec![vec![0; HISTORY_END]; channels],
            shape: Shape {
                histogram: vec![0; HISTORY_END + 2],
                windows: (0..=HISTORY_END).map(|_| WindowCount::default()).collect(),
                ..Shape::default()
            },
            texture: Texture::default(),
            edges: Default::default(),
        }
    }

    // Called in time order, once per channel of each complete FFT frame.
    pub fn observe(&mut self, channel: usize, power: &[f64]) {
        let frame = self.total / self.usable.len() as u64;
        self.total += 1;
        let runs = &mut self.runs[channel];
        if self.cells.len() < 6_000 / CELL || self.rate as usize > CELL * FFT_SIZE {
            runs.fill(0);
            return;
        }
        for (cell, pair) in self.cells.iter_mut().zip(self.bounds.windows(2)) {
            *cell = mean(&power[pair[0]..pair[1]]);
        }
        // Gate each task on the energy in its own analysis band. An isolated
        // ultrasonic carrier must not amplify a tiny audible leak into evidence.
        let floor = 0.129 * (FFT_SIZE as f64).powi(2) * 10f64.powf(-8.5); // ~ -85 dBFS RMS
        let end = HISTORY_END.min(self.cells.len());
        let audible_energy = power[..self.bounds[end]].iter().sum::<f64>();
        if self.rate > 48_000 {
            let upper = &power[self.bounds[end]..self.bounds[self.cells.len()]];
            if audible_energy + upper.iter().sum::<f64>() >= floor {
                let peak = self.cells.iter().copied().fold(0.0, f64::max);
                for (edge, stats) in EDGES.iter().zip(&mut self.edges) {
                    stats.observe(&self.cells, *edge / CELL, peak, frame);
                }
            }
        }
        if audible_energy < floor {
            self.quiet += 1;
            runs.fill(0);
            return;
        }
        let audible = &self.cells[..end];
        let peak = audible.iter().copied().fold(0.0, f64::max);
        // A tonal line or empty high band provides no reliable texture.
        let support = audible[6_000 / CELL..]
            .iter()
            .filter(|&&x| x >= peak * 1e-6)
            .count();
        if support < 8 || peak == 0.0 {
            runs.fill(0);
            return;
        }
        self.usable[channel] += 1;
        self.shape.observe(&self.cells, peak, frame);
        self.texture.observe(audible, peak, runs);
    }

    pub fn finish(self) -> DiagnosticReport {
        let valid: u64 = self.usable.iter().sum();
        let reason = if self.rate as usize > CELL * FFT_SIZE {
            Some("insufficient_frequency_resolution")
        } else if self.total == self.quiet {
            Some("quiet_windows")
        } else if valid == 0 {
            Some("insufficient_high_band")
        } else if self.usable.iter().max().copied().unwrap_or(0) < MIN_WINDOWS {
            Some("too_few_windows")
        } else {
            None
        };
        let t = self.texture;
        let s = self.shape;
        let frame_s = FFT_SIZE as f64 / self.rate as f64;
        let (bin, support) = s
            .histogram
            .windows(3)
            .enumerate()
            .map(|(i, block)| (i + 1, block.iter().sum::<u64>()))
            .max_by_key(|&(i, count)| (count, s.histogram[i]))
            .unwrap_or_default();
        let edge_share = ratio(support as f64, valid);
        let hole_fraction = ratio(t.holes as f64, t.tested);
        let low_fraction = ratio(t.low as f64, t.tested);
        let flatness = ratio(t.flatness, t.tiles);
        let edge_windows = s.windows[bin].count;
        let persistent = |share| edge_windows >= 4 && edge_share.unwrap_or_default() >= share;
        let shape = reason.is_none().then(|| persistent(0.10));
        let sparsity = if reason.is_none() {
            hole_fraction
                .zip(low_fraction)
                .zip(flatness)
                .map(|((holes, low), flat)| holes >= 0.0005 && low >= 0.02 && flat <= 0.70)
        } else {
            None
        };
        // Dev-only rule: a lower/less persistent edge needs independent texture support.
        let combined = shape
            .zip(sparsity)
            .map(|(cliff, sparse)| (cliff && bin * CELL >= 16_000) || (persistent(0.05) && sparse));
        let lossy_history = History {
            channel_windows: self.total,
            quiet: self.quiet,
            insufficient_band: self.total - valid - self.quiet,
            valid,
            transitions: s.count,
            dominant_edge_hz: (support > 0).then_some(bin * CELL),
            edge_share,
            edge_windows,
            mean_slope_db_per_khz: ratio(s.slope, s.count),
            mean_width_hz: ratio(s.width, s.count),
            mean_drop_db: ratio(s.drop, s.count),
            local_entropy: ratio(t.entropy, t.tiles),
            flatness,
            low_fraction,
            hole_fraction,
            hole_area_hz_s: t.holes as f64 * CELL as f64 * frame_s,
            longest_hole_s: t.longest as f64 * frame_s,
            reason: reason.or_else(|| sparsity.is_none().then_some("insufficient_texture")),
            shape,
            sparsity,
            combined,
        };
        let edges: Vec<_> = self
            .edges
            .into_iter()
            .zip(EDGES)
            .map(|(stats, hz)| {
                let reason = if self.rate <= 48_000 || self.cells.len() < hz / CELL + 10 {
                    Some("unobservable")
                } else if stats.windows.count < MIN_WINDOWS {
                    Some("insufficient_lower_band")
                } else {
                    None
                };
                RateEdge {
                    hz,
                    reason,
                    supported: stats.observed,
                    supported_windows: stats.windows.count,
                    sharp: stats.sharp,
                    mean_drop_db: ratio(stats.drop, stats.observed),
                }
            })
            .collect();
        let reason = if self.rate <= 48_000 {
            Some("not_high_rate")
        } else if self.rate as usize > CELL * FFT_SIZE {
            Some("insufficient_frequency_resolution")
        } else if edges.iter().all(|e| e.reason.is_some()) {
            Some("insufficient_lower_band")
        } else {
            None
        };
        let candidate = reason.is_none().then(|| {
            edges
                .iter()
                .any(|e| e.reason.is_none() && e.sharp * 2 >= e.supported)
        });
        DiagnosticReport {
            lossy_history,
            upsampling: Upsampling {
                edges,
                candidate,
                reason,
            },
        }
    }
}

impl Shape {
    fn observe(&mut self, p: &[f64], peak: f64, frame: u64) {
        // Look for a sustained step between two 500 Hz shoulders in the audible range.
        let end = HISTORY_END.min(p.len().saturating_sub(4));
        let mut best = None;
        let mut max_drop = 6.0;
        for i in 11_000 / CELL..=end {
            let before = mean(&p[i - 4..i]);
            let after = mean(&p[i..i + 4]);
            if before < peak * 1e-6 || before <= after {
                continue;
            }
            let drop = db_drop(before, after);
            if drop > max_drop {
                max_drop = drop;
                best = Some((i, before));
            }
        }
        if let Some((i, ref_power)) = best {
            // Local -5 to -25 dB transition around the strongest step.
            let left = (i - 8..i)
                .rev()
                .find(|&j| p[j] >= ref_power * 0.316)
                .unwrap_or(i - 8);
            let right = (i..(i + 8).min(p.len()))
                .find(|&j| p[j] <= ref_power * 0.00316)
                .unwrap_or((i + 8).min(p.len()) - 1);
            let width = ((right - left) * CELL) as f64;
            self.count += 1;
            self.width += width;
            self.drop += max_drop;
            self.slope += db_drop(p[left], p[right]) * 1000.0 / width;
            if max_drop >= 20.0 && width <= 500.0 {
                self.histogram[i] += 1;
                // A vote supports each three-cell neighborhood containing i.
                for center in i - 1..=(i + 1).min(HISTORY_END) {
                    self.windows[center].record(frame);
                }
            }
        }
    }
}

impl Texture {
    fn observe(&mut self, p: &[f64], peak: f64, runs: &mut [u64]) {
        let start = 6_000 / CELL;
        for tile in p[start..].chunks_exact(8) {
            let avg = mean(tile);
            if avg < peak * 1e-7 {
                continue;
            }
            let mut log_sum = 0.0;
            let mut entropy = 0.0;
            for x in tile {
                let relative = (x / avg).max(1e-12);
                log_sum += relative.ln();
                entropy -= (relative / 8.0) * (relative / 8.0).ln();
            }
            self.tiles += 1;
            self.flatness += (log_sum / 8.0).exp();
            self.entropy += entropy / 8f64.ln();
        }
        // A hole needs supporting energy on BOTH sides. A low-pass tail alone is not a hole.
        let mut holes = [false; HISTORY_END];
        let mut prev = false;
        for i in start..p.len().saturating_sub(5) {
            let left = mean(&p[i - 5..i - 1]);
            let right = mean(&p[i + 2..i + 6]);
            let active = left.max(right) > peak * 1e-6;
            self.tested += active as u64;
            self.low += (active && p[i] < 0.01 * left.max(right)) as u64;
            let hole = left.min(right) > peak * 1e-6 && p[i] < 0.01 * left.min(right);
            if hole && prev {
                holes[i - 1] = true;
                holes[i] = true;
            }
            prev = hole;
        }
        for (run, hole) in runs.iter_mut().zip(holes) {
            *run = if hole { *run + 1 } else { 0 };
            self.holes += hole as u64;
            self.longest = self.longest.max(*run);
        }
    }
}

impl EdgeStats {
    fn observe(&mut self, p: &[f64], edge: usize, peak: f64, frame: u64) {
        if p.len() < edge + 10 {
            return;
        }
        let lower = mean(&p[edge - 16..edge - 8]);
        if lower == 0.0 || lower < peak * 10f64.powf(-7.5) {
            return;
        }
        let upper = mean(&p[edge + 2..edge + 10]);
        let drop = db_drop(lower, upper);
        self.windows.record(frame);
        self.observed += 1;
        self.drop += drop;
        // Search just below Nyquist to allow for the resampler's transition band.
        let steep = (edge - 12..=edge + 1).any(|i| {
            let before = mean(&p[i - 3..i]);
            before > lower * 0.01 && db_drop(before, mean(&p[i..i + 3])) >= 15.0
        });
        self.sharp += (steep && drop >= 25.0) as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Deterministic powers in aligned FFT cells, independent of decoder quantization.
    fn spectrum(rate: u32, level: impl Fn(usize) -> f64) -> Vec<f64> {
        (0..FFT_SIZE / 2)
            .map(|bin| level(bin * rate as usize / FFT_SIZE / CELL * CELL))
            .collect()
    }

    #[test]
    fn persistent_lowpass_has_a_cliff_but_no_two_sided_holes() {
        let mut d = Diagnostics::new(44100, 1);
        let frame = spectrum(44100, |hz| if hz < 17_000 { 1.0 } else { 1e-8 });
        for _ in 0..5 {
            d.observe(0, &frame);
        }
        let report = d.finish();
        let h = report.lossy_history;
        assert_eq!(h.valid, 5);
        assert_eq!(h.transitions, 5);
        assert_eq!(h.dominant_edge_hz, Some(17_000));
        assert_eq!(h.edge_share, Some(1.0));
        assert_eq!(h.mean_width_hz, Some(125.0));
        assert!((h.mean_drop_db.unwrap() - 80.0).abs() < 1e-6);
        assert!((h.mean_slope_db_per_khz.unwrap() - 640.0).abs() < 1e-6);
        assert_eq!(h.shape, Some(true));
        assert_eq!(h.hole_fraction, Some(0.0));
        assert_eq!(h.sparsity, Some(false));
        assert_eq!(report.upsampling.reason, Some("not_high_rate"));
    }

    #[test]
    fn report_the_last_edge_and_ignore_inaudible_leakage() {
        let mut edge = Diagnostics::new(44_100, 1);
        let mut ultrasound = Diagnostics::new(192_000, 1);
        for _ in 0..5 {
            edge.observe(
                0,
                &spectrum(44_100, |f| if f < 21_500 { 1.0 } else { 1e-8 }),
            );
            ultrasound.observe(
                0,
                &spectrum(192_000, |f| match f {
                    60_000.. => 1.0,
                    0..17_000 => 1e-18,
                    _ => 1e-28,
                }),
            );
        }
        let h = edge.finish().lossy_history;
        assert_eq!(h.dominant_edge_hz, Some(21_500));
        assert_eq!(h.edge_windows, 5);
        let d = ultrasound.finish();
        assert_eq!(d.lossy_history.reason, Some("quiet_windows"));
        assert_eq!(d.upsampling.candidate, None);
    }

    #[test]
    fn runs_are_channel_local_and_reset_after_quiet_gaps() {
        let mut d = Diagnostics::new(48_000, 2);
        let gap = spectrum(48_000, |hz| {
            if (10_000..10_375).contains(&hz) {
                0.0
            } else {
                1.0
            }
        });
        let flat = spectrum(48_000, |_| 1.0);
        let quiet = spectrum(48_000, |_| 0.0);
        for a in [&gap, &gap, &quiet, &gap] {
            d.observe(0, a);
            d.observe(1, &flat);
        }
        let h = d.finish().lossy_history;
        let frame = FFT_SIZE as f64 / 48_000.0;
        assert_eq!((h.valid, h.quiet, h.insufficient_band), (7, 1, 0));
        assert!((h.longest_hole_s - 2.0 * frame).abs() < 1e-9);
        assert!((h.hole_area_hz_s - 9.0 * CELL as f64 * frame).abs() < 1e-9);
        assert!(h.local_entropy.unwrap() < 1.0 && h.flatness.unwrap() < 1.0);
    }

    #[test]
    fn insufficient_support_abstains_and_never_pools_short_channels() {
        for (rate, level, expected) in [
            (8_000, 1.0, "insufficient_high_band"),
            (44_100, 0.0, "quiet_windows"),
            (44_100, 1.0, "too_few_windows"),
            (2_000_000, 1.0, "insufficient_frequency_resolution"),
        ] {
            let mut d = Diagnostics::new(rate, 2);
            for _ in 0..2 {
                for ch in 0..2 {
                    d.observe(ch, &spectrum(rate, |_| level));
                }
            }
            let h = d.finish().lossy_history;
            assert_eq!(h.reason, Some(expected));
            assert_eq!((h.shape, h.sparsity, h.combined), (None, None, None));
        }
    }

    #[test]
    fn duplicating_channels_cannot_create_extra_time_windows() {
        for channels in [1, 2, 6] {
            let mut d = Diagnostics::new(44_100, channels);
            let cliff = spectrum(44_100, |hz| if hz < 17_000 { 1.0 } else { 0.0 });
            for _ in 0..3 {
                for ch in 0..channels {
                    d.observe(ch, &cliff);
                }
            }
            let h = d.finish().lossy_history;
            assert_eq!(h.edge_windows, 3);
            assert_eq!(h.combined, Some(false));

            let mut d = Diagnostics::new(96_000, channels);
            let edge = spectrum(96_000, |hz| if hz < 22_000 { 1.0 } else { 0.0 });
            for _ in 0..2 {
                for ch in 0..channels {
                    d.observe(ch, &edge);
                }
            }
            let u = d.finish().upsampling;
            assert_eq!(u.edges[0].supported_windows, 2);
            assert_eq!(u.candidate, None);
        }
    }

    #[test]
    fn resampling_edges_require_support_and_do_not_imply_lossy_history() {
        for (index, hz) in EDGES.into_iter().enumerate() {
            let rate = if index == 2 { 192_000 } else { 96_000 };
            let mut d = Diagnostics::new(rate, 1);
            let p = spectrum(rate, |f| if f < hz / CELL * CELL { 1.0 } else { 0.0 });
            for _ in 0..5 {
                d.observe(0, &p);
            }
            let report = d.finish();
            assert_eq!(report.upsampling.edges[index].sharp, 5);
            assert_eq!(report.upsampling.candidate, Some(true));
            assert_eq!(report.lossy_history.combined, Some(false));
            assert!((report.lossy_history.local_entropy.unwrap() - 1.0).abs() < 1e-9);
            assert_eq!(report.lossy_history.flatness, Some(1.0));
            if rate == 96_000 {
                assert_eq!(report.upsampling.edges[2].reason, Some("unobservable"));
            }
        }
        let mut d = Diagnostics::new(192_000, 1);
        for _ in 0..5 {
            d.observe(
                0,
                &spectrum(192_000, |hz| if hz > 60_000 { 1.0 } else { 0.0 }),
            );
        }
        let u = d.finish().upsampling;
        assert_eq!(u.candidate, None);
        assert_eq!(u.reason, Some("insufficient_lower_band"));
    }
}
