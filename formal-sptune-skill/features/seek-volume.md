# seek-volume

Verify 10s seek (`<`/`>`) and 10% volume steps (`-`/`+`). Requires a logged-in
PKCE session and playing track.

## Steps

1. Log in per `playback-play-pause.md` with a track playing; send `Escape`.
2. Record playbar progress, send `>`, wait 1s, capture `$VROOT/seek-fwd.log`.
3. Send `<`, wait 1s, capture `$VROOT/seek-back.log`.
4. Record playbar volume %, send `+`, wait 1s, capture; send `-`, capture.

## Pass Criteria

- Progress moves forward on `>` and backward on `<` (~10s default step, `behavior.seek_milliseconds: 10000`).
- Volume changes by exactly 10% per `+`/`-` (default `behavior.volume_increment: 10`).
- Refs: `crates/sptune-handlers/src/unfocused_keys.rs`.
