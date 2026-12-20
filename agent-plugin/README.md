# musicatui agent plugin

One directory that registers musicatui's MCP server with an AI coding agent *and*
installs a DJ skill alongside it, in two formats at once:

- **[Agent Plugins 1.0](https://agent-plugins.org)** (`plugin.json`, `mcp.json`) —
  the vendor-neutral format, understood by VS Code, Cursor, GitHub Copilot, OpenAI
  Codex, and Kiro.
- **Claude Code plugin** (`.claude-plugin/plugin.json`, `.mcp.json`) — Claude Code
  does not read the Agent Plugins format yet, so the same identity and the same
  server registration are mirrored in its own layout.

> Not to be confused with musicatui's **Lua plugins**, which are in-app scripts that
> react to playback events and draw UI. Those are documented in
> [`PLUGINS.md`](../PLUGINS.md).

## What is inside

```text
agent-plugin/
├── plugin.json                    Agent Plugins 1.0 manifest
├── mcp.json                       Agent Plugins 1.0 MCP server config
├── .claude-plugin/plugin.json     Claude Code manifest
├── .mcp.json                      Claude Code MCP server config
└── skills/musicatui-dj/SKILL.md    the DJ skill, shared by both formats
```

Both MCP configs register the same thing: a **stdio** server run as
`musicatui mcp`. The skill teaches the agent the DJ workflow — read the listening
history first, search before queueing by name, queue rather than interrupt, and
what `owned`, `exclude_owned`, and `set_dj_vibe` actually mean.

## Prerequisites

The plugin registers the server; it cannot install the binary. Before installing:

1. musicatui built with the feature: `cargo install --locked musicatui --features mcp-server`
   (it is not in `default`), or, from a checkout: `cargo install --path . --features mcp-server`.
2. `behavior.mcp_enabled: true` in `config.yml` — at the path `musicatui mcp status`
   reports, since `XDG_CONFIG_HOME` and Windows resolve it elsewhere.
3. musicatui running — the socket opens at startup, so restart it after step 2.
4. `musicatui` on the `PATH` the agent client spawns processes with.

Check all of it with `musicatui mcp status` (safe; exits non-zero on the failing
step). Never run `musicatui mcp` to test — that command *is* the server and blocks
on stdin.

## Install

**Claude Code**

```text
/plugin marketplace add LargeModGames/spotatui
/plugin install musicatui@musicatui
```

**Agent Plugins 1.0 clients** (VS Code, Cursor, GitHub Copilot, Codex, Kiro)

Point the client at this `agent-plugin/` directory using its own plugin install
mechanism. The spec defines the package layout and leaves distribution to each
client, so check your client's docs for how it adds a local or repository-hosted
plugin.

## Full setup and troubleshooting

[`docs/mcp-setup.md`](../docs/mcp-setup.md) is the complete guide, written as
instructions you can hand straight to an agent, with a troubleshooting table for
every failure mode.
