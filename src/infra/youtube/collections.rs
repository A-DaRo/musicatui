//! Track listings of the albums and playlists the combined search finds.
//!
//! A YouTube Music playlist or album is listed by yt-dlp's flat playlist extraction, the
//! same tool that plays it. A Bandcamp album is read from its page: the page carries its
//! track list as JSON in the `data-tralbum` attribute, and each track's page is a Bandcamp
//! track URI that playback already accepts. SoundCloud has no collection search, so no
//! SoundCloud collection reaches this module.

use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::Value;

use super::crossfeed::SOUNDCLOUD_API_BASE;
use super::platform_mix::{self, soundcloud_get};
use super::site::Site;
use super::site_search::{BandcampSearch, SiteHit};
use super::types::YtVideo;
use super::YouTubeSource;
use crate::core::app::{CollectionListing, SearchCollection, SearchSite};
use crate::core::plugin_api::TrackInfo;
use crate::infra::credentials::Service;

/// The page a YouTube Music playlist is listed from. The list id follows it.
const YOUTUBE_MUSIC_PLAYLIST_URL: &str = "https://music.youtube.com/playlist?list=";
/// The prefix of a YouTube Music album page (its browse id). The page names the album's list.
const YOUTUBE_MUSIC_ALBUM_PREFIX: &str = "https://music.youtube.com/browse/MPREb_";
/// A long playlist takes yt-dlp a while; the caller's own timeout bounds the whole listing.
const LIST_TIMEOUT: Duration = Duration::from_secs(45);

impl YouTubeSource {
  /// The title and the tracks of one album, playlist or set, as its page lists them. The title
  /// is empty when the page gives none.
  pub async fn collection_listing(
    &self,
    collection: &SearchCollection,
  ) -> Result<CollectionListing> {
    match collection.site {
      SearchSite::YouTubeMusic => {
        let url = self.youtube_music_list_url(&collection.url).await?;
        let list_id = url
          .strip_prefix(YOUTUBE_MUSIC_PLAYLIST_URL)
          .filter(|id| is_plain_list_id(id))
          .ok_or_else(|| anyhow!("Not a YouTube Music playlist: {}", collection.url))?;
        let url = format!("{YOUTUBE_MUSIC_PLAYLIST_URL}{list_id}");
        let stdout = self
          .run(
            Site::YouTube,
            &["--flat-playlist", "-J", "--no-warnings", &url],
            LIST_TIMEOUT,
          )
          .await?;
        Ok(CollectionListing {
          title: parse_playlist_title(&stdout).unwrap_or_default(),
          tracks: parse_playlist_listing(&stdout)?,
        })
      }
      SearchSite::Bandcamp => {
        let page = BandcampSearch::new("https://bandcamp.com")
          .fetch_page(&collection.url)
          .await?;
        Ok(CollectionListing {
          title: bandcamp_album_title(&page).unwrap_or_default(),
          tracks: parse_bandcamp_album(&page, &collection.url)?,
        })
      }
      SearchSite::SoundCloud if is_soundcloud_likes_url(&collection.url) => {
        self.soundcloud_likes_listing(&collection.url).await
      }
      SearchSite::SoundCloud => self.soundcloud_set_listing(&collection.url).await,
    }
  }

  /// The playlist a YouTube Music album page lists its tracks from. Any other address is listed
  /// as it is. The album page is read without a sign-in.
  async fn youtube_music_list_url(&self, url: &str) -> Result<String> {
    if !url.starts_with(YOUTUBE_MUSIC_ALBUM_PREFIX) {
      return Ok(url.to_string());
    }
    let client = reqwest::Client::builder()
      .user_agent("musicatui")
      .timeout(LIST_TIMEOUT)
      .build()?;
    let page = client
      .get(url)
      .send()
      .await?
      .error_for_status()?
      .text()
      .await?;
    album_playlist_url(&page).ok_or_else(|| anyhow!("YouTube Music album page names no playlist"))
  }

  /// The playlists of the signed-in YouTube Music library. Each is a playlist page address.
  pub async fn youtube_library_playlists(&self) -> Result<Vec<SearchCollection>> {
    let cards = self
      .with_sign_in(Service::YouTube, |snapshot| async move {
        let path = snapshot
          .youtube_cookies
          .ok_or_else(|| anyhow!("no YouTube sign-in"))?;
        let cookie = platform_mix::read_youtube_cookie(&path).await?;
        platform_mix::fetch_youtube_library_playlists(&cookie).await
      })
      .await?;
    Ok(
      cards
        .into_iter()
        .filter(|(id, _)| is_plain_list_id(id))
        .map(|(id, title)| SearchCollection {
          site: SearchSite::YouTubeMusic,
          title,
          artist: String::new(),
          track_count: None,
          url: format!("{YOUTUBE_MUSIC_PLAYLIST_URL}{id}"),
        })
        .collect(),
    )
  }

  /// The signed-in SoundCloud account's own playlists.
  pub async fn soundcloud_own_playlists(&self) -> Result<Vec<SearchCollection>> {
    self
      .with_sign_in(Service::SoundCloud, |snapshot| async move {
        let token = snapshot
          .soundcloud_token
          .ok_or_else(|| anyhow!("no SoundCloud sign-in"))?;
        own_playlists_request(token.expose()).await
      })
      .await
  }

  /// The SoundCloud sets (playlists and albums) the search finds. Without a SoundCloud sign-in,
  /// or when the API refuses the token, there are no sets: the reason goes to the log only.
  pub async fn soundcloud_set_collections(&self, query: &str) -> Result<Vec<SearchCollection>> {
    if !self.soundcloud_signed_in() {
      return Ok(Vec::new());
    }
    let query = query.to_string();
    let answer = self
      .with_sign_in(Service::SoundCloud, move |snapshot| {
        let query = query.clone();
        async move {
          let token = snapshot
            .soundcloud_token
            .ok_or_else(|| anyhow!("no SoundCloud sign-in"))?;
          sets_search(token.expose(), &query).await
        }
      })
      .await;
    match answer {
      Ok(sets) => Ok(sets),
      Err(error) => {
        log::info!("SoundCloud sets skipped: {error:#}");
        Ok(Vec::new())
      }
    }
  }

  /// The title and tracks of one SoundCloud set, resolved from its page address.
  async fn soundcloud_set_listing(&self, page: &str) -> Result<CollectionListing> {
    let page = Site::SoundCloud.watch_url(page)?;
    self
      .with_sign_in(Service::SoundCloud, move |snapshot| {
        let page = page.clone();
        async move {
          let token = snapshot
            .soundcloud_token
            .ok_or_else(|| anyhow!("no SoundCloud sign-in"))?;
          set_tracks_request(token.expose(), &page).await
        }
      })
      .await
  }

  /// The tracks a SoundCloud user has liked, from the profile address of `likes_url`.
  async fn soundcloud_likes_listing(&self, likes_url: &str) -> Result<CollectionListing> {
    let profile = likes_profile_url(likes_url)?;
    self
      .with_sign_in(Service::SoundCloud, move |snapshot| {
        let profile = profile.clone();
        async move {
          let token = snapshot
            .soundcloud_token
            .ok_or_else(|| anyhow!("no SoundCloud sign-in"))?;
          likes_request(token.expose(), &profile).await
        }
      })
      .await
  }
}

/// Whether a SoundCloud address is a user's likes page (`soundcloud.com/<user>/likes`).
pub fn is_soundcloud_likes_url(url: &str) -> bool {
  likes_profile_url(url).is_ok()
}

/// The profile address of a user's likes page: `https://soundcloud.com/<user>`.
fn likes_profile_url(url: &str) -> Result<String> {
  let parsed = url::Url::parse(url).map_err(|_| anyhow!("Not a SoundCloud likes page"))?;
  let segments: Vec<&str> = parsed
    .path_segments()
    .map(|segments| segments.filter(|s| !s.is_empty()).collect())
    .unwrap_or_default();
  match segments.as_slice() {
    [user, "likes"] => Ok(format!("https://soundcloud.com/{user}")),
    _ => Err(anyhow!("Not a SoundCloud likes page")),
  }
}

/// The user's likes: the profile is resolved for its id, then its liked tracks are read.
async fn likes_request(token: &str, profile: &str) -> Result<CollectionListing> {
  let user = resolve_request(token, profile).await?;
  let id = user
    .get("id")
    .and_then(Value::as_u64)
    .ok_or_else(|| anyhow!("SoundCloud profile answered in an unknown shape"))?;
  let name = user
    .get("username")
    .and_then(Value::as_str)
    .unwrap_or_default()
    .trim()
    .to_string();
  let mut url = reqwest::Url::parse(&format!("{SOUNDCLOUD_API_BASE}/users/{id}/track_likes"))?;
  url.query_pairs_mut().append_pair("limit", "200");
  let body = soundcloud_get(url, token).await?;
  Ok(CollectionListing {
    title: if name.is_empty() {
      String::new()
    } else {
      format!("{name} likes")
    },
    tracks: parse_soundcloud_likes(&body),
  })
}

/// One `resolve` request, answering the JSON of the address's resource.
async fn resolve_request(token: &str, page: &str) -> Result<Value> {
  let mut url = reqwest::Url::parse(&format!("{SOUNDCLOUD_API_BASE}/resolve"))?;
  url.query_pairs_mut().append_pair("url", page);
  soundcloud_get(url, token).await
}

/// The signed-in account's own playlists, read as sets.
async fn own_playlists_request(token: &str) -> Result<Vec<SearchCollection>> {
  let url = reqwest::Url::parse(&format!("{SOUNDCLOUD_API_BASE}/me/playlists"))?;
  let body = soundcloud_get(url, token).await?;
  Ok(parse_soundcloud_sets(&body))
}

/// The tracks of a SoundCloud likes answer: each like wraps its track.
pub fn parse_soundcloud_likes(body: &Value) -> Vec<TrackInfo> {
  body
    .get("collection")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(|like| like.get("track").and_then(soundcloud_track))
    .collect()
}

/// The title of a `--flat-playlist -J` listing, when it has one.
pub fn parse_playlist_title(stdout: &str) -> Option<String> {
  let document: Value = serde_json::from_str(stdout).ok()?;
  let title = document.get("title")?.as_str()?.trim();
  (!title.is_empty()).then(|| title.to_string())
}

/// The playlist an album page names: the first `OLAK5uy` list id on it (an album's own
/// playlist), or failing that, the first playlist link. `None` when the page links none.
pub fn album_playlist_url(page: &str) -> Option<String> {
  let links: Vec<String> = page
    .split(YOUTUBE_MUSIC_PLAYLIST_URL)
    .skip(1)
    .filter_map(|rest| {
      let id: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
      is_plain_list_id(&id).then_some(id)
    })
    .collect();
  let id = links
    .iter()
    .find(|id| id.starts_with("OLAK5uy_"))
    .or(links.first())?;
  Some(format!("{YOUTUBE_MUSIC_PLAYLIST_URL}{id}"))
}

/// One `search/playlists` request with the OAuth token, read as sets.
async fn sets_search(token: &str, query: &str) -> Result<Vec<SearchCollection>> {
  let mut url = reqwest::Url::parse(&format!("{SOUNDCLOUD_API_BASE}/search/playlists"))?;
  url
    .query_pairs_mut()
    .append_pair("q", query)
    .append_pair("limit", &super::SEARCH_LIMIT.to_string());
  let body = soundcloud_get(url, token).await?;
  Ok(parse_soundcloud_sets(&body))
}

/// One `resolve` request for a set's page, read as its title and tracks.
async fn set_tracks_request(token: &str, page: &str) -> Result<CollectionListing> {
  let body = resolve_request(token, page).await?;
  Ok(CollectionListing {
    title: body
      .get("title")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .trim()
      .to_string(),
    tracks: parse_soundcloud_set_tracks(&body),
  })
}

/// The sets of a SoundCloud `search/playlists` answer, or the playlists of `me/playlists`
/// (a bare array or a `collection` wrapper). A set without a page address or a title is left out.
pub fn parse_soundcloud_sets(body: &Value) -> Vec<SearchCollection> {
  body
    .as_array()
    .or_else(|| body.get("collection").and_then(Value::as_array))
    .into_iter()
    .flatten()
    .filter_map(|item| {
      let url = Site::SoundCloud
        .watch_url(item.get("permalink_url")?.as_str()?)
        .ok()?;
      let title = item.get("title")?.as_str()?.trim().to_string();
      if title.is_empty() {
        return None;
      }
      Some(SearchCollection {
        site: SearchSite::SoundCloud,
        title,
        artist: item
          .pointer("/user/username")
          .and_then(Value::as_str)
          .unwrap_or_default()
          .trim()
          .to_string(),
        track_count: item
          .get("track_count")
          .and_then(Value::as_u64)
          .map(|count| count as usize),
        url,
      })
    })
    .collect()
}

/// The tracks of a SoundCloud set's resolved page. A track without a page address or a
/// title is left out; an empty set lists nothing.
pub fn parse_soundcloud_set_tracks(body: &Value) -> Vec<TrackInfo> {
  body
    .get("tracks")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(soundcloud_track)
    .collect()
}

/// One SoundCloud track object as a track row. A track without a page address or a title is
/// left out.
fn soundcloud_track(track: &Value) -> Option<TrackInfo> {
  let page_url = Site::SoundCloud
    .watch_url(track.get("permalink_url")?.as_str()?)
    .ok()?;
  let title = track.get("title")?.as_str()?.trim().to_string();
  if title.is_empty() {
    return None;
  }
  SiteHit {
    site: Site::SoundCloud,
    page_url,
    title,
    artist: track
      .pointer("/user/username")
      .and_then(Value::as_str)
      .unwrap_or_default()
      .trim()
      .to_string(),
    album: "SoundCloud".to_string(),
    duration_ms: track.get("duration").and_then(Value::as_u64).unwrap_or(0),
    image_url: track
      .get("artwork_url")
      .and_then(Value::as_str)
      .map(str::to_string),
    id: track.get("id").and_then(|id| match id {
      Value::String(s) => Some(s.clone()),
      Value::Number(n) => Some(n.to_string()),
      _ => None,
    }),
  }
  .track_info()
  .ok()
}

impl YouTubeSource {
  /// The albums and playlists of YouTube Music's search. Each is its own request; the search
  /// fails only when both fail, and a half answer still lists the half that came back.
  pub async fn search_music_collections(&self, query: &str) -> Result<Vec<SearchCollection>> {
    let (albums, playlists) = (
      self.music.search_albums(query).await,
      self.music.search_playlists(query).await,
    );
    match (albums, playlists) {
      (Err(error), Err(_)) => Err(error),
      (albums, playlists) => {
        let rows = albums
          .unwrap_or_else(|error| {
            log::info!("YouTube Music album search failed: {error:#}");
            Vec::new()
          })
          .into_iter()
          .chain(playlists.unwrap_or_else(|error| {
            log::info!("YouTube Music playlist search failed: {error:#}");
            Vec::new()
          }))
          .map(|row| SearchCollection {
            site: SearchSite::YouTubeMusic,
            title: row.title,
            artist: row.artist,
            track_count: row.track_count,
            url: format!("{YOUTUBE_MUSIC_PLAYLIST_URL}{}", row.playlist_id),
          })
          .collect();
        Ok(rows)
      }
    }
  }

  /// The albums and playlists of Bandcamp's album search, with no track count.
  pub async fn bandcamp_album_collections(&self, query: &str) -> Result<Vec<SearchCollection>> {
    Ok(
      self
        .search_bandcamp_albums(query)
        .await?
        .into_iter()
        .map(|hit| SearchCollection {
          site: SearchSite::Bandcamp,
          title: hit.title,
          artist: hit.artist,
          track_count: None,
          url: hit.page_url,
        })
        .collect(),
    )
  }
}

/// A playlist id as it appears in a URL: letters, digits, `-` and `_` only.
fn is_plain_list_id(id: &str) -> bool {
  !id.is_empty()
    && id
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The tracks of a `--flat-playlist -J` listing. Entries without a valid video id are
/// dropped; an empty playlist lists nothing.
pub fn parse_playlist_listing(stdout: &str) -> Result<Vec<TrackInfo>> {
  let document: Value = serde_json::from_str(stdout)
    .map_err(|_| anyhow!("YouTube Music playlist answered in an unknown shape"))?;
  let entries = document
    .get("entries")
    .and_then(Value::as_array)
    .ok_or_else(|| anyhow!("YouTube Music playlist answered in an unknown shape"))?;
  Ok(
    entries
      .iter()
      .filter_map(|entry| serde_json::from_value::<YtVideo>(entry.clone()).ok())
      .filter(|video| super::is_valid_video_id(&video.id))
      .map(|video| super::video_to_track_info(&video))
      .collect(),
  )
}

/// The tracks of a Bandcamp album page. The album's artist is its `artist` field, or the
/// subdomain of the page when the field is missing.
pub fn parse_bandcamp_album(html: &str, page_url: &str) -> Result<Vec<TrackInfo>> {
  let document = tralbum_document(html)?;
  let base = url::Url::parse(page_url).map_err(|_| anyhow!("Invalid Bandcamp album URL"))?;
  let subdomain_artist = base
    .host_str()
    .and_then(|host| host.strip_suffix(".bandcamp.com"))
    .unwrap_or_default();
  let artist = document
    .get("artist")
    .and_then(Value::as_str)
    .map(str::trim)
    .filter(|artist| !artist.is_empty())
    .unwrap_or(subdomain_artist)
    .to_string();
  let album = document
    .pointer("/current/title")
    .and_then(Value::as_str)
    .unwrap_or_default()
    .trim()
    .to_string();
  let tracks = document
    .get("trackinfo")
    .and_then(Value::as_array)
    .ok_or_else(|| anyhow!("Bandcamp track list is not readable"))?;
  Ok(
    tracks
      .iter()
      .filter_map(|track| bandcamp_track(track, &base, &artist, &album))
      .collect(),
  )
}

/// The album's title on a Bandcamp album page, when it has one.
pub fn bandcamp_album_title(html: &str) -> Option<String> {
  let document = tralbum_document(html).ok()?;
  let title = document.pointer("/current/title")?.as_str()?.trim();
  (!title.is_empty()).then(|| title.to_string())
}

/// The track-list document a Bandcamp album page carries in its `data-tralbum` attribute.
fn tralbum_document(html: &str) -> Result<Value> {
  let attribute = html
    .split("data-tralbum=\"")
    .nth(1)
    .and_then(|rest| rest.split('"').next())
    .ok_or_else(|| anyhow!("Bandcamp album page has no track list"))?;
  let json = unescape_attribute(attribute);
  serde_json::from_str(&json).map_err(|_| anyhow!("Bandcamp track list is not readable"))
}

/// One entry of a Bandcamp album's track list as a track row. An entry without a title or
/// a track page is left out.
fn bandcamp_track(
  track: &Value,
  album_url: &url::Url,
  artist: &str,
  album: &str,
) -> Option<TrackInfo> {
  let title = track.get("title")?.as_str()?.trim();
  if title.is_empty() {
    return None;
  }
  let page_url = album_url.join(track.get("title_link")?.as_str()?).ok()?;
  let hit = SiteHit {
    site: Site::Bandcamp,
    page_url: page_url.to_string(),
    title: title.to_string(),
    artist: artist.to_string(),
    album: album.to_string(),
    image_url: None,
    duration_ms: track
      .get("duration")
      .and_then(Value::as_f64)
      .map(|secs| (secs * 1000.0) as u64)
      .unwrap_or(0),
    id: track.get("id").and_then(|id| match id {
      Value::String(s) => Some(s.clone()),
      Value::Number(n) => Some(n.to_string()),
      _ => None,
    }),
  };
  hit.track_info().ok()
}

/// The HTML entities a JSON attribute value carries. `&amp;` is decoded last, so an escaped
/// entity is not decoded twice.
fn unescape_attribute(text: &str) -> String {
  text
    .replace("&quot;", "\"")
    .replace("&#39;", "'")
    .replace("&#x27;", "'")
    .replace("&lt;", "<")
    .replace("&gt;", ">")
    .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_playlist_listing_gives_one_track_per_entry_with_a_valid_video_id() {
    let stdout = r#"{"_type": "playlist", "title": "Mix", "entries": [
      {"id": "dQw4w9WgXcQ", "title": "First", "channel": "Chan A", "duration": 212.5},
      {"id": "bad id!", "title": "Not a video"},
      {"title": "No id at all"},
      {"id": "abcdefghijk", "title": "Second", "uploader": "Chan B"}
    ]}"#;
    let tracks = parse_playlist_listing(stdout).unwrap();
    let names: Vec<&str> = tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["First", "Second"]);
    assert_eq!(tracks[0].uri.as_deref(), Some("youtube:dQw4w9WgXcQ"));
    assert_eq!(tracks[0].duration_ms, 212_500);
    assert_eq!(tracks[1].artists, ["Chan B"]);
  }

  #[test]
  fn a_listing_without_entries_is_an_unknown_shape_and_an_empty_one_lists_nothing() {
    assert!(parse_playlist_listing("not json").is_err());
    assert!(parse_playlist_listing(r#"{"title": "x"}"#).is_err());
    assert!(parse_playlist_listing(r#"{"entries": []}"#)
      .unwrap()
      .is_empty());
  }

  #[test]
  fn a_bandcamp_album_page_lists_its_tracks_from_the_escaped_track_data() {
    let html = r#"<html><script type="text/javascript" data-tralbum="{&quot;artist&quot;:&quot;Band X&quot;,&quot;current&quot;:{&quot;title&quot;:&quot;An Album&quot;},&quot;trackinfo&quot;:[{&quot;id&quot;:1001,&quot;title&quot;:&quot;Opener&quot;,&quot;title_link&quot;:&quot;/track/opener&quot;,&quot;duration&quot;:201.25},{&quot;id&quot;:1002,&quot;title&quot;:&quot;Q &amp; A&quot;,&quot;title_link&quot;:&quot;/track/q-and-a&quot;,&quot;duration&quot;:98.0},{&quot;id&quot;:1003,&quot;title&quot;:&quot;&quot;,&quot;title_link&quot;:&quot;/track/untitled&quot;}]}"></script></html>"#;
    let tracks = parse_bandcamp_album(html, "https://band.bandcamp.com/album/an-album").unwrap();
    let names: Vec<&str> = tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Opener", "Q & A"]);
    assert_eq!(tracks[0].artists, ["Band X"]);
    assert_eq!(tracks[0].album, "An Album");
    assert_eq!(tracks[0].duration_ms, 201_250);
    assert_eq!(tracks[0].id.as_deref(), Some("1001"));
    assert!(tracks[0].uri.as_deref().unwrap().starts_with("bandcamp:"));
  }

  #[test]
  fn a_bandcamp_page_without_a_track_list_is_an_error_not_an_empty_album() {
    assert!(parse_bandcamp_album(
      "<html>nothing here</html>",
      "https://band.bandcamp.com/album/x"
    )
    .is_err());
  }

  #[test]
  fn a_bandcamp_album_without_an_artist_field_takes_the_artist_from_the_subdomain() {
    let html = r#"<script data-tralbum="{&quot;trackinfo&quot;:[{&quot;id&quot;:7,&quot;title&quot;:&quot;Only&quot;,&quot;title_link&quot;:&quot;/track/only&quot;,&quot;duration&quot;:60}]}"></script>"#;
    let tracks = parse_bandcamp_album(html, "https://sub.bandcamp.com/album/x").unwrap();
    assert_eq!(tracks[0].artists, ["sub"]);
  }

  #[test]
  fn soundcloud_sets_give_their_page_title_artist_and_track_count() {
    let body = serde_json::json!({"collection": [
      {"kind": "playlist", "title": "Lofi Set", "permalink_url": "https://soundcloud.com/someone/sets/lofi-set",
       "track_count": 12, "user": {"username": "someone"}},
      {"kind": "playlist", "title": "No Page", "user": {"username": "x"}},
      {"kind": "playlist", "title": "Elsewhere", "permalink_url": "https://evil.example/sets/x"},
      {"kind": "playlist", "title": "  ", "permalink_url": "https://soundcloud.com/a/sets/blank"}
    ]});
    let sets = parse_soundcloud_sets(&body);
    assert_eq!(
      sets,
      vec![SearchCollection {
        site: SearchSite::SoundCloud,
        title: "Lofi Set".to_string(),
        artist: "someone".to_string(),
        track_count: Some(12),
        url: "https://soundcloud.com/someone/sets/lofi-set".to_string(),
      }]
    );
  }

  #[test]
  fn soundcloud_set_tracks_become_track_rows_with_their_length_in_milliseconds() {
    let body = serde_json::json!({"tracks": [
      {"id": 501, "title": "Intro", "permalink_url": "https://soundcloud.com/someone/intro",
       "duration": 61000, "user": {"username": "someone"}},
      {"id": 502, "permalink_url": "https://soundcloud.com/someone/untitled"},
      {"id": 503, "title": "Stub"}
    ]});
    let tracks = parse_soundcloud_set_tracks(&body);
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].name, "Intro");
    assert_eq!(tracks[0].artists, ["someone"]);
    assert_eq!(tracks[0].duration_ms, 61_000);
    assert!(tracks[0].uri.as_deref().unwrap().starts_with("soundcloud:"));
  }

  #[test]
  fn a_listing_gives_the_playlist_title_and_a_bandcamp_page_gives_its_album_title() {
    let stdout = r#"{"title": " Road Trip ", "entries": []}"#;
    assert_eq!(parse_playlist_title(stdout).as_deref(), Some("Road Trip"));
    assert_eq!(parse_playlist_title(r#"{"entries": []}"#), None);
    let html = r#"<script data-tralbum="{&quot;current&quot;:{&quot;title&quot;:&quot;An Album&quot;},&quot;trackinfo&quot;:[]}"></script>"#;
    assert_eq!(bandcamp_album_title(html).as_deref(), Some("An Album"));
    assert_eq!(bandcamp_album_title("<html></html>"), None);
  }

  #[test]
  fn an_album_page_names_its_own_playlist_before_any_other_link() {
    let page = r#"<link rel="canonical" href="https://music.youtube.com/playlist?list=PLother1"><meta content="https://music.youtube.com/playlist?list=OLAK5uy_own-Id"><a href="https://music.youtube.com/playlist?list=OLAK5uy_own-Id">"#;
    assert_eq!(
      album_playlist_url(page).as_deref(),
      Some("https://music.youtube.com/playlist?list=OLAK5uy_own-Id")
    );
    assert_eq!(
      album_playlist_url("https://music.youtube.com/playlist?list=PLone&x=1").as_deref(),
      Some("https://music.youtube.com/playlist?list=PLone")
    );
    assert_eq!(album_playlist_url("<html>no links</html>"), None);
  }

  #[test]
  fn a_likes_page_is_recognised_and_its_profile_is_its_user() {
    assert!(is_soundcloud_likes_url(
      "https://soundcloud.com/someone/likes"
    ));
    assert!(!is_soundcloud_likes_url(
      "https://soundcloud.com/someone/sets/x"
    ));
    assert_eq!(
      likes_profile_url("https://soundcloud.com/someone/likes").unwrap(),
      "https://soundcloud.com/someone"
    );
  }

  #[test]
  fn soundcloud_likes_give_the_tracks_each_like_wraps() {
    let body = serde_json::json!({"collection": [
      {"kind": "like", "track": {"title": "Liked", "permalink_url": "https://soundcloud.com/a/liked",
        "duration": 90000, "user": {"username": "a"}}},
      {"kind": "like", "track": {"permalink_url": "https://soundcloud.com/a/untitled"}}
    ]});
    let tracks = parse_soundcloud_likes(&body);
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].name, "Liked");
    assert_eq!(tracks[0].duration_ms, 90_000);
  }

  #[test]
  fn own_soundcloud_playlists_read_as_sets_whether_bare_or_wrapped() {
    let wrapped = serde_json::json!({"collection": [
      {"title": "Mine", "permalink_url": "https://soundcloud.com/me/sets/mine", "user": {"username": "me"}}
    ]});
    let bare = serde_json::json!([
      {"title": "Mine", "permalink_url": "https://soundcloud.com/me/sets/mine", "user": {"username": "me"}}
    ]);
    assert_eq!(parse_soundcloud_sets(&wrapped).len(), 1);
    assert_eq!(
      parse_soundcloud_sets(&bare),
      parse_soundcloud_sets(&wrapped)
    );
  }

  #[test]
  fn list_ids_are_checked_before_they_reach_a_url() {
    assert!(is_plain_list_id("OLAK5uy_abc-DEF"));
    assert!(!is_plain_list_id("abc&evil=1"));
    assert!(!is_plain_list_id(""));
  }
}

#[cfg(test)]
mod live_tests {
  use super::super::site::SiteCredentials;
  use super::*;

  #[tokio::test]
  #[ignore = "hits live YouTube Music"]
  async fn live_music_collection_search_lists_album_and_playlist_rows() {
    let source = YouTubeSource::for_tests(
      "yt-dlp",
      SiteCredentials::default(),
      std::sync::Arc::new(super::super::music::MusicSearch::new(
        "https://music.youtube.com",
      )),
    );
    let rows = source
      .search_music_collections("music has the right to children")
      .await
      .unwrap();
    assert!(rows
      .iter()
      .any(|row| row.site == SearchSite::YouTubeMusic
        && row.title == "Music Has The Right To Children"));
    assert!(rows
      .iter()
      .all(|row| row.url.starts_with(YOUTUBE_MUSIC_PLAYLIST_URL)));
  }

  #[tokio::test]
  #[ignore = "hits live Bandcamp"]
  async fn live_bandcamp_album_search_returns_album_rows() {
    let source = YouTubeSource::new(None);
    let rows = source
      .bandcamp_album_collections("music has the right to children")
      .await
      .unwrap();
    assert!(rows.iter().any(
      |row| row.title == "Music Has The Right To Children" && row.artist == "Boards of Canada"
    ));
  }
}
