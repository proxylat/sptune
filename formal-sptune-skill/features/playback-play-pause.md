# playback-play-pause

Verify global play/pause (`Space`) and next/previous (`n`/`p`). Requires a
logged-in PKCE session and an active Spotify device.

## Steps

1. Pre-seed `$VHOME/.config/sptune/client.yml` (`client_id`, `port: 8888`) and
   valid PKCE token cache (`http://127.0.0.1:8888/callback`).
2. Launch per `SKILL.md` Drive without `--mock`; wait for `Playlists` header.
3. Send `Escape` (ensure no dialog shadows keys), then `Space`; wait 1s; capture
   pane to `$VROOT/playback-pause.log`.
4. Send `n`, wait 1s, capture; send `p`, wait 1s, capture.

## Pass Criteria

- Playbar glyph flips `▶` ↔ `⏸` on `Space`.
- Track title in playbar updates on `n` and `p`.
- Refs: `crates/sptune-handlers/src/unfocused_keys.rs`,
  `crates/sptune-tui/src/`.

## Last verified

Not yet — requires live Spotify credentials.
