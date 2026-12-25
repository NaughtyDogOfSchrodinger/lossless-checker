"""Predeclared pilot votes. No metadata, other detectors or labels are inputs."""

VOTES = ("aac", "mp3_lattice", "mp3_zero", "period", "quantization", "joint")


def combine(votes):
    present = [x for x in votes if x is not None]
    return any(present) if present else None


def separated(result, gap=.05, runner=.03):
    if result is None:
        return None
    return result["gap"] >= gap and result["runner_gap"] >= runner


def decide(result):
    aac = combine(separated(t) for t in result["aac"].values())
    mp3 = result["mp3"]
    lattice = separated(mp3["lattice"])
    zero = separated(mp3["zero"], .010, .005)
    peaks = mp3["periodicity"]
    period = any(p["ratio"] >= 2 for p in peaks.values()) if peaks else None
    quantization = combine([aac, lattice, zero])
    return dict(aac=aac, mp3_lattice=lattice, mp3_zero=zero, period=period,
                quantization=quantization, joint=combine([quantization, period]))


def predict(row, vote="joint"):
    prediction = dict(id=row["id"], sha256=row["sha256"], status=row["status"], verdict=None)
    if row["status"] == "ok":
        votes = decide(row)
        prediction.update(votes=votes)
        if votes[vote] is None:
            prediction.update(status="inconclusive")
        else:
            prediction.update(verdict="suspect" if votes[vote] else "clean")
    return prediction
