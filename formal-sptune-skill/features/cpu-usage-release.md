# cpu-usage-release

Measure steady-state `%CPU` and RSS of `target/release/sptune` across idle and
active states.

## Steps

1. Build release binary: `cargo build --release --locked`.
2. Launch `HOME="$VHOME" "$BIN" --mock` (or live session) in tmux. Capture PID:
   `PID="$(pgrep -fn "$BIN")"`
3. Sample 10s per state:
   ```bash
   pidstat -p "$PID" 1 10 2>/dev/null || \
     for _ in $(seq 10); do ps -p "$PID" -o %cpu,rss,vsz,etime --no-headers; sleep 1; done
   ```
   - **Unfocused idle** (send terminal `FocusLost` / switch tmux focus away)
   - **Focused idle** (paused, no key input)
   - **Focused playing** (live track playing, Music View visualizer on/off)
4. Save samples to `$VROOT/cpu-release.log`.

## Pass Criteria

- Unfocused idle averages near `0.0%` CPU (ticks and visualizer suspended).
- Focused paused idle stays near `0.0%` CPU (zero redundant redraws).
- Playing state RSS and `%CPU` recorded for regression tracking.

## Last verified

Not yet — record baseline numbers with `target/release/sptune --mock`.
