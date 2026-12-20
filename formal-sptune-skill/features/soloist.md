# soloist

Verify headless Linux Spotify Connect (`soloist`) setup, WebSocket lifecycle,
no-autoplay transfer, and exit cleanup.

## Steps

1. **CLI guard (no key required):**
   `"$BIN" --help | grep -q setup-soloist && echo SETUP_FLAG_OK`
2. **Live lifecycle (Linux, requires `soloist` binary + `SOLOIST_API_KEY`):**
   - Enable `soloist.enabled: true` in `$VHOME/.config/sptune/config.yml` with
     `keep_running: false`.
   - Launch `HOME="$VHOME" "$BIN"`; inspect `$VHOME/.config/sptune/soloist/`.
   - Confirm `ws.port`, `ws.addr`, `soloist.pid`, and `soloist.log` exist.
   - Verify playback transfer passes `Some(false)` (does **not** auto-play).
   - Quit with `q`; confirm `soloist.pid` process exited.
3. Repeat with `keep_running: true`; confirm process survives exit. Kill it
   during cleanup.

## Pass Criteria

- No auto-play on startup or device transfer (`backend/mod.rs`, `backend/playback.rs`).
- Clean shutdown when `keep_running: false`; survives when `keep_running: true`.

## Last verified

2026-12-20 — `--setup-soloist` flag confirmed via `target/release/sptune --help`.
Live Soloist WebSocket lifecycle pending `soloist` binary + `SOLOIST_API_KEY`.
