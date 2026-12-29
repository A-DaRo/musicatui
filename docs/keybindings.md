# Keybindings

Press `?` while running musicatui to open the live help overlay showing every binding grouped by
context. Each view's bottom footer also lists the keys for the currently focused pane.

Every key is rebindable under `keybindings:` in `config.yml`. Colliding view keys and global keys
are rejected with a startup warning, and the default wins.

## Global transport

| Key | Action |
| --- | --- |
| `space` | Play / pause |
| `n` | Next track |
| `p` | Previous track |
| `<` / `>` | Seek backwards / forwards |
| `+` / `-` | Increase / decrease volume |
| `R` | Cycle repeat mode |

## Global navigation

| Key | Action |
| --- | --- |
| `j` / `k` / `h` / `l` | Move down / up / left / right (arrow keys also work) |
| `Ctrl-d` / `Ctrl-u` | Next / previous page |
| `1` – `5` | Switch views (`1` Home, `2` Search, `3` Queue, `4` Player, `5` Playlists) |
| `/` | Open search |
| `:` | Open command palette *(planned — not yet merged)* |
| `Esc` | Go back |
| `?` | Open help menu |
| `q` | Detach while playing or queued; quit when idle (no longer means back) |
| `Q` | Stop playback and quit (prompts only while something is playing) |

## Rows (every view)

| Key | Action |
| --- | --- |
| `Enter` | Play |
| `a` | Add to queue |
| `w` | Add to playlist |
| `s` | Shuffle-play |
| `i` | Inspect |
| `L` | Like / unlike (cross playlists) |
| `o` | Open track's web page ([Web pages](web-pages.md)) |
| `f` | Find on another site in the browser |
| `r` | Rematch copies across sites |
| `E` | Rename |
| `d` | Remove |
| `D` | Delete |
| `J` / `K` | Move row down / up |
| `v` | Play 30-second sample |
| `c` | New playlist (Home and Playlists) |
| `N` | Not interested *(planned — not yet merged)* |

## Player view: copies row

| Key | Action |
| --- | --- |
| `Tab` | Move to the copies row, on the current copy; `Tab` or `Esc` leaves it |
| `←` / `→` | Choose a copy |
| `Enter` | Play that copy and remember its platform for the track |
| `o` | Open that copy's web page |
| `x` | Unlink that copy (asks first) |

## Queue view

| Key | Action |
| --- | --- |
| `m` | Cycle queue mode (`Partial` / `Zero` for playlists; mixes always run in `Total`) |
| `e` | Switch suggestion engine |
| `x` | Reroll suggestions |
| `C` | Clear queue |

## Removed keys

The following legacy keys have been removed: `z`, `P`, `F`, `Ctrl-s`, copy-URL shortcuts, and
device-picker / Spotify-specific keys. `q` now detaches or quits instead of going back; use `Esc`
to go back.

## Rebinding in `config.yml`

Override keys under the `keybindings:` section using the same syntax as other settings:

```yaml
keybindings:
  toggle_playback: "space"
  next_track: "n"
  previous_track: "p"
  seek_backwards: "<"
  seek_forwards: ">"
  increase_volume: "+"
  decrease_volume: "-"
  repeat: "R"
  search: "/"
  help: "?"
```

### Key syntax

- Single characters: `"a"`, `"A"`, `"/"`, `"<"`, `"+"`, `" "` (or `"space"`).
- Modifiers: `"ctrl-d"`, `"ctrl-u"`, `"alt-,"`, `"alt-shift-left"`.
- Named keys: `"enter"`, `"esc"`, `"tab"`, `"backspace"`, `"del"`, `"up"`, `"down"`, `"left"`,
  `"right"`, `"pageup"`, `"pagedown"`, `"home"`, `"end"`, `"ins"`, `"f1"`–`"f12"`.
- Disabled: `"unknown"`.

The keys `H`, arrows, `backspace` and `enter` are reserved by list navigation in the current
key parser.
