"""Run explicitly inside the optional #7 environment."""

import unittest

import numpy as np
from scipy.signal.windows import kaiser_bessel_derived

from benchmark.codecs.probe import (extract, hybrid, mdct, periodicity, polyphase,
                                    residuals, summarize)
from benchmark.codecs.report import score_votes
from benchmark.codecs.rules import combine, predict, separated


class Transforms(unittest.TestCase):
    def test_mdct_matches_direct_cosine_sum(self):
        for n, kbd in ((18, False), (128, True), (1024, True)):
            x = np.random.default_rng(2).normal(size=2 * n)
            t = np.arange(2 * n) + .5
            w = (kaiser_bessel_derived(2 * n, np.pi * (4 if n == 1024 else 6))
                 if kbd else np.sin(np.pi * t / (2 * n)))
            phase = np.pi / n * np.outer(np.arange(n) + .5, t + n / 2)
            np.testing.assert_allclose(mdct(x, kbd), np.cos(phase) @ (x * w), atol=1e-9)

    def test_band_centers(self):
        for band in (1, 7, 14, 25):
            tone = np.sin(2 * np.pi * (band + .5) * np.arange(44100) / 64)
            energy = (polyphase(tone) ** 2).mean(axis=0)
            self.assertGreater(energy[band] / energy.sum(), .9999)
            self.assertAlmostEqual(energy[band], .5, places=3)

    def test_alias_rotation_inverts_decoder(self):
        blocks = np.random.default_rng(9).normal(size=(2, 32, 36))
        lines = hybrid(blocks).reshape(2, 32, 18)
        for i, c in enumerate([-.6, -.535, -.33, -.185, -.095, -.041, -.0142, -.0037]):
            a = lines[:, :-1, 17 - i].copy()
            b = lines[:, 1:, i].copy()
            lines[:, :-1, 17 - i] = (a - c * b) / np.sqrt(1 + c**2)
            lines[:, 1:, i] = (b + c * a) / np.sqrt(1 + c**2)
        np.testing.assert_allclose(lines, mdct(blocks), atol=1e-12)

    def test_flux_controls_and_seed(self):
        bands = np.random.default_rng(5).uniform(0, .01, (1800, 32))
        bands[3::18] = .25
        result = periodicity(bands)
        self.assertEqual(result, periodicity(bands))
        for period, peak in result.items():
            self.assertGreater(peak["ratio"], 10)
            self.assertEqual(set(map(int, peak["neighbors"])),
                             {int(period) + d for d in (-64, -32, 32, 64)})


class Decisions(unittest.TestCase):
    def test_known_lattice_and_weak_lines(self):
        rng = np.random.default_rng(8)
        coeff = rng.normal(size=(5, 24, 48))
        coeff[2] = rng.integers(2, 17, size=(24, 48)) ** (4 / 3)
        coeff[0] = 0
        bands = [0, 12, 24, 36, 48]
        error, valid = residuals(coeff, bands)
        self.assertFalse(valid[0].any())
        self.assertLess(error[2].max(), 1e-12)
        trace = summarize(coeff, np.arange(5) * 4, bands, 44100)
        self.assertEqual(trace["offset"], 8)
        self.assertEqual(trace["valid_fraction"], 1)
        self.assertEqual(sum(sum(v) for v in trace["rms_histogram"].values()), 96)
        self.assertTrue(separated(trace))

    def test_abstain_on_silence(self):
        result = extract(np.zeros(44100), 44100)
        row = predict(dict(result, id="one", sha256="abc", status="ok"))
        self.assertEqual(row["status"], "inconclusive")
        self.assertIsNone(row["verdict"])
        self.assertTrue(all(v is None for v in row["votes"].values()))

    def test_bad_signal(self):
        for pcm, rate in ((np.zeros(44099), 44100), (np.zeros(48000), 32000),
                          (np.zeros((44100, 2)), 44100), (np.full(44100, np.nan), 44100)):
            with self.assertRaises(ValueError):
                extract(pcm, rate)

    def test_ambiguous_winner(self):
        self.assertFalse(separated(dict(gap=.25, runner_gap=.001)))
        self.assertTrue(separated(dict(gap=.05, runner_gap=.03)))
        self.assertIsNone(combine([None]))
        self.assertFalse(combine([None, False]))
        self.assertTrue(combine([True, None, False]))

    def test_reference_drift_is_rejected(self):
        manifest = [dict(id="one", sha256="a", source_sha256="b", task="pcm", truth=False,
                         master="a", album="b", group="original", genre="test", channels=1,
                         source_kind="verified", partition="dev")]
        rows = [dict(id="one", sha256="a", status="unsupported", verdict=None)]
        with self.assertRaisesRegex(ValueError, "Content mismatch"):
            list(score_votes(manifest, rows, {"other": [dict(rows[0], sha256="c")]}))


if __name__ == "__main__":
    unittest.main()
