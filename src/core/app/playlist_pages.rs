// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]
use super::*;

impl App {
  /// Open the shared track table on `tracks` with the cursor on the top row.
  fn show_tracks_in_table(&mut self, tracks: Vec<TrackInfo>, context: TrackTableContext) {
    self.set_track_table(tracks, context);
    self.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
  }

  /// Open a decoded source's playlist or folder in the shared track table,
  /// routed by URI scheme.
  pub(crate) fn open_source_playlist_tracks(&mut self, uri: String) {
    if let Some(name) = uri.strip_prefix(crate::core::cross_playlists::TABLE_URI_PREFIX) {
      let name = name.to_string();
      self.open_cross_playlist_entries(name);
      return;
    }
    let (context, event): (_, fn(String, u64) -> IoEvent) =
      if uri.starts_with(YOUTUBE_PLAYLIST_PREFIX) {
        (
          TrackTableContext::YouTubePlaylist,
          IoEvent::GetYouTubeTracks,
        )
      } else {
        // Unknown scheme: silent no-op, like the other opening paths.
        return;
      };
    self.source_table_uri = None;
    self.show_tracks_in_table(Vec::new(), context);
    // The empty table is the loading state. Bind the epoch before the request
    // enters the queue, since the same URI can be opened again before it runs.
    self.source_track_table_load_epoch = Some(self.track_table_epoch);
    self.dispatch_without_spinner(event(uri, self.track_table_epoch));
  }

  /// Shows the entries of cross playlist `name` in the track table, one row
  /// per entry (see [`crate::core::cross_playlists::table_row`]). The file is
  /// a small local file, read here on the caller's thread.
  pub(crate) fn open_cross_playlist_entries(&mut self, name: String) {
    let file = match cross_playlists_file() {
      Ok(file) => file,
      Err(error) => {
        self.set_status_message(format!("Cannot load cross playlists: {error:#}"), 4);
        return;
      }
    };
    let Some(rows) = crate::core::cross_playlists::entry_rows(&file, &name) else {
      self.set_status_message(format!("No cross playlist named \"{name}\""), 4);
      return;
    };
    self.source_table_uri = None;
    self.show_tracks_in_table(rows, TrackTableContext::CrossPlaylist(name));
  }

  /// Removes entry `index` of cross playlist `name` from the file, then
  /// refreshes the sidebar counts and the entries shown, keeping the cursor
  /// on the same row where the list still has one.
  pub(crate) fn remove_cross_entry(&mut self, name: &str, index: usize) {
    let removed = cross_playlists_path()
      .and_then(|path| crate::core::cross_playlists::remove_entry_at(&path, name, index));
    match removed {
      Ok(title) => {
        self.set_status_message(format!("Removed \"{title}\" from {name}"), 4);
        self.refresh_cross_playlist_views(name, index);
      }
      Err(error) => {
        self.set_error_status_message(format!("Cannot remove the entry: {error:#}"), 6);
      }
    }
  }

  /// Re-reads the cross playlists for the sidebar, and reopens `name` in the
  /// track table when it is the one showing.
  fn refresh_cross_playlist_views(&mut self, name: &str, index: usize) {
    if let Ok(file) = cross_playlists_file() {
      self.set_cross_playlists(file.summaries());
    }
    let showing = matches!(
      &self.track_table.context,
      Some(TrackTableContext::CrossPlaylist(shown)) if shown == name
    );
    if showing {
      self.open_cross_playlist_entries(name.to_string());
      let len = self.track_table.tracks.len();
      self.view.track_table_index = index.min(len.saturating_sub(1));
    }
  }

  /// Whether a decoded-source list load still owns the empty track table: the
  /// search box's loading indicator, which these loads no longer pin globally.
  #[cfg(test)]
  pub fn is_source_track_table_loading(&self) -> bool {
    self
      .source_track_table_load_epoch
      .is_some_and(|epoch| self.is_current_source_track_table_load(epoch))
  }

  /// The pump finished the list load opened at `epoch`, whatever its result.
  pub(crate) fn finish_source_track_table_load(&mut self, epoch: u64) {
    if self.source_track_table_load_epoch == Some(epoch) {
      self.source_track_table_load_epoch = None;
    }
  }

  /// Whether the shared track table still belongs to this playlist request.
  pub(crate) fn is_current_source_track_table_load(&self, epoch: u64) -> bool {
    // Opening an album from search can change the context without replacing
    // the rows or bumping the epoch.
    self.track_table_epoch == epoch
      && matches!(
        self.track_table.context,
        Some(TrackTableContext::YouTubePlaylist)
      )
  }

  /// Show the rows of the decoded-source list `uri` in the shared track table.
  /// The caller checks the request under the same App lock.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn set_source_track_table(
    &mut self,
    uri: &str,
    tracks: Vec<TrackInfo>,
    context: TrackTableContext,
  ) {
    self.set_track_table(tracks, context);
    self.source_table_uri = Some(uri.to_string());
  }

  /// Show a decoded source's search hits as a songs-only result set with the
  /// songs block focused.
  #[cfg(feature = "youtube")]
  pub(crate) fn show_source_search_tracks(&mut self, query: &str, tracks: Vec<TrackInfo>) {
    let total = tracks.len() as u32;
    // No cursor clamp here, unlike set_search_results: the hidden blocks keep
    // their cursors for the next search, as before.
    self.search_results = SearchResult {
      tracks: Some(Paged {
        items: tracks,
        total,
        ..Default::default()
      }),
      query: Some(query.to_string()),
      ..Default::default()
    };
    self.display_revisions.bump(DisplayDomain::Search);
    self.view.search_selected_tracks_index = Some(0);
    self.view.search_hovered_block = SearchResultBlock::SongSearch;
    self.view.search_selected_block = SearchResultBlock::Empty;
  }

  /// Populate source search hits only if the active browse source has not
  /// changed since the search started (`source_rev`).
  #[cfg(feature = "youtube")]
  pub(crate) fn show_source_search_tracks_if_current(
    &mut self,
    source_rev: u64,
    query: &str,
    tracks: Vec<TrackInfo>,
  ) -> bool {
    if self.source_revision() != source_rev {
      return false;
    }
    self.show_source_search_tracks(query, tracks);
    true
  }

  /// Keep the handle of a new YouTube search and abort the one before it.
  #[cfg(feature = "youtube")]
  pub(crate) fn replace_youtube_search(&mut self, search: tokio::task::AbortHandle) {
    if let Some(previous) = self.youtube_search.replace(search) {
      previous.abort();
    }
  }

  /// Abort the running YouTube search and number the one the user submits now.
  pub(crate) fn begin_youtube_search(&mut self) -> u64 {
    self.cancel_youtube_search();
    #[cfg(feature = "youtube")]
    {
      self.youtube_search_generation += 1;
      self.youtube_search_generation
    }
    #[cfg(not(feature = "youtube"))]
    {
      0
    }
  }

  /// No newer YouTube search was submitted and the source did not change. An
  /// abort cannot stop a task in the middle of a poll, so a search checks this
  /// under the lock before it starts and before it writes.
  #[cfg(feature = "youtube")]
  pub(crate) fn is_newest_youtube_search(&self, generation: u64, source_rev: u64) -> bool {
    self.youtube_search_generation == generation && self.source_revision() == source_rev
  }

  /// Abort the YouTube search that runs off the pump, if any.
  pub(super) fn cancel_youtube_search(&mut self) {
    #[cfg(feature = "youtube")]
    if let Some(search) = self.youtube_search.take() {
      search.abort();
    }
  }

  /// A source search that runs off the pump has not finished yet.
  #[cfg(test)]
  pub fn is_source_search_running(&self) -> bool {
    #[cfg(feature = "youtube")]
    {
      self
        .youtube_search
        .as_ref()
        .is_some_and(|search| !search.is_finished())
    }
    #[cfg(not(feature = "youtube"))]
    {
      false
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[cfg(feature = "youtube")]
  #[test]
  fn a_decoded_source_search_bumps_the_search_revision() {
    let mut app = App::default();
    let before = app.display_revisions().get(DisplayDomain::Search);

    app.show_source_search_tracks(
      "q",
      vec![crate::core::test_helpers::track_info(
        "0000000000000000000001",
        "Hit",
      )],
    );

    assert_eq!(
      app.display_revisions().get(DisplayDomain::Search),
      before + 1
    );
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn stale_source_search_is_dropped_after_source_revision_changes() {
    let mut app = App::default();
    let dir = tempfile::tempdir().unwrap();
    app.state_path = Some(dir.path().join("state.yml"));
    app.set_active_source(crate::core::source::Source::YouTube);
    let yt_rev = app.display_revisions().get(DisplayDomain::Source);

    // Source changes before the async search finishes.
    app.set_active_source(crate::core::source::Source::SoundCloud);
    assert!(!app.show_source_search_tracks_if_current(
      yt_rev,
      "late query",
      vec![crate::core::test_helpers::track_info(
        "0000000000000000000002",
        "Late Hit",
      )],
    ));
    assert!(app.search_results().tracks.is_none());
    assert!(app.search_results().query.is_none());
  }

  #[test]
  fn a_source_playlist_load_keeps_its_loading_flag_until_finished_or_replaced() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.open_source_playlist_tracks("youtube:playlist:1".into());
    let Ok(IoEvent::GetYouTubeTracks(_, first)) = rx.try_recv() else {
      panic!("expected GetYouTubeTracks");
    };
    assert!(!app.is_loading);
    assert!(app.is_source_track_table_loading());

    app.open_source_playlist_tracks("youtube:playlist:2".into());
    let Ok(IoEvent::GetYouTubeTracks(_, second)) = rx.try_recv() else {
      panic!("expected GetYouTubeTracks");
    };
    app.finish_source_track_table_load(first);
    assert!(
      app.is_source_track_table_loading(),
      "the older load must not end the newer one's flag"
    );
    app.finish_source_track_table_load(second);
    assert!(!app.is_source_track_table_loading());

    app.open_source_playlist_tracks("subsonic:playlist:3".into());
    app.set_track_table(Vec::new(), TrackTableContext::CrossPlaylist("x".into()));
    assert!(
      !app.is_source_track_table_loading(),
      "another list replaced the table the load was filling"
    );
  }
}

pub(super) fn cross_playlists_path() -> anyhow::Result<std::path::PathBuf> {
  crate::core::cross_playlists::store::default_path()
}

pub(super) fn cross_playlists_file() -> anyhow::Result<crate::core::cross_playlists::CrossFile> {
  crate::core::cross_playlists::store::load(&cross_playlists_path()?)
}
