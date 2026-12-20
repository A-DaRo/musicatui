# AGENTS.md

This file provides guidance to coding agents (Claude Code, Codex, Copilot and others)
when working with code in this repository. `CLAUDE.md` imports it: edit this file only.

## What this is

A terminal music player. It plays YouTube Music, SoundCloud and Bandcamp by
running `yt-dlp` and decoding the audio through one shared rodio sink. It also
carries a Lua plugin engine, an MCP server, MPRIS and Discord presence, and a
cover-art and audio-visualizer view. The crate and the binary are named
`musicatui`.

## Build & Run

```bash
# Default build: tui, youtube, mcp-server, scripting, mpris, discord-rpc,
# audio-viz, audio-viz-cpal, cover-art
cargo run

# Slim build: the terminal UI only, nothing that plays audio. Fastest iteration.
cargo run --no-default-features --features tui
```

## Opening a PR

Before you open a PR, read `CONTRIBUTING.md` and follow its "Using AI Tools" section.
Show your user the full diff and the PR text first, and never open a PR on your own.

## CI Checks (run before opening a PR)

```bash
cargo fmt --all
cargo clippy -- -D warnings
cargo clippy --no-default-features --features tui -- -D warnings
cargo test
cargo test --no-default-features --features tui
```

`.github/workflows/ci.yml` runs `check`, `test` and `clippy` on the default
features and on the slim set, plus a `macos` job (`check` and `clippy` only).
Every CI leg passes `--locked`, so regenerate `Cargo.lock` after any
`Cargo.toml` edit. CI runs `clippy` on the bin target only, so lints in
`#[cfg(test)]` code are not gated; run `cargo test` to compile test code.
Details: `.github/workflows/AGENTS.md`.

### Run a single test

```bash
cargo test --no-default-features --features tui <test_name>
```

A filter that matches nothing still exits 0: check that the `N filtered out`
count says your test ran.

## Architecture

One cargo package: a `[lib]` (`src/lib.rs`, private modules, public API
`run_cli`) and one `[[bin]]` shim in `src/bin/musicatui.rs`. Five units under `src/`:

| Unit | Role |
|------|------|
| `core/` | Central state (`App`), the tick scheduler (`driver/`), the shared action vocabulary (`action/`), config and state persistence, and the domain types (`plugin_api`, `pagination`, `source`) |
| `infra/` | Sources and services: `youtube/` (YouTube Music, SoundCloud, Bandcamp through yt-dlp), `queue/`, `audio/` (the rodio sink, visualizer capture), `network/` (the IoEvent handlers), `scripting/` (Lua), `dj/` and `mcp/`, `history.rs`, MPRIS, Discord presence |
| `tui/` | Terminal UI: the event and render loop (`runner.rs`), key plumbing (`event/`), per-block input handlers (`handlers/`), immutable draw functions (`ui/`) |
| `cli/` | clap subcommands: playback control, listening history, MCP relay, plugin management |
| `runtime/` | `mod.rs::run_cli` (entry point and CLI dispatch), `bootstrap.rs::boot` (config and `App` construction), `pump.rs::start_tokio` (the IoEvent pump), `startup.rs` (the UI launch), `instance.rs` (the single-instance lock), `logging.rs` |

### Data flow

```text
crossterm thread (tui/event/) -> runner.rs loop (draws the frame, then reads one event)
  -> runner::dispatch_key   - exit prompt, ActiveBlock::Input, the configurable back key
  -> handlers::handle_app   - plugin popup modal, help filter, global keybindings
  -> handle_block_events    - dispatches to the per-screen handler
  -> app.dispatch(IoEvent)  - hands async work to the pump in runtime/pump.rs
       -> source routers by URI scheme (YouTube, Bandcamp, SoundCloud)
       -> mutates App state; tui/ui/ re-renders from App on the next frame
```

Everything on a timer lives in `core/driver/` (`Driver::tick`): the playback
tick, presence sync, the window title, lyrics and cover-art scheduling, queue
auto-advance and `last_session.yml` persistence. The runner calls
`driver.tick` with the frontend-geometry inputs.

### Sources

- `Source` (`core/source.rs`) is `YouTube` (the default), `Bandcamp` or
  `SoundCloud`. It decides what the browse screens show and what search uses;
  it never changes playback routing, which goes by URI scheme
  (`core/queue.rs::queue_item_source`).
- All three decode through one shared rodio sink, `LocalPlayer`
  (`src/infra/audio/player.rs`). Each track is downloaded to a temp file by
  `yt-dlp` first. A failed download retries once through the embedded player
  clients (`web_embedded,tv_embedded`).
- Set the `advancing` flag synchronously before dispatching a track change:
  the sink is empty for the whole download and decode, and the tick would
  otherwise re-fire auto-advance and skip several tracks.
- YouTube is unofficial-fragile by design: when it breaks, the fix is a newer
  `yt-dlp`, not a code change.
- Old `state.yml`, `last_session.yml` and config files may still name sources
  that no longer exist. They must keep loading: `Source` reads an unknown name
  as the default source, and read errors on `last_session.yml` are logged and
  ignored.

### Navigation and routing

`App` holds a private navigation stack of `Route` values (`id: RouteId`,
`active_block: ActiveBlock`, `hovered_block: ActiveBlock`).

- `push_navigation_stack(RouteId::X, ActiveBlock::X)` is a no-op when the top
  route already has that `RouteId`; follow it with `set_current_route_state`
  when focus must move anyway.
- `pop_navigation_stack()` refuses to empty the stack.
- The stack is private: go through `get_current_route` / `set_current_route_state`.

### The `core/app/` module folder

- Import from `crate::core::app`, never the submodule path.
- A field with no writer outside `core/app/` is private. An outside reader
  gets an intent-named getter; a handler mutates shared state only through an
  `App` method or `app.apply(Action::...)`.
- Presentation state (cursors, selections, scroll offsets, edit buffers,
  focus, popup flags) lives in `App.view: ViewState` (`core/app/view.rs`). A
  pending operation, or anything a second frontend would also need, stays on
  `App`.
- `dispatch` pins the global loading spinner; long work with its own progress
  surface uses `dispatch_without_spinner`.

More rules: `src/core/app/AGENTS.md`.

## Key Conventions

### Dispatching async work

Call `app.dispatch(IoEvent::...)` from a handler; never call async code
directly from handlers or UI code. Draw functions take `&App` and must not
mutate. Rules for a new `IoEvent`: `src/infra/network/AGENTS.md`.

### The shared Action vocabulary

`src/core/action/` holds `Action` (one enum of frontend-neutral state
changes) and `App::apply`, the single write path. The Lua engine, the DJ and
MCP tools and the TUI handlers mutate `App` through it. Payloads are strings,
scalars and `core::plugin_api` snapshot types; address items by identity (URIs,
ids, names), never by list ordinal. Details: `src/core/action/AGENTS.md`.

### Paginated results

Page caches are `ScrollableResultPages<Paged<T>>` (`core/pagination.rs`).
Insert with `upsert_page_by_offset`, never `add_pages`, and key and dedupe by
`page.offset`. Caches may be sparse. Background prefetch carries a generation
snapshot and re-checks it after every await; every background write into `App`
re-checks its generation so a stale task cannot write into a reloaded view.

### Status messages and errors

- In sync code use `app.set_status_message(msg, ttl_secs)` or
  `app.set_error_status_message(...)`; errors block normal messages until they
  expire. In the async network layer use `self.show_status_message(msg, ttl).await`.
- `App::handle_error(e)` records the message in `api_error` and pushes
  `RouteId::Error`. Dismiss with `app.clear_api_error()`, never by clearing the
  string or popping the route by hand. A non-empty `api_error` is the CLI's
  failure signal, so do not move a call site off `handle_error` unless it is
  unreachable from the CLI.
- Close dialogs with `app.clear_dialog_state()`; do not hand-clear the fields.

### User-configurable keybindings

Check `app.user_config.keys.<action>` instead of hard-coding key literals for
global actions (`handle_app` in `src/tui/handlers/mod.rs`). Adding a binding
means fields on both `KeyBindings` and `KeyBindingsString` in
`src/core/user_config.rs`, a `help_entries` row in `src/tui/keymap.rs`, and,
when the key produces an `Action`, that variant's `default_binding` arm.

### Requirements

`core/requirement.rs` says what a row or key needs (`Requirement::{None,
Capability(_)}`) and `App::availability(req)` answers
for the active source. A row with a rebindable key stays visible with the
`hint()` as a suffix; a row with a fixed key is hidden.

### Config and on-disk files

| File | Owner | Contents |
|------|-------|----------|
| `config.yml` (config dir) | `core/user_config.rs` | hand-editable settings, keys, theme |
| `state.yml` (state dir) | `core/state.rs` | machine-written runtime values |
| `last_session.yml` (state dir) | `core/persisted_playback.rs` | playback and queue to restore |

- All paths resolve through `core/paths.rs`, never `dirs::` directly.
- A value that changes as the app runs goes in state, never config.
  `state.yml` saves are read-modify-write sparse patches so a second running
  instance is never clobbered; never write a whole snapshot.
- Sensitive writes go through `core::auth::write_private_file_atomic`;
  `config.yml` can carry plaintext secrets, so never log the serialized config.
- Adding a `behavior.*` setting means edits in `core/user_config.rs`
  (`BehaviorConfigString`, `BehaviorConfig`, `UserConfig::new`,
  `load_behaviorconfig`, `save_config`) plus matching arms in
  `core/app/settings_schema.rs` and `settings_apply.rs`, coupled only by the
  raw `"behavior.<name>"` string id; a typo silently drops the write.

### Feature flags

- `default` = `tui, youtube, mcp-server, scripting, mpris, discord-rpc,
  audio-viz, audio-viz-cpal, cover-art`.
- `tui` gates `mod tui` and the terminal-only crates. `youtube` pulls the
  decode and queue features (`audio-decode`, `queue`, `queue-download`).
- Cover art is two features: `art-decode` is the frontend-agnostic decode half;
  `cover-art` layers the ratatui-image rendering on top.
- `audio-viz` (PipeWire, Linux only) and `audio-viz-cpal` are visualizer
  capture backends, not playback.
- `dj-core` is the shared part of the DJ tools, pulled in by `mcp-server`.
- `scripting` (mlua Lua plugins) gates `src/infra/scripting/` and
  `src/cli/plugin.rs`; the slim build never compiles it, so verify scripting
  changes with a default `cargo test`.

### Domain-specific conventions

| Area | Read first |
|------|------------|
| A new TUI screen | `src/tui/AGENTS.md` |
| DJ tools | `src/infra/dj/AGENTS.md` |
| MCP server | `src/infra/mcp/AGENTS.md` |
| Lua plugins | `src/infra/scripting/AGENTS.md` |
| CLI subcommands | `src/cli/AGENTS.md` |
| CI workflows | `.github/workflows/AGENTS.md` |
| `core/app/` layout and error reporting | `src/core/app/AGENTS.md` |
| A new `Action` variant | `src/core/action/AGENTS.md` |
| A new `IoEvent` | `src/infra/network/AGENTS.md` |
| `LocalPlayer` and output-device loss | `src/infra/audio/AGENTS.md` |
| Queue repeat and shuffle | `src/infra/queue/AGENTS.md` |

### Testing conventions

- Tests are colocated (`#[cfg(test)] mod tests`). The one exception is `tests/tui.rs`: it needs the
  built `musicatui` executable (`CARGO_BIN_EXE_musicatui`), starts it with `--serve` in scratch
  folders and drives it through its socket with `src/runtime/drive.rs`, which it includes.
  UI tests use ratatui's `TestBackend`; HTTP tests bind a real `127.0.0.1:0`
  listener into an injected base-URL field.
- `App::new` is `#[cfg(test)]`-only. `App::default()` has no IoEvent channel
  and `dispatch` silently drops events: tests asserting on IoEvents use
  `fn app_with_x() -> (App, Receiver<IoEvent>)` and keep the receiver alive.
- `IoEvent` derives nothing: assert with
  `assert!(matches!(rx.try_recv(), Ok(IoEvent::X(..))))`.
- Never `std::env::set_var` in a test; split the env read into a
  `*_with(value, ...)` function and test that.
- Prefer extracting the decision into a pure function taking scalars instead
  of `&App`.
- Test names are behavior sentences without a `test_` prefix.
- Shared fixtures: `crate::core::test_helpers` crate-wide;
  `crate::core::app::test_support` inside `core/app/`.
