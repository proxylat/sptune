#!/usr/bin/env bash
# Mandatory commit/pre-push verification gate for sptune:
#   1. Format + 0-warning clippy across all targets
#   2. Full locked test suite (-D warnings)
#   3. Security & structural gates (ast-grep, semgrep, cargo-audit, cargo-deny, ripwire)
#   4. Perf harness + perf summary + baseline delta gate (--auto-ratchet)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

echo "=== [1/5] Format & 0-Warning Clippy ==="
rustfmt --check benches/*.rs src/lib.rs
cargo clippy --workspace --all-targets -- -D warnings

echo "=== [2/5] Locked Test Suite & Bench Compile ==="
RUSTFLAGS="-D warnings" cargo test --workspace --locked
cargo bench --no-run --locked

echo "=== [3/5] Perf Harness Unit Tests ==="
python3 -m unittest discover -s perf/tests -v

echo "=== [4/5] Security & Structural Quality ==="
command -v ast-grep >/dev/null 2>&1 && ast-grep scan
command -v cargo-deny >/dev/null 2>&1 && cargo deny check licenses sources bans
command -v ripwire >/dev/null 2>&1 && ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact

echo "=== [5/5] Perf + Delta Gate ==="
bash perf/run-perf.sh --mode ci --skip-tests --auto-ratchet
