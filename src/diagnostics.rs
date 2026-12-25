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
    pub sharp: u64,
    pub mean_drop_db: Option<f64>,
    pub reason: Option<&'static str>,
}

#[derive(Default)]
struct EdgeStats {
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
                histogram: vec![0; HISTORY_END + 1],
                ..Shape::default()
            },
            texture: Texture::default(),
            edges: Default::default(),
        }
    }

    // Called in time order, once per channel of each complete FFT frame.
    pub fn observe(&mut self, channel: usize, power: &[f64]) {
        self.total += 1;
        let runs = &mut self.runs[channel];
        if self.cells.len() < 6_000 / CELL || self.rate as usize > CELL * FFT_SIZE {
            runs.fill(0);
            return;
        }
        for (cell, pair) in self.cells.iter_mut().zip(self.bounds.windows(2)) {
            *cell = mean(&power[pair[0]..pair[1]]);
        }
        let peak = self.cells.iter().copied().fold(0.0, f64::max);
        // One-sided Blackman-Harris power, roughly -85 dBFS RMS.
        if power.iter().sum::<f64>() < 0.129 * (FFT_SIZE as f64).powi(2) * 10f64.powf(-8.5) {
            self.quiet += 1;
            runs.fill(0);
            return;
        }
        if self.rate > 48_000 {
            for (edge, stats) in EDGES.iter().zip(&mut self.edges) {
                stats.observe(&self.cells, *edge / CELL, peak);
            }
        }
        let end = HISTORY_END.min(self.cells.len());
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
        self.shape.observe(&self.cells, peak);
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
        let persistent = |share| support >= 4 && edge_share.unwrap_or_default() >= share;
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
                } else if stats.observed < MIN_WINDOWS {
                    Some("insufficient_lower_band")
                } else {
                    None
                };
                RateEdge {
                    hz,
                    reason,
                    supported: stats.observed,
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
    fn observe(&mut self, p: &[f64], peak: f64) {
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
    fn observe(&mut self, p: &[f64], edge: usize, peak: f64) {
        if p.len() < edge + 10 {
            return;
        }
        let lower = mean(&p[edge - 16..edge - 8]);
        if lower < peak * 10f64.powf(-7.5) {
            return;
        }
        let upper = mean(&p[edge + 2..edge + 10]);
        let drop = db_drop(lower, upper);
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
