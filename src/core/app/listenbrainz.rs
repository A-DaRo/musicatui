//! Frontend-neutral state for the ListenBrainz view (key 6) and like/love sync.

use std::time::Instant;

use super::*;
use crate::infra::listenbrainz::{
  FriendListen, LbActivityBin, LbArtistStat, LbRecordingStat, LovedRecording, StatsRange,
};

/// Whether the user has a validated ListenBrainz token.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LbAuthState {
  #[default]
  Unknown,
  Checking,
  LoggedOut {
    reason: String,
  },
  LoggedIn {
    user_name: String,
  },
}

/// Snapshot returned from a background ListenBrainz fetch.
#[derive(Clone, Debug, Default)]
pub struct ListenBrainzSnapshot {
  pub user_name: String,
  pub range: StatsRange,
  pub top_artists: Vec<LbArtistStat>,
  pub top_recordings: Vec<LbRecordingStat>,
  pub activity: Vec<LbActivityBin>,
  pub friends: Vec<FriendListen>,
  pub offline_pending: usize,
  pub loved: Vec<LovedRecording>,
  pub error: Option<String>,
}

/// Account state, stats, friends' listens, and sync bookkeeping for ListenBrainz.
#[derive(Clone, Debug, Default)]
pub struct ListenBrainzState {
  pub auth: LbAuthState,
  pub range: StatsRange,
  pub loading: bool,
  pub generation: u64,
  pub top_artists: Vec<LbArtistStat>,
  pub top_recordings: Vec<LbRecordingStat>,
  pub activity: Vec<LbActivityBin>,
  pub friends: Vec<FriendListen>,
  pub offline_pending: usize,
  pub last_error: Option<String>,
  pub last_synced: Option<Instant>,
  /// Tracked loved recording MBIDs -> created timestamp from last remote sync.
  pub loved_mbids: std::collections::BTreeMap<String, i64>,
  /// Map from local track key (`artist — title`, lowercased) to known recording MBID.
  pub known_mbids: std::collections::HashMap<String, String>,
}

impl ListenBrainzState {
  pub fn is_logged_in(&self) -> bool {
    matches!(self.auth, LbAuthState::LoggedIn { .. })
  }
}

/// Canonical lowercase key for matching tracks to cached MBIDs.
pub fn lb_track_key(artist: &str, title: &str) -> String {
  format!(
    "{} — {}",
    artist.trim().to_ascii_lowercase(),
    title.trim().to_ascii_lowercase()
  )
}

impl App {
  /// Starts a background validation + fetch for the ListenBrainz view.
  pub fn request_listenbrainz_refresh(&mut self, force_auth: bool) {
    self.listenbrainz.generation = self.listenbrainz.generation.wrapping_add(1);
    let generation = self.listenbrainz.generation;
    let range = self.listenbrainz.range;
    self.listenbrainz.loading = true;
    self.listenbrainz.last_error = None;
    if force_auth || !self.listenbrainz.is_logged_in() {
      self.listenbrainz.auth = LbAuthState::Checking;
    }
    self.dispatch_without_spinner(IoEvent::LoadListenBrainz {
      range,
      generation,
      force_auth,
    });
  }

  /// Cycles the ListenBrainz stats time range and fetches fresh data if logged in.
  pub fn set_listenbrainz_range(&mut self, range: StatsRange) {
    if self.listenbrainz.range == range {
      return;
    }
    self.listenbrainz.range = range;
    if self.listenbrainz.is_logged_in() {
      self.request_listenbrainz_refresh(false);
    }
  }

  /// Triggers an explicit offline-queue flush and loved-recordings pull.
  pub fn request_listenbrainz_sync(&mut self) {
    if !self.listenbrainz.is_logged_in() {
      self.request_listenbrainz_refresh(true);
      return;
    }
    self.set_status_message("ListenBrainz: syncing listens and loves…", 4);
    self.request_listenbrainz_refresh(false);
  }

  /// Records a failed/missing ListenBrainz sign-in, ignoring stale generations.
  pub(crate) fn apply_listenbrainz_logged_out(&mut self, generation: u64, reason: String) {
    if generation != self.listenbrainz.generation {
      return;
    }
    self.listenbrainz.loading = false;
    self.listenbrainz.auth = LbAuthState::LoggedOut { reason };
    self.listenbrainz.top_artists.clear();
    self.listenbrainz.top_recordings.clear();
    self.listenbrainz.activity.clear();
    self.listenbrainz.friends.clear();
    self.note_display_changes();
  }

  /// Applies a fetched ListenBrainz snapshot if its generation is still current.
  pub(crate) fn apply_listenbrainz_snapshot(
    &mut self,
    generation: u64,
    snapshot: ListenBrainzSnapshot,
  ) {
    if generation != self.listenbrainz.generation {
      return;
    }
    self.listenbrainz.loading = false;
    self.listenbrainz.auth = LbAuthState::LoggedIn {
      user_name: snapshot.user_name,
    };
    self.listenbrainz.range = snapshot.range;
    self.listenbrainz.top_artists = snapshot.top_artists;
    self.listenbrainz.top_recordings = snapshot.top_recordings;
    self.listenbrainz.activity = snapshot.activity;
    self.listenbrainz.friends = snapshot.friends;
    self.listenbrainz.offline_pending = snapshot.offline_pending;
    self.listenbrainz.last_error = snapshot.error;
    self.listenbrainz.last_synced = Some(Instant::now());

    for rec in &self.listenbrainz.top_recordings {
      if let Some(mbid) = rec.recording_mbid.as_deref() {
        self
          .listenbrainz
          .known_mbids
          .insert(lb_track_key(&rec.artist_name, &rec.track_name), mbid.into());
      }
    }
    for friend in &self.listenbrainz.friends {
      if let Some(mbid) = friend.recording_mbid.as_deref() {
        self.listenbrainz.known_mbids.insert(
          lb_track_key(&friend.artist_name, &friend.track_name),
          mbid.into(),
        );
      }
    }
    for loved in snapshot.loved {
      self
        .listenbrainz
        .loved_mbids
        .insert(loved.recording_mbid, loved.created);
    }

    // Clamp UI cursors to new lengths.
    let a_len = self.listenbrainz.top_artists.len();
    let r_len = self.listenbrainz.top_recordings.len();
    let f_len = self.listenbrainz.friends.len();
    self.view.lb_artist_cursor = self.view.lb_artist_cursor.min(a_len.saturating_sub(1));
    self.view.lb_recording_cursor = self.view.lb_recording_cursor.min(r_len.saturating_sub(1));
    self.view.lb_friend_cursor = self.view.lb_friend_cursor.min(f_len.saturating_sub(1));
    self.note_display_changes();
  }

  /// Sends a love (`1`) or clear (`0`) feedback call to ListenBrainz for `mbid` when logged in.
  pub(crate) fn sync_listenbrainz_love(&self, mbid: &str, loved: bool) {
    if !self.listenbrainz.is_logged_in() {
      return;
    }
    let helper = self.user_config.behavior.credential_command.clone();
    let mbid = mbid.to_string();
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
      return;
    };
    handle.spawn(async move {
      let token = tokio::task::spawn_blocking(move || {
        let env_val = std::env::var(crate::infra::listenbrainz::LISTENBRAINZ_TOKEN_ENV).ok();
        crate::infra::listenbrainz::resolve_token_with(env_val.as_deref(), &helper)
      })
      .await
      .ok()
      .flatten();
      let Some(token) = token else {
        return;
      };
      let base = crate::infra::listenbrainz::base_url_with(
        std::env::var(crate::infra::listenbrainz::LISTENBRAINZ_BASE_URL_ENV)
          .ok()
          .as_deref(),
      );
      let client = crate::infra::listenbrainz::ListenBrainzClient::new(base, token);
      if let Err(err) = client.submit_feedback(&mbid, loved).await {
        log::debug!("[listenbrainz] love feedback failed: {err:#}");
      }
    });
  }
}
