# Performance and security guide

Every report prints raw numbers (min, median, average, max, standard deviation, sample count, host info, and baseline delta) with no suppressed warnings.

## How checks run

1. Static checks run on every commit and pull request: Rust formatting, Clippy with warnings as errors, structural rules (`ast-grep`), Semgrep, license and advisory checks (`cargo-deny` and `osv-scanner`), and local code-structure delta checks (`ripwire`).
2. Functional tests run across Linux, Windows, and macOS, plus perf harness tests and audio spectral checks.
3. Benchmarks run in CI mode (`./perf/run-perf.sh --mode ci`): instruction counts, per-frame and per-tick heap allocations, quick timing benchmarks (rendering, cache reads, ticks, startup latency, input-to-frame response, Soloist WebSocket round-trip, HTTP keep-alive, and audio FFT), cold-start time, and stripped release binary size.
4. Summary output prints aligned tables to stdout and compares against the saved Linux baseline.

For hardware-level measurements on Linux, run `./perf/linux/capture-lab.sh`. It collects CPU cycles, IPC, cache and branch misses, flamegraphs, `massif` + `dhat` heap profiles (both always ON), syscall counts, optional eBPF traces, network timing probes, audio sink latency, and memory use compared against Spotify Desktop.

## Script map (`perf/`)

| Script | Purpose |
| --- | --- |
| `../verify.sh` | Unified repo gate sourcing `$LAB_GATE_LIB` (`--project-only`: fmt, clippy, static, cargo-audit, tests; `--perf-only`: `run-perf.sh --mode ci`; `--lab`: `capture-lab.sh` + `cargo-mutants`). |
| `run-perf.sh` | Release build, cold-start timing, loopback bytes, `alloc`, `iai`, Criterion benches, then `summarize.py` and `delta.py`. Auto-skips tests/static when tree is stamped. |
| `summarize.py` | Aggregates raw bench logs into `perf-summary.json`. |
| `delta.py` | Compares `perf-summary.json` against baseline JSON; auto-ratchets locally when faster with zero warnings on full runs. |
| `linux/capture-lab.sh` | Manual Linux lab collector (`perf stat`, `inferno` flamegraphs, `massif` + `dhat`, `strace`, `bpftrace`, probes, `cargo-mutants`). |
| `linux/{audio,net}-probe.sh`, `macos/audio-probe.sh`, `windows/audio-probe.ps1` | Live audio sink latency and Spotify API network probes. |
| `bench_perf.sh` | Standalone `/proc` RSS/PSS/CPU comparison vs Spotify Desktop. |

## CI and Linux lab thresholds

Shared CI runners vary on wall-clock time, so CI uses wider warning and failure bands. The Linux lab enforces tighter hardware limits.

| Metric | CI (`--mode ci`) | Linux lab (`--mode lab`) |
| --- | --- | --- |
| Build warnings, test failures, structural rule hits | `> 0` fail | `> 0` fail |
| Dependency advisories, static scan hits | `> base` fail | `> base` fail |
| Code structure delta (local only) | `> base` warn | `> base` warn |
| Instruction count | `> +1.2%` warn / `> +2.0%` fail | `> +1.2%` warn / `> +2.0%` fail |
| Per-frame and per-tick heap allocations | `> +3.0%` warn / `> +5.0%` fail | `> +2.0%` fail |
| Stripped release binary size | `>= 30 MiB` or `>= +10 MiB` warn | `>= 30 MiB` or `>= +10 MiB` warn |
| Benchmark median latency | `> +30%` and `>= 100 ns` warn / `> +75%` and `>= 500 ns` fail | `> +10%` fail |
| Cold start time | `> +35%` and `>= 3 ms` warn / `> +100%` and `>= 10 ms` fail | `> +10%` fail |
| CPU cycles | `> +30%` warn / `> +55%` fail | `> +15%` fail |
| Private and working-set memory | `> +25%` and `>= 10 MB` warn / `> +75%` and `>= 30 MB` fail | `> +10%` fail |
| CPU usage | `> +30%` and `>= 3%` warn / `> +100%` and `>= 10%` fail | `> +15%` fail |
| Network wire and TCP bytes | `> +3%`/`+5%` warn / `> +10%`/`+25%` fail | `> +2%` / `> +10%` fail |
| Audio and network latency | `> +30%` warn | `> +30%` warn |

Extra workflows run license/advisory checks (`cargo-deny`) and undefined-behavior checks (`miri`) plus mutation testing (`cargo-mutants` with `nextest`).

## Linux hardware counter setup

Linux blocks hardware CPU counters and rootless `bpftrace` by default. Unlock both for a lab session:

```bash
sudo sysctl kernel.perf_event_paranoid=1 kernel.kptr_restrict=0
sudo setcap cap_bpf,cap_perfmon,cap_sys_resource=ep /usr/bin/bpftrace
```

## Commands

```bash
# Local verify (exact push pipeline minus perf; perf runs via lab-check --perf-only or --full --with-perf)
./verify.sh
lab-check --perf-only                          # run policy + perf + auto-ratchet delta gate

# Benchmark harness (CI or lab mode)
./perf/run-perf.sh --mode ci
./perf/run-perf.sh --mode ci --adopt
./perf/run-perf.sh --mode lab

# Linux lab run (includes massif + dhat heap profiles automatically)
./perf/linux/capture-lab.sh

# Live network and audio probes
./perf/linux/net-probe.sh
./perf/linux/audio-probe.sh
pwsh -File perf/windows/audio-probe.ps1
./perf/macos/audio-probe.sh

# Memory and CPU comparison vs Spotify Desktop
./perf/bench_perf.sh 60

# Perf harness unit tests
python3 -m unittest discover -s perf/tests -v
```
