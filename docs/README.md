# musicatui docs

[musicatui](https://github.com/A-DaRo/musicatui) is a terminal music player for YouTube Music,
SoundCloud and Bandcamp, written in Rust. It plays streams through [mpv](https://mpv.io) and finds
them with [yt-dlp](https://github.com/yt-dlp/yt-dlp), with cross-source playlists that span all
three sites.

musicatui started as a fork of spotatui and is now its own project.

## Get started

- **[Installation](installation.md):** Nix, Home Manager, NixOS, Cargo and source builds.
- **[Sign-in](sign-in.md):** optional per-site authentication from env vars, a helper command or
  your browser.
- **[Configuration](configuration.md):** `config.yml`, playback, mixes, layout, icons, tables,
  Discord, visualizer and logging.
- **[Keybindings](keybindings.md):** global, navigation, row and queue keys, and how to rebind
  them.
- **[Themes](themes.md):** built-in presets and custom colors.
- **[Web pages](web-pages.md):** configuring how `o` and `f` open browser pages.

## Features

- **[CLI](cli.md):** flags and subcommands (`status`, `history`, `mcp`, `plugin`, `cross`).
- **[Cross-source playlists](cross-playlists.md):** one playlist format holding Bandcamp, YouTube
  and SoundCloud copies, plus history cross-feed.
- **[Music Picker](music-picker.md):** optional browser add-on and `music-queue://` hand-off.
- **[MCP setup](mcp-setup.md):** drive musicatui from a coding agent.
- **[ChatGPT](mcp-chatgpt.md):** control musicatui from ChatGPT through OpenAI's Secure MCP Tunnel.
- **[Scripting](scripting.md):** Lua plugin API (v7). See [PLUGINS.md](../PLUGINS.md) for plugins
  to install.

## Help

- **[Report a bug](https://github.com/A-DaRo/musicatui/issues)**, with a
  [debug log](configuration.md#logging).
