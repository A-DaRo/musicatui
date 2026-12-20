use crate::core::action::LibraryTarget;
use crate::core::geometry::Viewport;
use crate::core::input::Key;
use crate::core::pagination::Paged;
use crate::core::pane::{Pane, PaneNode};
use crate::core::plugin_api::{PlaylistInfo, TrackInfo};
use crate::core::requirement::{availability, Availability, Capability, Requirement};
use crate::core::source::Source;
use crate::core::state::{PersistedRuntimeState, RuntimeState};
use crate::core::user_config::{
  color_to_string, key_to_config_string, normalize_tick_rate_milliseconds, UserConfig,
};
use crate::infra::history::{RecapPeriod, StatsData, StreakSummary};
use crate::infra::network::IoEvent;
#[cfg(feature = "queue")]
use crate::infra::queue::QueueNowPlaying;
use anyhow::anyhow;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
// Bare `Arc` here is only ever named by the streaming player, the MPRIS manager,
// and the decoded queue-slot accessors below (whose gate is the queueable
// sources, not `audio-decode` — a radio-only build has no queue slot).
#[cfg(any(feature = "queue", all(feature = "mpris", target_os = "linux")))]
use std::sync::Arc;
use std::{
  cmp::{max, min},
  collections::HashSet,
  time::{Duration, Instant},
};
use unicode_width::UnicodeWidthStr;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use arboard::Clipboard;
/// arboard has no Android or iOS backend, so the clipboard is never available there.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub enum Clipboard {}
#[cfg(any(target_os = "android", target_os = "ios"))]
impl Clipboard {
  fn new() -> Result<Self, ()> {
    Err(())
  }

  fn set_text(&mut self, _text: String) -> Result<(), std::convert::Infallible> {
    match *self {}
  }
}
use log::info;

use crate::infra::queue::RepeatMode;

#[cfg(test)]
use std::sync::mpsc::channel;

mod album_theme;
mod construction;
mod display_revisions;
mod dj;
mod friends;
mod help;
mod home;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod keep_awake;
mod keybindings;
mod layout;
mod library;
mod likes;
mod link_overlay;
mod localization;
mod lyrics;
mod models;
mod multi_search;
mod offline;
mod persistence;
mod play_queue;
mod playback_routing;
pub(crate) use playback_routing::PlaybackOwner;
#[cfg(test)]
pub(crate) use playback_routing::NOTHING_PLAYING_STATUS;
mod player_view;
mod playlist_import;
mod playlist_pages;
mod playlists;
mod plugins;
mod queue;
mod queue_suspend;
mod recap;
mod route;
mod save_overlay;
mod seek;
mod session;
mod settings_apply;
mod settings_schema;
mod shuffle_repeat;
mod status;
mod tick;
mod transport;
mod view;
mod views;
mod visualizer;
pub use views::View;
mod volume;
mod welcome;

#[cfg(test)]
mod test_support;

pub use display_revisions::*;
pub use friends::*;
pub use help::*;
pub use home::*;
pub use keybindings::*;
pub use likes::*;
pub use link_overlay::*;
pub use lyrics::*;
pub use models::*;
pub use multi_search::*;
pub use offline::*;
pub use player_view::*;
pub use playlist_import::*;
pub use playlists::*;
pub use plugins::*;
pub use route::*;
pub use save_overlay::*;
pub use session::*;
pub use settings_schema::*;
pub use status::*;
pub use view::*;

/// What the Playback revision counts: snapshot without position, and volume.
pub(crate) type PlaybackView = (Option<crate::infra::media_metadata::PlaybackSnapshot>, u32);

pub struct App {
  navigation_stack: Vec<Route>,
  /// Whether the last tick saw any source play.
  playing_last_tick: bool,
  pub spectrum_data: Option<crate::infra::audio::SpectrumData>,
  pub audio_capture_active: bool,
  /// Presentation state of the terminal frontend (cursors, scroll offsets, edit
  /// buffers, focus, popups, terminal geometry). See [`ViewState`]: handlers and
  /// draw functions write it freely; nothing outside `tui/` and these `App`
  /// methods should.
  pub view: ViewState,
  pub user_config: UserConfig,
  strings: &'static crate::core::i18n::Strings,
  system_language: crate::core::i18n::Language,
  localize_messages: bool,
  pub runtime_state: RuntimeState,
  pub state_path: Option<PathBuf>,
  /// The live error recorded by [`App::handle_error`], or empty when there is
  /// none. The `RouteId::Error` frame raised alongside it is a presentation
  /// *hint*, not the state: a frontend may draw it full-screen, render this
  /// string as a toast, or ignore it. Dismiss via [`App::clear_api_error`].
  api_error: String,
  /// When the live `api_error` stops being current. Stamped by `handle_error`,
  /// consumed by `App::expire_api_error` on the tick. `None` means none is live.
  api_error_expires_at: Option<Instant>,
  /// The native cross-source playback queue (FIFO). It is owned by the app
  /// and holds tracks from any source.
  pub native_queue: Vec<TrackInfo>,
  /// The cross playlist the native queue was started from, with the URIs of its
  /// entries. The status bar names it while the playing track is one of them.
  cross_playlist: Option<(String, Vec<String>)>,
  /// How to resume the underlying per-source context after the native queue
  /// drains. Populated when a track is queued over an active context.
  pub queue_suspended: Option<crate::core::queue::SuspendedContext>,
  /// What the native queue's playback slot is currently playing, if anything.
  /// Overlays the per-source `*_playback` contexts without mutating them (those
  /// are the context to resume). Gated to builds that can actually play a queued
  /// track — i.e. native streaming or a source with a finite track list, which
  /// excludes internet radio — and every read goes through the unconditional
  /// [`Self::queue_owns_playback`] accessor.
  #[cfg(feature = "queue")]
  pub queue_now: Option<crate::infra::queue::QueueNowPlaying>,
  /// Whether the queue slot should be playing. Set when a slot is published
  /// and on a user skip, flipped by the slot's pause/resume transport arms,
  /// cleared by a device removal; read by the paths that stage the next
  /// decoded item and by the suspended context's resume. Unlike
  /// `native_is_playing` this survives a backend teardown, so a recovery
  /// replay of the slot can honor a user's pause.
  #[cfg(feature = "queue")]
  pub queue_slot_desired_playing: bool,
  /// Decoded cover art for the current track plus its load status. The TUI
  /// renderer (`tui::cover_art`) caches its terminal protocols on this
  /// store's key.
  #[cfg(feature = "art-decode")]
  pub cover_art: crate::core::art::CoverArtStore,
  /// Image key currently desired by the UI. Detached decode results for older
  /// keys are discarded.
  #[cfg(feature = "art-decode")]
  pub desired_cover_art_key: Option<String>,
  /// Accent colors extracted from the current cover art. Stored even while
  /// Adaptive Theme is off, so toggling it on recolors immediately without a
  /// refetch. Cleared together with the art itself.
  #[cfg(feature = "art-decode")]
  cover_art_palette: Option<crate::core::cover_theme::AlbumPalette>,
  /// Whether an album-derived theme is applied, and the user theme to restore.
  #[cfg(feature = "art-decode")]
  cover_theme_state: crate::core::cover_theme::CoverThemeState,
  /// In-flight fade of the live theme, advanced by `update_on_tick`.
  #[cfg(feature = "art-decode")]
  theme_transition: Option<crate::core::cover_theme::ThemeTransition>,
  /// AI DJ session state: transcript, auto-queue toggle, vibe, and the
  /// generation counter that invalidates in-flight background work.
  #[cfg(feature = "dj-core")]
  pub dj: crate::infra::dj::DjState,
  /// Moves on every write that opens other rows in the track table, and on a radio request.
  track_table_epoch: u64,
  /// The epoch of the decoded-source list load in flight, cleared when the pump finishes it.
  source_track_table_load_epoch: Option<u64>,
  search_results: SearchResult,
  /// The combined three-source search on screen, when one was submitted.
  multi_search: Option<MultiSourceSearch>,
  /// The number of the newest combined search submitted.
  multi_search_generation: u64,
  /// The user queue and the algo buffer behind combined-search Enter and `a`.
  play_queue: crate::core::engine::PlayQueue,
  /// The opening of a mix or playlist shown on the play queue screen before Enter commits it.
  preview: Option<crate::core::engine::Preview>,
  /// The result marked with `m` (the "Pair with another result" row), while it waits for a result
  /// of another site.
  multi_search_pending_mark: Option<TrackInfo>,
  /// The open link overlay of `m` on a combined-search result.
  link_overlay: Option<LinkOverlay>,
  /// The track-list requests of albums and playlists: the detail's, and queue requests in flight.
  collection_loads: Vec<CollectionLoad>,
  /// The number of the newest collection track-list request.
  collection_load_generation: u64,
  pub song_progress_ms: u128,
  /// When `update_on_tick` last ran. Every frontend must drive the tick (see
  /// `core::driver`); `playback_position_ms` reports stale past 2s so one
  /// that stops ticking shows a loud error instead of a frozen playbar.
  last_tick_at: Instant,
  pub seek_ms: Option<u128>,
  /// Last time a decoded-source seek was dispatched (for throttling drags)
  last_source_seek: Option<Instant>,
  /// Pending decoded-source seek position (throttled; drags coalesce to the last target)
  pending_source_seek: Option<u32>,
  pub track_table: TrackTable,
  /// The user's local YouTube playlists (from `youtube_playlists.yml`), shown
  /// by the sidebar when the YouTube source is active. Unconditional for the
  /// same slim-build reason as [`radio_stations`](Self::radio_stations).
  youtube_playlists: Vec<PlaylistInfo>,
  /// The cross playlists of `cross_playlists.yml`, listed under the YouTube
  /// sidebar after the local YouTube playlists.
  cross_playlists: Vec<crate::core::cross_playlists::CrossPlaylistSummary>,
  /// Which services have a sign-in, as the Home header shows them.
  sign_ins: home::SignIns,
  /// The autoplay mixes the startup screen lists, as the mix loader last reported them.
  home_mixes: crate::core::app::HomeMixes,
  /// The stamp of the newest autoplay mix load; a load with an older stamp publishes nothing.
  home_mixes_generation: u64,
  /// Time left before the autoplay mixes are read again; `None` until the first load.
  home_mixes_refresh_in: Option<std::time::Duration>,
  /// The Playlist Detail screen's playlist, with its entries as the file last held them.
  playlist_detail: Option<crate::core::app::PlaylistDetail>,
  /// The Save overlay, when it is open.
  save_overlay: Option<crate::core::app::SaveOverlay>,
  /// The most recent playback failure ("Skipped …" or a fetch error), for the Player view.
  last_playback_error: Option<String>,
  /// The last like, with its platform state, for the Player view's ♥ line.
  like_state: Option<crate::core::app::LikeState>,
  /// The track the Player view shows instead of the playing one, while a preview is open.
  player_preview: Option<crate::core::plugin_api::TrackInfo>,
  /// The 30-second sample of the previewed track, while one plays.
  player_sample: Option<crate::core::app::PlayerSample>,
  /// Counts the samples started, so a finished sample never ends a later one.
  player_sample_count: u64,
  /// The cross-playlist file as it was last read, kept current by the tick.
  cross_file: crate::core::cross_playlists::CrossFile,
  /// The modification time of the file `cross_file` was read from.
  cross_file_stamp: Option<std::time::SystemTime>,
  /// The listening history, oldest first, as the history collector loaded it and then extended.
  home_listens: Vec<crate::infra::history::ListenRecord>,
  /// How many listens of the history each cross playlist holds, by name.
  home_playlist_plays: std::collections::BTreeMap<String, usize>,
  /// Copy lookups still running for entries saved through the overlay.
  copy_lookups: Vec<crate::core::app::CopyLookup>,
  /// Page openings started from the Player view whose outcome has not been shown yet.
  web_open_waits: Vec<crate::core::app::WebOpenWait>,
  /// The re-match of the playing track, while its copy lookups run.
  player_rematch: Option<crate::core::app::PlayerRematch>,
  /// The track the Player's find chooser is open for, while it is up.
  player_find: Option<crate::core::app::PlayerFind>,
  /// The artwork address of each track the user picked, by URI, for the cover lookup.
  track_art: std::collections::HashMap<String, String>,
  /// The current cover lookup of a Bandcamp or SoundCloud track: its generation and URI.
  track_art_pending: Option<(u64, String)>,
  /// Generations handed to lookups so far; the newest one is the only one whose answer applies.
  track_art_generation: u64,
  /// Tracks whose lookup found no cover, so the session does not look them up again.
  track_art_misses: std::collections::HashSet<String>,
  /// Offline downloads of playlists, running or finished, with their progress.
  offline_jobs: Vec<crate::core::app::OfflineJob>,
  /// The import prompt's picker: the playlists of the signed-in accounts.
  import_picker: crate::core::app::ImportPicker,
  /// The `youtube:playlist:` URI currently open in the shared track table, so
  /// the remove-track flow knows which playlist to edit.
  pub youtube_open_playlist: Option<String>,
  /// The source the UI is currently scoped to (sidebar, search, capability
  /// gating). Browse-scope only — never changes playback routing.
  pub active_source: Source,
  pub clipboard: Option<Clipboard>,
  pub is_loading: bool,
  io_tx: Option<Sender<IoEvent>>,
  pending_keybinding_persist: Option<PendingKeybindingPersist>,
  pub keybinding_runtime: KeybindingRuntimeState,

  pub active_announcement: Option<Announcement>,
  pending_announcements: Vec<Announcement>,
  /// Every announcement of the last fetched feed inside its time window, seen or not.
  announcement_feed: Vec<Announcement>,
  /// How many announcements of the batch on screen were dismissed.
  announcement_batch_dismissed: usize,
  lyrics: Option<Vec<(u128, String)>>,
  lyrics_status: LyricsStatus,
  /// Title/artist pair whose lyrics response is currently desired. Detached
  /// service responses must match this before mutating visible state.
  pub desired_lyrics_identity: Option<(String, String)>,
  /// Whether the current `lyrics` carry real LRC timestamps rather than
  /// synthesized evenly-spaced ones derived from plain lyrics.
  lyrics_synced: bool,
  // Settings screen state
  pub settings_items: Vec<SettingItem>,
  settings_saved_items: Vec<SettingItem>,
  /// A `file://` URI to start playing once the UI is up (set from `--play-file`).
  /// Consumed and cleared on first render.
  pub pending_play_file: Option<String>,
  /// Prevent idle/sleep during playback
  #[cfg(not(any(target_os = "android", target_os = "ios")))]
  keepawake: keep_awake::KeepAwake,
  /// The decoded-source list whose rows landed in the track table.
  source_table_uri: Option<String>,
  /// Track waiting in the add-to-playlist dialog.
  pub pending_playlist_track_add: Option<PendingPlaylistTrackAdd>,
  /// Track waiting in the remove-from-playlist confirmation.
  pub pending_playlist_track_removal: Option<PendingPlaylistTrackRemoval>,
  track_table_view: TrackTableView,
  /// Period shown on the Stats screen
  pub stats_period: RecapPeriod,
  /// Whether we're currently loading stats data
  stats_loading: bool,
  /// Aggregated listening stats for the Stats screen
  pub stats_data: Option<StatsData>,
  /// Cached listening streak summary (Home strip + Stats screen)
  pub listening_streaks: Option<StreakSummary>,
  /// The plays finished since this process started, oldest first.
  session_plays: Vec<SessionPlay>,
  /// Pending monthly recap popup (path + listen count)
  recap_prompt: Option<RecapPromptState>,
  /// Ephemeral status message shown in the playbar. Read through
  /// [`App::status_message`]; every writer is a setter in `status.rs`.
  status_message: Option<String>,
  /// When to clear the status message
  status_message_expires_at: Option<Instant>,
  /// True when the current status message is an error (blocks normal message overwrites)
  status_message_is_error: bool,
  /// Deadline for a debounced state save scheduled by auto-repeating runtime
  /// state changes such as volume and shuffle.
  state_save_due: Option<Instant>,
  /// Runtime-state patch waiting for the next debounced save.
  pending_state_save_patch: PersistedRuntimeState,
  /// Whether the current run of state-save failures has already been reported.
  /// A failed flush re-arms its own deadline, so the tick retries twice a
  /// second; without this latch the report would re-fire at that rate and pin
  /// the status bar into error mode, where `set_status_message` refuses to
  /// overwrite it and every ordinary message is dropped for the rest of the run.
  state_save_error_reported: bool,
  /// Player-global repeat mode for the decoded sources. Consulted by the
  /// auto-advance / skip logic and rendered in the source playbar. The native
  /// queue ignores it.
  pub decoded_repeat: RepeatMode,
  /// Player-global shuffle flag for the decoded sources. When set,
  /// the owning source's own queue is reordered in place (see `ShuffleBackup`),
  /// keeping the current track playing.
  pub decoded_shuffle: bool,
  /// The active YouTube playback session (multi-source, yt-dlp backed), or
  /// `None` when another backend owns playback. Same decoupling contract as
  /// [`subsonic_playback`](Self::subsonic_playback).
  #[cfg(feature = "youtube")]
  pub youtube_playback: Option<crate::infra::youtube::YouTubePlaybackState>,
  /// The YouTube search that runs off the pump; a newer search aborts it.
  #[cfg(feature = "youtube")]
  youtube_search: Option<tokio::task::AbortHandle>,
  /// The number of the newest YouTube search the user submitted.
  #[cfg(feature = "youtube")]
  youtube_search_generation: u64,
  /// The decoded source that claimed the audio sink: set when its start path
  /// takes the sink, kept when the session dies with nothing to replace it
  /// (a failed start, a lost output device), cleared when another start takes
  /// the sink. Covers the window in which every `*_playback` field
  /// is `None` for a source the user asked for.
  #[cfg(any(test, feature = "audio-decode"))]
  decoded_sink_claim: Option<Source>,
  /// Reference to MPRIS manager for emitting Seeked signals after native seeks
  #[cfg(all(feature = "mpris", target_os = "linux"))]
  pub mpris_manager: Option<Arc<crate::infra::mpris::MprisManager>>,

  // Friends screen state
  /// All friends fetched from spotatui.com (follows list)
  pub friends: Vec<FriendEntry>,
  /// Whether friends are currently loading from the API
  pub friends_loading: bool,
  /// Own friend code fetched from spotatui.com
  pub friend_code: Option<String>,
  /// Results from searching users by name
  pub friend_user_search_results: Vec<FriendSearchResult>,
  /// Timestamp of the last time friends were refreshed (for periodic polling)
  last_friends_refresh_at: Instant,

  // Create Playlist form state
  /// Commands queued by keybindings for the scripting engine to run.
  pub pending_plugin_commands: Vec<String>,
  /// Per-domain write counters driving async plugin data reads (see
  /// [`PluginDataKind`]). Ungated: the network layer bumps them in every build;
  /// only the scripting engine reads them.
  pub plugin_data_generations: PluginDataGenerations,
  display_revisions: DisplayRevisions,
  /// The playback view the Playback revision last counted.
  playback_view: PlaybackView,
  /// The queue view the Queue revision last counted: the native queue and the playing slot.
  queue_view: (Vec<TrackInfo>, Option<TrackInfo>),
  /// Retained content of plugin-registered custom screens, keyed by screen
  /// name. Written by script effects; read by the draw loop.
  pub plugin_screens:
    std::collections::BTreeMap<String, crate::core::plugin_api::PluginScreenContent>,
  /// Keys pressed while a plugin screen was focused: `(screen_name, key_string)`,
  /// drained by the script engine after each key event.
  pub pending_plugin_screen_keys: Vec<(String, String)>,
  /// Per-plugin playbar segments, keyed by plugin name (BTreeMap for deterministic order).
  pub plugin_playbar_segments: std::collections::BTreeMap<String, String>,
  /// Currently displayed plugin popup, if any.
  pub plugin_popup: Option<crate::core::plugin_api::PluginPopup>,
  /// Where this run's log file is being written, resolved once here so draw
  /// code can show it without doing the environment lookup every frame.
  pub log_path: String,
}

impl App {
  /// Clone the IoEvent sender so a spawned task (e.g. the MCP control socket) can
  /// dispatch events back into the pump without holding the `App` lock. `None`
  /// before the sender is wired up or after teardown.
  #[cfg_attr(not(feature = "mcp-server"), allow(dead_code))]
  pub fn io_tx_clone(&self) -> Option<Sender<IoEvent>> {
    self.io_tx.clone()
  }

  pub fn dispatch(&mut self, action: IoEvent) {
    self.try_dispatch(action);
  }

  fn try_dispatch(&mut self, action: IoEvent) -> bool {
    // `is_loading` will be set to false again after the async action has finished in network.rs
    self.is_loading = true;
    let Some(io_tx) = &self.io_tx else {
      return false;
    };
    if let Err(e) = io_tx.send(action) {
      self.is_loading = false;
      log::error!("Error from dispatch {}", e);
      return false;
    }
    true
  }

  /// [`Self::dispatch`] without setting `is_loading`.
  ///
  /// For work with its own progress surface. A DJ brain call runs for up to
  /// `dj_agent_timeout_secs` (minutes), and `dispatch` would pin the global
  /// spinner until the service-lane task finishes — the exact UX bug
  /// `DjState::thinking` exists to avoid, and the reason the MCP executor sends
  /// straight down the channel instead of dispatching.
  /// The Apple Music worker also uses it for the handoff it sends back to the
  /// pump, which is not a user-visible load.
  pub fn dispatch_without_spinner(&self, action: IoEvent) {
    if let Some(io_tx) = &self.io_tx {
      if let Err(e) = io_tx.send(action) {
        log::warn!("dispatch_without_spinner failed (shutting down?): {e}");
      }
    }
  }

  // Close the IO channel to allow the network thread to exit gracefully
  pub fn close_io_channel(&mut self) {
    self.io_tx = None;
    // App-side rebuild requests stop here; the install check refuses any
    // build that a player handler still starts.
  }
}
