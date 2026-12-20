---
name: verify-sptune
description: Formally verify the sptune TUI/CLI (ratatui) in an isolated tmux/PTY harness — startup, playback, seek/volume, navigation, refetch/clear-cache, release CPU %, Soloist, tray popup, and disk/I/O churn.
---

# verify-sptune

Drive `target/release/sptune` end-to-end inside an isolated `$VHOME` and tmux
session. Offline UI checks use `--mock`; live Spotify API checks require PKCE
credentials.

## Scope

- Binary: `target/release/sptune` (`cargo build --release --locked`).
- Workspace layout:
  - `src/{main.rs,redirect_uri.rs,soloist_setup.rs,cli/}`
  - `crates/sptune-core/src/{app/,backend/,client_creds.rs,cover_art.rs,library_cache.rs,playlist_cache.rs,mock.rs,platform/}`
  - `crates/sptune-handlers/src/{lib.rs,unfocused_keys.rs,library.rs,playlist.rs,track_table.rs,help_keys.rs,mouse/}`
  - `crates/sptune-tui/src/{sidebar.rs,help_menu.rs,music_view.rs,layout.rs}`
- Auth: OAuth 2.0 **PKCE only** (no `client_secret`), callback
  `http://127.0.0.1:8888/callback` (`src/redirect_uri.rs`,
  `crates/sptune-core/src/client_creds.rs`).
- Offline showcase: `sptune --mock` skips `state.json` persistence and loads
  placeholder playlists, tracks, and covers (`crates/sptune-core/src/mock.rs`),
  but **still runs first-run setup & PKCE auth** if `client.yml`, `config.yml`,
  or the cached token is missing (`src/main.rs`).

## Isolation & Doctor

Never write to `/tmp` or your real `~/.config/sptune`.

```bash
REPO="$(git rev-parse --show-toplevel)"
BIN="$REPO/target/release/sptune"
VROOT="$REPO/.verify-out"
VHOME="$VROOT/home"
mkdir -p "$VHOME"

[ -x "$BIN" ] && echo BINARY_OK
"$BIN" --help >/dev/null && echo HELP_OK
tmux -V
```

Fail fast if `$BIN` is missing (`cargo build --release --locked`), `tmux` is
absent, or `VHOME` resolves to `$HOME`.

## Drive

```bash
SESS=sptune-verify
LOG="$VROOT/pane.log"
tmux kill-session -t "$SESS" 2>/dev/null || true
tmux new-session -d -s "$SESS" -x 160 -y 45 \
  "HOME='$VHOME' TERM=xterm-256color '$BIN' --mock; echo EXIT_CODE=\$?; sleep 30"
sleep 2
tmux capture-pane -p -t "$SESS" -S -200 > "$LOG"
# tmux send-keys -t "$SESS" Space | '?' | '/' | Down | j | k | Enter | Esc | q
tmux kill-session -t "$SESS" 2>/dev/null || true
```

Note: open dialogs (`?`, `/`) shadow `unfocused_keys.rs` playback bindings;
send `Escape` before asserting on playback keys.

## Evidence & Cleanup

- Store pane transcripts, `date +%s.%N` timestamps, CPU logs, and `sha256sum`
  snapshots under `$VROOT/`.
- Update `Last verified:` in the matching `features/<name>.md`.
- Clean up only throwaway `$VHOME` and the tmux session; remove `$VROOT` when
  finished (keep it untracked — never commit `.verify-out/`).

## Feature Specs

- `features/startup-first-paint.md` — empty-`HOME` first run & `--mock` paint (no creds)
- `features/list-navigation.md` — arrows, `j`/`k`, `Enter` (`--mock` or live)
- `features/playback-play-pause.md` — `Space`, `n`/`p` playbar state (live)
- `features/seek-volume.md` — `<`/`>` seek 5s, `-`/`+` volume 5% (live)
- `features/refetch-and-clear-cache.md` — `♻ ` refresh icons, danger zone / `Clear cache`
- `features/cpu-usage-release.md` — release `%CPU` / RSS in idle, focused, playing
- `features/soloist.md` — Soloist setup, WS files, no-autoplay transfer, shutdown
- `features/tray-popup.md` — tray IPC socket, `--mini-popup` toggle, cleanup
- `features/disk-and-io-churn.md` — folder size, write churn/amp, WAL, periodic flush
