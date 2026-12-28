use super::*;

pub(super) const DEFAULT_ROUTE: Route = Route {
  id: RouteId::Home,
  active_block: ActiveBlock::Empty,
  hovered_block: ActiveBlock::Library,
};

#[derive(PartialEq, Debug, Default)]
pub enum SearchResultBlock {
  SongSearch,
  PlaylistSearch,
  #[default]
  Empty,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DialogContext {
  AddTrackToPlaylistPicker,
  RemoveTrackFromPlaylistConfirm,
  PersistKeybindingFallback,
  /// Confirm deleting a local YouTube playlist (sidebar `D` under the
  /// YouTube source).
  YouTubePlaylistWindow,
  /// Confirm deleting a cross playlist from the startup screen or its detail screen: `y` deletes,
  /// any other key keeps it.
  DeleteCrossPlaylistConfirm,
  /// Confirm turning an offline playlist back to online, which deletes its downloaded copies:
  /// `y` does it, any other key keeps the copies.
  OfflineOffConfirm,
  /// Confirm removing one entry from the open Playlist Detail: `y` removes it, any other key
  /// keeps it.
  RemoveCrossEntryConfirm,
  /// Confirm unlinking one platform's copy from the track the Player shows: `y` unlinks it, any
  /// other key keeps it.
  UnlinkCopyConfirm,
  /// Confirm emptying the user queue on the play queue screen: `y` clears it, any other key
  /// keeps it.
  ClearPlayQueueConfirm,
  /// Ask whether the suggestions go into the playlist being saved from the play queue: `y`
  /// includes them, `n` leaves them out, Esc cancels the save.
  SavePlayQueueConfirm,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ActiveBlock {
  PlayBar,
  /// The audio visualizer screen.
  Analysis,
  Empty,
  Error,
  HelpMenu,
  PlaylistDetail,
  /// The play queue screen: now playing, the user queue and the algo continuation.
  PlayQueue,
  /// The Player view.
  Player,
  /// The Playlists view.
  Playlists,
  Home,
  Input,
  Library,
  MyPlaylists,
  SearchResultBlock,
  /// The Album/set detail: a collection's header and its tracks, under the Search view.
  SearchCollection,
  TrackTable,
  LyricsView,
  CoverArtView,
  MiniPlayer,
  /// The browse source picker (the `d` screen).
  SourcePicker,
  Dialog(DialogContext),

  ExitPrompt,
  Settings,
  Queue,
  Stats,
  /// The ListenBrainz view (key 6): login gate, stats, activity, and friends' listens.
  ListenBrainz,
  /// A plugin-registered custom screen (the screen name lives in
  /// [`RouteId::PluginScreen`]; `ActiveBlock` is `Copy` and can't carry it).
  /// Only script effects construct it.
  #[cfg_attr(not(feature = "scripting"), allow(dead_code))]
  PluginScreen,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum SidebarBlock {
  #[default]
  Library,
  Playlists,
}

impl From<SidebarBlock> for ActiveBlock {
  fn from(block: SidebarBlock) -> Self {
    match block {
      SidebarBlock::Library => ActiveBlock::Library,
      SidebarBlock::Playlists => ActiveBlock::MyPlaylists,
    }
  }
}

impl From<ActiveBlock> for SidebarBlock {
  fn from(block: ActiveBlock) -> Self {
    match block {
      ActiveBlock::Library => SidebarBlock::Library,
      ActiveBlock::MyPlaylists => SidebarBlock::Playlists,
      _ => SidebarBlock::Library, // fallback for non-sidebar blocks
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(clippy::enum_variant_names)]
pub enum InputContext {
  #[default]
  GlobalSearch,
  /// The name of a playlist being created on the startup screen or the Playlists view.
  NewPlaylistName,
  /// The new name of a playlist being renamed on the Playlists view.
  RenamePlaylist,
  /// The address of a playlist to import on the Playlists view, with the picker of the
  /// signed-in accounts' playlists below it.
  ImportPlaylist,
  /// The name of the playlist the play queue's picks are saved to.
  SaveQueueName,
}

#[derive(Clone, PartialEq, Debug)]
pub enum RouteId {
  /// The audio visualizer screen.
  Analysis,
  LyricsView,
  CoverArtView,
  MiniPlayer,
  Error,
  Home,
  /// The entries of one Playlist, with the copies each entry has.
  PlaylistDetail,
  /// The play queue screen (key 3).
  PlayQueue,
  /// The Player view: the playing or previewed track and its actions (key 4).
  Player,
  /// The Playlists view: every Playlist, to play, open or manage (key 5).
  Playlists,
  Search,
  /// The Album/set detail, pushed on the Search view.
  SearchCollection,
  TrackTable,
  /// The browse source picker.
  SourcePicker,
  Dialog,

  ExitPrompt,
  Settings,
  HelpMenu,
  Queue,
  Stats,
  /// The ListenBrainz view (key 6).
  ListenBrainz,
  /// A plugin-registered custom screen, keyed by its registered name.
  /// Only script effects construct it.
  #[cfg_attr(not(feature = "scripting"), allow(dead_code))]
  PluginScreen(String),
}

impl RouteId {
  /// Routes that can be shown at startup with no extra context (no album/artist
  /// id, search query, etc.). These are the only routes `startup_route` may
  /// select.
  pub const STARTUP_OPTIONS: &'static [RouteId] = &[RouteId::Home, RouteId::Stats];

  /// Parse a `startup_route` config token. Unknown / non-context-free strings
  /// return `None` (the caller logs a warning and falls back to Home).
  pub fn from_config_str(s: &str) -> Option<RouteId> {
    match s.trim().to_ascii_lowercase().as_str() {
      "home" => Some(RouteId::Home),
      "stats" => Some(RouteId::Stats),
      _ => None,
    }
  }

  /// The config-file token for this route (inverse of `from_config_str`).
  pub fn to_config_str(&self) -> &'static str {
    match self {
      RouteId::Home => "home",
      RouteId::Stats => "stats",
      _ => "home",
    }
  }
}

#[derive(Debug)]
pub struct Route {
  pub id: RouteId,
  pub active_block: ActiveBlock,
  pub hovered_block: ActiveBlock,
}

impl App {
  /// Opens the audio visualizer screen.
  pub fn get_audio_analysis(&mut self) {
    info!("entering audio visualizer view");
    if self.get_current_route().id != RouteId::Analysis {
      self.push_navigation_stack(RouteId::Analysis, ActiveBlock::Analysis);
    }
  }

  /// Open the browse source picker with the active source highlighted.
  pub(crate) fn open_source_picker(&mut self) {
    self.view.source_list_index = Source::picker_sources()
      .iter()
      .position(|s| *s == self.active_source)
      .unwrap_or(0);
    self.push_navigation_stack(RouteId::SourcePicker, ActiveBlock::SourcePicker);
  }

  /// Switch the active browse source and mirror + persist the choice so the
  /// selection survives restarts. Clears stale search results from the previous
  /// source and never interrupts playback (routing goes by URI scheme).
  pub fn set_active_source(&mut self, source: Source) {
    if self.active_source != source {
      self.cancel_youtube_search();
      self.display_revisions.bump(DisplayDomain::Source);
      self.view.playlist_scroll_offset.set(0);
      self.set_search_results(SearchResult::default());
    }
    self.active_source = source;
    self.runtime_state.active_source = source;
    self.persist_active_source();
  }

  /// Whether the active browse scope can serve a row or key.
  pub(crate) fn availability(&self, requirement: Requirement) -> Availability {
    availability(requirement, self.active_source)
  }

  /// Write the current browse scope to `state.yml`.
  pub(crate) fn persist_active_source(&mut self) {
    if let Err(e) = self.save_runtime_state(
      &crate::core::state::PersistedRuntimeState::active_source(self.runtime_state.active_source),
    ) {
      log::warn!("[source] failed to persist active_source: {e}");
    }
  }

  /// Fetch the sidebar data a browse source needs.
  pub(crate) fn load_source_sidebar(&mut self, source: Source) {
    let event = match source {
      Source::YouTube => IoEvent::GetYouTubePlaylists,
      Source::Bandcamp | Source::SoundCloud => return,
    };
    self.dispatch(event);
  }

  // The navigation_stack actually only controls the large block to the right of `library` and
  // `playlists`
  pub fn push_navigation_stack(&mut self, next_route_id: RouteId, next_active_block: ActiveBlock) {
    info!("navigating to {:?}", next_route_id);
    if !self
      .navigation_stack
      .last()
      .map(|last_route| last_route.id == next_route_id)
      .unwrap_or(false)
    {
      self.navigation_stack.push(Route {
        id: next_route_id,
        active_block: next_active_block,
        hovered_block: next_active_block,
      });
      self.display_revisions.bump(DisplayDomain::Route);
    }
  }

  pub fn pop_navigation_stack(&mut self) -> Option<Route> {
    info!("navigating back");
    if self.navigation_stack.len() == 1 {
      None
    } else {
      let popped = self.navigation_stack.pop();
      self.display_revisions.bump(DisplayDomain::Route);
      // Leaving the error screen dismisses the error. Done here rather than in
      // a key handler so every back path clears it (the escape key, the
      // configurable back key, a script's `Back`), and so a frontend with no
      // back key at all is not the odd one out. Keyed on the frame that was
      // POPPED, not on the new top: pressing `d` from the error page stacks the
      // device picker over it, and coming back must still show the message.
      if popped
        .as_ref()
        .is_some_and(|route| route.id == RouteId::Error)
      {
        self.clear_api_error();
      }
      popped
    }
  }

  /// Remove every frame still serving as the error screen.
  ///
  /// Matched on the id AND the block: a producer that rewrites the current
  /// frame in place could leave a `{ Error, Input }` frame holding text-input
  /// focus, and an id-only match would drop its keystrokes into the global
  /// bindings. No such producer exists today; such a frame no longer draws
  /// the error screen, so leaving it is harmless.
  ///
  /// Both `push_navigation_stack` and the frames below the top are covered:
  /// pushes dedupe only against the top frame, so navigating away and failing
  /// again buries a second error frame that would otherwise resurface later
  /// rendering an unrelated message, or an empty one.
  ///
  /// Cannot empty the stack: the bottom frame is `DEFAULT_ROUTE` (Home) or a
  /// `RouteId::STARTUP_OPTIONS` route, and `Error` is in neither.
  pub(super) fn drop_error_routes(&mut self) {
    self.drop_routes(RouteId::Error, ActiveBlock::Error);
  }

  /// Remove every frame with this id and block, wherever it sits in the stack.
  pub(super) fn drop_routes(&mut self, id: RouteId, block: ActiveBlock) {
    let before = self.navigation_stack.len();
    self
      .navigation_stack
      .retain(|route| !(route.id == id && route.active_block == block));
    if self.navigation_stack.len() != before {
      self.display_revisions.bump(DisplayDomain::Route);
    }
  }

  pub fn navigation_depth(&self) -> usize {
    self.navigation_stack.len()
  }

  pub fn get_current_route(&self) -> &Route {
    // if for some reason there is no route return the default
    self.navigation_stack.last().unwrap_or(&DEFAULT_ROUTE)
  }

  fn get_current_route_mut(&mut self) -> &mut Route {
    self.navigation_stack.last_mut().unwrap()
  }

  pub fn set_current_route_state(
    &mut self,
    active_block: Option<ActiveBlock>,
    hovered_block: Option<ActiveBlock>,
  ) {
    let current_route = self.get_current_route_mut();
    let before = (current_route.active_block, current_route.hovered_block);
    if let Some(active_block) = active_block {
      current_route.active_block = active_block;
    }
    if let Some(hovered_block) = hovered_block {
      current_route.hovered_block = hovered_block;
    }
    if (current_route.active_block, current_route.hovered_block) != before {
      self.display_revisions.bump(DisplayDomain::Route);
    }
  }

  /// Generate a listening recap: the selected period on the Stats screen
  /// when that screen is current, 30 days anywhere else.
  pub(crate) fn generate_recap(&mut self) {
    let period = if self.get_current_route().active_block == ActiveBlock::Stats {
      self.stats_period
    } else {
      RecapPeriod::ThirtyDays
    };
    self.dispatch(IoEvent::GenerateRecap(period));
  }

  /// A recap of the selected Stats period; a frontend with no Stats route asks for it by name.
  pub(crate) fn generate_stats_recap(&mut self) {
    self.dispatch(IoEvent::GenerateRecap(self.stats_period));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::test_support::*;

  fn route_rev(app: &App) -> u64 {
    app.display_revisions().get(DisplayDomain::Route)
  }

  #[test]
  fn pushing_a_new_route_bumps_the_route_revision_and_a_repeat_push_does_not() {
    let mut app = make_app_simple();
    let rev = route_rev(&app);

    app.push_navigation_stack(RouteId::Search, ActiveBlock::Input);
    assert_eq!(route_rev(&app), rev + 1);
    app.push_navigation_stack(RouteId::Search, ActiveBlock::Input);
    assert_eq!(route_rev(&app), rev + 1);
  }

  #[test]
  fn popping_a_route_bumps_the_route_revision_and_popping_the_last_does_not() {
    let mut app = make_app_simple();
    app.push_navigation_stack(RouteId::Search, ActiveBlock::Input);
    let rev = route_rev(&app);

    app.pop_navigation_stack();
    assert_eq!(route_rev(&app), rev + 1);
    app.pop_navigation_stack();
    assert_eq!(route_rev(&app), rev + 1);
  }

  #[test]
  fn changing_the_current_route_state_bumps_the_route_revision_once() {
    let mut app = make_app_simple();
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Empty));
    let rev = route_rev(&app);

    app.set_current_route_state(Some(ActiveBlock::Library), None);
    assert_eq!(route_rev(&app), rev + 1);
    app.set_current_route_state(Some(ActiveBlock::Library), None);
    assert_eq!(route_rev(&app), rev + 1);
  }

  #[test]
  fn switching_the_browse_source_clears_stale_search_results() {
    use crate::core::pagination::Paged;
    use crate::core::test_helpers::playlist_info;

    let mut app = make_app_simple();
    let dir = tempfile::tempdir().unwrap();
    app.state_path = Some(dir.path().join("state.yml"));
    app.set_active_source(Source::YouTube);
    app.set_search_results(SearchResult {
      query: Some("Kygo Firestone".to_string()),
      playlists: Some(Paged {
        items: vec![playlist_info("p1", "Firestone", "owner", false)],
        total: 1,
        ..Default::default()
      }),
      ..Default::default()
    });
    assert!(app.search_results().playlists.is_some());

    // Picking the same source leaves existing results intact.
    app.set_active_source(Source::YouTube);
    assert_eq!(
      app.search_results().query.as_deref(),
      Some("Kygo Firestone")
    );

    // Switching to another source clears stale results from the old source.
    app.set_active_source(Source::SoundCloud);
    assert!(app.search_results().playlists.is_none());
    assert!(app.search_results().query.is_none());
  }
}
