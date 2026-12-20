# Music Picker browser add-on

[Music Picker](https://github.com/A-DaRo/music-picker) is an optional Firefox add-on for
Bandcamp, YouTube Music and SoundCloud. It lets you send tracks directly from the browser into
musicatui's [cross-source playlists](cross-playlists.md) and link matching copies across sites.

## Installation (Firefox)

1. Install the signed `.xpi` from the
   [Music Picker releases page](https://github.com/A-DaRo/music-picker/releases) (or clone
   `https://github.com/A-DaRo/music-picker` and load `src/manifest.json` temporarily in
   `about:debugging`).
2. Ensure `musicatui.desktop` is registered for `x-scheme-handler/music-queue`:
   - **Nix package / Home Manager / NixOS:** `musicatui` installs `musicatui.desktop`
     automatically, running `musicatui open-url %u`. Set:
     ```nix
     xdg.mimeApps.defaultApplications."x-scheme-handler/music-queue" = "musicatui.desktop";
     ```
   - **Cargo install:** create `~/.local/share/applications/musicatui.desktop`:
     ```ini
     [Desktop Entry]
     Type=Application
     Name=musicatui
     Exec=musicatui open-url %u
     Terminal=false
     NoDisplay=true
     MimeType=x-scheme-handler/music-queue;
     ```
     Then run `xdg-mime default musicatui.desktop x-scheme-handler/music-queue`.
3. In Firefox, confirm opening `music-queue://` links with `musicatui` on the first click (or
   set `network.protocol-handler.external.music-queue = true` in your profile).

## What it does

- Adds checkboxes and queue buttons on Bandcamp album and track pages, and a floating panel on
  SoundCloud and YouTube Music track pages.
- Offers a **Match** button to link an alternate copy of a track you opened with `f` from the
  Player view (or the track playing now when no waiting track is recorded).
- Hands each pick to `musicatui open-url %u` via `music-queue://` links.

## `music-queue://` URL contract

`musicatui open-url <URL>` handles both the Music Picker add-on format and direct URLs:

- `music-queue://add?items=<base64url JSON>&verified=1` — adds 1 to 100 tracks to `Inbox`
  (every item carries `url`, `artist`, `title`, `duration`, `site`).
- `music-queue://match?items=<base64url JSON>` — links one track URL to the waiting track from
  `f` (or the currently playing track when none waits).
- `music-queue://add?url=<url>&playlist=<name>` and
  `music-queue://match?url=<url>[&entry=<key>]` — direct single-track links.

Every track URL is strictly validated as HTTPS on Bandcamp, YouTube (`music.youtube.com` /
`www.youtube.com`), or SoundCloud before calling `cross add` or `cross match`.

See [Cross-source playlists](cross-playlists.md) for the full `cross` CLI reference and file
format, and [Web pages](web-pages.md) for configuring how `o` and `f` open browser windows.
