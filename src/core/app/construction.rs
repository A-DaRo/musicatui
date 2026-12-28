use super::*;

impl Default for App {
  fn default() -> Self {
    App {
      spectrum_data: None,
      audio_capture_active: false,
      view: ViewState {
        search_hovered_block: SearchResultBlock::SongSearch,
        ..ViewState::default()
      },
      source_table_uri: None,
      playing_last_tick: false,
      pending_playlist_track_add: None,
      pending_playlist_track_removal: None,
      track_table_view: TrackTableView::default(),
      stats_period: RecapPeriod::ThirtyDays,
      stats_loading: false,
      stats_data: None,
      listening_streaks: None,
      session_plays: Vec::new(),
      youtube_playlists: Vec::new(),
      cross_playlists: Vec::new(),
      sign_ins: Default::default(),
      home_mixes: Default::default(),
      home_mixes_generation: 0,
      home_mixes_refresh_in: None,
      playlist_detail: None,
      save_overlay: None,
      last_playback_error: None,
      like_state: None,
      player_preview: None,
      player_sample: None,
      player_sample_count: 0,
      cross_file: Default::default(),
      cross_file_stamp: None,
      cross_file_loaded: false,
      home_playlists_stamp: None,
      home_listens: Vec::new(),
      home_playlist_plays: Default::default(),
      copy_lookups: Vec::new(),
      web_open_waits: Vec::new(),
      player_rematch: None,
      player_find: None,
      copy_unlink: None,
      copy_resume: None,
      track_art: std::collections::HashMap::new(),
      track_art_pending: None,
      track_art_generation: 0,
      track_art_misses: std::collections::HashSet::new(),
      offline_jobs: Vec::new(),
      import_picker: Default::default(),
      youtube_open_playlist: None,
      active_source: Source::default(),
      user_config: UserConfig::new(),
      strings: &crate::core::i18n::EN,
      system_language: crate::core::i18n::Language::En,
      localize_messages: true,
      runtime_state: RuntimeState::default(),
      state_path: None,
      navigation_stack: vec![DEFAULT_ROUTE],
      api_error: String::new(),
      api_error_expires_at: None,
      native_queue: Vec::new(),
      cross_playlist: None,
      queue_suspended: None,
      #[cfg(feature = "queue")]
      queue_now: None,
      #[cfg(feature = "queue")]
      queue_slot_desired_playing: true,
      track_table_epoch: 0,
      source_track_table_load_epoch: None,
      search_results: SearchResult::default(),
      multi_search: None,
      multi_search_generation: 0,
      multi_search_pending_mark: None,
      link_overlay: None,
      collection_loads: Vec::new(),
      collection_load_generation: 0,
      preview: None,
      play_queue: crate::core::engine::PlayQueue::new(
        crate::core::engine::AlgoMode::default(),
        crate::core::engine::Engine::default(),
        crate::core::engine::DEFAULT_BUFFER_SIZE,
      ),
      song_progress_ms: 0,
      last_tick_at: Instant::now(),
      seek_ms: None,
      last_source_seek: None,
      pending_source_seek: None,
      track_table: Default::default(),
      clipboard: Clipboard::new().ok(),
      is_loading: false,
      io_tx: None,
      pending_keybinding_persist: None,
      keybinding_runtime: KeybindingRuntimeState::default(),

      lyrics: None,
      lyrics_status: LyricsStatus::default(),
      desired_lyrics_identity: None,
      lyrics_synced: false,
      // Settings defaults
      settings_items: Vec::new(),
      settings_saved_items: Vec::new(),
      sleep_timer: None,
      listenbrainz: ListenBrainzState::default(),
      not_interested: {
        #[cfg(test)]
        {
          Default::default()
        }
        #[cfg(not(test))]
        {
          crate::core::paths::app_state_dir()
            .map(|d| {
              crate::core::not_interested::NotInterested::load(&d.join("not_interested.json"))
                .unwrap_or_default()
            })
            .unwrap_or_default()
        }
      },
      last_not_interested: None,
      #[cfg(not(any(target_os = "android", target_os = "ios")))]
      keepawake: Default::default(),
      // Sort menu defaults
      status_message: None,
      status_message_expires_at: None,
      status_message_is_error: false,
      state_save_due: None,
      pending_state_save_patch: PersistedRuntimeState::default(),
      state_save_error_reported: false,
      decoded_repeat: RepeatMode::Off,
      decoded_shuffle: false,
      #[cfg(feature = "youtube")]
      youtube_playback: None,
      #[cfg(feature = "youtube")]
      youtube_search: None,
      #[cfg(feature = "youtube")]
      youtube_search_generation: 0,
      #[cfg(any(test, feature = "audio-decode"))]
      decoded_sink_claim: None,
      #[cfg(all(feature = "mpris", target_os = "linux"))]
      mpris_manager: None,
      #[cfg(feature = "art-decode")]
      cover_art: crate::core::art::CoverArtStore::default(),
      #[cfg(feature = "art-decode")]
      desired_cover_art_key: None,
      #[cfg(feature = "art-decode")]
      cover_art_palette: None,
      #[cfg(feature = "art-decode")]
      cover_theme_state: crate::core::cover_theme::CoverThemeState::default(),
      #[cfg(feature = "art-decode")]
      theme_transition: None,
      #[cfg(feature = "dj-core")]
      dj: crate::infra::dj::DjState::default(),
      pending_plugin_commands: Vec::new(),
      plugin_data_generations: PluginDataGenerations::default(),
      display_revisions: DisplayRevisions::default(),
      playback_view: (None, 0),
      queue_view: Default::default(),
      plugin_screens: std::collections::BTreeMap::new(),
      pending_plugin_screen_keys: Vec::new(),
      plugin_playbar_segments: std::collections::BTreeMap::new(),
      plugin_popup: None,
      log_path: crate::core::paths::app_log_path().display().to_string(),
    }
  }
}

impl App {
  /// This app under a browse scope, for tests.
  #[cfg(all(test, feature = "tui"))]
  pub(crate) fn under_source(mut self, source: Source) -> App {
    self.active_source = source;
    self
  }

  /// This app without a system clipboard, for tests; `App::default()` opens
  /// one wherever the machine has it (macOS, a desktop session).
  #[cfg(all(test, feature = "tui"))]
  pub(crate) fn without_clipboard(mut self) -> App {
    self.clipboard = None;
    self
  }

  /// This app with song progress seeded, for tests.
  #[cfg(all(test, feature = "tui"))]
  pub(crate) fn with_song_progress(mut self, progress_ms: u128) -> App {
    self.song_progress_ms = progress_ms;
    self
  }

  #[cfg(test)]
  pub fn new(io_tx: Sender<IoEvent>, user_config: UserConfig) -> App {
    Self::new_with_state(
      io_tx,
      user_config,
      RuntimeState::default(),
      None,
      crate::core::i18n::Language::En,
    )
  }

  pub fn new_with_state(
    io_tx: Sender<IoEvent>,
    user_config: UserConfig,
    mut runtime_state: RuntimeState,
    state_path: Option<PathBuf>,
    system_language: crate::core::i18n::Language,
  ) -> App {
    let strings = user_config
      .behavior
      .language
      .resolve(system_language)
      .strings();
    // A saved Apple Music scope can outlive the build that offered it. Restore
    // only a source the current picker can select, keeping both mirrors in sync.
    let sources = Source::picker_sources();
    if !sources.contains(&runtime_state.active_source) {
      runtime_state.active_source = sources[0];
    }
    let active_source = runtime_state.active_source;
    let startup_route_id = match RouteId::from_config_str(&user_config.behavior.startup_route) {
      Some(id) => id,
      None => {
        log::warn!(
          "[config] startup_route '{}' is not a valid context-free route (valid: {}); using Home",
          user_config.behavior.startup_route,
          RouteId::STARTUP_OPTIONS
            .iter()
            .map(|r| r.to_config_str())
            .collect::<Vec<_>>()
            .join(", ")
        );
        RouteId::Home
      }
    };
    let startup_route = Route {
      id: startup_route_id,
      active_block: ActiveBlock::Empty,
      hovered_block: ActiveBlock::Library,
    };
    App {
      io_tx: Some(io_tx),
      user_config,
      strings,
      system_language,
      runtime_state,
      state_path,
      active_source,
      navigation_stack: vec![startup_route],
      ..App::default()
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn app_restoring(source: Source) -> App {
    let (tx, _rx) = std::sync::mpsc::channel();
    App::new_with_state(
      tx,
      UserConfig::new(),
      RuntimeState {
        active_source: source,
        ..RuntimeState::default()
      },
      None,
      crate::core::i18n::Language::En,
    )
  }

  #[test]
  fn fixtures_stay_english_beside_a_boot_using_chinese() {
    use crate::core::i18n::Language;
    for system in [Language::ZhHans, Language::ZhHant] {
      let (tx, _rx) = std::sync::mpsc::channel();
      let booted = App::new_with_state(
        tx.clone(),
        UserConfig::new(),
        RuntimeState::default(),
        None,
        system,
      );
      assert_eq!(booted.language(), system);
      let fixture = App::new(tx, UserConfig::new());
      assert_eq!(fixture.language(), Language::En);
      assert_eq!(fixture.strings().sidebar.library, "Library");
      assert_eq!(App::default().language(), Language::En);
    }
  }

  #[test]
  fn saved_source_is_preserved_when_the_current_picker_offers_it() {
    for &source in Source::picker_sources() {
      let app = app_restoring(source);
      assert_eq!(app.active_source, source);
      assert_eq!(app.runtime_state.active_source, source);
    }
  }
}
