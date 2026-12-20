// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]
use super::*;

/// Domain-level representation of the playback queue.
/// Replaces `rspotify::model::CurrentUserQueue` in `App` state.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueState {
  pub currently_playing: Option<PlayableInfo>,
  pub queue: Vec<PlayableInfo>,
}

impl App {
  /// Add an item to the Spotify Web API queue of the active device.
  pub(crate) fn add_to_spotify_queue(&mut self, uri: String) {
    if uri.starts_with("applemusic:") {
      self.set_status_message(self.strings().status.app.music_cannot_queue, 4);
      return;
    }
    // No device holds a Spotify queue while the native backend is parked.
    if self.native_parked_owns_context() {
      self.refuse_parked_gesture();
    } else {
      self.dispatch(IoEvent::AddItemToQueue(uri));
    }
  }

  /// Add a track to the native cross-source queue.
  ///
  /// Rejects tracks with no URI and radio streams (a live stream is not a finite
  /// track). Spotify tracks on an external Connect device keep today's Web-API
  /// queue behavior (there is no native sink to play them through); everything
  /// else is pushed onto [`Self::native_queue`]. Returns whether the track was
  /// queued locally or the external queue request was dispatched.
  pub fn add_track_to_native_queue(&mut self, track: TrackInfo) -> bool {
    // Music keeps its own queue, which spotatui can't reach.
    let Some(uri) = track.uri.clone() else {
      self.set_status_message(self.strings().status.app.queue_no_uri, 3);
      return false;
    };
    if uri.starts_with("radio:") {
      self.set_status_message(self.strings().status.app.radio_cannot_queue, 3);
      return false;
    }
    if uri.starts_with("applemusic:") {
      self.set_status_message(self.strings().status.app.music_cannot_queue, 3);
      return false;
    }
    let name = track.display_name(self.strings()).to_owned();
    self.native_queue.push(track);
    info!(
      "queued {uri} at position {} of the native queue",
      self.native_queue.len()
    );
    self.set_status_message(self.strings().status.app.queued(&name), 3);
    true
  }

  /// The position while its URI still matches, else the first item with that
  /// URI (the queue can hold duplicates).
  fn queue_position_for(&self, uri: &str, position: usize) -> Option<usize> {
    if self
      .native_queue
      .get(position)
      .and_then(|t| t.uri.as_deref())
      == Some(uri)
    {
      return Some(position);
    }
    self
      .native_queue
      .iter()
      .position(|t| t.uri.as_deref() == Some(uri))
  }

  /// Jump to a queued item: drop everything before it and hand the sink to
  /// the queue, suspending a playing context mid-track first.
  pub(crate) fn play_queue_item(&mut self, uri: &str, position: usize) {
    if uri.starts_with("applemusic:") {
      self.set_status_message(self.strings().status.app.music_cannot_queue, 4);
      return;
    }
    let Some(skip) = self.queue_position_for(uri, position) else {
      return;
    };
    // Drop the items before the selected one so it becomes the queue head.
    self.native_queue.drain(..skip);
    if !self.queue_owns_playback() {
      self.suspend_active_decoded_context_mid_track();
      // No decoded context recorded a suspension: a native-Spotify context may be
      // playing instead — suspend it so the queue hands back to it on drain.
    }
    self.dispatch(IoEvent::AdvanceNativeQueue);
  }

  /// Remove one native-queue item; a no-op when it is not in the queue.
  pub(crate) fn remove_queue_item(&mut self, uri: &str, position: usize) {
    if let Some(idx) = self.queue_position_for(uri, position) {
      self.native_queue.remove(idx);
    }
  }

  /// Move one native-queue item to index `to`; a no-op when out of range.
  pub(crate) fn move_queue_item(&mut self, uri: &str, from: usize, to: usize) {
    let Some(from) = self.queue_position_for(uri, from) else {
      return;
    };
    if from == to || to >= self.native_queue.len() {
      return;
    }
    let item = self.native_queue.remove(from);
    self.native_queue.insert(to, item);
  }

  /// Empty the native queue; the playing slot and a suspended context stay.
  pub(crate) fn clear_native_queue(&mut self) {
    self.native_queue.clear();
  }

  /// Records which cross playlist the native queue now plays, with its entries' URIs;
  /// `None` when the queue is started from something else.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn set_cross_playlist(&mut self, playing: Option<(String, Vec<String>)>) {
    self.cross_playlist = playing;
  }

  /// The name of the cross playlist `uri` belongs to, while it is the one playing.
  pub(crate) fn cross_playlist_playing(&self, uri: Option<&str>) -> Option<String> {
    let (name, uris) = self.cross_playlist.as_ref()?;
    uri.filter(|uri| uris.iter().any(|entry| entry == uri))?;
    Some(name.clone())
  }

  /// Whether the native queue's playback slot currently owns the output (either a
  /// decoded queued track or a native-streamed Spotify one). The single gated
  /// entry point for every queue-ownership check; reduces to `false` in a build
  /// where the slot cannot exist (slim, or one whose only decoded source is
  /// internet radio, which is never queueable).
  /// The URI of the track the queue is fetching or decoding before it plays, while it loads.
  pub fn loading_track_uri(&self) -> Option<String> {
    #[cfg(feature = "audio-decode-queue")]
    if let Some(crate::infra::queue::QueueNowPlaying::Decoded(decoded)) = self.queue_now.as_ref() {
      if decoded.advancing {
        return decoded.track.uri.clone();
      }
    }
    None
  }

  pub fn queue_owns_playback(&self) -> bool {
    #[cfg(feature = "queue")]
    {
      self.queue_now.is_some()
    }
    #[cfg(not(feature = "queue"))]
    {
      false
    }
  }

  /// Whether the queue slot is playing a Spotify track via native streaming.
  /// While true, librespot owns the sink and any still-`Some` decoded
  /// `*_playback` struct is a *suspended* context that must stay invisible to
  /// the decoded-ownership predicates (`active_decoded_source`,
  /// `active_decoded_player`, transport routing) — otherwise a space-bar toggle
  /// or media key would resume the suspended player on top of librespot.
  pub(crate) fn queue_now_is_spotify(&self) -> bool {
    {
      false
    }
  }

  /// The queue slot's player when it is playing a *decoded* queued track (local /
  /// Subsonic / Qobuz / YouTube). `None` for a Spotify slot or an empty slot. Gated
  /// on exactly those four sources: they are the decoded ones a queue item can
  /// name, so a build whose only decoded source is internet radio has no
  /// decoded slot to look up.
  #[cfg(feature = "audio-decode-queue")]
  pub fn queue_now_decoded_player(&self) -> Option<&Arc<crate::infra::audio::LocalPlayer>> {
    match self.queue_now.as_ref()? {
      QueueNowPlaying::Decoded(d) => Some(&d.player),
    }
  }

  /// Take the queue slot, returning its player when it was a decoded track (so
  /// the caller can stop it). Clears [`Self::queue_now`] either way.
  #[cfg(feature = "audio-decode-queue")]
  pub fn take_queue_now_decoded_player(&mut self) -> Option<Arc<crate::infra::audio::LocalPlayer>> {
    match self.queue_now.take() {
      Some(QueueNowPlaying::Decoded(d)) => Some(d.player),
      _ => None,
    }
  }

  /// The track currently playing through the queue slot, if any. Used by
  /// persistence to prepend it back onto the saved queue so a mid-queue quit
  /// doesn't lose the in-flight track.
  pub(super) fn queue_now_track(&self) -> Option<&TrackInfo> {
    #[cfg(feature = "queue")]
    {
      match self.queue_now.as_ref()? {
        #[cfg(feature = "audio-decode-queue")]
        QueueNowPlaying::Decoded(d) => Some(&d.track),
      }
    }
    #[cfg(not(feature = "queue"))]
    {
      None
    }
  }

  /// A `"{name} - {artists}"` label for the track playing through the queue slot,
  /// for the Queue screen's "Now playing" row. `None` when the slot is empty.
  pub fn queue_now_display(&self) -> Option<String> {
    let track = self.queue_now_track()?;
    Some(format!(
      "{} - {}",
      track.display_name(self.strings()),
      track.artists.join(", ")
    ))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::test_support::*;

  #[test]
  fn add_track_to_native_queue_pushes_normal_track() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.add_track_to_native_queue(queue_track(Some("subsonic:track:1"), "Song"));
    assert_eq!(app.native_queue.len(), 1);
    assert_eq!(app.native_queue[0].name, "Song");
    // No Web-API dispatch for a non-Spotify item.
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn add_track_to_native_queue_rejects_missing_uri() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.add_track_to_native_queue(queue_track(None, "No URI"));
    assert!(app.native_queue.is_empty());
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn add_track_to_native_queue_spotify_no_context_pushes_natively() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    // No playback context => not external => queue natively (Spotify tracks play
    // via native streaming).
    app.add_track_to_native_queue(queue_track(Some("spotify:track:abc"), "Spotify Song"));
    assert_eq!(app.native_queue.len(), 1);
    assert!(rx.try_recv().is_err());
  }
}
