#!/usr/bin/env bash
# Linux audio sink latency & quality probe (PipeWire pw-top / PulseAudio pactl).
# Outputs JSON to stdout: backend, sample_rate_hz, format, latency_ms, xruns.
set -euo pipefail

python3 - <<'PY'
import json, re, shutil, subprocess

out = {"os": "linux", "backend": "unknown"}

if shutil.which("pactl"):
    out["backend"] = "pulseaudio/pipewire-pulse"
    p = subprocess.run(["pactl", "list", "sinks"], capture_output=True, text=True)
    if p.returncode == 0:
        txt = p.stdout
        m_spec = re.search(r"Sample Specification:\s*(\S+)\s+(\d+)ch\s+(\d+)Hz", txt)
        if m_spec:
            out["format"] = m_spec.group(1)
            out["channels"] = int(m_spec.group(2))
            out["sample_rate_hz"] = int(m_spec.group(3))
        m_lat = re.search(r"Latency:\s*(\d+)\s*usec,\s*configured\s*(\d+)\s*usec", txt)
        if m_lat:
            out["latency_ms"] = round(int(m_lat.group(1)) / 1000.0, 2)
            out["configured_latency_ms"] = round(int(m_lat.group(2)) / 1000.0, 2)

if shutil.which("pw-top"):
    p = subprocess.run(["pw-top", "-b", "-n", "2"], capture_output=True, text=True)
    if p.returncode == 0:
        xruns = 0
        for line in p.stdout.splitlines():
            if "spotify" in line.lower() or "soloist" in line.lower():
                parts = line.split()
                if len(parts) >= 8 and parts[7].isdigit():
                    xruns += int(parts[7])
        out["pipewire_xruns"] = xruns

print(json.dumps(out, indent=2))
PY
