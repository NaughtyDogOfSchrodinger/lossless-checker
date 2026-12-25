"""Read a PCM check report and print one compact JSON object per track.

Run python3 read_report.py scan.json or pipe a report to python3 read_report.py -.
Unversioned v0.2.0 and schema 2 carry only DSP verdicts. Their history stays
null, even for a clean verdict. Schema 3 supplies a separate history decision.
This example reads track results only. Check traversal_errors in the source
report before assuming the directory scan was complete.
"""

import argparse
import json
import sys
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


def code(value):
    return isinstance(value, str) and bool(value.strip())


def read_evidence(evidence, status, reason):
    require(isinstance(evidence, dict), "expected schema 3 evidence")
    history = evidence.get("history")
    rate = evidence.get("sample_rate_origin")
    model = evidence.get("model")
    require(all(isinstance(v, dict) for v in (history, rate, model)), "incomplete evidence")
    decision = history.get("decision")
    require(code(history.get("reason")) and code(rate.get("basis")), "missing evidence reason")
    require(rate.get("decision") in ("not_assessed", "no_alert", "possible_upsampling"),
            "unknown rate decision")
    if status != "ok":
        require(decision == "skipped" and history["reason"] == reason
                and model.get("status") == "skipped" and rate["decision"] == "not_assessed",
                "excluded input has a decision")
    elif model.get("status") == "ok":
        require(decision in ("alert", "no_signal", "abstain"), "unknown history decision")
        for key in ("score", "planned_coverage"):
            v = model.get(key)
            require(type(v) in (float, int) and 0 <= v <= 1, "invalid model " + key)
    else:
        require(model.get("status") in ("unsupported", "unavailable", "error")
                and decision == "abstain" and history["reason"] == model.get("reason"),
                "missing model evidence requires abstention")
    return history, rate


def track(row, mode):
    require(isinstance(row, dict) and code(row.get("path")), "invalid PCM result")
    error = row.get("error")
    verdict = row.get("verdict")
    status, reason = row.get("status"), row.get("reason")
    if mode == "legacy":
        require("status" not in row and "reason" not in row, "missing schema version")
        status = "error" if error is not None else "ok"
    else:
        require(status in ("ok", "error", "partial", "known_lossy", "inconclusive"),
                "invalid processing status")
        require("reason" in row and (reason is None if status == "ok" else code(reason)),
                "inconsistent processing reason")
    require(code(error) if status in ("partial", "error") else error is None,
            "inconsistent error detail")
    if status == "ok":
        require(verdict in ("clean", "narrowed", "suspect", "upsampled"), "bad DSP verdict")
    else:
        require(verdict is None, "excluded input has a DSP verdict")
    history = rate = None
    if mode in ("deep", "forensic"):
        history, rate = read_evidence(row.get("evidence"), status, reason)
    else:
        require("evidence" not in row, "unexpected schema 3 evidence")
    return dict(path=row["path"], mode=mode, status=status, reason=reason, error=error,
                verdict=verdict, history=history, sample_rate_origin=rate)


def normalize(report):
    require(isinstance(report, dict) and isinstance(report.get("root"), str)
            and "errors" not in report, "expected a PCM check report")
    version = report.get("schema_version")
    if "schema_version" in report:
        require(type(version) is int and version in (2, 3), "unsupported schema_version")
    allowed = {None: ("legacy",), 2: ("fast",), 3: ("deep", "forensic")}[version]
    mode = report.get("mode", allowed[0] if version != 3 else None)
    require(mode in allowed, "invalid mode for this schema")
    rows = report.get("results")
    require(isinstance(rows, list) and type(report.get("scanned")) is int
            and report["scanned"] == len(rows), "inconsistent PCM result count")
    return [track(row, mode) for row in rows]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", help="UTF-8 JSON file or - for stdin")
    args = parser.parse_args()
    try:
        raw = sys.stdin.buffer.read() if args.report == "-" else Path(args.report).read_bytes()
        for result in normalize(json.loads(raw.decode("utf-8"))):
            print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
