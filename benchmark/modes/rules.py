"""Frozen #8 history rules and their one-at-a-time ablations.

True is a strong alert, False is no signal, None is an abstention.
A track's bandwidth verdict is never a second vote for compression.
"""

DEEP = 0.50
LOW = 0.20
HIGH = 0.60
MIN_COVERAGE = 0.90

MODES = ("deep", "forensic", "no_model", "no_coverage", "no_margin",
         "no_conflict_guard", "shape_guard", "sparsity_guard", "plus_codec")


def decide(mode, score, coverage, signal, *, shape=None, sparsity=None, codec=None):
    """The last seven modes are offline controls only."""
    if mode not in MODES:
        raise ValueError(f"Unknown rule {mode}")
    if score is None or mode == "no_model":
        return None
    if type(score) not in (int, float) or not 0 <= score <= 1:
        raise ValueError("Invalid raw score")
    if coverage is not None and (type(coverage) not in (int, float) or not 0 <= coverage <= 1):
        raise ValueError("Invalid coverage")
    if mode == "plus_codec" and codec is True:
        return True
    if score >= (DEEP if mode in ("deep", "no_margin") else HIGH):
        return True
    if mode != "no_coverage" and (coverage is None or coverage < MIN_COVERAGE):
        return None
    if mode == "deep":
        return False
    if mode != "no_margin" and score > LOW:
        return None
    guard = {"no_conflict_guard": None, "shape_guard": shape,
             "sparsity_guard": sparsity}.get(mode, signal)
    return None if guard is True else False
