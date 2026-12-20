# CLI

Beyond the terminal UI, musicatui provides subcommands for status bars, listening history,
cross-source playlists, the MCP server and Lua plugins.

```sh
musicatui [OPTIONS] [SUBCOMMAND]
```

Running `musicatui` with no subcommand starts the terminal UI, attaching to a background server so
playback survives closing the terminal. Run `musicatui --help` or `musicatui <subcommand> --help`
for the full help text.

## Top-level flags

| Flag | Purpose |
| --- | --- |
| `-t, --tick-rate <MS>` | UI tick rate in milliseconds (1 to 999) |
| `-c, --config <PATH>` | Use a specific configuration file |
| `--foreground` | Run the UI in this terminal only; playback stops when it closes |
| `--replace` | Ask a running musicatui to quit (`SIGTERM`, up to 5 s) and take over |
| `--completions <SHELL>` | Print shell completions: `bash`, `zsh`, `fish`, `powershell` (or `power-shell`), or `elvish` |
| `--debug` | Global flag. Enable verbose debug logging (equivalent to `MUSICATUI_LOG=debug`); see [Logging](configuration.md#logging) |

## `status`

Print the playing source and track as a JSON line suitable for status bars (requires the
`mcp-server` feature and a running instance with `behavior.mcp_enabled: true`).

```sh
musicatui status            # print one line and exit
musicatui status --follow   # keep running, printing a line on each change
```

Without `--follow`, it prints one line and exits. With `--follow`, it prints a line at startup, on
track/source/pause/playlist changes, and at most every 5 seconds for position updates. When no
instance is reachable, it prints an offline JSON line and retries every 2 seconds.

## `history recap`

Generate a shareable HTML recap from local listening history.

```sh
musicatui history recap --period 30d --output recap.html
```

| Flag | Purpose |
| --- | --- |
| `--period <PERIOD>` | `7d`, `30d` (default), `month`, `year` or `all` |
| `-o, --output <PATH>` | Output path (default `musicatui-recap.html`) |

## `mcp`

Run the Model Context Protocol server over stdio (requires the `mcp-server` feature, enabled in
default builds).

```sh
musicatui mcp               # stdio JSON-RPC server (spawned by your MCP client)
musicatui mcp status        # check setup and exit non-zero if not ready
musicatui mcp status --json # machine-readable status check
```

Never run bare `musicatui mcp` to test setup; it reads JSON-RPC from stdin and blocks until closed.
Use `musicatui mcp status` instead. See [MCP setup](mcp-setup.md).

## `plugin`

Install and manage Lua plugins from git repositories (requires `scripting`, enabled in default
builds, and `git` on `PATH`). See [Scripting](scripting.md).

```sh
musicatui plugin add <REPO> [--force]   # owner/repo on GitHub, or any git URL
musicatui plugin list                   # alias: ls
musicatui plugin remove <NAME>          # alias: rm
musicatui plugin update [NAME]          # update one or all tracked plugins
musicatui plugin new <NAME> [--force]   # scaffold a new plugin directory
```

## `cross`

Manage cross-source playlists in `cross_playlists.yml` (requires `youtube`, enabled in default
builds). See [Cross-source playlists](cross-playlists.md).

```sh
musicatui cross add <URL_OR_URI> [--playlist NAME] [--verified] [--artist A] [--title T] [--duration-ms MS]
musicatui cross list [NAME]
musicatui cross remove <NAME> <INDEX>
musicatui cross delete <NAME> [--yes]
musicatui cross tracks [--format tsv]
musicatui cross match <URL> [--entry KEY | --artist A --title T | --now] [--duration-ms MS]
musicatui cross now [--format tsv]
musicatui cross play <NAME> [--shuffle]
```

`now`, `match --now` and `play` require the `mcp-server` feature and a running musicatui with
`behavior.mcp_enabled: true`.
