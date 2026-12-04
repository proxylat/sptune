#!/usr/bin/env bash
# Lightweight macOS CoreAudio output device probe (built-in system_profiler).
set -euo pipefail
if command -v system_profiler >/dev/null 2>&1; then
  system_profiler SPAudioDataType -json
else
  echo '{"os":"macos","backend":"coreaudio","note":"run on macOS"}'
fi
