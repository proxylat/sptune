#!/usr/bin/env bash
# Mandatory pre-push verification gate for sptune:
#   1. Parallel: Format + 0-warning clippy || Perf unit tests, ast-grep, semgrep, cargo-deny, ripwire, ruff+bandit
#   2. Full locked test suite (-D warnings) + bench compile
#   3. Perf harness + perf summary + baseline delta gate (--skip-static --auto-ratchet)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

ALLOW_PARTIAL="${SPTUNE_ALLOW_PARTIAL:-0}"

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

echo "=== [1/3] Parallel Format/Clippy & Security/Static ==="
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
    ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact || true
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
wait "$pid_ripwire"; rc_ripwire=$?
wait "$pid_py"; rc_py=$?
set -e

echo "--- Format & 0-Warning Clippy ---"
cat "$LOG_DIR/fmt-clippy.log"
echo "--- Perf Unit Tests ---"
cat "$LOG_DIR/unittest.log"
echo "--- ast-grep ---"
cat "$LOG_DIR/ast-grep.log"
echo "--- semgrep ---"
cat "$LOG_DIR/semgrep.log"
echo "--- cargo-deny ---"
cat "$LOG_DIR/cargo-deny.log"
echo "--- ripwire ---"
cat "$LOG_DIR/ripwire.log"
echo "--- Python Lint (ruff & bandit) ---"
cat "$LOG_DIR/py-lint.log"

for rc in "$rc_fmt" "$rc_unittest" "$rc_astgrep" "$rc_semgrep" "$rc_deny" "$rc_ripwire" "$rc_py"; do
  [ "$rc" -eq 0 ] || exit 1
done

echo "=== [2/3] Locked Test Suite & Bench Compile ==="
RUSTFLAGS="-D warnings" cargo test --workspace --locked
cargo bench --no-run --locked

echo "=== [3/3] Perf + Delta Gate ==="
bash perf/run-perf.sh --mode ci --skip-tests --skip-static --auto-ratchet
