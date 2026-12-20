#![cfg_attr(
  not(any(feature = "discord-rpc", all(feature = "mpris", target_os = "linux"))),
  allow(dead_code)
)]

use crate::core::app::App;
use crate::infra::queue::RepeatMode;

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackMetadata {
  pub title: String,
  pub artists: Vec<String>,
  pub album: String,
  pub image_url: Option<String>,
  pub duration_ms: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackSnapshot {
  pub metadata: PlaybackMetadata,
  pub item_uri: Option<String>,
  pub progress_ms: u128,
  pub is_playing: bool,
  /// True only for internet-radio live streams (no track duration, ICY metadata).
  pub is_live: bool,
  pub shuffle: bool,
  pub repeat: Option<RepeatMode>,
}

impl PlaybackSnapshot {
  pub fn primary_artist(&self) -> String {
    self.metadata.artists.join(", ")
  }
}

pub fn current_playback_snapshot(app: &App) -> Option<PlaybackSnapshot> {
  playback_snapshot_with(app, Some(app.strings()))
}

/// History and track-change detection use stored metadata, so changing the
/// interface language cannot start another listen or restart a lyrics lookup.
pub fn tracking_playback_snapshot(app: &App) -> Option<PlaybackSnapshot> {
  playback_snapshot_with(app, None)
}

#[cfg_attr(not(feature = "audio-decode"), allow(unused_variables))]
fn playback_snapshot_with(
  app: &App,
  _strings: Option<&crate::core::i18n::Strings>,
) -> Option<PlaybackSnapshot> {
  // A decoded source owns the audio sink while its `*_playback` field is
  // `Some`. Progress and play-state are read live from the owning source's
  // player.
  #[cfg(feature = "audio-decode")]
  if let Some(snapshot) = source_playback_snapshot(app, _strings) {
    return Some(snapshot);
  }
  None
}

#[cfg(any(feature = "audio-decode", test))]
fn snapshot_track_title(
  stored_name: &str,
  generated_name: Option<crate::core::plugin_api::GeneratedTrackName>,
  strings: Option<&crate::core::i18n::Strings>,
) -> String {
  match strings {
    Some(strings) => crate::core::plugin_api::GeneratedTrackName::display_name(
      stored_name,
      generated_name,
      strings,
    ),
    None => stored_name,
  }
  .to_owned()
}

/// Build a [`PlaybackSnapshot`] for whichever decoded source
/// currently owns playback (at most one `*_playback` is `Some`). Metadata comes
/// from the source's stored track info; progress and play-state are read live
/// from its player. Returns `None` when no such source is active.
#[cfg(feature = "audio-decode")]
fn source_playback_snapshot(
  app: &App,
  strings: Option<&crate::core::i18n::Strings>,
) -> Option<PlaybackSnapshot> {
  // A radio-only build has no generated title to show.
  #[cfg(not(feature = "audio-decode-queue"))]
  let _ = strings;
  // The native queue slot playing a decoded track wins over every per-source
  // context: it is what is actually audible, and it drives the playbar / MPRIS /
  // cover art / lyrics via the shared track-change detector.
  #[cfg(feature = "audio-decode-queue")]
  if let Some(crate::infra::queue::QueueNowPlaying::Decoded(d)) = app.queue_now.as_ref() {
    let mut snapshot = source_snapshot(
      snapshot_track_title(&d.track.name, d.track.generated_name, strings),
      d.track.artists.clone(),
      d.track.album.clone(),
      d.track.duration_ms as u32,
      d.track.uri.clone(),
      d.track.image_url.clone(),
      d.player.position().as_millis(),
      !d.player.is_paused(),
      app,
    );
    // The native queue ignores the decoded shuffle/repeat modes (they belong to
    // the suspended source resumed once the queue drains), so don't advertise
    // them — mirroring the radio override and the playbar's hidden controls.
    snapshot.shuffle = false;
    snapshot.repeat = None;
    return Some(snapshot);
  }

  #[cfg(feature = "youtube")]
  if let Some(youtube) = app.youtube_playback.as_ref() {
    let track = youtube.tracks.get(youtube.index)?;
    return Some(source_snapshot(
      track.name.clone(),
      track.artists.clone(),
      track.album.clone(),
      duration_or_reported(track.duration_ms, youtube.player.mpv_duration()),
      track.uri.clone(),
      track.image_url.clone(),
      youtube.player.position().as_millis(),
      !youtube.is_paused(),
      app,
    ));
  }

  None
}

/// The cover URL to fetch in this process.
#[cfg(feature = "art-decode")]
pub fn cover_fetch_url(app: &App, snapshot: &PlaybackSnapshot) -> Option<String> {
  if snapshot.metadata.image_url.is_some() {
    return snapshot.metadata.image_url.clone();
  }
  let uri = snapshot.item_uri.as_deref()?;
  #[cfg(feature = "audio-decode-queue")]
  if let Some(crate::infra::queue::QueueNowPlaying::Decoded(d)) = app.queue_now.as_ref() {
    if d.track.uri.as_deref() == Some(uri) {
      if let Some(url) = d.track.image_url.clone() {
        return Some(url);
      }
    }
  }
  app.known_track_art(uri).or_else(|| fallback_art_url(uri))
}

/// The cover address a track's URI implies when the track carries none: a YouTube video's
/// thumbnail. SoundCloud and Bandcamp covers come only from their search answers.
#[cfg(all(feature = "art-decode", feature = "youtube"))]
fn fallback_art_url(uri: &str) -> Option<String> {
  let video_id = uri.strip_prefix("youtube:")?;
  Some(crate::infra::youtube::thumbnail_url_for_video_id(video_id))
}

#[cfg(all(feature = "art-decode", not(feature = "youtube")))]
fn fallback_art_url(_uri: &str) -> Option<String> {
  None
}

/// The length of a track in milliseconds: the catalogue's value, or, when the catalogue has none
/// (streams found by search carry no length), the length mpv reports for the loaded file.
/// Zero when neither is known.
#[cfg(feature = "youtube")]
fn duration_or_reported(catalogue_ms: u64, reported: Option<std::time::Duration>) -> u32 {
  if catalogue_ms > 0 {
    return catalogue_ms as u32;
  }
  reported.map_or(0, |length| {
    length.as_millis().min(u128::from(u32::MAX)) as u32
  })
}

/// Assemble a [`PlaybackSnapshot`] from a decoded source's fields. `image_url`
/// is a directly-fetchable cover-art URL when the source provides one (a
/// YouTube thumbnail, a SoundCloud or Bandcamp cover). Sources are always
/// treated as a single track; shuffle/repeat come from the player-global
/// decoded state.
#[cfg(feature = "audio-decode")]
#[allow(clippy::too_many_arguments)]
fn source_snapshot(
  title: String,
  artists: Vec<String>,
  album: String,
  duration_ms: u32,
  item_uri: Option<String>,
  image_url: Option<String>,
  progress_ms: u128,
  is_playing: bool,
  app: &App,
) -> PlaybackSnapshot {
  PlaybackSnapshot {
    metadata: PlaybackMetadata {
      title,
      artists,
      album,
      image_url,
      duration_ms,
    },
    item_uri,
    progress_ms,
    is_playing,
    is_live: false,
    shuffle: app.decoded_shuffle,
    repeat: Some(app.decoded_repeat),
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;
  use std::sync::mpsc::channel;

  fn app() -> App {
    let (tx, _rx) = channel();
    App::new(tx, crate::core::user_config::UserConfig::new())
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn a_track_without_a_catalogue_length_takes_the_length_mpv_reports() {
    use std::time::Duration;
    assert_eq!(
      duration_or_reported(201_000, Some(Duration::from_secs(5))),
      201_000
    );
    assert_eq!(
      duration_or_reported(0, Some(Duration::from_millis(187_420))),
      187_420
    );
    assert_eq!(duration_or_reported(0, None), 0);
  }

  #[test]
  fn generated_display_titles_change_without_changing_tracking_metadata() {
    use crate::core::i18n::EN;
    use crate::core::plugin_api::GeneratedTrackName;
    let mut alternate = EN;
    alternate.status.infra.local_unknown_track = "Alternate unknown title";
    let generated = Some(GeneratedTrackName::LocalUnknown);
    let stored = EN.status.infra.local_unknown_track;
    assert_eq!(snapshot_track_title(stored, generated, Some(&EN)), stored);
    assert_eq!(
      snapshot_track_title(stored, generated, Some(&alternate)),
      "Alternate unknown title"
    );
    assert_eq!(snapshot_track_title(stored, generated, None), stored);
    assert_eq!(snapshot_track_title(stored, None, Some(&alternate)), stored);
  }

  #[cfg(feature = "audio-decode")]
  #[test]
  fn decoded_snapshot_of_another_source_keeps_its_cover_url() {
    let snapshot = source_snapshot(
      "Video".to_string(),
      vec![],
      String::new(),
      0,
      Some("youtube:video:abc".to_string()),
      Some("https://i.ytimg.com/vi/abc/hq.jpg".to_string()),
      0,
      true,
      &app(),
    );
    assert_eq!(
      snapshot.metadata.image_url.as_deref(),
      Some("https://i.ytimg.com/vi/abc/hq.jpg")
    );
  }

  #[test]
  fn empty_playback_has_no_snapshot() {
    let app = app();

    assert_eq!(current_playback_snapshot(&app), None);
  }

  #[test]
  fn a_decoded_claim_with_no_session_has_no_snapshot() {
    let mut app = app();
    app.claim_decoded_sink(crate::core::source::Source::YouTube);

    assert_eq!(current_playback_snapshot(&app), None);
  }

  #[cfg(all(feature = "art-decode", feature = "youtube"))]
  #[test]
  fn a_youtube_track_without_an_image_falls_back_to_its_thumbnail() {
    assert_eq!(
      fallback_art_url("youtube:abc123def45").as_deref(),
      Some("https://i.ytimg.com/vi/abc123def45/hqdefault.jpg")
    );
    assert_eq!(fallback_art_url("soundcloud:lone/airglow"), None);
    assert_eq!(fallback_art_url("bandcamp:lone/airglow"), None);
  }
}
