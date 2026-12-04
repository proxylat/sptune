#!/usr/bin/env bash
# Live Spotify API network floor + kernel TCP RTT probe (Linux).
# Outputs JSON to stdout: DNS, TCP connect, TLS handshake, TTFB, Total (ms), and ss -ti RTT.
set -euo pipefail

URL="${1:-https://api.spotify.com/v1/}"
RUNS="${2:-5}"

python3 - "$URL" "$RUNS" <<'PY'
import json, re, statistics, subprocess, sys

url, runs = sys.argv[1], int(sys.argv[2])
fmt = '{"dns":%{time_namelookup},"tcp":%{time_connect},"tls":%{time_appconnect},"ttfb":%{time_starttransfer},"total":%{time_total},"http":"%{http_version}","code":%{http_code}}'

samples = []
for _ in range(runs):
    p = subprocess.run(
        ["curl", "-sS", "-o", "/dev/null", "-w", fmt, "--max-time", "5", url],
        capture_output=True, text=True
    )
    if p.returncode == 0 and p.stdout.strip():
        try:
            d = json.loads(p.stdout.strip())
            samples.append({k: round(float(d[k]) * 1000.0, 2) for k in ("dns", "tcp", "tls", "ttfb", "total")})
        except (ValueError, KeyError):
            pass

summary = {"url": url, "runs": len(samples)}
if samples:
    for k in ("dns", "tcp", "tls", "ttfb", "total"):
        vals = [s[k] for s in samples]
        summary[f"{k}_med_ms"] = round(statistics.median(vals), 2)
        summary[f"{k}_min_ms"] = round(min(vals), 2)
        summary[f"{k}_max_ms"] = round(max(vals), 2)

# Kernel TCP RTT via ss -ti (if sptune/soloist sockets are active)
rtts = []
p_ss = subprocess.run(["ss", "-ti", "state", "established"], capture_output=True, text=True)
if p_ss.returncode == 0:
    for m in re.finditer(r"rtt:([0-9.]+)/([0-9.]+)", p_ss.stdout):
        rtts.append(float(m.group(1)))
if rtts:
    summary["kernel_tcp_rtt_med_ms"] = round(statistics.median(rtts), 2)

print(json.dumps(summary, indent=2))
PY
