//! Likes: the built-in Liked playlist, and the state the Player view shows after a like. A like
//! always lands in the Liked playlist of the cross-playlist file; the platform call for the copy
//! that plays runs afterwards and reports back through [`App::finish_platform_like`].

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use super::*;
use crate::core::cross_playlists::{
  candidate_site_for_uri, liked_bandcamp_album_wishlisted, store, toggle_liked, LIKED_PLAYLIST,
};
use crate::core::plugin_api::TrackInfo;

/// Why a like stayed on this machine only. The text carries the platform's own reason (its error
/// text and HTTP status) when it gave one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LikeReason {
  /// The shown track has no copy on a platform musicatui can like on.
  NoPlatformCopy,
  /// The platform's sign-in is missing.
  NotSignedIn,
  /// The platform answered with a refusal.
  Refused(String),
  /// The request failed for another reason, such as a timeout or a network error.
  Failed(String),
}

/// What the platform call for a copy ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LikeOutcome {
  Synced,
  /// The copy was wishlisted through its album, because the track is sold only with it.
  SyncedAlbum,
  LocalOnly(LikeReason),
}

/// Where the platform side of a like stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LikeReport {
  Pending,
  Synced,
  SyncedAlbum,
  LocalOnly(LikeReason),
}

/// The last like of a track, as the Player view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LikeState {
  pub uri: Option<String>,
  pub title: String,
  pub report: LikeReport,
}

/// The track a like applies to: the copy that plays or is shown, and the metadata the Liked
/// entry keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LikeTarget {
  pub uri: Option<String>,
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
}

impl LikeTarget {
  /// The target of a track shown on the Player view or listed on another screen.
  pub fn from_track(track: &TrackInfo) -> Self {
    LikeTarget {
      uri: track.uri.clone(),
      artist: track.artists.join(", "),
      title: track.name.clone(),
      duration_ms: (track.duration_ms > 0).then_some(track.duration_ms),
    }
  }
}

impl App {
  /// The last like, for the Player view.
  pub(crate) fn like_state(&self) -> Option<&LikeState> {
    self.like_state.as_ref()
  }

  /// Likes the track, or unlikes it when it is already in Liked. The local change happens here;
  /// the platform call for the copy follows as an IoEvent.
  pub(crate) fn toggle_like(&mut self, target: LikeTarget) {
    let path = match store::default_path() {
      Ok(path) => path,
      Err(error) => {
        self.set_error_status_message(format!("Cannot like: {error:#}"), 6);
        return;
      }
    };
    // Read before the toggle: a removal takes the entry, and with it the album's mark.
    let album_wishlisted = target
      .uri
      .as_deref()
      .is_some_and(|uri| liked_bandcamp_album_wishlisted(&path, uri));
    let liked = match toggle_liked(
      &path,
      &target.artist,
      &target.title,
      target.duration_ms,
      target.uri.as_deref(),
    ) {
      Ok(liked) => liked,
      Err(error) => {
        self.set_error_status_message(format!("Cannot like: {error:#}"), 6);
        return;
      }
    };

    self.reload_home_playlists();
    if liked {
      self.offline_entry_added(LIKED_PLAYLIST);
    }
    if self
      .playlist_detail
      .as_ref()
      .is_some_and(|detail| detail.name == LIKED_PLAYLIST)
    {
      self.reload_playlist_detail_keeping_cursor(LIKED_PLAYLIST);
    }

    let on_platform = target
      .uri
      .as_deref()
      .filter(|uri| candidate_site_for_uri(uri).is_some());
    let report = match on_platform {
      Some(_) => LikeReport::Pending,
      None => LikeReport::LocalOnly(LikeReason::NoPlatformCopy),
    };
    if let (Some(uri), LikeReport::Pending) = (on_platform, &report) {
      self.dispatch(IoEvent::SetPlatformLike {
        uri: uri.to_string(),
        liked,
        album_wishlisted,
      });
    }
    // Mirror likes/unlikes to ListenBrainz love feedback when a recording MBID is known.
    let mbid_key = lb_track_key(&target.artist, &target.title);
    if let Some(mbid) = self.listenbrainz.known_mbids.get(&mbid_key).cloned() {
      self.sync_listenbrainz_love(&mbid, liked);
    }
    if liked && on_platform.is_some() && self.user_config.behavior.auto_cross_link {
      if let Some(entry) = self.cross_file().playlist(LIKED_PLAYLIST).and_then(|list| {
        list
          .find_same_track(&target.artist, &target.title)
          .map(|i| list.entries[i].clone())
      }) {
        self.start_copy_lookups(LIKED_PLAYLIST, &entry);
      }
    }

    let strings = &self.strings().screens;
    let text = if liked {
      crate::core::i18n::format_template(strings.player_like_added, &[("title", &target.title)])
    } else {
      crate::core::i18n::format_template(strings.player_like_removed, &[("title", &target.title)])
    };
    self.like_state = Some(LikeState {
      uri: target.uri,
      title: target.title,
      report,
    });
    self.set_status_message(text, 4);
  }

  /// The platform call for `uri` has ended: `None` when it liked the copy, else the reason it did
  /// not. Only the last like's copy is updated, so a late answer never changes a newer like.
  pub(crate) fn finish_platform_like(&mut self, uri: &str, outcome: LikeOutcome) {
    let Some(state) = self
      .like_state
      .as_mut()
      .filter(|state| state.uri.as_deref() == Some(uri))
    else {
      return;
    };
    state.report = match outcome {
      LikeOutcome::Synced => LikeReport::Synced,
      LikeOutcome::SyncedAlbum => LikeReport::SyncedAlbum,
      LikeOutcome::LocalOnly(reason) => LikeReport::LocalOnly(reason),
    };
    let report = state.report.clone();
    let text = self.like_label(&report);
    self.set_status_message(text, 4);
  }

  /// The ♥ line for a like's platform state.
  pub(crate) fn like_label(&self, report: &LikeReport) -> String {
    let strings = &self.strings().screens;
    match report {
      LikeReport::Pending => strings.player_like_pending.to_string(),
      LikeReport::Synced => strings.player_like_synced.to_string(),
      LikeReport::SyncedAlbum => strings.player_like_synced_album.to_string(),
      LikeReport::LocalOnly(reason) => {
        let reason = match reason {
          LikeReason::NoPlatformCopy => strings.player_like_reason_no_copy.to_string(),
          LikeReason::NotSignedIn => strings.player_like_reason_not_signed_in.to_string(),
          LikeReason::Refused(detail) => with_detail(strings.player_like_reason_refused, detail),
          LikeReason::Failed(detail) => with_detail(strings.player_like_reason_failed, detail),
        };
        crate::core::i18n::format_template(strings.player_like_local_only, &[("reason", &reason)])
      }
    }
  }
}

/// A platform's reason with its own text after it, as `reason: text`; the bare reason when the
/// platform sent none.
fn with_detail(reason: &str, detail: &str) -> String {
  let detail = detail.trim();
  if detail.is_empty() {
    reason.to_string()
  } else {
    format!("{reason}: {detail}")
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{store as cross_store, CrossFile};
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;

  fn target(uri: Option<&str>) -> LikeTarget {
    LikeTarget {
      uri: uri.map(str::to_string),
      artist: "Artist".to_string(),
      title: "Song".to_string(),
      duration_ms: Some(200_000),
    }
  }

  fn app_with_file(dir: &tempfile::TempDir) -> (App, std::sync::mpsc::Receiver<IoEvent>) {
    let path = dir.path().join("cross_playlists.yml");
    cross_store::save(&path, &CrossFile::default()).unwrap();
    cross_store::set_test_path(path);
    let (tx, rx) = channel();
    (App::new(tx, UserConfig::new()), rx)
  }

  #[test]
  fn a_like_on_a_platform_copy_is_pending_until_the_platform_answers() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, rx) = app_with_file(&dir);
    app.toggle_like(target(Some("youtube:abcdefghijk")));
    assert_eq!(app.like_state().unwrap().report, LikeReport::Pending);
    assert!(matches!(
      rx.try_recv(),
      Ok(IoEvent::SetPlatformLike { liked: true, .. })
    ));
    app.finish_platform_like("youtube:abcdefghijk", LikeOutcome::Synced);
    assert_eq!(app.like_state().unwrap().report, LikeReport::Synced);
    assert_eq!(app.like_label(&LikeReport::Synced), "♥ synced");
  }

  #[test]
  fn a_track_without_a_platform_copy_is_local_only_and_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, rx) = app_with_file(&dir);
    app.toggle_like(target(None));
    assert_eq!(
      app.like_state().unwrap().report,
      LikeReport::LocalOnly(LikeReason::NoPlatformCopy)
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(
      app.like_label(&LikeReport::LocalOnly(LikeReason::NotSignedIn)),
      "♥ local only: not signed in"
    );
  }

  #[test]
  fn a_second_like_removes_the_track_and_the_later_platform_answer_is_still_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, rx) = app_with_file(&dir);
    app.toggle_like(target(Some("youtube:abcdefghijk")));
    app.toggle_like(target(Some("youtube:abcdefghijk")));
    assert!(matches!(
      rx.try_recv(),
      Ok(IoEvent::SetPlatformLike { liked: true, .. })
    ));
    assert!(matches!(rx.try_recv(), Ok(IoEvent::FillCrossCopies { .. })));
    assert!(matches!(
      rx.try_recv(),
      Ok(IoEvent::SetPlatformLike { liked: false, .. })
    ));
    assert!(app
      .cross_playlists()
      .iter()
      .all(|list| list.name != LIKED_PLAYLIST || list.entries == 0));
  }

  #[test]
  fn a_platform_answer_for_an_older_copy_does_not_change_the_newer_like() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _rx) = app_with_file(&dir);
    app.toggle_like(target(Some("youtube:newer")));
    app.finish_platform_like(
      "youtube:older",
      LikeOutcome::LocalOnly(LikeReason::Refused(String::new())),
    );
    assert_eq!(app.like_state().unwrap().report, LikeReport::Pending);
  }

  #[test]
  fn a_refusal_shows_the_platform_text_and_an_album_copy_has_its_own_label() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _rx) = app_with_file(&dir);
    assert_eq!(
      app.like_label(&LikeReport::LocalOnly(LikeReason::Refused(
        "Bandcamp collect_item_cb answered HTTP 403 Forbidden: sign in again".to_string()
      ))),
      "♥ local only: the platform refused it: Bandcamp collect_item_cb answered HTTP 403 Forbidden: sign in again"
    );
    assert_eq!(
      app.like_label(&LikeReport::SyncedAlbum),
      "♥ album wishlisted on Bandcamp (this track is sold with its album)"
    );
  }

  #[test]
  fn each_reason_has_its_own_label() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _rx) = app_with_file(&dir);
    assert_eq!(
      app.like_label(&LikeReport::LocalOnly(LikeReason::Refused(String::new()))),
      "♥ local only: the platform refused it"
    );
    assert_eq!(
      app.like_label(&LikeReport::LocalOnly(LikeReason::Failed(String::new()))),
      "♥ local only: the request failed"
    );
  }
}
