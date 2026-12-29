# musicatui plan

This file is the working plan for turning this fork into **musicatui**: a standalone terminal music
player for YouTube Music, SoundCloud and Bandcamp, played through mpv and found through yt-dlp. It
records the goal, the rules every change follows, the decisions taken, the state of each branch, and
the design of the work still ahead. Update the status table and the dated log at the bottom in the
same commit as the change they describe.

## Goal

- A standalone repository `A-DaRo/musicatui` (not a GitHub fork) with the full history, crediting
  spotatui, MIT licensed.
- Only what the player uses: no Spotify, no other upstream sources or frontends, no calls to
  upstream services.
- A minimal flake: one `nixpkgs` input, a wrapped package with its runtime tools, tests in
  `nix flake check`.
- Setup that works for anyone: sign-ins from the environment, a helper command or the browser;
  web pages opened by preset; the Music Picker add-on optional and documented.
- Playback that survives closing the terminal.
- One key set with no overlaps, every key rebindable.
- A queue whose modes match what is playing, with suggestions that are fetched ahead and fast.
- New: an automatic cross-link matcher, ListenBrainz scrobbling, stats and friends, and a few
  everyday features.

## Principles

### Responsive under concurrency

- No I/O, process wait, file parse or network call while the `App` lock is held. Take a snapshot,
  unlock, do the work, re-lock and apply behind a generation check, so a stale result is dropped.
- Debug builds wrap the `App` lock and log any hold over 5 ms with its call site. The TUI harness
  fails a run when a hold exceeds 20 ms.
- Background work runs on spawned tasks, never on the serial IoEvent pump, with a concurrency
  limit per resource: yt-dlp processes, ffmpeg, MusicBrainz (1 request per second), ListenBrainz.
- Work that a newer request supersedes is cancelled (`tokio_util::sync::CancellationToken`), not
  left to finish and be discarded.
- The harness measures key-to-frame latency: the 95th percentile stays under 50 ms with a
  5 s artificial network delay.

### Minimal code

- One implementation per concern. The three sites sit behind one `Site` trait (search, track
  metadata, stream URL, page links), so the matcher, the recommender bridges and the rematch share
  one code path.
- Established crates where they replace code we would otherwise write and maintain:
  `moka` (caches with a time to live, replacing the hand-rolled `Mutex<HashMap>` caches),
  `governor` (rate limits), `tokio-util` (cancellation), `listenbrainz`, `rusty-chromaprint`
  (pure Rust, no C library), `nucleo` (fuzzy matching), and `vt100` and `insta` for tests.
- A crate is not added for a handful of HTTP calls: MusicBrainz and LRCLIB are plain `reqwest`
  and `serde`.
- Delete code that cannot run. A feature that has no user in this player goes, with its settings,
  strings and tests.

### Change discipline

- One branch per change, from `zbook`, in its own git worktree under `.claude/worktrees/`.
- Gate before every merge: `cargo fmt --all -- --check`, `cargo clippy -- -D warnings` and
  `cargo test` on the default features and on `--no-default-features --features tui`.
- Merges into `zbook` happen after review and approval. Nothing is pushed before the repository
  cut-over, and each push or deletion there is confirmed first.
- Old config and state files keep loading: removed keys are ignored, renamed values are mapped.

## Decisions

### Scope

- Hard strip of everything upstream-only: Spotify (librespot, the Web API layer, the login),
  Qobuz, Subsonic, Apple Music, Soloist, local files, internet radio, AI DJ (`dj-core` stays for
  MCP), the browser GUI, `desktop/`, `mobile/`, `worker-relay/`, telemetry, self-update, the
  global song counter, playlist sync.
- Default features: `tui, youtube, mcp-server, scripting, mpris, discord-rpc, audio-viz,
  audio-viz-cpal, cover-art`.

### Queue modes

- A playlist (or a set of picks) plays in **Partial** (default) or **Zero**. A mix plays in
  **Total** only; the mode key in a mix answers "A mix always runs in Total". A restored state is
  clamped the same way.
- Partial always interleaves: playlist track, a suggestion seeded by that track, the next playlist
  track, and so on. Enter keeps the file order, `s` shuffles it; nothing else differs. Zero plays
  the playlist alone.
- When the playlist runs out with repeat off, suggestions continue, seeded from the last tracks.
  With list repeat the playlist starts again (reshuffled when it was shuffled), still interleaved.
- A search pick in a mix keeps the mix in Total: Enter plays it next, `a` queues it after earlier
  picks.
- Suggestions are fetched ahead for up to 20 playlist tracks in play order, concurrently, off the
  pump; the next track never waits for a fetch.

### Background playback

- A detachable TUI: a plain launch attaches to a UI server that owns its own pseudo-terminal, started
  as the transient user unit `musicatui.service` through `systemd-run --user` (or a detached
  process where systemd does not answer). `--foreground` keeps the single-terminal behaviour.
- Closing the window or pressing `q` while something plays or is queued detaches the client; the
  server keeps playing. With nothing to play the quit is a full exit, and a detached server with
  nothing to play exits 30 s after the last client left.
- A newer client takes the screen; the older one is told to leave. Secret-named environment
  variables never reach the unit's arguments.

### Keys

| Group | Keys |
|---|---|
| Transport (global) | `space` play/pause · `n` next · `p` previous · `<` `>` seek · `+` `-` volume · `R` repeat |
| Navigation (global) | `j` `k` `h` `l` · `Ctrl-d` `Ctrl-u` page · `1`–`5` views · `/` search · `:` command palette · `Esc` back · `?` help · `q` detach or quit · `Q` stop and quit |
| Rows (every view) | `Enter` play · `a` add to queue · `w` add to playlist · `s` shuffle-play · `i` inspect · `L` like · `o` web page · `f` find on another site · `r` rematch · `E` rename · `d` remove · `D` delete · `J` `K` move · `v` sample · `N` not interested |
| Queue view | `m` mode · `e` engine · `x` reroll · `C` clear |
| Removed | `z`, `P`, `F`, `Ctrl-s`, copy URLs, device and Spotify keys; `q` no longer means back |

- Every key is rebindable in `config.yml`, view keys included. A test fails when a view key
  collides with a global one; a colliding user config is reported at startup and the default wins.
- `q` acts at once: detach while something plays or is queued, exit when idle. `Q` stops and quits
  and asks only while something plays. The footer shows `q detach` or `q quit` as it applies.

### Sign-in

- Per service, in order: an environment variable, then `behavior.credential_command` (default
  `webtoken get`, the service name appended, no shell), then `behavior.cookies_from_browser`
  (`firefox`, `firefox:<profile>`, `chromium`, …, read through yt-dlp), then signed out.
- Cookie files live in the 0700 runtime directory, 0600, removed when the UI exits. Tokens stay in
  memory. A refused request reads the source again and retries once.
- Only `MUSICATUI_*` environment variables are read after the rename; the old names are dropped.

### Web pages

- `behavior.web_open`: `system` (default), `firefox-profile` (with `behavior.web_open_profile`),
  `chromium-app` (an `--app=` window in `behavior.web_open_browser`, default `chromium`), `custom`
  (`behavior.web_open_command`). A config with only `web_open_command` loads as `custom`.

### Defaults and upstream calls

- `mix_autoplay`, `crossfeed_enabled` and `mcp_enabled` default to on.
- The announcement feed, the update check, the global song counter and the monthly recap prompt
  are deleted with their settings.

### Rename

- Crate, binary, unit, socket directory, Lua global (`spotatui` kept as an alias), strings and
  paths become `musicatui`. The version continues at 0.50.0.
- First launch copies `~/.config/spotatui`, `~/.local/state/spotatui` and `~/.cache/spotatui` to the
  `musicatui` folders and never deletes them. `~/Music/spotatui` (offline copies) is renamed in
  place when `~/Music/musicatui` does not exist; otherwise the old path is kept.

### Flake and CI

- Inputs: `nixpkgs` only. Systems: `x86_64-linux`, `aarch64-linux`.
- `packages.default` wraps the build with `mpv`, `yt-dlp`, `wireplumber` and (with the matcher)
  `ffmpeg-headless` on `PATH` as a suffix, so a newer user yt-dlp wins. `packages.unwrapped` is the
  bare build. The package skips the tests; `checks.tests` runs them under `nix flake check`.
- CI: one cargo job (fmt, clippy, tests) and one `nix flake check` job. No binary releases.

### Repository

- `A-DaRo/musicatui`, private at creation, public later; full history pushed as `main`.
- The README targets anyone installing it: Nix, Home Manager or NixOS snippets, `cargo install`
  with mpv and yt-dlp, sign-in, keys, config, and a paragraph crediting spotatui.
- Music Picker ships as a signed, unlisted `.xpi` on the `A-DaRo/music-picker` releases page;
  signing on addons.mozilla.org needs the owner's login.

### Host

- The host wrapper stops wrapping the player in `webtoken run` (its cookie files vanish when the
  short-lived client exits, which a detached server would still point at) and stops editing
  `config.yml` with `yq` at every start. It writes `web_open: custom` and
  `web_open_command: music-web-open` once, only when absent.

## Status (2026-12-20)

### Achieved

musicatui is its own public repository, `A-DaRo/musicatui` (not a fork), with the old `zbook`
history on `main`. Every change below is merged there.

| Change | Branch | Result |
|---|---|---|
| Queue modes, interleave, fast suggestions | `feat/queue-modes` | A playlist plays Partial (default) or Zero, a mix only Total; Partial alternates playlist track and suggestion, also when shuffled; suggestions are fetched concurrently off the pump and never block the next track |
| Detachable TUI | `feat/background-playback` | The player runs as `musicatui.service` (or a detached process); closing the window or `q` keeps playing, the next launch reattaches, the newer client takes over, an idle server exits after 30 s |
| Credential helper setting | `feat/credential-command` | Sign-ins from env vars, then `behavior.credential_command` (default `webtoken get`) |
| Browser sign-in through yt-dlp | `feat/browser-sign-in` | `behavior.cookies_from_browser` exports only the three sites' cookies into private runtime files |
| Web page presets | `feat/web-open-presets` | `behavior.web_open`: `system`, `firefox-profile`, `chromium-app`, `custom` |
| Strip upstream | `chore/strip-upstream` | Spotify playback, the other sources, the GUI, desktop, mobile and relay code removed |
| Remove the Spotify Web API layer and playlist sync | `chore/strip-spotify-api` | rspotify and 20 crates gone; Lua API v7 |
| Minimal flake and single CI | `build/minimal-flake-zbook` | `nixpkgs` only; the package carries mpv, yt-dlp, wpctl and aws-lc; tests in `checks.tests`; one cargo job plus `nix flake check` |
| Rename to musicatui | `chore/rename-musicatui` | Crate, binary, paths, env vars, MPRIS name; old folders copied on first launch, the default offline folder moved, the `spotatui` Lua global kept as an alias |
| Own defaults, no upstream calls | `chore/own-defaults` | Mixes, cross-feed and the MCP socket on by default; announcement feed, recap popup, Friends and cloud sync removed; old config and state files still load |
| TUI harness and MCP driver tools | `test/tui-harness` | `tests/tui.rs` drives the real binary through its socket (home, help, search, quit, takeover, latency p95 about 7 ms); MCP tools `tui_screen`, `tui_press`, `tui_wait_for` |
| Public README | none | Install (Nix, Cargo), use, sign-in, web pages, development, credits |
| Repository cut-over | none | Public repo created and pushed; `old-origin` and `upstream` removed |
| Dependency updates | `chore/update-audio-and-colorgrad` | All six Dependabot PRs accepted (`rodio` 0.23, `cpal` 0.18, `colorgrad` 0.9, `mpris-server` 0.11, `tokio` 1.54.2, `install-nix-action` 32.1.1); `tui-bar-graph` replaced |
| Docs rewrite | `docs/generic-setup` | Spotify-era `docs/` rewritten (`-1723` net lines); `sign-in.md`, `web-pages.md`, `music-picker.md` added; `ai-dj.md` and `android-tv-termux.md` deleted |
| Keys and latency | `feat/keys-and-latency` | Approved key table, `Q` stop-and-quit / `q` detach-or-quit, `Esc` back, `L` like everywhere, `c` new playlist, `E` rename, collision check, `--play-file` removed, cached cross-playlists reads, dirty-flag redraw / 1 s idle tick |
| `SiteClient` trait | `refactor/site-trait` | Shared trait over YouTube Music, SoundCloud and Bandcamp; `cross` and `crossfeed` migrated |
| Automatic cross-link matcher | `feat/auto-cross-link` | Four-stage matcher helpers, calibration fixture, `musicatui cross eval`, `musicatui open-url`, `behavior.auto_cross_link`, `ffmpeg-headless` + desktop entry; auto-lookup wired on like and save with per-platform status |
| ListenBrainz | `feat/listenbrainz` | Env/helper token client, offline FIFO queue, scrobble threshold, `playing_now`/listen spawned off the `App` lock from `Driver::tick` |
| Extras | `feat/extras` | Command palette `:`, Not interested `N` (with 5 s artist escalation), sleep timer and stop-after-track with footer/fade, LRCLIB synced lyrics parser |
| Recap iTunes removal | none | Dropped the iTunes cover lookup from `history.rs`; no Discord app id registered |
| ListenBrainz view, live 4-stage cross-linking & Playlist find | `feat/listenbrainz-crosslink-playlists-find` | `6 ListenBrainz` view (login gate, stats, activity incl. narrow layout, friends' listens, love sync, HTTPS `origin_url`/`music_service`/`recording_mbid`); live 4-stage matcher (`SiteClient`, MusicBrainz 1 req/s via `governor`, `check_guardrails`, `ffmpeg` + `rusty-chromaprint`, `Candidate.evidence`) spawned off the pump with bottom-row progress; `f` + `[y\|s\|b]` in `PlaylistDetail`; `Ctrl+s`/`s` playlist queue shuffle & `show_queue` collision guard; MCP screen-tool toast suppression; verified live via `musicatui mcp` |
| Copy choice and strict links | `feat/copy-choice-and-strict-links` | Not merged yet. Every candidate passes a name, length and two-passage audio check (`link_lookup.rs`), paced per site; copies row in the Player (`Tab`, arrows, `Enter`, `o`, `x`); `preferred` and `rejected` in the cross playlists file |

Gate on `main`: clippy `-D warnings` clean on both feature sets; 2054 library tests and 14
end-to-end tests on the default build, 1337 and 14 on the slim build.

### Remaining

1. **Host follow-ups**: switch `music-queue.sh` to `musicatui open-url` and drop `rescrobbled` in
   `~/Projects/nixos-setup` once the new player commit is locked.
2. **Deeper UI follow-ups** (optional enhancements on top of the merged modules): ListenBrainz
   stats/friends view and love sync UI, live MusicBrainz/ffmpeg/`rusty-chromaprint` invocation in
   the background cross-link runner, settings UI for managing suppressed Not interested entries,
   and `Candidate.evidence` persistence.
3. **Harness follow-ups**: stand-in `mpv` JSON IPC playback tests, recorded HTTP fixtures, `insta`
   snapshots, and lock-hold check.

Still to check by hand: closing the window while a song plays, then reattaching; browser sign-in
against a real browser; the MCP `tui_*` tools against a live player; the Chinese strings for the
web-open settings.

## Designs for the planned work

### Remove the Spotify Web API layer and playlist sync

- Delete `rspotify` and every handler, screen, key, settings row and string that only Spotify used,
  `Requirement::SpotifySession` and the Spotify browse requirements, the Spotify `plugin_api` and
  MCP paths, and playlist sync (`core/playlist_sync`, `infra/playlist_sync`).
- Kept code that used an rspotify model moves to the crate's own domain types.
- A config or state file with the removed keys still loads (test).
- The nested `AGENTS.md` files describe only what remains.

### Own defaults

- `mix_autoplay`, `crossfeed_enabled`, `mcp_enabled` default to true; the four upstream calls and
  their settings go. A config that sets the removed keys still loads.
- Also the remaining spotatui.com services: the Friends screen, the listening-history cloud sync
  (`behavior.sync_token`) and the GitHub now-playing widget, and the upstream-only repository
  tooling (`.all-contributorsrc`, `.coderabbit.yaml`, `.claude-plugin/marketplace.json`).
- The Discord application id is upstream's, so presence shows "spotatui" until a musicatui
  application is registered and its id set in `behavior.discord_rpc_client_id` (or as the default).

### Keys and latency

- The key table above. View keys move into `KeyBindings`; `help_entries` and the footer follow.
- `L` likes the playing or selected track from every view through `toggle_like` (cross playlists); the old global like key only ever reached Spotify and is gone.
- `N` is taken by "new playlist" on the home and playlists views, so "not interested" needs another key there or new playlist moves (`c`); settle it in this branch with the collision test.
- `--play-file` is a leftover with no source behind it: delete it.
- A collision test over the loaded bindings; the startup report for a colliding user config.
- The cross playlists file is no longer parsed under the lock on Enter, `s` and preview: the
  cached data with a modification-time check replaces the read.
- `refresh_home_playlists` is cached by modification time, and offline sizes are computed off the
  lock when they change.
- Redraw only when something changed (a dirty flag set by events and by the driver) while no
  animation runs; a 1 s tick when idle.
- An audit of the driver tick for blocking work under the lock.

### TUI harness and MCP driver tools

- Tests start `musicatui --serve` in temporary XDG directories with stand-in `mpv` (the JSON IPC
  subset the player uses) and `yt-dlp` scripts, connect to the attach socket as a client, send keys,
  parse the screen with `vt100`, wait for text with a deadline, and snapshot screens with `insta`.
- Recorded HTTP fixtures for YouTube Music, SoundCloud, Bandcamp, MusicBrainz and ListenBrainz are
  replayed on `127.0.0.1` through injected base URLs. The capture tool strips tokens and cookies
  before anything is written.
- The same driver backs MCP tools `tui_screen`, `tui_press` and `tui_wait_for`, so an agent can use
  the real app during development. They answer only on the local socket.
- The lock-hold and key-to-frame latency checks from the principles run in these tests.

### `Site` trait

- One trait for YouTube Music, SoundCloud and Bandcamp: search (top N candidates with duration and
  ids), track metadata (ISRC, description links, purchase links, Art Track markers, JSON-LD), stream
  URL, page URL. The existing per-site code moves behind it; callers stop matching on the site.

### Automatic cross-link matcher

The first design is below. Since 2026-12-29 a page link, an ISRC or a MusicBrainz relation is only a
candidate: every link also needs matching names, a known length and the same audio in two passages
(25 % and 60 % in) at the same time shift. Measured on real tracks, the same recording scores a bit
error rate of 0.02 to 0.08 and a different version 0.35 or more, so the 0.22 limit stays.

- `behavior.auto_cross_link` (on or off). It runs in the background on like and on
  add-to-playlist: one job per entry, bounded, cancellable.
- Each stage stops at the first proof:
  - **Source links and ISRC.** SoundCloud `purchase_url` and description; Bandcamp JSON-LD and
    `data-tralbum` (external links, `isrcCode`); YouTube description links and Art Track markers
    ("Auto-generated by YouTube", "Provided to YouTube by"). A candidate with the same ISRC is
    accepted at once.
  - **MusicBrainz.** `GET /ws/2/url?resource=<url>&inc=recording-rels+release-rels`, then
    `inc=url-rels` on the recording or release; `/ws/2/isrc/<isrc>`. One request per second, a
    descriptive User-Agent without personal data.
  - **Search with guardrails.** The top 5–8 candidates per missing site, YouTube Art Tracks
    first. Version-token parity (`remix`, `vip`, `edit`, `radio edit`, `extended`, `live`,
    `acoustic`, `cover`, `instrumental`, `acapella`, `slowed`, `sped up`, `nightcore`, `demo`,
    `remaster`) rejects a mismatch. Duration within 3 s, or 45 s for a regular YouTube video,
    which then needs a fingerprint.
  - **Fingerprint.** Only for a candidate that passed the guardrails without a link, ISRC or
    MusicBrainz proof. A 25 s slice from 25–30 % into the track, decoded by `ffmpeg` to 11025 Hz mono
    16-bit, fingerprinted with `rusty-chromaprint`. The minimum sliding bit error rate (divided by a
    fixed 32 bits per word, over a ±15 s window, ±45 s for a video) must be under a calibrated
    threshold and clearly below the mean over all offsets. The instrumental and acapella tokens
    stay mandatory, because chroma folding can make an instrumental score close to the vocal.
- Each stored candidate records its evidence: `user`, `link`, `isrc`, `musicbrainz`,
  `fingerprint` or `metadata`. A status message names each platform linked and how.
- A platform with no match: the message offers `o` to open that site's search for the track in the
  browser, where Music Picker's Match button links the copy (the existing `music-queue://match`).
- The `music-queue://` handler moves into the app (`musicatui open-url <url>`); the flake installs a
  `.desktop` entry for `x-scheme-handler/music-queue`.
- Calibration: a checked-in set of known pairs and non-pairs; `musicatui cross eval` reports
  precision and recall and sets the threshold. Fingerprint arrays are kept as fixtures for offline
  tests of the comparison.

### ListenBrainz

- The user token comes through the credential interface (service `listenbrainz`).
- Submission: `playing_now` at start; a listen after half the track or 4 minutes, with
  `origin_url`, `music_service` and the recording MBID when known. Listens queue on disk while
  offline and are sent in order later.
- Likes: a like sends love (score 1), an unlike clears it (score 0); a sync brings loves made
  elsewhere in as likes, by recording MBID or by the matched copy, the newest change winning.
- A ListenBrainz view: top artists and recordings and listening activity for a chosen range; the
  users followed, each with playing-now and recent listens. Enter on a friend's listen plays it
  through the matcher (MBID links first, then search).

### Command palette

- `:` opens a fuzzy list over every action with its key (`nucleo`); Enter runs it, and the key is
  shown so it can be learnt.

### Not interested

- `N` on a suggestion skips it and keeps the track out of future suggestions; a second `N` within
  a few seconds widens it to the artist. Stored in state, listed and removable in a settings view.

### Synced lyrics

- LRCLIB (`/api/get` by artist, title, album and duration, with `/api/search` as a fallback), cached
  per track. The player view highlights the current line from the playback position; plain lyrics
  when no synced ones exist.

### Sleep timer and stop after

- Stop after the current track, or after N minutes with a fade over the last seconds. Shown in the
  footer, cancelled by pressing the key again.

### Rename

- `sd` and `rg` over the tree, then reviewed by hand; the `cross_playlists.yml` format keys stay.
  The copy migration of the data folders and the offline folder rename as decided above. The mpv
  `/proc` cmdline check, the socket directory and the unit name follow.

### Generic setup docs

- `docs/sign-in.md`: the four sources and how to set each up, including yt-dlp's browser support.
- `docs/web-pages.md`: the presets with examples.
- `docs/music-picker.md`: the add-on, its `music-queue://` URLs and `musicatui cross add`, optional.
- README: install, first run, keys (generated from `help_entries`), config, credits.
- The existing `docs/` pages still describe removed features (installation, configuration, friends, themes): rewrite or delete each.

### Repository cut-over

- Create `A-DaRo/musicatui` with `gh repo create --private`; rename the local `origin` to
  `old-origin`, add the new `origin`, push `zbook` as `main`; delete the local `main` and rename
  `zbook` to `main`; remove the `upstream` remote; tag the accepted state under `known-good/`.
- The owner archives or deletes `A-DaRo/spotatui`.

### Host change

- In the host repo, on its own branch with its own test ladder: the flake input becomes
  `github:A-DaRo/musicatui`; the overlay overrides go (aws-lc, `doCheck`, LTO); the wrappers in
  `home/music/default.nix`, `music-queue.sh`, `desk-music.sh`, the backup path in `backup.nix`,
  `home/webapps/apps.toml` and the `[repos.spotatui]` entry in `repos.toml` follow the rename.
- Also every other host file that names the player: `dotfiles/niri/keybinds.kdl` and
  `scratchpads.kdl`, `dotfiles/quickshell/MusicTile.qml` and `HomeScreen.qml`, `home/desk/shell.nix`,
  `home/desk/feeds.nix`, `home/tools.nix`, `home/video.nix`, `modules/services/matrix.nix` and
  `modules/core/zbook-update.py`. MPRIS clients now see `org.mpris.MediaPlayer2.musicatui`, and the
  user unit is `musicatui.service`.
- The flake installs a `musicatui.desktop` entry (the MPRIS desktop entry names it).

## Verification

- Per branch: the gate on both feature sets; the harness tests once the harness exists.
- Queue: a playlist with Enter (Partial: playlist and suggestions alternate), `s` (alternating,
  shuffled), `m` (Zero and Partial only), a mix (Total, `m` refused, a search pick plays next and
  the mix continues).
- Background playback: play a track, close the window, check it keeps playing and that
  `musicatui status` follows it, reopen and see the same queue and position, `Q` to stop; one mpv at
  most.
- Flake: `nix flake check`, `nix build`, `nix run . -- --version`.
- Matcher: `musicatui cross eval` on the calibration set.
- Host: build, `nix store diff-closures`, `nixos-rebuild test`, then switch.

## Log

- 2026-12-19: queue modes, the detachable TUI and the credential helper merged into `zbook`. The
  attach smoke test found and fixed three faults: a reattach redraw that queried the cursor, an idle
  timer that ran while a client was attached, and an older client's goodbye dropping the newer one.
- 2026-12-20: browser sign-in and web page presets merged. The upstream strip merged (717 files,
  about 185,000 lines and 219 crates removed). The flake branch gained the single CI workflow; the
  first full `nix flake check` passed with all 3124 tests in the sandbox, and the wrapped package's
  closure is 1.0 GiB against 1.5 GiB for the current host package.
- 2026-12-20: the Spotify Web API layer and playlist sync removed on their own branch: rspotify and
  20 other crates gone, the Lua plugin API at v7 (the Spotify functions removed), the listening
  party, the Spotify-only DJ and MCP tools, the Discover, Recently Played, Albums, Artists and
  Podcasts screens, the sort menu and the Spotify-only settings removed. Old config and state files
  with those keys still load (tests). Cross playlists keep their own like and new-playlist keys.
- 2026-12-20: the Spotify cleanup and the flake branch merged into `zbook`. `nix flake check` on the
  merge passed with 2067 tests in the sandbox; `nix build .#default` gives `spotatui 0.50.0`, closure
  1024 MiB.
- 2026-12-20: the rename to musicatui on its own branch: 138 files, upstream links, website and
  changelog history kept. A smoke test in an isolated home copied the config (with plugins),
  state and cache folders, kept the old ones, and moved the default offline folder at UI start.
- 2026-12-20: the rename merged, then the cut-over: `A-DaRo/musicatui` created public (not a
  fork), the integration branch pushed as `main` with its full history, the old repository kept
  as the `old-origin` remote, the upstream remote and the merged local branches removed. A secret
  scan of the commits since upstream's 0.50.0 found one hit, a made-up token in a test. The README
  now describes musicatui as its own project. The host change is committed on its own branch and
  passes the host flake checks against the local player.
- 2026-12-20: own defaults on their own branch: `mix_autoplay`, `crossfeed_enabled` and
  `mcp_enabled` default to true. Removed the announcement feed, the monthly recap popup (the recap
  page and `generate_recap` stay), the Friends screen and its state, the listening-history cloud
  sync with the now-playing widget (`sync_token`), the unused relay URL setting, the Welcome page
  Discord link, the upstream-only tooling (`.all-contributorsrc`, `.coderabbit.yaml`,
  `.claude-plugin`, `codecov.yml`, `install.sh`) and the community files that pointed upstream.
  Old config and state files with the removed keys still load (tests).
- 2026-12-20: the TUI harness on its own branch. `src/runtime/drive.rs` is a socket client that keeps
  a `vt100` screen and offers `press`, `screen`, `wait_for` and `detach`; `tests/tui.rs` runs the
  built binary with `--serve` in scratch XDG folders (no systemd needed) and checks the home screen,
  help, search, quit, client takeover and key-to-frame latency (p95 about 6 ms over 20 presses,
  bound 200 ms for now). `tui_screen`, `tui_press` and `tui_wait_for` use the same driver and take
  the screen from an attached terminal. Mocked `mpv` and fixtures are not needed yet: the app starts
  `mpv` only when something plays.
- 2026-12-20: own defaults and the TUI harness merged into `main` and pushed. The status section
  now lists what is achieved and what remains, in order.
- 2026-12-20: dependency updates accepted: `cachix/install-nix-action` 32.1.1, `tokio` 1.54.2,
  `mpris-server` 0.11.0, `rodio` 0.23.0, `cpal` 0.18.2 (unified `cpal::Error` and owned
  `StreamConfig`) and `colorgrad` 0.9.0 (`preset` feature); `tui-bar-graph` was replaced with a
  direct Braille bar renderer so `colorgrad` 0.8 and `csscolorparser` 0.8 are gone. Gate green on
  both feature sets.
- 2026-12-20: merged `docs/generic-setup`, `feat/keys-and-latency`, `refactor/site-trait`,
  `feat/auto-cross-link`, `feat/listenbrainz` and `feat/extras` into `main`; removed `old-origin`
  and dropped the iTunes cover lookup (no Discord app id registered). Wired live automatic
  cross-link lookups (on like and save, gated by `behavior.auto_cross_link`, per-platform status
  messages), ListenBrainz `playing_now`/scrobble background tasks off `Driver::tick`, sleep timer
  and stop-after-track with footer label, Not interested `N` on suggestions with 5 s artist
  escalation, command palette `:` overlay (fixing `Esc` capture before global back), Home footer
  `c new playlist` hints, and the 50 ms p95 latency bound in `tests/tui.rs`. Gate green on both
  feature sets (`2048` + `14` default, `1333` + `14` slim).
- 2026-12-20: `feat/listenbrainz-crosslink-playlists-find`: added `6 ListenBrainz` view (login
  gate, stats, activity on wide & narrow layouts, friends' live/recent listens, `LB ●`/`○`, love
  feedback sync, HTTPS `origin_url`/`music_service`/`recording_mbid`), live four-stage cross-link
  pipeline (`governor` 1 req/s MusicBrainz limiter, `tokio-util` cancellation, `rusty-chromaprint`
  + `ffmpeg`, `Candidate.evidence` persistence) spawned off the serial pump with shared bottom-row
  progress, `f` + `[y|s|b]` inside `PlaylistDetail`, `Ctrl+s`/`s` PlayQueue shuffling, `show_queue`
  collision guard, and fixes caught by live `musicatui mcp` verification (outer Playlists `f` hint,
  Home empty-playlist `c` hint, MCP screen-tool toast suppression).
- 2026-12-29: `feat/copy-choice-and-strict-links`: automatic links had attached other songs, because
  the search step compared only lengths and version words and accepted unknown lengths. The lookup
  now needs names, length and audio, runs one at a time and leaves a refusing site alone for 15
  minutes. The Player's copies row chooses the platform (remembered per track, continuing at the
  same position), opens a copy's page and unlinks a wrong copy. `behavior.auto_cross_link` keeps its
  setting.
