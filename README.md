# musicatui

A terminal music player for **YouTube Music, SoundCloud and Bandcamp**, treated as equal
sources, with playlists that span all three. It streams through [mpv](https://mpv.io) and finds
streams with [yt-dlp](https://github.com/yt-dlp/yt-dlp).

musicatui started as a fork of [spotatui](https://github.com/LargeModGames/spotatui) by
LargeModGames and its contributors, and is now its own project: Spotify and spotatui's other
sources, frontends and services are removed. See [Credits](#credits).

## Install

With Nix (Linux, x86_64 and aarch64):

```sh
nix run github:A-DaRo/musicatui
nix profile install github:A-DaRo/musicatui
```

The package carries mpv, yt-dlp and `wpctl` on its `PATH` (a newer yt-dlp of your own wins). In a
NixOS or Home Manager configuration, add the flake as an input and install
`inputs.musicatui.packages.${system}.default`.

With Cargo (Rust 1.95 or newer), install mpv and yt-dlp, and the development files of dbus, ALSA
and PipeWire, then:

```sh
cargo install --git https://github.com/A-DaRo/musicatui --locked
```

## Use

`musicatui` opens the player. It runs in the background as the user unit `musicatui.service`
(or as a detached process without systemd): closing the window, or `q`, while something plays or
is queued leaves the music playing, and the next `musicatui` comes back to it. With nothing to
play, `q` quits. `musicatui --foreground` runs in that terminal only.

### Five views

A sidebar with `1 Home`, `2 Search`, `3 Queue`, `4 Player`, `5 Playlists` and the sign-in state of
each site (`YT ● SC ● BC`). Esc goes back; `Ctrl+H` lists every key grouped by view; each view's
bottom line names the keys for what has focus.

- **Home**: now playing, autoplay mixes, top playlists and recently played.
- **Search**: one query, three result boxes (YouTube Music, SoundCloud, Bandcamp), with albums and
  sets that open into their tracks. Enter plays, `a` queues, `v` plays a 30-second sample, `o`
  opens the web page, `m` links copies across sites.
- **Queue**: your picks and the suggestions. A playlist plays with suggestions between its tracks
  (or alone); a mix runs on suggestions only.
- **Player**: cover art, the track, its copies on each site, the playlists that hold it, up next.
  `L` likes it, `f` opens a search for it in a site's web page so another copy can be picked, `r`
  re-matches its copies.
- **Playlists**: cross playlists with per-site coverage, a Liked list, import from a URL or from
  your YouTube and SoundCloud playlists, and offline copies.

### Cross playlists

Each entry is one track with up to one copy per site, stored in `cross_playlists.yml`
([format](docs/cross-playlists.md)). The player plays the copy you chose, falls back to the next
site when a copy cannot be streamed, and matches missing copies by artist, title and length.
`musicatui cross add | list | remove | delete | tracks | match | now | play` works on the same file
from a shell.

## Sign-in

Optional, per site. For each of YouTube, SoundCloud and Bandcamp, musicatui reads, in order:

1. an environment variable (`MUSICATUI_YTDLP_COOKIES_YOUTUBE` and `MUSICATUI_BANDCAMP_COOKIES`
   name Netscape cookie files, `MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN` is the token);
2. `behavior.credential_command` in `~/.config/musicatui/config.yml`: a program that prints the
   cookie file contents or the token for the site named as its last argument (default
   `webtoken get`);
3. `behavior.cookies_from_browser`: a browser yt-dlp can read, such as `firefox` or
   `firefox:<profile>`.

Without any, the site plays signed out. Nothing is stored beyond the runtime folder, and cookie
files there are private to you.

## Web pages

`o` and `f` open pages as `behavior.web_open` says: `system` (the default browser),
`firefox-profile` (with `behavior.web_open_profile`), `chromium-app` (an app window of
`behavior.web_open_browser`) or `custom` (`behavior.web_open_command <site> <url>`).

The optional [Music Picker](https://github.com/A-DaRo/music-picker) Firefox add-on hands tracks
picked on the three sites back to the player through `music-queue://` links
(`musicatui open-url`). See [docs/music-picker.md](docs/music-picker.md) for installation.

## Development

```sh
nix develop
cargo fmt --all && cargo clippy -- -D warnings && cargo test
nix flake check
```

[PLAN.md](PLAN.md) is the working plan; [AGENTS.md](AGENTS.md) describes the code layout.

## Credits

musicatui is built on [spotatui](https://github.com/LargeModGames/spotatui) by LargeModGames and
its [contributors](https://github.com/LargeModGames/spotatui#contributors), itself descended from
[spotify-tui](https://github.com/Rigellute/spotify-tui) by Alexander Keliris. MIT licensed: see
[LICENSE](LICENSE).
