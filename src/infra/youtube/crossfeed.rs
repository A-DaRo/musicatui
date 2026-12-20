//! History cross-feed: a qualified listen is recorded as a play on every platform that carries
//! the recording: on the platform it was played from (musicatui streams through yt-dlp, so the
//! site never sees the play itself), and on the other one. A copy linked in the cross playlists
//! is marked as it is; without one, the other platform gets a confident search match. A
//! Bandcamp listen, which has no history to write, marks its YouTube and SoundCloud copies.
//!
//! What is sent where:
//! - A YouTube listen posts a play-history entry to SoundCloud:
//!   `POST https://api-v2.soundcloud.com/me/play-history` with the SoundCloud
//!   OAuth token and `{"track_urn": "soundcloud:tracks:<id>"}`. This endpoint
//!   is not documented and may change without notice.
//! - A SoundCloud listen marks the matching YouTube video watched: yt-dlp
//!   `--mark-watched --simulate` with the YouTube cookies file. Without a
//!   YouTube sign-in the listen is skipped and logged as "no youtube sign-in".
//!
//! Only plays are recorded; likes are never touched. A listen counts when it
//! lasts longer than 30 seconds and at least half of its duration was heard.
//! That rule is this feature's own and is separate from the listening history.
//! The copy on the other platform must be a confident match (same normalised
//! artist and title, durations within three seconds).
//!
//! Limits: one entry per track per day and 200 per day, kept in
//! `crossfeed-state.json` in the state directory. Every attempt is appended to
//! `crossfeed.jsonl` in the same directory with the time, the platforms, the
//! duration difference and the result. Tokens are never written there. After
//! five consecutive SoundCloud send failures the SoundCloud side is switched
//! off for the rest of the session, and the app says so.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Duration;

use anyhow::Result;
use chrono::{Local, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;

use super::dispatch::build_source;
use super::site::Site;
use super::YouTubeSource;
use crate::core::app::App;
use crate::infra::credentials::Service;
use crate::infra::history::ListenRecord;

/// A listen must last longer than this to be mirrored.
const MIN_DURATION_MS: u32 = 30_000;
/// Mirrored plays per local day, across all tracks.
pub(crate) const DAILY_LIMIT: usize = 200;
/// Consecutive SoundCloud send failures that switch the SoundCloud side off.
pub(crate) const SOUNDCLOUD_FAILURE_LIMIT: u32 = 5;
pub(crate) const SOUNDCLOUD_API_BASE: &str = "https://api-v2.soundcloud.com";
const PLAY_HISTORY_TIMEOUT: Duration = Duration::from_secs(15);
const LEDGER_FILE_NAME: &str = "crossfeed-state.json";
const LOG_FILE_NAME: &str = "crossfeed.jsonl";
/// The status message shown when the SoundCloud side is switched off.
pub(crate) const SWITCHED_OFF_NOTICE: &str =
  "SoundCloud cross-feed is off for this session after 5 failed play-history posts";

/// Whether a listen is long enough and was heard for long enough to mirror:
/// over 30 seconds long, and at least half of the duration heard.
pub(crate) fn counts_as_listen(duration_ms: u32, listened_ms: u64) -> bool {
  duration_ms > MIN_DURATION_MS && listened_ms.saturating_mul(2) >= u64::from(duration_ms)
}

/// The platform a play is recorded on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Platform {
  YouTube,
  SoundCloud,
}

impl Platform {
  fn label(self) -> &'static str {
    match self {
      Platform::YouTube => "youtube",
      Platform::SoundCloud => "soundcloud",
    }
  }
}

/// A listened track and the platform its play is recorded on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Job {
  /// The URI of the track that was heard.
  pub from_uri: String,
  pub to: Platform,
  /// The copy on `to` when it is known (the played copy, or one linked in the cross playlists);
  /// `None` makes the mirror search for a confident match.
  pub copy: Option<String>,
  pub artist: String,
  pub title: String,
  pub duration_ms: u64,
}

/// The jobs for a finished listen: one per platform, YouTube then SoundCloud, when the listen is
/// one to mirror. The played copy is its own platform's copy; `linked` holds the copies the cross
/// playlists link to it (any site), which stand in for a search on the other platform.
pub(crate) fn jobs_for(record: &ListenRecord, linked: &[String]) -> Vec<Job> {
  if !counts_as_listen(record.duration_ms, record.listened_ms) {
    return Vec::new();
  }
  let Some(uri) = record.item_uri.as_deref() else {
    return Vec::new();
  };
  if Site::from_uri(uri).is_none() {
    return Vec::new();
  }
  let copy_on = |site: Site| {
    std::iter::once(uri)
      .chain(linked.iter().map(String::as_str))
      .find(|candidate| Site::from_uri(candidate) == Some(site))
      .map(str::to_string)
  };
  [
    (Platform::YouTube, Site::YouTube),
    (Platform::SoundCloud, Site::SoundCloud),
  ]
  .into_iter()
  .map(|(to, site)| Job {
    from_uri: uri.to_string(),
    to,
    copy: copy_on(site),
    artist: record.artists.first().cloned().unwrap_or_default(),
    title: record.title.clone(),
    duration_ms: u64::from(record.duration_ms),
  })
  .collect()
}

/// The ledger key of a job: the heard track and the platform, so one listen can be recorded once
/// on each platform.
fn ledger_key(job: &Job) -> String {
  format!("{}>{}", job.from_uri, job.to.label())
}

/// The day's sent plays. Resets when the day changes.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Ledger {
  day: String,
  tracks: Vec<String>,
}

impl Ledger {
  /// Whether `track` may be mirrored on `day`: not yet this day, and under the daily limit.
  pub(crate) fn allows(&self, day: &str, track: &str) -> bool {
    if self.day != day {
      return true;
    }
    self.tracks.len() < DAILY_LIMIT && !self.tracks.iter().any(|sent| sent == track)
  }

  pub(crate) fn record(&mut self, day: &str, track: &str) {
    if self.day != day {
      self.day = day.to_string();
      self.tracks.clear();
    }
    self.tracks.push(track.to_string());
  }
}

/// State shared by every mirror of this session.
#[derive(Default)]
pub(crate) struct Shared {
  health: StdMutex<Health>,
  /// Serialises the read-modify-write of the ledger file.
  ledger: StdMutex<()>,
}

#[derive(Default)]
struct Health {
  soundcloud_failures: u32,
  soundcloud_switched_off: bool,
}

fn session_shared() -> Arc<Shared> {
  static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
  SHARED.get_or_init(|| Arc::new(Shared::default())).clone()
}

/// What one mirror attempt did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
  pub result: &'static str,
  /// True only in the call that switched SoundCloud off.
  pub soundcloud_switched_off: bool,
}

#[derive(Serialize)]
struct LogLine<'a> {
  time: String,
  from: &'a str,
  to: &'static str,
  target: Option<&'a str>,
  duration_delta_ms: Option<u64>,
  result: &'static str,
}

/// The cross-feed for one listen: yt-dlp and the YouTube Music search through
/// `source`, and the SoundCloud API at `api_base`.
pub(crate) struct Crossfeed {
  source: YouTubeSource,
  shared: Arc<Shared>,
  http: reqwest::Client,
  api_base: String,
  state_dir: PathBuf,
}

impl Crossfeed {
  fn new(source: YouTubeSource, state_dir: PathBuf) -> Self {
    Crossfeed {
      source,
      shared: session_shared(),
      http: reqwest::Client::builder()
        .timeout(PLAY_HISTORY_TIMEOUT)
        .user_agent("musicatui")
        .build()
        .unwrap_or_default(),
      api_base: SOUNDCLOUD_API_BASE.to_string(),
      state_dir,
    }
  }

  fn ledger_path(&self) -> PathBuf {
    self.state_dir.join(LEDGER_FILE_NAME)
  }

  fn log_path(&self) -> PathBuf {
    self.state_dir.join(LOG_FILE_NAME)
  }

  /// Mirrors one listen. With `dry_run` the match is found and logged, but
  /// nothing is sent and no daily count is kept.
  pub(crate) async fn mirror(&self, job: &Job, dry_run: bool) -> Outcome {
    let mut target = None;
    let mut delta = None;
    let mut switched_off = false;
    let result = self
      .attempt(job, dry_run, &mut target, &mut delta, &mut switched_off)
      .await;
    self.append_log(&LogLine {
      time: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
      from: &job.from_uri,
      to: job.to.label(),
      target: target.as_deref(),
      duration_delta_ms: delta,
      result,
    });
    Outcome {
      result,
      soundcloud_switched_off: switched_off,
    }
  }

  async fn attempt(
    &self,
    job: &Job,
    dry_run: bool,
    target: &mut Option<String>,
    delta: &mut Option<u64>,
    switched_off: &mut bool,
  ) -> &'static str {
    let disabled = self
      .shared
      .health
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .soundcloud_switched_off;
    if job.to == Platform::SoundCloud && disabled {
      return "soundcloud switched off";
    }
    match job.to {
      Platform::YouTube if !self.source.youtube_signed_in() => {
        log::info!("cross-feed: no youtube sign-in");
        return "no youtube sign-in";
      }
      Platform::SoundCloud if !self.source.soundcloud_signed_in() => {
        return "no soundcloud sign-in";
      }
      _ => {}
    }
    let day = Local::now().date_naive().to_string();
    let key = ledger_key(job);
    if !self.ledger_allows(&day, &key) {
      return "rate limited";
    }

    // The track on the target platform: a known copy as it is, otherwise a confident search hit.
    // A known SoundCloud copy is a page; its track id is resolved when the play is sent.
    let known = job
      .copy
      .as_deref()
      .and_then(|uri| Site::target_from_uri(uri).ok());
    let query = format!("{} {}", job.artist, job.title);
    let duration = (job.duration_ms > 0).then_some(job.duration_ms);
    let track_id = match known {
      Some((_, target)) => target,
      None => {
        use super::site_client::{first_confident_match, SiteClient, SiteHandle};
        use crate::core::cross_playlists::CandidateSite;
        let site = match job.to {
          Platform::SoundCloud => CandidateSite::SoundCloud,
          Platform::YouTube => CandidateSite::YouTube,
        };
        let Ok(hits) = SiteHandle::new(&self.source, site).search(&query, 0).await else {
          return "search failed";
        };
        let Some(hit) = first_confident_match(&job.artist, &job.title, duration, &hits) else {
          return "no match";
        };
        *delta = hit.duration_ms.map(|ms| ms.abs_diff(job.duration_ms));
        match (job.to, hit.id.as_deref()) {
          (Platform::SoundCloud, Some(id))
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) =>
          {
            id.to_string()
          }
          (Platform::SoundCloud, _) => return "no track id",
          (Platform::YouTube, Some(id)) => id.to_string(),
          (Platform::YouTube, None) => return "no track id",
        }
      }
    };
    *target = Some(match (&job.copy, job.to) {
      (Some(copy), _) => copy.clone(),
      (None, Platform::SoundCloud) => format!("soundcloud:tracks:{track_id}"),
      (None, Platform::YouTube) => format!("youtube:{track_id}"),
    });

    if dry_run {
      return "dry run";
    }

    let sent = match job.to {
      Platform::SoundCloud => {
        let track_id = track_id.as_str();
        self
          .source
          .with_sign_in(Service::SoundCloud, |snapshot| async move {
            match snapshot.soundcloud_token {
              Some(token) => {
                let id = if track_id.bytes().all(|b| b.is_ascii_digit()) {
                  track_id.to_string()
                } else {
                  self.resolve_track_id(token.expose(), track_id).await?
                };
                self.post_play_history(token.expose(), &id).await
              }
              None => Err(anyhow::anyhow!("no soundcloud sign-in")),
            }
          })
          .await
      }
      Platform::YouTube => self.source.mark_watched(&track_id).await,
    };
    self.ledger_record(&day, &key);
    match sent {
      Ok(()) => {
        if job.to == Platform::SoundCloud {
          self.health().soundcloud_failures = 0;
        }
        "marked"
      }
      Err(error) => {
        log::info!("cross-feed to {} failed: {error:#}", job.to.label());
        if job.to == Platform::SoundCloud {
          let mut health = self.health();
          health.soundcloud_failures += 1;
          if health.soundcloud_failures >= SOUNDCLOUD_FAILURE_LIMIT
            && !health.soundcloud_switched_off
          {
            health.soundcloud_switched_off = true;
            *switched_off = true;
          }
        }
        "failed"
      }
    }
  }

  fn health(&self) -> std::sync::MutexGuard<'_, Health> {
    self.shared.health.lock().unwrap_or_else(|e| e.into_inner())
  }

  /// The numeric id of the SoundCloud track at `page`, through the API's `resolve`.
  async fn resolve_track_id(&self, token: &str, page: &str) -> Result<String> {
    let mut url = reqwest::Url::parse(&format!("{}/resolve", self.api_base))?;
    url.query_pairs_mut().append_pair("url", page);
    let response = self
      .http
      .get(url)
      .header("Authorization", format!("OAuth {token}"))
      .send()
      .await?;
    let status = response.status();
    if !status.is_success() {
      return Err(crate::infra::credentials::refused(
        status,
        format!("resolve answered HTTP {}", status.as_u16()),
      ));
    }
    let body: serde_json::Value = response.json().await?;
    body
      .get("id")
      .and_then(serde_json::Value::as_u64)
      .map(|id| id.to_string())
      .ok_or_else(|| anyhow::anyhow!("resolve answered no track id"))
  }

  /// Posts the play to SoundCloud. The token travels only in the
  /// Authorization header, and the error text carries only the status.
  async fn post_play_history(&self, token: &str, track_id: &str) -> Result<()> {
    let response = self
      .http
      .post(format!("{}/me/play-history", self.api_base))
      .header("Authorization", format!("OAuth {token}"))
      .json(&json!({ "track_urn": format!("soundcloud:tracks:{track_id}") }))
      .send()
      .await?;
    let status = response.status();
    if status.is_success() {
      Ok(())
    } else {
      Err(crate::infra::credentials::refused(
        status,
        format!("play-history answered HTTP {}", status.as_u16()),
      ))
    }
  }

  fn ledger_allows(&self, day: &str, track: &str) -> bool {
    let _guard = self.shared.ledger.lock().unwrap_or_else(|e| e.into_inner());
    load_ledger(&self.ledger_path()).allows(day, track)
  }

  fn ledger_record(&self, day: &str, track: &str) {
    let _guard = self.shared.ledger.lock().unwrap_or_else(|e| e.into_inner());
    let path = self.ledger_path();
    let mut ledger = load_ledger(&path);
    ledger.record(day, track);
    if let Err(error) = save_ledger(&path, &ledger) {
      log::warn!("cross-feed: cannot save the daily count: {error:#}");
    }
  }

  fn append_log(&self, line: &LogLine<'_>) {
    let path = self.log_path();
    let result = (|| -> Result<()> {
      if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
      }
      let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
      writeln!(file, "{}", serde_json::to_string(line)?)?;
      Ok(())
    })();
    if let Err(error) = result {
      log::warn!("cross-feed: cannot write the log: {error:#}");
    }
  }
}

fn load_ledger(path: &Path) -> Ledger {
  fs::read_to_string(path)
    .ok()
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default()
}

fn save_ledger(path: &Path, ledger: &Ledger) -> Result<()> {
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent)?;
  }
  let temp = path.with_extension("json.tmp");
  fs::write(&temp, serde_json::to_vec(ledger)?)?;
  fs::rename(&temp, path)?;
  Ok(())
}

/// A mirror that the history collector runs in the background.
pub(crate) struct Pending {
  jobs: Vec<Job>,
  dry_run: bool,
  crossfeed: Crossfeed,
}

impl Pending {
  pub(crate) async fn run(self, app: Arc<Mutex<App>>) {
    for job in &self.jobs {
      let outcome = self.crossfeed.mirror(job, self.dry_run).await;
      if outcome.soundcloud_switched_off {
        app.lock().await.set_status_message(SWITCHED_OFF_NOTICE, 10);
      }
    }
  }
}

/// Every copy the cross playlists link to `uri`: the other candidates of each entry that holds it.
/// Empty when the file cannot be read.
fn linked_copies(uri: &str) -> Vec<String> {
  use crate::core::cross_playlists::{store, CandidateSite};
  let Ok(file) = store::default_path().and_then(|path| store::load(&path)) else {
    return Vec::new();
  };
  let sites = [
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
    CandidateSite::Bandcamp,
  ];
  let mut linked = Vec::new();
  for entry in file.playlists.iter().flat_map(|list| list.entries.iter()) {
    let copies: Vec<&str> = sites
      .iter()
      .filter_map(|site| entry.candidates.get(*site))
      .map(|copy| copy.uri.as_str())
      .collect();
    if copies.contains(&uri) {
      for copy in copies {
        if copy != uri && !linked.iter().any(|known: &String| known == copy) {
          linked.push(copy.to_string());
        }
      }
    }
  }
  linked
}

/// The mirror for a finished listen, when the cross-feed is on and the listen
/// qualifies. `None` otherwise, so a disabled cross-feed costs nothing.
pub(crate) async fn prepare(app: &Arc<Mutex<App>>, record: &ListenRecord) -> Option<Pending> {
  let (enabled, dry_run) = {
    let guard = app.lock().await;
    (
      guard.user_config.behavior.crossfeed_enabled,
      guard.user_config.behavior.crossfeed_dry_run,
    )
  };
  if !enabled {
    return None;
  }
  let uri = record.item_uri.clone()?;
  let linked = tokio::task::spawn_blocking(move || linked_copies(&uri))
    .await
    .unwrap_or_default();
  let jobs = jobs_for(record, &linked);
  if jobs.is_empty() {
    return None;
  }
  let state_dir = crate::core::paths::app_state_dir()?;
  let source = build_source(app).await;
  Some(Pending {
    jobs,
    dry_run,
    crossfeed: Crossfeed::new(source, state_dir),
  })
}

#[cfg(all(test, unix))]
mod tests {
  use super::*;
  use crate::infra::youtube::music::MusicSearch;
  use crate::infra::youtube::site::SiteCredentials;
  use std::os::unix::fs::PermissionsExt;
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::{TcpListener, TcpStream};

  const TOKEN: &str = "tok-secret-123";

  fn listen(uri: &str, duration_ms: u32, listened_ms: u64) -> ListenRecord {
    use crate::infra::history::{HistoryItemKind, HistoryPlaybackSource};
    use chrono::Utc;
    ListenRecord {
      started_at: Utc::now(),
      ended_at: Utc::now(),
      listened_ms,
      duration_ms,
      qualified: true,
      title: "One More Time".into(),
      artists: vec!["Daft Punk".into()],
      album: String::new(),
      item_kind: HistoryItemKind::Track,
      item_id: None,
      item_uri: Some(uri.to_string()),
      context_uri: None,
      source: HistoryPlaybackSource::ExternalDevice,
      image_url: None,
    }
  }

  fn sc_job(from_uri: &str) -> Job {
    Job {
      from_uri: from_uri.to_string(),
      to: Platform::SoundCloud,
      copy: None,
      artist: "Daft Punk".into(),
      title: "One More Time".into(),
      duration_ms: 320_000,
    }
  }

  fn sc_search_json() -> String {
    json!({"entries": [{
      "id": "2366118086",
      "title": "One More Time",
      "uploader": "Daft Punk",
      "duration": 320.0,
      "webpage_url": "https://soundcloud.com/daftpunkofficialmusic/one-more-time-2",
    }]})
    .to_string()
  }

  /// A fake yt-dlp that appends each call's argv to `args.txt` and prints `stdout`.
  fn fake_ytdlp(stdout: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("stdout.txt");
    fs::write(&out, stdout).unwrap();
    let script = dir.path().join("yt-dlp");
    let body = format!(
      "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done >> '{args}'\necho '--' >> '{args}'\ncat '{out}'\n",
      args = dir.path().join("args.txt").display(),
      out = out.display(),
    );
    fs::write(&script, body).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    (dir, script.to_string_lossy().into_owned())
  }

  fn calls(dir: &tempfile::TempDir) -> String {
    fs::read_to_string(dir.path().join("args.txt")).unwrap_or_default()
  }

  fn source(ytdlp: &str, creds: SiteCredentials, music_base: &str) -> YouTubeSource {
    YouTubeSource::for_tests(ytdlp, creds, Arc::new(MusicSearch::new(music_base)))
  }

  fn soundcloud_creds() -> SiteCredentials {
    SiteCredentials::from_values(None, Some(TOKEN.into()))
  }

  fn crossfeed(source: YouTubeSource, state: &Path, api_base: &str) -> Crossfeed {
    Crossfeed {
      source,
      shared: Arc::new(Shared::default()),
      http: reqwest::Client::new(),
      api_base: api_base.to_string(),
      state_dir: state.to_path_buf(),
    }
  }

  /// A local API that answers every request with `status` and records the requests.
  async fn api_server(status: &'static str) -> (String, Arc<StdMutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let recorded = seen.clone();
    tokio::spawn(async move {
      loop {
        let Ok((mut stream, _)) = listener.accept().await else {
          break;
        };
        let request = read_request(&mut stream).await;
        recorded.lock().unwrap().push(request);
        let body = "{}";
        let response = format!(
          "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
          body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
      }
    });
    (base, seen)
  }

  async fn read_request(stream: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
      let read = stream.read(&mut chunk).await.unwrap_or(0);
      if read == 0 {
        break;
      }
      buf.extend_from_slice(&chunk[..read]);
      if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
        let length: usize = head
          .lines()
          .find_map(|line| line.strip_prefix("content-length:"))
          .and_then(|v| v.trim().parse().ok())
          .unwrap_or(0);
        if buf.len() >= end + 4 + length {
          break;
        }
      }
    }
    String::from_utf8_lossy(&buf).to_string()
  }

  #[test]
  fn a_listen_counts_only_past_thirty_seconds_and_half_heard() {
    assert!(!counts_as_listen(30_000, 30_000));
    assert!(counts_as_listen(30_001, 15_001));
    assert!(!counts_as_listen(180_000, 89_999));
    assert!(counts_as_listen(180_000, 90_000));
  }

  #[test]
  fn a_listen_is_recorded_on_its_own_platform_and_on_the_linked_copy_of_the_other() {
    let sc_uri = Site::SoundCloud
      .page_uri("https://soundcloud.com/a/b")
      .unwrap();
    let bc_uri = Site::Bandcamp
      .page_uri("https://a.bandcamp.com/track/x")
      .unwrap();
    let copies = |jobs: Vec<Job>| -> Vec<(Platform, Option<String>)> {
      jobs.into_iter().map(|job| (job.to, job.copy)).collect()
    };
    // A YouTube listen: the played video, and a search on SoundCloud.
    let yt = jobs_for(&listen("youtube:aaaaaaaaaaa", 320_000, 320_000), &[]);
    assert_eq!(yt[0].artist, "Daft Punk");
    assert_eq!(
      copies(yt),
      [
        (Platform::YouTube, Some("youtube:aaaaaaaaaaa".to_string())),
        (Platform::SoundCloud, None)
      ]
    );
    // A Bandcamp listen with linked copies marks both of them.
    let linked = ["youtube:bbbbbbbbbbb".to_string(), sc_uri.clone()];
    assert_eq!(
      copies(jobs_for(&listen(&bc_uri, 320_000, 320_000), &linked)),
      [
        (Platform::YouTube, Some("youtube:bbbbbbbbbbb".to_string())),
        (Platform::SoundCloud, Some(sc_uri))
      ]
    );
    assert!(jobs_for(&listen("youtube:aaaaaaaaaaa", 320_000, 10_000), &[]).is_empty());
    assert!(jobs_for(&listen("unknown:track:x", 320_000, 320_000), &[]).is_empty());
  }

  #[test]
  fn the_ledger_allows_one_play_per_track_per_day_up_to_the_daily_limit() {
    let mut ledger = Ledger::default();
    assert!(ledger.allows("2026-12-13", "youtube:a"));
    ledger.record("2026-12-13", "youtube:a");
    assert!(!ledger.allows("2026-12-13", "youtube:a"));
    assert!(ledger.allows("2026-12-13", "youtube:b"));
    for i in 1..DAILY_LIMIT {
      ledger.record("2026-12-13", &format!("youtube:t{i}"));
    }
    assert!(!ledger.allows("2026-12-13", "youtube:new"));
    // A new day starts with an empty count.
    assert!(ledger.allows("2026-12-14", "youtube:new"));
    ledger.record("2026-12-14", "youtube:new");
    assert_eq!(ledger.tracks, ["youtube:new"]);
  }

  #[tokio::test]
  async fn a_dry_run_matches_and_logs_but_sends_nothing() {
    let (dir, ytdlp) = fake_ytdlp(&sc_search_json());
    let (base, seen) = api_server("200 OK").await;
    let state = tempfile::tempdir().unwrap();
    let cf = crossfeed(
      source(&ytdlp, soundcloud_creds(), "http://127.0.0.1:9"),
      state.path(),
      &base,
    );
    let outcome = cf.mirror(&sc_job("youtube:aaaaaaaaaaa"), true).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(outcome.result, "dry run");
    assert!(seen.lock().unwrap().is_empty(), "a dry run sent a request");
    assert!(!state.path().join(LEDGER_FILE_NAME).exists());
    let log = fs::read_to_string(state.path().join(LOG_FILE_NAME)).unwrap();
    assert!(log.contains("\"result\":\"dry run\""), "{log}");
    assert!(log.contains("soundcloud:tracks:2366118086"), "{log}");
    assert!(!log.contains(TOKEN), "{log}");
    assert!(calls(&dir).contains("scsearch"));
  }

  #[tokio::test]
  async fn a_confident_match_posts_the_play_with_the_oauth_header_then_the_track_is_rate_limited() {
    let (_dir, ytdlp) = fake_ytdlp(&sc_search_json());
    let (base, seen) = api_server("200 OK").await;
    let state = tempfile::tempdir().unwrap();
    let cf = crossfeed(
      source(&ytdlp, soundcloud_creds(), "http://127.0.0.1:9"),
      state.path(),
      &base,
    );
    let job = sc_job("youtube:aaaaaaaaaaa");
    assert_eq!(cf.mirror(&job, false).await.result, "marked");
    let heads = seen.lock().unwrap().clone();
    assert_eq!(heads.len(), 1);
    let request = heads[0].to_ascii_lowercase();
    assert!(request.starts_with("post /me/play-history"), "{request}");
    assert!(request.contains(&format!(
      "authorization: oauth {}",
      TOKEN.to_ascii_lowercase()
    )));
    assert!(heads[0].contains(r#"{"track_urn":"soundcloud:tracks:2366118086"}"#));
    // Same track again today: no second request.
    assert_eq!(cf.mirror(&job, false).await.result, "rate limited");
    assert_eq!(seen.lock().unwrap().len(), 1);
    let log = fs::read_to_string(state.path().join(LOG_FILE_NAME)).unwrap();
    assert_eq!(log.lines().count(), 2);
    assert!(!log.contains(TOKEN), "{log}");
  }

  #[tokio::test]
  async fn five_failed_posts_switch_soundcloud_off_with_a_notice_and_no_more_requests() {
    let (_dir, ytdlp) = fake_ytdlp(&sc_search_json());
    let (base, seen) = api_server("500 Internal Server Error").await;
    let state = tempfile::tempdir().unwrap();
    let cf = crossfeed(
      source(&ytdlp, soundcloud_creds(), "http://127.0.0.1:9"),
      state.path(),
      &base,
    );
    for i in 1..=4 {
      let job = sc_job(&format!("youtube:track{i:07}"));
      let outcome = cf.mirror(&job, false).await;
      assert_eq!(outcome.result, "failed");
      assert!(!outcome.soundcloud_switched_off);
    }
    let fifth = cf.mirror(&sc_job("youtube:track0000005"), false).await;
    assert_eq!(fifth.result, "failed");
    assert!(fifth.soundcloud_switched_off);
    let after = cf.mirror(&sc_job("youtube:track0000006"), false).await;
    assert_eq!(after.result, "soundcloud switched off");
    assert!(!after.soundcloud_switched_off);
    assert_eq!(seen.lock().unwrap().len(), 5);
  }

  #[tokio::test]
  async fn without_a_youtube_sign_in_no_mark_is_run_and_the_listen_is_skipped() {
    let (dir, ytdlp) = fake_ytdlp("");
    let state = tempfile::tempdir().unwrap();
    let cf = crossfeed(
      source(&ytdlp, SiteCredentials::default(), "http://127.0.0.1:9"),
      state.path(),
      "http://127.0.0.1:9",
    );
    let sc_uri = Site::SoundCloud
      .page_uri("https://soundcloud.com/a/b")
      .unwrap();
    let job = Job {
      from_uri: sc_uri,
      to: Platform::YouTube,
      copy: None,
      artist: "A".into(),
      title: "B".into(),
      duration_ms: 200_000,
    };
    assert_eq!(cf.mirror(&job, false).await.result, "no youtube sign-in");
    assert!(calls(&dir).is_empty());
  }

  #[tokio::test]
  async fn a_youtube_match_is_marked_watched_with_the_cookies_file_and_simulate() {
    let (dir, ytdlp) = fake_ytdlp("");
    let (music, music_handle) = crate::infra::youtube::music::tests::serve(vec![(
      "200 OK",
      "application/json",
      crate::infra::youtube::music::tests::FIXTURE,
    )])
    .await;
    let cookies = dir.path().join("cookies.txt");
    fs::write(&cookies, "# Netscape HTTP Cookie File\n").unwrap();
    let creds = SiteCredentials::from_values(Some(cookies.to_string_lossy().into_owned()), None);
    let state = tempfile::tempdir().unwrap();
    let cf = crossfeed(
      source(&ytdlp, creds, &music),
      state.path(),
      "http://127.0.0.1:9",
    );
    let sc_uri = Site::SoundCloud
      .page_uri("https://soundcloud.com/a/b")
      .unwrap();
    let job = Job {
      from_uri: sc_uri,
      to: Platform::YouTube,
      copy: None,
      artist: "Artist A".into(),
      title: "Song One".into(),
      duration_ms: 117_000,
    };
    let outcome = cf.mirror(&job, false).await;
    music_handle.await.unwrap();
    assert_eq!(outcome.result, "marked");
    let argv = calls(&dir);
    assert!(argv.contains("--mark-watched"), "{argv}");
    assert!(argv.contains("--simulate"), "{argv}");
    assert!(argv.contains("--cookies"), "{argv}");
    assert!(
      argv.contains(&cookies.to_string_lossy().into_owned()),
      "{argv}"
    );
    assert!(
      argv.contains("https://www.youtube.com/watch?v=fixtureVid1"),
      "{argv}"
    );
  }
}
