#!/usr/bin/env bash
# Mandatory pre-push verification gate for sptune:
#   Standalone: delegates to `lab-check --full --all` (runs global secrets/zizmor/pinact/policy + this script)
#   1. Parallel: Format + 0-warning clippy || Perf unit tests, ast-grep, semgrep, cargo-deny, ripwire, ruff+bandit
#   2. Full locked test suite (-D warnings) + bench compile
#   3. Perf harness + perf summary + baseline delta gate (--skip-static --auto-ratchet)
set -euo pipefail

# Keep tests and iai instruction counts independent of the caller's terminal.
unset TERM_PROGRAM NO_COLOR WT_SESSION

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

if [ "${LAB_CHECK_ACTIVE:-0}" != "1" ] && command -v lab-check >/dev/null 2>&1; then
  exec lab-check --full --all
fi

ALLOW_PARTIAL="${SPTUNE_ALLOW_PARTIAL:-0}"

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  C_BOLD=$'\033[1m'; C_DIM=$'\033[2m'; C_GREEN=$'\033[32m'
  C_YELLOW=$'\033[33m'; C_RED=$'\033[31m'; C_RESET=$'\033[0m'
else
  C_BOLD=""; C_DIM=""; C_GREEN=""; C_YELLOW=""; C_RED=""; C_RESET=""
fi

SUB_PASS=0 SUB_WARN=0 SUB_FAIL=0

print_subbox() {
  local color="$1" badge="$2" name="$3" meta="$4" log_file="$5" empty_msg="$6"
  printf '\n%s┌─ [%s] %s%s ────────────────────────────────────────%s\n' \
    "$color" "$badge" "$name" "$meta" "$C_RESET"
  if [ -n "$log_file" ] && [ -s "$log_file" ]; then
    sed "s/^/${color}│${C_RESET} /" "$log_file"
  else
    printf '%s│%s %s\n' "$color" "$C_RESET" "$empty_msg"
  fi
  printf '%s└────────────────────────────────────────────────────────────%s\n' "$color" "$C_RESET"
}

report_subcheck() {
  local name="$1" rc="$2" log_file="$3"
  if [ "$rc" -ne 0 ]; then
    SUB_FAIL=$((SUB_FAIL + 1))
    print_subbox "$C_RED" "FAIL" "$name" " (exit ${rc})" "$log_file" "(no output — exit ${rc})"
    return 0
  fi
  if [ -s "$log_file" ] && grep -qE '(^|[[:space:]])(WARN:|WARN[[:space:]]|warning\[)' "$log_file" 2>/dev/null; then
    SUB_WARN=$((SUB_WARN + 1))
    print_subbox "$C_YELLOW" "WARN" "$name" "" "$log_file" "(warning — exit 0)"
    return 0
  fi
  SUB_PASS=$((SUB_PASS + 1))
  print_subbox "$C_GREEN" "PASS" "$name" "" "$log_file" "(clean — 0 findings, exit 0)"
}

require_tool() {
  local tool="$1"
  if command -v "$tool" >/dev/null 2>&1; then
    return 0
  fi
  if [ "$ALLOW_PARTIAL" = "1" ]; then
    echo "WARN: required tool missing: $tool; skipping (SPTUNE_ALLOW_PARTIAL=1)" >&2
    return 1
  fi
  echo "ERROR: required tool missing: $tool (set SPTUNE_ALLOW_PARTIAL=1 to bypass)" >&2
  exit 1
}

LOG_DIR="${REPO_ROOT}/.git/verify-logs"
mkdir -p "$LOG_DIR"
trap 'rm -rf "$LOG_DIR"' EXIT

echo "  [1/3] Format, Clippy & Static..."
(
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
) >"$LOG_DIR/fmt-clippy.log" 2>&1 &
pid_fmt=$!

(
  if require_tool python3; then
    python3 -m unittest discover -s perf/tests -v
  fi
) >"$LOG_DIR/unittest.log" 2>&1 &
pid_unittest=$!

(
  if require_tool ast-grep; then
    ast-grep scan && ast-grep test
  fi
) >"$LOG_DIR/ast-grep.log" 2>&1 &
pid_astgrep=$!

(
  if require_tool semgrep; then
    semgrep --config r/rust \
      --exclude-rule rust.lang.security.temp-dir.temp-dir \
      --exclude-rule rust.lang.security.unsafe-usage.unsafe-usage \
      --exclude-rule rust.lang.security.current-exe.current-exe \
      --exclude-rule rust.lang.security.args.args \
      --exclude-rule rust.actix.command-injection.rust-actix-command-injection.rust-actix-command-injection \
      --exclude-rule rust.actix.path-traversal.tainted-path.tainted-path \
      --metrics off --disable-version-check --disable-nosem --error src/ crates/
  fi
) >"$LOG_DIR/semgrep.log" 2>&1 &
pid_semgrep=$!

(
  if require_tool cargo-deny; then
    cargo deny --workspace --locked check
  fi
) >"$LOG_DIR/cargo-deny.log" 2>&1 &
pid_deny=$!

(
  if require_tool ripwire; then
    ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact
  fi
) >"$LOG_DIR/ripwire.log" 2>&1 &
pid_ripwire=$!

pid_py=""
if [ "${LAB_CHECK_ACTIVE:-0}" != "1" ]; then
  (
    if require_tool ruff; then
      ruff check perf/
    fi
    if require_tool bandit; then
      bandit -q -ll -r perf/ -x perf/tests
    fi
  ) >"$LOG_DIR/py-lint.log" 2>&1 &
  pid_py=$!
fi

set +e
wait "$pid_fmt"; rc_fmt=$?
wait "$pid_unittest"; rc_unittest=$?
wait "$pid_astgrep"; rc_astgrep=$?
wait "$pid_semgrep"; rc_semgrep=$?
wait "$pid_deny"; rc_deny=$?
wait "$pid_ripwire"; rc_ripwire=$?
if [ -n "$pid_py" ]; then
  wait "$pid_py"; rc_py=$?
fi
set -e

report_subcheck "fmt-clippy" "$rc_fmt" "$LOG_DIR/fmt-clippy.log"
report_subcheck "perf-unittest" "$rc_unittest" "$LOG_DIR/unittest.log"
report_subcheck "ast-grep" "$rc_astgrep" "$LOG_DIR/ast-grep.log"
report_subcheck "semgrep" "$rc_semgrep" "$LOG_DIR/semgrep.log"
report_subcheck "cargo-deny" "$rc_deny" "$LOG_DIR/cargo-deny.log"
report_subcheck "ripwire" "$rc_ripwire" "$LOG_DIR/ripwire.log"
if [ -n "$pid_py" ]; then
  report_subcheck "py-lint" "$rc_py" "$LOG_DIR/py-lint.log"
fi

[ "$SUB_FAIL" -eq 0 ] || exit 1

echo "  [2/3] Locked Test Suite & Bench Compile..."
set +e
RUSTFLAGS="-D warnings" cargo test --workspace --locked >"$LOG_DIR/tests.log" 2>&1
rc_tests=$?
cargo bench --no-run --locked >"$LOG_DIR/bench-build.log" 2>&1
rc_bench=$?
set -e
report_subcheck "cargo-test" "$rc_tests" "$LOG_DIR/tests.log"
report_subcheck "bench-build" "$rc_bench" "$LOG_DIR/bench-build.log"
[ "$SUB_FAIL" -eq 0 ] || exit 1

echo "  [3/3] Perf + Delta Gate..."
set +e
bash perf/run-perf.sh --mode ci --skip-tests --skip-static --auto-ratchet >"$LOG_DIR/perf.log" 2>&1
rc_perf=$?
set -e
if [ "$rc_perf" -ne 0 ]; then
  SUB_FAIL=$((SUB_FAIL + 1))
  print_subbox "$C_RED" "FAIL" "perf-delta" " (exit ${rc_perf})" "$LOG_DIR/perf.log" "(no output — exit ${rc_perf})"
  exit 1
elif grep -qE '(^|[[:space:]])WARN\b' "$LOG_DIR/perf.log" 2>/dev/null; then
  SUB_WARN=$((SUB_WARN + 1))
  print_subbox "$C_YELLOW" "WARN" "perf-delta" "" "$LOG_DIR/perf.log" "(warning — exit 0)"
else
  SUB_PASS=$((SUB_PASS + 1))
  print_subbox "$C_GREEN" "PASS" "perf-delta" "" "$LOG_DIR/perf.log" "(clean — exit 0)"
fi

printf '  %ssptune verify: %s passed · %s warn · %s failed%s\n' \
  "$C_DIM" "$SUB_PASS" "$SUB_WARN" "$SUB_FAIL" "$C_RESET"
