//! Plugin-facing domain facade.
//!
//! Serde-serializable snapshots with string IDs/URIs only. third-party model types must never leak
//! through this boundary: that is the compatibility contract for the scripting API.
//! Callers receive only the plain structs defined here.

#![allow(dead_code)]

use crate::core::app::App;
use crate::infra::media_metadata::current_playback_snapshot;
use crate::infra::queue::RepeatMode;
use serde::{Deserialize, Serialize};

pub const API_VERSION: u32 = 7;

/// A popup dialog produced by a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginPopup {
  pub title: String,
  pub lines: Vec<PopupLine>,
}

/// A single line in a [`PluginPopup`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PopupLine {
  pub text: String,
  pub fg: Option<crate::core::theme::Color>,
  pub bold: bool,
  pub italic: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
  pub uri: Option<String>,
  pub name: String,
  /// Display artist names. Mirrors `artist_refs[*].name`; retained for the
  /// `api_version = 4` scripting contract (plugins read `track.artists`).
  pub artists: Vec<String>,
  /// Display album name. Retained for the scripting contract.
  pub album: String,
  pub duration_ms: u64,
  // --- Fields below are additive (added after the first release). They only ever ADD keys to the
  // serialized snapshot, so the `api_version = 4` plugin contract is preserved. ---
  /// The source's track id (`None` for unknown tracks).
  #[serde(default)]
  pub id: Option<String>,
  /// The source's id of the track's album, when known.
  #[serde(default)]
  pub album_id: Option<String>,
  /// Structured, navigable artist references (id + name). Populated when the
  /// source provides per-artist data; empty when only a combined display string
  /// is available (e.g. native-playback snapshots).
  #[serde(default)]
  pub artist_refs: Vec<ArtistRef>,
  #[serde(default = "default_true")]
  pub is_playable: bool,
  #[serde(default)]
  pub is_local: bool,
  #[serde(default)]
  pub track_number: u32,
  #[serde(default)]
  pub explicit: bool,
  /// A directly-fetchable cover-art image URL for this track, when the source
  /// can provide one (a YouTube thumbnail, for one). `None` for
  /// sources without per-track art. Additive: only adds a key to the serialized
  /// snapshot, preserving the api_version = 4 plugin contract.
  #[serde(default)]
  pub image_url: Option<String>,
  /// Release date of the track's album as the source reports it: `YYYY`,
  /// `YYYY-MM` or `YYYY-MM-DD`, or only the year. An unknown date reads as
  /// `0000`. `None` when the source has no date. Additive: only adds a key to the serialized
  /// snapshot, preserving the api_version = 4 plugin contract.
  #[serde(default)]
  pub release_date: Option<String>,
  // Identity of a generated title, retained when a queue is saved and restored.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub generated_name: Option<GeneratedTrackName>,
}

/// Generated track titles are translated at display time; real tags stay literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeneratedTrackName {
  LocalUnknown,
}

impl GeneratedTrackName {
  pub fn display_name<'a>(
    name: &'a str,
    generated: Option<Self>,
    strings: &crate::core::i18n::Strings,
  ) -> &'a str {
    match generated {
      Some(Self::LocalUnknown) => strings.status.infra.local_unknown_track,
      None => name,
    }
  }
}

impl TrackInfo {
  pub fn display_name<'a>(&'a self, strings: &crate::core::i18n::Strings) -> &'a str {
    GeneratedTrackName::display_name(&self.name, self.generated_name, strings)
  }

  pub fn displayed(&self, strings: &crate::core::i18n::Strings) -> Self {
    Self {
      name: self.display_name(strings).to_owned(),
      ..self.clone()
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackState {
  pub track: Option<TrackInfo>,
  pub is_playing: bool,
  pub progress_ms: u64,
  pub shuffle: bool,
  /// One of `"off"`, `"track"`, or `"context"`.
  pub repeat: String,
  pub volume_percent: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistInfo {
  /// In-memory identity for generated labels; frontends receive the rendered name.
  #[serde(skip)]
  pub generated_name: Option<GeneratedPlaylistName>,
  pub uri: String,
  pub name: String,
  /// Owner display name (falls back to the owner id when no display name is set).
  pub owner: String,
  pub track_count: u32,
  // --- Additive fields (added after the first release); see TrackInfo note above. ---
  /// The source's playlist id, when known.
  #[serde(default)]
  pub id: Option<String>,
  /// Owner's user id, when known. Used for ownership checks (the display
  /// `owner` is not stable for comparison).
  #[serde(default)]
  pub owner_id: Option<String>,
  #[serde(default)]
  pub collaborative: bool,
  #[serde(default)]
  pub public: Option<bool>,
  #[serde(default)]
  pub image_url: Option<String>,
}

/// Synthetic playlist names are rendered from the current table, never matched by text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratedPlaylistName {
  LocalRoot,
}

impl PlaylistInfo {
  pub fn display_name<'a>(&'a self, strings: &crate::core::i18n::Strings) -> &'a str {
    match self.generated_name {
      Some(GeneratedPlaylistName::LocalRoot) => strings.status.infra.local_root_folder,
      None => &self.name,
    }
  }
}

/// A navigable reference to an artist: optional source id plus display name.
///
/// Reused by [`TrackInfo`], [`AlbumInfo`], and [`ArtistInfo`]. `id` is `None`
/// for local/unknown sources or when the API omits it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ArtistRef {
  pub id: Option<String>,
  pub name: String,
}

/// Aggregated, source-agnostic search results. Sources without a given
/// capability simply leave the corresponding vector empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SearchResults {
  #[serde(default)]
  pub tracks: Vec<TrackInfo>,
  #[serde(default)]
  pub playlists: Vec<PlaylistInfo>,
}

/// Retained content of a plugin custom screen. Screens are retained-mode by
/// design: draw runs with `&App` only (the engine is unreachable there), so
/// plugins publish content via effects and the renderer just reads it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PluginScreenContent {
  pub title: String,
  pub widgets: Vec<PluginWidget>,
}

/// A size along one axis: an absolute cell count, or a percentage of the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginLength {
  Cells(u16),
  /// 1..=100 (validated at the API layer).
  Percent(u16),
}

/// How a [`PluginWidgetKind::CoverArt`] image is scaled into its area.
///
/// `Crop` (CSS `cover`) is deliberately not offered: the terminal image
/// renderer documents that cropping overdraws characters over graphics and
/// that some terminals misbehave when it does (Alacritty's sixel branch is
/// named explicitly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PluginCoverArtFit {
  /// Fit inside the area, keeping the aspect ratio, never upscaling.
  #[default]
  Contain,
  /// Like `Contain` but upscales an image smaller than the area.
  Scale,
}

/// A widget in a [`PluginScreenContent`].
///
/// `width`/`height` are per-axis size hints; only the one matching the parent
/// container's axis is used (the top level is an implicit vertical stack).
/// `None` means "share the remaining space evenly".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginWidget {
  pub kind: PluginWidgetKind,
  pub width: Option<PluginLength>,
  pub height: Option<PluginLength>,
}

impl PluginWidget {
  /// A widget with no size hints on either axis.
  pub fn new(kind: PluginWidgetKind) -> Self {
    Self {
      kind,
      width: None,
      height: None,
    }
  }
}

/// The content of a [`PluginWidget`]. `Row`/`Column` are pure layout containers:
/// they draw no border and no title, they only split their area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PluginWidgetKind {
  Paragraph {
    lines: Vec<PopupLine>,
    /// Whether `PageUp`/`PageDown` scrolling applies to this paragraph.
    /// Defaults to `true`, matching the `api_version = 5` behavior where every
    /// paragraph on a screen scrolled in lockstep.
    scroll: bool,
  },
  List {
    title: Option<String>,
    items: Vec<PopupLine>,
    /// 0-based index of the highlighted item.
    selected: Option<usize>,
  },
  Gauge {
    /// 0.0..=1.0 (clamped at the API layer).
    ratio: f64,
    label: Option<String>,
  },
  /// The current track's cover art, rendered from the app's already-decoded
  /// in-memory image. At most one may appear per screen.
  CoverArt {
    fit: PluginCoverArtFit,
  },
  Row {
    children: Vec<PluginWidget>,
  },
  Column {
    children: Vec<PluginWidget>,
  },
}

/// A queue item as exposed to plugins: an explicit `kind` plus its track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueItemSnapshot {
  /// Always `"track"`.
  pub kind: String,
  #[serde(default)]
  pub track: Option<TrackInfo>,
}

impl QueueItemSnapshot {
  pub fn from_track(track: &TrackInfo) -> Self {
    QueueItemSnapshot {
      kind: "track".to_string(),
      track: Some(track.clone()),
    }
  }
}

/// The playback queue as exposed to plugins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct QueueSnapshot {
  #[serde(default)]
  pub currently_playing: Option<QueueItemSnapshot>,
  #[serde(default)]
  pub items: Vec<QueueItemSnapshot>,
}

/// A single timestamped lyrics line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricsLineSnapshot {
  pub time_ms: u64,
  pub text: String,
}

/// Lyrics for the current track as exposed to plugins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LyricsSnapshot {
  /// One of `"not_started"`, `"loading"`, `"found"`, `"not_found"`.
  pub status: String,
  #[serde(default)]
  pub lines: Vec<LyricsLineSnapshot>,
}

/// Safe, plugin-visible behavior settings. Secrets and service credentials
/// (sync_token, relay_server_url, subsonic credentials, discord client id,
/// announcement feeds) are deliberately excluded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BehaviorSnapshot {
  pub seek_milliseconds: u32,
  pub volume_increment: u8,
  pub tick_rate_milliseconds: u64,
  pub animation_tick_rate_milliseconds: u64,
  pub enable_text_emphasis: bool,
  pub show_loading_indicator: bool,
  pub enforce_wide_search_bar: bool,
  pub liked_icon: String,
  pub shuffle_icon: String,
  pub repeat_track_icon: String,
  pub repeat_context_icon: String,
  pub playing_icon: String,
  pub paused_icon: String,
  pub set_window_title: bool,
  pub shuffle_enabled: bool,
  pub sidebar_width_percent: u8,
  pub playbar_height_rows: u16,
  pub library_height_percent: u8,
  /// Lowercased active source name, e.g. `"youtube"`.
  pub active_source: String,
}

/// User configuration as exposed to plugins: theme colors as config-file
/// strings plus safe behavior scalars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ConfigSnapshot {
  pub theme: std::collections::BTreeMap<String, String>,
  pub behavior: BehaviorSnapshot,
}

/// Build a [`ConfigSnapshot`] from the live user config and runtime state.
/// Theme colors use the same string forms `parse_theme_item` accepts (named or
/// `"r, g, b"`).
pub fn config_snapshot(
  config: &crate::core::user_config::UserConfig,
  runtime_state: &crate::core::state::RuntimeState,
) -> ConfigSnapshot {
  use crate::core::user_config::color_to_string;
  let t = &config.theme;
  let theme: std::collections::BTreeMap<String, String> = [
    ("active", t.active),
    ("analysis_bar", t.analysis_bar),
    ("analysis_bar_text", t.analysis_bar_text),
    ("banner", t.banner),
    ("background", t.background),
    ("error_border", t.error_border),
    ("error_text", t.error_text),
    ("header", t.header),
    ("highlighted_lyrics", t.highlighted_lyrics),
    ("hint", t.hint),
    ("hovered", t.hovered),
    ("inactive", t.inactive),
    ("playbar_background", t.playbar_background),
    ("playbar_progress", t.playbar_progress),
    ("playbar_progress_text", t.playbar_progress_text),
    ("playbar_text", t.playbar_text),
    ("selected", t.selected),
    ("text", t.text),
  ]
  .into_iter()
  .map(|(name, color)| (name.to_string(), color_to_string(color)))
  .collect();

  let b = &config.behavior;
  ConfigSnapshot {
    theme,
    behavior: BehaviorSnapshot {
      seek_milliseconds: b.seek_milliseconds,
      volume_increment: b.volume_increment,
      tick_rate_milliseconds: b.tick_rate_milliseconds,
      animation_tick_rate_milliseconds: b.animation_tick_rate_milliseconds,
      enable_text_emphasis: b.enable_text_emphasis,
      show_loading_indicator: b.show_loading_indicator,
      enforce_wide_search_bar: b.enforce_wide_search_bar,
      liked_icon: b.liked_icon.clone(),
      shuffle_icon: b.shuffle_icon.clone(),
      repeat_track_icon: b.repeat_track_icon.clone(),
      repeat_context_icon: b.repeat_context_icon.clone(),
      playing_icon: b.playing_icon.clone(),
      paused_icon: b.paused_icon.clone(),
      set_window_title: b.set_window_title,
      shuffle_enabled: runtime_state.shuffle_enabled,
      sidebar_width_percent: runtime_state.sidebar_width_percent,
      playbar_height_rows: runtime_state.playbar_height_rows,
      library_height_percent: runtime_state.library_height_percent,
      active_source: format!("{:?}", runtime_state.active_source).to_lowercase(),
    },
  }
}

/// Default for serde `is_playable` fields: a track/episode is assumed playable
/// unless the API explicitly says otherwise.
fn default_true() -> bool {
  true
}

// ---------------------------------------------------------------------------
// Mapping helpers
// ---------------------------------------------------------------------------

impl PlaybackState {
  pub fn repeat_from(mode: RepeatMode) -> String {
    match mode {
      RepeatMode::Off => "off".to_string(),
      RepeatMode::Track => "track".to_string(),
      RepeatMode::Context => "context".to_string(),
    }
  }
}

/// Build a [`PlaybackState`] from the current [`App`] state.
///
/// Returns `None` when nothing is playing.
pub fn playback_state(app: &App) -> Option<PlaybackState> {
  let snapshot = current_playback_snapshot(app)?;

  let track = TrackInfo {
    generated_name: None,
    uri: snapshot.item_uri.clone(),
    name: snapshot.metadata.title.clone(),
    artists: snapshot.metadata.artists.clone(),
    album: snapshot.metadata.album.clone(),
    duration_ms: snapshot.metadata.duration_ms as u64,
    id: None,
    album_id: None,
    // The snapshot carries a single combined artist display string, not
    // structured per-artist data, so there are no navigable refs to populate.
    artist_refs: Vec::new(),
    is_playable: true,
    is_local: false,
    track_number: 0,
    explicit: false,
    image_url: snapshot.metadata.image_url.clone(),
    release_date: None,
  };
  let repeat = snapshot
    .repeat
    .map(PlaybackState::repeat_from)
    .unwrap_or_else(|| "off".to_string());

  Some(PlaybackState {
    track: Some(track),
    is_playing: snapshot.is_playing,
    progress_ms: snapshot.progress_ms as u64,
    shuffle: snapshot.shuffle,
    repeat,
    volume_percent: Some(app.runtime_state.volume_percent),
  })
}

/// Stable plugin-facing name of a route. Exhaustive on purpose (no `_` arm):
/// adding a `RouteId` without naming it here is a compile error, keeping the
/// scripting contract in sync.
pub fn route_name(route: &crate::core::app::Route) -> String {
  use crate::core::app::RouteId;
  match &route.id {
    RouteId::LyricsView => "lyrics",
    RouteId::CoverArtView => "cover_art",
    RouteId::MiniPlayer => "miniplayer",
    RouteId::Error => "error",
    RouteId::Home => "home",
    RouteId::PlaylistDetail => "playlist_detail",
    RouteId::PlayQueue => "play_queue",
    RouteId::Player => "player",
    RouteId::Playlists => "playlists",
    RouteId::Search => "search",
    RouteId::SearchCollection => "search_collection",
    RouteId::TrackTable => "track_table",
    RouteId::Analysis => "analysis",
    RouteId::SourcePicker => "source_picker",
    RouteId::Dialog => "dialog",
    RouteId::AnnouncementPrompt => "announcement",
    RouteId::RecapPrompt => "recap_prompt",
    RouteId::ExitPrompt => "exit_prompt",
    RouteId::Settings => "settings",
    RouteId::HelpMenu => "help",
    RouteId::Queue => "queue",
    RouteId::Friends => "friends",
    RouteId::Stats => "stats",
    RouteId::PluginScreen(name) => return format!("plugin:{name}"),
  }
  .to_string()
}

// ---------------------------------------------------------------------------
// Snapshot serializers for plugin data reads
// ---------------------------------------------------------------------------

/// The local YouTube playlists.
pub fn playlists_snapshot(app: &App) -> Vec<PlaylistInfo> {
  app.youtube_playlists().clone()
}

/// The play queue: the playing track and the tracks waiting behind it.
pub fn queue_snapshot(app: &App) -> QueueSnapshot {
  QueueSnapshot {
    currently_playing: app.queue_now_track().map(QueueItemSnapshot::from_track),
    items: app
      .native_queue
      .iter()
      .map(QueueItemSnapshot::from_track)
      .collect(),
  }
}

/// The current search results (first page of each category).
pub fn search_results_snapshot(app: &App) -> SearchResults {
  SearchResults {
    tracks: app
      .search_results()
      .tracks
      .as_ref()
      .map(|p| p.items.clone())
      .unwrap_or_default(),
    playlists: app
      .search_results()
      .playlists
      .as_ref()
      .map(|p| p.items.clone())
      .unwrap_or_default(),
  }
}

/// Whether `app.lyrics`/`app.lyrics_status` describe the item playing *right now*.
///
/// The driver's shared track-change detector runs **after** the script engine's
/// tick, so on the tick a track changes the lyrics state still belongs to the
/// previous track. Without this check, `musicatui.get_lyrics` called from a
/// `track_change` handler - the obvious place to call it - sees a terminal
/// status, resolves synchronously, and hands the plugin the *previous* track's
/// lyrics; the one-shot callback is then spent by the time the real ones land.
///
/// `desired_lyrics_identity` is the detector's record of which item it last
/// published lyrics state for, keyed on the tracking snapshot, so comparing it
/// against the same snapshot detects exactly that window.
pub fn lyrics_state_is_current(app: &App) -> bool {
  match crate::infra::media_metadata::tracking_playback_snapshot(app) {
    // Nothing playing: the detector clears the identity.
    None => app.desired_lyrics_identity.is_none(),
    Some(snapshot) => {
      app.desired_lyrics_identity
        == Some((snapshot.metadata.title.clone(), snapshot.primary_artist()))
    }
  }
}

/// Lyrics for the current track, with the fetch status spelled out.
pub fn lyrics_snapshot(app: &App) -> LyricsSnapshot {
  use crate::core::app::LyricsStatus;
  let status = match app.lyrics_status() {
    LyricsStatus::NotStarted => "not_started",
    LyricsStatus::Loading => "loading",
    LyricsStatus::Found => "found",
    LyricsStatus::NotFound => "not_found",
  };
  LyricsSnapshot {
    status: status.to_string(),
    lines: app
      .lyrics()
      .map(|lines| {
        lines
          .iter()
          .map(|(time_ms, text)| LyricsLineSnapshot {
            time_ms: *time_ms as u64,
            text: text.clone(),
          })
          .collect()
      })
      .unwrap_or_default(),
  }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::{source::Source, state::RuntimeState, user_config::UserConfig};
  use std::sync::mpsc::channel;

  fn make_app() -> App {
    let (tx, _rx) = channel();
    App::new(tx, UserConfig::new())
  }

  // --- repeat_from ---

  #[test]
  fn repeat_off_maps_to_string() {
    assert_eq!(PlaybackState::repeat_from(RepeatMode::Off), "off");
  }

  #[test]
  fn repeat_track_maps_to_string() {
    assert_eq!(PlaybackState::repeat_from(RepeatMode::Track), "track");
  }

  #[test]
  fn repeat_context_maps_to_string() {
    assert_eq!(PlaybackState::repeat_from(RepeatMode::Context), "context");
  }

  // --- playback_state ---

  #[test]
  fn playback_state_returns_none_on_default_app() {
    let app = make_app();
    assert!(playback_state(&app).is_none());
  }

  // --- config_snapshot ---

  #[test]
  fn config_snapshot_uses_runtime_state_for_migrated_fields_without_mutating_config() {
    let mut config = UserConfig::new();
    config.behavior.volume_percent = Some(10);
    config.behavior.sidebar_width_percent = Some(20);
    config.behavior.playbar_height_rows = Some(6);
    config.behavior.library_height_percent = Some(30);

    let runtime_state = RuntimeState {
      shuffle_enabled: true,
      sidebar_width_percent: 42,
      playbar_height_rows: 12,
      library_height_percent: 64,
      active_source: Source::Bandcamp,
      ..RuntimeState::default()
    };

    let snapshot = config_snapshot(&config, &runtime_state);

    assert!(snapshot.behavior.shuffle_enabled);
    assert_eq!(snapshot.behavior.sidebar_width_percent, 42);
    assert_eq!(snapshot.behavior.playbar_height_rows, 12);
    assert_eq!(snapshot.behavior.library_height_percent, 64);
    assert_eq!(snapshot.behavior.active_source, "bandcamp");

    assert_eq!(config.behavior.volume_percent, Some(10));
    assert_eq!(config.behavior.sidebar_width_percent, Some(20));
    assert_eq!(config.behavior.playbar_height_rows, Some(6));
    assert_eq!(config.behavior.library_height_percent, Some(30));
  }
}
