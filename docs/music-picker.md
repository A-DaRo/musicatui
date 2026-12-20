# Music Picker browser add-on

[Music Picker](https://github.com/A-DaRo/bandcamp-picker) is an optional browser add-on for
Bandcamp, YouTube and SoundCloud. It lets you send tracks directly from the browser into
musicatui's [cross-source playlists](cross-playlists.md) and link matching copies across sites.

## What it does

- Adds checkboxes and queue buttons on Bandcamp, YouTube and SoundCloud pages so you can send
  selected tracks or whole releases to musicatui.
- Offers a match action when picking an alternate copy of a track you opened with `f` from the
  Player view.
- Hands each pick to your system via `music-queue://` links.

## `music-queue://` URLs

The add-on emits custom-scheme links for two actions:

- `music-queue://add`: adds a track to a cross playlist with its URL, artist, title and duration.
- `music-queue://match`: links a track URL as the chosen copy of the waiting or matching cross
  playlist entry.

Your desktop environment's URL handler for `x-scheme-handler/music-queue` parses the URL and
invokes the corresponding `musicatui cross` command.

## CLI commands used by the handler

### Adding a track

```sh
musicatui cross add <url> --verified --artist "<artist>" --title "<title>" --duration-ms <ms>
```

- `--playlist <NAME>` picks the target playlist (defaults to `Inbox`).
- `--verified` marks this copy as explicitly chosen by the user so musicatui prefers it during
  playback.
- `--artist`, `--title` and `--duration-ms` avoid an extra metadata fetch when the browser page
  already provides them.

### Matching a copy

```sh
musicatui cross match <url> [--artist "<artist>" --title "<title>" --duration-ms <ms>]
```

- Links `<url>` as the verified copy of the track waiting from the Player view's `f` key, across
  every cross playlist that contains it.
- Passing `--artist`, `--title` and `--duration-ms` verifies that the match belongs to the waiting
  track.
- To target a specific library track instead of the waiting one, use `--entry <KEY>` (from
  `musicatui cross tracks`).
- To match against the currently playing track (requires `behavior.mcp_enabled: true`), use
  `--now`.

See [Cross-source playlists](cross-playlists.md) for the full `cross` CLI reference and file
format, and [Web pages](web-pages.md) for configuring how `o` and `f` open browser windows.
