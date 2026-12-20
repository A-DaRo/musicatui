# musicatui, personal fork (`zbook`)

This is a personal fork of **[musicatui](https://github.com/LargeModGames/spotatui)**, the terminal and
desktop music player by LargeModGames and its contributors. For the real project (downloads,
installation, documentation, Spotify, the desktop app, the community), go there:

- Project and releases: <https://github.com/LargeModGames/spotatui>
- Website and downloads: <https://spotatui.com>
- Upstream documentation: [`docs/`](https://github.com/LargeModGames/spotatui/tree/main/docs)

The fork is built for one machine: it is not published, packaged or supported, and it is not meant
to be installed by anyone else. It is built from the `zbook` branch by a NixOS configuration as a
flake input, with `mpv` and `yt-dlp` on its `PATH` and its sign-ins supplied by a separate
credential helper. This file describes what the fork changes; upstream's README describes the
player itself.

## What the fork changes

The fork turns musicatui into a terminal player for **YouTube Music, SoundCloud and Bandcamp**
treated as equal sources, with playlists that span all three. Spotify and upstream's other sources
are still compiled in where the build enables them, but the fork's screens are built around the
three sites.

### Five views
A sidebar with `1 Home`, `2 Search`, `3 Queue`, `4 Player`, `5 Playlists` and the sign-in state of
each site (`YT ● SC ● BC`). Digits and clicks switch views; Esc goes back; `Ctrl+H` lists every key
grouped by view; each view's bottom line names the keys for what has focus.

- **Home**: now playing, autoplay mixes, top playlists and recently played. The mixes are three
  "1:1" blends of the sites plus the platform's own mixes: on YouTube only the ones built from the
  account's listening history (Supermix, My Mix N, Replay Mix), on SoundCloud its mixed selections.
- **Search**: one query, three result boxes (YouTube Music, SoundCloud, Bandcamp), with albums and
  sets that open into their tracks. Enter plays, `a` queues, `i` previews in the Player, `v` plays
  a 30-second sample, `o` opens the web page, `I` adds to the Inbox, `m` links copies across sites.
- **Queue**: your picks, then a short buffer of suggestions. Modes (your picks only, suggestions
  after them, or a cold start from a mix), engines (both sites 1:1, YouTube only, SoundCloud only),
  repeat, reorder, drop, promote, reroll, clear and save.
- **Player**: cover art, the track, its copies on each site, the playlists that hold it, up next
  and the last error. `L` likes it here and on its site, `f` opens a search for it in a site's web
  app so another copy can be picked, `r` re-matches its copies.
- **Playlists**: cross playlists with per-site coverage, a pinned Liked list, a detail view, import
  from a URL or from your own YouTube and SoundCloud playlists, and offline copies.

`w` (or `P`) adds the track under the cursor to a playlist on every view.

### Cross playlists
Each entry is one track with up to one copy per site, stored in `cross_playlists.yml`
([format](docs/cross-playlists.md)). The player picks the copy you chose, falls back to the next
site when a copy cannot be streamed, and matches missing copies by artist, title and length.
`musicatui cross add | list | remove | delete | tracks | match | now` works on the same file from a
shell, which is how the companion browser add-on (Music Picker) hands tracks and matches over.

### Playback
Every copy streams through mpv over its JSON IPC, through `yt-dlp` with the site's sign-in. One
player is audible at a time across processes: a second launch is refused, and `--replace` takes
over. The volume is the system's output volume (PipeWire, through `wpctl`), so the player and the
desktop never disagree. MPRIS and a status JSON (`musicatui status --follow`) report the playing
track, including while it loads. Closing the terminal or a termination signal quits cleanly.

### Behaviour that differs from upstream
- No desktop notifications: the screens and the status line carry every message, and failures say
  why on screen.
- Credentials are never read from the config: YouTube, SoundCloud and Bandcamp sign-ins come from
  the environment the credential helper provides.
- Optional history cross-feed: a track played at least halfway on one site is added to the history
  on the other when a confident match exists (`behavior.crossfeed_enabled`).

## Keeping up with upstream

`upstream` is LargeModGames/spotatui, `origin` is this fork. Upstream fixes are taken one by one
with `git cherry-pick -x` when they touch code the fork builds (for example the Linux audio
capture fix #1314); large upstream features that overlap the fork's YouTube, search or runner
code are merged only when there is time to reconcile them.

Commits on `zbook` use conventional commits. The checks are upstream's: `cargo fmt`, `cargo clippy
-- -D warnings` and `cargo test` with the feature set the NixOS build uses
(`telemetry,tui,self-update,discord-rpc,scripting,audio-viz-cpal,cover-art,mcp-server,youtube,mpris,audio-viz`).

## License

MIT, as upstream: see [LICENSE](LICENSE). All credit for musicatui itself belongs to its authors;
see the [upstream contributors](https://github.com/LargeModGames/spotatui#musicatui-contributors).
