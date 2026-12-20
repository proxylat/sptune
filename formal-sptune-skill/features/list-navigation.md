# list-navigation

Verify arrows, vim keys (`j`/`k`), and `Enter` navigation. Requires a cached
PKCE token (works with `--mock` once authenticated, or a live session).

## Steps

1. Launch `sptune --mock` (or live) per `SKILL.md` Drive; wait for first paint.
2. Capture baseline → `$VROOT/nav-base.log`.
3. Send `Down` (capture), `j` (capture), `k` (capture), `Up` (capture).
4. Send `Enter` on a playlist row; capture → `$VROOT/nav-enter.log`.

## Pass Criteria

- `Down`/`j` move selection down exactly one row; `Up`/`k` reverse it.
- `Enter` opens the highlighted playlist/item view.
- Refs: `crates/sptune-handlers/src/{library.rs,playlist.rs,track_table.rs}`.

## Last verified

Not yet — re-run with `--mock`.
