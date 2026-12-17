#!/usr/bin/env python3
"""Objective performance, latency, audio & quality summarizer for sptune.

Parses CI and optional Linux Lab artifacts in a run directory, prints
aligned ASCII summary tables, and writes SUMMARY.md +
perf-summary.json. Stdlib only.
"""

import argparse
import csv
import datetime
import json
import platform
import re
import sys
from pathlib import Path

METRIC_RE = re.compile(r"\[PERF_METRIC\]\s*(\{.*\})")
IAI_NAME_RE = re.compile(r"^([a-zA-Z0-9_]+::[a-zA-Z0-9_:]+(?:\s+[a-zA-Z0-9_-]+)?)(?::.*)?$")
IAI_IR_RE = re.compile(r"^\s*Instructions:\s*([0-9]+)")
IAI_CYC_RE = re.compile(r"^\s*Estimated Cycles:\s*([0-9]+)")


def load_json(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return json.load(f)
    except (OSError, json.JSONDecodeError):
        return None


def fmt_num(val, decimals=2, na="n/a"):
    if val is None:
        return na
    if isinstance(val, str):
        return val
    return f"{val:.{decimals}f}"


def render_table(title, headers, rows, right_align=None):
    right_align = set(right_align or ())
    widths = [len(h) for h in headers]
    str_rows = []
    for r in rows:
        sr = [str(c) for c in r]
        for i, c in enumerate(sr):
            if i < len(widths):
                widths[i] = max(widths[i], len(c))
        str_rows.append(sr)

    def fmt_cell(i, val):
        return val.rjust(widths[i]) if i in right_align else val.ljust(widths[i])

    lines = [f" ** {title}:", ""]
    lines.append(" " + "  ".join(fmt_cell(i, h) for i, h in enumerate(headers)))
    lines.append(" " + "  ".join("-" * widths[i] for i in range(len(headers))))
    for sr in str_rows:
        lines.append(" " + "  ".join(fmt_cell(i, sr[i]) for i in range(len(headers))))
    lines.append("")
    return "\n".join(lines)


def render_gfm_table(title, headers, rows, right_align=None):
    right_align = set(right_align or ())
    lines = [f"### {title}", ""]
    lines.append("| " + " | ".join(str(h) for h in headers) + " |")
    sep = ["---:" if i in right_align else ":---" for i in range(len(headers))]
    lines.append("| " + " | ".join(sep) + " |")
    for r in rows:
        lines.append("| " + " | ".join(str(c).replace("|", "\\|") for c in r) + " |")
    lines.append("")
    return "\n".join(lines)


def parse_iai_log(path):
    """Extract deterministic Ir and Estimated Cycles from iai-callgrind stdout."""
    out = []
    p = Path(path)
    if not p.is_file():
        return out
    cur = None
    ir = None
    cyc = None
    for raw in p.read_text(encoding="utf-8", errors="replace").splitlines():
        line = re.sub(r"\x1b\[[0-9;]*m", "", raw)
        m_name = IAI_NAME_RE.match(line.strip())
        if m_name:
            if cur and ir is not None:
                out.append({"name": cur, "ir": ir, "est_cycles": cyc})
            cur = m_name.group(1)
            ir = None
            cyc = None
            continue
        m_ir = IAI_IR_RE.match(line)
        if m_ir and cur:
            ir = int(m_ir.group(1))
            continue
        m_cyc = IAI_CYC_RE.match(line)
        if m_cyc and cur:
            cyc = int(m_cyc.group(1))
    if cur and ir is not None:
        out.append({"name": cur, "ir": ir, "est_cycles": cyc})
    return out


def parse_criterion_dir(criterion_root):
    """Collect median, mean, std_dev (ns) from target/criterion/**/new/estimates.json."""
    out = []
    root = Path(criterion_root)
    if not root.is_dir():
        return out
    for est_path in sorted(root.rglob("new/estimates.json")):
        data = load_json(est_path)
        if not data:
            continue
        rel = est_path.relative_to(root).parent.parent
        name = str(rel).replace("\\", "/")
        med = data.get("median", {}).get("point_estimate")
        mean = data.get("mean", {}).get("point_estimate")
        std = data.get("std_dev", {}).get("point_estimate")
        if med is not None:
            out.append({
                "name": name,
                "med_ns": round(float(med), 2),
                "mean_ns": round(float(mean), 2) if mean is not None else None,
                "stddev_ns": round(float(std), 2) if std is not None else None,
            })
    return out


def parse_perf_metrics_log(path):
    """Parse [PERF_METRIC] JSON lines (e.g. from benches/alloc.rs)."""
    out = []
    p = Path(path)
    if not p.is_file():
        return out
    for line in p.read_text(encoding="utf-8", errors="replace").splitlines():
        m = METRIC_RE.search(line)
        if not m:
            continue
        try:
            obj = json.loads(m.group(1))
            if "name" in obj and "value" in obj:
                out.append(obj)
        except json.JSONDecodeError:
            continue
    return out


def parse_perf_stat_csv(path):
    """Parse perf stat -x, CSV output into {event: value}."""
    out = {}
    p = Path(path)
    if not p.is_file():
        return out
    for line in p.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line or line.startswith("#"):
            continue
        parts = next(csv.reader([line]))
        if len(parts) < 3:
            continue
        raw_val, _, event = parts[0].strip(), parts[1].strip(), parts[2].strip()
        try:
            out[event] = float(raw_val)
        except ValueError:
            continue
    return out


def summarize(out_dir, criterion_dir=None):
    out_path = Path(out_dir)
    meta = load_json(out_path / "meta.json") or {}
    quality = load_json(out_path / "quality.json") or {}
    cold = load_json(out_path / "cold-start.json") or {}
    net = load_json(out_path / "net-probe.json") or {}
    audio = load_json(out_path / "audio-probe.json") or {}
    workloads = load_json(out_path / "workloads.json") or []

    iai = parse_iai_log(out_path / "iai.log")
    allocs = parse_perf_metrics_log(out_path / "alloc.log")
    crit = parse_criterion_dir(criterion_dir) if criterion_dir else []
    pmu = parse_perf_stat_csv(out_path / "perf-stat.csv")

    summary = {
        "schema": "sptune.perf-summary/v1",
        "timestamp_utc": datetime.datetime.now(datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "host": {
            "os": platform.system().lower(),
            **meta,
        },
        "quality": quality,
        "cold_start": cold,
        "iai": iai,
        "alloc_metrics": allocs,
        "criterion": crit,
        "pmu": pmu,
        "workloads": workloads,
        "net_probe": net,
        "audio_probe": audio,
    }

    (out_path / "perf-summary.json").write_text(
        json.dumps(summary, indent=2) + "\n", encoding="utf-8"
    )

    ascii_parts = []
    md_parts = [f"# sptune Performance & Quality Summary ({summary['timestamp_utc']})", ""]

    if quality:
        q_rows = [[k, str(v)] for k, v in sorted(quality.items())]
        ascii_parts.append(render_table("Quality & Security Gate", ["Metric", "Value"], q_rows, {1}))
        md_parts.append(render_gfm_table("Quality & Security Gate", ["Metric", "Value"], q_rows, {1}))

    if cold:
        c_rows = [[
            cold.get("cmd", "sptune --version"),
            str(cold.get("runs", "n/a")),
            fmt_num(cold.get("min_ms")),
            fmt_num(cold.get("med_ms")),
            fmt_num(cold.get("avg_ms")),
            fmt_num(cold.get("max_ms")),
            fmt_num(cold.get("stddev_ms")),
        ]]
        hdr = ["Command", "Runs", "Min (ms)", "Med (ms)", "Avg (ms)", "Max (ms)", "StdDev (ms)"]
        ascii_parts.append(render_table("Cold Start", hdr, c_rows, {1, 2, 3, 4, 5, 6}))
        md_parts.append(render_gfm_table("Cold Start", hdr, c_rows, {1, 2, 3, 4, 5, 6}))

    if iai:
        i_rows = [[x["name"], str(x["ir"]), str(x.get("est_cycles") or "n/a")] for x in iai]
        hdr = ["Benchmark", "Instructions (Ir)", "Est. Cycles"]
        ascii_parts.append(render_table("Deterministic Callgrind (iai)", hdr, i_rows, {1, 2}))
        md_parts.append(render_gfm_table("Deterministic Callgrind (iai)", hdr, i_rows, {1, 2}))

    if allocs:
        a_rows = [[x.get("suite", "alloc"), x["name"], str(x["value"])] for x in allocs]
        hdr = ["Suite", "Metric", "Value"]
        ascii_parts.append(render_table("Deterministic Heap Allocations", hdr, a_rows, {2}))
        md_parts.append(render_gfm_table("Deterministic Heap Allocations", hdr, a_rows, {2}))

    if crit:
        cr_rows = [[
            x["name"],
            fmt_num(x["med_ns"], 1),
            fmt_num(x.get("mean_ns"), 1),
            fmt_num(x.get("stddev_ns"), 1),
        ] for x in crit]
        hdr = ["Criterion Benchmark", "Med (ns)", "Mean (ns)", "StdDev (ns)"]
        ascii_parts.append(render_table("Wall-Clock Microbenchmarks (Criterion)", hdr, cr_rows, {1, 2, 3}))
        md_parts.append(render_gfm_table("Wall-Clock Microbenchmarks (Criterion)", hdr, cr_rows, {1, 2, 3}))

    if pmu:
        p_rows = [[k, fmt_num(v, 0)] for k, v in sorted(pmu.items())]
        ascii_parts.append(render_table("Linux Hardware PMU (perf stat)", ["Counter", "Value"], p_rows, {1}))
        md_parts.append(render_gfm_table("Linux Hardware PMU (perf stat)", ["Counter", "Value"], p_rows, {1}))

    if workloads:
        w_rows = [[
            w.get("name", "?"),
            fmt_num(w.get("private_mb"), 2),
            fmt_num(w.get("working_set_mb"), 2),
            fmt_num(w.get("cpu_pct"), 2),
            fmt_num(w.get("wire_bytes"), 0),
            fmt_num(w.get("tcp_bytes"), 0),
        ] for w in workloads]
        hdr = ["Workload", "Private (MB)", "WS (MB)", "CPU (%)", "Wire (B)", "TCP (B)"]
        ascii_parts.append(render_table("Process & Network Workloads", hdr, w_rows, {1, 2, 3, 4, 5}))
        md_parts.append(render_gfm_table("Process & Network Workloads", hdr, w_rows, {1, 2, 3, 4, 5}))

    (out_path / "SUMMARY.md").write_text("\n".join(md_parts), encoding="utf-8")
    print("\n".join(ascii_parts))
    return summary


def main(argv):
    ap = argparse.ArgumentParser(description="Summarize sptune perf run artifacts")
    ap.add_argument("out_dir", help="Run output directory")
    ap.add_argument("--criterion-dir", default="target/criterion", help="Path to target/criterion")
    args = ap.parse_args(argv)
    summarize(args.out_dir, args.criterion_dir)


if __name__ == "__main__":
    main(sys.argv[1:])
