//! Capability-based media-source traits.
//!
//! A source is addressed by its URI **scheme** (`youtube:`, `soundcloud:`,
//! `bandcamp:`). [`MediaSource`] is the required minimum every source
//! implements; [`Searcher`] and [`PlaylistWriter`] are optional capabilities
//! discovered at runtime, so the UI can light up per source. All methods speak
//! the domain types from [`crate::core::plugin_api`].
//!
//! These use native `async fn` in traits, which is *not* `dyn`-compatible, so
//! routing by scheme dispatches over a closed enum of concrete sources rather
//! than `Box<dyn MediaSource>`.

#![allow(dead_code)]

use crate::core::plugin_api::{PlaylistInfo, SearchResults, TrackInfo};
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// The source the UI is currently scoped to: which catalog the sidebar, search
/// and capability gating reflect.
///
/// This is a **browse-scope** marker only: it never changes playback routing
/// (that stays URI-scheme driven via `route_local_event` + `App::local_playback`),
/// so switching the active source never interrupts what is currently playing.
///
/// The enum is deliberately unconditional: every variant compiles in every
/// build (including the slim `tui`-only CI build) so handlers and UI code
/// never need `#[cfg]`. Only the per-source *data loading* is gated behind that
/// source's feature (`local-files`, `subsonic`).
///
/// The serde derives are the action-vocabulary wire shape; the derived unit-
/// variant strings coincide with the `to_config_str()` tokens, while the
/// `state.yml` persistence keeps its own lenient hand-written helpers.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(from = "String")]
pub enum Source {
  #[default]
  YouTube,
  /// Bandcamp tracks through yt-dlp (feature `youtube`). Search only: no
  /// library, no playlists, no browse screen yet.
  Bandcamp,
  /// SoundCloud tracks through yt-dlp (feature `youtube`). Search only.
  SoundCloud,
}

impl From<String> for Source {
  /// A name that is not a source any more (state written by an older release)
  /// reads as the default source, so old files never fail to load.
  fn from(name: String) -> Self {
    Source::from_config_str(&name)
  }
}

impl Source {
  /// Every source, in display order. Add new sources here.
  pub const ALL: [Source; 3] = [Source::YouTube, Source::Bandcamp, Source::SoundCloud];

  /// The sources the `d` picker offers; Bandcamp and SoundCloud are search-only
  /// and have no browse screen.
  pub fn picker_sources() -> &'static [Source] {
    &[Source::YouTube]
  }

  /// Stable English name for CLI output, logs and protocol tokens.
  /// Interfaces use the active table's `sidebar.source_label` instead.
  pub fn label(&self) -> &'static str {
    crate::core::i18n::EN.sidebar.source_label(*self)
  }

  /// English first-run note for fixtures; interfaces use the active onboarding table.
  #[cfg(test)]
  pub fn note(&self) -> &'static str {
    crate::core::i18n::EN.onboarding.source_note(*self)
  }

  /// Config-file token used to persist the active source.
  /// Distinct from `label()` so the config key stays stable even if the
  /// display name changes.
  pub fn to_config_str(self) -> &'static str {
    match self {
      Source::YouTube => "YouTube",
      Source::Bandcamp => "Bandcamp",
      Source::SoundCloud => "SoundCloud",
    }
  }

  /// Parse the config-file token back to a `Source`.
  /// Unknown strings fall back to `YouTube` so old or hand-edited configs
  /// never break startup.
  pub fn from_config_str(s: &str) -> Self {
    match s {
      "YouTube" => Source::YouTube,
      "Bandcamp" => Source::Bandcamp,
      "SoundCloud" => Source::SoundCloud,
      _ => Source::YouTube,
    }
  }

  /// Whether this source can search its catalog (implements [`Searcher`]).
  pub fn supports_search(&self) -> bool {
    matches!(
      self,
      Source::YouTube | Source::Bandcamp | Source::SoundCloud
    )
  }

  /// Whether this source can mutate playlists: YouTube, through its local
  /// playlist file.
  pub fn supports_playlist_write(&self) -> bool {
    matches!(self, Source::YouTube)
  }
}

/// The required minimum every media source implements: browse playlists and the
/// tracks within them.
pub trait MediaSource {
  /// Human-readable source name shown in the UI (e.g. `"YouTube"`).
  fn name(&self) -> &str;

  /// URI scheme this source owns, without the colon (e.g. `"youtube"`). Used to route a URI to the source that can handle it.
  fn scheme(&self) -> &str;

  /// The user's playlists for this source.
  async fn playlists(&self) -> Result<Vec<PlaylistInfo>>;

  /// The tracks of a playlist, identified by its source-native URI.
  async fn tracks(&self, playlist_uri: &str) -> Result<Vec<TrackInfo>>;
}

/// Optional capability: search the source's catalog.
pub trait Searcher {
  async fn search(&self, query: &str) -> Result<SearchResults>;
}

/// Optional capability: mutate playlists (add/remove tracks by URI).
pub trait PlaylistWriter {
  async fn add_tracks(&self, playlist_uri: &str, track_uris: &[String]) -> Result<()>;
  async fn remove_tracks(&self, playlist_uri: &str, track_uris: &[String]) -> Result<()>;
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn serde_tokens_match_the_config_tokens() {
    for source in Source::ALL {
      let wire = serde_json::to_string(&source).unwrap();
      assert_eq!(wire, format!("\"{}\"", source.to_config_str()));
      assert_eq!(serde_json::from_str::<Source>(&wire).unwrap(), source);
    }
  }

  #[test]
  fn youtube_supports_search_and_playlist_writes() {
    assert!(Source::YouTube.supports_search());
    assert!(Source::YouTube.supports_playlist_write());
  }

  #[test]
  fn config_str_round_trips_every_source() {
    for source in Source::ALL {
      assert_eq!(Source::from_config_str(source.to_config_str()), source);
    }
  }
}
