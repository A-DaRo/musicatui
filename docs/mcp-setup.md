# Set up the musicatui MCP server

musicatui exposes the running player and local listening history as MCP tools, so a coding agent
(Claude Code, Codex, Gemini CLI, Cursor, or any MCP client) can check what is playing, search
tracks, manage the queue, start cross playlists, and inspect or drive the terminal screen.

```text
Your client ──stdio (MCP)──> `musicatui mcp` ──loopback TCP──> running musicatui
```

No API key or external service is required.

## Prerequisites

The `mcp-server` feature is enabled in default builds (both Nix and `cargo install --git
https://github.com/A-DaRo/musicatui --locked`), and `behavior.mcp_enabled` defaults to `true`.

Check that everything is ready with `musicatui mcp status` (never run bare `musicatui mcp` to test
setup — that command is the stdio server and blocks waiting for JSON-RPC on stdin):

```sh
musicatui mcp status          # human-readable
musicatui mcp status --json   # machine-readable
```

All three checks should report `ok` with exit code `0`:

```text
ok   binary         musicatui <version> with the mcp-server feature
ok   control-file   found (port <port>, pid <pid>) at <config-dir>/mcp.json
ok   connection     handshake accepted; server speaks protocol 2026-07-28
```

If `control-file` fails:

1. Confirm musicatui is running.
2. Check that `behavior.mcp_enabled` is not set to `false` in `config.yml` (in the directory
   reported by `musicatui mcp status`).
3. Restart musicatui if you changed `config.yml`.

If `connection` fails while `control-file` passes, the control file is stale from an exited
process; restart musicatui.

If `mcp` is reported as an unrecognized subcommand, reinstall with default features or
`--features mcp-server`:

```sh
cargo install --git https://github.com/A-DaRo/musicatui --locked --features mcp-server
```

## Register with your client

```sh
# Claude Code
claude mcp add musicatui -- musicatui mcp

# Codex
codex mcp add musicatui -- musicatui mcp
```

For clients configured with JSON (Claude Desktop, Cursor, Windsurf, Zed, etc.):

```json
{
  "mcpServers": {
    "musicatui": {
      "command": "musicatui",
      "args": ["mcp"]
    }
  }
}
```

For `~/.codex/config.toml`:

```toml
[mcp_servers.musicatui]
command = "musicatui"
args = ["mcp"]
```

If `musicatui` is not on the client's `PATH`, use the full path from `command -v musicatui`.

To use musicatui from ChatGPT, see [Use musicatui from ChatGPT](mcp-chatgpt.md).

## Available tools

Thirteen tools are exposed (prefixed with the server name by your client, e.g.
`mcp__musicatui__get_now_playing`):

| Tool | Read-only | What it does |
| --- | --- | --- |
| `get_listening_history` | yes | Summarise top artists, tracks, albums and recent plays (`period`: `7d`, `30d`, `month`, `year`, `all`; default `30d`). Names only, no IDs or timestamps. |
| `get_now_playing` | yes | Currently playing or paused track with URI, play state and queue depth. |
| `get_queue` | yes | Tracks currently queued up, in play order. |
| `search_tracks` | yes | Search the active browse source for tracks and return playable URIs (`query`, optional `limit` 1–10). |
| `queue_tracks` | no | Add tracks to the queue by `uri` or by `title` + `artist`. Reports any tracks that could not be found. |
| `play_now` | no | Immediately play a single `youtube:`, `soundcloud:` or `bandcamp:` track URI. |
| `play_cross_playlist` | no | Start a cross-source playlist by `name` (exact match first, then case-insensitive), optional `shuffle`. |
| `get_playback_status` | yes | Track source, artist, title, position, duration, pause state, cross playlist, queue mode and engine (`loaded: false` when idle). |
| `skip_track` | no | Skip to the next track. |
| `set_dj_vibe` | no | Store (or clear with `null`) a standing vibe string returned by `get_listening_history`. |
| `tui_screen` | yes | Return the player's terminal screen as text. |
| `tui_press` | no | Send keys to the terminal interface (e.g. `"/rock<Enter>"`) and return the settled screen. |
| `tui_wait_for` | yes | Wait for text to appear on screen (optional `timeout_ms`, default 5000, max 30000). |

Verify end-to-end by calling `get_now_playing`.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| `unrecognized subcommand 'mcp'` | Rebuild with default features or `--features mcp-server`. |
| `musicatui mcp status` fails at `control-file` | Start musicatui and ensure `behavior.mcp_enabled` is not `false`. |
| Fails at `connection`, `control-file` passed | Restart musicatui to refresh the stale control file. |
| `musicatui mcp` appears to hang | Expected — it is the stdio server. Use `musicatui mcp status`. |
| Client fails to start server | Use the absolute path from `command -v musicatui`. |
| Tools report player unavailable | Start musicatui (or reattach/check `musicatui mcp status`). |

## Security and privacy

- The control socket binds **loopback only** and requires the token stored in
  `<config-dir>/mcp.json` (mode `0600` in a `0700` directory).
- Set `behavior.mcp_enabled: false` in `config.yml` and restart musicatui to close the socket.
- `get_listening_history` sends aggregate artist, track and album names, recent plays and the
  stored vibe — no IDs or timestamps.
- Every mutating tool raises a status message in the TUI so you can see what was invoked.

To remove the server from your client, run e.g. `claude mcp remove musicatui`, optionally set
`behavior.mcp_enabled: false`, and restart musicatui.
