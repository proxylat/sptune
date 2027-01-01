#!/usr/bin/env bash
# Verification gate for sptune:
#   [1] LAB-CHECK COMMANDS   - Standalone delegates to `lab-check --full "$@"`
#   [2] PER-PROJECT COMMANDS - Invoked with `--project-only` by `lab-check`
#   [3] PERF GATE            - Invoked with `--perf-only` by `lab-check`
set -euo pipefail

# Keep tests and iai instruction counts independent of the caller's terminal.
unset TERM_PROGRAM NO_COLOR WT_SESSION

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# ============================================================================
# [1] LAB-CHECK COMMANDS (general cross-repo checks)
# ============================================================================
RUN_MODE="standalone"
case "${1:-}" in
  --project-only) RUN_MODE="project"; shift ;;
  --perf-only) RUN_MODE="perf"; shift ;;
esac

if [ "$RUN_MODE" = "standalone" ] && command -v lab-check >/dev/null 2>&1; then
  exec lab-check --full "$@"
fi

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  C_DIM=$'\033[2m'; C_GREEN=$'\033[32m'
  C_YELLOW=$'\033[33m'; C_RED=$'\033[31m'; C_RESET=$'\033[0m'
else
  C_DIM=""; C_GREEN=""; C_YELLOW=""; C_RED=""; C_RESET=""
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
  echo "ERROR: required tool missing: $tool" >&2
  exit 1
}

LOG_DIR="${REPO_ROOT}/.git/verify-logs"
mkdir -p "$LOG_DIR"
trap 'rm -rf "$LOG_DIR"' EXIT

# ============================================================================
# [2] PER-PROJECT COMMANDS (sptune)
# ============================================================================
if [ "$RUN_MODE" != "perf" ]; then
  echo "  [1/2] Format, Clippy & Static..."
  (
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
  ) >"$LOG_DIR/fmt-clippy.log" 2>&1 &
  pid_fmt=$!

  (
    require_tool python3
    python3 -m unittest discover -s perf/tests -v
  ) >"$LOG_DIR/unittest.log" 2>&1 &
  pid_unittest=$!

  (
    require_tool ast-grep
    ast-grep scan && ast-grep test
  ) >"$LOG_DIR/ast-grep.log" 2>&1 &
  pid_astgrep=$!

  (
    require_tool semgrep
    semgrep --config r/rust \
      --exclude-rule rust.lang.security.temp-dir.temp-dir \
      --exclude-rule rust.lang.security.unsafe-usage.unsafe-usage \
      --exclude-rule rust.lang.security.current-exe.current-exe \
      --exclude-rule rust.lang.security.args.args \
      --exclude-rule rust.actix.command-injection.rust-actix-command-injection.rust-actix-command-injection \
      --exclude-rule rust.actix.path-traversal.tainted-path.tainted-path \
      --metrics off --disable-version-check --disable-nosem --error src/ crates/
  ) >"$LOG_DIR/semgrep.log" 2>&1 &
  pid_semgrep=$!

  (
    require_tool cargo-deny
    cargo deny --workspace --locked check
  ) >"$LOG_DIR/cargo-deny.log" 2>&1 &
  pid_deny=$!

  (
    require_tool ripwire
    ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact
  ) >"$LOG_DIR/ripwire.log" 2>&1 &
  pid_ripwire=$!

  set +e
  wait "$pid_fmt"; rc_fmt=$?
  wait "$pid_unittest"; rc_unittest=$?
  wait "$pid_astgrep"; rc_astgrep=$?
  wait "$pid_semgrep"; rc_semgrep=$?
  wait "$pid_deny"; rc_deny=$?
  wait "$pid_ripwire"; rc_ripwire=$?
  set -e

  report_subcheck "fmt-clippy" "$rc_fmt" "$LOG_DIR/fmt-clippy.log"
  report_subcheck "perf-unittest" "$rc_unittest" "$LOG_DIR/unittest.log"
  report_subcheck "ast-grep" "$rc_astgrep" "$LOG_DIR/ast-grep.log"
  report_subcheck "semgrep" "$rc_semgrep" "$LOG_DIR/semgrep.log"
  report_subcheck "cargo-deny" "$rc_deny" "$LOG_DIR/cargo-deny.log"
  report_subcheck "ripwire" "$rc_ripwire" "$LOG_DIR/ripwire.log"

  [ "$SUB_FAIL" -eq 0 ] || exit 1

  echo "  [2/2] Locked Test Suite & Bench Compile..."
  set +e
  RUSTFLAGS="-D warnings" cargo test --workspace --locked >"$LOG_DIR/tests.log" 2>&1
  rc_tests=$?
  cargo bench --no-run --locked >"$LOG_DIR/bench-build.log" 2>&1
  rc_bench=$?
  set -e
  report_subcheck "cargo-test" "$rc_tests" "$LOG_DIR/tests.log"
  report_subcheck "bench-build" "$rc_bench" "$LOG_DIR/bench-build.log"
  [ "$SUB_FAIL" -eq 0 ] || exit 1
  if [ "$RUN_MODE" = "project" ]; then
    printf '  %ssptune verify: %s passed · %s warn · %s failed%s\n' \
      "$C_DIM" "$SUB_PASS" "$SUB_WARN" "$SUB_FAIL" "$C_RESET"
    exit 0
  fi
fi

# ============================================================================
# [3] PERF GATE (invoked via `--perf-only`)
# ============================================================================
echo "  [Perf] Perf + Delta Gate..."
set +e
bash perf/run-perf.sh --mode ci >"$LOG_DIR/perf.log" 2>&1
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
