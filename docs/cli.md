# CLI

Beyond the terminal UI, musicatui has a command-line interface for listening history, cross playlists, the MCP server and plugins.

```bash
musicatui [OPTIONS] [SUBCOMMAND]
```

Running `musicatui` with no subcommand starts the terminal UI. `musicatui --help` and `musicatui <subcommand> --help` list every flag.

## Top-level flags

| Flag | Purpose |
| --- | --- |
| `-t, --tick-rate <MS>` | UI tick rate, 1 to 999 ms |
| `-c, --config <PATH>` | Use another config file |
| `--completions <SHELL>` | Print shell completions: `bash`, `zsh`, `fish`, `powershell` or `elvish` |
| `--play-file <PATH>` | Play a local audio file at startup (local-files builds) |
| `--debug` | Verbose logging for a bug report, see [Logging](configuration.md#logging) |
| `-U, --no-update` | Skip the auto-update check for this launch (self-update builds) |

## `history recap`

Make a shareable HTML recap from your local listening history.

```bash
musicatui history recap --period 30d --output recap.html
```

| Flag | Purpose |
| --- | --- |
| `--period <PERIOD>` | `7d`, `30d` (default), `month`, `year` or `all` |
| `-o, --output <PATH>` | Output file (default `musicatui-recap.html`) |

For the covers on the share card, musicatui sends the title and the artist of two top tracks to Apple's iTunes search when it makes the recap: the top track of the period you asked for, and the top track of the other period on the card (All Time, or Last 30 Days for an All Time recap). Without a network, the card keeps a placeholder.

## `mcp`

The MCP server for coding agents (mcp-server builds, which include every prebuilt terminal binary; the desktop app has no `musicatui mcp`). `musicatui mcp` is the stdio server an agent starts; `musicatui mcp status` checks the setup and exits non-zero when it is not ready (`--json` for machine-readable output). See [MCP setup](mcp-setup.md).

## `plugin`

Install and manage Lua plugins (needs `git`). See [Scripting](scripting.md).

```bash
musicatui plugin add owner/repo [--force]   # or a full git URL
musicatui plugin list                       # alias: ls
musicatui plugin remove <NAME>              # alias: rm
musicatui plugin update [NAME]
musicatui plugin new <NAME> [--force]
```

## `update`

Self-update builds only.

```bash
musicatui update            # print the current and the latest version
musicatui update --install  # download, check, and install the latest version (-i)
```
