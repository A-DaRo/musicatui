//! The platform mixes of the Home screen's Autoplay Mixes pane: the mixes the
//! user's own YouTube Music home page and SoundCloud selections list, read with
//! the user's sign-in.
//!
//! YouTube Music: InnerTube `browse` of `FEmusic_home` with the YouTube cookies,
//! the "Mixed for you" shelf; each mix is a playlist id whose tracks come from the
//! watch-next queue (`next`) of that playlist. The InnerTube calls go through
//! [`super::mix::innertube_post`], the one InnerTube client of this crate.
//!
//! SoundCloud: api-v2 `mixed-selections` with the OAuth token; the "Mixed for You",
//! "Daily Drops" and "Weekly Wave" selections list system playlists, whose tracks
//! come inline or from `system-playlists/<urn>`.
//!
//! The token and the cookie values travel only in request headers. Nothing here
//! logs them, and errors carry only statuses and the endpoint names.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use super::crossfeed::SOUNDCLOUD_API_BASE;
use super::mix::{innertube_post, is_site_page, parse_next};
use super::site::Site;
use crate::core::app::PLATFORM_MIXES_PER_SITE;
use crate::core::mix::MixCandidate;
use crate::infra::credentials::refused;

const CLIENT_VERSION: &str = "1.20261206.14.00";
const HOME_TIMEOUT: Duration = Duration::from_secs(20);
const SHELF_TITLE: &str = "mixed for you";

/// Where a listed mix's tracks come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrackSource {
  /// Tracks the listing already carried.
  Known(Vec<MixCandidate>),
  /// A YouTube Music playlist id (`RDTMAK…`, `RDCLAK…`), read through `next`.
  YouTubePlaylist(String),
  /// A SoundCloud system playlist URN, read through `system-playlists/<urn>`.
  SoundCloudPlaylist(String),
}

/// One mix as a platform lists it, before its tracks are read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedMix {
  pub name: String,
  pub subtitle: String,
  pub tracks: TrackSource,
}

/// The `Cookie` header value of the YouTube and Google cookies in a Netscape cookie file.
/// `None` when the file holds none of them. Values that would break the header are skipped.
pub(crate) fn youtube_cookie_header(netscape: &str) -> Option<String> {
  let mut seen: HashSet<&str> = HashSet::new();
  let mut pairs = Vec::new();
  for line in netscape.lines() {
    let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
    if line.starts_with('#') || line.trim().is_empty() {
      continue;
    }
    let fields: Vec<&str> = line.split('\t').collect();
    if fields.len() < 7 {
      continue;
    }
    let domain = fields[0].trim_start_matches('.');
    let on_google = domain == "youtube.com"
      || domain.ends_with(".youtube.com")
      || domain == "google.com"
      || domain.ends_with(".google.com");
    if !on_google {
      continue;
    }
    let (name, value) = (fields[5], fields[6].trim());
    let usable = !name.is_empty()
      && !value.is_empty()
      && name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
      && value.chars().all(|c| c.is_ascii_graphic() && c != ';');
    if usable && seen.insert(name) {
      pairs.push(format!("{name}={value}"));
    }
  }
  (!pairs.is_empty()).then(|| pairs.join("; "))
}

/// Reads the YouTube cookie header from the cookie file at `path`.
pub(crate) async fn read_youtube_cookie(path: &Path) -> Result<String> {
  let text = tokio::fs::read_to_string(path)
    .await
    .map_err(|_| anyhow!("cannot read the YouTube cookie file"))?;
  youtube_cookie_header(&text).ok_or_else(|| anyhow!("the cookie file has no YouTube sign-in"))
}

/// The `Authorization` value Google's web apps send with a signed-in request: the
/// SAPISID cookie hashed with the origin and a timestamp. `None` without a SAPISID.
pub(crate) fn sapisid_hash(cookie_header: &str, origin: &str, timestamp: u64) -> Option<String> {
  let sapisid = cookie_header.split("; ").find_map(|pair| {
    pair
      .strip_prefix("SAPISID=")
      .or_else(|| pair.strip_prefix("__Secure-3PAPISID="))
  })?;
  let mut hasher = Sha1::new();
  hasher.update(format!("{timestamp} {sapisid} {origin}").as_bytes());
  let digest: String = hasher
    .finalize()
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect();
  Some(format!("SAPISIDHASH {timestamp}_{digest}"))
}

pub(super) fn client_context() -> Value {
  json!({ "client": {
    "clientName": "WEB_REMIX",
    "clientVersion": CLIENT_VERSION,
    "hl": "en",
  } })
}

fn first_text(node: Option<&Value>) -> Option<String> {
  node
    .and_then(|n| n.pointer("/runs/0/text"))
    .and_then(Value::as_str)
    .map(str::to_string)
}

fn joined_text(node: Option<&Value>) -> String {
  node
    .and_then(|n| n.get("runs"))
    .and_then(Value::as_array)
    .map(|runs| {
      runs
        .iter()
        .filter_map(|run| run.get("text").and_then(Value::as_str))
        .collect::<String>()
    })
    .unwrap_or_default()
    .trim()
    .to_string()
}

/// The mixes of the "Mixed for you" shelf of a YouTube Music home page, at most
/// [`PLATFORM_MIXES_PER_SITE`].
pub(crate) fn parse_home_mixes(body: &Value) -> Result<Vec<ListedMix>> {
  let sections = body
    .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
    .and_then(Value::as_array)
    .ok_or_else(|| anyhow!("YouTube Music home answered in an unknown shape"))?;
  let shelves: Vec<&Value> = sections
    .iter()
    .filter_map(|section| section.get("musicCarouselShelfRenderer"))
    .collect();
  let title_of = |shelf: &Value| {
    first_text(shelf.pointer("/header/musicCarouselShelfBasicHeaderRenderer/title"))
      .unwrap_or_default()
  };
  let cards_of = |shelf: &Value| -> Vec<ListedMix> {
    shelf
      .get("contents")
      .and_then(Value::as_array)
      .into_iter()
      .flatten()
      .filter_map(|item| {
        item
          .get("musicTwoRowItemRenderer")
          .or_else(|| item.get("musicResponsiveListItemRenderer"))
      })
      .filter_map(parse_home_card)
      .collect()
  };
  // The shelf named "Mixed for you" when the page has it; otherwise the personal mixes
  // (`RDTMAK…`: Supermix, My Mix 1–N, Discover and Replay mixes) wherever the page puts them,
  // since the shelf's title changes with the account's language and with page experiments.
  let mut mixes: Vec<ListedMix> = shelves
    .iter()
    .find(|shelf| title_of(shelf).trim().eq_ignore_ascii_case(SHELF_TITLE))
    .map(|shelf| cards_of(shelf))
    .unwrap_or_default();
  if mixes.is_empty() {
    mixes = shelves
      .iter()
      .flat_map(|shelf| cards_of(shelf))
      .filter(
        |mix| matches!(&mix.tracks, TrackSource::YouTubePlaylist(id) if id.starts_with("RDTMAK")),
      )
      .collect();
  }
  // No personal mix: the radio mixes of a shelf about mixes ("Song mixes", `RDAMVM…`), and
  // failing that any mix card on the page.
  if mixes.is_empty() {
    mixes = shelves
      .iter()
      .filter(|shelf| title_of(shelf).to_lowercase().contains("mix"))
      .flat_map(|shelf| cards_of(shelf))
      .collect();
  }
  if mixes.is_empty() {
    mixes = shelves.iter().flat_map(|shelf| cards_of(shelf)).collect();
  }
  mixes.truncate(PLATFORM_MIXES_PER_SITE);
  if mixes.is_empty() {
    let titles: Vec<String> = shelves.iter().map(|shelf| title_of(shelf)).collect();
    bail!(
      "no personal mix on the YouTube Music home page (shelves: {})",
      titles.join(", ")
    );
  }
  Ok(mixes)
}

fn parse_home_card(card: &Value) -> Option<ListedMix> {
  let playlist = find_mix_playlist_id(card)?;
  // Two-row cards carry `title`/`subtitle`; list rows carry their text in flex columns.
  let column = |index: usize| {
    card
      .pointer(&format!(
        "/flexColumns/{index}/musicResponsiveListItemFlexColumnRenderer/text"
      ))
      .map(|text| joined_text(Some(text)))
      .filter(|text| !text.is_empty())
  };
  let name = first_text(card.get("title")).or_else(|| column(0))?;
  let subtitle = match card.get("subtitle") {
    Some(subtitle) => joined_text(Some(subtitle)),
    None => column(1).unwrap_or_default(),
  };
  Some(ListedMix {
    name,
    subtitle,
    tracks: TrackSource::YouTubePlaylist(playlist),
  })
}

/// The first mix playlist id (`RD…`) anywhere in a home-page card: its own navigation
/// endpoint, its play button overlay or its menu, whichever the card layout uses.
fn find_mix_playlist_id(node: &Value) -> Option<String> {
  match node {
    Value::Object(map) => {
      if let Some(Value::String(id)) = map.get("playlistId") {
        let valid = id.starts_with("RD")
          && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if valid {
          return Some(id.clone());
        }
      }
      map.values().find_map(find_mix_playlist_id)
    }
    Value::Array(items) => items.iter().find_map(find_mix_playlist_id),
    _ => None,
  }
}

/// Calls InnerTube `browse` for the YouTube Music home page with the cookie header.
pub(crate) async fn fetch_youtube_home(cookie: &str) -> Result<Vec<ListedMix>> {
  let body = json!({ "context": client_context(), "browseId": "FEmusic_home" });
  let value = innertube_post(
    "/youtubei/v1/browse?prettyPrint=false",
    &body,
    Some(cookie),
    HOME_TIMEOUT,
  )
  .await?;
  parse_home_mixes(&value)
}

/// The playlists of the signed-in YouTube Music library, as `(list id, title)` pairs in page order.
pub(crate) async fn fetch_youtube_library_playlists(cookie: &str) -> Result<Vec<(String, String)>> {
  let body = json!({ "context": client_context(), "browseId": "FEmusic_liked_playlists" });
  let value = innertube_post(
    "/youtubei/v1/browse?prettyPrint=false",
    &body,
    Some(cookie),
    HOME_TIMEOUT,
  )
  .await?;
  Ok(parse_library_playlists(&value))
}

/// The playlist cards of a library page. A card's browse id is `VL` and the list id; any card
/// without one is left out, and each list id is listed once.
pub(crate) fn parse_library_playlists(body: &Value) -> Vec<(String, String)> {
  let mut found = Vec::new();
  collect_library_cards(body, &mut found);
  found
}

/// The card renderers a library page lists its playlists in: the grid's two-row cards and the
/// list's responsive rows.
const LIBRARY_CARD_RENDERERS: [&str; 2] =
  ["musicTwoRowItemRenderer", "musicResponsiveListItemRenderer"];

fn collect_library_cards(node: &Value, found: &mut Vec<(String, String)>) {
  match node {
    Value::Object(map) => {
      for (key, value) in map {
        if LIBRARY_CARD_RENDERERS.contains(&key.as_str()) {
          if let Some((id, title)) = library_card(value) {
            if !found.iter().any(|(known, _)| *known == id) {
              found.push((id, title));
            }
          }
        } else {
          collect_library_cards(value, found);
        }
      }
    }
    Value::Array(items) => {
      for item in items {
        collect_library_cards(item, found);
      }
    }
    _ => {}
  }
}

/// A card's playlist: the first `VL` browse id anywhere inside it, and its title.
fn library_card(card: &Value) -> Option<(String, String)> {
  let id = find_library_browse_id(card)?;
  let title = first_text(card.get("title")).or_else(|| {
    first_text(card.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text"))
  })?;
  Some((id, title))
}

/// The list id of the first `VL…` browse id under `node`, without its `VL` prefix.
fn find_library_browse_id(node: &Value) -> Option<String> {
  match node {
    Value::Object(map) => {
      if let Some(Value::String(browse_id)) = map.get("browseId") {
        if let Some(id) = browse_id.strip_prefix("VL").filter(|id| !id.is_empty()) {
          return Some(id.to_string());
        }
      }
      map.values().find_map(find_library_browse_id)
    }
    Value::Array(items) => items.iter().find_map(find_library_browse_id),
    _ => None,
  }
}

/// The tracks of a YouTube Music mix playlist, from the watch-next queue of that playlist.
pub(crate) async fn fetch_youtube_mix_tracks(
  cookie: &str,
  playlist_id: &str,
) -> Result<Vec<MixCandidate>> {
  let body = json!({ "context": client_context(), "playlistId": playlist_id });
  let value = innertube_post(
    "/youtubei/v1/next?prettyPrint=false",
    &body,
    Some(cookie),
    HOME_TIMEOUT,
  )
  .await?;
  let tracks = parse_next(&value, "");
  if tracks.is_empty() {
    bail!("the mix has no tracks");
  }
  Ok(tracks)
}

/// Whether a SoundCloud system playlist is a chart (the same for every listener).
fn is_chart_urn(urn: &str) -> bool {
  let rest = urn.trim_start_matches("soundcloud:system-playlists:");
  rest.starts_with("top-") || rest.starts_with("charts") || rest.contains(":charts")
}

/// Whether a SoundCloud selection title is one of the mix selections.
fn is_mix_selection(title: &str) -> bool {
  let title = title.to_lowercase();
  ["mixed for you", "daily drops", "weekly wave"]
    .iter()
    .any(|name| title.contains(name))
}

/// One SoundCloud track as a mix candidate: its public page address, title, artist and
/// duration (milliseconds). A track without a page address is skipped.
pub(crate) fn parse_soundcloud_track(track: &Value) -> Option<MixCandidate> {
  let page = track.get("permalink_url")?.as_str()?;
  if !is_site_page(page) {
    return None;
  }
  Some(MixCandidate {
    uri: Site::SoundCloud.page_uri(page).ok()?,
    title: track.get("title")?.as_str()?.to_string(),
    artist: track
      .pointer("/user/username")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_string(),
    duration_ms: track.get("duration").and_then(Value::as_u64),
  })
}

/// The system playlists of the mix selections of a SoundCloud `mixed-selections` reply.
pub(crate) fn parse_soundcloud_mixes(body: &Value) -> Result<Vec<ListedMix>> {
  let selections = body
    .get("collection")
    .and_then(Value::as_array)
    .ok_or_else(|| anyhow!("SoundCloud mixed selections answered in an unknown shape"))?;
  let mut mixes = Vec::new();
  // The named mix selections first, then every other selection: a system playlist is a
  // personal mix whatever its selection is called ("Made for <name>", "Mixed for You", …).
  let mut ordered: Vec<&Value> = selections
    .iter()
    .filter(|selection| {
      selection
        .get("title")
        .and_then(Value::as_str)
        .is_some_and(is_mix_selection)
    })
    .collect();
  ordered.extend(selections.iter().filter(|selection| {
    !selection
      .get("title")
      .and_then(Value::as_str)
      .is_some_and(is_mix_selection)
  }));
  for selection in ordered {
    let items = selection
      .pointer("/items/collection")
      .and_then(Value::as_array)
      .into_iter()
      .flatten();
    for item in items {
      let Some(urn) = item
        .get("urn")
        .and_then(Value::as_str)
        // Charts are system playlists too, but the same for everyone: not a personal mix.
        .filter(|urn| urn.starts_with("soundcloud:system-playlists:") && !is_chart_urn(urn))
      else {
        continue;
      };
      let Some(name) = item.get("title").and_then(Value::as_str) else {
        continue;
      };
      let subtitle = item
        .get("description")
        .and_then(Value::as_str)
        .and_then(|text| text.lines().next())
        .unwrap_or_default()
        .trim()
        .to_string();
      let inline: Vec<MixCandidate> = item
        .get("tracks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(parse_soundcloud_track)
        .collect();
      let tracks = if inline.is_empty() {
        TrackSource::SoundCloudPlaylist(urn.to_string())
      } else {
        TrackSource::Known(inline)
      };
      mixes.push(ListedMix {
        name: name.to_string(),
        subtitle,
        tracks,
      });
      if mixes.len() >= PLATFORM_MIXES_PER_SITE {
        return Ok(mixes);
      }
    }
  }
  if mixes.is_empty() {
    let titles: Vec<&str> = selections
      .iter()
      .filter_map(|selection| selection.get("title").and_then(Value::as_str))
      .collect();
    bail!(
      "no personal mix on SoundCloud (selections: {})",
      titles.join(", ")
    );
  }
  Ok(mixes)
}

/// A GET to the SoundCloud API with the OAuth token in the `Authorization` header.
pub(super) async fn soundcloud_get(url: reqwest::Url, token: &str) -> Result<Value> {
  let client = reqwest::Client::builder()
    .user_agent("spotatui")
    .timeout(HOME_TIMEOUT)
    .build()?;
  let response = client
    .get(url.clone())
    .header("Authorization", format!("OAuth {token}"))
    .send()
    .await?;
  let status = response.status();
  if !status.is_success() {
    return Err(refused(
      status,
      format!("SoundCloud {} answered HTTP {status}", url.path()),
    ));
  }
  Ok(response.json().await?)
}

fn soundcloud_url(segments: &[&str]) -> Result<reqwest::Url> {
  let mut url = reqwest::Url::parse(SOUNDCLOUD_API_BASE)?;
  url
    .path_segments_mut()
    .map_err(|_| anyhow!("SoundCloud API address"))?
    .extend(segments);
  Ok(url)
}

/// The mixes of SoundCloud's mixed selections.
pub(crate) async fn fetch_soundcloud_home(token: &str) -> Result<Vec<ListedMix>> {
  let url = soundcloud_url(&["mixed-selections"])?;
  parse_soundcloud_mixes(&soundcloud_get(url, token).await?)
}

/// The tracks of a SoundCloud system playlist.
pub(crate) async fn fetch_soundcloud_playlist_tracks(
  token: &str,
  urn: &str,
) -> Result<Vec<MixCandidate>> {
  let url = soundcloud_url(&["system-playlists", urn])?;
  let value = soundcloud_get(url, token).await?;
  let tracks: Vec<MixCandidate> = value
    .get("tracks")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(parse_soundcloud_track)
    .collect();
  if tracks.is_empty() {
    bail!("the mix has no tracks");
  }
  Ok(tracks)
}

#[cfg(test)]
mod tests {
  use super::*;

  const NETSCAPE: &str = "# Netscape HTTP Cookie File\n\
    .youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tsapi-value\n\
    #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tlogin-value\n\
    .google.com\tTRUE\t/\tTRUE\t0\t__Secure-3PSID\tsid-value\n\
    .bandcamp.com\tTRUE\t/\tTRUE\t0\tidentity\tnot-for-youtube\n\
    .youtube.com\tTRUE\t/\tTRUE\t0\tBAD\tbad;evil\n";

  #[test]
  fn the_cookie_header_takes_only_google_domains_and_keeps_each_name_once() {
    let header = youtube_cookie_header(NETSCAPE).unwrap();
    assert_eq!(
      header,
      "SAPISID=sapi-value; LOGIN_INFO=login-value; __Secure-3PSID=sid-value"
    );
    assert_eq!(youtube_cookie_header("# only a comment\n"), None);
  }

  #[test]
  fn the_sapisid_hash_is_the_sha1_of_timestamp_sapisid_and_origin() {
    let header = "SAPISID=abc";
    let value = sapisid_hash(header, "https://music.youtube.com", 1000).unwrap();
    let mut hasher = Sha1::new();
    hasher.update(b"1000 abc https://music.youtube.com");
    let hex: String = hasher
      .finalize()
      .iter()
      .map(|b| format!("{b:02x}"))
      .collect();
    assert_eq!(value, format!("SAPISIDHASH 1000_{hex}"));
    assert_eq!(sapisid_hash("LOGIN_INFO=x", "o", 1), None);
  }

  #[test]
  fn library_cards_give_their_list_id_and_title_once_each() {
    let body = json!({"contents": [{"musicTwoRowItemRenderer": {
        "title": {"runs": [{"text": "Road Trip"}]},
        "navigationEndpoint": {"browseEndpoint": {"browseId": "VLPL123"}}}},
      {"musicTwoRowItemRenderer": {
        "title": {"runs": [{"text": "Road Trip"}]},
        "navigationEndpoint": {"browseEndpoint": {"browseId": "VLPL123"}}}},
      {"musicTwoRowItemRenderer": {
        "title": {"runs": [{"text": "An album"}]},
        "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_xyz"}}}}
    ]});
    assert_eq!(
      parse_library_playlists(&body),
      vec![("PL123".to_string(), "Road Trip".to_string())]
    );
    assert!(parse_library_playlists(&json!({})).is_empty());
  }

  #[test]
  fn library_cards_are_found_inside_a_grid_or_a_list_at_any_depth() {
    let body = json!({"contents": {"singleColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {
    "content": {"sectionListRenderer": {"contents": [{"gridRenderer": {"items": [
      {"musicTwoRowItemRenderer": {
        "title": {"runs": [{"text": "Grid list"}]},
        "thumbnailRenderer": {},
        "menu": {"items": [{"menuNavigationItemRenderer": {
          "navigationEndpoint": {"browseEndpoint": {"browseId": "VLPLgrid"}}}}]}}}
    ]}}, {"musicShelfRenderer": {"contents": [
      {"musicResponsiveListItemRenderer": {
        "flexColumns": [{"musicResponsiveListItemFlexColumnRenderer": {
          "text": {"runs": [{"text": "Listed"}]}}}],
        "navigationEndpoint": {"browseEndpoint": {"browseId": "VLLM"}}}}
    ]}}]}}}}]}}});
    assert_eq!(
      parse_library_playlists(&body),
      vec![
        ("PLgrid".to_string(), "Grid list".to_string()),
        ("LM".to_string(), "Listed".to_string()),
      ]
    );
  }

  fn text(value: &str) -> Value {
    json!({ "runs": [{ "text": value }] })
  }

  fn home_body() -> Value {
    json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
      { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
        { "musicCarouselShelfRenderer": {
          "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": text("Quick picks") } },
          "contents": [ { "musicTwoRowItemRenderer": {
            "title": text("Not a mix"),
            "navigationEndpoint": { "watchEndpoint": { "playlistId": "PLnotamix" } }
          } } ]
        } },
        { "musicCarouselShelfRenderer": {
          "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": text("Mixed for you") } },
          "contents": [
            { "musicTwoRowItemRenderer": {
              "title": text("Supermix"),
              "subtitle": { "runs": [{ "text": "Artist A" }, { "text": " • " }, { "text": "Artist B" }] },
              "navigationEndpoint": { "watchPlaylistEndpoint": { "playlistId": "RDTMAK5uy_abc" } }
            } },
            { "musicTwoRowItemRenderer": {
              "title": text("My Mix 1"),
              "subtitle": text("Band C"),
              "navigationEndpoint": { "watchPlaylistEndpoint": { "playlistId": "RDCLAK5uy_xyz" } }
            } },
            { "musicTwoRowItemRenderer": {
              "title": text("Broken"),
              "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_x" } }
            } }
          ]
        } }
      ] } } } }
    ] } } })
  }

  #[test]
  fn the_mixed_for_you_shelf_gives_its_playlist_mixes_with_their_subtitles() {
    let mixes = parse_home_mixes(&home_body()).unwrap();
    assert_eq!(mixes.len(), 2);
    assert_eq!(mixes[0].name, "Supermix");
    assert_eq!(mixes[0].subtitle, "Artist A • Artist B");
    assert_eq!(
      mixes[0].tracks,
      TrackSource::YouTubePlaylist("RDTMAK5uy_abc".into())
    );
    assert_eq!(mixes[1].subtitle, "Band C");
  }

  #[test]
  fn without_personal_mixes_the_song_mixes_shelf_is_used() {
    let body = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
      { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
        { "musicCarouselShelfRenderer": {
          "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": text("New releases") } },
          "contents": [ { "musicTwoRowItemRenderer": {
            "title": text("Fresh album"),
            "navigationEndpoint": { "watchPlaylistEndpoint": { "playlistId": "RDCLAK5uy_new" } }
          } } ]
        } },
        { "musicCarouselShelfRenderer": {
          "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": text("Song mixes") } },
          "contents": [ { "musicTwoRowItemRenderer": {
            "title": text("Roygbiv Mix"),
            "navigationEndpoint": { "watchEndpoint": { "videoId": "abc", "playlistId": "RDAMVMabc" } }
          } } ]
        } }
      ] } } } }
    ] } } });
    let mixes = parse_home_mixes(&body).unwrap();
    assert_eq!(mixes.len(), 1);
    assert_eq!(mixes[0].name, "Roygbiv Mix");
    assert_eq!(
      mixes[0].tracks,
      TrackSource::YouTubePlaylist("RDAMVMabc".into())
    );
  }

  #[test]
  fn list_row_cards_give_their_mix_from_the_play_button() {
    let body = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
      { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
        { "musicCarouselShelfRenderer": {
          "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": text("Song mixes") } },
          "contents": [ { "musicResponsiveListItemRenderer": {
            "flexColumns": [
              { "musicResponsiveListItemFlexColumnRenderer": { "text": text("Airglow Fires Mix") } },
              { "musicResponsiveListItemFlexColumnRenderer": { "text": text("Lone, Bicep") } }
            ],
            "overlay": { "musicItemThumbnailOverlayRenderer": { "content": {
              "musicPlayButtonRenderer": { "playNavigationEndpoint": {
                "watchEndpoint": { "videoId": "v1", "playlistId": "RDAMVMv1" }
              } }
            } } }
          } } ]
        } }
      ] } } } }
    ] } } });
    let mixes = parse_home_mixes(&body).unwrap();
    assert_eq!(mixes.len(), 1);
    assert_eq!(mixes[0].name, "Airglow Fires Mix");
    assert_eq!(mixes[0].subtitle, "Lone, Bicep");
    assert_eq!(
      mixes[0].tracks,
      TrackSource::YouTubePlaylist("RDAMVMv1".into())
    );
  }

  #[test]
  fn a_home_page_without_the_shelf_is_an_error_naming_it() {
    let body = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
      { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [] } } } }
    ] } } });
    let error = parse_home_mixes(&body).unwrap_err();
    assert!(error.to_string().contains("personal mix"));
    assert!(parse_home_mixes(&json!({})).is_err());
  }

  #[test]
  fn soundcloud_mix_selections_give_their_system_playlists() {
    let body = json!({ "collection": [
      { "title": "Trending", "items": { "collection": [
        { "urn": "soundcloud:system-playlists:top-500", "title": "Top", "tracks": [] }
      ] } },
      { "title": "Mixed for You", "items": { "collection": [
        { "urn": "soundcloud:system-playlists:track-mix-1", "title": "Daily Drops",
          "description": "Tracks you might like\nmore text",
          "tracks": [
            { "title": "Song", "permalink_url": "https://soundcloud.com/art/song",
              "user": { "username": "Art" }, "duration": 201000 },
            { "id": 99 }
          ] },
        { "urn": "soundcloud:system-playlists:weekly-wave", "title": "Weekly Wave",
          "tracks": [ { "id": 1 } ] }
      ] } }
    ] });
    let mixes = parse_soundcloud_mixes(&body).unwrap();
    assert_eq!(mixes.len(), 2);
    assert_eq!(mixes[0].name, "Daily Drops");
    assert_eq!(mixes[0].subtitle, "Tracks you might like");
    match &mixes[0].tracks {
      TrackSource::Known(tracks) => {
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].artist, "Art");
        assert_eq!(tracks[0].duration_ms, Some(201_000));
        assert!(tracks[0].uri.starts_with("soundcloud:"));
      }
      other => panic!("expected inline tracks, got {other:?}"),
    }
    assert_eq!(
      mixes[1].tracks,
      TrackSource::SoundCloudPlaylist("soundcloud:system-playlists:weekly-wave".into())
    );
  }

  #[test]
  fn soundcloud_without_a_mix_selection_is_an_error() {
    let body = json!({ "collection": [ { "title": "Trending", "items": { "collection": [] } } ] });
    assert!(parse_soundcloud_mixes(&body).is_err());
    assert!(parse_soundcloud_mixes(&json!({})).is_err());
  }
}
