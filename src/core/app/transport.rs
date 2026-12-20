use super::*;

impl App {
  pub fn toggle_playback(&mut self) {
    // The native queue slot owns the sink: toggle its player directly (covers the
    // idle-app case where no per-source context is set).
    #[cfg(feature = "audio-decode-queue")]
    if let Some(player) = self.queue_now_decoded_player() {
      if player.is_paused() {
        player.resume();
      } else {
        player.pause();
      }
      return;
    }

    // Local-file playback owns the session: toggle the local sink directly. The
    // playbar reads pause state live from the player, so nothing else to update.

    // Subsonic playback owns the session the same way: toggle its sink directly.

    // Qobuz playback owns the session the same way: toggle its sink directly.

    // YouTube playback owns the session the same way. A press during a track
    // change also decides how the new track starts.
    #[cfg(feature = "youtube")]
    if let Some(youtube) = self.youtube_playback.as_mut() {
      let paused = youtube.is_paused();
      youtube.set_paused(!paused);
      return;
    }

    // Internet-radio playback owns the session the same way: toggle its sink
    // directly. Without this branch radio falls through to the streaming path,
    // which only ever emits a bare resume — so Play/Pause could resume radio but
    // never pause it.

    // A decoded start in flight, or a source that lost its sink: nothing to
    // toggle.
    if self.decoded_sink_claimed() {
      self.set_status_message(self.strings().status.app.nothing_playing, 4);
      return;
    }

    self.set_status_message(self.strings().status.app.nothing_playing, 4);
  }

  /// A YouTube track change downloads: the playing track is about to go.
  fn youtube_change_pending(&self) -> bool {
    #[cfg(feature = "youtube")]
    {
      self
        .youtube_playback
        .as_ref()
        .is_some_and(|s| !s.file_is_current())
    }
    #[cfg(not(feature = "youtube"))]
    {
      false
    }
  }

  pub fn previous_track(&mut self) {
    info!("playing previous track or restarting current track");
    // A skip drops a waiting start, except one that waits for the rebuild of
    // a parked backend: the skip is refused there.
    // The native queue owns playback: a forward-only queue has no "previous",
    // so restart the current queued track. The queue router intercepts the
    // dispatched event.
    if self.queue_owns_playback() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::PreviousTrack);
      return;
    }
    // A decoded source owns the session: route to its dispatcher. Preserve the
    // ">= 3s restarts current, else previous" semantics.
    if self.active_decoded_source() {
      if self.song_progress_ms >= 3_000 && !self.youtube_change_pending() {
        self.dispatch(IoEvent::Seek(0));
      } else {
        self.dispatch(IoEvent::PreviousTrack);
      }
      self.song_progress_ms = 0;
    }
  }

  pub fn force_previous_track(&mut self) {
    info!("force skipping to previous track");
    // A skip drops a waiting start, except one that waits for the rebuild of
    // a parked backend: the skip is refused there.
    // The native queue owns playback: restart the current queued track (the
    // queue router intercepts the event for both slot kinds).
    if self.queue_owns_playback() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::ForcePreviousTrack);
      return;
    }
    // A decoded source owns the session: route to its dispatcher. The source
    // handles or no-ops ForcePreviousTrack.
    if self.active_decoded_source() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::ForcePreviousTrack);
    }
  }

  pub fn next_track(&mut self) {
    info!("skipping to next track");
    // A skip drops a waiting start, except one that waits for the rebuild of
    // a parked backend: the skip is refused there, unless queued items take
    // the sink (their hand-over drops the start).
    // The play queue owns playback (a combined-search pick is playing): Next
    // moves to its next item. An empty queue falls through to the source's own next.
    if self.play_queue_owns_playback() {
      let next = self.play_queue.advance().map(|item| item.uri.clone());
      self.request_play_queue_refill();
      if let Some(uri) = next {
        self.song_progress_ms = 0;
        self.apply(crate::core::action::Action::PlayUris {
          uris: vec![uri],
          offset: None,
        });
        return;
      }
    }
    // The native queue owns playback: skip to the next queued item (or resume
    // the suspended context when the queue drains).
    if self.queue_owns_playback() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::AdvanceNativeQueue);
      return;
    }
    // A decoded context is playing with items waiting in the queue: suspend it
    // (skip semantics — resume at the context's next track) and start the queue.
    // An explicit Next advances the context even under Repeat One, matching the
    // per-source skip paths: repeat-one only replays on *auto* advance.
    if self.active_decoded_source() && !self.native_queue.is_empty() {
      self.suspend_active_decoded_context_for_skip(crate::infra::queue::SuspendCause::ManualSkip);
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::AdvanceNativeQueue);
      return;
    }
    // A decoded source owns the session: route to its dispatcher. The source
    // handles or no-ops NextTrack.
    if self.active_decoded_source() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::NextTrack);
      return;
    }
    self.set_status_message(self.strings().status.app.nothing_playing, 4);
  }

  /// Start playback of an explicit list of playable URIs, optionally from an
  /// offset into that list. The single place the shared action vocabulary
  /// builds a URI-list `StartPlayback`; ownership routing happens in the
  /// pump's source routers, exactly as for the equivalent keybinding.
  #[cfg_attr(not(feature = "scripting"), allow(dead_code))]
  pub(crate) fn start_playback_uris(&mut self, uris: Vec<String>, offset: Option<usize>) {
    // No URIs: nothing to start, and an empty start would only tear the current player down.
    if uris.is_empty() {
      return;
    }
    self.dispatch(IoEvent::StartPlayback(None, Some(uris), offset));
  }

  /// Copy the page link of the playing track to the clipboard.
  pub fn copy_song_url(&mut self) {
    if self.clipboard.is_none() {
      self.set_status_message(self.strings().status.app.clipboard_unavailable, 3);
      return;
    }
    let url = crate::infra::media_metadata::tracking_playback_snapshot(self)
      .and_then(|snapshot| snapshot.item_uri)
      .and_then(|uri| page_url_for_uri(&uri));
    let Some(url) = url else {
      self.set_status_message(self.strings().status.app.copy_needs_track, 4);
      return;
    };
    let copied = self
      .clipboard
      .as_mut()
      .map(|clipboard| clipboard.set_text(url.clone()));
    match copied {
      Some(Ok(())) => self.set_status_message(self.strings().status.app.link_copied(&url), 3),
      Some(Err(e)) => {
        let message = self
          .strings()
          .status
          .app
          .clipboard_set_failed(&e.to_string());
        self.handle_error_with_message(
          anyhow::anyhow!("failed to set clipboard content: {e}"),
          message,
        );
      }
      None => {}
    }
  }
}

/// The public page of a playing item, when its source has one.
fn page_url_for_uri(uri: &str) -> Option<String> {
  #[cfg(feature = "youtube")]
  {
    let (site, target) = crate::infra::youtube::site::Site::target_from_uri(uri).ok()?;
    site.watch_url(&target).ok()
  }
  #[cfg(not(feature = "youtube"))]
  {
    let _ = uri;
    None
  }
}
