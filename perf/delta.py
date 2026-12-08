#!/usr/bin/env python3
"""Commit-over-commit objective regression gate for sptune.

Compares current perf-summary.json against a baseline JSON, prints an
aligned ASCII perf_delta_sum table, and exits non-zero on regressions.
Stdlib only.
"""

import argparse
import json
import sys
from pathlib import Path

from summarize import fmt_num, render_table


def extract_metrics(summary):
    """Flatten summary JSON into {(suite, metric): (value, kind)}."""
    out = {}
    q = summary.get("quality", {})
    for k in ("build_warnings", "tests_failed", "ast_grep_findings"):
        if q.get(k) is not None:
            out[("quality", k)] = (float(q[k]), "zero")
    for k in ("audit_vulns", "semgrep_findings", "ripwire_gating"):
        if q.get(k) is not None:
            out[("quality", k)] = (float(q[k]), "no_increase")
    if q.get("binary_bytes") is not None:
        out[("quality", "binary_bytes")] = (float(q["binary_bytes"]), "binary_size")

    cold = summary.get("cold_start", {})
    if cold.get("med_ms") is not None and cold["med_ms"] > 0:
        out[("startup", "cold_start_med_ms")] = (float(cold["med_ms"]), "latency")

    for x in summary.get("iai", []):
        if x.get("ir") is not None:
            out[("iai", x["name"])] = (float(x["ir"]), "ir")

    for x in summary.get("alloc_metrics", []):
        if x.get("value") is not None:
            out[(x.get("suite", "alloc"), x["name"])] = (float(x["value"]), "alloc")

    for x in summary.get("criterion", []):
        if x.get("med_ns") is not None and x["med_ns"] > 0:
            out[("criterion", x["name"])] = (float(x["med_ns"]), "latency")

    pmu = summary.get("pmu", {})
    if pmu.get("cycles") is not None and pmu["cycles"] > 0:
        out[("pmu", "cycles")] = (float(pmu["cycles"]), "cycles")

    return out


def classify(kind, base_v, cur_v, mode):
    if kind == "zero":
        return "REGR" if cur_v > 0 else "PASS"
    if kind == "no_increase":
        return "REGR" if cur_v > base_v else ("IMPROVED" if cur_v < base_v else "PASS")
    if base_v <= 0:
        return "REGR" if (kind == "alloc" and cur_v > 0) else "PASS"
    pct = (cur_v - base_v) / base_v * 100.0
    thresholds = {
        "ci": {
            "ir": 2.0,
            "alloc": 5.0,
            "binary_size": 5.0,
            "latency": 35.0,
            "cycles": 40.0,
        },
        "lab": {
            "ir": 2.0,
            "alloc": 2.0,
            "binary_size": 2.0,
            "latency": 10.0,
            "cycles": 15.0,
        },
    }[mode]
    limit = thresholds[kind]
    if pct > limit:
        if mode == "ci" and kind == "latency" and (cur_v - base_v) < 50.0:
            return "WARN"
        return "REGR"
    if pct < -limit:
        return "IMPROVED"
    if pct > limit * 0.6:
        return "WARN"
    return "PASS"


def compare(current_path, baseline_path, mode):
    cur = json.loads(Path(current_path).read_text(encoding="utf-8"))
    base = json.loads(Path(baseline_path).read_text(encoding="utf-8"))

    cur_m = extract_metrics(cur)
    base_m = extract_metrics(base)

    rows = []
    regressions = []
    for key in sorted(cur_m):
        cur_v, kind = cur_m[key]
        suite, metric = key
        if key not in base_m:
            rows.append([suite, metric, "n/a", fmt_num(cur_v, 2), "n/a", "n/a", "NEW"])
            continue
        base_v, _ = base_m[key]
        delta = cur_v - base_v
        pct = ((delta / base_v) * 100.0) if base_v > 0 else 0.0
        status = classify(kind, base_v, cur_v, mode)
        if status == "REGR":
            regressions.append((suite, metric, base_v, cur_v, pct))
        rows.append([
            suite,
            metric,
            fmt_num(base_v, 2),
            fmt_num(cur_v, 2),
            f"{delta:+.2f}",
            f"{pct:+.1f}%",
            status,
        ])

    table = render_table(
        f"Performance & Quality Delta ({mode.upper()} gate: perf_delta_sum)",
        ["Suite", "Metric", "Baseline", "Current", "Delta", "Delta (%)", "Status"],
        rows,
        right_align={2, 3, 4, 5},
    )
    return table, regressions


def main(argv):
    ap = argparse.ArgumentParser(description="Compare perf-summary.json against baseline")
    ap.add_argument("current", help="Path to current perf-summary.json")
    ap.add_argument("baseline", help="Path to baseline JSON")
    ap.add_argument("--mode", choices=["ci", "lab"], default="ci")
    ap.add_argument("--adopt", action="store_true", help="Copy current summary to baseline path and exit 0")
    ap.add_argument(
        "--auto-ratchet",
        action="store_true",
        help="Auto-adopt locally when PASS with no WARN and at least one IMPROVED",
    )
    args = ap.parse_args(argv)

    if args.adopt:
        Path(args.baseline).parent.mkdir(parents=True, exist_ok=True)
        Path(args.baseline).write_text(Path(args.current).read_text(encoding="utf-8"), encoding="utf-8")
        print(f"Adopted {args.current} -> {args.baseline}")
        return

    if not Path(args.baseline).is_file():
        if args.auto_ratchet:
            Path(args.baseline).parent.mkdir(parents=True, exist_ok=True)
            Path(args.baseline).write_text(Path(args.current).read_text(encoding="utf-8"), encoding="utf-8")
            print(f"Auto-seeded {args.current} -> {args.baseline}")
            return
        print(f"No baseline at {args.baseline} — run with --adopt to seed it.")
        return

    table, regressions = compare(args.current, args.baseline, args.mode)
    print(table)
    if regressions:
        print(f"FAILED: {len(regressions)} regression(s) exceeded {args.mode} gate.", file=sys.stderr)
        sys.exit(1)

    if args.auto_ratchet:
        has_warn = "\n" in table and " WARN" in table
        has_imp = " IMPROVED" in table
        if not has_warn and has_imp:
            Path(args.baseline).write_text(Path(args.current).read_text(encoding="utf-8"), encoding="utf-8")
            print(f"Auto-ratcheted {args.current} -> {args.baseline}")


if __name__ == "__main__":
    main(sys.argv[1:])
