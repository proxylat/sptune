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
[![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey.svg)](#platform-support)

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

- **Official Spotify Web API only:** `sptune` uses official Spotify Web API methods with OAuth 2.0 PKCE and never relies on `librespot` or unofficial partner APIs, keeping your account safe.
- **Request-optimized & low-CPU by design:** `sptune` caches library, playlist, and pre-encoded `.thumb` cover art on disk for 7 days, suspends ticks/visualizer capture to ~0% CPU when the terminal is unfocused (`FocusLost`/`FocusGained`), routes interactive playback controls on a priority lane ahead of background syncs, and uses OS media events (MPRIS on Linux, GSMTC on Windows) plus Soloist local WebSockets to cut background polling.
- **Customizable "For You" view:** Press `Ctrl+V` (or click the top paste box in **For you**) to pin and open any Spotify playlist URL/URI (with cover art and embed fallback for algorithmic playlists).
- **Backup CLI (`sptune backup`):** Export playlists and Liked Songs to CSV/JSON with `sptune backup --dir ./sptune-backup --json`.
- **TUI and CLI:** Full mouse and vim-style keyboard navigation, synced lyrics, a draggable playbar scrubber, and a scriptable CLI for window-manager keybinds.
- **Soloist Integration:** Spotify's official headless Connect client with local audio output — `sptune` spawns and pairs it automatically, then streams playback state and sends low-latency playback commands over a local WebSocket. See the [docs](https://proxylat.github.io/sptune/#page-soloist).
- **Desktop client optimization:** Optional system-level tweaks and lean Chromium startup flags trim memory, suspend idle child processes, and disable costly background services in the official Spotify desktop app so it stays light while you game or work.

Requires a **Spotify Premium** account and an active Spotify player (Soloist, the official desktop client, [spotifyd](https://github.com/Spotifyd/spotifyd), the web player, or Spotify on another device). Supports **Linux, Windows 10/11, and macOS (Apple Silicon)**.

## Platform support

| Platform | Architecture | Pre-built GitHub Release artifacts |
| --- | --- | --- |
| **Linux** | `x86_64`, `aarch64` | `.tar.gz`, `.deb`, `.rpm` + `SHA256SUMS.txt` |
| **Windows 10/11** | `x86_64` | `.zip` + `SHA256SUMS.txt` |
| **macOS** | Apple Silicon (`aarch64`) | `.tar.gz` + `SHA256SUMS.txt` |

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
