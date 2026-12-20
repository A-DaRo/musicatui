# Web pages

Pressing `o` opens a track's web page on its site, and `f` opens a search page for the track on
another site so you can pick a matching copy. Both keys use `behavior.web_open` in `config.yml`.
No shell is involved when launching any preset.

## Presets

| Preset | What it runs | Related setting |
| --- | --- | --- |
| `system` (default) | The OS default URL opener | none |
| `firefox-profile` | `firefox -P <profile> --new-window <url>` (omits `-P` if profile is empty) | `behavior.web_open_profile` |
| `chromium-app` | `<browser> --app=<url>` | `behavior.web_open_browser` (default `chromium`) |
| `custom` | `<command words...> <site> <url>` | `behavior.web_open_command` |

If a launched program exits with a non-zero status within 2 seconds, musicatui reports an error. A
program still running after 2 seconds counts as opened.

## Examples

### Default browser

```yaml
behavior:
  web_open: system
```

### Dedicated Firefox profile

```yaml
behavior:
  web_open: firefox-profile
  web_open_profile: music
```

If `web_open_profile` is left empty, Firefox opens a new window in its default profile.

### Chromium app window

Opens a window without tabs or an address bar:

```yaml
behavior:
  web_open: chromium-app
  web_open_browser: chromium   # or brave, google-chrome-stable, etc.
```

If `web_open_browser` is left empty, it falls back to `chromium`.

### Custom command

```yaml
behavior:
  web_open: custom
  web_open_command: "/usr/local/bin/music-web-open --reuse"
```

`web_open_command` is split on whitespace into the program and any leading arguments. The site id
(`youtube`, `soundcloud` or `bandcamp`) and the URL are appended as the last two arguments:

```text
/usr/local/bin/music-web-open --reuse soundcloud https://soundcloud.com/...
```

If `web_open_command` is empty while `web_open` is `custom`, musicatui falls back to the system
opener.

## Migrating older configs

Older configs that set only `behavior.web_open_command` without `behavior.web_open` automatically
load as `web_open: custom`, so existing custom opener commands keep working unchanged.
