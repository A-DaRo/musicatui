# Lua scripting

musicatui can load user-written Lua 5.4 plugins that react to playback events, call a curated API,
register commands and draw retained-mode screens. Scripting is enabled in default builds behind the
`scripting` feature.

## File locations

Plugins load at startup from the musicatui config directory (`$XDG_CONFIG_HOME/musicatui` when
`XDG_CONFIG_HOME` is absolute, otherwise `~/.config/musicatui`) in this order:

1. `init.lua`, if present.
2. Single-file plugins: `plugins/*.lua`, sorted by filename.
3. Directory plugins: `plugins/<name>/`, sorted by name. Entry point is `main.lua` (falling back
   to `init.lua`). Directories starting with `.` are ignored.

Each directory plugin's folder is added to Lua's `package.path`, shared across all plugins, so
give helper modules distinctive names (for example plugin-prefixed) to avoid module cache
collisions.

Load errors are logged and shown in the status line without stopping other plugins from loading.

## Trust and safety

Plugins are not sandboxed. They have the full Lua standard library (`io`, `os`, etc.) and can make
arbitrary HTTP requests via `musicatui.http_get` and `musicatui.http_post`. Only install plugins
you trust.

## Managing plugins

Requires `git` on `PATH`:

```sh
musicatui plugin add owner/repo [--force]        # GitHub shorthand or full git URL
musicatui plugin list                            # alias: ls
musicatui plugin update [name]                   # fast-forward one or all tracked plugins
musicatui plugin remove <name>                   # alias: rm
musicatui plugin new <name> [--force]            # scaffold a new plugin directory
```

Tracked plugins are shallow-cloned into `plugins/<name>/` and recorded in `plugins.lock`. Restart
musicatui after installing or updating. Bind commands registered by plugins under
`plugin_commands:` in `config.yml`.

See [`PLUGINS.md`](../PLUGINS.md) for community plugins.

## The `musicatui` API

A global table named `musicatui` is exposed to every plugin. For backwards compatibility with
plugins written before the rename, `spotatui` is also bound as an alias pointing to the same table.

### Version

- `musicatui.api_version` — integer API version (currently `7`).
- `musicatui.require_api(n)` — raises a load error if `api_version < n` (positive integer).

```lua
musicatui.require_api(7)
```

### Events

Register callbacks with `musicatui.on(event, fn)`. Unknown event names raise an error. Multiple
callbacks per event are allowed.

| Event | Argument | Fires when |
| --- | --- | --- |
| `start` | none | App finishes first render |
| `quit` | none | App is shutting down |
| `track_change` | playback table or `nil` | Current track identity changes |
| `playback_state_change` | playback table or `nil` | Playing/paused state changes |
| `seek` | playback table or `nil` | Same track and play state; progress jumps backward > 1.5 s or forward > 6.5 s |
| `volume_change` | playback table or `nil` | Volume percentage changes |
| `queue_change` | none | Queue URI list changes |
| `shuffle_change` | playback table or `nil` | Shuffle flips between two snapshots |
| `repeat_change` | playback table or `nil` | Repeat mode changes between two snapshots |
| `search_results` | none | New search results arrive |
| `route_change` | `{ name = "..." }` | Active route changes (see Navigation below) |

### Reads

Synchronous reads return snapshots refreshed before callbacks run:

- `musicatui.playback()` — playback table, or `nil` when nothing is playing.
- `musicatui.current_track()` — track table, or `nil`.
- `musicatui.playlists()` — array of playlist tables (cached).
- `musicatui.queue()` — `{ currently_playing = item or nil, items = { ... } }` (cached).
- `musicatui.search_results()` — `{ tracks = { ... }, playlists = { ... } }` (cached).
- `musicatui.current_route()` — current route name string.
- `musicatui.config()` — `{ theme = { ... }, behavior = { ... } }` snapshot.

Playback table:

```lua
{
  track = {
    uri, name, artists = { ... }, album, duration_ms,
    id, album_id,
    artist_refs = { { id, name }, ... },
    is_playable, is_local, track_number, explicit,
    image_url, release_date,
  } or nil,
  is_playing = bool,
  progress_ms = number,
  shuffle = bool,
  ["repeat"] = "off" | "track" | "context",
  volume_percent = number or nil,
}
```

`repeat` is a Lua keyword, so index it with `pb["repeat"]`.

### Async data reads

Callbacks follow `callback(data, err)` and are one-shot (15-second timeout delivers
`(nil, "request timed out")`):

- `musicatui.get_playlists(cb)` — `cb(playlists, err)`
- `musicatui.get_queue(cb)` — `cb({ currently_playing, items }, err)`; each item is
  `{ kind = "track", track = { ... } }`
- `musicatui.get_search_results(query, cb)` — `cb({ tracks, playlists }, err)`
- `musicatui.get_lyrics(cb)` — `cb({ status, lines }, err)`, where `status` is
  `"not_started" | "loading" | "found" | "not_found"` and each line is `{ time_ms, text }`. Safe to
  call inside a `track_change` handler (waits for the new track's lyrics).

### Actions

Actions are queued and applied through the shared `Action` layer:

- `musicatui.play()` / `musicatui.pause()`
- `musicatui.next()` / `musicatui.previous()`
- `musicatui.seek(ms)`
- `musicatui.set_volume(pct)` (clamped to `0..=100`)
- `musicatui.shuffle(on)`
- `musicatui.search(query)`
- `musicatui.notify(msg, ttl_secs?)` (default TTL 4 s)
- `musicatui.set_repeat(mode)` (`"off"`, `"track"` or `"context"`)
- `musicatui.cycle_repeat()`
- `musicatui.play_uri(uri)` — plays a single `youtube:`, `soundcloud:` or `bandcamp:` track URI;
  other schemes raise an error
- `musicatui.playlist_add_track(playlist, track)`
- `musicatui.playlist_remove_track(playlist, track, position)` (0-based `position`, required)

### Timers

- `musicatui.set_timeout(ms, fn) -> handle`
- `musicatui.set_interval(ms, fn) -> handle` (`ms >= 1`)
- `musicatui.cancel_timer(handle)`

Timers fire on the UI tick loop (`behavior.tick_rate_milliseconds`, max 999 ms). Intervals whose
callback errors are removed after the first failure.

### Navigation

- `musicatui.navigate(target)` — valid targets: `home`, `queue`, `settings`, `devices`, `help`,
  `lyrics`, `analysis`, `miniplayer`. Unknown targets raise.
- `musicatui.back()` — pop the navigation stack.
- `musicatui.current_route()` — returns one of: `lyrics`, `cover_art`, `miniplayer`, `error`,
  `home`, `playlist_detail`, `play_queue`, `player`, `playlists`, `search`, `search_collection`,
  `track_table`, `analysis`, `source_picker`, `dialog`, `exit_prompt`, `settings`, `help`, `queue`,
  `stats`, or `plugin:<name>` for plugin screens.

### Persistent storage

Flat JSON object per plugin stored at `plugin-data/<namespace>.json` in the config directory.
Values must be JSON-serializable; secrets should not be stored here.

- `musicatui.storage_get(key)`
- `musicatui.storage_set(key, value)` (`nil` removes the key)
- `musicatui.storage_remove(key)`
- `musicatui.storage_keys()`

Writes are flushed periodically and on exit.

### Reading configuration

`musicatui.config()` returns `{ theme, behavior }`:

- `theme`: map of theme field names to `"r, g, b"` or named color strings (round-trips with
  `musicatui.set_theme`).
- `behavior`: `seek_milliseconds`, `volume_increment`, `tick_rate_milliseconds`,
  `animation_tick_rate_milliseconds`, `enable_text_emphasis`, `show_loading_indicator`,
  `enforce_wide_search_bar`, `liked_icon`, `shuffle_icon`, `repeat_track_icon`,
  `repeat_context_icon`, `playing_icon`, `paused_icon`, `set_window_title`, `shuffle_enabled`,
  `sidebar_width_percent`, `playbar_height_rows`, `library_height_percent`, `active_source`.

Credentials and Discord client ID are never exposed.

### Logging and JSON

- `musicatui.log(msg)` — write an info-level log line.
- `musicatui.json_decode(json)` — parse JSON (note: JSON `null` decodes to a truthy sentinel;
  compare against `musicatui.json_decode("null")`).
- `musicatui.json_encode(value)` — encode to compact JSON.

### HTTP requests

Only `http://` and `https://` URLs are allowed. Requests time out after 30 seconds.

- `musicatui.http_get(url, callback)`
- `musicatui.http_post(url, body, headers, callback)` (`headers` is a string table or `nil`)

Callbacks receive `callback(resp, err)`:

- Success: `resp = { status, ok, body }`, `err = nil` (4xx/5xx set `resp.ok = false`).
- Transport failure: `resp = nil`, `err = string`.

## Commands and keybindings

- `musicatui.register_command(name, fn)` — non-empty name without whitespace; duplicates raise.

Bind commands in `config.yml`:

```yaml
plugin_commands:
  toggle_lyrics: "ctrl-l"
  show_stats: "ctrl-k"
```

Invalid keys, reserved keys, or keys already bound to a named action are skipped with a warning.

## UI extensions

### Playbar segment

`musicatui.set_playbar(text_or_nil)` sets or clears a persistent segment for the calling plugin in
the playbar title.

### Popup

`musicatui.popup(title, lines)` opens a modal dialog (`j`/`k`/arrows scroll, `Esc`/`q` close).
`lines` is a single string or an array of strings and `{ text, fg?, bold?, italic? }` tables.

### Theme overrides

`musicatui.set_theme(tbl)` applies runtime-only color overrides (not written to `config.yml`).
Valid fields: `active`, `banner`, `error_border`, `error_text`, `hint`, `hovered`, `inactive`,
`playbar_background`, `playbar_progress`, `playbar_progress_text`, `playbar_text`, `selected`,
`text`, `background`, `header`, `highlighted_lyrics`, `analysis_bar`, `analysis_bar_text`.

### Custom screens

Retained-mode full-screen views:

- `musicatui.register_screen(name, spec)` — `spec` has `title?`, `on_key(key)` (required),
  `on_open?()`, `on_close?()`.
- `musicatui.set_screen(name, widgets)` — up to 8 nesting levels and 256 widgets.
- `musicatui.show_screen(name)`
- `musicatui.close_screen(name)`

Widget types:

- `{ type = "paragraph", lines = <lines>, scroll? }` (`scroll` defaults to `true`)
- `{ type = "list", items = <lines>, title?, selected? }` (`selected` is 1-based)
- `{ type = "gauge", ratio, label? }` (`ratio` clamped `0..=1`)
- `{ type = "cover_art", source = "current", fit = "contain" | "scale" }` (at most one per screen)
- `{ type = "row", children = { ... } }` / `{ type = "column", children = { ... } }`

Any widget accepts `width` or `width_percent` (`1..=100`) and `height` or `height_percent`
(`1..=100`). Setting both absolute and percentage on the same axis raises an error.

## Error behavior

Plugin errors cannot crash musicatui. A callback that errors or panics is logged, shown in the
status bar for 6 seconds using the error color, and disabled while all other callbacks continue
running.

## Sample `init.lua`

```lua
musicatui.require_api(7)

musicatui.on("track_change", function(pb)
  if pb and pb.track then
    musicatui.notify("Now playing: " .. pb.track.name .. " by " .. table.concat(pb.track.artists, ", "), 4)
  end
end)

musicatui.on("start", function()
  musicatui.log("plugins loaded, api version " .. musicatui.api_version)
end)
```
