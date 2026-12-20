//! ListenBrainz client, scrobble threshold, offline queue, stats, friends' listens,
//! and like/love feedback sync.
//!
//! Tokens are read from `MUSICATUI_LISTENBRAINZ_TOKEN` first, then from the configured
//! credential helper (`behavior.credential_command` with `listenbrainz` appended), and
//! stay in memory only. Never logged.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::core::auth::write_private_file_atomic;

/// Default ListenBrainz API root.
pub const DEFAULT_BASE_URL: &str = "https://api.listenbrainz.org";

/// Environment variable overriding the ListenBrainz API base URL (for self-hosted / local tests).
pub const LISTENBRAINZ_BASE_URL_ENV: &str = "MUSICATUI_LISTENBRAINZ_BASE_URL";

/// Resolves the ListenBrainz API base URL from an optional env value, defaulting to
/// [`DEFAULT_BASE_URL`].
pub fn base_url_with(env_value: Option<&str>) -> String {
  env_value
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .unwrap_or(DEFAULT_BASE_URL)
    .trim_end_matches('/')
    .to_string()
}

/// Environment variable holding a ListenBrainz user token.
#[allow(dead_code)]
pub const LISTENBRAINZ_TOKEN_ENV: &str = "MUSICATUI_LISTENBRAINZ_TOKEN";

/// Tracks shorter than this are not scrobbled.
pub const MIN_SCROBBLE_DURATION_MS: u64 = 30_000;

/// Maximum listening time needed before a track counts as a listen (4 minutes).
pub const MAX_SCROBBLE_THRESHOLD_MS: u64 = 240_000;

/// Whether a playback of `played_ms` for a track of length `duration_ms` qualifies
/// as a ListenBrainz listen (half the track or 4 minutes, for tracks >= 30 s).
pub fn should_submit_listen(played_ms: u64, duration_ms: u64) -> bool {
  if duration_ms < MIN_SCROBBLE_DURATION_MS {
    return false;
  }
  let threshold = (duration_ms / 2).min(MAX_SCROBBLE_THRESHOLD_MS);
  played_ms >= threshold
}

/// Resolves the ListenBrainz user token from env value or helper command (no shell).
pub fn resolve_token_with(env_value: Option<&str>, helper_command: &str) -> Option<String> {
  if let Some(value) = env_value.map(str::trim).filter(|s| !s.is_empty()) {
    return Some(value.to_string());
  }
  let mut words = helper_command.split_whitespace();
  let program = words.next()?;
  let mut cmd = Command::new(program);
  cmd.args(words).arg("listenbrainz");
  cmd.stdin(Stdio::null());
  cmd.stderr(Stdio::null());
  cmd.stdout(Stdio::piped());
  let output = cmd.output().ok()?;
  if !output.status.success() {
    return None;
  }
  let token = String::from_utf8(output.stdout).ok()?;
  let token = token.trim();
  (!token.is_empty()).then(|| token.to_string())
}

/// One queued or submitted ListenBrainz listen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedListen {
  pub listened_at: i64,
  pub artist_name: String,
  pub track_name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub release_name: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin_url: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub music_service: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub recording_mbid: Option<String>,
}

/// Metadata for a `playing_now` submission.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayingNow {
  pub artist_name: String,
  pub track_name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub release_name: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin_url: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub music_service: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub recording_mbid: Option<String>,
}

/// Persistent FIFO queue for listens recorded while offline.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineQueue {
  pub listens: Vec<QueuedListen>,
}

impl OfflineQueue {
  pub fn enqueue(&mut self, listen: QueuedListen) {
    self.listens.push(listen);
  }

  pub fn len(&self) -> usize {
    self.listens.len()
  }

  pub fn is_empty(&self) -> bool {
    self.listens.is_empty()
  }

  pub fn peek_batch(&self, limit: usize) -> &[QueuedListen] {
    &self.listens[..self.listens.len().min(limit)]
  }

  pub fn ack_batch(&mut self, count: usize) {
    let drop_n = self.listens.len().min(count);
    self.listens.drain(0..drop_n);
  }

  pub fn load(path: &Path) -> Result<Self> {
    if !path.exists() {
      return Ok(Self::default());
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let queue =
      serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    Ok(queue)
  }

  pub fn save(&self, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
      std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec(self)?;
    write_private_file_atomic(path, &bytes)
  }
}

/// Time range accepted by ListenBrainz user stats endpoints.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatsRange {
  #[default]
  ThisWeek,
  ThisMonth,
  ThisYear,
  AllTime,
}

impl StatsRange {
  pub const ALL: [StatsRange; 4] = [
    StatsRange::ThisWeek,
    StatsRange::ThisMonth,
    StatsRange::ThisYear,
    StatsRange::AllTime,
  ];

  pub fn as_api_str(self) -> &'static str {
    match self {
      StatsRange::ThisWeek => "this_week",
      StatsRange::ThisMonth => "this_month",
      StatsRange::ThisYear => "this_year",
      StatsRange::AllTime => "all_time",
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      StatsRange::ThisWeek => "Week",
      StatsRange::ThisMonth => "Month",
      StatsRange::ThisYear => "Year",
      StatsRange::AllTime => "All Time",
    }
  }

  pub fn next(self) -> Self {
    match self {
      StatsRange::ThisWeek => StatsRange::ThisMonth,
      StatsRange::ThisMonth => StatsRange::ThisYear,
      StatsRange::ThisYear => StatsRange::AllTime,
      StatsRange::AllTime => StatsRange::ThisWeek,
    }
  }

  pub fn prev(self) -> Self {
    match self {
      StatsRange::ThisWeek => StatsRange::AllTime,
      StatsRange::ThisMonth => StatsRange::ThisWeek,
      StatsRange::ThisYear => StatsRange::ThisMonth,
      StatsRange::AllTime => StatsRange::ThisYear,
    }
  }
}

/// Validated ListenBrainz user identity from `/1/validate-token`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedUser {
  pub user_name: String,
}

/// One artist entry from ListenBrainz user stats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LbArtistStat {
  pub artist_name: String,
  pub listen_count: u64,
}

/// One recording entry from ListenBrainz user stats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LbRecordingStat {
  pub artist_name: String,
  pub track_name: String,
  pub recording_mbid: Option<String>,
  pub listen_count: u64,
}

/// One time bucket from ListenBrainz listening-activity stats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LbActivityBin {
  pub label: String,
  pub listen_count: u64,
}

/// Converts an internal `youtube:`/`soundcloud:`/`bandcamp:` URI to a real HTTPS `origin_url`
/// and `music_service` domain for ListenBrainz submissions.
pub fn origin_and_service_for_uri(uri: Option<&str>) -> (Option<String>, Option<String>) {
  let Some(uri) = uri else {
    return (None, None);
  };
  if let Some(id) = uri.strip_prefix("youtube:") {
    if !id.is_empty() && !id.contains(':') {
      return (
        Some(format!("https://music.youtube.com/watch?v={id}")),
        Some("music.youtube.com".to_string()),
      );
    }
  }
  #[cfg(feature = "youtube")]
  if let Ok((site, url)) = crate::infra::youtube::site::Site::target_from_uri(uri) {
    let service = match site {
      crate::infra::youtube::site::Site::YouTube => "music.youtube.com",
      crate::infra::youtube::site::Site::SoundCloud => "soundcloud.com",
      crate::infra::youtube::site::Site::Bandcamp => "bandcamp.com",
    };
    let origin = match site {
      crate::infra::youtube::site::Site::YouTube => {
        format!("https://music.youtube.com/watch?v={url}")
      }
      crate::infra::youtube::site::Site::SoundCloud
      | crate::infra::youtube::site::Site::Bandcamp => url,
    };
    return (Some(origin), Some(service.to_string()));
  }
  if uri.starts_with("https://") {
    let service = url::Url::parse(uri)
      .ok()
      .and_then(|u| u.host_str().map(ToString::to_string));
    return (Some(uri.to_string()), service);
  }
  (None, None)
}

/// A friend's recent or playing-now listen.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FriendListen {
  pub user_name: String,
  pub artist_name: String,
  pub track_name: String,
  pub recording_mbid: Option<String>,
  pub playing_now: bool,
  #[serde(default)]
  pub listened_at: Option<i64>,
}

/// A loved recording entry returned by ListenBrainz feedback API.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LovedRecording {
  pub recording_mbid: String,
  pub score: i32,
  pub created: i64,
}

/// Plain `reqwest` client with injectable `base_url` for loopback testing.
#[derive(Clone)]
pub struct ListenBrainzClient {
  http: reqwest::Client,
  base_url: String,
  token: String,
}

impl std::fmt::Debug for ListenBrainzClient {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("ListenBrainzClient")
      .field("base_url", &self.base_url)
      .field("token", &"<redacted>")
      .finish()
  }
}

impl ListenBrainzClient {
  pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
    Self {
      http: reqwest::Client::new(),
      base_url: base_url.into().trim_end_matches('/').to_string(),
      token: token.into(),
    }
  }

  fn auth_header(&self) -> String {
    format!("Token {}", self.token)
  }

  #[allow(dead_code)]
  pub async fn submit_playing_now(&self, now: &PlayingNow) -> Result<()> {
    let payload = serde_json::json!({
      "listen_type": "playing_now",
      "payload": [{
        "track_metadata": track_metadata_json(
          &now.artist_name,
          &now.track_name,
          now.release_name.as_deref(),
          now.origin_url.as_deref(),
          now.music_service.as_deref(),
          now.recording_mbid.as_deref(),
        )
      }]
    });
    self.post_json("/1/submit-listens", &payload).await
  }

  pub async fn submit_listens(&self, listens: &[QueuedListen]) -> Result<()> {
    if listens.is_empty() {
      return Ok(());
    }
    let items: Vec<serde_json::Value> = listens
      .iter()
      .map(|item| {
        serde_json::json!({
          "listened_at": item.listened_at,
          "track_metadata": track_metadata_json(
            &item.artist_name,
            &item.track_name,
            item.release_name.as_deref(),
            item.origin_url.as_deref(),
            item.music_service.as_deref(),
            item.recording_mbid.as_deref(),
          )
        })
      })
      .collect();
    let payload = serde_json::json!({
      "listen_type": "import",
      "payload": items,
    });
    self.post_json("/1/submit-listens", &payload).await
  }

  /// Sends a love (`1`) or clear (`0`) feedback score for a recording MBID.
  pub async fn submit_feedback(&self, recording_mbid: &str, love: bool) -> Result<()> {
    let payload = serde_json::json!({
      "recording_mbid": recording_mbid,
      "score": if love { 1 } else { 0 },
    });
    self
      .post_json("/1/feedback/recording-feedback", &payload)
      .await
  }

  /// Flushes queued offline listens in order; leaves unacknowledged ones on failure.
  pub async fn flush_offline_queue(
    &self,
    queue: &mut OfflineQueue,
    batch_size: usize,
  ) -> Result<usize> {
    let mut sent = 0usize;
    while !queue.is_empty() {
      let batch = queue.peek_batch(batch_size.max(1));
      let count = batch.len();
      self.submit_listens(batch).await?;
      queue.ack_batch(count);
      sent += count;
    }
    Ok(sent)
  }

  /// Validates the configured token and returns the associated ListenBrainz username.
  pub async fn validate_token(&self) -> Result<ValidatedUser> {
    let body = self.get_json("/1/validate-token").await?;
    let valid = body.get("valid").and_then(|v| v.as_bool()).unwrap_or(false);
    if !valid {
      let msg = body
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("token rejected by ListenBrainz");
      bail!("{msg}");
    }
    let user_name = body
      .get("user_name")
      .and_then(|v| v.as_str())
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .context("ListenBrainz validate-token response omitted user_name")?;
    Ok(ValidatedUser {
      user_name: user_name.to_string(),
    })
  }

  /// Fetches top artists for `user` over `range`.
  pub async fn fetch_artist_stats(
    &self,
    user: &str,
    range: StatsRange,
    count: usize,
  ) -> Result<Vec<LbArtistStat>> {
    let path = format!(
      "/1/stats/user/{user}/artists?range={}&count={count}",
      range.as_api_str()
    );
    let body = self.get_json(&path).await?;
    let mut out = Vec::new();
    if let Some(items) = body
      .get("payload")
      .and_then(|p| p.get("artists"))
      .and_then(|v| v.as_array())
    {
      for item in items {
        let Some(name) = item.get("artist_name").and_then(|v| v.as_str()) else {
          continue;
        };
        let listen_count = item
          .get("listen_count")
          .and_then(|v| v.as_u64())
          .unwrap_or(0);
        out.push(LbArtistStat {
          artist_name: name.to_string(),
          listen_count,
        });
      }
    }
    Ok(out)
  }

  /// Fetches top recordings for `user` over `range`.
  pub async fn fetch_recording_stats(
    &self,
    user: &str,
    range: StatsRange,
    count: usize,
  ) -> Result<Vec<LbRecordingStat>> {
    let path = format!(
      "/1/stats/user/{user}/recordings?range={}&count={count}",
      range.as_api_str()
    );
    let body = self.get_json(&path).await?;
    let mut out = Vec::new();
    if let Some(items) = body
      .get("payload")
      .and_then(|p| p.get("recordings"))
      .and_then(|v| v.as_array())
    {
      for item in items {
        let Some(track_name) = item.get("track_name").and_then(|v| v.as_str()) else {
          continue;
        };
        let artist_name = item
          .get("artist_name")
          .and_then(|v| v.as_str())
          .unwrap_or_default()
          .to_string();
        let recording_mbid = item
          .get("recording_mbid")
          .and_then(|v| v.as_str())
          .filter(|s| !s.is_empty())
          .map(ToString::to_string);
        let listen_count = item
          .get("listen_count")
          .and_then(|v| v.as_u64())
          .unwrap_or(0);
        out.push(LbRecordingStat {
          artist_name,
          track_name: track_name.to_string(),
          recording_mbid,
          listen_count,
        });
      }
    }
    Ok(out)
  }

  /// Fetches listening activity bins for `user` over `range`.
  pub async fn fetch_listening_activity(
    &self,
    user: &str,
    range: StatsRange,
  ) -> Result<Vec<LbActivityBin>> {
    let path = format!(
      "/1/stats/user/{user}/listening-activity?range={}",
      range.as_api_str()
    );
    let body = self.get_json(&path).await?;
    let mut out = Vec::new();
    if let Some(items) = body
      .get("payload")
      .and_then(|p| p.get("listening_activity"))
      .and_then(|v| v.as_array())
    {
      for item in items {
        let label = item
          .get("time_range")
          .and_then(|v| v.as_str())
          .unwrap_or_default()
          .to_string();
        let listen_count = item
          .get("listen_count")
          .and_then(|v| v.as_u64())
          .unwrap_or(0);
        out.push(LbActivityBin {
          label,
          listen_count,
        });
      }
    }
    Ok(out)
  }

  /// Fetches the usernames followed by `user`.
  pub async fn fetch_following(&self, user: &str) -> Result<Vec<String>> {
    let path = format!("/1/user/{user}/following");
    let body = self.get_json(&path).await?;
    let out = body
      .get("following")
      .and_then(|v| v.as_array())
      .map(|items| {
        items
          .iter()
          .filter_map(|v| v.as_str().map(ToString::to_string))
          .collect()
      })
      .unwrap_or_default();
    Ok(out)
  }

  /// Fetches the track `user` is currently playing, if any.
  pub async fn fetch_playing_now(&self, user: &str) -> Result<Option<FriendListen>> {
    let path = format!("/1/user/{user}/playing-now");
    let body = self.get_json(&path).await?;
    Ok(parse_listens(user, &body, true).into_iter().next())
  }

  /// Fetches loved recordings (`score=1`) for `user`.
  pub async fn fetch_loved(&self, user: &str) -> Result<Vec<LovedRecording>> {
    let path = format!("/1/feedback/user/{user}/get-feedback?score=1");
    let body = self.get_json(&path).await?;
    let mut out = Vec::new();
    if let Some(items) = body.get("feedback").and_then(|v| v.as_array()) {
      for item in items {
        let Some(mbid) = item.get("recording_mbid").and_then(|v| v.as_str()) else {
          continue;
        };
        out.push(LovedRecording {
          recording_mbid: mbid.to_string(),
          score: item.get("score").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
          created: item.get("created").and_then(|v| v.as_i64()).unwrap_or(0),
        });
      }
    }
    Ok(out)
  }

  /// Fetches a user's recent listens for the friends' listens view.
  pub async fn fetch_user_listens(&self, user: &str, count: usize) -> Result<Vec<FriendListen>> {
    let path = format!("/1/user/{user}/listens?count={count}");
    let body = self.get_json(&path).await?;
    Ok(parse_listens(user, &body, false))
  }

  async fn get_json(&self, path: &str) -> Result<serde_json::Value> {
    let url = format!("{}{path}", self.base_url);
    let resp = self
      .http
      .get(&url)
      .header("Authorization", self.auth_header())
      .send()
      .await?;
    let status = resp.status();
    if !status.is_success() {
      bail!("ListenBrainz {path} failed with HTTP {status}");
    }
    Ok(resp.json().await?)
  }

  async fn post_json(&self, path: &str, payload: &serde_json::Value) -> Result<()> {
    let url = format!("{}{path}", self.base_url);
    let resp = self
      .http
      .post(&url)
      .header("Authorization", self.auth_header())
      .json(payload)
      .send()
      .await?;
    let status = resp.status();
    if !status.is_success() {
      bail!("ListenBrainz {path} failed with HTTP {status}");
    }
    Ok(())
  }
}

fn track_metadata_json(
  artist: &str,
  track: &str,
  release: Option<&str>,
  origin_url: Option<&str>,
  music_service: Option<&str>,
  recording_mbid: Option<&str>,
) -> serde_json::Value {
  let mut additional = serde_json::Map::new();
  if let Some(url) = origin_url {
    additional.insert("origin_url".to_string(), serde_json::json!(url));
  }
  if let Some(service) = music_service {
    additional.insert("music_service".to_string(), serde_json::json!(service));
  }
  if let Some(mbid) = recording_mbid {
    additional.insert("recording_mbid".to_string(), serde_json::json!(mbid));
  }
  let mut meta = serde_json::Map::new();
  meta.insert("artist_name".to_string(), serde_json::json!(artist));
  meta.insert("track_name".to_string(), serde_json::json!(track));
  if let Some(release) = release {
    meta.insert("release_name".to_string(), serde_json::json!(release));
  }
  if !additional.is_empty() {
    meta.insert(
      "additional_info".to_string(),
      serde_json::Value::Object(additional),
    );
  }
  serde_json::Value::Object(meta)
}

fn parse_listens(user: &str, body: &serde_json::Value, playing_now: bool) -> Vec<FriendListen> {
  let mut out = Vec::new();
  let Some(listens) = body
    .get("payload")
    .and_then(|p| p.get("listens"))
    .and_then(|v| v.as_array())
  else {
    return out;
  };
  for item in listens {
    let Some(meta) = item.get("track_metadata") else {
      continue;
    };
    let artist_name = meta
      .get("artist_name")
      .and_then(|v| v.as_str())
      .unwrap_or_default()
      .to_string();
    let track_name = meta
      .get("track_name")
      .and_then(|v| v.as_str())
      .unwrap_or_default()
      .to_string();
    let recording_mbid = meta
      .get("additional_info")
      .and_then(|a| a.get("recording_mbid"))
      .and_then(|v| v.as_str())
      .map(ToString::to_string);
    let listened_at = item.get("listened_at").and_then(|v| v.as_i64());
    out.push(FriendListen {
      user_name: user.to_string(),
      artist_name,
      track_name,
      recording_mbid,
      playing_now,
      listened_at,
    });
  }
  out
}

/// Resolves which change wins between a local like and a remote ListenBrainz love.
pub fn newest_like_wins(
  local_liked: bool,
  local_ts: i64,
  remote_loved: bool,
  remote_ts: i64,
) -> bool {
  if remote_ts > local_ts {
    remote_loved
  } else {
    local_liked
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::TcpListener;

  #[test]
  fn scrobble_threshold_uses_half_track_or_four_minutes() {
    assert!(!should_submit_listen(20_000, 20_000));
    assert!(!should_submit_listen(89_999, 180_000));
    assert!(should_submit_listen(90_000, 180_000));
    assert!(!should_submit_listen(239_999, 600_000));
    assert!(should_submit_listen(240_000, 600_000));
  }

  #[test]
  fn offline_queue_persists_fifo_and_acknowledges_batches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lb_queue.json");
    let mut queue = OfflineQueue::default();
    for i in 0..3 {
      queue.enqueue(QueuedListen {
        listened_at: i,
        artist_name: "Artist".into(),
        track_name: format!("Track {i}"),
        release_name: None,
        origin_url: Some(format!("https://example.com/{i}")),
        music_service: Some("bandcamp.com".into()),
        recording_mbid: None,
      });
    }
    queue.save(&path).unwrap();
    let mut loaded = OfflineQueue::load(&path).unwrap();
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded.peek_batch(2).len(), 2);
    loaded.ack_batch(2);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded.peek_batch(5)[0].track_name, "Track 2");
  }

  #[test]
  fn newest_timestamp_wins_for_like_love_sync() {
    assert!(newest_like_wins(false, 100, true, 200));
    assert!(!newest_like_wins(false, 300, true, 200));
  }

  #[test]
  fn token_resolution_prefers_env_and_redacts_debug_output() {
    let token = resolve_token_with(Some("  test-token  "), "").unwrap();
    assert_eq!(token, "test-token");
    let client = ListenBrainzClient::new(DEFAULT_BASE_URL, token);
    let debug = format!("{client:?}");
    assert!(!debug.contains("test-token"));
    assert!(debug.contains("<redacted>"));
  }

  #[tokio::test]
  async fn loopback_client_submits_listens_feedback_and_reads_loved_and_recent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
      let mut seen = Vec::new();
      for _ in 0..4 {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let first_line = req.lines().next().unwrap_or_default().to_string();
        seen.push((
          first_line.clone(),
          req
            .to_ascii_lowercase()
            .contains("authorization: token secret"),
        ));
        let body = if first_line.starts_with("GET /1/feedback/user/alice/get-feedback") {
          r#"{"feedback":[{"recording_mbid":"mbid-1","score":1,"created":42}]}"#
        } else if first_line.starts_with("GET /1/user/bob/listens") {
          r#"{"payload":{"listens":[{"track_metadata":{"artist_name":"BobArtist","track_name":"BobTrack","additional_info":{"recording_mbid":"mbid-2"}}}]}}"#
        } else {
          r#"{"status":"ok"}"#
        };
        let resp = format!(
          "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
          body.len()
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
      }
      seen
    });

    let client = ListenBrainzClient::new(format!("http://{addr}"), "secret");
    let mut queue = OfflineQueue::default();
    queue.enqueue(QueuedListen {
      listened_at: 1000,
      artist_name: "A".into(),
      track_name: "T".into(),
      release_name: None,
      origin_url: Some("https://music.youtube.com/watch?v=abc".into()),
      music_service: Some("youtube.com".into()),
      recording_mbid: Some("mbid-1".into()),
    });
    assert_eq!(client.flush_offline_queue(&mut queue, 10).await.unwrap(), 1);
    assert!(queue.is_empty());
    client.submit_feedback("mbid-1", true).await.unwrap();
    let loved = client.fetch_loved("alice").await.unwrap();
    assert_eq!(loved.len(), 1);
    assert_eq!(loved[0].recording_mbid, "mbid-1");
    let listens = client.fetch_user_listens("bob", 5).await.unwrap();
    assert_eq!(listens.len(), 1);
    assert_eq!(listens[0].track_name, "BobTrack");

    let seen = server.await.unwrap();
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|(_, authed)| *authed));
  }

  #[tokio::test]
  async fn loopback_client_validates_token_and_fetches_stats_activity_and_friends() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
      for _ in 0..6 {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let first_line = req.lines().next().unwrap_or_default();
        let body = if first_line.starts_with("GET /1/validate-token") {
          r#"{"valid":true,"user_name":"daro"}"#
        } else if first_line.starts_with("GET /1/stats/user/daro/artists") {
          r#"{"payload":{"artists":[{"artist_name":"Lone","listen_count":42}]}}"#
        } else if first_line.starts_with("GET /1/stats/user/daro/recordings") {
          r#"{"payload":{"recordings":[{"artist_name":"Lone","track_name":"Airglow Fires","recording_mbid":"mbid-9","listen_count":18}]}}"#
        } else if first_line.starts_with("GET /1/stats/user/daro/listening-activity") {
          r#"{"payload":{"listening_activity":[{"time_range":"Mon","listen_count":14}]}}"#
        } else if first_line.starts_with("GET /1/user/daro/following") {
          r#"{"following":["alice"]}"#
        } else {
          r#"{"payload":{"listens":[{"track_metadata":{"artist_name":"Four Tet","track_name":"Two Thousand and Seventeen"}}]}}"#
        };
        let resp = format!(
          "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
          body.len()
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
      }
    });

    let client = ListenBrainzClient::new(format!("http://{addr}"), "secret");
    assert_eq!(client.validate_token().await.unwrap().user_name, "daro");
    let artists = client
      .fetch_artist_stats("daro", StatsRange::ThisWeek, 10)
      .await
      .unwrap();
    assert_eq!(artists[0].artist_name, "Lone");
    assert_eq!(artists[0].listen_count, 42);
    let recs = client
      .fetch_recording_stats("daro", StatsRange::ThisWeek, 10)
      .await
      .unwrap();
    assert_eq!(recs[0].track_name, "Airglow Fires");
    assert_eq!(recs[0].recording_mbid.as_deref(), Some("mbid-9"));
    let act = client
      .fetch_listening_activity("daro", StatsRange::ThisWeek)
      .await
      .unwrap();
    assert_eq!(act[0].label, "Mon");
    assert_eq!(act[0].listen_count, 14);
    assert_eq!(client.fetch_following("daro").await.unwrap(), vec!["alice"]);
    let now = client.fetch_playing_now("alice").await.unwrap().unwrap();
    assert!(now.playing_now);
    assert_eq!(now.artist_name, "Four Tet");
    server.await.unwrap();
  }

  #[test]
  fn origin_url_maps_internal_uris_to_https_urls() {
    assert_eq!(
      origin_and_service_for_uri(Some("youtube:abcdefghijk")),
      (
        Some("https://music.youtube.com/watch?v=abcdefghijk".into()),
        Some("music.youtube.com".into())
      )
    );
    assert_eq!(
      base_url_with(Some(" http://127.0.0.1:9999/ ")),
      "http://127.0.0.1:9999"
    );
    assert_eq!(base_url_with(None), DEFAULT_BASE_URL);
  }
}
