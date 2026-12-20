#!/usr/bin/env bash
# Deprecated: global ~/.config/git/hooks + lab-check already handle repository hooks.
set -euo pipefail

echo "WARN: perf/install-hooks.sh is deprecated. Global ~/.config/git/hooks and lab-check already handle git hooks; leaving core.hooksPath unchanged." >&2
exit 0
