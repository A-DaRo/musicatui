//! The playback summary the status bar reads, and the JSON line drawn from it.
//!
//! `spotatui status --follow` asks the running instance for a [`NowStatus`] over the
//! control channel and prints [`status_line`] for it. Nothing here touches the
//! terminal or the player, so the CLI and the tests use it directly.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use serde::{Deserialize, Serialize};

use crate::core::app::App;
use crate::core::cross_playlists::{candidate_site_for_uri, CandidateSite};
use crate::core::theme::{source_accent, Color};

/// The dim colour: nothing plays, or playback is paused.
const IDLE_COLOR: Color = Color::Rgb(0x6e, 0x76, 0x81);
/// The colour of a track from a source without an accent (Spotify, local files, radio).
const OTHER_COLOR: Color = Color::Rgb(0xc9, 0xd1, 0xd9);
const CONTROLS_HINT: &str = "[Click: expand | Middle: pause]";

/// The sources the status bar has an accent for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusSource {
  YouTube,
  SoundCloud,
  Bandcamp,
}

impl StatusSource {
  /// The two-letter tag in the tooltip.
  fn tag(self) -> &'static str {
    match self {
      StatusSource::YouTube => "YT",
      StatusSource::SoundCloud => "SC",
      StatusSource::Bandcamp => "BC",
    }
  }

  /// The `alt` value a status-bar module matches on.
  fn alt(self) -> &'static str {
    match self {
      StatusSource::YouTube => "youtube",
      StatusSource::SoundCloud => "soundcloud",
      StatusSource::Bandcamp => "bandcamp",
    }
  }

  fn accent(self) -> Color {
    match self {
      StatusSource::YouTube => source_accent::YOUTUBE_MUSIC,
      StatusSource::SoundCloud => source_accent::SOUNDCLOUD,
      StatusSource::Bandcamp => source_accent::BANDCAMP,
    }
  }

  /// The source a playable URI belongs to, if it is one of the three.
  pub fn from_uri(uri: &str) -> Option<Self> {
    match candidate_site_for_uri(uri)? {
      CandidateSite::YouTube => Some(StatusSource::YouTube),
      CandidateSite::SoundCloud => Some(StatusSource::SoundCloud),
      CandidateSite::Bandcamp => Some(StatusSource::Bandcamp),
    }
  }
}

/// What the status bar shows: the track on the player and the queue it belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NowStatus {
  /// A track is loaded, playing or paused.
  pub loaded: bool,
  /// The queue is fetching or decoding the track before it plays.
  #[serde(default)]
  pub loading: bool,
  /// The site the track comes from; `None` for sources without an accent.
  pub source: Option<StatusSource>,
  pub artist: String,
  pub title: String,
  pub position_ms: u64,
  pub duration_ms: u64,
  /// The URI of the copy that plays, when the track has one.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub item_uri: Option<String>,
  pub paused: bool,
  /// The cross playlist the track was started from, while it is still playing.
  pub playlist: Option<String>,
  /// The play queue's mode label, e.g. `Zero`.
  pub mode: String,
  /// The play queue's engine label, e.g. `YTM`.
  pub engine: String,
}

/// Reads the summary from the running player.
pub fn current(app: &App) -> NowStatus {
  let queue = app.play_queue();
  let mut status = NowStatus {
    item_uri: None,
    mode: queue.mode().label().to_string(),
    engine: queue.engine().label().to_string(),
    ..NowStatus::default()
  };
  status.loading = app.loading_track_uri().is_some();
  let Some(snapshot) = crate::infra::media_metadata::tracking_playback_snapshot(app) else {
    return status;
  };
  status.loaded = true;
  status.source = snapshot
    .item_uri
    .as_deref()
    .and_then(StatusSource::from_uri);
  status.artist = snapshot.primary_artist();
  status.title = snapshot.metadata.title.clone();
  status.position_ms = snapshot.progress_ms as u64;
  status.duration_ms = u64::from(snapshot.metadata.duration_ms);
  status.item_uri = snapshot.item_uri.clone();
  status.paused = !snapshot.is_playing;
  status.playlist = app.cross_playlist_playing(snapshot.item_uri.as_deref());
  status
}

#[derive(Serialize)]
struct Line {
  text: &'static str,
  alt: &'static str,
  color: String,
  tooltip: String,
}

fn hex(color: Color) -> String {
  match color {
    Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
    _ => format!("#{:02x}{:02x}{:02x}", 0x6e, 0x76, 0x81),
  }
}

/// `m:ss`, or `h:mm:ss` from an hour on.
fn clock(ms: u64) -> String {
  let secs = ms / 1000;
  let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
  if h > 0 {
    format!("{h}:{m:02}:{s:02}")
  } else {
    format!("{m:02}:{s:02}")
  }
}

fn tooltip(status: &NowStatus) -> String {
  let glyph = if status.paused { "⏸" } else { "▶" };
  let tag = status
    .source
    .map(|source| format!(" [{}]", source.tag()))
    .unwrap_or_default();
  let who = if status.artist.is_empty() {
    status.title.clone()
  } else {
    format!("{} — {}", status.artist, status.title)
  };
  let position = if status.duration_ms > 0 {
    format!(
      "{} / {}",
      clock(status.position_ms),
      clock(status.duration_ms)
    )
  } else {
    clock(status.position_ms)
  };
  let progress = match &status.playlist {
    Some(name) => format!("Playlist: {name} · {position}"),
    None => position,
  };
  format!(
    "{glyph}{tag} {who}\n{progress}\nMode: {}   {CONTROLS_HINT}",
    status.mode
  )
}

/// The one JSON line for an ashell custom module. Idle when nothing plays or the
/// playback is paused; the dim colour and `alt` say so.
pub fn status_line(status: &NowStatus) -> String {
  let (alt, color, tooltip) = if status.loading {
    ("loading", OTHER_COLOR, tooltip(status))
  } else if !status.loaded {
    ("idle", IDLE_COLOR, "Nothing playing".to_string())
  } else if status.paused {
    ("idle", IDLE_COLOR, tooltip(status))
  } else {
    match status.source {
      Some(source) => (source.alt(), source.accent(), tooltip(status)),
      None => ("other", OTHER_COLOR, tooltip(status)),
    }
  };
  render(alt, color, tooltip)
}

/// The line printed while no spotatui instance answers.
pub fn offline_line() -> String {
  render("idle", IDLE_COLOR, "spotatui is not running".to_string())
}

fn render(alt: &'static str, color: Color, tooltip: String) -> String {
  serde_json::to_string(&Line {
    text: "",
    alt,
    color: hex(color),
    tooltip,
  })
  .unwrap_or_default()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn bandcamp_paused() -> NowStatus {
    NowStatus {
      item_uri: None,
      loaded: true,
      loading: false,
      source: Some(StatusSource::Bandcamp),
      artist: "Artist".into(),
      title: "Title".into(),
      position_ms: 102_000,
      duration_ms: 151_000,
      paused: true,
      playlist: Some("Late Focus".into()),
      mode: "Zero".into(),
      engine: "1:1 YT ↔ SC".into(),
    }
  }

  #[test]
  fn idle_line_when_nothing_is_loaded() {
    assert_eq!(
      status_line(&NowStatus::default()),
      r##"{"text":"","alt":"idle","color":"#6e7681","tooltip":"Nothing playing"}"##
    );
  }

  #[test]
  fn paused_bandcamp_is_idle_with_the_pause_glyph_and_playlist() {
    assert_eq!(
      status_line(&bandcamp_paused()),
      concat!(
        r##"{"text":"","alt":"idle","color":"#6e7681","tooltip":"##,
        r##""⏸ [BC] Artist — Title\nPlaylist: Late Focus · 01:42 / 02:31\n"##,
        r##"Mode: Zero   [Click: expand | Middle: pause]"}"##
      )
    );
  }

  #[test]
  fn playing_youtube_uses_its_accent_and_play_glyph() {
    let status = NowStatus {
      item_uri: None,
      loaded: true,
      loading: false,
      source: Some(StatusSource::YouTube),
      artist: "Band".into(),
      title: "Song".into(),
      position_ms: 5_000,
      duration_ms: 0,
      paused: false,
      playlist: None,
      mode: "Partial".into(),
      engine: "YTM".into(),
    };
    assert_eq!(
      status_line(&status),
      concat!(
        r##"{"text":"","alt":"youtube","color":"#e5534b","tooltip":"##,
        r##""▶ [YT] Band — Song\n00:05\n"##,
        r##"Mode: Partial   [Click: expand | Middle: pause]"}"##
      )
    );
  }

  #[test]
  fn a_track_being_fetched_reports_the_loading_state() {
    let status = NowStatus {
      item_uri: None,
      loading: true,
      ..NowStatus::default()
    };
    assert!(status_line(&status).starts_with(r##"{"text":"","alt":"loading""##));
    let paused = NowStatus {
      item_uri: None,
      loading: false,
      ..bandcamp_paused()
    };
    assert!(status_line(&paused).starts_with(r##"{"text":"","alt":"idle""##));
  }

  #[test]
  fn offline_line_says_spotatui_is_not_running() {
    assert_eq!(
      offline_line(),
      r##"{"text":"","alt":"idle","color":"#6e7681","tooltip":"spotatui is not running"}"##
    );
  }

  #[test]
  fn a_track_from_another_source_is_not_idle() {
    let status = NowStatus {
      item_uri: None,
      source: None,
      ..bandcamp_paused()
    };
    let status = NowStatus {
      item_uri: None,
      paused: false,
      ..status
    };
    assert!(status_line(&status).starts_with(r##"{"text":"","alt":"other","color":"#c9d1d9""##));
  }

  #[test]
  fn long_tracks_show_hours() {
    assert_eq!(clock(3_723_000), "1:02:03");
  }
}
