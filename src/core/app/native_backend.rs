use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativePlaybackOrigin {
  Context,
  #[default]
  RawList,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeTrackKind {
  #[default]
  Track,
  Episode,
}

/// Immediate track info from native player for instant UI updates
/// Used to display track info immediately when skipping, before API responds
#[derive(Clone, Debug, Default)]
pub struct NativeTrackInfo {
  pub name: String,
  /// Individual credited artist names, in order. Kept structured (not a
  /// pre-joined display string) so the LRCLIB lookup can fall back to the
  /// primary artist alone for collaborations (#410). Join with `", "` for
  /// display.
  pub artists: Vec<String>,
  #[allow(dead_code)]
  pub album: String, // Reserved for future use (e.g., displaying album in playbar)
  pub duration_ms: u32,
  pub kind: NativeTrackKind,
  /// Album art URL carried by librespot's own `TrackChanged` payload, so cover
  /// art follows the track librespot is actually decoding. The polled Spotify
  /// context is not a usable source here: it lags by seconds after a skip, and
  /// for a natively queued track (played via a direct `player.load`, which Spirc
  /// never reports) it stays on the *previous* track for the whole song. (#402)
  pub image_url: Option<String>,
}

impl App {
  /// Rebuild the native backend on request: the way back after a start or a
  /// recovery that gave up, or for a session that looks live but is not.
  /// Under Soloist this restarts that engine instead (see
  /// `App::restart_soloist`). Exists in every build so the `Action` arm
  /// needs no `#[cfg]`.
  pub fn reconnect_native_streaming(&mut self) {
    if self.active_decoded_source() {
      self.set_status_message(self.strings().status.app.another_source_playing, 4);
      return;
    }
    self.set_status_message(self.strings().status.app.native_reconnect_unavailable, 6);
  }
}
