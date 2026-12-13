//! The sites that the external `yt-dlp` binary serves for spotatui: YouTube,
//! Bandcamp and SoundCloud.
//!
//! Everything that differs between the sites lives here: the page URL that
//! gets downloaded, the format selector, the search prefix, and the extra
//! yt-dlp arguments. The credential rules are per site and fixed:
//!
//! - **Bandcamp** is always logged out. Its calls get `--no-cookies
//!   --no-cache-dir` and never any argument from the environment.
//! - **YouTube** gets `--cookies <file>` when `SPOTATUI_YTDLP_COOKIES_YOUTUBE`
//!   is set, followed by the global `SPOTATUI_YTDLP_ARGS` options. Those
//!   options are for YouTube only.
//! - **SoundCloud** gets `--username oauth --password <token>` when
//!   `SPOTATUI_SOUNDCLOUD_OAUTH_TOKEN` is set, and nothing else.
//!
//! The token is an argument of the yt-dlp process, so it is visible to
//! anything that lists processes. Error text never carries it: see [`redact`].

use anyhow::{anyhow, bail, Result};

use super::{is_valid_video_id, FORMAT_SELECTOR};

/// The env var holding a Netscape cookies file for YouTube calls.
pub const YOUTUBE_COOKIES_ENV: &str = "SPOTATUI_YTDLP_COOKIES_YOUTUBE";

/// The env var holding a SoundCloud OAuth token for SoundCloud calls.
pub const SOUNDCLOUD_TOKEN_ENV: &str = "SPOTATUI_SOUNDCLOUD_OAUTH_TOKEN";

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
  /// `--ignore-config`. `global` is the parsed `SPOTATUI_YTDLP_ARGS`; it is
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
  /// Read both variables. Empty values count as unset.
  pub fn from_env() -> Self {
    Self::from_values(
      std::env::var(YOUTUBE_COOKIES_ENV).ok(),
      std::env::var(SOUNDCLOUD_TOKEN_ENV).ok(),
    )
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

#[cfg(test)]
mod tests {
  use super::*;

  fn creds(cookies: Option<&str>, token: Option<&str>) -> SiteCredentials {
    SiteCredentials::from_values(cookies.map(String::from), token.map(String::from))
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
