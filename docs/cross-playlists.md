# Cross-source playlists

A cross playlist stores tracks where each entry keeps its copies on Bandcamp, YouTube and
SoundCloud. musicatui plays the preferred copy and falls back to another site when a copy cannot be
streamed.

The file lives at `cross_playlists.yml` in the config directory (`~/.config/musicatui/` or
`$XDG_CONFIG_HOME/musicatui/`). Set `MUSICATUI_CROSS_PLAYLISTS_PATH` to the full path of a `.yml`
file to use a different location.

## File format

```yaml
version: 1
playlists:
  - name: Inbox
    offline: false
    entries:
      - artist: "Artist"
        title: "Track"
        duration_ms: 214000
        added: "2026-12-13T12:00:00Z"
        candidates:
          bandcamp:   { uri: "bandcamp:…", verified: true, streamable: true }
          youtube:    { uri: "youtube:5NV6Rdv1a3I" }
          soundcloud: { uri: "soundcloud:…" }
```

- `version` must be `1`. Any other version is refused and left untouched.
- `offline: true` keeps downloaded copies of entries in `behavior.offline_dir`
  (default `~/Music/musicatui`).
- Each candidate's `uri` uses its site's scheme (`bandcamp:`, `youtube:`, `soundcloud:`).
- `verified: true` marks a copy explicitly chosen by the user or matched via the browser add-on.
- `streamable: false` is recorded after a Bandcamp copy fails to stream so it is skipped until
  removed.
- `preferred: youtube` (or `bandcamp`, `soundcloud`) is the platform chosen in the Player. Its copy
  plays first; the others stay as fallback.
- `rejected` lists the copies that were unlinked. The automatic lookup never links them again;
  linking one by hand removes it from the list.
- Bandcamp and SoundCloud URIs encode the page URL as base64url so no character can be interpreted
  as a `yt-dlp` option.

Writes are atomic (temporary file + rename) and guarded by `cross_playlists.yml.lock`. If a stale
lock remains after a crash with nothing running, remove the lock file.

## Command line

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

| Subcommand | What it does |
| --- | --- |
| `add` | Add a Bandcamp, SoundCloud or YouTube URL or URI to `--playlist` (default `Inbox`). Fetches metadata with `yt-dlp` when `--artist` and `--title` are omitted. An existing entry (same normalised artist and title) gains the new copy instead of duplicating. |
| `list` | List all cross playlists, or the numbered entries of one playlist. |
| `remove` | Remove one entry by the 1-based index shown by `list`. |
| `delete` | Delete a whole cross playlist (prompts unless `--yes`). |
| `tracks` | List distinct tracks across all playlists as TSV lines (key, artist, title, duration, sites, playlists). The key is accepted by `match --entry`. |
| `match` | Set `<URL>` as the verified copy of the waiting track from the Player's `f` key, a specific `--entry <KEY>`, or the currently playing track with `--now`. |
| `now` | Print the currently playing track as a TSV picker line. |
| `play` | Start `<NAME>` (exact match first, then case-insensitive) in the running musicatui, replacing the queue. Pass `--shuffle` for random order. |

`now`, `match --now` and `play` require the `mcp-server` feature and a running musicatui with
`behavior.mcp_enabled: true`.

## Playing a cross playlist

Cross playlists appear in the **Playlists** view (`5`) alongside the built-in `Liked` playlist.
The file is re-read when the view loads, so CLI and browser add-on edits appear without restarting.

For each entry, musicatui picks the copy to play in this order:

1. Bandcamp, when `verified: true` and not marked `streamable: false`.
2. YouTube, then SoundCloud.
3. Bandcamp, when unverified and not marked `streamable: false`.

A copy marked `streamable: false` is always skipped.

### Choosing and unlinking a copy

In the Player, `Tab` moves to the copies row. `■` is the copy that plays, `□` another one, `──` a
missing one. The arrow keys choose, `Enter` plays the copy from the current position and remembers
the platform for the track, `o` opens its web page, and `x` unlinks it after a confirmation.
Unlinking applies to every playlist that holds the track. The only copy of a track cannot be
unlinked.

### Looking up missing copies

`r` in the Player (and, with `behavior.auto_cross_link`, a like or a save) looks for the copies a
track lacks. Candidates come from links on the track's page, MusicBrainz and a search on each site.
Every one has to pass three checks:

1. **Names.** The titles share key words, the artist appears on both sides, and version words
   (remix, live, edit, cover, instrumental, re-recorded, version and others) are on both titles or
   on neither.
2. **Length.** Within 3 seconds, or 45 seconds for a regular YouTube video. An unknown length fails.
3. **Audio.** Two passages of 25 seconds have to sound the same, at the same time shift. When the
   audio cannot be compared, nothing is linked.

Lookups are slow on purpose: one runs at a time, each site gets one search and at most two closer
looks, requests to a site are 2 seconds apart, and a site that refuses one is left alone for 15
minutes.

A track with no copy that plays has no audio to compare with. When such a track is started, a
search hit on YouTube Music or SoundCloud with the same normalised artist and title and the same
length (within 3 seconds) is used.

## History cross-feed

`behavior.crossfeed_enabled` defaults to `true`. When enabled, a qualified listen (longer than
30 seconds and at least half heard) is mirrored to the other platform when a confident match
exists:

- **YouTube listen → SoundCloud:** posts a play to SoundCloud's play-history endpoint using the
  SoundCloud OAuth token.
- **SoundCloud listen → YouTube:** runs `yt-dlp --mark-watched --simulate` with YouTube cookies.
  Without YouTube sign-in, it is skipped and logged.
- Bandcamp listens and likes are never mirrored.

See [Sign-in](sign-in.md) for configuring YouTube cookies and the SoundCloud OAuth token.

Limits and logging:

- At most one entry per track per day, and 200 per day total (tracked in `crossfeed-state.json`
  under the state directory, resetting at local midnight).
- After five consecutive SoundCloud failures, the SoundCloud side turns off for the session.
- `behavior.crossfeed_dry_run: true` matches and logs without sending anything.
- Every attempt is appended to `crossfeed.jsonl` in the state directory. Tokens and cookies are
  never written there.

Note that SoundCloud's play-history call is an undocumented web endpoint and can change or fail
without notice; synthetic history entries can also influence recommendations on the target site.
Set `behavior.crossfeed_enabled: false` to turn it off.

## Browser add-on

See [Music Picker](music-picker.md) for using the optional browser add-on and `music-queue://`
links with `musicatui cross add` and `musicatui cross match`.

## Environment variables

| Variable | Use |
| --- | --- |
| `MUSICATUI_CROSS_PLAYLISTS_PATH` | Full path to `cross_playlists.yml` |
| `MUSICATUI_YTDLP_COOKIES_YOUTUBE` | Netscape cookies file for YouTube |
| `MUSICATUI_BANDCAMP_COOKIES` | Netscape cookies file for Bandcamp |
| `MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN` | SoundCloud OAuth token |

See [Sign-in](sign-in.md) and [Configuration](configuration.md) for details.
