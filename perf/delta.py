#!/usr/bin/env python3
"""Commit-over-commit objective regression gate for sptune.

Compares current perf-summary.json against a baseline JSON, prints an
aligned ASCII perf_delta_sum table, and exits non-zero on regressions.
Replaces baseline automatically when faster with zero warnings on full local runs.
Stdlib only.
"""

import argparse
import json
import os
import sys
from pathlib import Path

from fmt import fmt_num, render_delta_table, render_regression_summary, use_color


def extract_metrics(summary):
    """Flatten summary JSON into {(suite, metric): (value, kind)}."""
    out = {}
    q = summary.get("quality", {})
    for k in ("build_warnings", "tests_failed", "ast_grep_findings"):
        if q.get(k) is not None:
            out[("quality", k)] = (float(q[k]), "zero")
    for k in ("audit_vulns", "semgrep_findings"):
        if q.get(k) is not None:
            out[("quality", k)] = (float(q[k]), "no_increase")
    if q.get("ripwire_gating") is not None:
        out[("quality", "ripwire_gating")] = (float(q["ripwire_gating"]), "warn_no_increase")
    if q.get("binary_bytes") is not None:
        out[("quality", "binary_bytes")] = (float(q["binary_bytes"]), "binary_size")

    cold = summary.get("cold_start", {})
    if cold.get("med_ms") is not None and cold["med_ms"] > 0:
        out[("startup", "cold_start_med_ms")] = (float(cold["med_ms"]), "cold_start")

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

    for w in summary.get("workloads", []):
        suite = f"workload:{w.get('name', '?')}"
        if w.get("private_mb") is not None:
            out[(suite, "private_mb")] = (float(w["private_mb"]), "memory")
        if w.get("working_set_mb") is not None:
            out[(suite, "working_set_mb")] = (float(w["working_set_mb"]), "working_set")
        if w.get("cpu_pct") is not None:
            out[(suite, "cpu_pct")] = (float(w["cpu_pct"]), "cpu_pct")
        if w.get("cycles_delta") is not None and w["cycles_delta"] > 0:
            out[(suite, "cycles_delta")] = (float(w["cycles_delta"]), "cycles")
        if w.get("wire_bytes") is not None and w["wire_bytes"] > 0:
            out[(suite, "wire_bytes")] = (float(w["wire_bytes"]), "wire")
        if w.get("tcp_bytes") is not None and w["tcp_bytes"] > 0:
            out[(suite, "tcp_bytes")] = (float(w["tcp_bytes"]), "tcp_bytes")

    audio = summary.get("audio_probe", {})
    if audio.get("latency_ms") is not None and audio["latency_ms"] > 0:
        out[("probe", "audio_latency_ms")] = (float(audio["latency_ms"]), "warn_pct")
    net = summary.get("net_probe", {})
    if net.get("ttfb_med_ms") is not None and net["ttfb_med_ms"] > 0:
        out[("probe", "net_latency_ms")] = (float(net["ttfb_med_ms"]), "warn_pct")

    return out


def classify(kind, base_v, cur_v, mode):
    if kind == "zero":
        return "REGR" if cur_v > 0 else "PASS"
    if kind == "no_increase":
        return "REGR" if cur_v > base_v else ("IMPROVED" if cur_v < base_v else "PASS")
    if kind == "warn_no_increase":
        return "WARN" if cur_v > base_v else ("IMPROVED" if cur_v < base_v else "PASS")
    if kind == "binary_size":
        if cur_v >= 31_457_280.0 or (base_v > 0 and (cur_v - base_v) >= 10_485_760.0):
            return "WARN"
        if base_v > 0 and (base_v - cur_v) >= 10_485_760.0:
            return "IMPROVED"
        return "PASS"
    if base_v <= 0:
        return "REGR" if (kind == "alloc" and cur_v > 0) else "PASS"
    delta = cur_v - base_v
    pct = delta / base_v * 100.0
    if mode == "lab":
        limits = {
            "ir": 2.0, "alloc": 2.0, "latency": 10.0, "cold_start": 10.0,
            "cycles": 15.0, "memory": 10.0, "working_set": 10.0,
            "cpu_pct": 15.0, "wire": 2.0, "tcp_bytes": 10.0, "warn_pct": 30.0,
        }
        if kind == "warn_pct":
            return "WARN" if pct > limits[kind] else ("IMPROVED" if pct < -limits[kind] else "PASS")
        limit = limits[kind]
        if pct > limit:
            return "REGR"
        if pct < -limit:
            return "IMPROVED"
        if pct > limit * 0.6:
            return "WARN"
        return "PASS"

    # CI mode: deterministic hard-fail vs 3-tier noise-floored wall-clock gates
    if kind == "ir":
        if pct > 2.0:
            return "REGR"
        if pct < -2.0:
            return "IMPROVED"
        return "WARN" if pct > 1.2 else "PASS"
    if kind == "alloc":
        if pct > 5.0:
            return "REGR"
        if pct < -5.0:
            return "IMPROVED"
        return "WARN" if pct > 3.0 else "PASS"
    if kind == "latency":
        if pct > 75.0 and delta >= 500.0:
            return "REGR"
        if pct > 30.0 and delta >= 100.0:
            return "WARN"
        if pct < -30.0 and delta <= -100.0:
            return "IMPROVED"
        return "PASS"
    if kind == "cold_start":
        if pct > 100.0 and delta >= 10.0:
            return "REGR"
        if pct > 35.0 and delta >= 3.0:
            return "WARN"
        if pct < -35.0 and delta <= -3.0:
            return "IMPROVED"
        return "PASS"
    if kind == "cycles":
        if pct > 55.0:
            return "REGR"
        if pct > 30.0:
            return "WARN"
        return "IMPROVED" if pct < -30.0 else "PASS"
    if kind in ("memory", "working_set"):
        if pct > 75.0 and delta >= 30.0:
            return "REGR"
        if pct > 25.0 and delta >= 10.0:
            return "WARN"
        if pct < -25.0 and delta <= -10.0:
            return "IMPROVED"
        return "PASS"
    if kind == "cpu_pct":
        if pct > 100.0 and delta >= 10.0:
            return "REGR"
        if pct > 30.0 and delta >= 3.0:
            return "WARN"
        if pct < -30.0 and delta <= -3.0:
            return "IMPROVED"
        return "PASS"
    if kind == "wire":
        if pct > 5.0:
            return "REGR"
        if pct < -5.0:
            return "IMPROVED"
        return "WARN" if pct > 3.0 else "PASS"
    if kind == "tcp_bytes":
        if pct > 25.0:
            return "REGR"
        if pct < -25.0:
            return "IMPROVED"
        return "WARN" if pct > 10.0 else "PASS"
    if kind == "warn_pct":
        if pct > 30.0:
            return "WARN"
        return "IMPROVED" if pct < -30.0 else "PASS"
    return "PASS"


def compare_detailed(current_path, baseline_path, mode, color=None):
    cur = json.loads(Path(current_path).read_text(encoding="utf-8"))
    base = json.loads(Path(baseline_path).read_text(encoding="utf-8"))

    cur_m = extract_metrics(cur)
    base_m = extract_metrics(base)

    records = []
    regressions = []
    for key in sorted(cur_m):
        cur_v, kind = cur_m[key]
        suite, metric = key
        if key not in base_m:
            records.append((suite, metric, "n/a", fmt_num(cur_v, 2), "n/a", "n/a", "NEW"))
            continue
        base_v, _ = base_m[key]
        delta = cur_v - base_v
        pct = ((delta / base_v) * 100.0) if base_v > 0 else 0.0
        status = classify(kind, base_v, cur_v, mode)
        if status == "REGR":
            regressions.append((suite, metric, base_v, cur_v, pct))
        records.append((
            suite,
            metric,
            fmt_num(base_v, 2),
            fmt_num(cur_v, 2),
            f"{delta:+.2f}",
            f"{pct:+.1f}%",
            status,
        ))

    table, counts = render_delta_table(mode, records, color=color)
    return table, regressions, counts


def compare(current_path, baseline_path, mode):
    table, regressions, _ = compare_detailed(current_path, baseline_path, mode, color=False)
    return table, regressions


PRESERVED_QUALITY_FIELDS = ("semgrep_findings", "audit_vulns", "ripwire_gating")


def can_auto_ratchet(cur_data, base_data):
    """Return (ok, reason) ensuring cur_data is complete enough to overwrite base_data."""
    base_iai = base_data.get("iai") or []
    cur_iai = cur_data.get("iai") or []
    if base_iai and not cur_iai:
        return False, "missing iai metrics"
    if len(cur_iai) < len(base_iai):
        return False, f"fewer iai benchmarks ({len(cur_iai)} < {len(base_iai)})"
    if len(cur_data.get("alloc_metrics") or []) < len(base_data.get("alloc_metrics") or []):
        return False, "fewer alloc metrics than baseline"
    if len(cur_data.get("criterion") or []) < len(base_data.get("criterion") or []):
        return False, "fewer criterion benchmarks than baseline"

    base_suites = {suite for suite, _ in extract_metrics(base_data)}
    cur_suites = {suite for suite, _ in extract_metrics(cur_data)}
    missing_suites = sorted(base_suites - cur_suites)
    if missing_suites:
        return False, f"missing suites: {', '.join(missing_suites)}"
    return True, ""


def merge_preserved_quality(cur_data, base_data):
    """Preserve non-null quality fields from base_data when omitted in cur_data."""
    merged = json.loads(json.dumps(cur_data))
    base_q = base_data.get("quality") or {}
    cur_q = merged.setdefault("quality", {})
    for field in PRESERVED_QUALITY_FIELDS:
        if cur_q.get(field) is None and base_q.get(field) is not None:
            cur_q[field] = base_q[field]
    return merged


def main(argv):
    ap = argparse.ArgumentParser(description="Compare perf-summary.json against baseline")
    ap.add_argument("current", help="Path to current perf-summary.json")
    ap.add_argument("baseline", help="Path to baseline JSON")
    ap.add_argument("--mode", choices=["ci", "lab"], default="ci")
    ap.add_argument("--adopt", action="store_true", help="Copy current summary to baseline path and exit 0")
    args = ap.parse_args(argv)

    auto_ratchet = not (os.environ.get("CI") or os.environ.get("GITHUB_ACTIONS"))

    if args.adopt:
        Path(args.baseline).parent.mkdir(parents=True, exist_ok=True)
        Path(args.baseline).write_text(Path(args.current).read_text(encoding="utf-8"), encoding="utf-8")
        print(f"Adopted {args.current} -> {args.baseline}")
        return

    if not Path(args.baseline).is_file():
        if auto_ratchet:
            Path(args.baseline).parent.mkdir(parents=True, exist_ok=True)
            Path(args.baseline).write_text(Path(args.current).read_text(encoding="utf-8"), encoding="utf-8")
            print(f"Auto-seeded {args.current} -> {args.baseline}")
            return
        print(f"No baseline at {args.baseline} — run with --adopt to seed it.")
        return

    table, regressions, counts = compare_detailed(args.current, args.baseline, args.mode, color=use_color())
    print(table)
    if regressions:
        print(render_regression_summary(regressions, args.mode, color=use_color()), file=sys.stderr)
        sys.exit(1)

    if auto_ratchet and counts.get("WARN", 0) == 0 and counts.get("IMPROVED", 0) > 0:
        cur_data = json.loads(Path(args.current).read_text(encoding="utf-8"))
        base_data = json.loads(Path(args.baseline).read_text(encoding="utf-8"))
        ok, reason = can_auto_ratchet(cur_data, base_data)
        if not ok:
            print(f"WARN: Skipping auto-ratchet ({reason}).", file=sys.stderr)
            return
        merged = merge_preserved_quality(cur_data, base_data)
        Path(args.baseline).write_text(json.dumps(merged, indent=2) + "\n", encoding="utf-8")
        print(f"Auto-ratcheted {args.current} -> {args.baseline}")


if __name__ == "__main__":
    main(sys.argv[1:])
