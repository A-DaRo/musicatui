//! The Player view's track actions: the preview of a track chosen on another screen, its
//! 30-second sample, the web page of a copy, re-matching the copies of the playing track, and the
//! last playback error. The cross-playlist file is kept here as well, so the Player view never
//! reads the disk while it draws.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use super::*;

/// How long a preview's sample plays before it stops by itself.
pub const SAMPLE_SECONDS: u64 = 30;

/// The most artwork addresses kept for the cover lookup before the record starts again.
const TRACK_ART_LIMIT: usize = 512;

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

/// The opener's site id of a copy and its web page, when its site has one.
#[cfg(feature = "youtube")]
pub(super) fn page_target(uri: &str) -> Option<(&'static str, String)> {
  let (site, target) = crate::infra::youtube::site::Site::target_from_uri(uri).ok()?;
  let id = match crate::core::cross_playlists::candidate_site_for_uri(uri)? {
    crate::core::cross_playlists::CandidateSite::YouTube => "youtube",
    crate::core::cross_playlists::CandidateSite::SoundCloud => "soundcloud",
    crate::core::cross_playlists::CandidateSite::Bandcamp => "bandcamp",
  };
  Some((id, site.watch_url(&target).ok()?))
}

#[cfg(not(feature = "youtube"))]
pub(super) fn page_target(_uri: &str) -> Option<(&'static str, String)> {
  None
}

/// A page opening in progress: the opener's outcome, and the text shown when it opened.
pub struct WebOpenWait {
  pub outcome: std::sync::mpsc::Receiver<Result<(), String>>,
  pub opened: String,
}

/// The track the Player's find chooser is open for: what the web apps search for, and the copy the
/// track played when the chooser opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerFind {
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
  pub uri: Option<String>,
}

/// A re-match of the playing track: the Playlists whose copy lookup has not ended yet, and what
/// the finished lookups found so far.
#[derive(Debug)]
pub struct PlayerRematch {
  pub artist: String,
  pub title: String,
  pub waiting: Vec<String>,
  pub found: usize,
  pub failure: Option<String>,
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
    self.remember_track_art(&track);
    self.switch_view(View::Player);
    self.player_preview = Some(track);
  }

  /// The preview ends: its sample stops and the Player view shows the playing track again.
  pub(crate) fn close_player_preview(&mut self) {
    self.view.player_copy_cursor = None;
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
  pub(crate) fn finish_player_sample(&mut self, id: u64, yielded: bool) {
    let resume = match self.player_sample.as_ref() {
      // A sample that main playback silenced leaves the main playback to whatever started it.
      Some(sample) if sample.id == id => sample.resume_main && !yielded,
      _ => return,
    };
    self.player_sample = None;
    if resume {
      self.apply(crate::core::action::Action::Play);
    }
  }

  /// Opens the web page of a copy through the configured opener. The outcome arrives later on
  /// the opener's channel and is shown by [`App::drain_web_open_results`].
  /// How many page openings still wait for their outcome.
  #[cfg(test)]
  pub(crate) fn web_opens_pending(&self) -> usize {
    self.web_open_waits.len()
  }

  pub(crate) fn open_track_page(&mut self, uri: Option<&str>) {
    let Some((site, url)) = uri.and_then(page_target) else {
      let message = self.strings().screens.player_no_web_page;
      self.set_status_message(message, 3);
      return;
    };
    let behavior = &self.user_config.behavior;
    let outcome = crate::core::web_open::open_page(
      &behavior.web_open,
      &behavior.web_open_profile,
      &behavior.web_open_browser,
      &behavior.web_open_command,
      site,
      &url,
    );
    let opened = self.strings().screens.player_page_opened.to_string();
    self.web_open_waits.push(WebOpenWait { outcome, opened });
  }

  /// Shows the outcome of every page opening that has finished: the success text, or the error.
  pub(crate) fn drain_web_open_results(&mut self) {
    let mut finished = Vec::new();
    self
      .web_open_waits
      .retain(|wait| match wait.outcome.try_recv() {
        Ok(result) => {
          finished.push((result, wait.opened.clone()));
          false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => true,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
      });
    for (result, opened) in finished {
      match result {
        Ok(()) => self.set_status_message(opened, 3),
        Err(reason) => {
          let template = self.strings().screens.player_open_failed;
          let message = crate::core::i18n::format_template(template, &[("reason", &reason)]);
          self.set_error_status_message(message, 5);
        }
      }
    }
  }

  /// `r` on the Player view: looks the copies of the playing track up again in every Playlist
  /// that holds it, through the same background lookup the Save overlay starts. The outcome
  /// is reported by [`App::note_player_rematch_lookup`] once every Playlist has finished.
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
    let text = self.strings().screens.player_rematch_started.to_string();
    self.player_rematch = Some(PlayerRematch {
      artist: artist.clone(),
      title: title.clone(),
      waiting: names.clone(),
      found: 0,
      failure: None,
    });
    for name in names {
      self
        .copy_lookups
        .push(CopyLookup::new(name.clone(), artist.clone(), title.clone()));
      self.dispatch(IoEvent::FillCrossCopies {
        playlist: name,
        artist: artist.clone(),
        title: title.clone(),
        duration_ms,
      });
    }
    self.set_status_message(text, 4);
  }

  /// One Playlist's copy lookup of a re-match has ended with `found` copies, or with `failure`
  /// when every search failed. Returns whether the lookup belonged to a re-match; when the last
  /// Playlist reports, the status says how many copies matched, or why the re-match failed.
  pub(crate) fn note_player_rematch_lookup(
    &mut self,
    playlist: &str,
    artist: &str,
    title: &str,
    found: usize,
    failure: Option<String>,
  ) -> bool {
    let Some(rematch) = self.player_rematch.as_mut() else {
      return false;
    };
    if rematch.artist != artist || rematch.title != title {
      return false;
    }
    let Some(index) = rematch.waiting.iter().position(|name| name == playlist) else {
      return false;
    };
    rematch.waiting.remove(index);
    rematch.found += found;
    if failure.is_some() {
      rematch.failure = failure;
    }
    if !rematch.waiting.is_empty() {
      return true;
    }
    let Some(done) = self.player_rematch.take() else {
      return true;
    };
    if done.found == 0 {
      if let Some(reason) = done.failure {
        let template = self.strings().screens.player_rematch_failed;
        let message = crate::core::i18n::format_template(template, &[("reason", &reason)]);
        self.set_error_status_message(message, 6);
        return true;
      }
    }
    let template = self.strings().screens.player_copies_matched;
    let message =
      crate::core::i18n::format_template(template, &[("count", &done.found.to_string())]);
    self.set_status_message(message, 6);
    true
  }

  /// Clears the cached cross-playlist stamp so the next refresh re-reads disk.
  pub(crate) fn invalidate_cross_file_cache(&mut self) {
    self.cross_file_stamp = None;
    self.cross_file_loaded = false;
    self.home_playlists_stamp = None;
  }

  /// Re-reads the cross-playlist file when it changed on disk since the last read. The tick
  /// calls this, so a draw never reads the disk. Returns whether the file was reloaded.
  pub(crate) fn refresh_cross_file_cache(&mut self) -> bool {
    let Ok(path) = crate::core::cross_playlists::store::default_path() else {
      return false;
    };
    let stamp = std::fs::metadata(&path)
      .ok()
      .and_then(|meta| meta.modified().ok().map(|mtime| (mtime, meta.len())));
    if self.cross_file_loaded && stamp == self.cross_file_stamp {
      return false;
    }
    self.cross_file_stamp = stamp;
    self.cross_file_loaded = true;
    self.cross_file = crate::core::cross_playlists::store::load(&path).unwrap_or_default();
    self.home_playlists_stamp = None;
    self.recount_home_plays();
    true
  }

  /// Ensures `self.cross_file` is up to date with disk (stat only when unchanged) and returns it.
  pub(crate) fn cached_cross_file(
    &mut self,
  ) -> anyhow::Result<&crate::core::cross_playlists::CrossFile> {
    let path = crate::core::cross_playlists::store::default_path()?;
    let stamp = std::fs::metadata(&path)
      .ok()
      .and_then(|meta| meta.modified().ok().map(|mtime| (mtime, meta.len())));
    if !self.cross_file_loaded || stamp != self.cross_file_stamp {
      let file = crate::core::cross_playlists::store::load(&path)?;
      self.cross_file_stamp = stamp;
      self.cross_file_loaded = true;
      self.cross_file = file;
      self.home_playlists_stamp = None;
      self.recount_home_plays();
    }
    Ok(&self.cross_file)
  }
}

impl App {
  /// The track the find chooser is open for, while the chooser is up.
  pub(crate) fn player_find(&self) -> Option<&PlayerFind> {
    self.player_find.as_ref()
  }

  /// `f` on the Player view: opens the chooser that picks the web app to search for the track.
  pub(crate) fn open_player_find(&mut self, track: PlayerFind) {
    let prompt = self.strings().screens.player_find_prompt.to_string();
    self.player_find = Some(track);
    self.set_status_message(prompt, 600);
  }

  /// Esc in the chooser: nothing is searched, and the prompt goes.
  pub(crate) fn cancel_player_find(&mut self) {
    if self.player_find.take().is_some() {
      self.clear_status_message();
    }
  }

  /// A site key in the chooser: records the waiting track for `musicatui cross match`, then opens
  /// the site's search for it through the configured opener.
  pub(crate) fn choose_player_find_site(
    &mut self,
    site: crate::core::cross_playlists::CandidateSite,
  ) {
    let Some(track) = self.player_find.take() else {
      return;
    };
    let Some(path) = crate::core::pending_match::path() else {
      let template = self.strings().screens.player_find_save_failed;
      let message = crate::core::i18n::format_template(template, &[("reason", "no state folder")]);
      self.set_error_status_message(message, 5);
      return;
    };
    let pending = crate::core::pending_match::PendingMatch {
      artist: track.artist.clone(),
      title: track.title.clone(),
      duration_ms: track.duration_ms,
      uri: track.uri,
      site: crate::core::pending_match::site_id(site).to_string(),
      created_at: chrono::Utc::now(),
    };
    if let Err(error) = crate::core::pending_match::save(&path, &pending) {
      let template = self.strings().screens.player_find_save_failed;
      let reason = format!("{error:#}");
      let message = crate::core::i18n::format_template(template, &[("reason", &reason)]);
      self.set_error_status_message(message, 5);
      return;
    }
    let url = crate::core::pending_match::search_url(site, &track.artist, &track.title);
    let behavior = &self.user_config.behavior;
    let outcome = crate::core::web_open::open_page(
      &behavior.web_open,
      &behavior.web_open_profile,
      &behavior.web_open_browser,
      &behavior.web_open_command,
      crate::core::pending_match::site_id(site),
      &url,
    );
    let template = self.strings().screens.player_find_pick;
    let opened = crate::core::i18n::format_template(
      template,
      &[("site", crate::core::pending_match::site_name(site))],
    );
    self.web_open_waits.push(WebOpenWait { outcome, opened });
  }
}

impl App {
  /// Remembers the artwork address of a track the user picked (played, queued or previewed), so
  /// the cover lookup finds it whichever queue entry plays the track later.
  pub(crate) fn remember_track_art(&mut self, track: &TrackInfo) {
    let (Some(uri), Some(image)) = (track.uri.as_ref(), track.image_url.as_ref()) else {
      return;
    };
    if self.track_art.len() >= TRACK_ART_LIMIT {
      self.track_art.clear();
    }
    self.track_art.insert(uri.clone(), image.clone());
  }

  /// The artwork address of a track URI: one the user picked, or the one a visible search row
  /// carries.
  pub(crate) fn known_track_art(&self, uri: &str) -> Option<String> {
    self.track_art.get(uri).cloned().or_else(|| {
      self
        .multi_search_rows()
        .into_iter()
        .find(|track| track.uri.as_deref() == Some(uri))
        .and_then(|track| track.image_url.clone())
    })
  }
}

/// Whether a lookup answer applies: it must belong to the newest lookup, and to the same URI.
/// Anything older was overtaken by a later track, and is dropped.
pub(crate) fn track_art_answer_applies(
  pending: Option<&(u64, String)>,
  generation: u64,
  uri: &str,
) -> bool {
  matches!(pending, Some((current, pending_uri)) if *current == generation && pending_uri == uri)
}

impl App {
  /// Starts the cover lookup of a Bandcamp or SoundCloud track whose cover the app has nowhere.
  /// Returns whether a lookup was started: none starts for another site, for a track already
  /// known, for a track whose lookup is running, or for one that found no cover this session.
  pub(crate) fn request_track_art(&mut self, uri: &str) -> bool {
    let wanted = matches!(
      crate::core::cross_playlists::candidate_site_for_uri(uri),
      Some(
        crate::core::cross_playlists::CandidateSite::Bandcamp
          | crate::core::cross_playlists::CandidateSite::SoundCloud
      )
    );
    if !wanted
      || self.track_art.contains_key(uri)
      || self.track_art_misses.contains(uri)
      || self
        .track_art_pending
        .as_ref()
        .is_some_and(|(_, pending)| pending == uri)
    {
      return false;
    }
    self.track_art_generation += 1;
    let generation = self.track_art_generation;
    self.track_art_pending = Some((generation, uri.to_string()));
    self.dispatch_without_spinner(IoEvent::ResolveTrackArt {
      uri: uri.to_string(),
      generation,
    });
    true
  }

  /// A cover lookup has answered. An answer that does not apply is dropped; one that does is
  /// kept under its URI, or remembered as a miss when the page had no cover.
  pub(crate) fn finish_track_art(&mut self, generation: u64, uri: &str, art: Option<String>) {
    if !track_art_answer_applies(self.track_art_pending.as_ref(), generation, uri) {
      return;
    }
    self.track_art_pending = None;
    match art {
      Some(url) => {
        if self.track_art.len() >= TRACK_ART_LIMIT {
          self.track_art.clear();
        }
        self.track_art.insert(uri.to_string(), url);
      }
      None => {
        self.track_art_misses.insert(uri.to_string());
      }
    }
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
    let mut app = App::new(tx, UserConfig::new());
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
    let mut app = App::new(tx, UserConfig::new());
    app.open_player_preview(track(Some("youtube:abc"), "Preview me"));
    app.switch_view(View::Queue);
    assert!(app.player_preview().is_none());
  }

  #[test]
  fn esc_leaves_the_preview_and_clears_it() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.open_player_preview(track(Some("youtube:abc"), "Preview me"));
    app.go_back();
    assert_eq!(app.current_view(), View::Home);
    assert!(app.player_preview().is_none());
  }

  #[test]
  fn a_finished_sample_resumes_nothing_when_a_newer_sample_replaced_it() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.player_sample = Some(PlayerSample {
      id: 2,
      resume_main: false,
      stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
      started: None,
    });
    app.finish_player_sample(1, false);
    assert_eq!(app.player_sample().map(|s| s.id), Some(2));
    app.finish_player_sample(2, false);
    assert!(app.player_sample().is_none());
  }

  #[test]
  fn a_track_without_a_page_says_so_without_opening_anything() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.open_track_page(None);
    assert_eq!(
      app.status_message(),
      Some(app.strings().screens.player_no_web_page)
    );
  }

  fn rematch(waiting: &[&str]) -> PlayerRematch {
    PlayerRematch {
      artist: "Lone".into(),
      title: "Airglow".into(),
      waiting: waiting.iter().map(|name| name.to_string()).collect(),
      found: 0,
      failure: None,
    }
  }

  #[test]
  fn a_rematch_reports_how_many_copies_matched_when_its_last_playlist_ends() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.player_rematch = Some(rematch(&["Late", "Liked"]));
    assert!(app.note_player_rematch_lookup("Late", "Lone", "Airglow", 2, None));
    assert_eq!(app.status_message(), None);
    assert!(app.note_player_rematch_lookup("Liked", "Lone", "Airglow", 0, None));
    assert_eq!(app.status_message(), Some("Copies matched: 2"));
    assert!(!app.status_message_is_error());
    assert!(app.player_rematch.is_none());
  }

  #[test]
  fn a_rematch_whose_searches_all_failed_says_why_as_an_error() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.player_rematch = Some(rematch(&["Late"]));
    assert!(app.note_player_rematch_lookup("Late", "Lone", "Airglow", 0, Some("offline".into())));
    assert_eq!(app.status_message(), Some("Re-match failed: offline"));
    assert!(app.status_message_is_error());
  }

  #[test]
  fn a_lookup_for_another_entry_is_not_a_rematch_step() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.player_rematch = Some(rematch(&["Late"]));
    assert!(!app.note_player_rematch_lookup("Late", "Other", "Song", 1, None));
    assert!(!app.note_player_rematch_lookup("Elsewhere", "Lone", "Airglow", 1, None));
    assert!(app.player_rematch.is_some());
  }

  #[test]
  fn a_finished_page_opening_shows_its_error_and_its_success() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    let (failed_tx, failed_rx) = std::sync::mpsc::channel();
    failed_tx
      .send(Err("xdg-open: not found".to_string()))
      .unwrap();
    app.web_open_waits.push(WebOpenWait {
      outcome: failed_rx,
      opened: "Opened".into(),
    });
    app.drain_web_open_results();
    assert_eq!(
      app.status_message(),
      Some("Cannot open the page: xdg-open: not found")
    );
    assert!(app.status_message_is_error());
    assert!(app.web_open_waits.is_empty());

    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    let (ok_tx, ok_rx) = std::sync::mpsc::channel();
    ok_tx.send(Ok(())).unwrap();
    app.web_open_waits.push(WebOpenWait {
      outcome: ok_rx,
      opened: "Opened the track's page in the browser".into(),
    });
    app.drain_web_open_results();
    assert_eq!(
      app.status_message(),
      Some("Opened the track's page in the browser")
    );
    assert!(!app.status_message_is_error());
  }

  #[test]
  fn a_late_cover_answer_for_an_earlier_track_is_ignored() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    let a = "bandcamp:https://nosdam.bandcamp.com/track/sisters";
    let b = "soundcloud:https://soundcloud.com/forss/flickermood";
    assert!(app.request_track_art(a));
    assert!(app.request_track_art(b));
    assert!(matches!(
      rx.try_recv(),
      Ok(IoEvent::ResolveTrackArt { generation: 1, .. })
    ));
    // The answer for A arrives after B became the current lookup: it does not apply.
    app.finish_track_art(1, a, Some("https://f4.bcbits.com/img/a1_10.jpg".into()));
    assert!(app.track_art.get(a).is_none());
    assert!(app.track_art_pending.is_some());
    app.finish_track_art(
      2,
      b,
      Some("https://i1.sndcdn.com/artworks-x-t500x500.jpg".into()),
    );
    assert_eq!(
      app.track_art.get(b).map(String::as_str),
      Some("https://i1.sndcdn.com/artworks-x-t500x500.jpg")
    );
    assert!(app.track_art_pending.is_none());
  }

  #[test]
  fn a_track_without_a_cover_is_not_looked_up_again_this_session() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    let uri = "bandcamp:https://nosdam.bandcamp.com/track/center";
    assert!(app.request_track_art(uri));
    // A second request while the first runs starts nothing.
    assert!(!app.request_track_art(uri));
    app.finish_track_art(1, uri, None);
    assert!(!app.request_track_art(uri));
  }

  #[test]
  fn only_bandcamp_and_soundcloud_tracks_get_a_lookup() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    assert!(!app.request_track_art("youtube:dQw4w9WgXcQ"));
    assert!(!app.request_track_art("unknown:track:abc"));
    assert!(app.track_art_pending.is_none());
  }
}
