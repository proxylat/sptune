# refetch-and-clear-cache

Verify sidebar refresh icons (`♻ `), danger-zone `Clear cache` row, and
`sptune clean-cache`.

## Steps

1. **Refresh icons (live PKCE session, enable Developer Request Log in `?`):**
   - Click `♻ ` on `Playlists` header (`x < playlists.x + 3`, `y == playlists.y`).
     Assert `RefreshPlaylists` fires.
   - Click `♻ ` on `Library` header (`x < library.x + 3`, `y == library.y`).
     Assert `RefreshUser`, `RefreshSavedTracks`, and `RefreshSavedAlbums` fire.
   - Keyboard parity: press `r` in `Playlists` (`RefreshPlaylists`) and in
     `Library` (`RefreshUser` only).
2. **Danger zone / Clear cache (isolated `$VHOME`):**
   - Seed `$VHOME/.config/sptune/{client.yml,config.yml,state.json,library_cache.json}`,
     `playlists_v3/test.json`, and `covers/test.img`.
   - Trigger red `Clear cache` row in `?` Settings (below `Shortcuts →`), or run:
     `HOME="$VHOME" "$BIN" clean-cache`

## Pass Criteria

- Sidebar `♻ ` icons match `crates/sptune-handlers/src/mouse/sidebar.rs`.
- `library_cache.json` and `playlists_v3/` are removed (`covers/` removed once
  PR #22 `cache/clear-covers` lands).
- `client.yml`, `config.yml`, and `state.json` remain intact.

## Last verified

2026-12-20 — `HOME="$VHOME" target/release/sptune clean-cache` exited `0`,
removed `library_cache.json` and `playlists_v3/`, and preserved `state.json`.
Live `♻ ` refresh icon request-log check still pending PKCE session.
