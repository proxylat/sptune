"""Shared ANSI-aware table and delta formatter for performance pipelines.

Standalone stdlib-only module so CI runs with zero external dependencies.
"""

import os
import re
import sys

ANSI_RE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")

C_BOLD = "\x1b[1m"
C_DIM = "\x1b[2m"
C_CYAN = "\x1b[36m"
C_GREEN = "\x1b[32m"
C_YELLOW = "\x1b[33m"
C_RED = "\x1b[31m"
C_RESET = "\x1b[0m"

SEVERITY_RANK = {
    "REGR": 0,
    "FAIL": 0,
    "WARN": 1,
    "IMPROVED": 2,
    "NEW": 3,
    "PASS": 4,
    "TRACKED": 5,
    "SKIP": 6,
}


def use_color(color=None):
    if color is not None:
        return bool(color)
    if os.environ.get("NO_COLOR"):
        return False
    if os.environ.get("LAB_COLOR") == "1" or os.environ.get("FORCE_COLOR") == "1":
        return True
    return sys.stdout.isatty()


def strip_ansi(text):
    return ANSI_RE.sub("", str(text))


def visible_len(text):
    return len(strip_ansi(text))


def pad_cell(text, width, right=False):
    s = str(text)
    pad = max(0, width - visible_len(s))
    return (" " * pad + s) if right else (s + " " * pad)


def fmt_num(val, decimals=1, na="n/a"):
    if val is None:
        return na
    if isinstance(val, str):
        return val
    return f"{val:.{decimals}f}"


def fmt_int(val, na="n/a"):
    if val is None:
        return na
    return f"{round(val)}"


def fmt_signed_int(val, na="n/a"):
    if val is None:
        return na
    v = round(val)
    return f"+{v}" if v >= 0 else f"{v}"


def style_status(status, color=None):
    s = str(status)
    if not use_color(color):
        return s
    if s in ("REGR", "FAIL"):
        return f"{C_BOLD}{C_RED}{s}{C_RESET}"
    if s == "WARN":
        return f"{C_YELLOW}{s}{C_RESET}"
    if s == "IMPROVED":
        return f"{C_BOLD}{C_CYAN}{s}{C_RESET}"
    if s == "PASS":
        return f"{C_GREEN}{s}{C_RESET}"
    if s in ("NEW", "SKIP", "TRACKED", "n/a"):
        return f"{C_DIM}{s}{C_RESET}"
    return s


def style_delta_pct(pct_text, status, color=None):
    s = str(pct_text)
    if not use_color(color):
        return s
    if status in ("REGR", "FAIL"):
        return f"{C_BOLD}{C_RED}{s}{C_RESET}"
    if status == "WARN":
        return f"{C_YELLOW}{s}{C_RESET}"
    if status == "IMPROVED":
        return f"{C_BOLD}{C_CYAN}{s}{C_RESET}"
    if status == "NEW":
        return f"{C_DIM}{s}{C_RESET}"
    return s


def render_table(title, headers, rows, right_align=None, color=None):
    right_align = set(right_align or ())
    col_on = use_color(color)
    widths = [visible_len(h) for h in headers]
    str_rows = []
    for r in rows:
        sr = [str(c) for c in r]
        for i, c in enumerate(sr):
            if i < len(widths):
                widths[i] = max(widths[i], visible_len(c))
        str_rows.append(sr)

    if col_on:
        title_line = f"\n{C_BOLD}{C_CYAN}━━━ {title} ━━━{C_RESET}"
        hdr_line = " " + "  ".join(
            f"{C_BOLD}{pad_cell(h, widths[i], i in right_align)}{C_RESET}"
            for i, h in enumerate(headers)
        )
        sep_line = f"{C_DIM} " + "  ".join("-" * widths[i] for i in range(len(headers))) + f"{C_RESET}"
    else:
        title_line = f"\n━━━ {title} ━━━"
        hdr_line = " " + "  ".join(
            pad_cell(h, widths[i], i in right_align) for i, h in enumerate(headers)
        )
        sep_line = " " + "  ".join("-" * widths[i] for i in range(len(headers)))

    lines = [title_line, hdr_line, sep_line]
    for sr in str_rows:
        lines.append(
            " " + "  ".join(
                pad_cell(sr[i], widths[i], i in right_align) for i in range(len(headers))
            )
        )
    lines.append("")
    return "\n".join(lines)


def render_gfm_table(title, headers, rows, right_align=None):
    right_align = set(right_align or ())
    lines = [f"### {title}", ""]
    lines.append("| " + " | ".join(str(h) for h in headers) + " |")
    sep = ["---:" if i in right_align else ":---" for i in range(len(headers))]
    lines.append("| " + " | ".join(sep) + " |")
    for r in rows:
        lines.append("| " + " | ".join(strip_ansi(c).replace("|", "\\|") for c in r) + " |")
    lines.append("")
    return "\n".join(lines)


def style_error(text, color=None, bold=False):
    s = str(text)
    if not use_color(color):
        return s
    prefix = f"{C_BOLD}{C_RED}" if bold else C_RED
    return f"{prefix}{s}{C_RESET}"


def render_regression_summary(regressions, mode, color=None):
    """Format stderr failure + per-regression lines (bold red / red when colored)."""
    col_on = use_color(color)
    lines = [
        style_error(
            f"FAILED: {len(regressions)} regression(s) exceeded {mode} gate.",
            color=col_on,
            bold=True,
        )
    ]
    for suite, metric, base_v, cur_v, pct in regressions:
        pct_s = "+inf%" if pct == float("inf") else f"{pct:+.1f}%"
        lines.append(
            style_error(
                f"  REGR {suite} {metric}: {fmt_num(base_v, 2)} -> {fmt_num(cur_v, 2)} ({pct_s})",
                color=col_on,
                bold=False,
            )
        )
    return "\n".join(lines)


def render_delta_table(mode, records, color=None):
    """Render severity-sorted delta table with verdict header.

    records: iterable of (suite, metric, base_str, cur_str, delta_str, pct_str, status).
    """
    col_on = use_color(color)
    ordered = sorted(
        records,
        key=lambda rec: (SEVERITY_RANK.get(rec[6], 5), rec[0], rec[1]),
    )
    counts = {"REGR": 0, "WARN": 0, "IMPROVED": 0, "PASS": 0, "NEW": 0}
    for rec in ordered:
        st = rec[6]
        if st in counts:
            counts[st] += 1

    if col_on:
        def fmt_cnt(n, label, style):
            return f"{style}{n} {label}{C_RESET}" if n > 0 else f"{C_DIM}{n} {label}{C_RESET}"
        verdict = (
            f"{C_BOLD}Delta ({mode.upper()}):{C_RESET} "
            f"{fmt_cnt(counts['REGR'], 'REGR', C_BOLD + C_RED)} · "
            f"{fmt_cnt(counts['WARN'], 'WARN', C_YELLOW)} · "
            f"{fmt_cnt(counts['IMPROVED'], 'IMPROVED', C_BOLD + C_CYAN)} · "
            f"{fmt_cnt(counts['PASS'], 'PASS', C_GREEN)} · "
            f"{fmt_cnt(counts['NEW'], 'NEW', C_DIM)}"
        )
    else:
        verdict = (
            f"Delta ({mode.upper()}): "
            f"{counts['REGR']} REGR · {counts['WARN']} WARN · "
            f"{counts['IMPROVED']} IMPROVED · {counts['PASS']} PASS · {counts['NEW']} NEW"
        )

    styled_rows = []
    for suite, metric, base_s, cur_s, delta_s, pct_s, status in ordered:
        if col_on and status in ("REGR", "FAIL"):
            styled_rows.append([
                f"{C_RED}{suite}{C_RESET}",
                f"{C_RED}{metric}{C_RESET}",
                f"{C_RED}{base_s}{C_RESET}",
                f"{C_RED}{cur_s}{C_RESET}",
                f"{C_RED}{delta_s}{C_RESET}",
                style_delta_pct(pct_s, status, color=col_on),
                style_status(status, color=col_on),
            ])
        else:
            styled_rows.append([
                suite,
                metric,
                base_s,
                cur_s,
                delta_s,
                style_delta_pct(pct_s, status, color=col_on),
                style_status(status, color=col_on),
            ])

    table = render_table(
        f"Performance & Quality Delta ({mode.upper()} gate: perf_delta_sum)",
        ["Suite", "Metric", "Baseline", "Current", "Delta", "Delta (%)", "Status"],
        styled_rows,
        right_align={2, 3, 4, 5},
        color=col_on,
    )
    return f"{verdict}\n{table}", counts
