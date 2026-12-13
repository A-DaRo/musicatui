//! Track search for SoundCloud and Bandcamp.
//!
//! SoundCloud is searched through yt-dlp's flat search (`scsearch`), which
//! returns one JSON document with an `entries` array. Bandcamp has no yt-dlp
//! search that is fast enough, so it is searched over HTTP: the site's own
//! autocomplete endpoint first, then a scrape of the search page if that
//! endpoint fails.
//!
//! Bandcamp requests are logged out by design. Each request builds a fresh
//! HTTP client, so no cookie survives from one call to the next. The client is
//! built without any cookie store, and no environment credential reaches it.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::site::Site;
use super::{YouTubeSource, SEARCH_LIMIT};
use crate::core::plugin_api::TrackInfo;

const BANDCAMP_BASE_URL: &str = "https://bandcamp.com";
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
      image_url: None,
      release_date: None,
    })
  }
}

impl YouTubeSource {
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

/// Client for Bandcamp's search. Holds only the base URL, so every request
/// builds its own cookie-less client.
pub struct BandcampSearch {
  base_url: String,
}

impl BandcampSearch {
  pub fn new(base_url: &str) -> Self {
    BandcampSearch {
      base_url: base_url.trim_end_matches('/').to_string(),
    }
  }

  /// The live site.
  pub fn live() -> Self {
    Self::new(BANDCAMP_BASE_URL)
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

  /// A fresh client with no cookie store (reqwest's default) and no proxy from the environment.
  fn client(&self) -> Result<reqwest::Client> {
    Ok(
      reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()?,
    )
  }

  async fn autocomplete(&self, query: &str) -> Result<Vec<SiteHit>> {
    let body = json!({
      "search_text": query,
      "search_filter": "t",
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
      bail!("Bandcamp autocomplete returned {}", response.status());
    }
    let value: Value = response.json().await?;
    Ok(parse_autocomplete(&value))
  }

  async fn scrape(&self, query: &str) -> Result<Vec<SiteHit>> {
    let response = self
      .client()?
      .get(format!("{}/search", self.base_url))
      .query(&[("q", query), ("item_type", "t")])
      .send()
      .await?;
    if !response.status().is_success() {
      return Err(anyhow!(
        "Bandcamp search page returned {}",
        response.status()
      ));
    }
    Ok(parse_search_html(&response.text().await?))
  }
}

/// Track rows of an autocomplete response (`auto.results`, type `t`).
pub fn parse_autocomplete(value: &Value) -> Vec<SiteHit> {
  value
    .pointer("/auto/results")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter(|row| row.get("type").and_then(Value::as_str) == Some("t"))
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
    });
  }
  hits
}

fn html_unescape(text: &str) -> String {
  text.replace("&amp;", "&")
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
      creds: SiteCredentials::from_values(None, Some("tok-123".into())),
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
}
