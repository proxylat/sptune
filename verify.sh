#!/usr/bin/env bash
# Unified verification gate for sptune.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$REPO_ROOT"

if [ -z "${LAB_GATE_LIB:-}" ] || [ ! -f "$LAB_GATE_LIB" ]; then
  echo "ERROR: set LAB_GATE_LIB to the path of your gate helper library" >&2
  exit 1
fi
# shellcheck source=/dev/null
source "$LAB_GATE_LIB"

export REPO_SEMGREP_COVERED="src crates"

repo_fast() {
  if [ "${CHG_WEB_DOCS:-0}" -eq 1 ] && [ "${CHG_CODE:-0}" -eq 0 ] && [ "${CHG_DEPS:-0}" -eq 0 ] && [ "${CHG_PERF:-0}" -eq 0 ]; then
    for js in docs/*.js docs/*/*.js docs/*/*.mjs; do
      [ -f "$js" ] && node --check "$js"
    done
    return 0
  fi
  if [ "${CHG_RULES:-0}" -eq 1 ] && [ "${CHG_CODE:-0}" -eq 0 ] && [ "${CHG_DEPS:-0}" -eq 0 ] && [ "${CHG_PERF:-0}" -eq 0 ]; then
    gate_require_tool ast-grep
    ast-grep scan && ast-grep test
    return 0
  fi
  if [ "${CHG_PY:-0}" -eq 1 ] && [ "${CHG_CODE:-0}" -eq 0 ] && [ "${CHG_DEPS:-0}" -eq 0 ]; then
    command -v ruff >/dev/null 2>&1 && ruff check perf/
    command -v bandit >/dev/null 2>&1 && bandit -q -ll -r perf/ -x perf/tests
    python3 -m unittest discover -s perf/tests -v
    return 0
  fi
  env -u TERM_PROGRAM -u NO_COLOR -u WT_SESSION cargo fmt --all -- --check
  env -u TERM_PROGRAM -u NO_COLOR -u WT_SESSION cargo clippy --workspace --all-targets --locked -- -D warnings
  env -u TERM_PROGRAM -u NO_COLOR -u WT_SESSION cargo test -p sptune-core --lib --locked
}

repo_project() {
  gate_sub_reset "${REPO_ROOT}/.git/verify-logs"

  _run_fmt_clippy() {
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
  }
  _run_astgrep() {
    gate_require_tool ast-grep
    ast-grep scan && ast-grep test
  }
  _run_semgrep() {
    gate_require_tool semgrep
    semgrep --config r/rust \
      --exclude-rule rust.lang.security.temp-dir.temp-dir \
      --exclude-rule rust.lang.security.unsafe-usage.unsafe-usage \
      --exclude-rule rust.lang.security.current-exe.current-exe \
      --exclude-rule rust.lang.security.args.args \
      --exclude-rule rust.actix.command-injection.rust-actix-command-injection.rust-actix-command-injection \
      --exclude-rule rust.actix.path-traversal.tainted-path.tainted-path \
      --metrics off --disable-version-check --disable-nosem --error src/ crates/
  }
  _run_deny() {
    gate_require_tool cargo-deny
    cargo deny --workspace --locked check
  }
  _run_audit() {
    gate_require_tool cargo-audit
    cargo audit --no-fetch
  }
  _run_ripwire() {
    gate_require_tool ripwire
    ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact
  }
  _run_web_docs() {
    [ -f docs/app.js ] && command -v node >/dev/null 2>&1 || return 0
    node --check docs/app.js
  }

  gate_sub_bg "fmt-clippy" _run_fmt_clippy
  gate_sub_bg "perf-unittest" python3 -m unittest discover -s perf/tests -v
  gate_sub_bg "ast-grep" _run_astgrep
  gate_sub_bg "semgrep" _run_semgrep
  gate_sub_bg "cargo-deny" _run_deny
  gate_sub_bg "cargo-audit" _run_audit
  gate_sub_bg "ripwire" _run_ripwire
  gate_sub_bg "web-docs" _run_web_docs
  gate_sub_wait_all
  [ "$GATE_SUB_FAIL" -eq 0 ] || { gate_sub_finish "sptune verify"; return 1; }

  gate_sub_run "cargo-test" env -u TERM_PROGRAM -u NO_COLOR -u WT_SESSION RUSTFLAGS="-D warnings" cargo test --workspace --locked
  gate_sub_run "bench-build" env -u TERM_PROGRAM -u NO_COLOR -u WT_SESSION cargo bench --no-run --locked
  gate_sub_finish "sptune verify"
}

repo_perf() {
  bash perf/run-perf.sh --mode ci
}

repo_lab() {
  bash perf/linux/capture-lab.sh "$@"
}

gate_dispatch "$@"
