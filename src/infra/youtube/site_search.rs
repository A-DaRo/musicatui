//! Track search for SoundCloud and Bandcamp.
//!
//! SoundCloud is searched through yt-dlp's flat search (`scsearch`), which
//! returns one JSON document with an `entries` array. Bandcamp has no yt-dlp
//! search that is fast enough, so it is searched over HTTP: the site's own
//! autocomplete endpoint first, then a scrape of the search page if that
//! endpoint fails.
//!
//! Bandcamp search is logged out unless the user has signed in: then the
//! cookies named by `SPOTATUI_BANDCAMP_COOKIES` are sent with search requests
//! only (see [`bandcamp_search_cookie`]). Each request builds a fresh HTTP
//! client with no cookie store, so a cookie never outlives its request. The
//! playback calls never see the cookie: they go through yt-dlp with
//! `--no-cookies`, and `SiteCredentials` does not hold it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::site::Site;
use super::{YouTubeSource, SEARCH_LIMIT};
use crate::core::plugin_api::TrackInfo;
use crate::infra::credentials::{refused, CredentialSource, Service};

pub(super) const BANDCAMP_BASE_URL: &str = "https://bandcamp.com";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const SOUNDCLOUD_SEARCH_TIMEOUT: Duration = Duration::from_secs(45);

/// One search row from a SoundCloud or Bandcamp search, before it becomes a [`TrackInfo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteHit {
  pub site: Site,
  /// The track page URL, already validated for its site.
  pub page_url: String,
  pub title: String,
  pub artist: String,
  pub album: String,
  pub duration_ms: u64,
  /// The site's own numeric id for the track, when the search gave one.
  pub id: Option<String>,
  /// The cover image address the site gave for the track, when its search answered with one.
  pub image_url: Option<String>,
}

impl SiteHit {
  /// The queue row for this hit: `soundcloud:<id>` or `bandcamp:<id>`, with the
  /// metadata the track table shows.
  pub fn track_info(&self) -> Result<TrackInfo> {
    let uri = self.site.page_uri(&self.page_url)?;
    Ok(TrackInfo {
      generated_name: None,
      uri: Some(uri),
      name: self.title.clone(),
      artists: if self.artist.is_empty() {
        Vec::new()
      } else {
        vec![self.artist.clone()]
      },
      album: self.album.clone(),
      duration_ms: self.duration_ms,
      id: self.id.clone(),
      album_id: None,
      artist_refs: vec![],
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: self.image_url.clone(),
      release_date: None,
    })
  }
}

impl YouTubeSource {
  /// Bandcamp track search, signed in with the Bandcamp cookies when there are any. A
  /// refused search refreshes the sign-in once (see [`CredentialSource::with_refresh`]).
  pub async fn search_bandcamp(&self, query: &str) -> Result<Vec<SiteHit>> {
    self
      .with_sign_in(Service::Bandcamp, |snapshot| async move {
        BandcampSearch::live(snapshot.bandcamp_cookies.as_deref())
          .search_tracks(query)
          .await
      })
      .await
  }

  /// Bandcamp album search, signed in the same way as [`Self::search_bandcamp`].
  pub async fn search_bandcamp_albums(&self, query: &str) -> Result<Vec<SiteHit>> {
    self
      .with_sign_in(Service::Bandcamp, |snapshot| async move {
        BandcampSearch::live(snapshot.bandcamp_cookies.as_deref())
          .search_albums(query)
          .await
      })
      .await
  }

  /// Search SoundCloud through `scsearch`, returning up to [`SEARCH_LIMIT`] tracks.
  pub async fn search_soundcloud(&self, query: &str) -> Result<Vec<SiteHit>> {
    let prefix = Site::SoundCloud
      .search_prefix()
      .expect("SoundCloud has a yt-dlp search prefix");
    let stdout = self
      .run(
        Site::SoundCloud,
        &[
          "--flat-playlist",
          "--dump-single-json",
          "--no-warnings",
          &format!("{prefix}{SEARCH_LIMIT}:{query}"),
        ],
        SOUNDCLOUD_SEARCH_TIMEOUT,
      )
      .await?;
    Ok(parse_soundcloud_search(&stdout))
  }
}

/// A track's title, artist, duration and site id, as yt-dlp reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackMeta {
  pub title: String,
  pub artist: String,
  pub duration_ms: Option<u64>,
  pub id: Option<String>,
}

impl YouTubeSource {
  /// Metadata of one track page (or YouTube video) without downloading it,
  /// through the same per-site argv rules as every other call.
  pub async fn track_metadata(&self, site: Site, target: &str) -> Result<TrackMeta> {
    let url = site.watch_url(target)?;
    let stdout = self
      .run(
        site,
        &[
          "--no-download",
          "--dump-single-json",
          "--no-playlist",
          "--no-warnings",
          &url,
        ],
        SOUNDCLOUD_SEARCH_TIMEOUT,
      )
      .await?;
    parse_track_metadata(&stdout)
  }
}

/// Read the metadata document of one track. A document without a title is an error.
pub fn parse_track_metadata(stdout: &str) -> Result<TrackMeta> {
  let value: Value = serde_json::from_str(stdout.trim())
    .map_err(|_| anyhow!("yt-dlp did not return track metadata"))?;
  let title = text(&value, "title");
  if title.is_empty() {
    bail!("yt-dlp returned track metadata without a title");
  }
  let artist = ["artist", "uploader", "channel"]
    .iter()
    .map(|key| text(&value, key))
    .find(|artist| !artist.is_empty())
    .unwrap_or_default();
  Ok(TrackMeta {
    title,
    artist,
    duration_ms: value
      .get("duration")
      .and_then(Value::as_f64)
      .filter(|secs| *secs > 0.0)
      .map(|secs| (secs * 1000.0) as u64),
    id: value.get("id").and_then(|id| match id {
      Value::String(s) => Some(s.clone()),
      Value::Number(n) => Some(n.to_string()),
      _ => None,
    }),
  })
}

/// Map a `--flat-playlist --dump-single-json` search document to hits. Entries
/// without a usable track page URL are dropped, and so are entries that name a
/// host other than SoundCloud.
pub fn parse_soundcloud_search(stdout: &str) -> Vec<SiteHit> {
  let Ok(document) = serde_json::from_str::<Value>(stdout) else {
    return Vec::new();
  };
  document
    .get("entries")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(|entry| {
      let page_url = entry.get("webpage_url")?.as_str()?;
      let page_url = Site::SoundCloud.watch_url(page_url).ok()?;
      let title = text(entry, "title");
      if title.is_empty() {
        return None;
      }
      Some(SiteHit {
        site: Site::SoundCloud,
        page_url,
        title,
        artist: text(entry, "uploader"),
        album: "SoundCloud".to_string(),
        duration_ms: entry
          .get("duration")
          .and_then(Value::as_f64)
          .map(|secs| (secs * 1000.0) as u64)
          .unwrap_or(0),
        id: entry.get("id").and_then(|id| match id {
          Value::String(s) => Some(s.clone()),
          Value::Number(n) => Some(n.to_string()),
          _ => None,
        }),
        image_url: entry
          .get("artwork_url")
          .and_then(Value::as_str)
          .map(str::to_string),
      })
    })
    .collect()
}

fn text(value: &Value, key: &str) -> String {
  value
    .get(key)
    .and_then(Value::as_str)
    .unwrap_or_default()
    .trim()
    .to_string()
}

/// Client for Bandcamp's search. Holds the base URL and, when the user is
/// signed in, the `Cookie` header that search requests send. Every request
/// builds its own client, so no cookie store outlives a request.
pub struct BandcampSearch {
  base_url: String,
  /// The `Cookie` header value of a signed-in search. Never logged or shown.
  cookie: Option<String>,
}

impl BandcampSearch {
  /// A logged-out search against `base_url`.
  #[cfg_attr(not(test), allow(dead_code))]
  pub fn new(base_url: &str) -> Self {
    Self::with_cookie(base_url, None)
  }

  /// A search against `base_url` that sends `cookie` with each request, when one is given.
  pub fn with_cookie(base_url: &str, cookie: Option<String>) -> Self {
    BandcampSearch {
      base_url: base_url.trim_end_matches('/').to_string(),
      cookie,
    }
  }

  /// The live site. Signed in when `cookies` names a readable Netscape cookies file
  /// holding the Bandcamp login cookies. The file is read on each call, so a refreshed
  /// sign-in takes effect on the next search.
  pub fn live(cookies: Option<&Path>) -> Self {
    let cookie = cookies.and_then(|path| bandcamp_search_cookie(path.to_str()));
    Self::with_cookie(BANDCAMP_BASE_URL, cookie)
  }

  /// Track hits for `query`: the autocomplete endpoint, then the search page.
  pub async fn search_tracks(&self, query: &str) -> Result<Vec<SiteHit>> {
    match self.autocomplete(query).await {
      Ok(hits) => Ok(hits),
      Err(error) => {
        log::info!("Bandcamp search endpoint failed, scraping the search page: {error:#}");
        self.scrape(query).await
      }
    }
  }

  /// A fresh client with no cookie store (reqwest's default) and no proxy from
  /// the environment. The only header it adds is the search cookie, when signed in.
  fn client(&self) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
      .connect_timeout(CONNECT_TIMEOUT)
      .timeout(REQUEST_TIMEOUT);
    if let Some(cookie) = &self.cookie {
      let mut headers = reqwest::header::HeaderMap::new();
      headers.insert(
        reqwest::header::COOKIE,
        reqwest::header::HeaderValue::from_str(cookie)?,
      );
      builder = builder.default_headers(headers);
    }
    Ok(builder.build()?)
  }

  /// Album hits for `query` from the autocomplete endpoint alone. Unlike track search there is
  /// no page scrape behind it: a failure is the albums' failure.
  pub async fn search_albums(&self, query: &str) -> Result<Vec<SiteHit>> {
    let value = self.autocomplete_value(query, "a").await?;
    Ok(parse_album_autocomplete(&value))
  }

  /// The text of one album or track page, read with the Bandcamp sign-in (the search client's
  /// cookie, when the process has one). Only a page on Bandcamp's own domain is fetched.
  pub async fn fetch_page(&self, page_url: &str) -> Result<String> {
    let url = Site::Bandcamp.watch_url(page_url)?;
    let response = self.client()?.get(url).send().await?;
    if !response.status().is_success() {
      return Err(refused(
        response.status(),
        format!("Bandcamp page returned {}", response.status()),
      ));
    }
    Ok(response.text().await?)
  }

  async fn autocomplete(&self, query: &str) -> Result<Vec<SiteHit>> {
    let value = self.autocomplete_value(query, "t").await?;
    Ok(parse_autocomplete(&value))
  }

  /// The autocomplete answer for `query`, restricted to one result type: `t` tracks, `a` albums.
  async fn autocomplete_value(&self, query: &str, search_filter: &str) -> Result<Value> {
    let body = json!({
      "search_text": query,
      "search_filter": search_filter,
      "full_page": false,
      "fan_id": null,
    });
    let response = self
      .client()?
      .post(format!(
        "{}/api/bcsearch_public_api/1/autocomplete_elastic",
        self.base_url
      ))
      .json(&body)
      .send()
      .await?;
    if !response.status().is_success() {
      return Err(refused(
        response.status(),
        format!("Bandcamp autocomplete returned {}", response.status()),
      ));
    }
    Ok(response.json().await?)
  }

  async fn scrape(&self, query: &str) -> Result<Vec<SiteHit>> {
    let response = self
      .client()?
      .get(format!("{}/search", self.base_url))
      .query(&[("q", query), ("item_type", "t")])
      .send()
      .await?;
    if !response.status().is_success() {
      return Err(refused(
        response.status(),
        format!("Bandcamp search page returned {}", response.status()),
      ));
    }
    Ok(parse_search_html(&response.text().await?))
  }
}

/// The `Cookie` header value for a signed-in Bandcamp search, read from the
/// Netscape cookies file at `path`. `None` when no path is set, the file cannot
/// be read, or it holds neither login cookie. The value is never logged.
pub fn bandcamp_search_cookie(path: Option<&str>) -> Option<String> {
  let path = path.map(str::trim).filter(|path| !path.is_empty())?;
  let text = std::fs::read_to_string(path).ok()?;
  bandcamp_cookie_header(&text)
}

/// The Bandcamp `Cookie` header of the process's sign-in, read through `credentials`. `None`
/// when there is none, which is logged once under `call`. The value is never logged.
pub(crate) async fn bandcamp_sign_in_cookie(
  credentials: &CredentialSource,
  call: &'static str,
) -> Option<String> {
  let result = credentials
    .with_refresh(Service::Bandcamp, |snapshot| async move {
      let path = snapshot
        .bandcamp_cookies
        .ok_or_else(|| anyhow!("no Bandcamp sign-in"))?;
      bandcamp_search_cookie(path.to_str()).ok_or_else(|| anyhow!("no Bandcamp sign-in"))
    })
    .await;
  match result {
    Ok(cookie) => Some(cookie),
    Err(_) => {
      crate::infra::credentials::log_signed_out_once(Service::Bandcamp, call);
      None
    }
  }
}

/// The `identity` and `js_logged_in` cookies of the Bandcamp domain in a
/// Netscape cookies file, as one `Cookie` header value.
pub fn bandcamp_cookie_header(netscape: &str) -> Option<String> {
  let pairs: Vec<String> = ["identity", "js_logged_in"]
    .iter()
    .filter_map(|name| {
      netscape
        .lines()
        .find_map(|line| netscape_cookie_value(line, name))
        .map(|value| format!("{name}={value}"))
    })
    .collect();
  (!pairs.is_empty()).then(|| pairs.join("; "))
}

/// The value of cookie `name` when `line` is a Bandcamp-domain row of a Netscape file.
fn netscape_cookie_value(line: &str, name: &str) -> Option<String> {
  // curl writes HttpOnly cookies as a row whose domain carries this prefix.
  let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
  if line.starts_with('#') || line.trim().is_empty() {
    return None;
  }
  let fields: Vec<&str> = line.split('\t').collect();
  if fields.len() < 7 {
    return None;
  }
  let domain = fields[0].trim_start_matches('.');
  let on_bandcamp = domain == "bandcamp.com" || domain.ends_with(".bandcamp.com");
  if !on_bandcamp || fields[5] != name {
    return None;
  }
  let value = fields[6].trim();
  // A value that would break the header line is not a cookie we can send.
  let usable = !value.is_empty()
    && !value
      .chars()
      .any(|c| c.is_control() || c == ';' || c == ' ');
  usable.then(|| value.to_string())
}

/// Track rows of an autocomplete response (`auto.results`, type `t`).
pub fn parse_autocomplete(value: &Value) -> Vec<SiteHit> {
  parse_autocomplete_rows(value, "t")
}

/// Album rows of an autocomplete response (type `a`). Each album's page URL is its
/// `item_url_path`; the track count is not in the answer, so it is not read here.
pub fn parse_album_autocomplete(value: &Value) -> Vec<SiteHit> {
  parse_autocomplete_rows(value, "a")
}

fn parse_autocomplete_rows(value: &Value, row_type: &str) -> Vec<SiteHit> {
  value
    .pointer("/auto/results")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter(|row| row.get("type").and_then(Value::as_str) == Some(row_type))
    .filter_map(|row| {
      let page_url = Site::Bandcamp
        .watch_url(row.get("item_url_path")?.as_str()?)
        .ok()?;
      let title = text(row, "name");
      if title.is_empty() {
        return None;
      }
      Some(SiteHit {
        site: Site::Bandcamp,
        page_url,
        title,
        artist: text(row, "band_name"),
        album: text(row, "album_name"),
        duration_ms: 0,
        id: None,
        image_url: row
          .get("art_id")
          .and_then(|id| {
            id.as_u64()
              .map(|id| id.to_string())
              .or_else(|| id.as_str().map(str::to_string))
          })
          .filter(|id| !id.is_empty())
          .map(|id| format!("https://f4.bcbits.com/img/a{id}_10.jpg")),
      })
    })
    .collect()
}

/// Track links on a Bandcamp search page. The page carries no metadata that is
/// safe to rely on here, so the title is the URL slug and the artist is the
/// subdomain. Only links that pass the Bandcamp URL check are kept.
pub fn parse_search_html(html: &str) -> Vec<SiteHit> {
  let mut hits: Vec<SiteHit> = Vec::new();
  for part in html.split("href=\"").skip(1) {
    let Some(href) = part.split('"').next() else {
      continue;
    };
    if !href.contains("/track/") {
      continue;
    }
    // The query and fragment (tracking parameters) are not part of the track.
    let Ok(mut link) = url::Url::parse(&html_unescape(href)) else {
      continue;
    };
    link.set_query(None);
    link.set_fragment(None);
    let Ok(page_url) = Site::Bandcamp.watch_url(link.as_str()) else {
      continue;
    };
    if hits.iter().any(|hit| hit.page_url == page_url) {
      continue;
    }
    let Ok(url) = url::Url::parse(&page_url) else {
      continue;
    };
    let artist = url
      .host_str()
      .and_then(|host| host.strip_suffix(".bandcamp.com"))
      .unwrap_or_default()
      .to_string();
    let slug = url.path().rsplit('/').next().unwrap_or_default();
    hits.push(SiteHit {
      site: Site::Bandcamp,
      page_url,
      title: slug.replace('-', " "),
      artist,
      album: String::new(),
      duration_ms: 0,
      id: None,
      image_url: None,
    });
  }
  hits
}

/// Decode the HTML entities a Bandcamp attribute or href carries. `&amp;` goes last so an
/// escaped entity name is not decoded twice.
fn html_unescape(text: &str) -> String {
  text
    .replace("&quot;", "\"")
    .replace("&#34;", "\"")
    .replace("&#x22;", "\"")
    .replace("&apos;", "'")
    .replace("&#39;", "'")
    .replace("&#x27;", "'")
    .replace("&lt;", "<")
    .replace("&gt;", ">")
    .replace("&amp;", "&")
}

/// The track length in milliseconds that a Bandcamp track page carries in its
/// `data-tralbum` attribute (`trackinfo[0].duration`, in seconds). `None` when the page
/// has no such attribute, its JSON does not parse, or the length is not positive.
pub fn parse_tralbum_duration_ms(html: &str) -> Option<u64> {
  const ATTRIBUTE: &str = "data-tralbum=\"";
  let start = html.find(ATTRIBUTE)? + ATTRIBUTE.len();
  let rest = &html[start..];
  // The JSON is HTML-attribute-escaped, so the first raw quote closes the attribute.
  let end = rest.find('"')?;
  let json = html_unescape(&rest[..end]);
  let value: Value = serde_json::from_str(&json).ok()?;
  let seconds = value
    .pointer("/trackinfo/0/duration")
    .and_then(Value::as_f64)?;
  (seconds.is_finite() && seconds > 0.0).then(|| (seconds * 1000.0).round() as u64)
}

/// Track lengths read from Bandcamp track pages in this process, by page URL. A repeated
/// search finds its lengths here instead of asking the site again.
fn bandcamp_duration_cache() -> &'static Mutex<HashMap<String, u64>> {
  static CACHE: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
  CACHE.get_or_init(Default::default)
}

fn cached_bandcamp_duration(page_url: &str) -> Option<u64> {
  bandcamp_duration_cache()
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .get(page_url)
    .copied()
}

fn remember_bandcamp_duration(page_url: &str, duration_ms: u64) {
  bandcamp_duration_cache()
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .insert(page_url.to_string(), duration_ms);
}

/// The length of one Bandcamp track page in milliseconds, read logged out. A page that
/// answers with no length gives `None` and is not cached, so a later search asks again.
pub async fn bandcamp_track_duration_ms(page_url: &str) -> Result<Option<u64>> {
  if let Some(duration_ms) = cached_bandcamp_duration(page_url) {
    return Ok(Some(duration_ms));
  }
  let page = BandcampSearch::new(BANDCAMP_BASE_URL)
    .fetch_page(page_url)
    .await?;
  let duration_ms = parse_tralbum_duration_ms(&page);
  if let Some(duration_ms) = duration_ms {
    remember_bandcamp_duration(page_url, duration_ms);
  }
  Ok(duration_ms)
}

#[cfg(test)]
mod duration_tests {
  use super::*;

  /// A track page as the site serves it: the attribute is HTML-escaped JSON.
  const TRACK_PAGE: &str = r#"<html><head></head><body>
    <script type="text/javascript" data-tralbum="{&quot;id&quot;:42,&quot;trackinfo&quot;:[{&quot;id&quot;:7,&quot;title&quot;:&quot;Tom &amp; Jerry&quot;,&quot;duration&quot;:184.5,&quot;file&quot;:null}],&quot;url&quot;:&quot;https://band.bandcamp.com/track/song-one&quot;}"></script>
    </body></html>"#;

  #[test]
  fn the_tralbum_attribute_gives_the_track_length_in_milliseconds() {
    assert_eq!(parse_tralbum_duration_ms(TRACK_PAGE), Some(184_500));
  }

  #[test]
  fn a_page_without_a_usable_tralbum_gives_no_length() {
    assert_eq!(parse_tralbum_duration_ms("<html>no attribute</html>"), None);
    let unterminated = r#"<script data-tralbum="{&quot;trackinfo&quot;:[{&quot;duration&quot;:3}]"#;
    assert_eq!(parse_tralbum_duration_ms(unterminated), None);
    let zero = r#"<script data-tralbum="{&quot;trackinfo&quot;:[{&quot;duration&quot;:0}]}">"#;
    assert_eq!(parse_tralbum_duration_ms(zero), None);
    let no_track = r#"<script data-tralbum="{&quot;trackinfo&quot;:[]}">"#;
    assert_eq!(parse_tralbum_duration_ms(no_track), None);
  }

  #[test]
  fn the_cache_returns_a_length_it_was_given_and_nothing_for_an_unknown_page() {
    let page = "https://cache-test.bandcamp.com/track/remembered-once";
    assert_eq!(cached_bandcamp_duration(page), None);
    remember_bandcamp_duration(page, 61_000);
    assert_eq!(cached_bandcamp_duration(page), Some(61_000));
  }
}

#[cfg(test)]
mod tests {
  use super::super::music::MusicSearch;
  use super::super::site::SiteCredentials;
  use super::*;
  use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
  use tokio::net::TcpListener;

  #[test]
  fn soundcloud_entries_map_to_track_rows_with_their_page_url() {
    let stdout = r#"{"entries": [
      {"id": 88335161, "title": "Get Lucky", "uploader": "DJ KB", "duration": 246.381,
       "webpage_url": "https://soundcloud.com/eldjkb/get-lucky-original-version"},
      {"id": "254112175", "title": "Instant Crush", "uploader": "Daft Punk", "duration": 30,
       "webpage_url": "https://soundcloud.com/daftpunkofficialmusic/instant-crush"}
    ]}"#;
    let hits = parse_soundcloud_search(stdout);
    assert_eq!(hits.len(), 2);
    assert_eq!(
      hits[0].page_url,
      "https://soundcloud.com/eldjkb/get-lucky-original-version"
    );
    assert_eq!(hits[0].duration_ms, 246_381);
    assert_eq!(hits[0].id.as_deref(), Some("88335161"));
    assert_eq!(hits[1].id.as_deref(), Some("254112175"));
    assert_eq!(hits[1].duration_ms, 30_000);

    let row = hits[0].track_info().unwrap();
    assert!(row.uri.as_deref().unwrap().starts_with("soundcloud:"));
    assert_eq!(row.artists, ["DJ KB"]);
    assert_eq!(row.album, "SoundCloud");
  }

  #[test]
  fn soundcloud_entries_on_another_host_or_without_a_title_are_dropped() {
    let stdout = r#"{"entries": [
      {"title": "Evil", "webpage_url": "https://evil.example/eldjkb/x"},
      {"title": "", "webpage_url": "https://soundcloud.com/u/no-title"},
      {"title": "Plain http", "webpage_url": "http://soundcloud.com/u/plain"},
      {"title": "Ok", "webpage_url": "https://soundcloud.com/u/ok"}
    ]}"#;
    let hits = parse_soundcloud_search(stdout);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Ok");
  }

  #[test]
  fn a_search_document_that_is_not_json_gives_no_rows() {
    assert!(parse_soundcloud_search("not json").is_empty());
    assert!(parse_soundcloud_search("{}").is_empty());
  }

  #[test]
  fn autocomplete_track_rows_map_to_bandcamp_hits() {
    let value = json!({"auto": {"results": [
      {"type": "a", "name": "An Album", "item_url_path": "https://x.bandcamp.com/album/a"},
      {"type": "t", "name": "Song One", "band_name": "Band X",
       "album_name": "Album Y", "item_url_path": "https://band.bandcamp.com/track/song-one"},
      {"type": "t", "name": "Escape", "item_url_path": "https://evil.example/track/x"},
      {"type": "t", "name": "", "item_url_path": "https://band.bandcamp.com/track/untitled"}
    ]}});
    let hits = parse_autocomplete(&value);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].title, "Song One");
    assert_eq!(hits[0].artist, "Band X");
    assert_eq!(hits[0].album, "Album Y");
    assert_eq!(hits[0].page_url, "https://band.bandcamp.com/track/song-one");
    assert!(hits[0]
      .track_info()
      .unwrap()
      .uri
      .unwrap()
      .starts_with("bandcamp:"));
  }

  #[test]
  fn autocomplete_album_rows_map_to_bandcamp_album_hits_and_skip_tracks() {
    let value = json!({"auto": {"results": [
      {"type": "t", "name": "Song One", "item_url_path": "https://band.bandcamp.com/track/song-one"},
      {"type": "a", "name": "An Album", "band_name": "Band X",
       "item_url_path": "https://band.bandcamp.com/album/an-album"},
      {"type": "a", "name": "Escape", "item_url_path": "https://evil.example/album/x"}
    ]}});
    let hits = parse_album_autocomplete(&value);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].title, "An Album");
    assert_eq!(hits[0].artist, "Band X");
    assert_eq!(hits[0].page_url, "https://band.bandcamp.com/album/an-album");
  }

  #[test]
  fn the_search_page_scrape_keeps_only_bandcamp_track_links_once() {
    let html = r#"
      <a href="https://band.bandcamp.com/track/song-one?from=search">one</a>
      <a href="https://band.bandcamp.com/track/song-one?from=search">again</a>
      <a href="https://band.bandcamp.com/album/not-a-track">album</a>
      <a href="https://evil.example/track/x">elsewhere</a>
      <a href="http://band.bandcamp.com/track/plain">plain</a>
    "#;
    let hits = parse_search_html(html);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].artist, "band");
    assert_eq!(hits[0].title, "song one");
    assert_eq!(hits[0].page_url, "https://band.bandcamp.com/track/song-one");
  }

  /// Serves one canned response per connection and returns the request heads it saw.
  async fn serve(
    replies: Vec<(&'static str, &'static str)>,
  ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
      let mut heads = Vec::new();
      for (status, body) in replies {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut head = String::new();
        let mut length = 0usize;
        loop {
          let mut line = String::new();
          reader.read_line(&mut line).await.unwrap();
          if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
          }
          if line == "\r\n" || line.is_empty() {
            break;
          }
          head.push_str(&line);
        }
        let mut request_body = vec![0u8; length];
        reader.read_exact(&mut request_body).await.unwrap();
        heads.push(head + &String::from_utf8_lossy(&request_body));
        write_half
          .write_all(
            format!(
              "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
              body.len()
            )
            .as_bytes(),
          )
          .await
          .unwrap();
      }
      heads
    });
    (base, handle)
  }

  const DUMMY_NETSCAPE: &str = "# Netscape HTTP Cookie File\n\
    .bandcamp.com\tTRUE\t/\tTRUE\t0\tidentity\tdummy-identity\n\
    #HttpOnly_.bandcamp.com\tTRUE\t/\tTRUE\t0\tjs_logged_in\t1\n\
    .example.com\tTRUE\t/\tTRUE\t0\tidentity\tother-site-value\n\
    .bandcamp.com\tTRUE\t/\tTRUE\t0\tunrelated\tignored\n";

  #[test]
  fn netscape_file_yields_only_the_bandcamp_login_cookies() {
    assert_eq!(
      bandcamp_cookie_header(DUMMY_NETSCAPE).as_deref(),
      Some("identity=dummy-identity; js_logged_in=1")
    );
    assert_eq!(bandcamp_cookie_header("# nothing here\n"), None);
  }

  #[test]
  fn a_cookie_value_that_would_break_the_header_is_refused() {
    let line = ".bandcamp.com\tTRUE\t/\tTRUE\t0\tidentity\tbad value";
    assert_eq!(bandcamp_cookie_header(line), None);
  }

  #[test]
  fn signed_in_search_cookie_is_read_from_the_configured_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bandcamp-cookies.txt");
    std::fs::write(&path, DUMMY_NETSCAPE).unwrap();
    let cookie = bandcamp_search_cookie(path.to_str());
    assert_eq!(
      cookie.as_deref(),
      Some("identity=dummy-identity; js_logged_in=1")
    );
    assert_eq!(bandcamp_search_cookie(None), None, "unset means logged out");
    assert_eq!(
      bandcamp_search_cookie(Some("/nonexistent/bandcamp-cookies.txt")),
      None
    );
  }

  #[tokio::test]
  async fn signed_in_bandcamp_search_sends_the_cookie_on_its_request() {
    let body = r#"{"auto": {"results": [{"type": "t", "name": "Song One", "band_name": "Band X",
      "item_url_path": "https://band.bandcamp.com/track/song-one"}]}}"#;
    let (base, server) = serve(vec![("200 OK", body)]).await;
    let cookie = "identity=dummy-identity; js_logged_in=1".to_string();
    BandcampSearch::with_cookie(&base, Some(cookie))
      .search_tracks("song")
      .await
      .unwrap();
    let heads = server.await.unwrap();
    assert!(
      heads[0]
        .to_ascii_lowercase()
        .contains("cookie: identity=dummy-identity; js_logged_in=1"),
      "{}",
      heads[0]
    );
  }

  #[tokio::test]
  async fn bandcamp_search_posts_the_autocomplete_body_without_cookies() {
    let body = r#"{"auto": {"results": [{"type": "t", "name": "Song One", "band_name": "Band X",
      "item_url_path": "https://band.bandcamp.com/track/song-one"}]}}"#;
    let (base, server) = serve(vec![("200 OK", body)]).await;
    let hits = BandcampSearch::new(&base)
      .search_tracks("song")
      .await
      .unwrap();
    assert_eq!(hits.len(), 1);
    let heads = server.await.unwrap();
    let request = &heads[0];
    assert!(
      request.starts_with("POST /api/bcsearch_public_api/1/autocomplete_elastic"),
      "{request}"
    );
    assert!(request.contains("\"search_text\":\"song\""), "{request}");
    assert!(request.contains("\"search_filter\":\"t\""), "{request}");
    assert!(
      !request.to_ascii_lowercase().contains("cookie"),
      "{request}"
    );
  }

  #[tokio::test]
  async fn a_failed_autocomplete_falls_back_to_the_search_page() {
    let page = r#"<a href="https://band.bandcamp.com/track/fallback-song">x</a>"#;
    let (base, server) = serve(vec![("500 Internal Server Error", "{}"), ("200 OK", page)]).await;
    let hits = BandcampSearch::new(&base)
      .search_tracks("song")
      .await
      .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "fallback song");
    let heads = server.await.unwrap();
    assert!(
      heads[1].starts_with("GET /search?q=song&item_type=t"),
      "{}",
      heads[1]
    );
  }

  #[test]
  fn track_metadata_reads_title_artist_and_duration_and_refuses_a_nameless_document() {
    let meta = parse_track_metadata(
      r#"{"title": "Get Lucky", "artist": "Daft Punk", "duration": 249.0, "id": 42}"#,
    )
    .unwrap();
    assert_eq!(
      meta,
      TrackMeta {
        title: "Get Lucky".into(),
        artist: "Daft Punk".into(),
        duration_ms: Some(249_000),
        id: Some("42".into()),
      }
    );
    // The uploader stands in when no artist is given; a zero duration is unknown.
    let meta = parse_track_metadata(r#"{"title": "T", "uploader": "U", "duration": 0}"#).unwrap();
    assert_eq!((meta.artist.as_str(), meta.duration_ms), ("U", None));
    assert!(parse_track_metadata(r#"{"artist": "A"}"#).is_err());
    assert!(parse_track_metadata("garbage").is_err());
  }

  #[cfg(unix)]
  #[tokio::test]
  async fn soundcloud_search_runs_scsearch_with_the_oauth_form_and_maps_the_entries() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("yt-dlp");
    let body = r#"#!/bin/sh
printf '%s\n' "$@" > "$0.args"
printf '%s' '{"entries":[{"id":1,"title":"Ok","uploader":"U","duration":12,"webpage_url":"https://soundcloud.com/u/ok"}]}'
"#;
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let source = YouTubeSource {
      ytdlp: script.to_str().unwrap().into(),
      extra_args: None,
      credentials: SiteCredentials::from_values(None, Some("tok-123".into())).source(),
      music: MusicSearch::shared(),
    };

    let hits = source.search_soundcloud("daft punk").await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Ok");

    let args: Vec<String> = std::fs::read_to_string(dir.path().join("yt-dlp.args"))
      .unwrap()
      .lines()
      .map(String::from)
      .collect();
    assert!(args.iter().any(|a| a == "scsearch20:daft punk"), "{args:?}");
    assert!(args.iter().any(|a| a == "--dump-single-json"), "{args:?}");
    assert!(
      args.windows(2).any(|w| w == ["--username", "oauth"]),
      "{args:?}"
    );
    assert!(
      args.windows(2).any(|w| w == ["--password", "tok-123"]),
      "{args:?}"
    );
  }

  #[tokio::test]
  async fn an_unreachable_bandcamp_host_is_an_error_not_a_panic() {
    let error = BandcampSearch::new("http://127.0.0.1:9")
      .search_tracks("song")
      .await
      .unwrap_err();
    assert!(!error.to_string().is_empty());
  }

  #[test]
  fn a_soundcloud_search_hit_keeps_its_artwork_address() {
    let hits = parse_soundcloud_search(
      r#"{"entries":[{"webpage_url":"https://soundcloud.com/lone/airglow","title":"Airglow","uploader":"Lone","duration":151.0,"artwork_url":"https://i1.sndcdn.com/artworks-a-large.jpg"}]}"#,
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(
      hits[0].image_url.as_deref(),
      Some("https://i1.sndcdn.com/artworks-a-large.jpg")
    );
    assert_eq!(hits[0].track_info().unwrap().image_url, hits[0].image_url);
  }

  #[test]
  fn a_bandcamp_autocomplete_track_row_gets_its_cover_from_art_id() {
    let value: Value = serde_json::from_str(
      r#"{"auto":{"results":[{"type":"t","item_url_path":"https://lone.bandcamp.com/track/airglow","name":"Airglow","band_name":"Lone","album_name":"Dusk","art_id":1234567890}]}}"#,
    )
    .unwrap();
    let hits = parse_autocomplete(&value);
    assert_eq!(hits.len(), 1);
    assert_eq!(
      hits[0].image_url.as_deref(),
      Some("https://f4.bcbits.com/img/a1234567890_10.jpg")
    );
  }

  #[test]
  fn a_bandcamp_search_page_link_has_no_cover_address() {
    let hits =
      parse_search_html(r#"<a href="https://lone.bandcamp.com/track/airglow?from=search">x</a>"#);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].image_url, None);
  }

  #[cfg(feature = "art-decode")]
  #[test]
  fn a_bandcamp_search_row_cover_reaches_the_cover_lookup_after_enter() {
    use crate::core::app::App;
    use crate::core::user_config::UserConfig;
    use crate::infra::media_metadata::{
      cover_fetch_url, PlaybackItemKind, PlaybackMetadata, PlaybackSnapshot, PlaybackSource,
    };
    let value: Value = serde_json::from_str(
      r#"{"auto":{"results":[{"type":"t","item_url_path":"https://odd.bandcamp.com/track/sisters","name":"Sisters","band_name":"Odd Nosdam","album_name":"Bracken","art_id":1234567890}]}}"#,
    )
    .unwrap();
    let track = parse_autocomplete(&value)[0].track_info().unwrap();
    let uri = track.uri.clone().unwrap();
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, UserConfig::new(), None);
    // Enter on the row plays it through the queue; the playing snapshot carries no image.
    app.play_multi_search_track(&track);
    let snapshot = PlaybackSnapshot {
      metadata: PlaybackMetadata {
        title: track.name.clone(),
        artists: track.artists.clone(),
        album: String::new(),
        image_url: None,
        duration_ms: 0,
      },
      item_kind: PlaybackItemKind::Track,
      item_id: None,
      item_uri: Some(uri),
      context_uri: None,
      source: PlaybackSource::NativeRawList,
      progress_ms: 0,
      is_playing: true,
      is_live: false,
      shuffle: false,
      repeat: None,
    };
    assert_eq!(
      cover_fetch_url(&app, &snapshot).as_deref(),
      Some("https://f4.bcbits.com/img/a1234567890_10.jpg")
    );
  }
}
