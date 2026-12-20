# tray-popup

Verify the tray IPC bridge, `--mini-popup` toggle, and socket cleanup on exit.

## Steps

1. Launch `HOME="$VHOME" "$BIN" --mock` in a graphical session (tray enabled).
2. Confirm IPC socket exists:
   `SOCK="${XDG_RUNTIME_DIR:-/tmp}/sptune-tray.sock"` (read-only check; note
   fallback path in `crates/sptune-core/src/platform/tray_ipc.rs`).
3. Toggle the popover: `HOME="$VHOME" "$BIN" --mini-popup`.
   Confirm popover opens on first call and closes on second call.
4. Click Play/Pause, Next, Previous inside the popover; confirm main TUI updates.
5. Quit main TUI with `q`; confirm socket is removed (`tray_ipc::cleanup()`).

## Pass Criteria

- `--mini-popup` exits `0` and toggles popover cleanly without spawning a
  second TUI.
- Transport actions propagate across `sptune-tray.sock`.
- Socket file is deleted on exit.

## Last verified

2026-12-20 — `--mini-popup` flag confirmed via `target/release/sptune --help`.
Interactive popover toggle pending graphical session with system tray.
