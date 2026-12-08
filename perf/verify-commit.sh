#!/usr/bin/env bash
# Mandatory commit/pre-push verification gate for sptune:
#   1. Format + 0-warning clippy across all targets
#   2. Full locked test suite (-D warnings)
#   3. Security & structural gates (ast-grep, semgrep, cargo-audit, cargo-deny, ripwire)
#   4. Perf harness + perf summary + baseline delta gate (--auto-ratchet)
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

echo "=== [1/5] Format & 0-Warning Clippy ==="
rustfmt --check benches/*.rs src/lib.rs
cargo clippy --workspace --all-targets -- -D warnings

echo "=== [2/5] Locked Test Suite & Bench Compile ==="
RUSTFLAGS="-D warnings" cargo test --workspace --locked
cargo bench --no-run --locked

echo "=== [3/5] Perf Harness Unit Tests ==="
if require_tool python3; then
  python3 -m unittest discover -s perf/tests -v
fi

echo "=== [4/5] Security & Structural Quality ==="
if require_tool ast-grep; then
  ast-grep scan
fi
if require_tool semgrep; then
  semgrep --config r/rust \
    --exclude-rule rust.lang.security.temp-dir.temp-dir \
    --exclude-rule rust.lang.security.unsafe-usage.unsafe-usage \
    --exclude-rule rust.lang.security.current-exe.current-exe \
    --exclude-rule rust.lang.security.args.args \
    --exclude-rule rust.actix.command-injection.rust-actix-command-injection.rust-actix-command-injection \
    --exclude-rule rust.actix.path-traversal.tainted-path.tainted-path \
    --metrics off --error src/ crates/
fi
if require_tool cargo-audit; then
  cargo audit
fi
if require_tool cargo-deny; then
  cargo deny check
fi
if require_tool ripwire; then
  ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact
fi

echo "=== [5/5] Perf + Delta Gate ==="
bash perf/run-perf.sh --mode ci --skip-tests --auto-ratchet
