<div align="center">

<pre>
 ___ _ __ | |_ _   _ _ __   ___ 
/ __| '_ \| __| | | | '_ \ / _ \
\__ \ |_) | |_| |_| | | | |  __/
|___| .__/ \__|\__,_|_| |_|\___|
    |_|                         
</pre>

**A Spotify client for people who live in the terminal.**

Powered by Spotify (music data from the Spotify Web API; Spotify is a trademark of Spotify AB).

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/built_with-Rust-orange.svg)](https://www.rust-lang.org)
[![Docs](https://img.shields.io/badge/docs-proxylat.github.io%2Fsptune-blue.svg)](https://proxylat.github.io/sptune/)
[![Releases](https://img.shields.io/github/v/release/proxylat/sptune?label=releases)](https://github.com/proxylat/sptune/releases)
[![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20Windows-lightgrey.svg)](#platform-support)

</div>

<p align="center">Home View</p>
<p align="center">
  <img src="docs/1.png" alt="Home View">
</p>

<p align="center">Music View</p>
<p align="center">
  <img src="docs/2.gif" alt="Music View">
</p>

<p align="center">Tray Popup</p>
<p align="center">
  <img src="docs/3.png" alt="Tray Popup">
</p>

## Why sptune

- **Official Spotify Web API only.** Uses OAuth 2.0 PKCE with no client secret, no `librespot`, and no unofficial APIs. HTTPS uses `rustls` + `aws-lc-rs` with hybrid post-quantum key exchange (`X25519MLKEM768`) and 256-bit AEAD suites only; first-run setup supports opt-in at-rest encryption (`XChaCha20-Poly1305` with a 256-bit key in your OS keyring), and existing installs can switch with `--encrypt-secrets` or `--decrypt-secrets`.
- **Low CPU when idle.** Stops redrawing while paused and idle, updates the playbar once per second while playing, and pauses background ticks and visualizer capture when the terminal loses focus. Viewport rendering draws a 2,000-track playlist in ~0.78 ms.
- **Light API usage.** Local disk caches (default 24-hour TTL, configurable with `behavior.cache_ttl_hours`, 80 MB cover art cap) paint immediately on startup. While focused, one playlists request every 15 seconds checks 50 playlists at once. Playback controls go ahead of background syncs.
- **Instant local updates.** Linux MPRIS, Windows media controls, and Soloist local WebSockets push track changes without spending Web API quota.
- **Custom "For you" view.** Press `Ctrl+V` or click the paste box to pin any Spotify playlist URL or URI.
- **Backup CLI.** Export playlists and Liked Songs to CSV or JSON with `sptune backup --dir ./sptune-backup --json`.
- **Terminal UI and CLI.** Mouse and vim-style navigation, optional synced lyrics, draggable playbar scrubber, and CLI commands for window-manager keybinds.
- **Soloist support.** Starts and pairs Spotify's headless Linux Connect client over a local WebSocket. See the [docs](https://proxylat.github.io/sptune/#page-soloist).
- **Optional desktop client trimming.** Startup flags, idle helper suspension, working-set memory trimming, and Linux cgroup memory caps keep Spotify Desktop light while you work or game.

Requires a **Spotify Premium** account and an active Spotify player (Soloist, the official desktop client, [spotifyd](https://github.com/Spotifyd/spotifyd), the web player, or Spotify on another device). Supports **Linux** and **Windows 10/11** (untested macOS `aarch64` builds are also published).

## Platform support

| Platform | Architecture | Pre-built GitHub Release artifacts |
| --- | --- | --- |
| **Linux** | `x86_64`, `aarch64` | `.tar.gz`, `.deb`, `.rpm` + `SHA256SUMS.txt` |
| **Windows 10/11** | `x86_64` | `.zip` + `SHA256SUMS.txt` |
| **macOS** | `aarch64` (untested) | `.tar.gz` + `SHA256SUMS.txt` |

## Install

### Pre-built binaries (GitHub Releases)

Download the archive or package for your platform from [GitHub Releases](https://github.com/proxylat/sptune/releases) and verify it against `SHA256SUMS.txt`:

```bash
sha256sum -c --ignore-missing SHA256SUMS.txt
```

### From source (Cargo)

```bash
cargo install --git https://github.com/proxylat/sptune
# or from a local clone:
cargo install --path .
```

Package manager templates for Homebrew (`proxylat/homebrew-tap`), AUR (`sptune-bin`), Scoop, and WinGet live under `packaging/`.

## Docs

- [Installation & auth](https://proxylat.github.io/sptune/#install) · [Features](https://proxylat.github.io/sptune/#tui) · [Keyboard shortcuts](https://proxylat.github.io/sptune/#keyboard) · [CLI](https://proxylat.github.io/sptune/#cli) · [Configuration](https://proxylat.github.io/sptune/#configuration) · [Benchmarks](BENCH.md) · [Perf & Profiling](PERF.md)

This README is a short overview; the [docs site](docs/index.html) (`https://proxylat.github.io/sptune/`) is the full manual (not a 1:1 mirror).

## Credits

Based on [spotify-tui](https://github.com/Rigellute/spotify-tui), rebuilt for `sptune` with mouse support, a draggable playbar scrubber, synced lyrics, Soloist integration, and desktop client optimization.

Thanks to [ratatui](https://github.com/ratatui/ratatui), [rspotify](https://github.com/ramsayleung/rspotify), [crossterm](https://github.com/crossterm-rs/crossterm), and [tokio](https://github.com/tokio-rs/tokio).

## License

All code unique to `sptune` is licensed under [MIT](LICENSE).
