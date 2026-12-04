#!/usr/bin/env bash
# Install optional git pre-push hook calling perf/verify-commit.sh.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
HOOK="$REPO_ROOT/.git/hooks/pre-push"

cat >"$HOOK" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
exec bash "$(git rev-parse --show-toplevel)/perf/verify-commit.sh"
EOF
chmod +x "$HOOK"
echo "Installed pre-push hook -> $HOOK"
