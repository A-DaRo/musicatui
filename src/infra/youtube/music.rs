//! Song search through YouTube Music's own web search API.
//!
//! The rows carry the artists, album and exact duration that yt-dlp's flat
//! search rows lack, and one HTTP request replaces a yt-dlp process start.
//! Only song rows are kept. yt-dlp stays the fallback for any other failure,
//! and it still does every download.

use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, LOCATION, ORIGIN};
use reqwest::{redirect, StatusCode};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::time::Instant;

use super::platform_mix::{self, sapisid_hash};
use crate::infra::credentials::{self, CredentialSource, Service};

const BASE_URL: &str = "https://music.youtube.com";
/// The server still accepts versions from years ago; bump it with the web client now and then.
const CLIENT_VERSION: &str = "1.20261206.14.00";
/// The "Songs" filter of the search page.
const SONGS_PARAMS: &str = "EgWKAQIIAWoMEA4QChADEAQQCRAF";
/// The "Albums" filter of the search page.
const ALBUMS_PARAMS: &str = "EgWKAQIYAWoMEA4QChADEAQQCRAF";
/// The "Community playlists" filter of the search page.
const PLAYLISTS_PARAMS: &str = "EgeKAQQoADgBagwQDhAKEAMQBBAJEAU";
const USER_AGENT: &str =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
/// A dead host falls back to yt-dlp after this, not after the whole timeout.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const TIMEOUT: Duration = Duration::from_secs(15);
/// The time between two requests, so a playlist sync cannot flood the API.
const MIN_INTERVAL: Duration = Duration::from_secs(1);
const FIRST_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_COOLDOWN: Duration = Duration::from_secs(30 * 60);
/// The cover size asked for in place of the 60 or 120 px thumbnails of a row.
const COVER_SIZE: &str = "=w544-h544-l90-rj";

/// The consent cookie that accepts the cookie notice on every request.
const CONSENT_COOKIE: &str = "SOCS=CAI";

/// The request language and region, from the locale the process runs in.
#[derive(Debug, PartialEq, Eq)]
struct Locale {
  /// The interface language (`hl`), `en` when the locale names none.
  hl: String,
  /// The region (`gl`), when the locale names one.
  gl: Option<String>,
}

/// The locale of a `LANG`-style value such as `it_IT.UTF-8`: `hl` is the language and `gl` the
/// region, both lower or upper case as the locale writes them. `C`, `POSIX` and unset values
/// name no region.
fn locale_from_lang(lang: Option<&str>) -> Locale {
  let base = lang
    .unwrap_or_default()
    .split(['.', '@'])
    .next()
    .unwrap_or_default();
  let mut parts = base.split('_');
  let language = parts
    .next()
    .filter(|language| language.len() == 2 && language.bytes().all(|b| b.is_ascii_alphabetic()))
    .map(str::to_ascii_lowercase);
  let region = parts
    .next()
    .filter(|region| region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic()))
    .map(str::to_ascii_uppercase);
  Locale {
    hl: language.unwrap_or_else(|| "en".to_string()),
    gl: region,
  }
}

/// The environment variable naming the YouTube Music region (`gl`), two letters such as `NL`.
const REGION_ENV: &str = "SPOTATUI_YOUTUBE_REGION";

/// The search locale: the language from `LANG`, the region only from [`REGION_ENV`]. The region
/// `LANG` names is often not where the listener is (`en_US` is a common default everywhere), and
/// without a `gl` YouTube takes the region from the account and the address, as its web app does.
fn locale_with(lang: Option<&str>, region: Option<&str>) -> Locale {
  Locale {
    hl: locale_from_lang(lang).hl,
    gl: region
      .map(str::trim)
      .filter(|region| region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic()))
      .map(str::to_ascii_uppercase),
  }
}

/// The locale this process runs in; see [`locale_with`].
fn locale_from_env() -> Locale {
  locale_with(
    std::env::var("LANG").ok().as_deref(),
    std::env::var(REGION_ENV).ok().as_deref(),
  )
}

fn unix_seconds() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map(|d| d.as_secs())
    .unwrap_or(0)
}

/// Its text contains "429", so `is_rate_limited_error` ends a playlist sync run on it.
#[derive(Debug)]
pub(crate) struct RateLimited;

impl fmt::Display for RateLimited {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("YouTube Music rate limited this client (HTTP 429 Too Many Requests)")
  }
}

impl std::error::Error for RateLimited {}

#[derive(Debug, PartialEq)]
pub(crate) struct MusicTrack {
  pub video_id: String,
  pub title: String,
  pub artists: Vec<String>,
  pub album: Option<String>,
  pub duration_ms: u64,
  pub cover_url: Option<String>,
}

struct Gate {
  next: Instant,
  blocked_until: Instant,
  cooldown: Duration,
  visitor_id: Option<String>,
}

pub(crate) struct MusicSearch {
  http: reqwest::Client,
  base_url: String,
  gate: Mutex<Gate>,
  /// The YouTube sign-in each request is sent with. Signed out when it has none.
  credentials: Arc<CredentialSource>,
}

impl MusicSearch {
  /// One client per process, so every caller shares the request spacing and the cooldown.
  pub(crate) fn shared() -> Arc<Self> {
    // A test never reaches the real API: its search fails at once and falls back to yt-dlp.
    if cfg!(test) {
      return Arc::new(Self::new("http://127.0.0.1:9"));
    }
    static SHARED: OnceLock<Arc<MusicSearch>> = OnceLock::new();
    SHARED
      .get_or_init(|| Arc::new(Self::with_credentials(BASE_URL, credentials::shared())))
      .clone()
  }

  /// A client that reads the process-wide sign-in.
  pub(crate) fn new(base_url: &str) -> Self {
    Self::with_credentials(base_url, credentials::shared())
  }

  /// A client whose requests carry the sign-in of `credentials`.
  pub(crate) fn with_credentials(base_url: &str, credentials: Arc<CredentialSource>) -> Self {
    let now = Instant::now();
    MusicSearch {
      http: reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TIMEOUT)
        .user_agent(USER_AGENT)
        .redirect(redirect::Policy::none())
        .build()
        .unwrap_or_default(),
      base_url: base_url.trim_end_matches('/').to_string(),
      gate: Mutex::new(Gate {
        next: now,
        blocked_until: now,
        cooldown: FIRST_COOLDOWN,
        visitor_id: None,
      }),
      credentials,
    }
  }

  /// The YouTube cookie header of the sign-in, or `None` when the process has none (logged
  /// once). A cookie file that cannot be read counts as no sign-in.
  async fn sign_in_cookie(&self) -> Option<String> {
    let result = self
      .credentials
      .with_refresh(Service::YouTube, |snapshot| async move {
        let path = snapshot
          .youtube_cookies
          .ok_or_else(|| anyhow!("no YouTube sign-in"))?;
        platform_mix::read_youtube_cookie(&path).await
      })
      .await;
    match result {
      Ok(cookie) => Some(cookie),
      Err(_) => {
        credentials::log_signed_out_once(Service::YouTube, "YouTube Music search");
        None
      }
    }
  }

  /// The song rows of the first result page, one request at a time.
  pub(crate) async fn search_songs(&self, query: &str) -> Result<Vec<MusicTrack>> {
    let body = self.search_body(query, SONGS_PARAMS).await?;
    parse_songs(&body).ok_or_else(|| anyhow!("YouTube Music search answered in an unknown shape"))
  }

  /// The album rows of the first result page. Albums with no playlist to list them from
  /// are left out, since their tracks could not be fetched.
  pub(crate) async fn search_albums(&self, query: &str) -> Result<Vec<MusicCollection>> {
    let body = self.search_body(query, ALBUMS_PARAMS).await?;
    parse_collections(&body, CollectionShape::Album)
      .ok_or_else(|| anyhow!("YouTube Music search answered in an unknown shape"))
  }

  /// The playlist rows of the first result page.
  pub(crate) async fn search_playlists(&self, query: &str) -> Result<Vec<MusicCollection>> {
    let body = self.search_body(query, PLAYLISTS_PARAMS).await?;
    parse_collections(&body, CollectionShape::Playlist)
      .ok_or_else(|| anyhow!("YouTube Music search answered in an unknown shape"))
  }

  /// One filtered search request, spaced and cooled down with every other request.
  async fn search_body(&self, query: &str, params: &str) -> Result<Value> {
    let mut gate = self.gate.lock().await;
    if Instant::now() < gate.blocked_until {
      return Err(RateLimited.into());
    }
    tokio::time::sleep_until(gate.next).await;
    // Set before the request, so an aborted search still spaces the next one.
    gate.next = Instant::now() + MIN_INTERVAL;
    let result = self.request(query, params, &mut gate.visitor_id).await;
    let now = Instant::now();
    gate.next = now + MIN_INTERVAL;
    match &result {
      Err(error) if error.is::<RateLimited>() => {
        gate.blocked_until = now + gate.cooldown;
        gate.cooldown = (gate.cooldown * 2).min(MAX_COOLDOWN);
      }
      Ok(_) => gate.cooldown = FIRST_COOLDOWN,
      Err(_) => {}
    }
    result
  }

  async fn request(
    &self,
    query: &str,
    params: &str,
    visitor_id: &mut Option<String>,
  ) -> Result<Value> {
    let signed_in = self.sign_in_cookie().await;
    let locale = locale_from_env();
    let mut client = json!({
      "clientName": "WEB_REMIX",
      "clientVersion": CLIENT_VERSION,
      "hl": locale.hl,
    });
    if let Some(region) = &locale.gl {
      client["gl"] = json!(region);
    }
    let body = json!({
      "context": { "client": client },
      "query": query,
      "params": params,
    });
    // The consent cookie is merged into the sign-in: it accepts the cookie notice, so EU
    // requests get results and not a consent page.
    let cookie = match &signed_in {
      Some(sign_in) => format!("{sign_in}; {CONSENT_COOKIE}"),
      None => CONSENT_COOKIE.to_string(),
    };
    let mut request = self
      .http
      .post(format!(
        "{}/youtubei/v1/search?prettyPrint=false",
        self.base_url
      ))
      .header(ORIGIN, BASE_URL)
      .header(COOKIE, cookie.as_str())
      .json(&body);
    if let Some(auth) = signed_in
      .as_deref()
      .and_then(|sign_in| sapisid_hash(sign_in, BASE_URL, unix_seconds()))
    {
      request = request.header(AUTHORIZATION, auth);
    }
    if let Some(visitor_id) = visitor_id.as_deref() {
      request = request.header("X-Goog-Visitor-Id", visitor_id);
    }
    let response = request.send().await?;
    let status = response.status();
    let header = |name| {
      response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
    };
    if status == StatusCode::TOO_MANY_REQUESTS
      || status == StatusCode::FORBIDDEN
      || (status.is_redirection() && header(LOCATION).contains("/sorry"))
    {
      return Err(RateLimited.into());
    }
    if !status.is_success() {
      bail!("YouTube Music search returned HTTP {status}");
    }
    if !header(CONTENT_TYPE).contains("json") {
      let text = response.text().await?;
      if text.contains("unusual traffic") || text.contains("<title>Sorry") {
        return Err(RateLimited.into());
      }
      bail!("YouTube Music search did not answer with JSON");
    }
    let body: Value = response.json().await?;
    if let Some(id) = body
      .pointer("/responseContext/visitorData")
      .and_then(Value::as_str)
    {
      *visitor_id = Some(id.to_string());
    }
    Ok(body)
  }
}

/// An album or playlist row of a search response: the playlist that lists its tracks, its
/// title and its artist or author, and the track count when the row shows one.
#[derive(Debug, PartialEq)]
pub(crate) struct MusicCollection {
  pub playlist_id: String,
  pub title: String,
  pub artist: String,
  pub track_count: Option<usize>,
}

/// Which kind of collection a filtered search asks for, which decides how its rows read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollectionShape {
  Album,
  Playlist,
}

/// The album or playlist rows of a search response, or `None` when the response has no
/// section list.
fn parse_collections(body: &Value, shape: CollectionShape) -> Option<Vec<MusicCollection>> {
  let sections = body
    .pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")?
    .as_array()?;
  let Some(shelf) = sections
    .iter()
    .find_map(|section| section.pointer("/musicShelfRenderer/contents"))
  else {
    return Some(vec![]);
  };
  let shelf = shelf.as_array()?;
  Some(
    shelf
      .iter()
      .filter_map(|item| item.get("musicResponsiveListItemRenderer"))
      .filter_map(|row| parse_collection_row(row, shape))
      .collect(),
  )
}

fn parse_collection_row(row: &Value, shape: CollectionShape) -> Option<MusicCollection> {
  if row["musicItemRendererDisplayPolicy"] == "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT" {
    return None;
  }
  let title: String = column_runs(row, 0)?
    .iter()
    .filter_map(|run| run["text"].as_str())
    .collect();
  let title = title.trim().to_string();
  if title.is_empty() {
    return None;
  }
  let details = column_runs(row, 1).cloned().unwrap_or_default();
  // The subtitle reads `Album • Artist • 2024` or `Playlist • Author • 42 songs`; the first
  // group names the kind, so the artist is the group after it.
  let groups: Vec<String> = details
    .split(|run| run["text"] == " • ")
    .map(|group| {
      group
        .iter()
        .filter_map(|run| run["text"].as_str())
        .collect::<String>()
        .trim()
        .to_string()
    })
    .filter(|group| !group.is_empty())
    .collect();
  let track_count = groups.iter().find_map(|group| parse_track_count(group));
  let artist = groups
    .get(1)
    .filter(|group| parse_track_count(group).is_none())
    .cloned()
    .unwrap_or_default();
  let playlist_id = match shape {
    CollectionShape::Album => album_playlist_id(row)?,
    CollectionShape::Playlist => column_runs(row, 0)?
      .iter()
      .find_map(|run| {
        run
          .pointer("/navigationEndpoint/browseEndpoint/browseId")
          .and_then(Value::as_str)
      })?
      .strip_prefix("VL")?
      .to_string(),
  };
  if !is_plain_id(&playlist_id) {
    return None;
  }
  Some(MusicCollection {
    playlist_id,
    title,
    artist,
    track_count,
  })
}

/// The album playlist of an album row: the `OLAK5uy_` id found anywhere in the row. The
/// play button's own endpoint is the usual place, but the id also sits in the menu and the
/// title links, so a row is not dropped for lacking the one path.
fn album_playlist_id(row: &Value) -> Option<String> {
  let mut ids = Vec::new();
  collect_playlist_ids(row, &mut ids);
  ids.into_iter().find(|id| id.starts_with("OLAK5uy_"))
}

/// Every `playlistId` string under `node`, in document order.
fn collect_playlist_ids(node: &Value, ids: &mut Vec<String>) {
  match node {
    Value::Object(map) => {
      for (key, value) in map {
        if key == "playlistId" {
          if let Some(id) = value.as_str() {
            ids.push(id.to_string());
          }
        }
        collect_playlist_ids(value, ids);
      }
    }
    Value::Array(items) => {
      for item in items {
        collect_playlist_ids(item, ids);
      }
    }
    _ => {}
  }
}

/// `42 songs` or `1 track` as a count; `None` for any other group.
fn parse_track_count(group: &str) -> Option<usize> {
  let number = group
    .strip_suffix(" songs")
    .or_else(|| group.strip_suffix(" song"))
    .or_else(|| group.strip_suffix(" tracks"))
    .or_else(|| group.strip_suffix(" track"))?;
  if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit() || b == b',') {
    return None;
  }
  number.replace(',', "").parse().ok()
}

/// A playlist id as it appears in a URL: letters, digits, `-` and `_` only.
fn is_plain_id(id: &str) -> bool {
  !id.is_empty()
    && id
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The song rows of a search response, or `None` when the response has no section list.
fn parse_songs(body: &Value) -> Option<Vec<MusicTrack>> {
  let sections = body
    .pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")?
    .as_array()?;
  // A search with no match has only message sections.
  let Some(shelf) = sections
    .iter()
    .find_map(|section| section.pointer("/musicShelfRenderer/contents"))
  else {
    return Some(vec![]);
  };
  let shelf = shelf.as_array()?;
  Some(
    shelf
      .iter()
      .filter_map(|item| item.get("musicResponsiveListItemRenderer"))
      .filter_map(parse_row)
      .collect(),
  )
}

fn parse_row(row: &Value) -> Option<MusicTrack> {
  if row["musicItemRendererDisplayPolicy"] == "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT" {
    return None;
  }
  let watch = row
    .pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint")?;
  let kind = watch
    .pointer("/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType")
    .and_then(Value::as_str)?;
  if kind != "MUSIC_VIDEO_TYPE_ATV" && kind != "MUSIC_VIDEO_TYPE_PRIVATELY_OWNED_TRACK" {
    return None;
  }
  let video_id = watch["videoId"]
    .as_str()
    .filter(|id| super::is_valid_video_id(id))?;
  let title: String = column_runs(row, 0)?
    .iter()
    .filter_map(|run| run["text"].as_str())
    .collect();
  let details = column_runs(row, 1)?;
  let groups: Vec<&[Value]> = details
    .split(|run| run["text"] == " • ")
    .filter(|group| !group.is_empty())
    .collect();
  let (duration, groups) = groups.split_last()?;
  let duration_ms = Some(duration)
    .filter(|group| group.len() == 1 && group[0].get("navigationEndpoint").is_none())
    .and_then(|group| group[0]["text"].as_str())
    .and_then(parse_duration_ms)?;
  let artists = groups
    .first()
    .filter(|group| !is_album(group))
    .map(|group| {
      group
        .iter()
        .filter_map(|run| run["text"].as_str())
        .map(str::trim)
        .filter(|text| !matches!(*text, "" | "&" | ","))
        .map(str::to_string)
        .collect()
    })
    .unwrap_or_default();
  let album = groups
    .iter()
    .find(|group| is_album(group))
    .and_then(|group| group[0]["text"].as_str())
    .map(str::to_string);
  let cover_url = row
    .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
    .and_then(Value::as_array)
    .and_then(|thumbnails| thumbnails.last())
    .and_then(|thumbnail| thumbnail["url"].as_str())
    .map(|url| match url.rsplit_once("=w") {
      Some((base, _)) => format!("{base}{COVER_SIZE}"),
      None => url.to_string(),
    });
  Some(MusicTrack {
    video_id: video_id.to_string(),
    title: title.trim().to_string(),
    artists,
    album,
    duration_ms,
    cover_url,
  })
}

fn column_runs(row: &Value, column: usize) -> Option<&Vec<Value>> {
  row
    .pointer(&format!(
      "/flexColumns/{column}/musicResponsiveListItemFlexColumnRenderer/text/runs"
    ))?
    .as_array()
}

fn is_album(group: &[Value]) -> bool {
  group.iter().any(|run| {
    run
      .pointer("/navigationEndpoint/browseEndpoint/browseId")
      .and_then(Value::as_str)
      .is_some_and(|id| id.starts_with("MPRE"))
  })
}

/// `m:ss` or `h:mm:ss` in milliseconds. A row is asked for with `hl=en`, so the separator is `:`.
fn parse_duration_ms(text: &str) -> Option<u64> {
  let parts: Vec<&str> = text.split(':').collect();
  if !(2..=3).contains(&parts.len()) {
    return None;
  }
  let mut seconds = 0u64;
  for (index, part) in parts.iter().enumerate() {
    if !part.bytes().all(|b| b.is_ascii_digit()) {
      return None;
    }
    let value: u64 = part.parse().ok()?;
    if index > 0 && (part.len() != 2 || value > 59) {
      return None;
    }
    seconds = seconds * 60 + value;
  }
  (seconds > 0).then_some(seconds * 1000)
}

#[cfg(test)]
pub(super) mod tests {
  use super::*;
  use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
  use tokio::net::TcpListener;

  pub(in crate::infra::youtube) const FIXTURE: &str = include_str!("music_search_songs.json");

  fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
  }

  /// Serve `(status line, content type, body)` replies in order and return the request heads.
  pub(in crate::infra::youtube) async fn serve(
    replies: Vec<(&'static str, &'static str, &'static str)>,
  ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
      let mut heads = Vec::new();
      for (status, content_type, body) in replies {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut head = String::new();
        let mut content_length = 0usize;
        loop {
          let mut line = String::new();
          reader.read_line(&mut line).await.unwrap();
          if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = value.trim().parse().unwrap_or(0);
          }
          if line == "\r\n" || line.is_empty() {
            break;
          }
          head.push_str(&line);
        }
        let mut request_body = vec![0u8; content_length];
        reader.read_exact(&mut request_body).await.unwrap();
        heads.push(head + &String::from_utf8_lossy(&request_body));
        write_half
          .write_all(
            format!(
              "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
              body.len()
            )
            .as_bytes(),
          )
          .await
          .unwrap();
      }
      heads
    });
    (base_url, handle)
  }

  #[test]
  fn a_search_response_gives_its_song_rows_with_artists_album_and_duration() {
    let songs = parse_songs(&fixture()).unwrap();
    assert_eq!(
      songs,
      vec![
        MusicTrack {
          video_id: "fixtureVid1".into(),
          title: "Song One".into(),
          artists: vec!["Artist A".into(), "Artist B".into()],
          album: Some("Album X".into()),
          duration_ms: 117_000,
          cover_url: Some("https://yt3.googleusercontent.com/fixture-0=w544-h544-l90-rj".into()),
        },
        MusicTrack {
          video_id: "fixtureVid5".into(),
          title: "Song Two".into(),
          artists: vec!["Artist C".into(), "Artist D".into()],
          album: Some("Album Y".into()),
          duration_ms: 3_663_000,
          cover_url: Some("https://yt3.googleusercontent.com/fixture-1=w544-h544-l90-rj".into()),
        },
      ]
    );
  }

  #[test]
  fn a_response_without_a_row_shelf_has_no_songs_and_one_without_sections_is_unknown() {
    let mut body = fixture();
    body["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
      ["sectionListRenderer"]["contents"]
      .as_array_mut()
      .unwrap()
      .truncate(1);
    assert_eq!(parse_songs(&body), Some(vec![]));
    assert_eq!(parse_songs(&json!({})), None);
  }

  #[test]
  fn a_row_with_only_a_duration_has_no_artists() {
    let row = json!({
      "overlay": { "musicItemThumbnailOverlayRenderer": { "content": { "musicPlayButtonRenderer": {
        "playNavigationEndpoint": { "watchEndpoint": {
          "videoId": "abcdefghijk",
          "watchEndpointMusicSupportedConfigs": { "watchEndpointMusicConfig": {
            "musicVideoType": "MUSIC_VIDEO_TYPE_ATV" } },
        } } } } } },
      "flexColumns": [
        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Song" }] } } },
        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "3:14" }] } } },
      ],
    });
    let song = parse_row(&row).unwrap();
    assert_eq!((song.artists, song.duration_ms), (vec![], 194_000));
  }

  #[tokio::test]
  async fn an_aborted_search_still_spaces_the_next_one() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let search = Arc::new(MusicSearch::new(&format!(
      "http://{}",
      listener.local_addr().unwrap()
    )));
    let task = tokio::spawn({
      let search = search.clone();
      async move { search.search_songs("song").await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    task.abort();
    let _ = task.await;
    assert!(search.gate.lock().await.next > Instant::now());
  }

  /// Run by hand: `cargo test --features youtube -- --ignored live_music_search`
  #[tokio::test]
  #[ignore = "hits live YouTube Music"]
  async fn live_music_search_returns_song_rows() {
    let songs = MusicSearch::new(BASE_URL)
      .search_songs("bach cello suite")
      .await
      .unwrap();
    assert!(songs.len() >= 10, "{songs:?}");
    for song in &songs {
      assert!(
        !song.title.is_empty() && !song.artists.is_empty(),
        "{song:?}"
      );
      assert!(
        song.duration_ms > 0 && song.video_id.len() == 11,
        "{song:?}"
      );
    }
  }

  #[test]
  fn durations_are_minutes_or_hours_and_never_a_clock_like_text() {
    assert_eq!(parse_duration_ms("3:14"), Some(194_000));
    assert_eq!(parse_duration_ms("1:01:03"), Some(3_663_000));
    for text in ["4:4", "3.14", "1:60", "999999999", ":30", "0:00", "a:bc"] {
      assert_eq!(parse_duration_ms(text), None, "{text}");
    }
  }

  #[tokio::test]
  async fn a_search_reuses_the_visitor_id_the_server_gave() {
    let (base_url, server) = serve(vec![
      ("200 OK", "application/json", FIXTURE),
      ("200 OK", "application/json", FIXTURE),
    ])
    .await;
    let search = MusicSearch::new(&base_url);
    assert_eq!(search.search_songs("one").await.unwrap().len(), 2);
    assert_eq!(search.search_songs("two").await.unwrap().len(), 2);
    let heads = server.await.unwrap();
    assert!(heads[0].contains("\"query\":\"one\""));
    assert!(heads[0].contains(SONGS_PARAMS));
    assert!(!heads[0].to_ascii_lowercase().contains("x-goog-visitor-id"));
    assert!(heads[1]
      .to_ascii_lowercase()
      .contains("x-goog-visitor-id: fixturevisitor"));
  }

  #[tokio::test]
  async fn a_rate_limit_blocks_the_next_search_without_a_request() {
    let (base_url, server) = serve(vec![("429 Too Many Requests", "text/html", "slow")]).await;
    let search = MusicSearch::new(&base_url);
    for _ in 0..2 {
      let error = search.search_songs("song").await.unwrap_err();
      assert!(error.is::<RateLimited>());
      assert!(crate::infra::network::requests::is_rate_limited_error(
        &error
      ));
    }
    assert_eq!(server.await.unwrap().len(), 1);
  }

  #[tokio::test]
  async fn a_sorry_page_is_a_rate_limit() {
    let (base_url, server) = serve(vec![(
      "200 OK",
      "text/html",
      "<html><title>Sorry...</title></html>",
    )])
    .await;
    let error = MusicSearch::new(&base_url)
      .search_songs("song")
      .await
      .unwrap_err();
    assert!(error.is::<RateLimited>());
    server.await.unwrap();
  }
}

#[cfg(test)]
mod collection_tests {
  use super::*;

  pub(super) const COLLECTIONS_FIXTURE: &str = include_str!("music_search_collections.json");

  fn fixture() -> Value {
    serde_json::from_str(COLLECTIONS_FIXTURE).unwrap()
  }

  #[test]
  fn album_rows_give_their_playlist_title_and_artist_and_skip_rows_without_one() {
    let albums = parse_collections(&fixture(), CollectionShape::Album).unwrap();
    assert_eq!(
      albums,
      vec![MusicCollection {
        playlist_id: "OLAK5uy_fixturealbum1".to_string(),
        title: "Test Album".to_string(),
        artist: "Test Artist".to_string(),
        track_count: None,
      }]
    );
  }

  #[test]
  fn live_album_rows_keep_each_album_with_its_artist_and_its_album_playlist() {
    let body: Value = serde_json::from_str(include_str!("music_search_albums.json")).unwrap();
    let albums = parse_collections(&body, CollectionShape::Album).unwrap();
    let titles: Vec<(&str, &str, &str)> = albums
      .iter()
      .map(|a| (a.title.as_str(), a.artist.as_str(), a.playlist_id.as_str()))
      .collect();
    assert_eq!(
      titles,
      vec![
        (
          "Music Has The Right To Children",
          "Boards of Canada",
          "OLAK5uy_mTZiCulgHFbzkIChf8KQbUL3DWh2PCmSI"
        ),
        (
          "Geogaddi",
          "Boards of Canada",
          "OLAK5uy_kXVkPcdf0y9h8Im_G6XQ3YM_h18WBGrV0"
        ),
        (
          "Music No Longer Has the Right to Children",
          "Haunted Bunk Bed",
          "OLAK5uy_lpJ3afKHGrC9zDdln04dIWNfxDvLqUHoo"
        ),
      ]
    );
  }

  #[test]
  fn playlist_rows_give_their_id_without_the_browse_prefix_and_their_song_count() {
    let playlists = parse_collections(&fixture(), CollectionShape::Playlist).unwrap();
    assert_eq!(
      playlists,
      vec![MusicCollection {
        playlist_id: "PLfixture123".to_string(),
        title: "Chill Mix".to_string(),
        artist: "Some Author".to_string(),
        track_count: Some(42),
      }]
    );
  }

  #[test]
  fn a_response_without_a_shelf_has_no_collections_and_one_without_sections_is_unknown() {
    let empty = serde_json::json!({
      "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
        "sectionListRenderer": { "contents": [ { "itemSectionRenderer": {} } ] }
      } } } ] } }
    });
    assert_eq!(
      parse_collections(&empty, CollectionShape::Album),
      Some(vec![])
    );
    assert_eq!(
      parse_collections(&serde_json::json!({}), CollectionShape::Album),
      None
    );
  }

  #[test]
  fn track_counts_read_songs_and_tracks_and_refuse_other_text() {
    assert_eq!(parse_track_count("42 songs"), Some(42));
    assert_eq!(parse_track_count("1 track"), Some(1));
    assert_eq!(parse_track_count("1,204 songs"), Some(1204));
    assert_eq!(parse_track_count("Some Author"), None);
    assert_eq!(parse_track_count(" songs"), None);
  }
}

#[cfg(test)]
mod sign_in_tests {
  use super::tests::{serve, FIXTURE};
  use super::*;
  use crate::infra::credentials::Snapshot;

  /// A client whose sign-in is a cookie file holding a fake SAPISID.
  fn signed_in_client(base: &str, dir: &tempfile::TempDir) -> MusicSearch {
    let path = dir.path().join("youtube.txt");
    std::fs::write(
      &path,
      ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tfake-sapisid\n",
    )
    .unwrap();
    let snapshot = Snapshot {
      youtube_cookies: Some(path),
      ..Snapshot::default()
    };
    MusicSearch::with_credentials(base, Arc::new(CredentialSource::fixed(snapshot)))
  }

  #[test]
  fn the_locale_gives_the_request_language_and_region() {
    assert_eq!(
      locale_from_lang(Some("it_IT.UTF-8")),
      Locale {
        hl: "it".into(),
        gl: Some("IT".into())
      }
    );
    assert_eq!(
      locale_from_lang(Some("en_US@euro")),
      Locale {
        hl: "en".into(),
        gl: Some("US".into())
      }
    );
    // The C and POSIX locales name no region, and an unset LANG names neither.
    for lang in [Some("C"), Some("POSIX"), Some("C.UTF-8"), None] {
      assert_eq!(locale_from_lang(lang).gl, None, "{lang:?}");
    }
    assert_eq!(locale_from_lang(None).hl, "en");
  }

  #[test]
  fn the_search_region_comes_only_from_the_region_setting_never_from_lang() {
    assert_eq!(
      locale_with(Some("en_US.UTF-8"), None),
      Locale {
        hl: "en".into(),
        gl: None
      }
    );
    assert_eq!(
      locale_with(Some("en_US.UTF-8"), Some(" nl ")).gl,
      Some("NL".into())
    );
    assert_eq!(locale_with(None, Some("Netherlands")).gl, None);
  }

  #[tokio::test]
  async fn a_signed_in_search_sends_the_sign_in_with_the_consent_cookie_and_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let (base, server) = serve(vec![("200 OK", "application/json", FIXTURE)]).await;
    let search = signed_in_client(&base, &dir);
    assert_eq!(search.search_songs("song").await.unwrap().len(), 2);
    let head = server.await.unwrap().remove(0).to_ascii_lowercase();
    assert!(
      head.contains("cookie: sapisid=fake-sapisid; socs=cai"),
      "{head}"
    );
    assert!(head.contains("authorization: sapisidhash "), "{head}");
  }

  #[tokio::test]
  async fn a_search_without_a_sign_in_is_signed_out_with_only_the_consent_cookie() {
    let (base, server) = serve(vec![("200 OK", "application/json", FIXTURE)]).await;
    let search = MusicSearch::with_credentials(
      &base,
      Arc::new(CredentialSource::fixed(Snapshot::default())),
    );
    assert_eq!(search.search_songs("song").await.unwrap().len(), 2);
    let head = server.await.unwrap().remove(0).to_ascii_lowercase();
    assert!(head.contains("cookie: socs=cai\r\n"), "{head}");
    assert!(!head.contains("authorization:"), "{head}");
    assert!(!head.contains("sapisid"), "{head}");
  }
}
