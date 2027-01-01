# refetch-and-clear-cache

Verify sidebar refresh icons (`♻ `), danger-zone `Clear cache` row, and
`sptune clean-cache`.

## Steps

1. **Refresh icons (live PKCE session, enable Developer Request Log in `?`):**
   - Click `♻ ` on `Playlists` header (`x < playlists.x + 3`, `y == playlists.y`).
     Assert `RefreshPlaylists` fires.
   - Click `♻ ` on `Library` header (`x < library.x + 3`, `y == library.y`).
     Assert `RefreshUser`, `RefreshSavedTracks`, and `RefreshSavedAlbums` fire.
   - Note: `keybindings.refresh` has no default binding (`user_config.rs:635`). If configured, press it in `Playlists` (`RefreshPlaylists`) or `Library` (`RefreshUser` only).
2. **Danger zone / Clear cache (isolated `$VHOME`):**
   - Seed `$VHOME/.config/sptune/{client.yml,config.yml,state.json,library_cache.json}`,
     `playlists_v3/test.json`, and `covers/test.img`.
   - Trigger red `Clear cache` row in `?` Settings (below `Shortcuts →`), or run:
     `HOME="$VHOME" "$BIN" clean-cache`

## Pass Criteria

- Sidebar `♻ ` icons match `crates/sptune-handlers/src/mouse/sidebar.rs`.
- `library_cache.json` and `playlists_v3/` are removed (`covers/` is untouched by `clean-cache`).
- `client.yml`, `config.yml`, and `state.json` remain intact.
