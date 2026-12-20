use super::*;

#[cfg(test)]
pub(crate) const NOTHING_PLAYING_STATUS: &str = "Nothing is playing";

/// Who owns the audio output, in the order the transport chains check.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlaybackOwner {
  /// The native queue slot.
  Queue,
  /// A decoded source's sink (YouTube, Bandcamp, SoundCloud).
  Decoded,
  /// No player.
  None,
}

impl App {
  /// Open the terminal's now playing panel when
  /// `behavior.now_playing_panel_on_startup` is set. Runs before the first
  /// frame, so there is no terminal size yet to warn about a narrow terminal.
  pub(crate) fn open_now_playing_panel_on_startup(&mut self) {
    if self.user_config.behavior.now_playing_panel_on_startup && !self.view.now_playing_panel {
      self.view.now_playing_panel = true;
    }
  }

  pub(crate) fn playback_owner(&self) -> PlaybackOwner {
    if self.queue_owns_playback() {
      return PlaybackOwner::Queue;
    }
    if self.active_decoded_source() {
      return PlaybackOwner::Decoded;
    }
    PlaybackOwner::None
  }

  /// Record that `source` took the audio sink; its start path calls this
  /// before it begins.
  #[cfg(any(test, feature = "audio-decode"))]
  pub(crate) fn claim_decoded_sink(&mut self, source: Source) {
    self.decoded_sink_claim = Some(source);
  }

  /// A new explicit start takes the sink: the decoded claim ends.
  pub(crate) fn release_decoded_sink_claim(&mut self) {
    #[cfg(any(test, feature = "audio-decode"))]
    {
      self.decoded_sink_claim = None;
    }
  }

  /// Whether a decoded source holds the sink claim, session or not.
  pub(crate) fn decoded_sink_claimed(&self) -> bool {
    #[cfg(any(test, feature = "audio-decode"))]
    {
      self.decoded_sink_claim.is_some()
    }
    #[cfg(not(any(test, feature = "audio-decode")))]
    {
      false
    }
  }

  /// The last arm of a transport chain: with no player, a status instead of an event.
  pub(crate) fn dispatch_transport(&mut self, event: IoEvent) {
    if self.playback_owner() == PlaybackOwner::None {
      self.set_status_message(self.strings().status.app.nothing_playing, 4);
      return;
    }
    self.dispatch(event);
  }

  /// `Some(true)` when a decoded source owns the sink and plays, `Some(false)`
  /// when it owns the sink and is paused, `None` when none owns it.
  pub(crate) fn decoded_playing_state(&self) -> Option<bool> {
    #[cfg(feature = "audio-decode")]
    {
      self
        .active_decoded_player()
        .map(|p| !self.decoded_player_paused(p))
    }
    #[cfg(not(feature = "audio-decode"))]
    {
      None
    }
  }

  /// Whether any decoded-audio source (YouTube, Bandcamp or SoundCloud) or the
  /// native queue slot currently owns the sink. The transport methods use this
  /// guard to route to the active source via `IoEvent` dispatch.
  pub(crate) fn active_decoded_source(&self) -> bool {
    // The native queue slot playing a decoded track owns the sink even when no
    // per-source `*_playback` context is set (e.g. queueing from an idle app).
    #[cfg(feature = "audio-decode-queue")]
    if self.queue_now_decoded_player().is_some() {
      return true;
    }
    // A decoded start in flight, or a source whose session died with nothing to
    // replace it, still owns the sink.
    #[cfg(any(test, feature = "audio-decode"))]
    if self.decoded_sink_claim.is_some() {
      return true;
    }
    #[cfg(feature = "youtube")]
    if self.youtube_playback.is_some() {
      return true;
    }
    false
  }

  /// Whether a *queueable* decoded source (one with its own track queue)
  /// currently owns playback. This is the gate for the decoded repeat/shuffle
  /// controls and for which playbar buttons are drawn and clickable (see
  /// `playbar_supported_controls`).
  pub(crate) fn active_queueable_decoded_source(&self) -> bool {
    // The native queue owning the sink is out of scope for repeat/shuffle; any
    // per-source `*_playback` below is then a suspended context, not active.
    if self.queue_owns_playback() {
      return false;
    }
    #[cfg(feature = "youtube")]
    if self.youtube_playback.is_some() {
      return true;
    }
    false
  }

  /// Take every decoded session except the optional `keep` source, so one backend can own the
  /// output device, and return their players. Stop them off the `App` lock: a
  /// sink clear waits for the audio thread.
  #[cfg(feature = "audio-decode")]
  pub(crate) fn take_decoded_sessions_except(
    &mut self,
    keep: Option<Source>,
  ) -> Vec<std::sync::Arc<crate::infra::audio::LocalPlayer>> {
    use std::sync::Arc;
    let mut players = Vec::new();
    #[cfg(feature = "youtube")]
    if keep != Some(Source::YouTube) {
      players.extend(self.youtube_playback.take().map(|s| Arc::clone(&s.player)));
    }
    players
  }

  /// Carry the current player identity on an automatic advance or recovery.
  /// The pump may have already started preparing its successor.
  #[cfg(feature = "audio-decode-queue")]
  pub(crate) fn dispatch_decoded_followup(&mut self, event: IoEvent) {
    if let Some(player) = self.active_decoded_player() {
      self.dispatch(IoEvent::DecodedFollowup(
        Arc::downgrade(player),
        Box::new(event),
      ));
    }
  }

  /// The player of whichever decoded source currently owns the session, or
  /// `None` when nothing does.
  #[cfg(feature = "audio-decode")]
  pub fn active_decoded_player(&self) -> Option<&std::sync::Arc<crate::infra::audio::LocalPlayer>> {
    #[cfg(feature = "audio-decode-queue")]
    if let Some(p) = self.queue_now_decoded_player() {
      return Some(p);
    }
    self.decoded_context_player()
  }

  /// Whether `player` is paused as the user sees it: a YouTube track change in
  /// its stage reports how the new track starts, not the sink the stage paused.
  #[cfg(feature = "audio-decode")]
  pub(crate) fn decoded_player_paused(
    &self,
    player: &std::sync::Arc<crate::infra::audio::LocalPlayer>,
  ) -> bool {
    // A queue slot on the suspended session's player has its own pause state.
    #[cfg(feature = "youtube")]
    if let Some(s) = self
      .youtube_playback
      .as_ref()
      .filter(|s| !self.queue_owns_playback() && std::sync::Arc::ptr_eq(&s.player, player))
    {
      return s.is_paused();
    }
    player.is_paused()
  }

  /// The decoded context's player, including when a queue slot suspended it.
  #[cfg(feature = "audio-decode")]
  pub(crate) fn decoded_context_player(
    &self,
  ) -> Option<&std::sync::Arc<crate::infra::audio::LocalPlayer>> {
    #[cfg(feature = "youtube")]
    if let Some(s) = &self.youtube_playback {
      return Some(&s.player);
    }
    None
  }

  /// The current playback position, in milliseconds, of the active decoded
  /// source, read live from its player's sink.
  pub(super) fn active_source_position_ms(&self) -> Option<u128> {
    #[cfg(feature = "audio-decode-queue")]
    if let Some(p) = self.queue_now_decoded_player() {
      return Some(p.position().as_millis());
    }
    #[cfg(feature = "youtube")]
    if let Some(youtube) = &self.youtube_playback {
      return Some(youtube.player.position().as_millis());
    }
    None
  }

  /// Bump the Playback and Queue revisions when what a frontend shows of them
  /// changed; the playback position is not part of it.
  pub(crate) fn note_display_changes(&mut self) {
    let snapshot =
      crate::infra::media_metadata::current_playback_snapshot(self).map(|mut snapshot| {
        snapshot.progress_ms = 0;
        snapshot
      });
    let view = (snapshot, self.desired_volume());
    if view != self.playback_view {
      self.playback_view = view;
      self.display_revisions.bump(DisplayDomain::Playback);
    }

    if self.queue_view.0 != self.native_queue
      || self.queue_view.1.as_ref() != self.queue_now_track()
    {
      self.queue_view = (self.native_queue.clone(), self.queue_now_track().cloned());
      self.display_revisions.bump(DisplayDomain::Queue);
    }
    self.note_track_table_changes();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::test_support::*;

  #[test]
  fn playback_status_fixtures_match_the_english_catalog() {
    let strings = &crate::core::i18n::EN.status.app;
    assert_eq!(NOTHING_PLAYING_STATUS, strings.nothing_playing);
  }

  #[test]
  fn dispatch_fallback_reports_nothing_playing_without_a_player() {
    let (mut app, rx) = session_free_app();
    app.dispatch_transport(IoEvent::PausePlayback);
    assert_eq!(app.status_message(), Some(NOTHING_PLAYING_STATUS));
    assert!(rx.try_recv().is_err());
  }
}
