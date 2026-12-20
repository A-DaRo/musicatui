# Themes

musicatui ships with built-in theme presets and supports custom colors in `config.yml`. Open
Settings (`Alt-,`, or `Ctrl-,` on macOS) and choose **Theme** to switch presets live.

## Built-in presets

| Preset | Description |
| --- | --- |
| `Default (Cyan)` | Default RGB cyan theme |
| `Terminal (ANSI)` | Uses your terminal's ANSI palette (live-recolored by tools like pywal) |
| `Pookie Pink` | Bright pink theme |
| `Spotify` | Green accent palette (`#1DB954`) |
| `Vesper` | Minimal dark theme with warm orange accents |
| `Dracula` | Dark purple/pink palette |
| `Nord` | Arctic blue palette |
| `Solarized Dark` | Classic dark Solarized palette |
| `Monokai` | Vibrant colors on a dark background |
| `Gruvbox` | Warm retro groove colors |
| `Gruvbox Light` | Light Gruvbox variant |
| `Gruvbox Cove` | Gruvbox dark on `bg0` with green primary and aqua secondary accents |
| `Catppuccin Mocha` | Pastel dark palette |
| `Tokyo Night` | [Tokyo Night](https://github.com/folke/tokyonight.nvim) palette |
| `Kanagawa` | [Kanagawa](https://github.com/rebelot/kanagawa.nvim) Wave palette |

Preset names must match the table exactly, including capitalization and parentheses. Any other
value is treated as `Custom`.

## Custom themes

Define your own colors under `theme:` in `config.yml` (in `$XDG_CONFIG_HOME/musicatui/config.yml`,
or `~/.config/musicatui/config.yml`):

```yaml
theme:
  preset: "Custom"             # required for the color keys below to take effect
  active: "137, 180, 250"      # current playing song
  banner: "180, 190, 254"      # home banner
  error_border: "243, 139, 168"
  error_text: "243, 139, 168"
  hint: "249, 226, 175"
  hovered: "203, 166, 247"
  inactive: "108, 112, 134"
  playbar_background: "30, 30, 46"
  playbar_progress: "166, 227, 161"
  playbar_progress_text: "166, 227, 161"
  playbar_text: "205, 214, 244"
  selected: "137, 180, 250"
  text: "205, 214, 244"
  header: "255, 255, 255"
  background: "30, 30, 46"
  highlighted_lyrics: "166, 227, 161"
```

When saving from the Settings screen, musicatui writes `preset:` into `config.yml`. Color keys only
apply when `preset` is `"Custom"` or when `preset:` is omitted. If a named preset such as `"Nord"`
is set, that preset's colors override individual color keys.

### Color values

RGB strings give consistent colors across terminals:

```yaml
text: "205, 214, 244"    # "red, green, blue" (0-255)
```

Named ANSI colors (`Reset`, `Black`, `Red`, `Green`, `Yellow`, `Blue`, `Magenta`, `Cyan`, `Gray`,
`DarkGray`, `LightRed`, `LightGreen`, `LightYellow`, `LightBlue`, `LightMagenta`, `LightCyan`,
`White`) are also supported and follow your terminal's color scheme.

### Banner gradient and cover-art theming

- `behavior.banner_gradient: false` draws the home banner in `theme.banner` instead of the animated
  RGB gradient. `Terminal (ANSI)` defaults this to `false`; all other presets default to `true`.
- `behavior.cover_art_theme: true` (requires `art-decode`, included in `cover-art`) recolors UI
  accents from the current track's cover art.
- `theme.cover_art_dither_color` sets the accent color for dithered cover art (`auto` follows
  `playbar_progress`, or use an RGB string or named color). See
  [Configuration](configuration.md#cover-art-dithering).

## Contributing themes

Presets live in `ThemePreset` in `src/core/theme.rs`.
