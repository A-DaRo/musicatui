use super::*;

impl App {
  pub(crate) fn devices(&self) -> Option<&DevicePayload> {
    self.devices.as_ref()
  }

  pub(crate) fn set_devices(&mut self, payload: DevicePayload) {
    self.devices = Some(payload);
    self.display_revisions.bump(DisplayDomain::Devices);
  }

  pub fn toggle_playback(&mut self) {
    if self.relay_party_toggle() {
      return;
    }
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

    // Spotify queue playback has no item in `current_playback_context`; route
    // the intended transport action using the librespot state instead. Flip the
    // state optimistically so rapid toggles alternate instead of both reading
    // the stale pre-router value and dispatching the same action twice.
    if self.queue_now_is_spotify() {
      let is_playing = self.native_is_playing.unwrap_or(false);
      self.native_is_playing = Some(!is_playing);
      if is_playing {
        self.dispatch(IoEvent::PausePlayback);
      } else {
        self.dispatch(IoEvent::StartPlayback(None, None, None));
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
    // toggle, and the paused librespot underneath is not the player the user
    // means.
    if self.decoded_sink_claimed() {
      self.set_status_message(self.strings().status.app.nothing_playing, 4);
      return;
    }

    // A pulled-back playback plays before Spotify confirms this device (#693).

    // Use native streaming player for instant control (bypasses event channel latency)

    // Fallback to API-based playback control for external devices. A parked
    // backend plays nothing, whatever a stale poll says.
    let is_playing = if self.native_parked_here() {
      false
    } else if self.is_streaming_active {
      self
        .native_is_playing
        .or_else(|| self.current_playback_context.as_ref().map(|c| c.is_playing))
        .unwrap_or(false)
    } else {
      self
        .current_playback_context
        .as_ref()
        .map(|c| c.is_playing)
        .unwrap_or(false)
    };

    if is_playing {
      self.dispatch_spotify_fallback(IoEvent::PausePlayback);
    } else {
      // When no offset or uris are passed, spotify will resume current playback
      self.dispatch_spotify_fallback(IoEvent::StartPlayback(None, None, None));
    }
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
    if self.relay_party_transport(PlaybackAction::PrevTrack) {
      return;
    }
    info!("playing previous track or restarting current track");
    // A skip drops a waiting start, except one that waits for the rebuild of
    // a parked backend: the skip is refused there.
    // The native queue owns playback: a forward-only queue has no "previous",
    // so restart the current queued track. The queue router intercepts the
    // dispatched event for both decoded and Spotify queue slots.
    if self.queue_owns_playback() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::PreviousTrack);
      return;
    }
    // A decoded source owns the session: route to its dispatcher, never to the
    // paused librespot. Preserve the ">= 3s restarts current, else previous"
    // semantics (radio no-ops both Seek and PreviousTrack).
    if self.active_decoded_source() {
      if self.song_progress_ms >= 3_000 && !self.youtube_change_pending() {
        self.dispatch(IoEvent::Seek(0));
      } else {
        self.dispatch(IoEvent::PreviousTrack);
      }
      self.song_progress_ms = 0;
      return;
    }
    if self.song_progress_ms >= 3_000 {
      // If more than 3 seconds into the song, restart from beginning

      // Fallback for external devices
      self.dispatch_spotify_fallback(IoEvent::Seek(0));
    } else {
      // If less than 3 seconds in, go to previous track

      // Fallback for external devices
      self.dispatch_spotify_fallback(IoEvent::PreviousTrack);
    }
  }

  pub fn force_previous_track(&mut self) {
    if self.relay_party_transport(PlaybackAction::ForcePrevTrack) {
      return;
    }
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
    // A decoded source owns the session: route to its dispatcher, never to the
    // paused librespot. The source handles or no-ops ForcePreviousTrack.
    if self.active_decoded_source() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::ForcePreviousTrack);
      return;
    }

    self.song_progress_ms = 0;
    self.dispatch_spotify_fallback(IoEvent::ForcePreviousTrack);
  }

  pub fn next_track(&mut self) {
    if self.relay_party_transport(PlaybackAction::NextTrack) {
      return;
    }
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
    // A decoded source (local/subsonic/radio/youtube) owns the session: route to
    // its dispatcher, never to the paused librespot. The source handles or
    // no-ops NextTrack (radio has no queue).
    if self.active_decoded_source() {
      self.song_progress_ms = 0;
      self.dispatch(IoEvent::NextTrack);
      return;
    }
    // A native-Spotify context, live or parked, with items waiting in the
    // queue: suspend it (skip semantics) and hand the sink to the queue instead
    // of Spirc-advancing the context. (`queue_owns_playback` is already handled
    // above, so here the context, not a queued track, is playing.)
    // Use native streaming player for instant control (bypasses event channel latency)

    // Fallback for external devices
    self.dispatch_spotify_fallback(IoEvent::NextTrack);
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

  /// Start playback of a Spotify context URI, optionally from a 0-based track
  /// offset. The context twin of [`Self::start_playback_uris`].
  #[cfg_attr(not(feature = "scripting"), allow(dead_code))]
  pub(crate) fn start_playback_context(&mut self, context_uri: String, offset: Option<usize>) {
    self.dispatch(IoEvent::StartPlayback(Some(context_uri), None, offset));
  }

  /// Start playback of one track URI as the first track inside a Spotify
  /// context URI. The third start shape beside the two twins above: the
  /// network layer deliberately does not trim the uri list when a context is
  /// present, which is what keeps the selected track first under shuffle.
  #[cfg_attr(not(feature = "scripting"), allow(dead_code))]
  pub(crate) fn start_playback_track_in_context(&mut self, context_uri: String, track_uri: String) {
    self.dispatch(IoEvent::StartPlayback(
      Some(context_uri),
      Some(vec![track_uri]),
      Some(0),
    ));
  }

  /// Transfer Spotify playback to a Connect device, refused while another
  /// source owns the sink.
  pub(crate) fn transfer_playback_to_device(&mut self, device_id: String, persist: bool) {
    if self.active_decoded_source() {
      self.set_status_message(self.strings().status.app.another_source_playing, 4);
      return;
    }
    self.dispatch(IoEvent::TransferPlaybackToDevice(device_id, persist));
  }

  pub fn copy_song_url(&mut self) {
    info!("copying song url to clipboard");
    let Some(clipboard) = &mut self.clipboard else {
      self.set_status_message(self.strings().status.app.clipboard_unavailable, 3);
      return;
    };

    if let Some(CurrentPlaybackContext {
      item: Some(item), ..
    }) = &self.current_playback_context
    {
      match item {
        PlayableItem::Track(track) => {
          let track_id = track.id.as_ref().map(|id| id.id().to_string());

          match track_id {
            Some(id) if !id.is_empty() => {
              let url = format!("https://open.spotify.com/track/{}", id);
              match clipboard.set_text(url.clone()) {
                Ok(()) => self.set_status_message(self.strings().status.app.link_copied(&url), 3),
                Err(e) => {
                  self.handle_error_with_message(
                    anyhow!("failed to set clipboard content: {}", e),
                    self
                      .strings()
                      .status
                      .app
                      .clipboard_set_failed(&e.to_string()),
                  );
                }
              }
            }
            _ => {
              self.handle_error_with_message(
                anyhow!("Track has no ID"),
                self.strings().status.app.track_no_id.to_string(),
              );
            }
          }
        }
        PlayableItem::Episode(episode) => {
          let episode_id = episode.id.id().to_string();
          let url = format!("https://open.spotify.com/episode/{}", episode_id);
          match clipboard.set_text(url.clone()) {
            Ok(()) => self.set_status_message(self.strings().status.app.link_copied(&url), 3),
            Err(e) => {
              self.handle_error_with_message(
                anyhow!("failed to set clipboard content: {}", e),
                self
                  .strings()
                  .status
                  .app
                  .clipboard_set_failed(&e.to_string()),
              );
            }
          }
        }
        _ => {}
      }
    }
  }

  pub fn copy_album_url(&mut self) {
    info!("copying album url to clipboard");
    let Some(clipboard) = &mut self.clipboard else {
      self.set_status_message(self.strings().status.app.clipboard_unavailable, 3);
      return;
    };

    if let Some(CurrentPlaybackContext {
      item: Some(item), ..
    }) = &self.current_playback_context
    {
      match item {
        PlayableItem::Track(track) => {
          let album_id = track.album.id.as_ref().map(|id| id.id().to_string());

          match album_id {
            Some(id) if !id.is_empty() => {
              let url = format!("https://open.spotify.com/album/{}", id);
              match clipboard.set_text(url.clone()) {
                Ok(()) => self.set_status_message(self.strings().status.app.link_copied(&url), 3),
                Err(e) => {
                  self.handle_error_with_message(
                    anyhow!("failed to set clipboard content: {}", e),
                    self
                      .strings()
                      .status
                      .app
                      .clipboard_set_failed(&e.to_string()),
                  );
                }
              }
            }
            _ => {
              self.handle_error_with_message(
                anyhow!("Album has no ID"),
                self.strings().status.app.album_no_id.to_string(),
              );
            }
          }
        }
        PlayableItem::Episode(episode) => {
          let show_id = episode.show.id.id().to_string();
          let url = format!("https://open.spotify.com/show/{}", show_id);
          match clipboard.set_text(url.clone()) {
            Ok(()) => self.set_status_message(self.strings().status.app.link_copied(&url), 3),
            Err(e) => {
              self.handle_error_with_message(
                anyhow!("failed to set clipboard content: {}", e),
                self
                  .strings()
                  .status
                  .app
                  .clipboard_set_failed(&e.to_string()),
              );
            }
          }
        }
        _ => {}
      }
    }
  }
}

#[cfg(test)]
mod devices_tests {
  use super::*;

  #[test]
  fn caching_a_device_list_bumps_the_devices_revision() {
    let mut app = App::default();
    let before = app.display_revisions().get(DisplayDomain::Devices);

    app.set_devices(DevicePayload { devices: vec![] });

    assert_eq!(app.devices().map(|p| p.devices.len()), Some(0));
    assert_eq!(
      app.display_revisions().get(DisplayDomain::Devices),
      before + 1
    );
  }
}
