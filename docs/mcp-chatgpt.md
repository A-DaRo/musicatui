# Use musicatui from ChatGPT

ChatGPT can control musicatui in the browser, desktop app or mobile app. Because ChatGPT runs on
OpenAI's servers, it cannot launch `musicatui mcp` locally; OpenAI's **Secure MCP Tunnel** bridges
the two via `tunnel-client`. No port opens on your computer.

```text
ChatGPT ──> Secure MCP Tunnel ──> tunnel-client ──stdio──> musicatui mcp ──loopback TCP──> running musicatui
```

## Requirements

- **musicatui with MCP enabled.** Follow [MCP setup](mcp-setup.md) until `musicatui mcp status`
  prints `ok` three times (`mcp-server` is in default builds and `behavior.mcp_enabled` defaults to
  `true`).
- **A ChatGPT plan with custom MCP servers.** On chatgpt.com, open **Plugins > Add** and check for
  **Add custom MCP server**.
- **An OpenAI Platform account** at [platform.openai.com](https://platform.openai.com).
- **Your computer running** `tunnel-client` and musicatui when you want to use it.

## Setup

### Create a tunnel

On platform.openai.com, open **Settings > Tunnels > Create tunnel**. Give it a name and
description, select your ChatGPT workspace under **ChatGPT workspaces**, click **Create**, and copy
the tunnel ID (`tunnel_` followed by 32 characters).

### Create a runtime key

Open **API keys > Create new secret key**:

- **Permissions:** Restricted.
- **Tunnels:** Read and Use. Leave every other permission at None.

Copy the key (shown once). It can only run your tunnel.

### Install `tunnel-client`

- **Linux:** download `tunnel-client-runtime-<version>-linux-<arch>.zip` from
  [openai/tunnel-client releases](https://github.com/openai/tunnel-client/releases), verify
  `SHA256SUMS.txt`, unzip, and install to `~/.local/bin/tunnel-client-runtime`.
- **macOS:** `brew install openai/tools/tunnel-client` (binary name `tunnel-client`).

### Start the tunnel client

With musicatui running:

```sh
printf 'Tunnel key: '; read -rs CONTROL_PLANE_API_KEY; echo; export CONTROL_PLANE_API_KEY
~/.local/bin/tunnel-client-runtime run --mcp.command "musicatui mcp" --control-plane.tunnel-id tunnel_<your id>
```

On macOS, replace `~/.local/bin/tunnel-client-runtime` with `tunnel-client`.

Wait for `http://127.0.0.1:8080/readyz` to return `ready`, then check
`http://127.0.0.1:8080/health/control-plane` for `"state":"polling"` and
`"consecutive_failures":0`. Keep the client running.

### Add the plugin in ChatGPT

On chatgpt.com, open **Plugins > Add > Add custom MCP server**:

- **Name:** `musicatui`
- **Connection:** Tunnel (pick or paste your tunnel ID)
- **Authentication:** No authentication

Confirm, click **Create as a plugin**, then **Connect musicatui**.

Start a new chat, mention `@musicatui`, and ask what is playing.

## Run in the background (Linux / systemd)

Save `CONTROL_PLANE_API_KEY=<key>` in `~/.config/tunnel-client/env` with `chmod 600`, then create
`~/.config/systemd/user/musicatui-tunnel.service`:

```ini
[Unit]
Description=Secure MCP Tunnel for musicatui
After=network-online.target

[Service]
EnvironmentFile=%h/.config/tunnel-client/env
ExecStart=%h/.local/bin/tunnel-client-runtime run --mcp.command "/absolute/path/to/musicatui mcp" --control-plane.tunnel-id tunnel_<your id>
Restart=always
RestartSec=15

[Install]
WantedBy=default.target
```

Use the absolute path from `command -v musicatui` because user services do not load your shell
profile. Enable and start it with:

```sh
systemctl --user enable --now musicatui-tunnel
```

## Notes

- **One client per tunnel.** Stop any foreground `tunnel-client` before starting the service.
- **musicatui can start later.** Tools remain visible in ChatGPT and report "musicatui is not
  available" until the player runs.
- **Privacy.** Tool calls and results pass through OpenAI. `get_listening_history` sends aggregate
  artist, track and album names, recent plays and the stored vibe — no IDs or timestamps.

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| No **Add custom MCP server** option | Your ChatGPT plan does not support custom MCP servers. |
| `control plane API key is malformed` | The key or key file is invalid; recreate it. |
| Plugin unavailable in ChatGPT | Check `/health/control-plane` and the client logs. HTTP `401`/`403` means a wrong tunnel ID, revoked key, or missing Tunnels permission. |
| Calls return "musicatui is not available" | Start musicatui and verify `musicatui mcp status`. |
