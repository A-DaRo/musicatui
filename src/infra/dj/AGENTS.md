### The DJ and the tool surface

The tool surface is defined once - `src/infra/dj/tools.rs::TOOLS`. MCP publishes
it verbatim; the in-TUI brain renders only the rows with `dj: true`
(`parse_dj_call`): the cross-playlist and status tools are MCP-only, because an
agent there acts on the user's request. Writes go through `app.apply(Action::…)`
or the IoEvent pump, so the routers handle them like a key press.

- **Lanes**: `AskDj` / `DjTopUp` run on the service lane (a brain call can take
  minutes; they touch only `App` and use `dispatch_without_spinner` - plain
  `dispatch` would pin the global spinner for the whole call). `DjToolCall` also
  runs on the service lane. A call whose caller already timed out
  (`responder.is_closed()`) runs nothing.
- **Calls without a search**: `DjToolCall::needs_network` reads the URIs, so a
  `play_now` or `queue_tracks` of URIs is answered in the executor without a
  catalogue lookup; `search_tracks` resolves through yt-dlp with the caller's
  original deadline, including time before it launches the process.
- **Turn guards**: `DjTurn::is_current` requires `thinking` and a matching
  generation and turn sequence. Only the matching `turn_seq` may clear
  `dj.thinking`. Without it, an abandoned turn clears its replacement's flag and
  the top-up fires a duplicate refill.
- The taste brief is aggregates and names only - no timestamps, IDs, or identity.
  That is a privacy property, not a token optimization.
