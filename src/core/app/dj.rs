use super::*;

impl App {
  /// Dedupe keys for everything the DJ should not queue again: what is already
  /// waiting in the native queue, plus the track playing right now.
  ///
  /// The recently-played window is added by the caller from the taste brief;
  /// this covers only what `App` itself knows.
  #[cfg(feature = "dj-core")]
  #[cfg_attr(not(feature = "mcp-server"), allow(dead_code))]
  pub fn dj_skip_keys(&self) -> std::collections::HashSet<String> {
    use crate::infra::dj::dedupe_key;
    let mut keys: std::collections::HashSet<String> = self
      .native_queue
      .iter()
      .map(|track| dedupe_key(&track.name, &track.artists.join(", ")))
      .collect();
    if let Some(snapshot) = crate::infra::media_metadata::tracking_playback_snapshot(self) {
      keys.insert(dedupe_key(
        &snapshot.metadata.title,
        &snapshot.primary_artist(),
      ));
    }
    keys
  }

  /// Queue a batch of DJ-chosen tracks, reporting acceptance in input order.
  ///
  /// Routes every track through [`Self::add_track_to_native_queue`] rather than
  /// pushing into `native_queue` directly, so the no-URI guard, the radio
  /// rejection, and the external-Connect-device fallback to the Spotify Web API
  /// queue all still apply. That fallback is also why callers cap the batch:
  /// on an external device each track costs its own API round trip.
  ///
  /// The per-track status messages the single-track path emits are harmless
  /// here: they are set and replaced within one lock, before any draw, and the
  /// caller overwrites them with a single aggregate message afterwards.
  #[cfg(feature = "dj-core")]
  #[cfg_attr(not(feature = "mcp-server"), allow(dead_code))]
  pub fn extend_native_queue_from_dj(&mut self, tracks: Vec<TrackInfo>) -> Vec<bool> {
    let mut accepted = Vec::with_capacity(tracks.len());
    for track in tracks {
      let before = self.native_queue.len();
      accepted.push(self.add_track_to_native_queue(track));
      // A Spotify track on an external Connect device is dispatched to the Web
      // API queue instead of pushed locally, so only remember what a vibe shift
      // would actually be able to drop again. Remembered by URI, not position:
      // the queue can be reordered, appended to, or pruned by hand before the
      // shift happens.
      if let Some(uri) = self
        .native_queue
        .get(before)
        .and_then(|track| track.uri.clone())
      {
        self.dj.queued_uris.insert(uri);
      }
    }
    accepted
  }

  /// Drop the DJ's own contributions from the queue.
  ///
  /// Used by a vibe shift: a new direction that only takes effect after the
  /// already-queued tracks have played reads as broken, so the DJ's own picks go
  /// and anything the user queued by hand stays — wherever it sits. Matching is
  /// by URI, so a track the user queued by hand *and* the DJ also picked goes
  /// too; that is the DJ's pick as much as theirs.
  #[cfg(feature = "dj-core")]
  #[allow(dead_code)]
  pub fn drop_dj_queued_tracks(&mut self) -> usize {
    let dj_uris = std::mem::take(&mut self.dj.queued_uris);
    if dj_uris.is_empty() {
      return 0;
    }
    let before = self.native_queue.len();
    self
      .native_queue
      .retain(|track| !track.uri.as_ref().is_some_and(|uri| dj_uris.contains(uri)));
    before - self.native_queue.len()
  }

  /// These players have their own queues. The DJ cannot refill them by native queue depth.
  #[cfg(feature = "dj-core")]
  pub(crate) fn dj_refill_paused(&self) -> bool {
    self.spotify_external_device_active()
  }
}

#[cfg(all(test, feature = "dj-core"))]
mod tests {
  use super::*;
  use crate::core::app::test_support::*;

  /// A vibe shift drops the DJ's picks by identity, not by truncating a tail
  /// count: the DJ's tracks stop being a contiguous tail the moment the user
  /// queues by hand after a batch lands (or deletes a DJ pick from the queue
  /// screen), and the old count-based truncate took the user's track instead.
  #[cfg(feature = "dj-core")]
  #[test]
  fn a_vibe_shift_drops_the_djs_picks_and_keeps_what_the_user_queued_after_them() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));

    app.extend_native_queue_from_dj(vec![
      queue_track(Some("subsonic:track:dj1"), "DJ Pick 1"),
      queue_track(Some("subsonic:track:dj2"), "DJ Pick 2"),
    ]);
    // The desync case: the user queues by hand *after* the DJ's batch, so the
    // DJ's picks are no longer the queue's tail.
    app.add_track_to_native_queue(queue_track(Some("subsonic:track:mine"), "My Track"));

    assert_eq!(app.drop_dj_queued_tracks(), 2);
    assert_eq!(app.native_queue.len(), 1);
    assert_eq!(
      app.native_queue[0].name, "My Track",
      "the user's own pick must survive the shift"
    );

    // The set was consumed: a second shift with nothing new queued drops nothing.
    assert_eq!(app.drop_dj_queued_tracks(), 0);
  }

  /// Deleting a DJ pick from the queue screen must not make a later vibe shift
  /// overreach — the count-based version truncated by the stale count.
  #[cfg(feature = "dj-core")]
  #[test]
  fn a_dj_pick_removed_by_hand_does_not_widen_the_vibe_shift() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));

    app.add_track_to_native_queue(queue_track(Some("subsonic:track:mine"), "My Track"));
    app.extend_native_queue_from_dj(vec![
      queue_track(Some("subsonic:track:dj1"), "DJ Pick 1"),
      queue_track(Some("subsonic:track:dj2"), "DJ Pick 2"),
    ]);
    // The user deletes one DJ pick by hand (queue-screen removal).
    app.native_queue.retain(|track| track.name != "DJ Pick 2");

    assert_eq!(app.drop_dj_queued_tracks(), 1, "only the remaining DJ pick");
    assert_eq!(app.native_queue.len(), 1);
    assert_eq!(app.native_queue[0].name, "My Track");
  }
}
