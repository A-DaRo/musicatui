# Cross-source playlists

A cross playlist is a list of tracks where each track keeps its copies on several sites:
Bandcamp, YouTube and SoundCloud. Spotatui plays the best copy that is available, and
falls back to the next one when a copy cannot be streamed.

The list lives in `cross_playlists.yml` in the app config directory. Set
`SPOTATUI_CROSS_PLAYLISTS_PATH` to the full path of a `.yml` file to use another
location. The file is shared by the `spotatui cross` commands, the YouTube sidebar, and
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
spotatui cross add <link> [--playlist NAME] [--verified] [--artist A --title T --duration-ms N]
spotatui cross list [NAME]
spotatui cross remove NAME INDEX
```

- `add` accepts a Bandcamp, YouTube or SoundCloud track link. Without `--artist` and
  `--title`, the metadata is read with yt-dlp and nothing is downloaded. The default
  playlist is `Inbox`.
- An entry that already exists (same normalised artist and title) gets the new copy
  instead of a second entry.
- `remove` takes the 1-based index that `list` shows.
- Writes are atomic: the file is written to a temporary file and renamed over the old
  one. A lock file (`cross_playlists.yml.lock`) keeps two commands from losing each
  other's edits. If a command finds the lock held and nothing running, delete the lock
  file.

## Playing a cross playlist

The YouTube sidebar lists every cross playlist with its entry count, marked `⇄`, after
the local YouTube playlists. The file is read again each time that sidebar loads, so
changes made by the CLI or the add-on show up without restarting. Enter on a cross
playlist queues all of its entries through the native queue, from the first one. Listing
the individual entries is not available yet.

Each entry is resolved to one copy, in this order:

1. Bandcamp, when its copy is verified and has not failed to stream.
2. YouTube, then SoundCloud.
3. Bandcamp, as a last resort, when its copy is not verified.

A copy marked `streamable: false` is never tried.

### Looking up missing copies

When the copy that should play is missing, spotatui searches when the entry is queued:

- YouTube is searched on YouTube Music. If none is found, SoundCloud is searched
  (`scsearch`).
- Only a confident match is kept: the same normalised artist and title, and durations
  within three seconds. Remixes, live versions and other recordings do not match.
- A found copy is written back to the file, so the next play does not search again.

An entry with no copy at all, and no confident match, is skipped. The status line
reports how many entries had no copy.

### Bandcamp and streaming without an account

Bandcamp is always used logged out. Its yt-dlp calls take no cookies and ignore
`SPOTATUI_YTDLP_ARGS`, and its search and page requests use a fresh HTTP client with no
cookie store.

A Bandcamp track that has no streamable audio (no formats, or only a preview) is marked
`streamable: false` in the file. Its entry then continues with the next copy, so the
track is played from another site rather than skipped. Direct starts of a `bandcamp:` or
`soundcloud:` URI use the same path as queued items.

## Browser add-on hand-off

The Firefox add-on runs on Bandcamp album and track pages. It adds a checkbox to each
track and buttons to add the selection or the whole album. Each pick opens a
`music-queue://add` link with the track URL, artist, title and duration. The host
handler for that link runs:

```sh
spotatui cross add <track url> --verified --artist <artist> --title <title> --duration-ms <ms>
```

`--verified` marks the Bandcamp copy as chosen, so it is tried first.

## Environment variables

| Variable | Use |
| --- | --- |
| `SPOTATUI_CROSS_PLAYLISTS_PATH` | Full path of the cross playlists file. |
| `SPOTATUI_YTDLP_COOKIES_YOUTUBE` | Netscape cookies file for YouTube calls only. |
| `SPOTATUI_SOUNDCLOUD_OAUTH_TOKEN` | SoundCloud OAuth token for SoundCloud calls only. |

The cookies and token apply to their own site only. See [Configuration](configuration.md)
for the details.
