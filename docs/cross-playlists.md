# Cross-source playlists

A cross playlist is a list of tracks where each track keeps its copies on several sites:
Bandcamp, YouTube and SoundCloud. Musicatui plays the best copy that is available, and
falls back to the next one when a copy cannot be streamed.

The list lives in `cross_playlists.yml` in the app config directory. Set
`MUSICATUI_CROSS_PLAYLISTS_PATH` to the full path of a `.yml` file to use another
location. The file is shared by the `musicatui cross` commands, the YouTube sidebar, and
the browser add-on that adds Bandcamp tracks.

## File format

```yaml
version: 1
playlists:
  - name: Inbox
    entries:
      - artist: "Artist"
        title: "Track"
        duration_ms: 214000        # optional; needed to confirm a match
        added: "2026-12-13T12:00:00Z"
        candidates:
          bandcamp:   { uri: "bandcamp:…", verified: true, streamable: true }
          youtube:    { uri: "youtube:5NV6Rdv1a3I" }
          soundcloud: { uri: "soundcloud:…" }
```

- `version` must be `1`. A file with another version is refused and never rewritten.
- A candidate's `uri` must use its site's scheme (`bandcamp:`, `youtube:`, `soundcloud:`).
- `verified: true` means the copy was picked on purpose, by the user or by the add-on, or
  matched the entry exactly.
- `streamable: false` is written after a Bandcamp copy failed to play. The copy is then
  skipped until it is removed from the file.
- Bandcamp and SoundCloud URIs carry the track page address, encoded as base64url, so
  the URI has no characters that could be read as yt-dlp options.

A file that does not parse is an error, and it is left as it is.

## Command line

```sh
musicatui cross add <link> [--playlist NAME] [--verified] [--artist A --title T --duration-ms N]
musicatui cross list [NAME]
musicatui cross remove NAME INDEX
musicatui cross play NAME [--shuffle]
```

- `add` accepts a Bandcamp, YouTube or SoundCloud track link. Without `--artist` and
  `--title`, the metadata is read with yt-dlp and nothing is downloaded. The default
  playlist is `Inbox`.
- An entry that already exists (same normalised artist and title) gets the new copy
  instead of a second entry.
- `remove` takes the 1-based index that `list` shows.
- `play` starts the playlist in the running musicatui, from its first entry and replacing
  what is queued, in the same way as Enter on it in the YouTube sidebar. `--shuffle` deals
  the entries in a random order. It needs `behavior.mcp_enabled` (the same control channel
  as `musicatui mcp`); when musicatui is not running it exits with an error and plays nothing.
  It prints the tool's one-line answer. NAME is matched exactly first, then ignoring case.
- Writes are atomic: the file is written to a temporary file and renamed over the old
  one. A lock file (`cross_playlists.yml.lock`) keeps two commands from losing each
  other's edits. If a command finds the lock held and nothing running, delete the lock
  file.

## Playing a cross playlist

The YouTube sidebar lists every cross playlist with its entry count, marked `⇄`, after
the local YouTube playlists. The file is read again each time that sidebar loads, so
changes made by the CLI or the add-on show up without restarting. Enter on a cross
playlist queues all of its entries through the native queue, from the first one. Right on
the row (or `l`) opens its entries instead.

### Entries

The entries view is the shared track table, one row per entry:

- the artist and title, and the duration;
- in the album column, the copy that would play: `B`, `Y` or `S` (Bandcamp, YouTube,
  SoundCloud), `verified` when that copy is verified, and `Bandcamp not streamable` when a
  Bandcamp copy failed to play and is skipped. An entry with no playable copy shows `no copy`.

Enter on an entry starts the native queue from that entry; the entries after it follow in
file order. `x` asks for confirmation and removes the entry from the file, the same removal
as `musicatui cross remove`. Random play does nothing in this view.

Each entry is resolved to one copy, in this order:

1. Bandcamp, when its copy is verified and has not failed to stream.
2. YouTube, then SoundCloud.
3. Bandcamp, as a last resort, when its copy is not verified.

A copy marked `streamable: false` is never tried.

### Looking up missing copies

When the copy that should play is missing, musicatui searches when the entry is queued:

- YouTube is searched on YouTube Music. If none is found, SoundCloud is searched
  (`scsearch`).
- Only a confident match is kept: the same normalised artist and title, and durations
  within three seconds. Remixes, live versions and other recordings do not match.
- A found copy is written back to the file, so the next play does not search again.

An entry with no copy at all, and no confident match, is skipped. The status line
reports how many entries had no copy.

### Bandcamp and streaming without an account

Bandcamp is always used logged out. Its yt-dlp calls take no cookies and ignore
`MUSICATUI_YTDLP_ARGS`, and its search and page requests use a fresh HTTP client with no
cookie store.

A Bandcamp track that has no streamable audio (no formats, or only a preview) is marked
`streamable: false` in the file. Its entry then continues with the next copy, so the
track is played from another site rather than skipped. Direct starts of a `bandcamp:` or
`soundcloud:` URI use the same path as queued items.

## History cross-feed

With `behavior.crossfeed_enabled: true`, a listen on one platform is also recorded on the
other platform, so the other platform's history and recommendations know about it. It is
off by default.

- A **YouTube** listen posts a play to **SoundCloud**:
  `POST https://api-v2.soundcloud.com/me/play-history` with the SoundCloud OAuth token
  (`MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN`) in the `Authorization: OAuth` header and the body
  `{"track_urn": "soundcloud:tracks:<id>"}`. The track id is the one SoundCloud's search
  returned for the match.
- A **SoundCloud** listen marks the matching **YouTube** video watched:
  `yt-dlp --mark-watched --simulate --cookies <file>` with the YouTube cookies file
  (`MUSICATUI_YTDLP_COOKIES_YOUTUBE`). Without that file the listen is skipped and logged
  as "no youtube sign-in".
- Likes are never sent. Bandcamp listens are never mirrored.

A listen counts when it lasts longer than 30 seconds and at least half of it was heard.
This rule is only for the cross-feed; the listening history keeps its own. The other
platform's copy must be a confident match (the same normalised artist and title, durations
within three seconds), so a remix or a live version is not mirrored.

Limits:

- One entry per track per day, and 200 per day in all. The count is kept in
  `crossfeed-state.json` in the state directory and resets at local midnight.
- After five consecutive SoundCloud send failures the SoundCloud side is switched off for the
  rest of the session, and the status line says so. A restart turns it back on.
- `behavior.crossfeed_dry_run: true` runs the matching and writes the log, but sends nothing.
  Use it to check what would be sent.

Every attempt is appended to `crossfeed.jsonl` in the state directory, one JSON object per
line: the time, the track it was heard from, the platform it was sent to, the chosen track
on that platform (`soundcloud:tracks:<id>` or `youtube:<id>`), the duration difference, and
the result (`marked`, `dry run`, `no match`, `rate limited`, `failed`, `no youtube sign-in`,
and so on). Tokens and cookies are never written there.

Trade-offs:

- The SoundCloud play-history call is an undocumented endpoint of the web client. SoundCloud
  can change or refuse it without notice; the failures then switch the SoundCloud side off
  rather than retrying.
- A synthetic history entry on the other platform is a play that was not started there. It
  can move that platform's recommendations and charts. The mirror is opt-in for that reason.
- The YouTube side uses the signed-in cookies file, so it runs as the signed-in account. The
  SoundCloud token goes only to SoundCloud: its API host, and the yt-dlp argument of its
  SoundCloud calls. No other host receives it.

## Browser add-on hand-off

The Firefox add-on runs on Bandcamp album and track pages. It adds a checkbox to each
track and buttons to add the selection or the whole album. Each pick opens a
`music-queue://add` link with the track URL, artist, title and duration. The host
handler for that link runs:

```sh
musicatui cross add <track url> --verified --artist <artist> --title <title> --duration-ms <ms>
```

`--verified` marks the Bandcamp copy as chosen, so it is tried first.

## Environment variables

| Variable | Use |
| --- | --- |
| `MUSICATUI_CROSS_PLAYLISTS_PATH` | Full path of the cross playlists file. |
| `MUSICATUI_YTDLP_COOKIES_YOUTUBE` | Netscape cookies file for YouTube calls only. |
| `MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN` | SoundCloud OAuth token for SoundCloud calls only. |

The cookies and token apply to their own site only. See [Configuration](configuration.md)
for the details.
