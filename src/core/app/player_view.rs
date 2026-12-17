//! The Player view's track actions: the preview of a track chosen on another screen, its
//! 30-second sample, the web page of a copy, re-matching the copies of the playing track, and the
//! last playback error. The cross-playlist file is kept here as well, so the Player view never
//! reads the disk while it draws.

use super::*;

/// How long a preview's sample plays before it stops by itself.
pub const SAMPLE_SECONDS: u64 = 30;

/// A running sample of the previewed track.
#[derive(Debug)]
pub struct PlayerSample {
  /// The sample's number; a sample that ends after a newer one started changes nothing.
  pub id: u64,
  /// Whether the main playback was playing when the sample began, so it resumes afterwards.
  pub resume_main: bool,
  /// Set by Esc or `v`; the sample's task stops its player when it sees the flag.
  pub stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
  /// When the sample's audio began; `None` while the stream is still being resolved.
  pub started: Option<Instant>,
}

/// Whether a copy's URI can be sampled: a YouTube, SoundCloud or Bandcamp copy the yt-dlp
/// stream lookup understands.
#[cfg(feature = "youtube")]
fn sample_copy_ok(uri: &str) -> bool {
  crate::infra::youtube::site::Site::target_from_uri(uri).is_ok()
}

#[cfg(not(feature = "youtube"))]
fn sample_copy_ok(_uri: &str) -> bool {
  false
}

/// The web page of a copy, when its site has one.
#[cfg(feature = "youtube")]
fn page_url(uri: &str) -> Option<String> {
  let (site, target) = crate::infra::youtube::site::Site::target_from_uri(uri).ok()?;
  site.watch_url(&target).ok()
}

#[cfg(not(feature = "youtube"))]
fn page_url(_uri: &str) -> Option<String> {
  None
}

/// A play queue item as the track the Player view shows. Its URI is the copy that plays.
pub fn track_for_queue_item(item: &crate::core::engine::QueueItem) -> TrackInfo {
  TrackInfo {
    uri: Some(item.uri.clone()),
    name: item.title.clone(),
    artists: if item.artist.is_empty() {
      Vec::new()
    } else {
      vec![item.artist.clone()]
    },
    album: String::new(),
    duration_ms: item.duration_ms.unwrap_or(0),
    generated_name: None,
    is_playable: true,
    id: None,
    album_id: None,
    artist_refs: vec![],
    is_local: false,
    track_number: 0,
    explicit: false,
    image_url: None,
    release_date: None,
  }
}

impl App {
  /// The most recent playback failure, for the Player view's "Last error" line.
  pub fn last_playback_error(&self) -> Option<&str> {
    self.last_playback_error.as_deref()
  }

  /// Records the latest playback failure, or clears it with `None`.
  pub fn set_last_playback_error(&mut self, error: Option<String>) {
    self.last_playback_error = error;
  }

  /// The track the Player view shows instead of the playing one, while a preview is open.
  pub(crate) fn player_preview(&self) -> Option<&TrackInfo> {
    self.player_preview.as_ref()
  }

  /// The sample of the previewed track, while one is running.
  pub(crate) fn player_sample(&self) -> Option<&PlayerSample> {
    self.player_sample.as_ref()
  }

  /// The cross-playlist file as the tick last read it.
  pub(crate) fn cross_file(&self) -> &crate::core::cross_playlists::CrossFile {
    &self.cross_file
  }

  /// Shows `track` on the Player view, in place of the playing track, until the view is left.
  pub(crate) fn open_player_preview(&mut self, track: TrackInfo) {
    self.switch_view(View::Player);
    self.player_preview = Some(track);
  }

  /// The preview ends: its sample stops and the Player view shows the playing track again.
  pub(crate) fn close_player_preview(&mut self) {
    self.stop_player_sample();
    self.player_preview = None;
  }

  /// Sets the stop flag of the running sample. Its task stops the player and resumes the main
  /// playback; nothing here waits for that.
  pub(crate) fn stop_player_sample(&mut self) {
    if let Some(sample) = self.player_sample.as_ref() {
      sample.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
  }

  /// `v` in a preview: plays the 30-second sample of `track`, or stops the sample that plays.
  /// The main playback pauses while the sample plays.
  pub(crate) fn toggle_player_sample(&mut self, track: &TrackInfo) {
    if self.player_sample.is_some() {
      self.stop_player_sample();
      return;
    }
    let Some(uri) = track.uri.clone().filter(|uri| sample_copy_ok(uri)) else {
      let message = self.strings().screens.player_no_copy_to_sample;
      self.set_status_message(message, 3);
      return;
    };
    if !crate::infra::audio::mpv_enabled() {
      let message = self.strings().screens.player_sample_needs_mpv;
      self.set_status_message(message, 4);
      return;
    }
    let resume_main = crate::infra::media_metadata::current_playback_snapshot(self)
      .is_some_and(|snapshot| snapshot.is_playing);
    if resume_main {
      self.apply(crate::core::action::Action::Pause);
    }
    self.player_sample_count += 1;
    let id = self.player_sample_count;
    self.player_sample = Some(PlayerSample {
      id,
      resume_main,
      stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
      started: None,
    });
    self.dispatch(IoEvent::StartPlayerSample { id, uri });
  }

  /// The stop flag of sample `id`, while that sample is still the current one.
  pub(crate) fn player_sample_stop(
    &self,
    id: u64,
  ) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
    self
      .player_sample
      .as_ref()
      .filter(|sample| sample.id == id)
      .map(|sample| std::sync::Arc::clone(&sample.stop))
  }

  /// Sample `id` has its audio playing: the sample's length starts to count now.
  pub(crate) fn player_sample_started(&mut self, id: u64) {
    if let Some(sample) = self.player_sample.as_mut().filter(|sample| sample.id == id) {
      sample.started = Some(Instant::now());
    }
  }

  /// Sample `id` has ended, by its length, by a stop, or by a failure. Its state goes, and the
  /// main playback resumes when it was playing before the sample.
  pub(crate) fn finish_player_sample(&mut self, id: u64) {
    let resume = match self.player_sample.as_ref() {
      Some(sample) if sample.id == id => sample.resume_main,
      _ => return,
    };
    self.player_sample = None;
    if resume {
      self.apply(crate::core::action::Action::Play);
    }
  }

  /// Opens the web page of a copy in the browser. The spawn is detached: nothing waits for the
  /// browser.
  pub(crate) fn open_track_page(&mut self, uri: Option<&str>) {
    let Some(url) = uri.and_then(page_url) else {
      let message = self.strings().screens.player_no_web_page;
      self.set_status_message(message, 3);
      return;
    };
    match open::that_detached(&url) {
      Ok(()) => {
        let message = self.strings().screens.player_page_opened;
        self.set_status_message(message, 3);
      }
      Err(error) => self.set_error_status_message(format!("{error}"), 4),
    }
  }

  /// `r` on the Player view: looks the copies of the playing track up again in every Playlist
  /// that holds it, through the same background lookup the Save overlay starts.
  pub(crate) fn rematch_player_track(
    &mut self,
    uri: Option<String>,
    artist: String,
    title: String,
    duration_ms: Option<u64>,
  ) {
    let uris: Vec<&str> = uri.iter().map(String::as_str).collect();
    let names =
      crate::core::cross_playlists::playlists_holding(&self.cross_file, &uris, &artist, &title);
    if names.is_empty() {
      let message = self.strings().screens.player_not_in_playlist;
      self.set_status_message(message, 4);
      return;
    }
    let text = crate::core::i18n::format_template(
      self.strings().screens.player_rematch_started,
      &[("count", &names.len().to_string())],
    );
    for name in names {
      self.copy_lookups.push(CopyLookup {
        playlist: name.clone(),
        artist: artist.clone(),
        title: title.clone(),
      });
      self.dispatch(IoEvent::FillCrossCopies {
        playlist: name,
        artist: artist.clone(),
        title: title.clone(),
        duration_ms,
      });
    }
    self.set_status_message(text, 4);
  }

  /// Re-reads the cross-playlist file when it changed on disk since the last read. The tick
  /// calls this, so a draw never reads the disk.
  pub(crate) fn refresh_cross_file_cache(&mut self) {
    let Ok(path) = crate::core::cross_playlists::store::default_path() else {
      return;
    };
    let stamp = std::fs::metadata(&path)
      .and_then(|meta| meta.modified())
      .ok();
    if stamp == self.cross_file_stamp {
      return;
    }
    self.cross_file_stamp = stamp;
    self.cross_file = crate::core::cross_playlists::store::load(&path).unwrap_or_default();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;

  fn track(uri: Option<&str>, name: &str) -> TrackInfo {
    TrackInfo {
      uri: uri.map(str::to_string),
      name: name.to_string(),
      artists: vec!["Artist".to_string()],
      album: String::new(),
      duration_ms: 200_000,
      generated_name: None,
      is_playable: uri.is_some(),
      id: None,
      album_id: None,
      artist_refs: vec![],
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    }
  }

  #[test]
  fn a_preview_opens_the_player_view_and_closing_it_clears_the_preview() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), None);
    app.open_player_preview(track(Some("youtube:abc"), "Preview me"));
    assert_eq!(app.current_view(), View::Player);
    assert_eq!(
      app.player_preview().map(|t| t.name.as_str()),
      Some("Preview me")
    );
    app.close_player_preview();
    assert!(app.player_preview().is_none());
  }

  #[test]
  fn leaving_the_player_view_clears_the_preview() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), None);
    app.open_player_preview(track(Some("youtube:abc"), "Preview me"));
    app.switch_view(View::Queue);
    assert!(app.player_preview().is_none());
  }

  #[test]
  fn esc_leaves_the_preview_and_clears_it() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), None);
    app.open_player_preview(track(Some("youtube:abc"), "Preview me"));
    crate::tui::handlers::handle_escape(&mut app);
    assert_eq!(app.current_view(), View::Home);
    assert!(app.player_preview().is_none());
  }

  #[test]
  fn a_finished_sample_resumes_nothing_when_a_newer_sample_replaced_it() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), None);
    app.player_sample = Some(PlayerSample {
      id: 2,
      resume_main: false,
      stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
      started: None,
    });
    app.finish_player_sample(1);
    assert_eq!(app.player_sample().map(|s| s.id), Some(2));
    app.finish_player_sample(2);
    assert!(app.player_sample().is_none());
  }

  #[test]
  fn a_track_without_a_page_says_so_without_opening_anything() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), None);
    app.open_track_page(None);
    assert_eq!(
      app.status_message(),
      Some(app.strings().screens.player_no_web_page)
    );
  }
}
