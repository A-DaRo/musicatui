//! Fetching autoplay mixes: the recommendations of the last few qualified
//! listens, from YouTube Music (InnerTube `next`) and SoundCloud (the
//! `/recommended` list of a track), and from Bandcamp (the "you may also like"
//! list of a track page). The de-duplication and interleave are in
//! [`crate::core::mix`].
//!
//! Every request is signed in when the site has a sign-in: YouTube Music's `next`
//! carries the YouTube cookies, SoundCloud's list the OAuth token, and a Bandcamp
//! page the Bandcamp cookie. The per-call rules are in the table of [`super::site`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::cross::{complete_entry, queue_track};
use super::dispatch::build_source;
use super::platform_mix::{self, sapisid_hash, ListedMix, TrackSource};
use super::site::Site;
use super::site_search::bandcamp_sign_in_cookie;
use super::{is_valid_video_id, uri_for_video_id, video_id_from_uri, YouTubeSource};
use crate::core::app::{
  App, HomeMixes, MixLoad, PlatformMix, PLATFORM_MIXES_PER_SITE, TOTAL_MIX_THEMES,
};
use crate::core::cross_playlists::{
  candidate_site_for_uri, resolver, store, Candidate, CandidateSite, Candidates, CrossEntry,
  CrossFile,
};
use crate::core::engine::{
  AlgoMode, Engine, Origin, PlayQueue, QueueItem, RefillRequest, SeedRequest, SEED_LIST_CAP,
};
use crate::core::mix::{
  dedupe, identity_key, interleave, MixCandidate, MixSource, MixWeights, HISTORY_WINDOW, MIX_SIZE,
};
use crate::infra::credentials::{self, refused, Service};
use crate::infra::history::{load_listens, ListenRecord};

/// How many of the most recent qualified listens seed a mix.
const SEED_COUNT: usize = 5;

pub(super) const INNERTUBE_BASE: &str = "https://music.youtube.com";
const CLIENT_VERSION: &str = "1.20261206.14.00";
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
const NEXT_TIMEOUT: Duration = Duration::from_secs(15);
const RELATED_TIMEOUT: Duration = Duration::from_secs(45);

/// A listen whose recommendations seed a mix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Seed {
  /// A YouTube video id.
  YouTube(String),
  /// A SoundCloud track page URL.
  SoundCloud(String),
  /// A Bandcamp track page URL.
  Bandcamp(String),
}

/// The seeds of the last [`SEED_COUNT`] qualified listens, newest first.
pub(crate) fn seeds(records: &[ListenRecord]) -> Vec<Seed> {
  let mut seeds = Vec::new();
  for record in records
    .iter()
    .rev()
    .filter(|record| record.qualified)
    .take(SEED_COUNT)
  {
    let Some(uri) = record.item_uri.as_deref() else {
      continue;
    };
    match Site::from_uri(uri) {
      Some(Site::YouTube) => {
        if let Ok(id) = video_id_from_uri(uri) {
          seeds.push(Seed::YouTube(id.to_string()));
        }
      }
      Some(Site::SoundCloud) => {
        if let Ok((_, page)) = Site::target_from_uri(uri) {
          seeds.push(Seed::SoundCloud(page));
        }
      }
      Some(Site::Bandcamp) => {
        if let Ok((_, page)) = Site::target_from_uri(uri) {
          seeds.push(Seed::Bandcamp(page));
        }
      }
      None => {}
    }
  }
  seeds
}

/// Identities of the last [`HISTORY_WINDOW`] plays, for de-duplication.
pub(crate) fn recent_identities(records: &[ListenRecord]) -> HashSet<String> {
  records
    .iter()
    .rev()
    .take(HISTORY_WINDOW)
    .map(|record| {
      let artist = record
        .artists
        .first()
        .map(String::as_str)
        .unwrap_or_default();
      identity_key(artist, &record.title)
    })
    .collect()
}

/// Reads the track rows of a YouTube Music `next` response: the queue panel
/// of the watch-next tab. The seed's own row is skipped.
pub(crate) fn parse_next(body: &Value, seed_id: &str) -> Vec<MixCandidate> {
  let panel = body
    .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents")
    .and_then(Value::as_array);
  let Some(rows) = panel else {
    return Vec::new();
  };
  rows
    .iter()
    .filter_map(|row| row.get("playlistPanelVideoRenderer"))
    .filter_map(|renderer| {
      let id = renderer.get("videoId")?.as_str()?;
      if id == seed_id || !is_valid_video_id(id) {
        return None;
      }
      Some(MixCandidate {
        uri: uri_for_video_id(id),
        title: first_run(renderer.get("title")?)?,
        artist: first_run(renderer.get("longBylineText")?)?,
        duration_ms: renderer
          .get("lengthText")
          .and_then(first_run)
          .and_then(|t| clock_ms(&t)),
      })
    })
    .collect()
}

/// The text of the first run of a `{ "runs": [{ "text": ... }] }` node.
fn first_run(node: &Value) -> Option<String> {
  node
    .pointer("/runs/0/text")
    .and_then(Value::as_str)
    .map(str::to_string)
}

/// `m:ss` or `h:mm:ss` as milliseconds.
fn clock_ms(text: &str) -> Option<u64> {
  let parts: Vec<u64> = text
    .split(':')
    .map(|part| part.trim().parse::<u64>().ok())
    .collect::<Option<_>>()?;
  let seconds = match parts.as_slice() {
    [m, s] => m * 60 + s,
    [h, m, s] => h * 3600 + m * 60 + s,
    _ => return None,
  };
  Some(seconds * 1000)
}

/// Calls the InnerTube `next` endpoint for `video_id`, with the radio playlist
/// of that video (`RDAMVM<id>`). Signed in with the YouTube cookies when the process has
/// them, so the radio follows the account's taste; signed out otherwise.
pub(crate) async fn fetch_youtube_next(
  source: &YouTubeSource,
  base: &str,
  video_id: &str,
) -> Result<Vec<MixCandidate>> {
  if !is_valid_video_id(video_id) {
    return Err(anyhow!("Invalid YouTube video id for a mix seed"));
  }
  let cookie = youtube_sign_in_cookie(source).await;
  let body = json!({
    "context": { "client": {
      "clientName": "WEB_REMIX",
      "clientVersion": CLIENT_VERSION,
      "hl": "en",
    } },
    "videoId": video_id,
    "playlistId": format!("RDAMVM{video_id}"),
  });
  let value = innertube_post_to(
    base,
    "/youtubei/v1/next?prettyPrint=false",
    &body,
    cookie.as_deref(),
    NEXT_TIMEOUT,
  )
  .await?;
  Ok(parse_next(&value, video_id))
}

/// The YouTube cookie header of the process's sign-in, or `None` when there is none (logged
/// once, by name of the call). Never the value.
async fn youtube_sign_in_cookie(source: &YouTubeSource) -> Option<String> {
  let result = source
    .with_sign_in(Service::YouTube, |snapshot| async move {
      let path = snapshot
        .youtube_cookies
        .ok_or_else(|| anyhow!("no YouTube sign-in"))?;
      platform_mix::read_youtube_cookie(&path).await
    })
    .await;
  match result {
    Ok(cookie) => Some(cookie),
    Err(_) => {
      credentials::log_signed_out_once(Service::YouTube, "YouTube Music radio");
      None
    }
  }
}

/// The one InnerTube POST of this crate: `path` on music.youtube.com with a JSON body. With a
/// cookie header (a signed-in call) the request carries the cookies and the SAPISIDHASH
/// `Authorization`. A non-success status is a [`refused`] error.
pub(crate) async fn innertube_post(
  path: &str,
  body: &Value,
  cookie: Option<&str>,
  timeout: Duration,
) -> Result<Value> {
  innertube_post_to(INNERTUBE_BASE, path, body, cookie, timeout).await
}

pub(super) async fn innertube_post_to(
  base: &str,
  path: &str,
  body: &Value,
  cookie: Option<&str>,
  timeout: Duration,
) -> Result<Value> {
  let client = reqwest::Client::builder()
    .user_agent(USER_AGENT)
    .timeout(timeout)
    .build()?;
  let mut request = client
    .post(format!("{base}{path}"))
    .header("Origin", INNERTUBE_BASE)
    .json(body);
  if let Some(cookie) = cookie {
    request = request.header("Cookie", cookie);
    let timestamp = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map(|d| d.as_secs())
      .unwrap_or(0);
    if let Some(auth) = sapisid_hash(cookie, INNERTUBE_BASE, timestamp) {
      request = request.header("Authorization", auth);
    }
  }
  let response = request.send().await?;
  let status = response.status();
  if !status.is_success() {
    return Err(refused(
      status,
      format!("YouTube Music answered HTTP {status}"),
    ));
  }
  Ok(response.json().await?)
}

/// Reads the entries of a SoundCloud `/recommended` flat listing. An entry
/// without a `soundcloud.com` page address is skipped.
pub(crate) fn parse_related(stdout: &str) -> Vec<MixCandidate> {
  let Ok(value) = serde_json::from_str::<Value>(stdout) else {
    return Vec::new();
  };
  let Some(entries) = value.get("entries").and_then(Value::as_array) else {
    return Vec::new();
  };
  entries
    .iter()
    .filter_map(|entry| {
      let page = entry
        .get("webpage_url")
        .or_else(|| entry.get("url"))
        .and_then(Value::as_str)?;
      if !is_site_page(page) {
        return None;
      }
      let uri = Site::SoundCloud.page_uri(page).ok()?;
      let title = entry.get("title").and_then(Value::as_str)?.to_string();
      let artist = entry
        .get("uploader")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
      let duration_ms = entry
        .get("duration")
        .and_then(Value::as_f64)
        .map(|seconds| (seconds * 1000.0) as u64);
      Some(MixCandidate {
        uri,
        artist,
        title,
        duration_ms,
      })
    })
    .collect()
}

/// Whether `page` is on the public site host, not the API host, which lists
/// tracks by id rather than by page.
pub(crate) fn is_site_page(page: &str) -> bool {
  url::Url::parse(page)
    .ok()
    .and_then(|url| {
      url.host_str().map(|host| {
        host == "soundcloud.com" || host == "www.soundcloud.com" || host == "m.soundcloud.com"
      })
    })
    .unwrap_or(false)
}

/// The SoundCloud recommendations of a track page.
pub(crate) async fn fetch_soundcloud_related(
  source: &YouTubeSource,
  page: &str,
) -> Result<Vec<MixCandidate>> {
  let url = Site::SoundCloud.watch_url(&format!("{page}/recommended"))?;
  let stdout = source
    .run(
      Site::SoundCloud,
      &[
        "--flat-playlist",
        "--dump-single-json",
        "--no-warnings",
        &url,
      ],
      RELATED_TIMEOUT,
    )
    .await?;
  Ok(parse_related(&stdout))
}

/// How many recommended albums of one Bandcamp seed are read.
const BANDCAMP_RECOMMENDATIONS_PER_SEED: usize = 2;
const BANDCAMP_TIMEOUT: Duration = Duration::from_secs(15);

/// The value of attribute `name` in the markup that follows `text`, with the
/// HTML entities of an attribute undone.
pub(super) fn attr_after(text: &str, name: &str) -> Option<String> {
  let start = text.find(&format!("{name}=\""))? + name.len() + 2;
  let end = text[start..].find('"')? + start;
  Some(unescape_attr(&text[start..end]))
}

fn unescape_attr(value: &str) -> String {
  value
    .replace("&quot;", "\"")
    .replace("&#39;", "'")
    .replace("&lt;", "<")
    .replace("&gt;", ">")
    .replace("&amp;", "&")
}

/// The album page address of a recommendation link, without its tracking
/// query. Only a Bandcamp page address passes.
fn bandcamp_album_url(href: &str) -> Option<String> {
  let mut url = url::Url::parse(&unescape_attr(href)).ok()?;
  url.set_query(None);
  Site::Bandcamp.watch_url(url.as_str()).ok()
}

/// The album page addresses of a Bandcamp track page's "you may also like"
/// list, in page order, at most [`BANDCAMP_RECOMMENDATIONS_PER_SEED`]. Each
/// recommendation is an `li` of class `recommended-album` holding an
/// `a.album-link`.
pub(crate) fn parse_bandcamp_recommendations(html: &str) -> Vec<String> {
  html
    .split("class=\"recommended-album")
    .skip(1)
    .filter_map(|item| {
      let link = item.split("class=\"album-link\"").nth(1)?;
      bandcamp_album_url(&attr_after(link, "href")?)
    })
    .take(BANDCAMP_RECOMMENDATIONS_PER_SEED)
    .collect()
}

/// The first track of a Bandcamp album page, from the page's `data-tralbum`
/// JSON: its title, artist, duration and track page address. A track that
/// is not streamable is skipped.
pub(crate) fn parse_bandcamp_album_first_track(
  html: &str,
  album_url: &str,
) -> Option<MixCandidate> {
  let json = attr_after(html, "data-tralbum")?;
  let album: Value = serde_json::from_str(&json).ok()?;
  let track = album.get("trackinfo")?.as_array()?.first()?;
  if track.get("streaming").and_then(Value::as_i64) == Some(0) {
    return None;
  }
  let title = track.get("title")?.as_str()?.to_string();
  let link = track.get("title_link")?.as_str()?;
  let mut page = url::Url::parse(album_url).ok()?.join(link).ok()?;
  page.set_query(None);
  let uri = Site::Bandcamp.page_uri(page.as_str()).ok()?;
  let artist = album
    .get("artist")
    .and_then(Value::as_str)
    .unwrap_or_default()
    .to_string();
  let duration_ms = track
    .get("duration")
    .and_then(Value::as_f64)
    .map(|seconds| (seconds * 1000.0) as u64);
  Some(MixCandidate {
    uri,
    artist,
    title,
    duration_ms,
  })
}

/// The Bandcamp recommendations of a track page: the first track of each
/// recommended album. The requests carry the Bandcamp sign-in when the process
/// has one, and none otherwise. A client keeps no cookies of its own. An album
/// that fails is skipped.
pub(crate) async fn fetch_bandcamp_related(
  source: &YouTubeSource,
  page: &str,
) -> Result<Vec<MixCandidate>> {
  let track_url = Site::Bandcamp.watch_url(page)?;
  let cookie = bandcamp_sign_in_cookie(&source.credentials, "Bandcamp related tracks").await;
  let mut builder = reqwest::Client::builder()
    .user_agent(USER_AGENT)
    .timeout(BANDCAMP_TIMEOUT);
  if let Some(cookie) = cookie {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
      reqwest::header::COOKIE,
      reqwest::header::HeaderValue::from_str(&cookie)?,
    );
    builder = builder.default_headers(headers);
  }
  let client = builder.build()?;
  let (status, html) = super::bandcamp_throttle::send(client.get(&track_url)).await?;
  if !status.is_success() {
    anyhow::bail!("Bandcamp track page answered HTTP {status}");
  }
  let mut found = Vec::new();
  for album in parse_bandcamp_recommendations(&html) {
    match super::bandcamp_throttle::send(client.get(&album)).await {
      Ok((status, album_html)) if status.is_success() => {
        found.extend(parse_bandcamp_album_first_track(&album_html, &album))
      }
      Ok((status, _)) => log::info!("autoplay mix: Bandcamp album page answered HTTP {status}"),
      // A pause stops the walk: the other album pages would be refused as well.
      Err(error) if error.is::<super::bandcamp_throttle::Paused>() => break,
      Err(error) => log::info!("autoplay mix: Bandcamp album page failed: {error:#}"),
    }
  }
  Ok(found)
}

/// The cross-playlist copy of a suggestion, when its recording is in the
/// cross playlists file: the copy the resolver plays first. Otherwise the
/// suggestion's own URI.
fn resolve_copy(file: &CrossFile, candidate: &MixCandidate) -> String {
  let wanted = identity_key(&candidate.artist, &candidate.title);
  file
    .playlists
    .iter()
    .flat_map(|list| list.entries.iter())
    .find(|entry| identity_key(&entry.artist, &entry.title) == wanted)
    .and_then(|entry| {
      resolver::play_order(entry)
        .first()
        .map(|p| p.uri.to_string())
    })
    .unwrap_or_else(|| candidate.uri.clone())
}

/// Builds the next mix from the listen history and appends it to the native
/// queue. Returns how many tracks were added.
pub(crate) async fn fill_native_queue(app: &Arc<Mutex<App>>) -> usize {
  // The play queue decides what plays next whenever it has something: a Home mix, or picks.
  if app.lock().await.play_queue_has_next() {
    return queue_next_from_play_queue(app, true).await;
  }
  let weights: MixWeights = app.lock().await.user_config.behavior.mix_weights;
  fill_native_queue_with(app, weights).await
}

/// [`fill_native_queue`] with the weights given: a source whose weight is zero is not fetched.
async fn fill_native_queue_with(app: &Arc<Mutex<App>>, weights: MixWeights) -> usize {
  let records = tokio::task::spawn_blocking(load_listens)
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
  // The same bridged seeds the refill path uses, so a listen on one platform steers the others.
  let bridged = bridge_seeds(app, &recent_seed_items(&records)).await;
  let seeds = fill_seeds(&bridged, seeds(&records), weights);
  let source = build_source(app).await;
  let mut youtube = Vec::new();
  let mut soundcloud = Vec::new();
  let mut bandcamp = Vec::new();
  for seed in seeds {
    match seed {
      Seed::YouTube(id) => match fetch_youtube_next(&source, INNERTUBE_BASE, &id).await {
        Ok(found) => youtube.extend(found),
        Err(error) => log::info!("autoplay mix: YouTube Music next failed: {error}"),
      },
      Seed::SoundCloud(page) => match fetch_soundcloud_related(&source, &page).await {
        Ok(found) => soundcloud.extend(found),
        Err(error) => log::info!("autoplay mix: SoundCloud related failed: {error:#}"),
      },
      Seed::Bandcamp(page) => match fetch_bandcamp_related(&source, &page).await {
        Ok(found) => bandcamp.extend(found),
        Err(error) => log::info!("autoplay mix: Bandcamp related failed: {error:#}"),
      },
    }
  }
  let mut seen = recent_identities(&records);
  let youtube = dedupe(youtube, &seen);
  seen.extend(youtube.iter().map(|c| identity_key(&c.artist, &c.title)));
  let soundcloud = dedupe(soundcloud, &seen);
  seen.extend(soundcloud.iter().map(|c| identity_key(&c.artist, &c.title)));
  let bandcamp = dedupe(bandcamp, &seen);
  let mixed = interleave(
    vec![
      (MixSource::YouTube, youtube),
      (MixSource::SoundCloud, soundcloud),
      (MixSource::Bandcamp, bandcamp),
    ],
    &weights,
    MIX_SIZE,
  );
  if mixed.is_empty() {
    return 0;
  }
  let file = tokio::task::spawn_blocking(|| store::load(&store::default_path()?))
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
  let tracks: Vec<_> = mixed
    .iter()
    .map(|candidate| {
      let uri = resolve_copy(&file, candidate);
      queue_track(
        &uri,
        &candidate.title,
        &candidate.artist,
        candidate.duration_ms,
      )
    })
    .collect();
  let added = tracks.len();
  let mut guard = app.lock().await;
  for track in tracks {
    guard.add_track_to_native_queue(track);
  }
  added
}

/// The reason a failed fetch shows on its row: the error's first line, shortened.
fn short_reason(error: &anyhow::Error) -> String {
  let text = format!("{error}");
  text
    .lines()
    .next()
    .unwrap_or_default()
    .trim()
    .chars()
    .take(80)
    .collect()
}

/// The tracks of one listed mix, read with the sign-in of its platform. A sign-in that is
/// refused once is read again, by [`YouTubeSource::with_sign_in`].
async fn fetch_mix_tracks(
  source: &YouTubeSource,
  tracks: TrackSource,
) -> Result<Vec<MixCandidate>> {
  match tracks {
    TrackSource::Known(found) if !found.is_empty() => Ok(found),
    TrackSource::Known(_) => Err(anyhow!("the mix has no tracks")),
    TrackSource::YouTubePlaylist(playlist) => {
      source
        .with_sign_in(Service::YouTube, move |snapshot| {
          let playlist = playlist.clone();
          async move {
            let path = snapshot
              .youtube_cookies
              .ok_or_else(|| anyhow!("no YouTube sign-in"))?;
            let cookie = platform_mix::read_youtube_cookie(&path).await?;
            platform_mix::fetch_youtube_mix_tracks(&cookie, &playlist).await
          }
        })
        .await
    }
    TrackSource::SoundCloudPlaylist(urn) => {
      source
        .with_sign_in(Service::SoundCloud, move |snapshot| {
          let urn = urn.clone();
          async move {
            let token = snapshot
              .soundcloud_token
              .ok_or_else(|| anyhow!("no SoundCloud sign-in"))?;
            platform_mix::fetch_soundcloud_playlist_tracks(token.expose(), &urn).await
          }
        })
        .await
    }
  }
}

/// Publishes the rows as they stand, when this load is still the current one.
async fn publish_rows(
  app: &Arc<Mutex<App>>,
  generation: u64,
  themes: &[String],
  rows: &[(PlatformMix, Option<TrackSource>)],
) {
  let mixes = HomeMixes {
    loaded: true,
    themes: themes.to_vec(),
    platform: rows.iter().map(|(mix, _)| mix.clone()).collect(),
  };
  app.lock().await.publish_home_mixes(generation, mixes);
}

/// The listing of one platform as rows. A platform that cannot be listed gives one status
/// row: its sign-in, or the reason the listing failed.
fn listing_rows(
  site: CandidateSite,
  signed_in: bool,
  sign_in: &'static str,
  listed: Result<Vec<ListedMix>>,
  label: &str,
) -> Vec<(PlatformMix, Option<TrackSource>)> {
  let status = |load: MixLoad| {
    vec![(
      PlatformMix {
        site,
        name: label.to_string(),
        subtitle: String::new(),
        load,
        tracks: Vec::new(),
      },
      None,
    )]
  };
  if !signed_in {
    return status(MixLoad::SignIn(sign_in));
  }
  match listed {
    Ok(mixes) => mixes
      .into_iter()
      .map(|mix| {
        (
          PlatformMix {
            site,
            name: mix.name,
            subtitle: mix.subtitle,
            load: MixLoad::Loading,
            tracks: Vec::new(),
          },
          Some(mix.tracks),
        )
      })
      .collect(),
    Err(error) => {
      log::warn!("{label} listing failed: {error:#}");
      status(MixLoad::Failed(short_reason(&error)))
    }
  }
}

/// Reads the Home screen's autoplay mixes. The platform mixes of the YouTube Music home page
/// and the SoundCloud selections are listed first, then each one's tracks are read, and each
/// row is published as it changes. The listen history only seeds rows when no platform gives
/// a playable mix. `generation` is the load's stamp: a superseded load publishes nothing.
pub(crate) async fn load_home_mixes(app: &Arc<Mutex<App>>, generation: u64) {
  let source = build_source(app).await;
  // The sign-ins are read before they are looked at: a service not yet read reads as signed out.
  if tokio::task::spawn_blocking(|| credentials::shared().load_all())
    .await
    .is_err()
  {
    log::warn!("home mixes: reading the sign-ins failed");
  }
  let records = tokio::task::spawn_blocking(load_listens)
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
  let history = home_mixes_from_history(&records);
  let themes = history.themes.clone();

  let youtube_listed = if source.youtube_signed_in() {
    source
      .with_sign_in(Service::YouTube, |snapshot| async move {
        let path = snapshot
          .youtube_cookies
          .ok_or_else(|| anyhow!("no YouTube sign-in"))?;
        let cookie = platform_mix::read_youtube_cookie(&path).await?;
        platform_mix::fetch_youtube_home(&cookie).await
      })
      .await
  } else {
    Err(anyhow!("no YouTube sign-in"))
  };
  let mut rows = listing_rows(
    CandidateSite::YouTube,
    source.youtube_signed_in(),
    "youtube",
    youtube_listed,
    "YouTube Music mixes",
  );

  let soundcloud_listed = if source.soundcloud_signed_in() {
    source
      .with_sign_in(Service::SoundCloud, |snapshot| async move {
        let token = snapshot
          .soundcloud_token
          .ok_or_else(|| anyhow!("no SoundCloud sign-in"))?;
        platform_mix::fetch_soundcloud_home(token.expose()).await
      })
      .await
  } else {
    Err(anyhow!("no SoundCloud sign-in"))
  };
  rows.extend(listing_rows(
    CandidateSite::SoundCloud,
    source.soundcloud_signed_in(),
    "soundcloud",
    soundcloud_listed,
    "SoundCloud mixes",
  ));
  publish_rows(app, generation, &themes, &rows).await;

  for index in 0..rows.len() {
    let Some(tracks) = rows[index].1.take() else {
      continue;
    };
    let name = rows[index].0.name.clone();
    match fetch_mix_tracks(&source, tracks).await {
      Ok(found) => {
        rows[index].0.tracks = found;
        rows[index].0.load = MixLoad::Ready;
      }
      Err(error) => {
        log::warn!("autoplay mix {name} failed: {error:#}");
        rows[index].0.load = MixLoad::Failed(short_reason(&error));
      }
    }
    publish_rows(app, generation, &themes, &rows).await;
  }

  let mut platform: Vec<(PlatformMix, Option<TrackSource>)> = rows;
  if !platform.iter().any(|(mix, _)| mix.load == MixLoad::Ready) {
    platform.extend(history.platform.into_iter().map(|mix| (mix, None)));
    publish_rows(app, generation, &themes, &platform).await;
  }
}

/// The startup screen's mixes from the listen history, as seeded rows: each platform's newest
/// qualified listens name its mixes (the mix is titled after the listen, subtitled with its
/// artist); the newest artists name the Total Mix rows.
pub(crate) fn home_mixes_from_history(records: &[ListenRecord]) -> HomeMixes {
  let mut themes: Vec<String> = Vec::new();
  let mut platform: Vec<PlatformMix> = Vec::new();
  let mut per_site = [0usize; 2];
  for record in records.iter().rev().filter(|record| record.qualified) {
    let artist = record.artists.first().cloned().unwrap_or_default();
    if themes.len() < TOTAL_MIX_THEMES.len() && !artist.is_empty() && !themes.contains(&artist) {
      themes.push(artist.clone());
    }
    let Some(uri) = record.item_uri.as_deref() else {
      continue;
    };
    let (site, slot) = match Site::from_uri(uri) {
      Some(Site::YouTube) => (CandidateSite::YouTube, 0),
      Some(Site::SoundCloud) => (CandidateSite::SoundCloud, 1),
      _ => continue,
    };
    if per_site[slot] >= PLATFORM_MIXES_PER_SITE {
      continue;
    }
    per_site[slot] += 1;
    platform.push(PlatformMix {
      site,
      name: format!("{} Mix", record.title),
      subtitle: artist,
      load: MixLoad::Seeded,
      tracks: Vec::new(),
    });
  }
  HomeMixes {
    loaded: true,
    themes,
    platform,
  }
}

/// The most refill rounds one Home mix fill takes: each round asks the play queue for the
/// recommenders' answer, and the tracks it buffers move to the native queue.
const HOME_FILL_ROUNDS: usize = 3;

/// The seeds one refill round fetches from for `site`: the seeds of that platform, bridged
/// (see [`bridge_seeds`]) so a seed from another platform steers this one too. The caller
/// passes the play queue's seeds, or the listen history on a cold start.
fn home_seeds(seeds: &[QueueItem], site: CandidateSite) -> Vec<Seed> {
  seeds
    .iter()
    .filter_map(|item| match Site::from_uri(&item.uri) {
      Some(Site::YouTube) if site == CandidateSite::YouTube => video_id_from_uri(&item.uri)
        .ok()
        .map(|id| Seed::YouTube(id.to_string())),
      Some(Site::SoundCloud) if site == CandidateSite::SoundCloud => {
        Site::target_from_uri(&item.uri)
          .ok()
          .map(|(_, page)| Seed::SoundCloud(page))
      }
      _ => None,
    })
    .collect()
}

/// The copy of `item` on one of the `wanted` platforms, found by artist and title with the copy
/// lookup's search (the cross entry's copy first, then a confident match). `None` when no
/// platform in `wanted` has a confident copy.
async fn copy_of(
  app: &Arc<Mutex<App>>,
  item: &QueueItem,
  wanted: &[CandidateSite],
) -> Option<QueueItem> {
  let key = (item.uri.clone(), wanted.to_vec());
  if let Some(known) = bridge_cache()
    .lock()
    .ok()
    .and_then(|c| c.get(&key).cloned())
  {
    return known;
  }
  let mut entry = CrossEntry {
    artist: item.artist.clone(),
    title: item.title.clone(),
    duration_ms: item.duration_ms,
    added: String::new(),
    candidates: Candidates::default(),
    local_path: None,
  };
  // Copies the cross playlists file already holds for the same recording are not searched again.
  if let Some(saved) = saved_copies(item).await {
    entry.candidates = saved;
  }
  // The item's own copy is known, so the lookup must not search for it again.
  entry.candidates.set(
    item.site,
    Candidate {
      uri: item.uri.clone(),
      verified: false,
      streamable: Some(false),
      evidence: None,
    },
  );
  // A Bandcamp copy has no recommender, so when it is not wanted its search is skipped.
  if !wanted.contains(&CandidateSite::Bandcamp) && entry.candidates.bandcamp.is_none() {
    entry.candidates.set(
      CandidateSite::Bandcamp,
      Candidate {
        uri: String::new(),
        verified: false,
        streamable: Some(false),
        evidence: None,
      },
    );
  }
  complete_entry(app, &mut entry).await;
  let found = wanted.iter().find_map(|site| {
    entry
      .candidates
      .get(*site)
      .filter(|copy| !copy.uri.is_empty())
      .map(|copy| QueueItem {
        site: *site,
        uri: copy.uri.clone(),
        ..item.clone()
      })
  });
  if let Ok(mut cache) = bridge_cache().lock() {
    cache.insert(key, found.clone());
  }
  found
}

/// The cross-site copies found for a seed in this session, by the seed's URI and the sites
/// asked for. A seed plays many times in a session; its copies do not change.
type BridgeCache = std::sync::Mutex<HashMap<(String, Vec<CandidateSite>), Option<QueueItem>>>;

fn bridge_cache() -> &'static BridgeCache {
  static CACHE: std::sync::OnceLock<BridgeCache> = std::sync::OnceLock::new();
  CACHE.get_or_init(Default::default)
}

/// The copies the cross playlists file holds for the recording `item` is a copy of.
async fn saved_copies(item: &QueueItem) -> Option<Candidates> {
  let file = cached_cross_file().await?;
  let wanted = identity_key(&item.artist, &item.title);
  file
    .playlists
    .iter()
    .flat_map(|list| list.entries.iter())
    .find(|entry| identity_key(&entry.artist, &entry.title) == wanted)
    .map(|entry| entry.candidates.clone())
}

/// How long a file read for the recommenders is reused before it is read again.
const READ_CACHE_TTL: Duration = Duration::from_secs(60);

/// The cross playlists file, read on the blocking pool at most once a minute.
async fn cached_cross_file() -> Option<Arc<CrossFile>> {
  type Slot = std::sync::Mutex<Option<(std::time::Instant, Arc<CrossFile>)>>;
  static SLOT: std::sync::OnceLock<Slot> = std::sync::OnceLock::new();
  let slot = SLOT.get_or_init(Default::default);
  if let Some((at, file)) = slot.lock().ok()?.as_ref() {
    if at.elapsed() < READ_CACHE_TTL {
      return Some(Arc::clone(file));
    }
  }
  let file = tokio::task::spawn_blocking(|| store::load(&store::default_path()?))
    .await
    .ok()?
    .ok()?;
  let file = Arc::new(file);
  if let Ok(mut guard) = slot.lock() {
    *guard = Some((std::time::Instant::now(), Arc::clone(&file)));
  }
  Some(file)
}

/// The listen history, read on the blocking pool at most once a minute.
async fn cached_listens() -> Arc<Vec<ListenRecord>> {
  type Slot = std::sync::Mutex<Option<(std::time::Instant, Arc<Vec<ListenRecord>>)>>;
  static SLOT: std::sync::OnceLock<Slot> = std::sync::OnceLock::new();
  let slot = SLOT.get_or_init(Default::default);
  if let Ok(guard) = slot.lock() {
    if let Some((at, records)) = guard.as_ref() {
      if at.elapsed() < READ_CACHE_TTL {
        return Arc::clone(records);
      }
    }
  }
  let records = Arc::new(
    tokio::task::spawn_blocking(load_listens)
      .await
      .ok()
      .and_then(Result::ok)
      .unwrap_or_default(),
  );
  if let Ok(mut guard) = slot.lock() {
    *guard = Some((std::time::Instant::now(), Arc::clone(&records)));
  }
  records
}

/// Bridges the seeds across platforms, so every platform's recommender hears every seed.
///
/// A Bandcamp seed has no recommender, so it is replaced by its YouTube Music or SoundCloud
/// copy, and dropped when neither has a confident copy. A YouTube Music or SoundCloud seed
/// stays, and its confident copy on the other platform joins it, so a SoundCloud listen steers
/// YouTube Music's suggestions and the reverse. A seed with no copy steers only its own platform.
async fn bridge_seeds(app: &Arc<Mutex<App>>, seeds: &[QueueItem]) -> Vec<QueueItem> {
  let mut bridged = Vec::with_capacity(seeds.len());
  for item in seeds {
    if item.needs_seed_bridge() {
      if let Some(copy) = copy_of(
        app,
        item,
        &[CandidateSite::YouTube, CandidateSite::SoundCloud],
      )
      .await
      {
        bridged.push(copy);
      }
      continue;
    }
    bridged.push(item.clone());
    let other = match item.site {
      CandidateSite::YouTube => CandidateSite::SoundCloud,
      CandidateSite::SoundCloud => CandidateSite::YouTube,
      CandidateSite::Bandcamp => continue,
    };
    if let Some(copy) = copy_of(app, item, &[other]).await {
      bridged.push(copy);
    }
  }
  bridged
}

/// The seeds one native fill fetches from, with a weight of zero left out. YouTube Music and
/// SoundCloud seeds come from the bridged list, so a listen on one platform steers the other too.
/// Bandcamp seeds come from the listen history: a Bandcamp listen is bridged to its copy and has
/// no recommender of its own.
fn fill_seeds(bridged: &[QueueItem], history: Vec<Seed>, weights: MixWeights) -> Vec<Seed> {
  let mut seeds = Vec::new();
  if weights.youtube > 0 {
    seeds.extend(home_seeds(bridged, CandidateSite::YouTube));
  }
  if weights.soundcloud > 0 {
    seeds.extend(home_seeds(bridged, CandidateSite::SoundCloud));
  }
  if weights.bandcamp > 0 {
    seeds.extend(
      history
        .into_iter()
        .filter(|seed| matches!(seed, Seed::Bandcamp(_))),
    );
  }
  seeds
}

/// The newest qualified listens of every platform as queue items, the seeds of a cold start.
fn recent_seed_items(records: &[ListenRecord]) -> Vec<QueueItem> {
  recent_seed_items_on(records, None)
}

/// The newest qualified listens as queue items, of `only` when it is given, at most
/// [`SEED_COUNT`].
fn recent_seed_items_on(records: &[ListenRecord], only: Option<CandidateSite>) -> Vec<QueueItem> {
  records
    .iter()
    .rev()
    .filter(|record| record.qualified)
    .filter_map(|record| {
      let uri = record.item_uri.clone()?;
      let site = candidate_site_for_uri(&uri)?;
      if only.is_some_and(|only| only != site) {
        return None;
      }
      Some(QueueItem {
        site,
        uri,
        artist: record.artists.join(", "),
        title: record.title.clone(),
        duration_ms: (record.duration_ms > 0).then_some(u64::from(record.duration_ms)),
        origin: Origin::Pick,
      })
    })
    .take(SEED_COUNT)
    .collect()
}

/// Fetches one refill request's answer: each recommender the engine asks gets a list of its
/// suggestions for the seeds, in the form [`PlayQueue::accept_refill`] takes.
async fn fetch_refill_lists(
  app: &Arc<Mutex<App>>,
  request: &RefillRequest,
) -> Vec<(CandidateSite, String, Vec<MixCandidate>)> {
  fetch_lists(app, &request.sites, &request.seeds, None).await
}

/// The suggestions of each site in `sites` for `requested` (a cold start from the listen
/// history when empty), at most `cap` per site. The sites are asked at the same time.
async fn fetch_lists(
  app: &Arc<Mutex<App>>,
  sites: &[CandidateSite],
  requested: &[QueueItem],
  cap: Option<usize>,
) -> Vec<(CandidateSite, String, Vec<MixCandidate>)> {
  let source = build_source(app).await;
  let records = cached_listens().await;
  // A cold start (the play queue has no seeds) takes the listen history's seeds of every platform.
  let requested = if requested.is_empty() {
    recent_seed_items(&records)
  } else {
    requested.to_vec()
  };
  let seeds = bridge_seeds(app, &requested).await;
  let per_site = sites.iter().map(|site| {
    let source = &source;
    let records = &records;
    let seeds = &seeds;
    async move {
      let mut found = Vec::new();
      let hint = match site {
        CandidateSite::YouTube => "YTM Up Next",
        CandidateSite::SoundCloud => "SC Related",
        CandidateSite::Bandcamp => "BC Related",
      };
      // A recommender with no seed of its own (no confident copy of the seeds on its site)
      // still takes its turn, from the newest listens on its site, so the 1:1 blend never
      // turns into one site alone.
      let own: Vec<QueueItem>;
      let site_seeds = if home_seeds(seeds, *site).is_empty() {
        own = recent_seed_items_on(records, Some(*site));
        &own
      } else {
        seeds
      };
      log::info!(
        "home mix refill ({hint}): seeds [{}]",
        seed_names(site_seeds, *site)
      );
      for seed in home_seeds(site_seeds, *site) {
        match seed {
          Seed::YouTube(id) => match fetch_youtube_next(source, INNERTUBE_BASE, &id).await {
            Ok(more) => found.extend(more),
            Err(error) => log::info!("home mix: YouTube Music next failed: {error}"),
          },
          Seed::SoundCloud(page) => match fetch_soundcloud_related(source, &page).await {
            Ok(more) => found.extend(more),
            Err(error) => log::info!("home mix: SoundCloud related failed: {error:#}"),
          },
          Seed::Bandcamp(_) => {}
        }
      }
      if let Some(cap) = cap {
        found.truncate(cap);
      }
      log::info!(
        "home mix refill ({hint}): fetched {} suggestions",
        found.len()
      );
      (*site, hint.to_string(), found)
    }
  });
  futures::future::join_all(per_site).await
}

/// How many tracks of the user queue have their suggestions fetched at the same time.
const SEED_FETCHES_AT_ONCE: usize = 6;

/// Fetches the suggestions that follow each requested track of the user queue, several at
/// once, and hands each answer to the play queue as it lands. Runs on its own task, off the
/// pump, so playback and other requests never wait for it. A track whose recommenders answer
/// with nothing gets an empty list: the spares and the next track cover for it.
pub(crate) async fn fetch_seed_suggestions(app: Arc<Mutex<App>>, requests: Vec<SeedRequest>) {
  use futures::StreamExt;
  let started = std::time::Instant::now();
  let count = requests.len();
  futures::stream::iter(requests)
    .for_each_concurrent(SEED_FETCHES_AT_ONCE, |request| {
      let app = Arc::clone(&app);
      async move {
        let lists = fetch_lists(
          &app,
          &request.sites,
          std::slice::from_ref(&request.seed),
          Some(SEED_LIST_CAP),
        )
        .await;
        app.lock().await.play_queue_mut().accept_seed_suggestions(
          request.generation,
          &request.seed.uri,
          lists,
        );
      }
    })
    .await;
  log::info!(
    "play queue: suggestions for {count} tracks fetched in {} ms",
    started.elapsed().as_millis()
  );
}

/// The seeds of `site` as `artist — title`, for the refill log.
fn seed_names(seeds: &[QueueItem], site: CandidateSite) -> String {
  seeds
    .iter()
    .filter(|item| item.site == site)
    .map(|item| format!("{} — {}", item.artist, item.title))
    .collect::<Vec<_>>()
    .join("; ")
}

/// Answers one refill request: fetches the recommenders' lists and hands them to the play
/// queue, which drops a stale answer (its generation has moved on). Returns how many
/// suggestions were buffered.
pub(crate) async fn refill_play_queue(app: &Arc<Mutex<App>>, request: &RefillRequest) -> usize {
  let lists = fetch_refill_lists(app, request).await;
  app
    .lock()
    .await
    .play_queue_mut()
    .accept_refill(request.generation, lists)
}

/// Takes the play queue's next track. The track that was playing goes into its recent plays
/// first. When a refill is due, it is answered here, before the track is returned, so the
/// buffer does not run dry. `None` when nothing is left to play.
pub(crate) async fn play_queue_next(app: &Arc<Mutex<App>>, after_end: bool) -> Option<QueueItem> {
  let mut rounds = 0;
  loop {
    let (item, request, seeds) = {
      let mut guard = app.lock().await;
      let item = if after_end {
        guard.play_queue_mut().advance_after_end().cloned()
      } else {
        guard.play_queue_mut().advance().cloned()
      };
      let request = guard.play_queue_mut().refill_request();
      let seeds = guard.play_queue_mut().seed_requests();
      (item, request, seeds)
    };
    if !seeds.is_empty() {
      tokio::spawn(fetch_seed_suggestions(Arc::clone(app), seeds));
    }
    let refilled = request.is_some();
    if item.is_some() {
      // Something plays now, so the refill runs on its own task and the track never waits.
      if let Some(request) = request {
        let app = Arc::clone(app);
        tokio::spawn(async move {
          refill_play_queue(&app, &request).await;
        });
      }
      return item;
    }
    // Nothing to play yet (a mix starting cold): the refill is the only way forward.
    if let Some(request) = request {
      refill_play_queue(app, &request).await;
    }
    rounds += 1;
    if !refilled || rounds >= HOME_FILL_ROUNDS {
      return None;
    }
  }
}

/// Puts the play queue's next track into the native queue, where the playback takes it.
/// Returns 1 when a track was queued, 0 when the play queue has nothing left.
async fn queue_next_from_play_queue(app: &Arc<Mutex<App>>, after_end: bool) -> usize {
  let Some(item) = play_queue_next(app, after_end).await else {
    return 0;
  };
  let track = queue_track(&item.uri, &item.title, &item.artist, item.duration_ms);
  usize::from(app.lock().await.add_track_to_native_queue(track))
}

/// Starts a Home mix: the native queue is cleared, the play queue's first track is queued and
/// played. The play queue already holds the mix's mode and engine (set by the caller). The
/// recommenders' order is kept, so the flag is not applied: a mix plays one track at a time
/// from the play queue, which cannot be dealt in a random order.
pub(crate) async fn start_home_mix(app: &Arc<Mutex<App>>, _shuffle: bool) {
  app.lock().await.clear_native_queue();
  let added = queue_next_from_play_queue(app, false).await;
  let mut guard = app.lock().await;
  if added == 0 {
    guard.set_status_message("No tracks for this mix yet", 4);
    return;
  }
  let Some(first) = guard.native_queue.first().and_then(|t| t.uri.clone()) else {
    return;
  };
  guard.play_queue_item(&first, 0);
}

/// How many tracks a mix preview shows: the most a buffer holds.
const PREVIEW_TRACKS: usize = 5;

/// The opening of a mix, as the mix would play it: a throwaway total-mode queue asks the
/// recommenders the same way a live mix does, and its buffer is the preview. `engine` is the
/// mix's own engine, or the play queue's engine when it is `None`.
async fn build_preview_mix(app: &Arc<Mutex<App>>, engine: Option<Engine>) -> Vec<QueueItem> {
  let engine = match engine {
    Some(engine) => engine,
    None => app.lock().await.play_queue().engine(),
  };
  let mut probe = PlayQueue::new(AlgoMode::Total, engine, PREVIEW_TRACKS);
  for _ in 0..HOME_FILL_ROUNDS {
    let Some(request) = probe.refill_request() else {
      break;
    };
    let lists = fetch_refill_lists(app, &request).await;
    probe.accept_refill(request.generation, lists);
    if probe.algo_len() >= PREVIEW_TRACKS {
      break;
    }
  }
  probe.algo_buffer().cloned().collect()
}

/// Builds a mix's preview and hands it to the play queue, which shows it on its screen. The
/// play queue itself is not touched: playback changes only when the preview is committed.
pub(crate) async fn preview_mix(
  app: &Arc<Mutex<App>>,
  title: &str,
  origin: &str,
  engine: Option<Engine>,
) {
  let items = build_preview_mix(app, engine).await;
  let mut guard = app.lock().await;
  if items.is_empty() {
    guard.set_status_message("No tracks for this mix yet", 4);
    return;
  }
  guard.install_preview(title, origin, engine, items);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::infra::youtube::music::MusicSearch;
  use crate::infra::youtube::site::SiteCredentials;

  fn seed_item(site: CandidateSite, uri: &str, artist: &str) -> QueueItem {
    QueueItem {
      site,
      uri: uri.to_string(),
      artist: artist.to_string(),
      title: "T".to_string(),
      duration_ms: None,
      origin: Origin::Pick,
    }
  }

  #[test]
  fn each_platform_takes_its_own_seeds_and_the_bridged_copies_of_the_others() {
    let yt = Site::YouTube.page_uri("dQw4w9WgXcQ").unwrap();
    let sc = Site::SoundCloud
      .page_uri("https://soundcloud.com/a/b")
      .unwrap();
    // A SoundCloud listen bridged to a YouTube Music copy steers the YouTube list too.
    let bridged_copy = seed_item(CandidateSite::YouTube, "youtube:copyCopyYYY", "A");
    let seeds = vec![
      seed_item(CandidateSite::YouTube, &yt, "Y"),
      seed_item(CandidateSite::SoundCloud, &sc, "S"),
      bridged_copy,
    ];
    assert_eq!(
      home_seeds(&seeds, CandidateSite::SoundCloud),
      vec![Seed::SoundCloud("https://soundcloud.com/a/b".into())]
    );
    assert_eq!(
      home_seeds(&seeds, CandidateSite::YouTube),
      vec![
        Seed::YouTube("dQw4w9WgXcQ".into()),
        Seed::YouTube("copyCopyYYY".into()),
      ]
    );
    assert_eq!(seed_names(&seeds, CandidateSite::SoundCloud), "S — T");
  }

  #[test]
  fn a_cold_start_takes_the_newest_qualified_listens_of_every_platform() {
    use crate::infra::history::{HistoryItemKind, HistoryPlaybackSource};
    use chrono::Utc;
    let record = |uri: Option<String>, qualified: bool| ListenRecord {
      started_at: Utc::now(),
      ended_at: Utc::now(),
      listened_ms: 0,
      duration_ms: 0,
      qualified,
      title: "T".into(),
      artists: vec!["A".into(), "B".into()],
      album: String::new(),
      item_kind: HistoryItemKind::Track,
      item_id: None,
      item_uri: uri,
      context_uri: None,
      source: HistoryPlaybackSource::ExternalDevice,
      image_url: None,
    };
    let yt = Site::YouTube.page_uri("aaaaaaaaaaa").unwrap();
    let sc = Site::SoundCloud
      .page_uri("https://soundcloud.com/a/one")
      .unwrap();
    let records = vec![
      record(Some(yt.clone()), true),
      record(Some(sc.clone()), true),
      record(Some(yt), false),
      record(None, true),
    ];
    let items = recent_seed_items(&records);
    let sites: Vec<CandidateSite> = items.iter().map(|item| item.site).collect();
    assert_eq!(
      sites,
      vec![CandidateSite::SoundCloud, CandidateSite::YouTube]
    );
    assert_eq!(items[0].artist, "A, B");
    assert_eq!(items[0].title, "T");
  }

  fn row(id: &str, title: &str, artist: &str, length: &str) -> Value {
    json!({ "playlistPanelVideoRenderer": {
      "videoId": id,
      "title": { "runs": [{ "text": title }] },
      "longBylineText": { "runs": [{ "text": artist }] },
      "lengthText": { "runs": [{ "text": length }] },
    } })
  }

  fn next_body(rows: Vec<Value>) -> Value {
    json!({ "contents": { "singleColumnMusicWatchNextResultsRenderer": {
      "tabbedRenderer": { "watchNextTabbedResultsRenderer": { "tabs": [
        { "tabRenderer": { "content": { "musicQueueRenderer": { "content": {
          "playlistPanelRenderer": { "contents": rows }
        } } } } }
      ] } }
    } } })
  }

  #[test]
  fn the_watch_next_queue_gives_its_rows_without_the_seed() {
    let body = next_body(vec![
      row("seed00000aa", "Seed", "Artist", "3:00"),
      row("aaaaaaaaaaa", "First", "Band", "1:02:03"),
      json!({ "automixPreviewVideoRenderer": {} }),
      row("bbbbbbbbbbb", "Second", "Band", "4:05"),
    ]);
    let rows = parse_next(&body, "seed00000aa");
    let got: Vec<_> = rows
      .iter()
      .map(|c| (c.uri.as_str(), c.title.as_str(), c.duration_ms))
      .collect();
    assert_eq!(
      got,
      [
        ("youtube:aaaaaaaaaaa", "First", Some(3_723_000)),
        ("youtube:bbbbbbbbbbb", "Second", Some(245_000)),
      ]
    );
    assert_eq!(rows[0].artist, "Band");
  }

  #[test]
  fn a_native_fill_steers_every_platform_with_the_bridged_seeds() {
    // A Bandcamp listen is bridged to its YouTube copy: the copy seeds the YouTube Music
    // recommender, and the Bandcamp listen itself still seeds the Bandcamp recommender.
    let bridged = vec![seed_item(
      CandidateSite::YouTube,
      "youtube:abc12345678",
      "Copy",
    )];
    let history = vec![Seed::Bandcamp("https://x.bandcamp.com/track/a".to_string())];
    let seeds = fill_seeds(&bridged, history.clone(), MixWeights::default());
    assert!(seeds
      .iter()
      .any(|seed| matches!(seed, Seed::YouTube(id) if id == "abc12345678")));
    assert!(seeds.iter().any(|seed| matches!(seed, Seed::Bandcamp(_))));
    // A zero weight leaves that platform out, bridged seeds included.
    let no_youtube = MixWeights {
      youtube: 0,
      ..MixWeights::default()
    };
    let seeds = fill_seeds(&bridged, history, no_youtube);
    assert!(!seeds.iter().any(|seed| matches!(seed, Seed::YouTube(_))));
  }

  #[tokio::test]
  async fn the_next_endpoint_reply_becomes_candidates_and_no_cookie_is_sent() {
    let reply: &'static str = Box::leak(
      next_body(vec![row("aaaaaaaaaaa", "First", "Band", "3:00")])
        .to_string()
        .into_boxed_str(),
    );
    let (base, handle) =
      crate::infra::youtube::music::tests::serve(vec![("200 OK", "application/json", reply)]).await;
    let source = YouTubeSource::for_tests(
      "yt-dlp",
      SiteCredentials::default(),
      Arc::new(MusicSearch::new(&base)),
    );
    let rows = fetch_youtube_next(&source, &base, "seed00000aa")
      .await
      .unwrap();
    let heads = handle.await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].uri, "youtube:aaaaaaaaaaa");
    assert!(
      heads[0].starts_with("POST /youtubei/v1/next"),
      "{}",
      heads[0]
    );
    assert!(!heads[0].to_ascii_lowercase().contains("cookie:"));
  }

  #[tokio::test]
  async fn the_next_endpoint_is_signed_in_with_the_youtube_cookies() {
    let reply: &'static str = Box::leak(
      next_body(vec![row("aaaaaaaaaaa", "First", "Band", "3:00")])
        .to_string()
        .into_boxed_str(),
    );
    let (base, handle) =
      crate::infra::youtube::music::tests::serve(vec![("200 OK", "application/json", reply)]).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("youtube.txt");
    std::fs::write(
      &path,
      ".youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tfake-sapisid\n",
    )
    .unwrap();
    let creds = SiteCredentials::from_values(Some(path.to_string_lossy().into_owned()), None);
    let source = YouTubeSource::for_tests("yt-dlp", creds, Arc::new(MusicSearch::new(&base)));
    let rows = fetch_youtube_next(&source, &base, "seed00000aa")
      .await
      .unwrap();
    let heads = handle.await.unwrap();
    assert_eq!(rows.len(), 1);
    let head = heads[0].to_ascii_lowercase();
    assert!(head.contains("cookie: sapisid=fake-sapisid"), "{head}");
    assert!(head.contains("authorization: sapisidhash "), "{head}");
  }

  #[test]
  fn a_next_response_without_the_queue_panel_gives_nothing() {
    assert!(parse_next(&json!({ "contents": {} }), "x").is_empty());
  }

  #[test]
  fn a_row_with_an_invalid_id_is_dropped() {
    let body = next_body(vec![row("bad id!!!!", "T", "A", "1:00")]);
    assert!(parse_next(&body, "seed").is_empty());
  }

  #[test]
  fn clock_text_reads_minutes_and_hours() {
    assert_eq!(clock_ms("3:34"), Some(214_000));
    assert_eq!(clock_ms("1:00:00"), Some(3_600_000));
    assert_eq!(clock_ms("live"), None);
  }

  #[test]
  fn soundcloud_recommended_entries_map_to_their_page_uris() {
    let stdout = r#"{"entries":[
      {"url":"https://soundcloud.com/a/one","title":"One","uploader":"A","duration":200.5},
      {"url":"https://api.soundcloud.com/tracks/123","title":"No page"},
      {"webpage_url":"https://soundcloud.com/b/two","title":"Two"}
    ]}"#;
    let rows = parse_related(stdout);
    assert_eq!(rows.len(), 2);
    assert!(rows[0].uri.starts_with("soundcloud:"));
    assert_eq!(rows[0].duration_ms, Some(200_500));
    assert_eq!(rows[1].title, "Two");
    assert!(parse_related("not json").is_empty());
  }

  #[test]
  fn seeds_come_from_the_last_five_qualified_listens_on_every_site() {
    use crate::infra::history::{HistoryItemKind, HistoryPlaybackSource};
    use chrono::Utc;
    let record = |uri: &str, qualified: bool| ListenRecord {
      started_at: Utc::now(),
      ended_at: Utc::now(),
      listened_ms: 0,
      duration_ms: 0,
      qualified,
      title: "T".into(),
      artists: vec!["A".into()],
      album: String::new(),
      item_kind: HistoryItemKind::Track,
      item_id: None,
      item_uri: Some(uri.to_string()),
      context_uri: None,
      source: HistoryPlaybackSource::ExternalDevice,
      image_url: None,
    };
    let yt = Site::YouTube.page_uri("aaaaaaaaaaa").unwrap();
    let sc = Site::SoundCloud
      .page_uri("https://soundcloud.com/a/one")
      .unwrap();
    let bc = Site::Bandcamp
      .page_uri("https://a.bandcamp.com/track/x")
      .unwrap();
    let records = vec![
      record("youtube:oldest0000", true),
      record(&yt, true),
      record(&bc, true),
      record(&sc, false),
      record(&sc, true),
    ];
    let found = seeds(&records);
    assert_eq!(
      found,
      [
        Seed::SoundCloud("https://soundcloud.com/a/one".into()),
        Seed::Bandcamp("https://a.bandcamp.com/track/x".into()),
        Seed::YouTube("aaaaaaaaaaa".into()),
        Seed::YouTube("oldest0000".into()),
      ]
    );
  }

  /// A track page's recommendation list, with the markup of the live page.
  const RECOMMENDATIONS: &str = r#"<div class="recommendations-container">
<li class="recommended-album footer-cc"
    id="id-2554463340"
    data-trackid="3213928283">
    <p class="title-and-artist">
        <a class="album-link" href="https://orcuttshelleymiller.bandcamp.com/album/orcutt-shelley-miller?from=footer-cc-a3647320750"><span class="release-title">Orcutt</span></a>
    </p>
</li>
<li class="recommended-album footer-nn" id="id-1" data-trackid="2">
    <a class="album-link" href="https://juliannariolinosings.bandcamp.com/album/echo-in-the-dust-deluxe?from=footer-nn-a1">x</a>
</li>
<li class="recommended-album footer-bcw" id="id-3" data-trackid="3">
    <a class="album-link" href="https://tysegall.bandcamp.com/album/mr-face?from=footer-bcw-a1">x</a>
</li>
"#;

  /// An album page's `data-tralbum` attribute, with the entities of the live page.
  const ALBUM: &str = r#"<script>x</script><div data-tralbum="{&quot;artist&quot;:&quot;Howlin Rain&quot;,&quot;trackinfo&quot;:[{&quot;title&quot;:&quot;Silver Paper (with Chris Robinson)&quot;,&quot;title_link&quot;:&quot;/track/silver-paper-with-chris-robinson&quot;,&quot;duration&quot;:297.427,&quot;streaming&quot;:1,&quot;track_num&quot;:1},{&quot;title&quot;:&quot;Second&quot;,&quot;title_link&quot;:&quot;/track/second&quot;,&quot;duration&quot;:100.0,&quot;streaming&quot;:1}],&quot;url&quot;:&quot;https://howlinrain.bandcamp.com/album/watermelon&quot;}"></div>"#;

  #[test]
  fn a_bandcamp_track_page_gives_its_recommended_album_addresses_without_tracking_queries() {
    assert_eq!(
      parse_bandcamp_recommendations(RECOMMENDATIONS),
      [
        "https://orcuttshelleymiller.bandcamp.com/album/orcutt-shelley-miller",
        "https://juliannariolinosings.bandcamp.com/album/echo-in-the-dust-deluxe",
      ]
    );
    assert!(parse_bandcamp_recommendations("<p>no list</p>").is_empty());
  }

  #[test]
  fn the_first_track_of_a_recommended_album_is_read_from_its_tralbum_json() {
    let album = "https://howlinrain.bandcamp.com/album/watermelon";
    let candidate = parse_bandcamp_album_first_track(ALBUM, album).unwrap();
    assert_eq!(candidate.title, "Silver Paper (with Chris Robinson)");
    assert_eq!(candidate.artist, "Howlin Rain");
    assert_eq!(candidate.duration_ms, Some(297_427));
    assert_eq!(
      Site::target_from_uri(&candidate.uri).unwrap().1,
      "https://howlinrain.bandcamp.com/track/silver-paper-with-chris-robinson"
    );
  }

  #[test]
  fn a_first_track_that_is_not_streamable_or_missing_is_skipped() {
    let album = "https://howlinrain.bandcamp.com/album/watermelon";
    let not_streamable = ALBUM.replace("&quot;streaming&quot;:1", "&quot;streaming&quot;:0");
    assert!(parse_bandcamp_album_first_track(&not_streamable, album).is_none());
    assert!(parse_bandcamp_album_first_track("<p>no tralbum</p>", album).is_none());
  }

  #[test]
  fn soundcloud_flat_related_entries_have_pages_but_no_uploader_or_duration() {
    // The shape a live `--flat-playlist --dump-single-json .../recommended` call returned.
    let stdout = r#"{"_type": "playlist", "entries": [
      {"ie_key": "Soundcloud", "id": "260270906", "title": "Heads Will Roll (A-Trak Remix)", "_type": "url",
       "url": "https://soundcloud.com/yeah-yeah-yeahs-official/heads-will-roll-a-trak-remix-2"}
    ]}"#;
    let rows = parse_related(stdout);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].uri.starts_with("soundcloud:"));
    assert_eq!(rows[0].title, "Heads Will Roll (A-Trak Remix)");
    assert_eq!(rows[0].artist, "");
    assert_eq!(rows[0].duration_ms, None);
  }
}
