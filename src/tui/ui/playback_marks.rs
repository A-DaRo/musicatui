//! The marks that show what plays now: an animated equalizer on the row of the track playing, a
//! spinner on the row of the track being fetched, and the same two glyphs beside the sidebar's
//! Player row. Every frame reads one `PlaybackMarks` so the rows agree with each other.

use crate::core::app::App;
use crate::infra::media_metadata::tracking_playback_snapshot;

/// The equalizer frames, cycled on the animation tick. Each is three cells wide.
pub const EQUALIZER_FRAMES: [&str; 4] = ["▁▃▅", "▂▅▇", "▃▇▅", "▅▃▂"];

/// The spinner frames, cycled on the animation tick. Each is one cell wide.
pub const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The width of a row's mark in cells, the equalizer's width.
pub const ROW_MARK_WIDTH: usize = 3;

/// What plays and what loads, read once per frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaybackMarks {
  /// The URI of the item the player is on.
  playing_uri: Option<String>,
  /// Whether that item is playing rather than paused.
  is_playing: bool,
  /// The URI of the track the native queue is fetching or decoding before it plays.
  loading_uri: Option<String>,
  /// The animation tick the frames are chosen from.
  tick: u64,
}

impl PlaybackMarks {
  /// The marks of the app as it stands, animated from its animation tick.
  pub fn of(app: &App) -> Self {
    let snapshot = tracking_playback_snapshot(app);
    PlaybackMarks {
      playing_uri: snapshot.as_ref().and_then(|s| s.item_uri.clone()),
      is_playing: snapshot.as_ref().is_some_and(|s| s.is_playing),
      loading_uri: loading_uri(app),
      tick: app.view.animation_tick,
    }
  }

  /// Whether a mark moves: an item plays or one loads. The frame loop ticks fast while it does.
  pub fn is_moving(&self) -> bool {
    self.loading_uri.is_some() || self.is_playing
  }

  /// The mark of a track row with `uri`: a spinner while it loads, the equalizer while it plays
  /// (its first frame while paused). `None` for every other row.
  pub fn row_mark(&self, uri: Option<&str>) -> Option<String> {
    let uri = uri?;
    if self.loading_uri.as_deref() == Some(uri) {
      return Some(format!("{}  ", self.spinner()));
    }
    if self.playing_uri.as_deref() == Some(uri) {
      return Some(self.equalizer().to_string());
    }
    None
  }

  /// The row mark or three blank cells, so a list keeps its text aligned.
  pub fn row_prefix(&self, uri: Option<&str>) -> String {
    self
      .row_mark(uri)
      .unwrap_or_else(|| " ".repeat(ROW_MARK_WIDTH))
  }

  /// The glyph after the sidebar's Player row: the equalizer while playing, the spinner while
  /// loading, nothing otherwise.
  pub fn player_glyph(&self) -> Option<String> {
    if self.loading_uri.is_some() {
      Some(self.spinner().to_string())
    } else if self.is_playing {
      Some(self.equalizer().to_string())
    } else {
      None
    }
  }

  /// The one-cell version of [`Self::player_glyph`], for the four-column sidebar strip.
  pub fn strip_glyph(&self) -> Option<String> {
    if self.loading_uri.is_some() {
      Some(self.spinner().to_string())
    } else if self.is_playing {
      let frame = EQUALIZER_FRAMES[self.frame_index(EQUALIZER_FRAMES.len())];
      // The middle bar of the frame stands for the whole equalizer in one cell.
      frame.chars().nth(1).map(String::from)
    } else {
      None
    }
  }

  /// The spinner's current frame.
  pub fn spinner(&self) -> &'static str {
    SPINNER_FRAMES[self.frame_index(SPINNER_FRAMES.len())]
  }

  /// The equalizer's current frame; the first one while paused.
  fn equalizer(&self) -> &'static str {
    if self.is_playing {
      EQUALIZER_FRAMES[self.frame_index(EQUALIZER_FRAMES.len())]
    } else {
      EQUALIZER_FRAMES[0]
    }
  }

  fn frame_index(&self, frames: usize) -> usize {
    (self.tick % frames as u64) as usize
  }
}

/// The track the native queue is fetching or decoding before it plays, while its download or
/// decode runs. The slot is published before the fetch, so this is true for the whole wait.
fn loading_uri(app: &App) -> Option<String> {
  #[cfg(feature = "audio-decode-queue")]
  if let Some(crate::infra::queue::QueueNowPlaying::Decoded(decoded)) = app.queue_now.as_ref() {
    if decoded.advancing {
      return decoded.track.uri.clone();
    }
  }
  let _ = app;
  None
}

/// Whether the frame loop must keep ticking for the marks: an item plays or loads.
pub fn marks_are_moving(app: &App) -> bool {
  PlaybackMarks::of(app).is_moving()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn marks(
    playing: Option<&str>,
    is_playing: bool,
    loading: Option<&str>,
    tick: u64,
  ) -> PlaybackMarks {
    PlaybackMarks {
      playing_uri: playing.map(str::to_string),
      is_playing,
      loading_uri: loading.map(str::to_string),
      tick,
    }
  }

  #[test]
  fn the_playing_row_cycles_the_equalizer_frames_on_the_tick() {
    let uri = Some("youtube:a");
    let frames: Vec<String> = (0..4)
      .map(|tick| {
        marks(Some("youtube:a"), true, None, tick)
          .row_mark(uri)
          .unwrap()
      })
      .collect();
    assert_eq!(frames, ["▁▃▅", "▂▅▇", "▃▇▅", "▅▃▂"]);
  }

  #[test]
  fn other_rows_get_no_mark_and_a_paused_track_keeps_its_first_frame() {
    assert_eq!(
      marks(Some("youtube:a"), true, None, 2).row_mark(Some("youtube:b")),
      None
    );
    assert_eq!(marks(Some("youtube:a"), true, None, 2).row_mark(None), None);
    assert_eq!(
      marks(Some("youtube:a"), false, None, 2).row_mark(Some("youtube:a")),
      Some("▁▃▅".to_string())
    );
  }

  #[test]
  fn a_loading_row_shows_the_spinner_instead_of_the_equalizer() {
    let loading = marks(Some("youtube:a"), true, Some("youtube:a"), 3);
    assert_eq!(loading.row_mark(Some("youtube:a")), Some("⠸  ".to_string()));
    assert_eq!(loading.player_glyph(), Some("⠸".to_string()));
    assert_eq!(loading.strip_glyph(), Some("⠸".to_string()));
  }

  #[test]
  fn the_player_glyph_shows_only_while_something_plays_or_loads() {
    assert_eq!(marks(None, false, None, 0).player_glyph(), None);
    assert_eq!(marks(Some("x"), false, None, 0).player_glyph(), None);
    assert_eq!(
      marks(Some("x"), true, None, 1).player_glyph(),
      Some("▂▅▇".to_string())
    );
    assert_eq!(
      marks(Some("x"), true, None, 1).strip_glyph(),
      Some("▅".to_string())
    );
  }

  #[test]
  fn the_prefix_keeps_the_width_of_a_mark_on_every_row() {
    let quiet = marks(None, false, None, 0);
    assert_eq!(quiet.row_prefix(Some("youtube:a")), "   ");
    assert_eq!(
      marks(Some("youtube:a"), true, None, 0)
        .row_prefix(Some("youtube:a"))
        .chars()
        .count(),
      3
    );
  }

  #[test]
  fn only_playing_or_loading_moves() {
    assert!(!marks(Some("x"), false, None, 0).is_moving());
    assert!(marks(Some("x"), true, None, 0).is_moving());
    assert!(marks(None, false, Some("y"), 0).is_moving());
  }
}
