### MCP server (feature `mcp-server`)

`musicatui mcp` is a stdio relay to the running TUI over loopback TCP: the TUI
listens on 127.0.0.1 with a token published in a 0600
`~/.config/musicatui/mcp.json`, gated on `behavior.mcp_enabled`. The relay
reconnects per line because the two processes have independent lifetimes.
`musicatui mcp` blocks - use `musicatui mcp status` to test. The protocol
(`src/infra/mcp/protocol.rs`) is hand-rolled: keep MCP *protocol* errors (unknown
tool, bad args) distinct from tool *execution* errors (`isError: true`) - clients
feed only the second back to the model.

The `tui_screen`, `tui_press` and `tui_wait_for` tools (`src/infra/dj/screen.rs`) read and drive
the real terminal UI through the attach socket, so they work only while the player runs as the
background server. They hold one connection, which takes the screen from an attached terminal.
Their key syntax is documented on `encode_keys` in `src/runtime/drive.rs`.
