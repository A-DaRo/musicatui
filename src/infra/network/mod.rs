#[cfg(feature = "art-decode")]
mod cover;
#[cfg(feature = "mcp-server")]
pub mod dj;
pub mod friends;
pub mod utils;

use self::utils::UtilsNetwork;
use crate::core::app::App;
use crate::core::source::Source;
use anyhow::anyhow;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

static SHARED_HTTP_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

/// A `reqwest::Client` owns a connection pool and is meant to be built once and
/// reused. The client is internally reference-counted, so the returned
/// `&'static` reference is shared cheaply across the friends service, the
/// announcement feed and the lyrics lookup.
pub fn shared_http_client() -> &'static reqwest::Client {
  SHARED_HTTP_CLIENT.get_or_init(|| {
    // These paths all return bounded, non-streaming responses, so a blanket
    // request timeout is safe. Without one, a post-connect read stall makes
    // `send()`/`text()` await forever on the serial IoEvent pump and freezes
    // the app. An explicit connect timeout bounds the TCP/TLS handshake.
    reqwest::Client::builder()
      .connect_timeout(Duration::from_secs(10))
      .timeout(Duration::from_secs(30))
      .build()
      .unwrap_or_else(|_| reqwest::Client::new())
  })
}

// Most variants are constructed by TUI handlers, so a headless build counts
// them as dead; every tui-enabled CI leg lints the enum in full. Never `cfg`
// a variant out for this - a build leg missing a feature would then compile
// clean while the feature is silently absent.
#[cfg_attr(not(all(feature = "tui", feature = "youtube")), allow(dead_code))]
pub enum IoEvent {
  /// Context URI, specific playable URIs, start offset.
  StartPlayback(Option<String>, Option<Vec<String>>, Option<usize>),
  Seek(u32),
  NextTrack,
  PreviousTrack,
  ForcePreviousTrack,
  Repeat(crate::infra::queue::RepeatMode),
  PausePlayback,
  ChangeVolume(u8),
  /// Play a cross-playlist from entry `start`: resolve its entries into the
  /// native queue and start it, in a random order when the flag is set. Consumed by
  /// `infra::youtube::dispatch::route_youtube_event`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  PlayCrossPlaylist(String, usize, bool),
  /// Reads the listen history and the YouTube sign-in into the startup screen's mix panes.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  /// Reads the autoplay mixes; the stamp says which load this is (see `App::publish_home_mixes`).
  LoadHomeMixes(u64),
  /// Looks up the copies of one entry on the other platforms and writes the ones found to the
  /// playlist file.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  FillCrossCopies {
    playlist: String,
    artist: String,
    title: String,
    duration_ms: Option<u64>,
  },
  /// Downloads the entries of an offline playlist that have no copy on disk yet. Consumed by the
  /// YouTube router, which runs the downloads on their own task.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  DownloadOfflinePlaylist {
    playlist: String,
  },
  /// Likes (`liked`) or unlikes the copy at `uri` on the platform it belongs to. Consumed by the
  /// YouTube router, which runs the call on its own task and reports the result to the Player view.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  SetPlatformLike {
    uri: String,
    liked: bool,
    /// Whether the Liked entry's Bandcamp copy was wishlisted as its album; a removal then takes the album out.
    album_wishlisted: bool,
  },
  /// Looks up the cover of a Bandcamp or SoundCloud track that has none in the app. The answer comes
  /// back to the App under `generation`; a late answer for an earlier lookup is dropped there.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  ResolveTrackArt {
    uri: String,
    generation: u64,
  },
  /// Starts the Home mix the play queue holds (its engine decides the recommenders); shuffled
  /// when the flag is set.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  StartHomeMix {
    shuffle: bool,
  },
  /// Asks the recommenders for the play queue's refill and hands the answer back to it. Consumed
  /// by `infra::youtube::dispatch::route_youtube_event`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  RefillPlayQueue(crate::core::engine::RefillRequest),
  /// Fetches the suggestions that follow the given tracks of the user queue (partial mode).
  /// Consumed by `infra::youtube::dispatch::route_youtube_event`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  FetchSeedSuggestions(Vec<crate::core::engine::SeedRequest>),
  /// Builds the opening of a mix for the play queue's preview screen (the first tracks the
  /// mix would play, from the given engine, or the queue's own engine when `None`). Consumed by
  /// `infra::youtube::dispatch::route_youtube_event`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  PreviewMix {
    title: String,
    origin: String,
    engine: Option<crate::core::engine::Engine>,
  },
  /// Starts the 30-second sample of a previewed track's copy, as sample `id` of the app's
  /// sample counter. Consumed by `infra::youtube::dispatch::route_youtube_event`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  StartPlayerSample {
    id: u64,
    uri: String,
  },
  /// Advance the native cross-source queue: play the next queued item, or resume
  /// the suspended per-source context when the queue drains. Consumed by
  /// `infra::queue::dispatch::route_queue_event` (wired first in the pump); it
  /// never reaches the network handler.
  AdvanceNativeQueue,
  /// Advance past a failed download or decode if the queue slot still carries
  /// this fetch ID. Consumed by the serial queue router.
  #[cfg(feature = "queue-download")]
  AdvanceNativeQueueAfterFetchFailure(u64),
  /// Give up the native queue slot without playing anything else: run the same
  /// teardown a drained queue does (stop the slot, resume the suspended
  /// context). Dispatched by the driver's tick when the slot's output device is
  /// gone and no replacement will open. Consumed by
  /// `infra::queue::dispatch::route_queue_event`; it never reaches the
  /// network handler. Only the decoded queue slot can lose a device, so in a
  /// build without a queueable decoded source nothing dispatches it.
  #[cfg_attr(not(feature = "audio-decode-queue"), allow(dead_code))]
  FinishNativeQueue,
  /// Replay the current track of the active decoded source (repeat-one). Consumed
  /// by the per-source routers (`route_local_event` / `route_subsonic_event` /
  /// `route_youtube_event`); it never reaches the network handler. Only
  /// dispatched by the runner tick under a decoded source feature.
  #[cfg_attr(not(feature = "audio-decode-queue"), allow(dead_code))]
  ReplayCurrentTrack,
  /// Pump-only envelope for an automatic transport from a decoded player.
  /// The pump checks the player identity before routing the nested event.
  #[cfg(feature = "audio-decode-queue")]
  DecodedFollowup(
    std::sync::Weak<crate::infra::audio::LocalPlayer>,
    Box<IoEvent>,
  ),
  FetchAnnouncements,
  /// Title, artists and duration in seconds of the track to look up on LRCLIB.
  GetLyrics(String, Vec<String>, f64),
  /// Fetch the current user's own friend code from spotatui.com
  GetFriendCode,
  /// Fetch the current user's friends list from spotatui.com
  GetFriends,
  /// Add a friend by their 6-character friend code
  AddFriendByCode(String),
  /// Add a friend by their spotatui.com user ID
  AddFriendById(String),
  /// Unfollow a friend by their spotatui.com user ID
  UnfollowFriend(String),
  /// Search spotatui.com users by display name or friend code
  SearchFriendUsers(String),
  /// Aggregate local listening history for the Stats screen
  LoadListeningStats(crate::infra::history::RecapPeriod),
  /// Export the shareable HTML recap and open it in the browser
  GenerateRecap(crate::infra::history::RecapPeriod),
  /// Run a YouTube search (YouTube Music, else yt-dlp) and populate `app.search_results`:
  /// the query, the source revision and the search generation.
  /// Only read by `infra::youtube::dispatch`; an inert no-op without the
  /// `youtube` feature.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  GetYouTubeSearchResults(String, u64, u64),
  /// Search SoundCloud or Bandcamp tracks (handled by `infra::youtube::dispatch`;
  /// a no-op on the network handler): the site, the query and the source revision.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  GetSiteSearchResults(Source, String, u64),
  /// Search one source for the combined three-source search: the source, the
  /// query and the search's generation. Handled by `infra::youtube::dispatch`,
  /// which reports the outcome back under that generation.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  GetMultiSourceSearch(crate::core::app::SearchSite, String, u64),
  /// List the tracks of an album or playlist found by the combined search, under the
  /// generation of its request. Handled by `infra::youtube::dispatch`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  GetCollectionTracks(crate::core::app::SearchCollection, u64),
  /// List the signed-in accounts' playlists for the import picker, under the request's
  /// generation. Handled by `infra::youtube::dispatch`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  GetImportPicker(u64),
  /// List a playlist and import it as a new cross playlist. Handled by
  /// `infra::youtube::dispatch`.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  ImportPlaylist(crate::core::app::SearchCollection),
  /// Load the local YouTube playlists file into the sidebar (handled by
  /// `infra::youtube::dispatch`; a no-op on the network handler).
  GetYouTubePlaylists,
  /// Open a local YouTube playlist's tracks in the shared track table,
  /// identified by its `youtube:playlist:` URI and track table epoch.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  GetYouTubeTracks(String, u64),
  /// Delete the local YouTube playlist with the given `youtube:playlist:` URI.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  DeleteYouTubePlaylist(String),
  /// Add a video (bare id or `youtube:` URI; metadata resolved from the browse
  /// views) to a local YouTube playlist (URI or bare id).
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  AddTrackToYouTubePlaylist(String, String),
  /// Remove a video (bare id or `youtube:` URI) from a local YouTube playlist.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  RemoveTrackFromYouTubePlaylist(String, String),
  /// Fetch and decode the current track's cover art (album-art URL, source
  /// thumbnail, or a local file's embedded picture). Dispatched by the shared
  /// track-change detector; handled off the `App` lock so the render loop never
  /// blocks on the download/decode.
  #[cfg(feature = "art-decode")]
  FetchCoverArt(crate::core::art::CoverArtRequest),
  /// A DJ tool call that searches or plays, its reply channel, and its deadline.
  ///
  /// The pump runs it on the service lane, so a slow search never holds a transport event.
  ///
  /// Boxed because the payload is much larger than the other variants.
  #[cfg(feature = "mcp-server")]
  DjToolCall(Box<crate::infra::dj::exec::ToolRequest>),
}

/// The handler side of the pump: every event the source routers did not take.
pub struct Network {
  pub app: Arc<Mutex<App>>,
}

impl Network {
  pub fn new(app: &Arc<Mutex<App>>) -> Self {
    Network {
      app: Arc::clone(app),
    }
  }

  /// Events that run on the concurrent service lane in `start_tokio`: their
  /// handlers touch only `self.app` (plus their own HTTP clients or
  /// `spawn_blocking`), so they execute on detached tasks with a throwaway
  /// `Network` instead of queueing behind the serial pump.
  pub fn runs_on_service_lane(io_event: &IoEvent) -> bool {
    #[cfg(feature = "art-decode")]
    if matches!(io_event, IoEvent::FetchCoverArt(_)) {
      return true;
    }
    #[cfg(feature = "mcp-server")]
    if matches!(io_event, IoEvent::DjToolCall(_)) {
      return true;
    }
    matches!(
      io_event,
      IoEvent::FetchAnnouncements
        | IoEvent::GetLyrics(..)
        | IoEvent::GetFriendCode
        | IoEvent::GetFriends
        | IoEvent::AddFriendByCode(_)
        | IoEvent::AddFriendById(_)
        | IoEvent::UnfollowFriend(_)
        | IoEvent::SearchFriendUsers(_)
        | IoEvent::LoadListeningStats(_)
        | IoEvent::GenerateRecap(_)
    )
  }

  /// The track table epoch a decoded-source list load was opened at. These
  /// loads keep their own loading flag instead of the global spinner, which may
  /// belong to a newer event by the time they finish.
  pub(crate) fn source_track_table_load_epoch(io_event: &IoEvent) -> Option<u64> {
    match io_event {
      IoEvent::GetYouTubeTracks(_, epoch) => Some(*epoch),
      _ => None,
    }
  }

  pub async fn handle_network_event(&mut self, io_event: IoEvent) {
    let on_service_lane = Self::runs_on_service_lane(&io_event);
    let source_load_epoch = Self::source_track_table_load_epoch(&io_event);
    let uses_spinner = !on_service_lane && source_load_epoch.is_none();

    match io_event {
      IoEvent::FetchAnnouncements => {
        self.fetch_announcements().await;
      }
      IoEvent::GetLyrics(track, artists, duration) => {
        self.get_lyrics(track, artists, duration).await;
      }
      #[cfg(feature = "art-decode")]
      IoEvent::FetchCoverArt(request) => {
        self.fetch_cover_art(request).await;
      }
      #[cfg(feature = "mcp-server")]
      IoEvent::DjToolCall(payload) => {
        self.run_dj_tool_call(*payload).await;
      }
      IoEvent::LoadListeningStats(period) => {
        self.load_listening_stats(period).await;
      }
      IoEvent::GenerateRecap(period) => {
        self.generate_recap(period).await;
      }
      IoEvent::GetFriendCode => {
        friends::handle_get_friend_code(self).await;
      }
      IoEvent::GetFriends => {
        friends::handle_get_friends(self).await;
      }
      IoEvent::AddFriendByCode(code) => {
        friends::handle_add_friend_by_code(self, code).await;
      }
      IoEvent::AddFriendById(user_id) => {
        friends::handle_add_friend_by_user_id(self, user_id).await;
      }
      IoEvent::UnfollowFriend(user_id) => {
        friends::handle_unfollow_friend(self, user_id).await;
      }
      IoEvent::SearchFriendUsers(query) => {
        friends::handle_search_friend_users(self, query).await;
      }
      // Everything else is consumed by a source router before it reaches here;
      // an event that falls through has nobody to act on it.
      _ => {}
    };

    let mut app = self.app.lock().await;
    if uses_spinner {
      app.is_loading = false;
    }
    if let Some(epoch) = source_load_epoch {
      app.finish_source_track_table_load(epoch);
    }
    app.note_display_changes();
  }

  /// Aggregate local listening history for the Stats screen. Reads the
  /// listens file off the runtime threads; never touches the network handler.
  async fn load_listening_stats(&mut self, period: crate::infra::history::RecapPeriod) {
    use crate::infra::history;

    let strings = self.strings().await;
    let result = tokio::task::spawn_blocking(move || {
      let listens = history::load_listens()?;
      let filtered = history::filter_listens_for_period(&listens, period);
      Ok::<_, anyhow::Error>((
        history::build_stats_data_with(&filtered, &listens, period, strings),
        history::compute_streaks(&listens),
      ))
    })
    .await
    .map_err(anyhow::Error::from)
    .and_then(|result| result);

    let mut app = self.app.lock().await;
    // A language change queues a fresh load. Neither data nor failure from
    // the superseded load may finish that new request's loading lifecycle.
    if !std::ptr::eq(strings, app.strings()) {
      return;
    }
    match result {
      Ok((stats, streaks)) => {
        app.listening_streaks = Some(streaks);
        app.land_listening_stats(period, stats);
      }
      Err(error) => {
        app.fail_listening_stats();
        {
          let strings = app.strings();
          app.handle_error_with_message(
            anyhow!("failed to load listening history: {}", error),
            strings.status.infra.history_failed(&error.to_string()),
          )
        };
      }
    }
  }

  /// Export the shareable HTML recap off the runtime threads and open it in
  /// the browser; reads only local history.
  async fn generate_recap(&mut self, period: crate::infra::history::RecapPeriod) {
    use crate::infra::history;

    let strings = crate::infra::app_strings(&self.app).await;
    let result = tokio::task::spawn_blocking(move || {
      let output_path = history::recap_output_path()?;
      let count = history::export_history_recap_with(period, &output_path, strings)?;
      Ok::<_, anyhow::Error>((output_path, count))
    })
    .await
    .map_err(anyhow::Error::from)
    .and_then(|result| result);

    match result {
      Ok((output_path, count)) => {
        if let Err(e) = open::that_detached(&output_path) {
          log::warn!("failed to open recap in browser: {}", e);
        }
        let mut app = self.app.lock().await;
        let strings = app.strings();
        app.set_status_message(
          strings
            .status
            .infra
            .recap_created(&output_path.display().to_string(), count),
          5,
        );
      }
      Err(error) => {
        let mut app = self.app.lock().await;
        let strings = app.strings();
        app.set_status_message(strings.status.infra.recap_failed(&error.to_string()), 5);
      }
    }
  }

  /// Snapshot the active table after releasing the app lock.
  async fn strings(&self) -> &'static crate::core::i18n::Strings {
    crate::infra::app_strings(&self.app).await
  }

  async fn show_status_message(&self, message: String, ttl_secs: u64) {
    self.app.lock().await.set_status_message(message, ttl_secs);
  }
}
