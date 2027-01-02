#!/usr/bin/env bash
# Linux Bare-Metal Lab Collector for sptune:
#   - Probes PMU (kernel.perf_event_paranoid <= 1) -> perf stat hardware counters
#   - Runs full perf/run-perf.sh --mode lab
#   - Native perf + inferno SVG flamegraph (+ differential flamegraph vs prior run)
#   - valgrind --tool=massif + valgrind --tool=dhat heap profiles
#   - strace -c syscall histogram + optional rootless bpftrace (sched_switch + tcp_v4_connect)
#   - Live audio & network probes
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_DIR="${1:-$REPO_ROOT/perf-out/$(date +%Y%m%d-%H%M%S)-lab}"
mkdir -p "$OUT_DIR/bare"

for tool in perf inferno-collapse-perf inferno-flamegraph valgrind strace curl; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "ERROR: required lab tool missing: $tool" >&2
    exit 1
  fi
done

PARANOID=$(cat /proc/sys/kernel/perf_event_paranoid 2>/dev/null || echo 2)
PMU_STATE="locked"
if [ "$PARANOID" -le 1 ] 2>/dev/null; then
  PMU_STATE="unlocked"
fi

cat >"$OUT_DIR/meta.json" <<EOF
{"pmu": "$PMU_STATE", "perf_event_paranoid": $PARANOID}
EOF

if [ "$PMU_STATE" = "unlocked" ]; then
  echo "PMU unlocked (perf_event_paranoid=$PARANOID) — hardware cycles/IPC/cache-misses enabled."
  perf stat -x, -e cycles,instructions,cache-misses,branch-misses,context-switches \
    -o "$OUT_DIR/perf-stat.csv" \
    -- bash "$REPO_ROOT/perf/run-perf.sh" --mode lab --out "$OUT_DIR"
else
  echo "PMU locked (perf_event_paranoid=$PARANOID) — unlock with: sudo sysctl kernel.perf_event_paranoid=1 kernel.kptr_restrict=0"
  bash "$REPO_ROOT/perf/run-perf.sh" --mode lab --out "$OUT_DIR"
fi

BIN="$REPO_ROOT/target/release/sptune"

# Native SVG flamegraph via perf + inferno
echo "Capturing native perf + inferno SVG flamegraph..."
if perf record -F 99 -g --call-graph dwarf -e task-clock -o "$OUT_DIR/bare/perf.data" -- "$BIN" --version >/dev/null 2>&1; then
  perf script -i "$OUT_DIR/bare/perf.data" 2>/dev/null | inferno-collapse-perf >"$OUT_DIR/bare/stacks.folded"
  if [ -s "$OUT_DIR/bare/stacks.folded" ]; then
    inferno-flamegraph --title "sptune CPU Flamegraph" <"$OUT_DIR/bare/stacks.folded" >"$OUT_DIR/bare/flamegraph.svg"
    PREV=$(ls -1dt "$REPO_ROOT"/perf-out/*-lab/bare/stacks.folded 2>/dev/null | grep -v "$OUT_DIR" | head -1 || true)
    if [ -n "$PREV" ] && command -v inferno-diff-folded >/dev/null 2>&1; then
      inferno-diff-folded "$PREV" "$OUT_DIR/bare/stacks.folded" | inferno-flamegraph --title "sptune Diff Flamegraph" >"$OUT_DIR/bare/flamegraph-diff.svg"
    fi
  fi
fi

# Peak heap profile via valgrind --tool=massif (+ ms_print)
echo "Running valgrind --tool=massif..."
valgrind --tool=massif --massif-out-file="$OUT_DIR/bare/massif.out" \
  "$BIN" --version >"$OUT_DIR/bare/massif.log" 2>&1
command -v ms_print >/dev/null 2>&1 && ms_print "$OUT_DIR/bare/massif.out" >"$OUT_DIR/bare/massif.txt" 2>&1

echo "Running valgrind --tool=dhat..."
valgrind --tool=dhat --dhat-out-file="$OUT_DIR/bare/dhat.out" \
  "$BIN" --version >"$OUT_DIR/bare/dhat.log" 2>&1

# Syscall histogram via strace -c
strace -c -f -o "$OUT_DIR/bare/strace-summary.txt" "$BIN" --version >/dev/null 2>&1

# Privilege-gated rootless bpftrace (off-CPU sched_switch + TCP connect)
if command -v bpftrace >/dev/null 2>&1 && { [ "$(id -u)" -eq 0 ] || getcap "$(command -v bpftrace)" 2>/dev/null | grep -q cap_bpf; }; then
  timeout --preserve-status -s INT 5 bpftrace -e '
    tracepoint:sched:sched_switch { if (args->prev_state != 0) { @offcpu[args->prev_comm] = count(); } }
    kprobe:tcp_v4_connect { @tcp_connect[comm] = count(); }
  ' >"$OUT_DIR/bare/bpftrace.log" 2>&1 || true
fi

echo "━━━ Mutation Testing (cargo-mutants) ━━━"
if ! command -v cargo-mutants >/dev/null 2>&1; then
  echo "ERROR: cargo-mutants missing (install: cargo install cargo-mutants --version 27.1.0 --locked)" >&2
  exit 1
fi
MUTANTS_OUT="$OUT_DIR/bare/mutants"
CUR_BRANCH="$(git -C "$REPO_ROOT" rev-parse --abbrev-ref HEAD 2>/dev/null || echo main)"
if [ "$CUR_BRANCH" != "main" ] && git -C "$REPO_ROOT" rev-parse --verify origin/main >/dev/null 2>&1; then
  DIFF_FILE="$OUT_DIR/bare/mutants.diff"
  git -C "$REPO_ROOT" diff origin/main...HEAD >"$DIFF_FILE"
  if [ -s "$DIFF_FILE" ]; then
    cargo mutants --in-diff "$DIFF_FILE" --output "$MUTANTS_OUT"
  else
    echo "No diff vs origin/main; running configured cargo-mutants sweep."
    cargo mutants --output "$MUTANTS_OUT"
  fi
else
  cargo mutants --output "$MUTANTS_OUT"
fi
