#!/usr/bin/env bash
# Mandatory pre-push verification gate for sptune:
#   1. Parallel: Format + 0-warning clippy || Perf unit tests, ast-grep, semgrep, zizmor, pinact, cargo-deny, ripwire, ruff+bandit
#   2. Full locked test suite (-D warnings) + bench compile
#   3. Perf harness + perf summary + baseline delta gate (--skip-static --auto-ratchet)
set -euo pipefail

# Keep tests and iai instruction counts independent of the caller's terminal.
unset TERM_PROGRAM NO_COLOR WT_SESSION

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

ALLOW_PARTIAL="${SPTUNE_ALLOW_PARTIAL:-0}"
VERBOSE="${LAB_VERBOSE:-0}"

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  C_BOLD=$'\033[1m'; C_DIM=$'\033[2m'; C_GREEN=$'\033[32m'
  C_YELLOW=$'\033[33m'; C_RED=$'\033[31m'; C_RESET=$'\033[0m'
else
  C_BOLD=""; C_DIM=""; C_GREEN=""; C_YELLOW=""; C_RED=""; C_RESET=""
fi

SUB_PASS=0 SUB_WARN=0 SUB_FAIL=0

report_subcheck() {
  local name="$1" rc="$2" log_file="$3"
  if [ "$rc" -ne 0 ]; then
    SUB_FAIL=$((SUB_FAIL + 1))
    printf '%s  [FAIL] %s (exit %s)%s\n' "$C_RED" "$name" "$rc" "$C_RESET"
    if [ -s "$log_file" ]; then cat "$log_file"; fi
    return 0
  fi
  if [ -s "$log_file" ] && grep -qE '(^|[[:space:]])(WARN:|WARN[[:space:]]|warning\[)' "$log_file" 2>/dev/null; then
    SUB_WARN=$((SUB_WARN + 1))
    printf '%s  [WARN] %s%s\n' "$C_YELLOW" "$name" "$C_RESET"
    cat "$log_file"
    return 0
  fi
  SUB_PASS=$((SUB_PASS + 1))
  if [ "$VERBOSE" = "1" ]; then
    printf '%s  [PASS] %s%s\n' "$C_GREEN" "$name" "$C_RESET"
    if [ -s "$log_file" ]; then cat "$log_file"; fi
  fi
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
  if require_tool zizmor; then
    zizmor --no-progress --persona=pedantic --min-severity=medium --min-confidence=medium --strict-collection .
  fi
) >"$LOG_DIR/zizmor.log" 2>&1 &
pid_zizmor=$!

(
  if require_tool pinact; then
    pinact run --fix=false --verify-comment
  fi
) >"$LOG_DIR/pinact.log" 2>&1 &
pid_pinact=$!

(
  if require_tool ripwire; then
    ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact
  fi
) >"$LOG_DIR/ripwire.log" 2>&1 &
pid_ripwire=$!

(
  if require_tool ruff; then
    ruff check perf/*.py
  fi
  if require_tool bandit; then
    bandit -q -ll perf/*.py
  fi
) >"$LOG_DIR/py-lint.log" 2>&1 &
pid_py=$!

set +e
wait "$pid_fmt"; rc_fmt=$?
wait "$pid_unittest"; rc_unittest=$?
wait "$pid_astgrep"; rc_astgrep=$?
wait "$pid_semgrep"; rc_semgrep=$?
wait "$pid_deny"; rc_deny=$?
wait "$pid_zizmor"; rc_zizmor=$?
wait "$pid_pinact"; rc_pinact=$?
wait "$pid_ripwire"; rc_ripwire=$?
wait "$pid_py"; rc_py=$?
set -e

report_subcheck "fmt-clippy" "$rc_fmt" "$LOG_DIR/fmt-clippy.log"
report_subcheck "perf-unittest" "$rc_unittest" "$LOG_DIR/unittest.log"
report_subcheck "ast-grep" "$rc_astgrep" "$LOG_DIR/ast-grep.log"
report_subcheck "semgrep" "$rc_semgrep" "$LOG_DIR/semgrep.log"
report_subcheck "cargo-deny" "$rc_deny" "$LOG_DIR/cargo-deny.log"
report_subcheck "zizmor" "$rc_zizmor" "$LOG_DIR/zizmor.log"
report_subcheck "pinact" "$rc_pinact" "$LOG_DIR/pinact.log"
report_subcheck "ripwire" "$rc_ripwire" "$LOG_DIR/ripwire.log"
report_subcheck "py-lint" "$rc_py" "$LOG_DIR/py-lint.log"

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
  printf '%s  [FAIL] perf-delta (exit %s)%s\n' "$C_RED" "$rc_perf" "$C_RESET"
  cat "$LOG_DIR/perf.log"
  exit 1
elif grep -qE '(^|[[:space:]])WARN\b' "$LOG_DIR/perf.log" 2>/dev/null; then
  SUB_WARN=$((SUB_WARN + 1))
  printf '%s  [WARN] perf-delta%s\n' "$C_YELLOW" "$C_RESET"
  sed -n '/Performance & Quality Delta/,$p' "$LOG_DIR/perf.log"
else
  SUB_PASS=$((SUB_PASS + 1))
  if [ "$VERBOSE" = "1" ]; then
    printf '%s  [PASS] perf-delta%s\n' "$C_GREEN" "$C_RESET"
    cat "$LOG_DIR/perf.log"
  fi
fi

printf '  %ssptune verify: %s passed · %s warn · %s failed%s\n' \
  "$C_DIM" "$SUB_PASS" "$SUB_WARN" "$SUB_FAIL" "$C_RESET"
