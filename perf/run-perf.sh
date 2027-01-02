#!/usr/bin/env bash
# Unified CI & Lab performance + security harness for sptune.
# Usage: bash perf/run-perf.sh [--mode ci|lab] [--out DIR] [--adopt]
set -euo pipefail

# Keep tests and iai instruction counts independent of the caller's terminal.
unset TERM_PROGRAM NO_COLOR WT_SESSION

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

MODE="ci"
OUT_DIR=""
ADOPT=0

while [ $# -gt 0 ]; do
  case "$1" in
    --mode) MODE="$2"; shift 2 ;;
    --out) OUT_DIR="$2"; shift 2 ;;
    --adopt) ADOPT=1; shift ;;
    *) echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

tree_is_verified() {
  local stamp_file="$REPO_ROOT/.git/lab-verified-tree"
  [ -f "$stamp_file" ] || return 1
  local stamp_tree cur_tree=""
  stamp_tree="$(cut -d'|' -f1 "$stamp_file" 2>/dev/null || true)"
  [ -n "$stamp_tree" ] || return 1
  if [ -z "$(git -C "$REPO_ROOT" status --porcelain 2>/dev/null || true)" ]; then
    cur_tree="$(git -C "$REPO_ROOT" rev-parse 'HEAD^{tree}' 2>/dev/null || true)"
  else
    local git_dir tmp_idx
    git_dir="$(git -C "$REPO_ROOT" rev-parse --git-dir 2>/dev/null || true)"
    [ -n "$git_dir" ] || return 1
    case "$git_dir" in /*) ;; *) git_dir="$REPO_ROOT/$git_dir" ;; esac
    tmp_idx="$git_dir/lab-tmp-index.$$"
    if [ -f "$git_dir/index" ]; then cp "$git_dir/index" "$tmp_idx"; else rm -f "$tmp_idx"; fi
    cur_tree="$(GIT_INDEX_FILE="$tmp_idx" git -C "$REPO_ROOT" add -A >/dev/null 2>&1 && GIT_INDEX_FILE="$tmp_idx" git -C "$REPO_ROOT" write-tree 2>/dev/null || true)"
    rm -f "$tmp_idx"
  fi
  [ -n "$cur_tree" ] && [ "$stamp_tree" = "$cur_tree" ]
}

ALREADY_VERIFIED=0
if tree_is_verified; then
  ALREADY_VERIFIED=1
fi

OUT_DIR="${OUT_DIR:-$REPO_ROOT/perf-out/$(date +%Y%m%d-%H%M%S)-$MODE}"
mkdir -p "$OUT_DIR"

if [ -z "${NO_COLOR:-}" ] && { [ -t 1 ] || [ "${LAB_COLOR:-0}" = "1" ] || [ "${FORCE_COLOR:-0}" = "1" ]; }; then
  C_BOLD=$'\033[1m'; C_CYAN=$'\033[36m'; C_YELLOW=$'\033[33m'; C_RED=$'\033[31m'; C_RESET=$'\033[0m'
else
  C_BOLD=""; C_CYAN=""; C_YELLOW=""; C_RED=""; C_RESET=""
fi
section() { printf '\n%s%s━━━ %s ━━━%s\n' "$C_BOLD" "$C_CYAN" "$1" "$C_RESET"; }
err_msg() { printf '%s%s%s%s\n' "$C_BOLD" "$C_RED" "$*" "$C_RESET" >&2; }
warn_msg() { printf '%s%s%s\n' "$C_YELLOW" "$*" "$C_RESET" >&2; }

# 1. Release build + compiler warning count + stripped binary size
section "[1/6] Release Build & Quality"
cargo build --release --locked 2>"$OUT_DIR/build.log"
WARN_COUNT=$(grep -cE '^warning(\[|: )' "$OUT_DIR/build.log" || true)
BIN="$REPO_ROOT/target/release/sptune"
BIN_BYTES=$(stat -c %s "$BIN" 2>/dev/null || wc -c < "$BIN")

# 2. Tests (auto-skipped when current tree is already verified)
TESTS_FAILED=0
if [ "$ALREADY_VERIFIED" -eq 0 ]; then
  if ! RUSTFLAGS="-D warnings" cargo test --workspace --locked --quiet; then
    TESTS_FAILED=1
  fi
fi

require_lab_tool() {
  if [ "$MODE" = "lab" ] && ! command -v "$1" >/dev/null 2>&1; then
    err_msg "ERROR: required lab tool missing: $1"
    exit 1
  fi
}

# 3. Static & security metrics (mandatory in lab mode; run in parallel when unverified)
require_lab_tool ast-grep
require_lab_tool semgrep
require_lab_tool cargo-audit
require_lab_tool ripwire
require_lab_tool valgrind
require_lab_tool iai-callgrind-runner

AST_FINDINGS=0
SEMGREP_FINDINGS="null"
AUDIT_VULNS="null"
RIPWIRE_GATING="null"

if [ "$ALREADY_VERIFIED" -eq 0 ]; then
  pid_ast="" pid_sg="" pid_aud="" pid_rw=""

  if command -v ast-grep >/dev/null 2>&1 && [ -f sgconfig.yml ]; then
    (
      if ast-grep scan >"$OUT_DIR/ast-grep.log" 2>&1; then
        echo 0 >"$OUT_DIR/ast-grep.count"
      else
        grep -c "error\[" "$OUT_DIR/ast-grep.log" >"$OUT_DIR/ast-grep.count" 2>/dev/null || echo 1 >"$OUT_DIR/ast-grep.count"
      fi
    ) &
    pid_ast=$!
  fi

  if command -v semgrep >/dev/null 2>&1; then
    semgrep --config r/rust \
      --exclude-rule rust.lang.security.temp-dir.temp-dir \
      --exclude-rule rust.lang.security.unsafe-usage.unsafe-usage \
      --exclude-rule rust.lang.security.current-exe.current-exe \
      --exclude-rule rust.lang.security.args.args \
      --exclude-rule rust.actix.command-injection.rust-actix-command-injection.rust-actix-command-injection \
      --exclude-rule rust.actix.path-traversal.tainted-path.tainted-path \
      --metrics off --disable-version-check --disable-nosem --json -o "$OUT_DIR/semgrep.json" src/ crates/ >/dev/null 2>&1 &
    pid_sg=$!
  fi

  if command -v cargo-audit >/dev/null 2>&1; then
    cargo audit --no-fetch --json >"$OUT_DIR/audit.json" 2>/dev/null &
    pid_aud=$!
  fi

  if command -v ripwire >/dev/null 2>&1; then
    ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact >"$OUT_DIR/ripwire.log" 2>&1 &
    pid_rw=$!
  fi

  [ -n "$pid_ast" ] && { wait "$pid_ast" || true; AST_FINDINGS="$(cat "$OUT_DIR/ast-grep.count" 2>/dev/null || echo 0)"; rm -f "$OUT_DIR/ast-grep.count"; }
  if [ -n "$pid_sg" ]; then
    wait "$pid_sg" || true
    if [ -s "$OUT_DIR/semgrep.json" ]; then
      SEMGREP_FINDINGS=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(len(d.get("results",[])))' "$OUT_DIR/semgrep.json")
    fi
  fi
  if [ -n "$pid_aud" ]; then
    wait "$pid_aud" || true
    if [ -s "$OUT_DIR/audit.json" ]; then
      AUDIT_VULNS=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(len(d.get("vulnerabilities",{}).get("list",[])))' "$OUT_DIR/audit.json")
    fi
  fi
  if [ -n "$pid_rw" ]; then
    wait "$pid_rw" || true
    if [ -s "$OUT_DIR/ripwire.log" ]; then
      RIPWIRE_GATING=$(python3 -c 'import re,sys; m=re.search(r"gating=\"(\d+)\"", open(sys.argv[1]).read()); print(m.group(1) if m else "null")' "$OUT_DIR/ripwire.log")
    fi
  fi
fi

cat >"$OUT_DIR/quality.json" <<EOF
{
  "build_warnings": $WARN_COUNT,
  "tests_failed": $TESTS_FAILED,
  "ast_grep_findings": $AST_FINDINGS,
  "semgrep_findings": $SEMGREP_FINDINGS,
  "audit_vulns": $AUDIT_VULNS,
  "ripwire_gating": $RIPWIRE_GATING,
  "binary_bytes": $BIN_BYTES
}
EOF

# 4. Built-in cold-start timing loop (no hyperfine dependency)
section "[2/6] Cold Start & Process/Network Workloads"
python3 - "$BIN" "$OUT_DIR/cold-start.json" <<'PY'
import json, statistics, subprocess, sys, time
bin_path, out_path = sys.argv[1], sys.argv[2]
for _ in range(3):
    subprocess.run([bin_path, "--version"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
samples = []
for _ in range(15):
    t0 = time.perf_counter_ns()
    subprocess.run([bin_path, "--version"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    samples.append((time.perf_counter_ns() - t0) / 1e6)
out = {
    "cmd": "sptune --version",
    "runs": len(samples),
    "min_ms": round(min(samples), 3),
    "med_ms": round(statistics.median(samples), 3),
    "avg_ms": round(statistics.fmean(samples), 3),
    "max_ms": round(max(samples), 3),
    "stddev_ms": round(statistics.stdev(samples), 3),
}
open(out_path, "w", encoding="utf-8").write(json.dumps(out, indent=2) + "\n")
PY

# 4b. Process memory/CPU workload sample + deterministic local loopback wire/TCP bytes
python3 - "$BIN" "$OUT_DIR/workloads.json" <<'PY'
import http.server, json, os, socketserver, subprocess, sys, threading, time, urllib.request
bin_path, out_path = sys.argv[1], sys.argv[2]

def sample_proc(cmd):
    hz = os.sysconf(os.sysconf_names["SC_CLK_TCK"]) if hasattr(os, "sysconf") else 100
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    peak_rss, peak_anon, cpu_ticks = 0, 0, 0
    while p.poll() is None:
        try:
            with open(f"/proc/{p.pid}/status", encoding="utf-8") as f:
                for line in f:
                    if line.startswith(("VmRSS:", "VmHWM:")):
                        peak_rss = max(peak_rss, int(line.split()[1]))
                    elif line.startswith("RssAnon:"):
                        peak_anon = max(peak_anon, int(line.split()[1]))
            with open(f"/proc/{p.pid}/stat", encoding="utf-8") as f:
                parts = f.read().split()
                cpu_ticks = max(cpu_ticks, int(parts[13]) + int(parts[14]))
        except OSError:
            pass
        time.sleep(0.005)
    elapsed = max(time.perf_counter() - t0, 1e-6)
    priv_kb = peak_anon or peak_rss
    return {
        "name": "cold_version",
        "private_mb": round(priv_kb / 1024.0, 2),
        "working_set_mb": round(peak_rss / 1024.0, 2),
        "cpu_pct": round(((cpu_ticks / hz) / elapsed) * 100.0, 2),
    }

payload = b'{"type":"playback_state","is_playing":true,"progress_ms":42000}'
wire_in, wire_out = [0], [0]

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        wire_in[0] += len(self.requestline) + sum(len(k) + len(v) + 4 for k, v in self.headers.items())
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)
        wire_out[0] += len(payload)
    def log_message(self, *args):
        pass

with socketserver.TCPServer(("127.0.0.1", 0), Handler) as srv:
    port = srv.server_address[1]
    th = threading.Thread(target=srv.serve_forever, daemon=True)
    th.start()
    for _ in range(5):
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/v1/me/player", timeout=2) as r:
            r.read()
    srv.shutdown()

workloads = [
    sample_proc([bin_path, "--version"]),
    {"name": "loopback_api_5x", "wire_bytes": wire_in[0] + wire_out[0], "tcp_bytes": wire_out[0]},
]
open(out_path, "w", encoding="utf-8").write(json.dumps(workloads, indent=2) + "\n")
PY

if [ "$MODE" = "lab" ]; then
  if [ -x "$REPO_ROOT/perf/linux/audio-probe.sh" ]; then
    "$REPO_ROOT/perf/linux/audio-probe.sh" >"$OUT_DIR/audio-probe.json" 2>/dev/null || echo "SKIP: audio-probe (no sound device)" >&2
  fi
  if [ -x "$REPO_ROOT/perf/linux/net-probe.sh" ]; then
    "$REPO_ROOT/perf/linux/net-probe.sh" >"$OUT_DIR/net-probe.json" 2>/dev/null || true
  fi
fi

# 5. Deterministic per-frame & per-tick heap allocations
section "[3/6] Deterministic Heap Allocations (alloc)"
if ! cargo bench --bench alloc --locked >"$OUT_DIR/alloc.log" 2>&1; then
  cat "$OUT_DIR/alloc.log" >&2
  exit 1
fi

# 6. Deterministic Callgrind (iai) — required in ci/lab
section "[4/6] Deterministic Callgrind (iai)"
if command -v valgrind >/dev/null 2>&1 && command -v iai-callgrind-runner >/dev/null 2>&1; then
  if ! cargo bench --bench iai --locked >"$OUT_DIR/iai.log" 2>&1; then
    cat "$OUT_DIR/iai.log" >&2
    exit 3
  fi
else
  err_msg "ERROR: valgrind and iai-callgrind-runner are required"
  exit 1
fi

# 7. Criterion wall-clock microbenchmarks (render, cache, tick, config, latency, network, audio)
section "[5/6] Wall-Clock Microbenchmarks (Criterion)"
if [ "$MODE" = "ci" ]; then
  if ! SPTUNE_BENCH_QUICK=1 cargo bench --bench render --bench cache --bench tick --bench config --bench latency --bench network --bench audio --locked -- --sample-size 10 --noplot >"$OUT_DIR/criterion.log" 2>&1; then
    cat "$OUT_DIR/criterion.log" >&2
    exit 1
  fi
else
  if ! cargo bench --bench render --bench cache --bench tick --bench config --bench latency --bench network --bench audio --locked >"$OUT_DIR/criterion.log" 2>&1; then
    cat "$OUT_DIR/criterion.log" >&2
    exit 1
  fi
fi

# 8. Summarize + update latest symlink + baseline delta gate (with 1x confirmation re-run on Criterion regression)
section "[6/6] Summary & Baseline Delta Gate"
python3 "$REPO_ROOT/perf/summarize.py" "$OUT_DIR" --criterion-dir "$REPO_ROOT/target/criterion"
ln -sfn "$OUT_DIR" "$REPO_ROOT/perf-out/latest"

BASELINE="$REPO_ROOT/perf/baselines/linux.json"
[ "$MODE" = "lab" ] && BASELINE="$REPO_ROOT/perf/baselines/lab-linux.json"

DELTA_ARGS=("$OUT_DIR/perf-summary.json" "$BASELINE" --mode "$MODE")
[ "$ADOPT" -eq 1 ] && DELTA_ARGS+=(--adopt)
set +e
python3 "$REPO_ROOT/perf/delta.py" "${DELTA_ARGS[@]}"
delta_rc=$?
set -e
if [ "$delta_rc" -ne 0 ] && [ "$MODE" = "ci" ] && [ -f "$BASELINE" ]; then
  REGR_FILTERS="$(python3 - "$OUT_DIR/perf-summary.json" "$BASELINE" <<'PY'
import sys
sys.path.insert(0, "perf")
import delta
_, regrs = delta.compare(sys.argv[1], sys.argv[2], "ci")
if regrs and all(s == "criterion" for s, _, _, _, _ in regrs):
    print(" ".join(m for _, m, _, _, _ in regrs))
PY
)"
  if [ -n "$REGR_FILTERS" ]; then
    warn_msg "WARN: Re-running regressed Criterion benchmark(s) once for confirmation: $REGR_FILTERS"
    for filt in $REGR_FILTERS; do
      SPTUNE_BENCH_QUICK=1 cargo bench --bench render --bench cache --bench tick --bench config --bench latency --bench network --bench audio --locked -- "$filt" --sample-size 10 --noplot >>"$OUT_DIR/criterion.log" 2>&1 || true
    done
    python3 "$REPO_ROOT/perf/summarize.py" "$OUT_DIR" --criterion-dir "$REPO_ROOT/target/criterion"
    python3 "$REPO_ROOT/perf/delta.py" "${DELTA_ARGS[@]}"
    exit $?
  fi
fi
exit "$delta_rc"
