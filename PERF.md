# PERF.md — Performance, Latency, Audio & Security Engineering Guide

> **Core Rule — Objectivity & No Foul Play:** Every report prints raw measured numbers (`Min`, `Med`, `Avg`, `Max`, `StdDev`, sample count, host/OS metadata, and baseline delta) with zero cherry-picking, zero suppressed warnings, and zero unverified claims.

Written in Rust, using `iai-callgrind` (Valgrind), `criterion`, custom `GlobalAlloc` counting, `perf`, `inferno` SVG flamegraphs, `valgrind` (`massif`/`dhat`), `strace`, `bpftrace`, `cargo-audit`, `cargo-deny`, `semgrep`, `ast-grep`, and `ripwire`.

---

## 1. Two-Tier Pipeline Architecture

```text
                       EVERY COMMIT / PR (CI + Local Gate)
┌───────────────────────────────────────────────────────────────────────────────────┐
│  1. BUILD & SECURITY/STATIC GATE (0 warnings, 0 regressions)                      │
│     • rustfmt --check benches/*.rs src/lib.rs                                     │
│     • cargo clippy --workspace --all-targets -- -D warnings                       │
│     • ast-grep scan (sgconfig.yml + rules/)                                       │
│     • semgrep --config r/rust src/ crates/                                        │
│     • cargo audit --json + cargo deny check (licenses, sources, bans)             │
│     • ripwire . --quality-delta --scope="src/**,crates/**" --legend=compact       │
├───────────────────────────────────────────────────────────────────────────────────┤
│  2. FUNCTIONAL + CROSS-OS + HARNESS TESTS                                         │
│     • RUSTFLAGS="-D warnings" cargo test --workspace --locked (Linux/Win/macOS)   │
│     • python3 -m unittest discover -s perf/tests -v                               │
│     • Audio spectral quality invariants (benches/audio.rs)                        │
├───────────────────────────────────────────────────────────────────────────────────┤
│  3. DETERMINISTIC & WALL-CLOCK BENCHMARKS (perf/run-perf.sh --mode ci)            │
│     • CI caches target/ (Swatinem/rust-cache@v2) and iai-callgrind-runner         │
│     • iai-callgrind (benches/iai.rs -> Ir <= +2% deterministic gate)              │
│     • GlobalAlloc counter (benches/alloc.rs -> exact per-frame/tick allocs)       │
│     • Criterion (--quick in CI): render, cache, tick, config, latency (TTFD +     │
│       input-to-frame), network (Soloist WS RTT + HTTP keep-alive), audio (FFT)    │
│     • Built-in cold-start timing loop + stripped release binary size              │
├───────────────────────────────────────────────────────────────────────────────────┤
│  4. OBJECTIVE SUMMARY & DELTA GATE (perf/summarize.py -> perf/delta.py)           │
│     • Aligned ASCII tables -> stdout + SUMMARY.md + $GITHUB_STEP_SUMMARY     │
│     • perf-summary.json compared vs perf/baselines/linux.json (--auto-ratchet)    │
└───────────────────────────────────────────────────────────────────────────────────┘
                                        │
                                        ▼
                      DEDICATED LINUX LAB (perf/linux/capture-lab.sh)
┌───────────────────────────────────────────────────────────────────────────────────┐
│  • sysctl kernel.perf_event_paranoid=1 -> perf stat (cycles, IPC, cache, branch)  │
│  • Full Criterion (render, cache, tick, config, latency, network, audio)          │
│  • Native perf + inferno SVG flamegraphs + inferno-diff-folded                    │
│  • valgrind --tool=massif (+ ms_print) & optional --tool=dhat                     │
│  • strace -c syscall histogram + optional rootless bpftrace (sched_switch + TCP)  │
│  • Live probes: net-probe.sh (curl -w DNS/TCP/TLS/TTFB + ss -ti),                 │
│    audio-probe (Linux pw-top/pactl, Windows WASAPI, macOS CoreAudio),             │
│    perf/bench_perf.sh (/proc PSS/RSS/CPU% vs Spotify Desktop -> bench.md)         │
└───────────────────────────────────────────────────────────────────────────────────┘
```

### CI vs Lab Gate Thresholds (`perf/delta.py`)

| Metric Class | CI (`--mode ci`) | Linux Lab (`--mode lab`) |
| --- | --- | --- |
| Build warnings, test failures, `ast-grep` findings, audio invariants | `0` (strict) | `0` (strict) |
| `cargo audit` CVEs, `semgrep` findings, `ripwire` gating | `no_increase` | `no_increase` |
| `iai-callgrind` instruction count (`Ir`) | `> +2%` | `> +2%` |
| Per-frame / per-tick heap `alloc_count` & `alloc_bytes` | `> +5%` | `> +2%` |
| Stripped release binary size (bytes) | `> +5%` | `> +2%` |
| Loopback WS / HTTP / TTFD / Audio FFT / Criterion median latency | `> +35%` | `> +10%` |
| PMU `cycles` (Lab only) | `n/a` | `> +15%` |

---

## 2. Linux Hardware PMU & Rootless eBPF Setup

By default, Linux sets `perf_event_paranoid = 2` (blocks HW `cycles`, `instructions`, `cache-misses`) and restricts `bpftrace` to root. Unlock both for a lab session:

```bash
sudo sysctl kernel.perf_event_paranoid=1 kernel.kptr_restrict=0
sudo setcap cap_bpf,cap_perfmon,cap_sys_resource=ep /usr/bin/bpftrace
```

---

## 3. Quick Commands & Manual Cheat-Sheet

```bash
# Full local CI-parity pre-push gate (fmt + clippy + tests + bench compile + perf tests + security + delta)
./perf/verify-commit.sh

# Install optional git pre-push hook
./perf/install-hooks.sh

# Perf harness (CI mode or full Lab mode)
./perf/run-perf.sh --mode ci
./perf/run-perf.sh --mode ci --adopt
./perf/run-perf.sh --mode lab

# Linux Bare-Metal Lab (PMU perf stat + inferno SVG flamegraph + massif + strace + bpftrace)
./perf/linux/capture-lab.sh
./perf/linux/capture-lab.sh --with-dhat

# Live network floor (DNS/TCP/TLS/TTFB + kernel TCP RTT)
./perf/linux/net-probe.sh

# Cross-OS audio sink latency & quality probes
./perf/linux/audio-probe.sh
pwsh -File perf/windows/audio-probe.ps1
./perf/macos/audio-probe.sh

# Live /proc CPU & memory benchmark vs Spotify Desktop
./perf/bench_perf.sh 60

# Perf pipeline unit tests
python3 -m unittest discover -s perf/tests -v
```
