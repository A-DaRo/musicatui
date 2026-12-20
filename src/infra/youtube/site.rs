//! The sites that the external `yt-dlp` binary serves for musicatui: YouTube,
//! Bandcamp and SoundCloud.
//!
//! Everything that differs between the sites lives here: the page URL that
//! gets downloaded, the format selector, the search prefix, and the extra
//! yt-dlp arguments. The credential rules are per site and fixed:
//!
//! - **Bandcamp** playback calls are always logged out. Its yt-dlp calls get
//!   `--no-cookies --no-cache-dir` and never any argument from the environment.
//!   The signed-in Bandcamp search cookie (`MUSICATUI_BANDCAMP_COOKIES`) is read
//!   only by the search client in `site_search`, never into these credentials.
//! - **YouTube** gets `--cookies <file>` when `MUSICATUI_YTDLP_COOKIES_YOUTUBE`
//!   is set, followed by the global `MUSICATUI_YTDLP_ARGS` options. Those
//!   options are for YouTube only.
//! - **SoundCloud** gets `--username oauth --password <token>` when
//!   `MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN` is set, and nothing else.
//!
//! Every request the app makes to YouTube and SoundCloud is signed in; Bandcamp is
//! signed out only for the audio it streams or downloads. A call whose sign-in is
//! missing falls back to signed out and logs that once, by call name. The table
//! below is the audit of every network call, by module.
//!
//! | Call | Module | Sign-in |
//! |------|--------|---------|
//! | YouTube Music search (songs, albums, playlists) | `music` | YouTube cookies + SAPISIDHASH; consent cookie merged |
//! | YouTube Music radio (`next`, Up Next) | `mix` (`fetch_youtube_next`) | YouTube cookies + SAPISIDHASH |
//! | YouTube Music home, mix tracks, library, likes, collections | `platform_mix`, `likes`, `collections` | YouTube cookies + SAPISIDHASH |
//! | YouTube audio stream, download, mark watched | `mod` (`run`) | YouTube cookies file (`--cookies`) |
//! | YouTube cross copy lookups | `cross` (via `music`) | YouTube cookies + SAPISIDHASH |
//! | SoundCloud mixed selections, system playlists, track lookup | `platform_mix` | OAuth token |
//! | SoundCloud related tracks, search, audio stream | `mix`, `site_search`, `mod` (`run`) | OAuth token (`--username oauth`) |
//! | SoundCloud likes, collections, play history | `likes`, `collections`, `crossfeed` | OAuth token |
//! | SoundCloud cover art (oEmbed) | `track_art` | none: a public endpoint with no sign-in to send |
//! | Bandcamp track related, album pages | `mix` (`fetch_bandcamp_related`) | Bandcamp cookie when present |
//! | Bandcamp search, page reads | `site_search` | Bandcamp cookie when present |
//! | Bandcamp cover art (track page) | `track_art` | Bandcamp cookie when present |
//! | Bandcamp audio stream, download | `mod` (`run`) | none (`--no-cookies --no-cache-dir`) |
//!
//! The token is an argument of the yt-dlp process, so it is visible to
//! anything that lists processes. Error text never carries it: see [`redact`].

use anyhow::{anyhow, bail, Result};

use super::{is_valid_video_id, FORMAT_SELECTOR};

/// The env var holding a Netscape cookies file for YouTube calls.
pub const YOUTUBE_COOKIES_ENV: &str = "MUSICATUI_YTDLP_COOKIES_YOUTUBE";

/// The env var holding a SoundCloud OAuth token for SoundCloud calls.
pub const SOUNDCLOUD_TOKEN_ENV: &str = "MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN";

/// The env var naming a Netscape cookies file with the Bandcamp login. Only the
/// Bandcamp search reads it (see `site_search`); playback never does.
pub const BANDCAMP_COOKIES_ENV: &str = "MUSICATUI_BANDCAMP_COOKIES";

/// Replaces every secret in an error or log line.
pub const REDACTED: &str = "<redacted>";

/// Format selector for the sites that carry no per-format preference.
const GENERIC_FORMAT_SELECTOR: &str = "bestaudio";

/// One of the sites a yt-dlp call can target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
  YouTube,
  Bandcamp,
  // Constructed once the SoundCloud queue item and search route to it.
  #[allow(dead_code)]
  SoundCloud,
}

impl Site {
  /// The yt-dlp format selector for audio downloads.
  pub fn format_selector(self) -> &'static str {
    match self {
      Site::YouTube => FORMAT_SELECTOR,
      Site::Bandcamp | Site::SoundCloud => GENERIC_FORMAT_SELECTOR,
    }
  }

  /// The yt-dlp search prefix, or `None` when the site has no yt-dlp search.
  pub fn search_prefix(self) -> Option<&'static str> {
    match self {
      Site::YouTube => Some("ytsearch"),
      Site::SoundCloud => Some("scsearch"),
      Site::Bandcamp => None,
    }
  }

  /// Whether a failed download is retried with the embedded YouTube player clients.
  pub fn embedded_retry(self) -> bool {
    self == Site::YouTube
  }

  /// The page URL that yt-dlp downloads for `target`.
  ///
  /// For YouTube, `target` is a video id, checked against the id charset
  /// because it is placed in an argument. For Bandcamp and SoundCloud,
  /// `target` is the canonical track page URL. It must be `https`, carry no
  /// userinfo or port, sit on the site's domain, and hold no whitespace or
  /// control characters. Anything else is refused before an argv is built.
  pub fn watch_url(self, target: &str) -> Result<String> {
    match self {
      Site::YouTube => {
        if !is_valid_video_id(target) {
          bail!("Invalid YouTube video id: {target:?}");
        }
        Ok(format!("https://www.youtube.com/watch?v={target}"))
      }
      Site::Bandcamp => page_url(target, "bandcamp.com"),
      Site::SoundCloud => page_url(target, "soundcloud.com"),
    }
  }

  /// The extra yt-dlp arguments for a call to this site, placed right after
  /// `--ignore-config`. `global` is the parsed `MUSICATUI_YTDLP_ARGS`; it is
  /// used for YouTube only.
  pub fn extra_args(self, global: &[String], creds: &SiteCredentials) -> Result<Vec<String>> {
    match self {
      Site::YouTube => {
        let mut args = Vec::new();
        if let Some(path) = &creds.youtube_cookies {
          args.push("--cookies".to_string());
          args.push(path.clone());
        }
        args.extend(global.iter().cloned());
        Ok(args)
      }
      Site::Bandcamp => Ok(
        ["--no-cookies", "--no-cache-dir"]
          .map(String::from)
          .into_iter()
          .collect(),
      ),
      Site::SoundCloud => Ok(match &creds.soundcloud_token {
        Some(token) => vec![
          "--username".to_string(),
          "oauth".to_string(),
          "--password".to_string(),
          token.clone(),
        ],
        None => Vec::new(),
      }),
    }
  }
}

/// Credentials read from the environment, one set per site. Debug output
/// never shows the token.
#[derive(Clone, Default)]
pub struct SiteCredentials {
  youtube_cookies: Option<String>,
  soundcloud_token: Option<String>,
}

impl std::fmt::Debug for SiteCredentials {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("SiteCredentials")
      .field("youtube_cookies", &self.youtube_cookies.is_some())
      .field(
        "soundcloud_token",
        &self.soundcloud_token.as_ref().map(|_| REDACTED),
      )
      .finish()
  }
}

impl SiteCredentials {
  /// The credentials as a fixed source, for tests that need a given sign-in.
  #[cfg(test)]
  pub fn source(self) -> std::sync::Arc<crate::infra::credentials::CredentialSource> {
    let snapshot = crate::infra::credentials::Snapshot {
      youtube_cookies: self.youtube_cookies.map(std::path::PathBuf::from),
      soundcloud_token: self
        .soundcloud_token
        .map(crate::infra::credentials::Secret::new),
      bandcamp_cookies: None,
    };
    std::sync::Arc::new(crate::infra::credentials::CredentialSource::fixed(snapshot))
  }

  /// Build from raw values; empty values count as unset.
  pub fn from_values(youtube_cookies: Option<String>, soundcloud_token: Option<String>) -> Self {
    SiteCredentials {
      youtube_cookies: non_empty(youtube_cookies),
      soundcloud_token: non_empty(soundcloud_token),
    }
  }

  /// The secret values that must never reach an error message.
  pub fn secrets(&self) -> Vec<&str> {
    self.soundcloud_token.as_deref().into_iter().collect()
  }

  /// Refuses the credential `site` would use if it would be read as an option by
  /// yt-dlp. Errors never include the value.
  pub fn validate(&self, site: Site) -> Result<()> {
    if let (Site::YouTube, Some(path)) = (site, &self.youtube_cookies) {
      if path.starts_with('-') || path.contains('\0') || path.contains('\n') {
        bail!("{YOUTUBE_COOKIES_ENV} is not a usable cookies file path");
      }
    }
    if let (Site::SoundCloud, Some(token)) = (site, &self.soundcloud_token) {
      let bad =
        token.starts_with('-') || token.chars().any(|c| c.is_whitespace() || c.is_control());
      if bad {
        bail!("{SOUNDCLOUD_TOKEN_ENV} is not a usable token");
      }
    }
    Ok(())
  }
}

fn non_empty(value: Option<String>) -> Option<String> {
  value
    .map(|v| v.trim().to_string())
    .filter(|v| !v.is_empty())
}

/// Replace every non-empty secret in `text` with [`REDACTED`].
pub fn redact(text: &str, secrets: &[&str]) -> String {
  secrets
    .iter()
    .filter(|secret| !secret.is_empty())
    .fold(text.to_string(), |text, secret| {
      text.replace(secret, REDACTED)
    })
}

/// Validate a track page URL for `domain` and return its normalised form.
fn page_url(target: &str, domain: &str) -> Result<String> {
  let invalid = || anyhow!("Invalid {domain} track URL");
  if target.bytes().any(|b| b <= b' ' || b == 0x7f) {
    return Err(invalid());
  }
  let url = url::Url::parse(target).map_err(|_| invalid())?;
  let host = url.host_str().unwrap_or_default();
  let on_domain = host == domain || host.ends_with(&format!(".{domain}"));
  if url.scheme() != "https"
    || !on_domain
    || !url.username().is_empty()
    || url.password().is_some()
    || url.port().is_some()
  {
    return Err(invalid());
  }
  Ok(url.to_string())
}

impl Site {
  /// Every site, in the order the yt-dlp lookups try them.
  pub const ALL: [Site; 3] = [Site::YouTube, Site::Bandcamp, Site::SoundCloud];

  /// The service whose sign-in this site's calls use.
  pub fn service(self) -> crate::infra::credentials::Service {
    use crate::infra::credentials::Service;
    match self {
      Site::YouTube => Service::YouTube,
      Site::Bandcamp => Service::Bandcamp,
      Site::SoundCloud => Service::SoundCloud,
    }
  }

  /// The URI scheme of this site's playable items.
  pub fn scheme(self) -> &'static str {
    match self {
      Site::YouTube => "youtube:",
      Site::Bandcamp => "bandcamp:",
      Site::SoundCloud => "soundcloud:",
    }
  }

  /// The site a URI belongs to, judged by its scheme alone.
  pub fn from_uri(uri: &str) -> Option<Site> {
    Site::ALL
      .into_iter()
      .find(|site| uri.starts_with(site.scheme()))
  }

  /// The URI of a track page on this site. YouTube takes a video id and
  /// has its own `youtube:<id>` form; Bandcamp and SoundCloud take the
  /// track page URL, validated by [`Site::watch_url`] and carried as
  /// `<scheme><base64url(url)>`, so the id has no `:`, `/`, `.` or `?` in it.
  #[cfg_attr(not(test), allow(dead_code))] // search results build these URIs
  pub fn page_uri(self, target: &str) -> Result<String> {
    let page = self.watch_url(target)?;
    Ok(match self {
      Site::YouTube => format!("{}{target}", self.scheme()),
      Site::Bandcamp | Site::SoundCloud => {
        format!("{}{}", self.scheme(), base64url_encode(page.as_bytes()))
      }
    })
  }

  /// The yt-dlp target of a URI: the video id for YouTube, the decoded and
  /// re-validated track page URL for Bandcamp and SoundCloud. The result is
  /// what [`Site::watch_url`] accepts, so it is safe to place in argv.
  pub fn target_from_uri(uri: &str) -> Result<(Site, String)> {
    let site = Site::from_uri(uri).ok_or_else(|| anyhow!("Not a yt-dlp site URI: {uri}"))?;
    let id = &uri[site.scheme().len()..];
    let target = match site {
      Site::YouTube => id.to_string(),
      Site::Bandcamp | Site::SoundCloud => {
        if !id
          .bytes()
          .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
          bail!("Invalid {} id", site.scheme().trim_end_matches(':'));
        }
        let bytes = base64url_decode(id)
          .ok_or_else(|| anyhow!("Invalid {} id", site.scheme().trim_end_matches(':')))?;
        String::from_utf8(bytes)
          .map_err(|_| anyhow!("Invalid {} id", site.scheme().trim_end_matches(':')))?
      }
    };
    // Re-check the decoded URL: a host or scheme that fails here never reaches argv.
    site.watch_url(&target)?;
    Ok((site, target))
  }
}

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// RFC 4648 base64url without padding.
#[cfg_attr(not(test), allow(dead_code))]
pub fn base64url_encode(bytes: &[u8]) -> String {
  let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
  for chunk in bytes.chunks(3) {
    let n = chunk
      .iter()
      .enumerate()
      .fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
    for i in 0..=chunk.len() {
      out.push(B64URL[((n >> (18 - 6 * i)) & 63) as usize] as char);
    }
  }
  out
}

/// Inverse of [`base64url_encode`]. Refuses any character outside the
/// base64url alphabet, padding, and a length that cannot come from whole bytes.
pub fn base64url_decode(text: &str) -> Option<Vec<u8>> {
  if text.len() % 4 == 1 {
    return None;
  }
  let mut out = Vec::with_capacity(text.len() * 3 / 4);
  let mut buffer = 0u32;
  let mut bits = 0u32;
  for byte in text.bytes() {
    let value = B64URL.iter().position(|c| *c == byte)? as u32;
    buffer = (buffer << 6) | value;
    bits += 6;
    if bits >= 8 {
      bits -= 8;
      out.push((buffer >> bits) as u8);
      buffer &= (1 << bits) - 1;
    }
  }
  Some(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn creds(cookies: Option<&str>, token: Option<&str>) -> SiteCredentials {
    SiteCredentials::from_values(cookies.map(String::from), token.map(String::from))
  }

  /// Bandcamp playback arguments are the same logged-out set whatever else is
  /// configured: the signed-in search cookie has no field in these credentials,
  /// so no argument can carry it.
  #[test]
  fn bandcamp_playback_arguments_never_carry_a_cookie() {
    let global = vec!["--cookies-from-browser".to_string(), "firefox".to_string()];
    let configured = creds(Some("/tmp/youtube.txt"), Some("dummy-token"));
    let args = Site::Bandcamp.extra_args(&global, &configured).unwrap();
    assert_eq!(args, vec!["--no-cookies", "--no-cache-dir"]);
    assert!(
      args
        .iter()
        .all(|arg| !arg.contains("cookie") || arg == "--no-cookies"),
      "{args:?}"
    );
  }

  #[test]
  fn youtube_watch_url_takes_a_valid_video_id_only() {
    assert_eq!(
      Site::YouTube.watch_url("5NV6Rdv1a3I").unwrap(),
      "https://www.youtube.com/watch?v=5NV6Rdv1a3I"
    );
    for bad in ["", "a b", "x&y=1", "https://evil.example/"] {
      assert!(Site::YouTube.watch_url(bad).is_err(), "{bad:?}");
    }
  }

  #[test]
  fn bandcamp_and_soundcloud_accept_https_track_pages_on_their_domain() {
    assert_eq!(
      Site::Bandcamp
        .watch_url("https://artist.bandcamp.com/track/song-name")
        .unwrap(),
      "https://artist.bandcamp.com/track/song-name"
    );
    assert_eq!(
      Site::Bandcamp.watch_url("https://bandcamp.com/x").unwrap(),
      "https://bandcamp.com/x"
    );
    assert_eq!(
      Site::SoundCloud
        .watch_url("https://soundcloud.com/user/slug")
        .unwrap(),
      "https://soundcloud.com/user/slug"
    );
  }

  #[test]
  fn page_urls_of_other_hosts_schemes_and_shapes_are_refused() {
    let refused = [
      "http://artist.bandcamp.com/track/x",
      "https://bandcamp.com.evil.example/track/x",
      "https://evil.example/bandcamp.com/track/x",
      "https://evil.example/x.bandcamp.com",
      "https://user:pass@artist.bandcamp.com/track/x",
      "https://artist.bandcamp.com:8443/track/x",
      "https://artist.bandcamp.com/track/x y",
      "https://artist.bandcamp.com/track/x\n--proxy",
      "ftp://artist.bandcamp.com/track/x",
      "--proxy=evil",
      "",
    ];
    for url in refused {
      assert!(
        Site::Bandcamp.watch_url(url).is_err(),
        "bandcamp accepted {url:?}"
      );
    }
    assert!(Site::SoundCloud
      .watch_url("https://bandcamp.com/track/x")
      .is_err());
    assert!(Site::SoundCloud
      .watch_url("https://soundcloud.com.evil.example/u/s")
      .is_err());
  }

  #[test]
  fn format_selector_and_search_prefix_per_site() {
    assert_eq!(Site::YouTube.format_selector(), FORMAT_SELECTOR);
    assert_eq!(Site::Bandcamp.format_selector(), "bestaudio");
    assert_eq!(Site::SoundCloud.format_selector(), "bestaudio");
    assert_eq!(Site::YouTube.search_prefix(), Some("ytsearch"));
    assert_eq!(Site::SoundCloud.search_prefix(), Some("scsearch"));
    assert_eq!(Site::Bandcamp.search_prefix(), None);
    assert!(Site::YouTube.embedded_retry());
    assert!(!Site::Bandcamp.embedded_retry());
    assert!(!Site::SoundCloud.embedded_retry());
  }

  #[test]
  fn bandcamp_args_are_fixed_and_ignore_the_environment() {
    let global = vec!["--cookies-from-browser".to_string(), "firefox".to_string()];
    let all = creds(Some("/tmp/cookies.txt"), Some("tok"));
    assert_eq!(
      Site::Bandcamp.extra_args(&global, &all).unwrap(),
      ["--no-cookies", "--no-cache-dir"]
    );
    assert_eq!(
      Site::Bandcamp
        .extra_args(&[], &SiteCredentials::default())
        .unwrap(),
      ["--no-cookies", "--no-cache-dir"]
    );
  }

  #[test]
  fn youtube_args_are_cookies_then_global_options() {
    let global = vec!["--proxy".to_string(), "http://127.0.0.1:9".to_string()];
    assert_eq!(
      Site::YouTube
        .extra_args(&global, &creds(Some("/cfg/yt.txt"), Some("tok")))
        .unwrap(),
      ["--cookies", "/cfg/yt.txt", "--proxy", "http://127.0.0.1:9"]
    );
    assert_eq!(
      Site::YouTube
        .extra_args(&global, &SiteCredentials::default())
        .unwrap(),
      ["--proxy", "http://127.0.0.1:9"]
    );
  }

  #[test]
  fn soundcloud_args_carry_the_token_only_when_set_and_never_global_options() {
    let global = vec!["--proxy".to_string(), "x".to_string()];
    assert_eq!(
      Site::SoundCloud
        .extra_args(&global, &creds(Some("/cfg/yt.txt"), Some("tok-123")))
        .unwrap(),
      ["--username", "oauth", "--password", "tok-123"]
    );
    assert!(Site::SoundCloud
      .extra_args(&global, &SiteCredentials::default())
      .unwrap()
      .is_empty());
  }

  #[test]
  fn empty_values_count_as_unset() {
    let c = creds(Some("  "), Some(""));
    assert!(c.youtube_cookies.is_none());
    assert!(c.soundcloud_token.is_none());
    assert!(c.secrets().is_empty());
  }

  #[test]
  fn credentials_that_yt_dlp_would_read_as_options_are_refused_without_echoing_them() {
    let error = creds(None, Some("-x"))
      .validate(Site::SoundCloud)
      .unwrap_err()
      .to_string();
    assert!(!error.contains("-x"), "{error}");
    assert!(creds(None, Some("a b")).validate(Site::SoundCloud).is_err());
    assert!(creds(Some("-evil"), None).validate(Site::YouTube).is_err());
    // A bad credential only blocks the site that would read it.
    assert!(creds(None, Some("-x")).validate(Site::YouTube).is_ok());
    assert!(creds(Some("-evil"), None).validate(Site::Bandcamp).is_ok());
    assert!(creds(Some("/ok/cookies.txt"), Some("tok"))
      .validate(Site::YouTube)
      .is_ok());
  }

  #[test]
  fn debug_output_never_shows_the_token() {
    let debug = format!("{:?}", creds(Some("/c"), Some("super-secret-token")));
    assert!(!debug.contains("super-secret-token"), "{debug}");
  }

  #[test]
  fn redact_replaces_every_secret_occurrence() {
    let text = "ERROR: token super-secret-token rejected; again super-secret-token";
    let redacted = redact(text, &["super-secret-token", ""]);
    assert!(!redacted.contains("super-secret-token"), "{redacted}");
    assert_eq!(redacted.matches(REDACTED).count(), 2);
    assert_eq!(redact("plain", &[]), "plain");
  }
}

#[cfg(test)]
mod codec_tests {
  use super::*;

  #[test]
  fn base64url_round_trips_every_length_without_padding() {
    for len in 0..40usize {
      let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
      let encoded = base64url_encode(&bytes);
      assert!(!encoded.contains('='), "{encoded}");
      assert!(encoded
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
      assert_eq!(base64url_decode(&encoded).unwrap(), bytes, "len {len}");
    }
  }

  #[test]
  fn base64url_matches_the_rfc_vectors() {
    assert_eq!(base64url_encode(b"f"), "Zg");
    assert_eq!(base64url_encode(b"fo"), "Zm8");
    assert_eq!(base64url_encode(b"foo"), "Zm9v");
    assert_eq!(base64url_encode(b"foobar"), "Zm9vYmFy");
    // 0xfb 0xff encodes to the two characters that base64 (not base64url) writes as + and /.
    assert_eq!(base64url_encode(&[0xfb, 0xff]), "-_8");
    assert_eq!(base64url_decode("-_8").unwrap(), [0xfb, 0xff]);
  }

  #[test]
  fn base64url_decode_refuses_foreign_characters_and_impossible_lengths() {
    for bad in ["Zm9+", "Zm9/", "Zm8=", "Zm 9", "Zm.9", "a", "abcde"] {
      assert!(base64url_decode(bad).is_none(), "{bad:?}");
    }
  }

  #[test]
  fn bandcamp_uri_round_trips_through_the_page_url() {
    let page = "https://artist.bandcamp.com/track/song-name";
    let uri = Site::Bandcamp.page_uri(page).unwrap();
    assert!(uri.starts_with("bandcamp:"), "{uri}");
    let id = &uri["bandcamp:".len()..];
    assert!(id
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    assert_eq!(
      Site::target_from_uri(&uri).unwrap(),
      (Site::Bandcamp, page.to_string())
    );
  }

  #[test]
  fn soundcloud_uri_round_trips_through_the_page_url() {
    let page = "https://soundcloud.com/user/slug";
    let uri = Site::SoundCloud.page_uri(page).unwrap();
    assert!(uri.starts_with("soundcloud:"), "{uri}");
    assert_eq!(
      Site::target_from_uri(&uri).unwrap(),
      (Site::SoundCloud, page.to_string())
    );
  }

  #[test]
  fn youtube_uri_keeps_the_plain_video_id_form() {
    assert_eq!(
      Site::YouTube.page_uri("5NV6Rdv1a3I").unwrap(),
      "youtube:5NV6Rdv1a3I"
    );
    assert_eq!(
      Site::target_from_uri("youtube:5NV6Rdv1a3I").unwrap(),
      (Site::YouTube, "5NV6Rdv1a3I".to_string())
    );
    assert!(Site::target_from_uri("youtube:playlist:PL1").is_err());
  }

  #[test]
  fn a_uri_naming_another_host_or_scheme_is_refused_at_both_ends() {
    // Encoding refuses a URL outside the site's domain or not on https.
    assert!(Site::Bandcamp
      .page_uri("https://evil.example/track/x")
      .is_err());
    assert!(Site::SoundCloud
      .page_uri("http://soundcloud.com/u/s")
      .is_err());
    // A hand-made URI whose decoded URL points elsewhere is refused too.
    let evil = base64url_encode(b"https://evil.example/x.bandcamp.com");
    assert!(Site::target_from_uri(&format!("bandcamp:{evil}")).is_err());
    let plain_http = base64url_encode(b"http://artist.bandcamp.com/track/x");
    assert!(Site::target_from_uri(&format!("bandcamp:{plain_http}")).is_err());
    let wrong_site = base64url_encode(b"https://soundcloud.com/u/s");
    assert!(Site::target_from_uri(&format!("bandcamp:{wrong_site}")).is_err());
  }

  #[test]
  fn an_id_outside_the_charset_is_refused_before_decoding() {
    for bad in [
      "bandcamp:Zm9v.bar",
      "bandcamp:a/b",
      "bandcamp:a?b",
      "bandcamp:a b",
      "bandcamp:a:b",
      "bandcamp:",
      "soundcloud:-- --proxy",
    ] {
      assert!(Site::target_from_uri(bad).is_err(), "{bad:?}");
    }
  }

  #[test]
  fn scheme_lookup_takes_the_exact_prefixes_only() {
    assert_eq!(Site::from_uri("bandcamp:x"), Some(Site::Bandcamp));
    assert_eq!(Site::from_uri("soundcloud:x"), Some(Site::SoundCloud));
    assert_eq!(Site::from_uri("youtube:x"), Some(Site::YouTube));
    assert_eq!(Site::from_uri("unknown:track:x"), None);
    assert_eq!(Site::from_uri("bandcampx:x"), None);
  }
}
