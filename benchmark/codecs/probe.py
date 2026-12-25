"""Offline AAC-LC and MPEG-1 Layer III probes. No source labels or file names."""

from functools import lru_cache
import os
from pathlib import Path

import numpy as np
from numpy.lib.stride_tricks import sliding_window_view
from scipy.fft import dct
from scipy.ndimage import uniform_filter1d
from scipy.signal.windows import kaiser_bessel_derived


# Interior scalefactor band edges for 44.1/48 kHz. Exclude very narrow bands.
AAC_LONG = (96, 108, 120, 132, 144, 160, 176, 196, 216, 240, 264, 292, 320,
            352, 384, 416, 448, 480, 512, 544, 576, 608, 640, 672, 704, 736, 768)
AAC_SHORT = (36, 44, 56, 68, 80, 96, 112, 128)
MP3_LONG = {44100: (52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418),
            48000: (50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330, 384)}
FREQ_BANDS = ("below_6k", "6k_12k", "above_12k")
SAMPLES = 24


def mdct(frames, kbd=False):
    """Sine or KBD window and DCT-IV folding. Input last axis is twice the hop."""
    n = frames.shape[-1] // 2
    if kbd:
        window = kaiser_bessel_derived(2 * n, np.pi * (4 if n == 1024 else 6))
    else:
        window = np.sin(np.pi * (np.arange(2 * n) + 0.5) / (2 * n))
    x = frames * window
    a, b, c, d = np.split(x, 4, axis=-1)
    folded = np.concatenate((-c[..., ::-1] - d, a - b[..., ::-1]), axis=-1)
    return dct(folded, type=4, workers=1) / 2


@lru_cache(maxsize=1)
def analysis_window():
    """ISO 11172-3 C.1. Read the related synthesis table from Cargo.lock's MP3 crate."""
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    matches = home.glob("registry/src/*/symphonia-bundle-mp3-0.5.5/src/synthesis.rs")
    path = next(matches, None)
    if not path:
        raise FileNotFoundError("Cache symphonia-bundle-mp3 0.5.5 via cargo fetch --locked")
    table = path.read_text().split("const SYNTHESIS_D: [f32; 512] = [")[1].split("];")[0]
    values = np.array([float(v) for v in table.split(",") if v.strip()])
    if len(values) != 512 or round(values[256] * 65536) != 75038:
        raise ValueError("Unexpected synthesis table")
    return np.rint(values * 65536) / (32 * 65536)


MATRIX = np.cos(np.pi / 64 * np.outer(np.arange(64) - 16, 2 * np.arange(32) + 1))


def polyphase(pcm, start=0):
    """32 analysis bands per 32 samples. Keep only full 512-sample delay lines."""
    frames = sliding_window_view(pcm[start:], 512)[::32, ::-1]
    # einsum avoids allocating a full song × 512 matrix of window products.
    folded = np.einsum("ijk,jk->ik", frames.reshape(-1, 8, 64), analysis_window().reshape(8, 64))
    bands = folded @ MATRIX
    bands[1::2, 1::2] *= -1
    return bands


def hybrid(blocks):
    """MP3 long-block MDCT and inverse of the decoder's alias-reduction rotation."""
    coeff = mdct(blocks)  # [..., 32 subbands, 36 slots] -> [..., 32, 18]
    c = np.array([-.6, -.535, -.33, -.185, -.095, -.041, -.0142, -.0037])
    cs = 1 / np.sqrt(1 + c * c)
    ca = c * cs
    low = coeff[..., :-1, -1:-9:-1]
    high = coeff[..., 1:, :8]
    low[...], high[...] = cs * low + ca * high, cs * high - ca * low
    return coeff.reshape(*coeff.shape[:-2], 576)


def residuals(coeff, edges):
    """Fit the integer lattice in the |X|^(3/4) domain to each window and band."""
    # Vectorize over candidate offsets, frames and lines. Ignore weak lines so an
    # empty band cannot win by mapping all observations to quantizer index 0.
    scores = []
    valid = []
    for lo, hi in zip(edges, edges[1:]):
        band = abs(coeff[..., lo:hi])
        peak = band.max(axis=-1, keepdims=True)
        mask = band > np.maximum(peak * .025, 1e-7)
        count = mask.sum(axis=-1)
        active = count >= max(6, (hi - lo) // 3)
        scale = np.maximum(peak, 1e-12) ** .75
        # Candidate gains are 2^(3k/16) so the largest coefficient maps to 3..~32.
        exponent = np.ceil(np.log2(3 / scale) * (16 / 3))
        factors = np.exp2((exponent + np.arange(18)) * (3 / 16))
        trial = (band ** .75)[..., None] * factors[..., None, :]
        error = trial - np.rint(trial)
        energy = np.einsum("...ik,...ik,...i->...k", error, error, mask)
        best = np.sqrt(energy.min(axis=-1) / count.clip(min=1))
        scores.append(best)
        valid.append(active)
    return np.stack(scores, axis=-1), np.stack(valid, axis=-1)


def summarize(coeff, offsets, edges, rate):
    # Measure the frequency of unusually small fitted RMS errors, then compare
    # the winning phase with matched trials at all other phase hypotheses.
    error, valid = residuals(coeff, edges)
    hits = (error < .10) & valid
    counts = valid.sum(axis=(1, 2))
    rates = hits.sum(axis=(1, 2)) / counts.clip(min=1)
    frames = valid.any(axis=2).sum(axis=1)
    eligible = (frames >= 8) & (counts >= 32)
    if eligible.sum() < 2:
        return None
    winner = int(np.argmax(np.where(eligible, rates, -1)))
    eligible[winner] = False
    others = rates[eligible]
    center = (np.array(edges[:-1]) + edges[1:]) * rate / (4 * coeff.shape[-1])
    groups = np.searchsorted([6000, 12000], center)
    histogram = {}
    for i, label in enumerate(FREQ_BANDS):
        take = valid[winner] & (groups == i)
        histogram[label] = np.histogram(error[winner][take], [0, .05, .10, .15, .5])[0].tolist()
    best = float(rates[winner])
    return dict(offset=int(offsets[winner]), hit_rate=best, gap=best - float(np.median(others)),
                runner_gap=best - float(others.max()), frames=int(frames[winner]),
                tried_frames=coeff.shape[1], valid_fraction=float(frames[winner] / coeff.shape[1]),
                cells=int(counts[winner]), rms_histogram=histogram)


def aac(pcm, rate, hop, kbd):
    blocks = sliding_window_view(pcm, 2 * hop)
    # Short windows start 448 samples into an AAC 2048-sample superframe.
    # Search modulo 128, without assuming the encoder's block switching schedule.
    offsets = np.arange(0, hop, hop // 32)
    base = np.linspace(1, len(blocks) // hop - 2, SAMPLES, dtype=int) * hop
    coeff = mdct(blocks[base + offsets[:, None]], kbd)
    edges = AAC_LONG if hop == 1024 else AAC_SHORT
    return summarize(coeff, offsets, edges, rate)


def periodicity(bands):
    """Fold subband flux into phase bins and measure variance explained by phase."""
    high = np.log1p(np.abs(bands[:, 8:28]) * 1e5)
    flux = abs(np.diff(high, axis=0)).mean(axis=1)
    flux -= uniform_filter1d(flux, 73, mode="nearest")
    power = np.mean(flux ** 2)
    if power < 1e-12:
        return None

    def fold(period, jitter=False):
        blocks = flux[:len(flux) // period * period].reshape(-1, period)
        if jitter:
            rng = np.random.default_rng(20261224)
            starts = rng.integers(0, period, (len(blocks), 1))
            blocks = np.take_along_axis(blocks, (starts + np.arange(period)) % period, axis=1)
        return float(np.var(blocks.mean(axis=0)) / power)

    results = {}
    for target in [18, 36]:
        off = {str(32 * p): fold(p) for p in range(target - 2, target + 3) if p != target}
        random_phase = fold(target, True)
        peak = fold(target)
        results[str(target * 32)] = dict(peak=peak, neighbors=off, random=random_phase,
                                         ratio=peak / max(1e-12, random_phase, *off.values()))
    return results


def mp3(pcm, rate):
    # Freeze one polyphase origin from development, including on trimmed controls.
    # Search all 18 granule positions on this grid.
    phase = 16
    bands = polyphase(pcm, phase)
    blocks = sliding_window_view(bands, 36, axis=0)
    offsets = np.arange(18)
    base = np.linspace(1, len(blocks) // 18 - 2, SAMPLES, dtype=int) * 18
    coeff = hybrid(blocks[base + offsets[:, None]])
    # Secondary hypothesis: re-analysis should recover near-zeros where quantized
    # lines were dropped. Exclude silent and spectrally empty frames.
    magnitude = abs(coeff[..., 80:320])
    active = (magnitude > 1e-5).sum(axis=-1) >= 20
    counts = active.sum(axis=-1)
    fractions = ((magnitude < 1e-6).mean(axis=-1) * active).sum(axis=-1) / counts.clip(min=1)
    eligible = counts >= 8
    zero = None
    if eligible.sum() >= 2:
        peak = int(np.argmax(np.where(eligible, fractions, -1)))
        eligible[peak] = False
        others = fractions[eligible]
        zero = dict(offset=int(phase + 32 * peak), hit_rate=float(fractions[peak]),
                    gap=float(fractions[peak] - np.median(others)),
                    runner_gap=float(fractions[peak] - others.max()),
                    frames=int(counts[peak]), valid_fraction=float(counts[peak] / SAMPLES))
    return dict(lattice=summarize(coeff, phase + 32 * offsets, MP3_LONG[rate], rate),
                zero=zero, periodicity=periodicity(bands))


def extract(pcm, rate):
    """At most 14.5 seconds of mono or mid PCM in [-1, 1] at native rate."""
    if rate not in MP3_LONG or pcm.ndim != 1 or len(pcm) < rate:
        raise ValueError("Need >=1 second mono or mid, 44.1 or 48 kHz")
    if not np.isfinite(pcm).all():
        raise ValueError("Non-finite input")
    pcm = pcm[:int(14.5 * rate)]
    traces = {f"{hop}_{window}": aac(pcm, rate, hop, window == "kbd")
              for hop in (1024, 128) for window in ("kbd", "sine")}
    return dict(aac=traces, mp3=mp3(pcm, rate))

