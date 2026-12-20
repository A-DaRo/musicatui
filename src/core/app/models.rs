use super::*;

/// State backing the recap popup.
#[derive(Clone, Debug)]
pub struct RecapPromptState {
  pub path: PathBuf,
  pub listens: usize,
  /// The year of the December year recap; `None` for the monthly recap.
  pub year: Option<i32>,
}

// Is it possible to compose enums?
#[derive(PartialEq, Debug)]
pub enum TrackTableContext {
  YouTubePlaylist,
  /// The entries of the cross playlist with this name, one row per entry.
  CrossPlaylist(String),
}

/// The search result pages. Their cursors and focus are `App.view`'s
/// `search_*` fields.
#[derive(Default)]
pub struct SearchResult {
  /// The query these results answer; `None` for a search that did not name one.
  #[allow(dead_code)]
  pub query: Option<String>,
  pub playlists: Option<crate::core::pagination::Paged<crate::core::plugin_api::PlaylistInfo>>,
  pub tracks: Option<crate::core::pagination::Paged<crate::core::plugin_api::TrackInfo>>,
}

/// The shared track table's rows and what they are. Its cursor is
/// `App.view.track_table_index`, its scroll offset `view.track_table_scroll_offset`.
#[derive(Default)]
pub struct TrackTable {
  pub tracks: Vec<TrackInfo>,
  pub context: Option<TrackTableContext>,
}

/// The track table as the TrackTable revision last counted it.
#[derive(Default)]
pub struct TrackTableView {
  /// The list the rows belong to; `None` while it loads, or for a table that is not a playlist.
  pub uri: Option<String>,
  pub tracks: Vec<TrackInfo>,
}

impl App {
  /// Show `tracks` in the shared table with the cursor on the top row.
  pub(crate) fn set_track_table(&mut self, tracks: Vec<TrackInfo>, context: TrackTableContext) {
    self.track_table_epoch = self.track_table_epoch.wrapping_add(1);
    self.track_table.tracks = tracks;
    self.track_table.context = Some(context);
    self.view.track_table_index = 0;
  }

  /// Keep the track table cursor inside the rows the table holds now.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn clamp_track_table_cursor(&mut self) {
    let max_index = self.track_table.tracks.len().saturating_sub(1);
    if self.view.track_table_index > max_index {
      self.view.track_table_index = max_index;
    }
  }

  /// Bump TrackTable when its rows or their list change; many producers write the table.
  pub(super) fn note_track_table_changes(&mut self) {
    let uri = match self.track_table.context {
      Some(TrackTableContext::YouTubePlaylist) => self.source_table_uri.clone(),
      _ => None,
    };
    let view = &self.track_table_view;
    if view.uri == uri && view.tracks == self.track_table.tracks {
      return;
    }
    self.track_table_view = TrackTableView {
      uri,
      tracks: self.track_table.tracks.clone(),
    };
    self.display_revisions.bump(DisplayDomain::TrackTable);
  }

  pub(crate) fn search_results(&self) -> &SearchResult {
    &self.search_results
  }

  /// Replace every search page, keeping each cursor inside its new page.
  pub(crate) fn set_search_results(&mut self, results: SearchResult) {
    self.search_results = results;
    self.clamp_search_cursors();
    self.display_revisions.bump(DisplayDomain::Search);
  }

  /// Keep every search cursor inside its page after the pages were replaced:
  /// a shorter page must never leave a cursor past its end.
  fn clamp_search_cursors(&mut self) {
    let pages = &self.search_results;
    clamp_cursor(
      &mut self.view.search_selected_tracks_index,
      page_len(&pages.tracks),
    );
    clamp_cursor(
      &mut self.view.search_selected_playlists_index,
      page_len(&pages.playlists),
    );
  }

  /// Test seed: a `view` write in a test outside `tui/` is counted by `view_writes_outside_tui`.
  #[cfg(test)]
  pub(crate) fn select_track_row(&mut self, index: usize) {
    self.view.track_table_index = index;
  }
}

fn page_len<T>(page: &Option<Paged<T>>) -> usize {
  page.as_ref().map(|p| p.items.len()).unwrap_or(0)
}

fn clamp_cursor(index: &mut Option<usize>, len: usize) {
  *index = match (*index, len) {
    (_, 0) => None,
    (Some(i), len) => Some(i.min(len - 1)),
    (None, _) => None,
  };
}

#[cfg(test)]
mod tests {
  use super::*;

  fn page_of(len: usize) -> Option<Paged<u32>> {
    Some(Paged {
      items: (0..len as u32).collect(),
      total: len as u32,
      ..Default::default()
    })
  }

  /// Replacing a long page (e.g. 21 playlists, selected index 20) with a
  /// shorter one (e.g. 2 playlists) must clamp the selected index into range
  /// instead of leaving it pointing past the end — this is the root cause of
  /// panic-1 (unchecked `.items[selected_index]` indexing downstream).
  #[test]
  fn clamp_selects_last_valid_index_when_new_page_is_shorter() {
    let mut index = Some(20);
    let new_page = page_of(2);
    clamp_cursor(&mut index, page_len(&new_page));
    assert_eq!(index, Some(1));
  }

  #[test]
  fn clamp_resets_to_none_when_new_page_is_empty() {
    let mut index = Some(20);
    let empty_page: Option<Paged<u32>> = page_of(0);
    clamp_cursor(&mut index, page_len(&empty_page));
    assert_eq!(index, None);

    let mut index = Some(0);
    let none_page: Option<Paged<u32>> = None;
    clamp_cursor(&mut index, page_len(&none_page));
    assert_eq!(index, None);
  }

  #[test]
  fn clamp_leaves_in_range_index_untouched() {
    let mut index = Some(1);
    let new_page = page_of(5);
    clamp_cursor(&mut index, page_len(&new_page));
    assert_eq!(index, Some(1));
  }

  #[test]
  fn clamp_leaves_none_as_none_when_page_is_nonempty() {
    let mut index = None;
    let new_page = page_of(5);
    clamp_cursor(&mut index, page_len(&new_page));
    assert_eq!(index, None);
  }

  #[test]
  fn replacing_search_results_clamps_a_stale_cursor_and_bumps_the_search_revision() {
    use crate::core::test_helpers::playlist_info;
    let mut app = App::default();
    app.view.search_selected_playlists_index = Some(20);
    let before = app.display_revisions().get(DisplayDomain::Search);

    app.set_search_results(SearchResult {
      playlists: Some(Paged {
        items: vec![playlist_info("p1", "One", "owner", false)],
        total: 1,
        ..Default::default()
      }),
      ..Default::default()
    });

    assert_eq!(app.view.search_selected_playlists_index, Some(0));
    assert_eq!(
      app.display_revisions().get(DisplayDomain::Search),
      before + 1
    );
  }
}
