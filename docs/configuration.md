# Configuration

musicatui reads `config.yml` from its config directory:

- `$XDG_CONFIG_HOME/musicatui/config.yml` when `XDG_CONFIG_HOME` is set to an absolute path.
- `~/.config/musicatui/config.yml` otherwise.

Pass `--config <path>` to use a different file.

All fields are optional; omitted values use built-in defaults. Simple settings can be changed live
in the **Settings** screen (`Alt-,`, or `Ctrl+,` on macOS). Press `/` there to filter rows by name
or config key. Structured sections (`format:`, `tables:`, `playbar_control_labels`) are edited in
the file directly; saving from Settings preserves `format:`, `tables:` and `plugin_commands:`.

Runtime state lives separately in `$XDG_STATE_HOME/musicatui/state.yml` (or
`~/.local/state/musicatui/state.yml`). It stores volume, shuffle, active source, resized pane
dimensions and pane layout. Local listening history also lives under the state directory.

Old config and state files containing removed keys keep loading: unknown keys are ignored.

## Invalid values and defaults

Most invalid values log a warning and fall back to the built-in default. Fatal errors are YAML
syntax errors, `volume_increment` outside `0..=100`, and `tick_rate_milliseconds` or
`animation_tick_rate_milliseconds` outside `1..=999`.

## Interface language

`behavior.language` accepts `auto` (default), `en`, `zh-Hans` and `zh-Hant`. Common spellings such
as `zh-CN`, `zh_CN`, `zh`, and `ZH-HANS` are accepted and saved canonically. Unknown values warn
and fall back to `auto`.

`auto` checks the first nonempty value of `LC_ALL`, `LC_MESSAGES`, or `LANG` at startup. On
macOS it falls back to `AppleLanguages`; on Windows it uses the UI culture. Non-Chinese locales
use English. `LANGUAGE` is not used. CLI output and logs stay English.

## Timing, volume and scrolling

```yaml
behavior:
  language: auto                      # auto | en | zh-Hans | zh-Hant
  seek_milliseconds: 5000             # seek step for < and >
  tick_rate_milliseconds: 250         # UI event-loop cadence (1..=999)
  animation_tick_rate_milliseconds: 16 # animation cadence (1..=999)
  status_message_ttl_percent: 100     # scales status message duration (10..=1000)
  volume_increment: 10                # step for + and - (0..=100)
  # volume_percent: 80                # initial default only; saved runtime volume wins once set
  volume_follows_system: true         # default true on Linux (uses wpctl, and pw-mon for instant updates), false elsewhere
  table_scroll_padding: 5             # rows kept visible below selection
```

## Sources, `yt-dlp` and sign-in

musicatui plays YouTube Music, SoundCloud and Bandcamp through `mpv` and `yt-dlp`.

```yaml
behavior:
  # ytdlp_path: "/path/to/yt-dlp"    # optional; defaults to `yt-dlp` on PATH
  credential_command: "webtoken get"  # helper program; "" disables it
  cookies_from_browser: ""            # e.g. "firefox" or "firefox:<profile>"; "" disables it
```

See [Sign-in](sign-in.md) for the full credential lookup order, environment variables and cookie
file privacy rules.

`yt-dlp` calls pass `--ignore-config` and `--no-download-archive` so personal download settings do
not break playback. For YouTube-only `yt-dlp` options (proxy, JS runtime, ffmpeg location), set
`MUSICATUI_YTDLP_ARGS` as a JSON array of strings:

```sh
export MUSICATUI_YTDLP_ARGS='["--js-runtimes","node"]'
musicatui
```

`MUSICATUI_YTDLP_ARGS` applies only to YouTube calls. For YouTube Music HTTP search proxies, set
`HTTPS_PROXY`.

## Web pages

`o` and `f` open track and search pages in a browser using `behavior.web_open`:

```yaml
behavior:
  web_open: system                    # system | firefox-profile | chromium-app | custom
  web_open_profile: ""                # Firefox profile for firefox-profile
  web_open_browser: "chromium"        # browser binary for chromium-app
  web_open_command: ""                # command for custom (<words...> <site> <url>)
```

See [Web pages](web-pages.md) for examples and migration behavior.

## Autoplay mixes and cross-feed

```yaml
behavior:
  mix_autoplay: true                  # append related tracks when the queue runs out
  mix_weights:                        # tracks per round from each site (0 omits a site)
    youtube: 3
    soundcloud: 2
    bandcamp: 1
  crossfeed_enabled: true             # mirror qualified listens between YouTube and SoundCloud
  crossfeed_dry_run: false            # match and log cross-feed without sending
```

With `mix_autoplay: true`, when the queue runs out musicatui builds a mix of up to ten tracks from
the last five qualified listens, interleaving YouTube Music, SoundCloud and Bandcamp according to
`mix_weights`. Recent plays (last 200 listens) are not repeated.

With `crossfeed_enabled: true`, qualified listens are mirrored between YouTube and SoundCloud
when a confident match exists on the other platform. See
[Cross-source playlists](cross-playlists.md#history-cross-feed) for limits, logging and trade-offs.

## Offline copies

```yaml
behavior:
  offline_dir: "~/Music/musicatui"
```

Playlists marked offline download copies into `<offline_dir>/<playlist folder>/`. A leading `~`
expands to your home directory.

## Cover art and dithering

Requires the `cover-art` feature (included in default builds).

```yaml
behavior:
  draw_cover_art: true
  draw_cover_art_forced: false        # fallback rendering on terminals without graphics protocols
  playbar_cover_art_size_percent: 100 # 25..=200
  cover_art_theme: false              # recolor UI accents from the current cover art
  cover_art_dither: false
  cover_art_dither_algorithm: stucki  # stucki | bayer8x8 | atkinson
  cover_art_dither_pixel_scale: 1     # 1..=3
theme:
  cover_art_dither_color: auto        # "auto" (follows playbar_progress), named color, or "r, g, b"
```

## Startup route and session resume

```yaml
behavior:
  startup_route: home                 # home | stats
  startup_behavior: continue          # continue | play | pause
  now_playing_panel_on_startup: false
```

- `startup_route` accepts `home` (default) or `stats`. Unknown values warn and fall back to `home`.
- `startup_behavior` controls playback when restoring the last session (`continue` preserves the
  previous play/pause state, `play` always starts, `pause` always pauses).

## Audio visualizer

Press `v` to open the visualizer and `V` to cycle styles: `Cava`, `BarGraph`, `HeadUnit`,
`AnalogVu`, `Winamp`, `PhosphorScope`, `Outrun`, `RackEq`, `Cassette`.

```yaml
behavior:
  visualizer_style: Cava
```

Older `Classic` and `Equalizer` values are accepted as aliases for `Cava`.

On Linux, PipeWire (`audio-viz`) captures monitor audio automatically with no extra setup. The
`audio-viz-cpal` backend is also enabled in default builds; on macOS, install a virtual loopback
device such as BlackHole or Loopback and select it as your default input.

## Listening history

musicatui writes local play history to `$XDG_STATE_HOME/musicatui/history/listens.jsonl` (or
`~/.local/state/musicatui/history/listens.jsonl`). It powers the Stats view and
`musicatui history recap`.

## Layout

```yaml
behavior:
  sidebar_position: left              # left | right | hidden
  playbar_position: bottom            # bottom | top
  # sidebar_width_percent: 20         # initial default only; saved runtime size wins
  # library_height_percent: 30        # initial default only; saved runtime size wins
  # playbar_height_rows: 6            # initial default only (0..=50; 0 hides playbar)
  small_terminal_width: 150
  small_terminal_height: 45
  enforce_wide_search_bar: false
```

- `sidebar_position: hidden` auto-reveals the sidebar when it receives focus or hover.
- Runtime resizing persists in `state.yml` (`pane_layout` stores detached panes).
- `enforce_wide_search_bar: true` forces the full-width top search bar regardless of terminal width.

### Detached panes

Full-screen views (lyrics, visualizer, cover art, queue, mini player) can detach into split panes
with `Alt+d`, close with `Alt+x`, focus with `Alt+h/j/k/l`, swap with `Alt+H/J/K/L`, rotate split
with `Alt+r`, resize with `Alt+=`/`Alt+-`, and reset with `Alt+0`.

## Other behavior keys

| Key | Default | Description |
| --- | --- | --- |
| `enable_text_emphasis` | `true` | Bold and italic text styling |
| `banner_gradient` | `true` (`false` on `Terminal (ANSI)`) | Animated RGB gradient on the home banner |
| `show_loading_indicator` | `true` | Show loading spinner in the UI |
| `disable_mouse_inputs` | `false` | Disable mouse input |
| `enable_lyrics` | `true` | Fetch lyrics for the playing track |
| `keepawake_enabled` | `true` | Prevent system sleep while playing |
| `enable_media_keys` | `true` | React to OS media keys / MPRIS |
| `enable_discord_rpc` | `true` | Publish playing track to Discord Rich Presence (`discord-rpc` feature) |
| `discord_rpc_client_id` | unset | Override the built-in Discord application ID |
| `mcp_enabled` | `true` | Open the loopback MCP control socket (`mcp-server` feature); see [MCP setup](mcp-setup.md) |

## Icons

All icons live under `behavior:` and can be edited in Settings:

```yaml
behavior:
  # Free-form width
  liked_icon: "♥"
  shuffle_icon: "🔀"
  repeat_track_icon: "🔂"
  repeat_context_icon: "🔁"
  paused_icon: "⏸"
  active_source_icon: "●"
  list_highlight_icon: "▶"

  # Fixed-width: must be exactly one terminal column wide
  playing_icon: "▶"
  gauge_filled_icon: "⣿"
  gauge_unfilled_icon: "⣉"
```

If a fixed-width glyph is wider than one terminal column, musicatui logs a warning and falls back
to the default.

## Playbar control labels

Override clickable playbar button labels in `config.yml` (empty string resets to default):

```yaml
behavior:
  playbar_control_labels:
    prev: "⏮"
    play_pause: "[PLAY/PAUSE]"
    next: "⏭"
    shuffle: "shfl"
    repeat: "rpt"
    like: "♥+"
    vol_down: "vol-"
    vol_up: "vol+"
```

## Format templates

```yaml
format:
  playbar_status_source: "{state} ({source}{queue}{shuffle}{repeat} | Volume: {volume}%)"
  window_title: "{title}{artist}"
```

Valid placeholders:

- `playbar_status_source`: `{state}`, `{source}`, `{queue}`, `{shuffle}`, `{repeat}`, `{volume}`.
  `{queue}`, `{shuffle}` and `{repeat}` include their own leading ` | ` separators and collapse to
  empty strings when not applicable.
- `window_title` (applied when `set_window_title: true`): `{title}`, `{artist}` (`{artist}`
  includes its leading ` — ` separator and collapses when empty).

Escape literal braces as `{{` or `}}`. Invalid placeholders fall back to the default template with
a warning.

## Tables

Customize the columns of the track table under `tables.songs`:

```yaml
tables:
  songs:
    - { id: liked }
    - { id: title, width_percent: 40 }
    - { id: artist, header: "Band", width_percent: 30 }
    - { id: album }
    - { id: length }
```

Default columns: `liked`, `title`, `artist`, `album`, `length`. Additional valid IDs: `index`,
`year`.

Each entry accepts `id` (required), `header` (optional override), and either `width_percent`
(`> 0`, total must not exceed `100`) or `width` (non-zero cell count), not both. Invalid
definitions fall back to defaults with a warning.

## Keybindings, theme and plugins

- `keybindings:` — see [Keybindings](keybindings.md).
- `theme:` — see [Themes](themes.md).
- `plugin_commands:` — maps Lua plugin command names to keys; see [Scripting](scripting.md).

A commented sample lives in [`examples/config.example.yml`](../examples/config.example.yml).

## Environment variables

| Variable | Use |
| --- | --- |
| `MUSICATUI_YTDLP_COOKIES_YOUTUBE` | Netscape cookies file for YouTube |
| `MUSICATUI_BANDCAMP_COOKIES` | Netscape cookies file for Bandcamp |
| `MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN` | SoundCloud OAuth token |
| `MUSICATUI_YTDLP_ARGS` | JSON array of extra `yt-dlp` options for YouTube calls only |
| `MUSICATUI_CROSS_PLAYLISTS_PATH` | Full path to `cross_playlists.yml` |
| `MUSICATUI_YOUTUBE_REGION` | Region code for YouTube Music searches |
| `MUSICATUI_AUDIO_BACKEND` | Set to `builtin` to use rodio instead of `mpv` |
| `MUSICATUI_LOG` | Log level: `off`, `error`, `warn`, `info` (default), `debug`, `trace` |

## Logging

Every run writes a log file to `$TMPDIR/musicatui_logs/musicatui_<timestamp>.log` (or
`%TEMP%\musicatui_logs\...` on Windows). The path is printed at startup and exit.

Pass `--debug` (equivalent to `MUSICATUI_LOG=debug`) or set `MUSICATUI_LOG=<level>`. When both are
set, the more verbose level wins. Request headers, tokens and cookies are never logged, though
`debug` and `trace` logs can include played pages or response details — read a log before sharing
it publicly.
