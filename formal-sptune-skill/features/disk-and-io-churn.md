# disk-and-io-churn

Audit `~/.config/sptune` disk usage and check for write churn, write
amplification, WAL growth, and periodic flushing.

## Steps

1. **Folder size snapshot (read-only):**
   ```bash
   du -sh ~/.config/sptune ~/.config/sptune/* 2>/dev/null
   find ~/.config/sptune/covers -name '*.img' | wc -l
   find ~/.config/sptune/covers -name '*.thumb' | wc -l
   ls -1 ~/.config/sptune/playlists_v3 2>/dev/null | wc -l
   find ~/.config/sptune -name '*.db-wal' -o -name '*.db-shm'
   ```
2. **60s write-churn & periodic-flush check (Linux `strace` on isolated run):**
   ```bash
   PID="$(pgrep -fn "$BIN")"
   sha256sum "$VHOME"/.config/sptune/*.json 2>/dev/null > "$VROOT/io-t0.sha"
   strace -f -e trace=openat,write,rename,fsync,fdatasync -p "$PID" \
     -o "$VROOT/io-strace.log" &
   SPID=$!; sleep 15; kill "$SPID" 2>/dev/null || true
   sha256sum "$VHOME"/.config/sptune/*.json 2>/dev/null > "$VROOT/io-t1.sha"
   diff -u "$VROOT/io-t0.sha" "$VROOT/io-t1.sha" || true
   grep -E 'fsync|fdatasync|library_cache|playlists_v3|state\.json' "$VROOT/io-strace.log" | head -n 40
   ```
3. **Write amplification check:** compare `/proc/$PID/io` `write_bytes` delta
   over 15s against logical file size changes.

## Pass Criteria

- **Write churn:** no repeated overwrites of unchanged JSON files during idle.
- **Write amplification:** `LibraryCache::save()` throttled to ≥2s; `PlaylistCache`
  capped at `MAX_CACHED_PLAYLISTS = 30` with 2s throttle on `save_playlist()`.
- **Excessive WAL growth:** 0 `.db-wal`/`.db-shm` files (sptune uses no SQLite).
- **Periodic flushing:** 0 `fsync`/1s disk flushes during idle
  (`SavedState::save()` runs only on exit in `src/main.rs`).
- **Cover cache bounds:** `covers/` enforces the 80 MB LRU cap and configured
  TTL (`behavior.cache_ttl_hours`, default 24h) on startup via
  `cover_art::prune_disk_cache()`.
