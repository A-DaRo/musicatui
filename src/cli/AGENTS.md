### CLI subcommands

Subcommands are assembled in `src/runtime/cli.rs::build_clap_app` and
dispatched in `src/runtime/mod.rs::run_cli`, where **dispatch order encodes
what a command needs**: `history`, `cross`, `status`, `mcp`, and `plugin` return
before boot (config and state load).
Place new subcommands deliberately. stdout is protocol/output-only (`mcp` writes
JSON-RPC, `history recap` writes HTML) - diagnostics go to stderr; never add a
`println!` on a path a subcommand can reach. Self-update needs `User-Agent` +
`Accept: application/octet-stream` on GitHub asset requests.
