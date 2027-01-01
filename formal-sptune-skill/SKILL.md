---
name: verify-sptune
description: Formally verify the sptune TUI/CLI (ratatui) in an isolated tmux/PTY harness — startup, playback, seek/volume, navigation, refetch/clear-cache, Soloist, tray popup, and disk/I/O churn.
---

# verify-sptune

Drive the installed `sptune` release binary (or `target/release/sptune` fallback)
end-to-end inside an isolated `$VHOME` and tmux session. Offline UI checks use
`--mock`; live Spotify API checks require PKCE credentials.

## Scope

- Binary: installed `sptune` on `$PATH` (override with `SPTUNE_BIN`, or fallback
  to `target/release/sptune` via `cargo build --release --locked`).
- Workspace layout:
  - `src/{main.rs,redirect_uri.rs,soloist_setup.rs,cli/}`
  - `crates/sptune-core/src/{app/,backend/,client_creds.rs,cover_art.rs,library_cache.rs,playlist_cache.rs,mock.rs,platform/}`
  - `crates/sptune-handlers/src/{lib.rs,unfocused_keys.rs,library.rs,playlist.rs,track_table.rs,help_keys.rs,mouse/}`
  - `crates/sptune-tui/src/{sidebar.rs,help_menu.rs,music_view.rs,layout.rs}`
- Auth: OAuth 2.0 **PKCE only** (no `client_secret`), callback
  `http://127.0.0.1:8888/callback` (`src/redirect_uri.rs`,
  `crates/sptune-core/src/client_creds.rs`).
- Offline showcase: `sptune --mock` is purely offline — skips `client.yml`,
  Soloist setup, PKCE auth, `state.json`, and all Spotify HTTP calls, loading
  placeholder playlists, tracks, and covers (`crates/sptune-core/src/mock.rs`).

## Isolation & Doctor

Never write to `/tmp` or your real `~/.config/sptune`.

```bash
REPO="$(git rev-parse --show-toplevel)"
BIN="${SPTUNE_BIN:-$(command -v sptune || echo "$REPO/target/release/sptune")}"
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

- Store pane transcripts, `date +%s.%N` timestamps, and `sha256sum`
  snapshots under `$VROOT/`.
- Clean up only throwaway `$VHOME` and the tmux session; remove `$VROOT` when
  finished (keep it untracked — never commit `.verify-out/`).

## Private Lab & Full Gate (Linux & Windows)

- Full local gate: `lab-check --full` (fmt, clippy, tests, static/security scans); perf delta gate: `lab-check --perf-only`.
- Linux private lab: `./perf/linux/capture-lab.sh` (PMU `perf stat`, flamegraphs, `massif` + `dhat` always ON, `strace`, `bpftrace`, `net-probe.sh`, `audio-probe.sh`, `bench_perf.sh`).
- Windows private lab: `pwsh -File perf/windows/audio-probe.ps1` and `.\perf\run-perf.ps1 -Mode lab` (plus interactive TUI/GSMTC/tray checks inside an isolated config dir).

## Feature Specs

- `features/startup-first-paint.md` — empty-`HOME` first run & `--mock` paint (no creds)
- `features/list-navigation.md` — arrows, `j`/`k`, `Enter` (`--mock` or live)
- `features/playback-play-pause.md` — `Space`, `n`/`p` playbar state (live)
- `features/seek-volume.md` — `<`/`>` seek 10s, `-`/`+` volume 10% (live)
- `features/refetch-and-clear-cache.md` — `♻ ` refresh icons, danger zone / `Clear cache`
- `features/soloist.md` — Soloist setup, WS files, no-autoplay transfer, shutdown
- `features/tray-popup.md` — tray IPC socket, `--mini-popup` toggle, cleanup
- `features/disk-and-io-churn.md` — folder size, write churn/amp, WAL, periodic flush
