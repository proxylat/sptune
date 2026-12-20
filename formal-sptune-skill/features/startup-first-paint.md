# startup-first-paint

Verify cold launch with empty `HOME` and offline `--mock` first paint. No
credentials needed.

## Steps

1. **Empty `HOME` (non-TTY):**
   `rm -rf "$VHOME"; mkdir -p "$VHOME"`
   `T0=$(date +%s.%N); HOME="$VHOME" "$BIN" </dev/null >"$VROOT/startup-empty.log" 2>&1; RC=$?; T1=$(date +%s.%N)`
2. **Pure offline `--mock` TUI (empty `HOME`, zero config/creds):**
   Launch `HOME="$VHOME" TERM=xterm-256color "$BIN" --mock` in tmux (`160x45`),
   `sleep 2`, capture pane to `$VROOT/startup-mock.log`, send `q`, kill session.

## Pass Criteria

- Empty `HOME` (no `--mock`) prints setup instructions (`http://127.0.0.1:8888/callback`)
  without panic (`RC=1`).
- Empty `HOME` with `--mock` paints `Library`, `Playlists`, and Playbar within
  ~2s with zero auth prompts and zero files written under `$VHOME/.config/sptune/`.

## Last verified

2026-12-20 — `target/release/sptune`:
- Empty `HOME`, piped stdin: exited `1` with PKCE setup instructions, no panic.
- Dummy `client.yml` only: prompted `Enable headless playback with Soloist? [y/N]:`.
- Dummy `client.yml` + `config.yml`: opened PKCE auth URL (`127.0.0.1:8888/callback`),
  `0.0%` CPU / `11.9 MB` RSS waiting for callback, no `state.json` written.
