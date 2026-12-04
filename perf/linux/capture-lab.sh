#!/usr/bin/env bash
# Linux Bare-Metal Lab Collector for sptune:
#   - Probes PMU (kernel.perf_event_paranoid <= 1) -> perf stat hardware counters
#   - Runs full perf/run-perf.sh --mode lab --skip-tests
#   - Native perf + inferno SVG flamegraph (+ differential flamegraph vs prior run)
#   - valgrind --tool=massif (+ optional --with-dhat) heap profile
#   - strace -c syscall histogram + optional rootless bpftrace (sched_switch + tcp_v4_connect)
#   - Live audio & network probes
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WITH_DHAT=0
OUT_DIR=""

while [ $# -gt 0 ]; do
  case "$1" in
    --with-dhat) WITH_DHAT=1; shift ;;
    *) OUT_DIR="$1"; shift ;;
  esac
done

OUT_DIR="${OUT_DIR:-$REPO_ROOT/perf-out/$(date +%Y%m%d-%H%M%S)-lab}"
mkdir -p "$OUT_DIR/bare"

PARANOID=$(cat /proc/sys/kernel/perf_event_paranoid 2>/dev/null || echo 2)
PMU_STATE="locked"
if [ "$PARANOID" -le 1 ] 2>/dev/null && command -v perf >/dev/null 2>&1; then
  PMU_STATE="unlocked"
  echo "PMU unlocked (perf_event_paranoid=$PARANOID) — hardware cycles/IPC/cache-misses enabled."
  perf stat -x, -e cycles,instructions,cache-misses,branch-misses,context-switches \
    -o "$OUT_DIR/perf-stat.csv" \
    -- bash "$REPO_ROOT/perf/run-perf.sh" --mode lab --out "$OUT_DIR" --skip-tests
else
  echo "PMU locked (perf_event_paranoid=$PARANOID) — unlock with: sudo sysctl kernel.perf_event_paranoid=1 kernel.kptr_restrict=0"
  bash "$REPO_ROOT/perf/run-perf.sh" --mode lab --out "$OUT_DIR" --skip-tests
fi

cat >"$OUT_DIR/meta.json" <<EOF
{"pmu": "$PMU_STATE", "perf_event_paranoid": $PARANOID}
EOF

BIN="$REPO_ROOT/target/release/sptune"

# Native SVG flamegraph via perf + inferno
if command -v perf >/dev/null 2>&1 && command -v inferno-collapse-perf >/dev/null 2>&1 && command -v inferno-flamegraph >/dev/null 2>&1; then
  echo "Capturing native perf + inferno SVG flamegraph..."
  if perf record -F 99 -g --call-graph dwarf -e task-clock -o "$OUT_DIR/bare/perf.data" -- "$BIN" --version >/dev/null 2>&1; then
    perf script -i "$OUT_DIR/bare/perf.data" 2>/dev/null | inferno-collapse-perf >"$OUT_DIR/bare/stacks.folded" || true
    if [ -s "$OUT_DIR/bare/stacks.folded" ]; then
      inferno-flamegraph --title "sptune CPU Flamegraph" <"$OUT_DIR/bare/stacks.folded" >"$OUT_DIR/bare/flamegraph.svg" || true
      PREV=$(ls -1dt "$REPO_ROOT"/perf-out/*-lab/bare/stacks.folded 2>/dev/null | grep -v "$OUT_DIR" | head -1 || true)
      if [ -n "$PREV" ] && command -v inferno-diff-folded >/dev/null 2>&1; then
        inferno-diff-folded "$PREV" "$OUT_DIR/bare/stacks.folded" | inferno-flamegraph --title "sptune Diff Flamegraph" >"$OUT_DIR/bare/flamegraph-diff.svg" || true
      fi
    fi
  fi
fi

# Peak heap profile via valgrind --tool=massif (+ ms_print)
if command -v valgrind >/dev/null 2>&1; then
  echo "Running valgrind --tool=massif..."
  valgrind --tool=massif --massif-out-file="$OUT_DIR/bare/massif.out" \
    "$BIN" --version >"$OUT_DIR/bare/massif.log" 2>&1 || true
  command -v ms_print >/dev/null 2>&1 && ms_print "$OUT_DIR/bare/massif.out" >"$OUT_DIR/bare/massif.txt" 2>&1 || true

  if [ "$WITH_DHAT" -eq 1 ]; then
    echo "Running valgrind --tool=dhat..."
    valgrind --tool=dhat --dhat-out-file="$OUT_DIR/bare/dhat.out" \
      "$BIN" --version >"$OUT_DIR/bare/dhat.log" 2>&1 || true
  fi
fi

# Syscall histogram via strace -c
if command -v strace >/dev/null 2>&1; then
  strace -c -f -o "$OUT_DIR/bare/strace-summary.txt" "$BIN" --version >/dev/null 2>&1 || true
fi

# Optional rootless bpftrace (off-CPU sched_switch + TCP connect)
if command -v bpftrace >/dev/null 2>&1 && { [ "$(id -u)" -eq 0 ] || getcap "$(command -v bpftrace)" 2>/dev/null | grep -q cap_bpf; }; then
  timeout --preserve-status -s INT 5 bpftrace -e '
    tracepoint:sched:sched_switch { if (args->prev_state != 0) { @offcpu[args->prev_comm] = count(); } }
    kprobe:tcp_v4_connect { @tcp_connect[comm] = count(); }
  ' >"$OUT_DIR/bare/bpftrace.log" 2>&1 || true
fi

# Audio & network probes
bash "$REPO_ROOT/perf/linux/audio-probe.sh" >"$OUT_DIR/audio-probe.json" 2>/dev/null || true
bash "$REPO_ROOT/perf/linux/net-probe.sh" >"$OUT_DIR/net-probe.json" 2>/dev/null || true

python3 "$REPO_ROOT/perf/summarize.py" "$OUT_DIR" --criterion-dir "$REPO_ROOT/target/criterion"
python3 "$REPO_ROOT/perf/delta.py" "$OUT_DIR/perf-summary.json" "$REPO_ROOT/perf/baselines/lab-linux.json" --mode lab
