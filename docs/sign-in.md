# Sign-in

Sign-in is optional and configured per site: YouTube Music, SoundCloud and Bandcamp. Without a
credential, a site runs signed out and plays public tracks.

For each site, musicatui checks four sources in order and uses the first one that provides a
credential:

1. Environment variable
2. `behavior.credential_command`
3. `behavior.cookies_from_browser`
4. Signed out

## Environment variables

Setting the variable for a site takes precedence over every other source:

| Site | Variable | Value |
| --- | --- | --- |
| YouTube | `MUSICATUI_YTDLP_COOKIES_YOUTUBE` | Path to a Netscape-format cookies file |
| Bandcamp | `MUSICATUI_BANDCAMP_COOKIES` | Path to a Netscape-format cookies file |
| SoundCloud | `MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN` | OAuth token string |

Empty values are treated as unset. Cookie files referenced by environment variables belong to the
caller, so musicatui reads them in place and never deletes them.

## Credential helper (`behavior.credential_command`)

If no environment variable is set for a site, musicatui runs `behavior.credential_command` (read
once at launch). The command is split on whitespace and executed directly without a shell: the
first word is the program, the remaining words are leading arguments, and the site name (`youtube`,
`soundcloud` or `bandcamp`) is appended as the final argument.

The default is:

```yaml
behavior:
  credential_command: "webtoken get"
```

- Standard output is captured; standard error is discarded so credentials never reach logs.
- For YouTube and Bandcamp, stdout must contain Netscape-format cookie file contents.
- For SoundCloud, stdout must contain the OAuth token string.
- A non-zero exit code or empty output counts as signed out for that site.
- Set `credential_command: ""` to turn the helper off and rely only on environment variables and
  (optionally) browser cookies.

## Browser cookies (`behavior.cookies_from_browser`)

When neither an environment variable nor the credential helper supplies a sign-in, musicatui can
read cookies from a browser through `yt-dlp`:

```yaml
behavior:
  cookies_from_browser: "firefox"
  # or a specific profile:
  # cookies_from_browser: "firefox:my-profile"
```

Any browser value accepted by `yt-dlp --cookies-from-browser` works (for example `firefox`,
`firefox:<profile>`, `chromium`, `brave`). An empty string (the default) disables browser sign-in.

`yt-dlp` exports cookies into a temporary cookie jar inside the runtime directory once per load,
and musicatui splits out only the relevant entries:

- `youtube.com` and `google.com` cookies for YouTube
- `bandcamp.com` cookies for Bandcamp
- SoundCloud's `oauth_token` cookie as the SoundCloud token

The temporary jar is removed immediately after reading. Only counts (not cookie values or tokens)
are logged. Read once at launch; restart musicatui after changing this setting.

If you prefer not to keep `webtoken` installed, turn the helper off so musicatui goes straight to
the browser:

```yaml
behavior:
  credential_command: ""
  cookies_from_browser: "firefox"
```

## Runtime cookie files and privacy

Cookie files written from the credential helper or browser export live in
`$XDG_RUNTIME_DIR/musicatui/<site>.cookies` (falling back to `<temp dir>/musicatui` when
`XDG_RUNTIME_DIR` is unset):

- The directory is created with mode `0700`.
- Each cookie file is created with mode `0600` and replaced atomically via rename.
- Files written by musicatui are deleted when the UI exits.
- SoundCloud OAuth tokens stay in memory and are never written to disk.

Each site's credential is sent only to that site. YouTube cookies are passed to YouTube calls and
`yt-dlp`; the SoundCloud OAuth token is sent to SoundCloud's API and passed to `yt-dlp` for
SoundCloud calls only; Bandcamp cookies are used only for signed-in Bandcamp requests.

## Refused requests and retry

When a signed-in request fails with HTTP 401/403 or a `yt-dlp` sign-in error, musicatui refreshes
that site's credential once (re-running the credential helper or re-reading the browser; environment
variables are not re-read) and retries the request. If the retry is also refused, that site is
marked signed out for the rest of the session so its calls fall back to public mode without
affecting the other sites.
