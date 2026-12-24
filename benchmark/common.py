"""Shared, local-only I/O for the paired benchmark (Python 3.10+)."""

import hashlib
import json
from pathlib import Path

PROTOCOL = json.loads(Path(__file__).with_name("protocol.json").read_text())


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def read_rows(path):
    return [json.loads(line) for line in Path(path).read_text().splitlines() if line]


def save_rows(path, rows):
    with path.open("x", encoding="utf8") as out:
        for row in rows:
            print(json.dumps(row, sort_keys=True, separators=(",", ":"), allow_nan=False), file=out)


def check_split(rows):
    partitions = {}
    for row in rows:
        split = row["partition"]
        if split not in {"dev", "blind"} or row["source_kind"] not in {
            "verified", "synthetic", "unverified"
        }:
            raise ValueError("Invalid partition or source kind")
        for field in ("master", "album", "source_sha256"):
            key = (field, row[field])
            if not row[field] or partitions.setdefault(key, split) != split:
                raise ValueError(f"Missing ID or cross-partition leak: {key}")
