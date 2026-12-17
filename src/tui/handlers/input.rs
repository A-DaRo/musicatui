extern crate unicode_width;

use crate::core::action::{Action, OpenTarget};
use crate::core::app::{ActiveBlock, App, InputContext, RouteId};
use crate::tui::event::Key;
use rspotify::prelude::Id;
use std::convert::TryInto;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// Handle event when the search input block is active
pub fn handler(key: Key, app: &mut App) {
  // Typing on the picked list moves focus back to the address line, which takes the letter.
  if app.view.input_context == InputContext::ImportPlaylist
    && app.view.import_on_list
    && matches!(key, Key::Char(_))
  {
    app.view.import_on_list = false;
  }
  // Typing edits the address, so the reason for the last refused address goes away.
  if app.view.input_context == InputContext::ImportPlaylist
    && matches!(key, Key::Char(_) | Key::Backspace)
  {
    app.clear_import_error();
  }
  match key {
    Key::Ctrl('k') => {
      app
        .view
        .input
        .drain(app.view.input_idx..app.view.input.len());
    }
    Key::Ctrl('u') => {
      app.view.input.drain(..app.view.input_idx);
      app.view.input_idx = 0;
      app.view.input_cursor_position = 0;
    }
    Key::Ctrl('l') => {
      app.view.input = vec![];
      app.view.input_idx = 0;
      app.view.input_cursor_position = 0;
    }
    Key::Ctrl('w') => {
      if app.view.input_cursor_position == 0 {
        return;
      }
      let word_end = match app.view.input[..app.view.input_idx]
        .iter()
        .rposition(|&x| x != ' ')
      {
        Some(index) => index + 1,
        None => 0,
      };
      let word_start = match app.view.input[..word_end].iter().rposition(|&x| x == ' ') {
        Some(index) => index + 1,
        None => 0,
      };
      let deleted: String = app.view.input[word_start..app.view.input_idx]
        .iter()
        .collect();
      let deleted_len: u16 = UnicodeWidthStr::width(deleted.as_str()).try_into().unwrap();
      app.view.input.drain(word_start..app.view.input_idx);
      app.view.input_idx = word_start;
      app.view.input_cursor_position -= deleted_len;
    }
    Key::End | Key::Ctrl('e') => {
      app.view.input_idx = app.view.input.len();
      let input_string: String = app.view.input.iter().collect();
      app.view.input_cursor_position = UnicodeWidthStr::width(input_string.as_str())
        .try_into()
        .unwrap();
    }
    Key::Home | Key::Ctrl('a') => {
      app.view.input_idx = 0;
      app.view.input_cursor_position = 0;
    }
    Key::Left | Key::Ctrl('b') if !app.view.input.is_empty() && app.view.input_idx > 0 => {
      let last_c = app.view.input[app.view.input_idx - 1];
      app.view.input_idx -= 1;
      app.view.input_cursor_position -= compute_character_width(last_c);
    }
    Key::Right | Key::Ctrl('f') if app.view.input_idx < app.view.input.len() => {
      let next_c = app.view.input[app.view.input_idx];
      app.view.input_idx += 1;
      app.view.input_cursor_position += compute_character_width(next_c);
    }
    Key::Esc => match app.view.input_context {
      InputContext::PlaylistTrackSearch | InputContext::SavedTrackSearch => {
        app.view.input_context = InputContext::GlobalSearch;
        app.set_current_route_state(Some(ActiveBlock::TrackTable), Some(ActiveBlock::TrackTable));
      }
      // Leaving the query banner keeps the Search view: focus moves to the results.
      InputContext::GlobalSearch => leave_search_banner(app),
      InputContext::NewPlaylistName
      | InputContext::RenamePlaylist
      | InputContext::ImportPlaylist => close_playlist_prompt(app),
      InputContext::SaveQueueName => app.close_save_play_queue_prompt(),
    },
    Key::Enter => {
      let input_str: String = app.view.input.iter().collect();

      process_input(app, input_str);
    }
    Key::Tab if app.view.input_context == InputContext::ImportPlaylist => {
      app.toggle_import_focus();
    }
    // Down from the address line enters the picked list; Up at its top returns to the address line.
    Key::Down if app.view.input_context == InputContext::ImportPlaylist => {
      if app.view.import_on_list {
        app.move_import_cursor(true);
      } else if !app.import_picker().rows.is_empty() {
        app.toggle_import_focus();
      }
    }
    Key::Up
      if app.view.input_context == InputContext::ImportPlaylist && app.view.import_on_list =>
    {
      if app.view.import_cursor == 0 {
        app.toggle_import_focus();
      } else {
        app.move_import_cursor(false);
      }
    }
    Key::Down if app.view.input_context == InputContext::GlobalSearch => leave_search_banner(app),
    Key::Char(c) => {
      app.view.input.insert(app.view.input_idx, c);
      app.view.input_idx += 1;
      app.view.input_cursor_position += compute_character_width(c);
    }
    Key::Backspace | Key::Ctrl('h') if !app.view.input.is_empty() && app.view.input_idx > 0 => {
      let last_c = app.view.input.remove(app.view.input_idx - 1);
      app.view.input_idx -= 1;
      app.view.input_cursor_position -= compute_character_width(last_c);
    }
    Key::Delete | Key::Ctrl('d')
      if !app.view.input.is_empty() && app.view.input_idx < app.view.input.len() =>
    {
      app.view.input.remove(app.view.input_idx);
    }
    _ => {}
  }
}

/// Esc or Down in the search banner: focus moves to the results; the view stays Search.
fn leave_search_banner(app: &mut App) {
  app.set_current_route_state(
    Some(ActiveBlock::SearchResultBlock),
    Some(ActiveBlock::SearchResultBlock),
  );
}

/// Closes a playlist name prompt, dropping its text. Focus returns to the screen the prompt was
/// opened on: the Playlists view, or the startup screen otherwise.
fn close_playlist_prompt(app: &mut App) {
  let back = if app.get_current_route().id == RouteId::Playlists {
    ActiveBlock::Playlists
  } else {
    ActiveBlock::Home
  };
  app.view.input_context = InputContext::GlobalSearch;
  app.view.playlist_rename_target = None;
  app.view.import_on_list = false;
  app.set_current_route_state(Some(back), Some(back));
}

/// Enter in the import prompt: closes it, then imports the picked playlist when the list has
/// focus, else the address typed.
fn process_import_playlist(app: &mut App, input: String) {
  let from_list = app.view.import_on_list;
  if app.submit_import(&input, from_list) {
    close_playlist_prompt(app);
  }
}

/// Enter in the name prompt: creates the playlist and selects it in the Playlists pane.
fn process_new_playlist(app: &mut App, input: String) {
  close_playlist_prompt(app);
  if let Some(index) = app.create_home_playlist(&input) {
    app.view.home_card = crate::tui::ui::home::PLAYLISTS_PANE;
    app.view.home_cursor[crate::tui::ui::home::PLAYLISTS_PANE] = index;
  }
}

/// Enter in the rename prompt: renames the playlist the prompt was opened on.
fn process_rename_playlist(app: &mut App, input: String) {
  let target = app.view.playlist_rename_target.clone();
  close_playlist_prompt(app);
  if let Some(old) = target {
    app.rename_home_playlist(&old, &input);
  }
}

fn process_input(app: &mut App, input: String) {
  if app.view.input_context == InputContext::ImportPlaylist {
    process_import_playlist(app, input);
    return;
  }
  if app.view.input_context == InputContext::NewPlaylistName {
    process_new_playlist(app, input);
    return;
  }
  if app.view.input_context == InputContext::RenamePlaylist {
    process_rename_playlist(app, input);
    return;
  }
  if app.view.input_context == InputContext::SaveQueueName {
    app.close_save_play_queue_prompt();
    app.begin_save_play_queue_suggestions(&input);
    return;
  }
  if app.view.input_context == InputContext::PlaylistTrackSearch {
    process_playlist_track_search(app, input);
    return;
  }
  if app.view.input_context == InputContext::SavedTrackSearch {
    process_saved_track_search(app, input);
    return;
  }

  // Don't do anything if there is no input
  if input.is_empty() {
    return;
  }

  // On searching for a track, clear the playlist selection
  app.view.selected_playlist_index = Some(0);

  if attempt_process_uri(app, &input, "https://open.spotify.com/", "/")
    || attempt_process_uri(app, &input, "spotify:", ":")
  {
    return;
  }

  // A source with its own catalog searches that catalog. The music sources
  // search together, one box each, when the YouTube sources are built in.
  #[cfg(feature = "youtube")]
  {
    use crate::core::source::Source;
    if matches!(
      app.active_source,
      Source::Subsonic | Source::Qobuz | Source::Radio | Source::Local | Source::AppleMusic
    ) {
      app.apply(Action::SearchActiveSource(input));
    } else {
      app.start_multi_source_search(input);
    }
  }
  #[cfg(not(feature = "youtube"))]
  app.apply(Action::SearchActiveSource(input));
  app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);
  // push_navigation_stack is a no-op when the Search route is already on top, which
  // otherwise leaves focus trapped in the input box. Force focus onto the results so
  // submitting a search always escapes the search box (#191).
  app.set_current_route_state(
    Some(ActiveBlock::SearchResultBlock),
    Some(ActiveBlock::SearchResultBlock),
  );
}

fn process_playlist_track_search(app: &mut App, input: String) {
  let query = input.trim().to_string();
  app.view.input_context = InputContext::GlobalSearch;
  app.set_current_route_state(Some(ActiveBlock::TrackTable), Some(ActiveBlock::TrackTable));

  if query.is_empty() {
    app.clear_playlist_track_filter();
    return;
  }

  if let Some(playlist_id) = app.current_playlist_track_table_id() {
    if app.try_search_playlist_tracks_from_cached_pages(&playlist_id, &query) {
      return;
    }

    // Otherwise, dispatch background task
    app.apply(Action::SearchPlaylistTracks {
      playlist_id: playlist_id.id().to_string(),
      query,
    });
  }
}

fn process_saved_track_search(app: &mut App, input: String) {
  let query = input.trim().to_string();
  app.view.input_context = InputContext::GlobalSearch;
  app.set_current_route_state(Some(ActiveBlock::TrackTable), Some(ActiveBlock::TrackTable));

  if query.is_empty() {
    app.clear_saved_track_filter();
    return;
  }

  // A miss leaves the table alone: the cache cannot answer yet.
  if !app.try_search_saved_tracks_from_cached_pages(&query) {
    app.set_status_message(app.strings().status.app.liked_loading, 3);
  }
}

fn spotify_resource_id(base: &str, uri: &str, sep: &str, resource_type: &str) -> (String, bool) {
  let uri_prefix = format!("{}{}{}", base, resource_type, sep);
  let id_string_with_query_params = uri.trim_start_matches(&uri_prefix);
  let query_idx = id_string_with_query_params
    .find('?')
    .unwrap_or(id_string_with_query_params.len());
  let id_string = id_string_with_query_params[0..query_idx].to_string();
  // If the lengths aren't equal, we must have found a match.
  let matched = id_string_with_query_params.len() != uri.len() && id_string.len() != uri.len();
  (id_string, matched)
}

// Returns true if the input was successfully processed as a Spotify URI.
fn attempt_process_uri(app: &mut App, input: &str, base: &str, sep: &str) -> bool {
  let (album_id, matched) = spotify_resource_id(base, input, sep, "album");
  if matched {
    app.apply(Action::Open(OpenTarget::Album {
      id: album_id,
      from_search: false,
    }));
    return true;
  }

  let (artist_id, matched) = spotify_resource_id(base, input, sep, "artist");
  if matched {
    app.apply(Action::Open(OpenTarget::Artist {
      id: artist_id,
      name: String::new(),
    }));
    return true;
  }

  let (track_id, matched) = spotify_resource_id(base, input, sep, "track");
  if matched {
    app.apply(Action::Open(OpenTarget::TrackAlbum(track_id)));
    return true;
  }

  let (playlist_id, matched) = spotify_resource_id(base, input, sep, "playlist");
  if matched {
    app.apply(Action::Open(OpenTarget::Playlist {
      id: playlist_id,
      from_search: false,
    }));
    return true;
  }

  let (show_id, matched) = spotify_resource_id(base, input, sep, "show");
  if matched {
    app.apply(Action::Open(OpenTarget::Show(show_id)));
    return true;
  }

  false
}

fn compute_character_width(character: char) -> u16 {
  UnicodeWidthChar::width(character)
    .unwrap()
    .try_into()
    .unwrap()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::pagination::Paged;
  use crate::core::plugin_api::TrackInfo;
  use crate::core::test_helpers::full_track;
  use crate::core::user_config::UserConfig;
  use crate::infra::network::IoEvent;
  use rspotify::model::idtypes::PlaylistId;
  use rspotify::prelude::Id;

  fn str_to_vec_char(s: &str) -> Vec<char> {
    String::from(s).chars().collect()
  }

  #[test]
  fn test_compute_character_width_with_multiple_characters() {
    assert_eq!(1, compute_character_width('a'));
    assert_eq!(1, compute_character_width('ß'));
    assert_eq!(1, compute_character_width('ç'));
  }

  #[test]
  fn test_input_handler_clear_input_on_ctrl_l() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('l'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char(""));
  }

  #[test]
  fn test_input_handler_ctrl_u() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('u'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My text"));

    app.view.input_cursor_position = 3;
    app.view.input_idx = 3;
    handler(Key::Ctrl('u'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("text"));
  }

  #[test]
  fn test_input_handler_ctrl_k() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('k'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(""));

    app.view.input = str_to_vec_char("My text");
    app.view.input_cursor_position = 2;
    app.view.input_idx = 2;
    handler(Key::Ctrl('k'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My"));

    handler(Key::Ctrl('k'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My"));
  }

  #[test]
  fn test_input_handler_ctrl_w() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My text"));

    app.view.input_cursor_position = 3;
    app.view.input_idx = 3;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("text"));
    assert_eq!(app.view.input_cursor_position, 0);
    assert_eq!(app.view.input_idx, 0);

    app.view.input = str_to_vec_char("    ");
    app.view.input_cursor_position = 3;
    app.view.input_idx = 3;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(" "));
    assert_eq!(app.view.input_cursor_position, 0);
    assert_eq!(app.view.input_idx, 0);
    app.view.input_cursor_position = 1;
    app.view.input_idx = 1;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(""));
    assert_eq!(app.view.input_cursor_position, 0);
    assert_eq!(app.view.input_idx, 0);

    app.view.input = str_to_vec_char("Hello there  ");
    app.view.input_cursor_position = 13;
    app.view.input_idx = 13;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("Hello "));
    assert_eq!(app.view.input_cursor_position, 6);
    assert_eq!(app.view.input_idx, 6);
  }

  #[test]
  fn esc_and_down_leave_the_search_banner_for_the_results() {
    for key in [Key::Esc, Key::Down] {
      let mut app = App::default();
      app.switch_view(crate::core::app::View::Search);
      assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
      handler(key, &mut app);
      let route = app.get_current_route();
      assert_eq!(route.id, crate::core::app::RouteId::Search);
      assert_eq!(route.active_block, ActiveBlock::SearchResultBlock);
    }
  }

  #[test]
  fn digits_and_q_are_typed_in_the_search_banner() {
    let mut app = App::default();
    app.switch_view(crate::core::app::View::Search);
    for c in ['1', 'q', '5'] {
      handler(Key::Char(c), &mut app);
    }
    assert_eq!(app.view.input.iter().collect::<String>(), "1q5");
  }

  #[test]
  fn playlist_search_esc_returns_focus_to_track_table() {
    let mut app = App::default();
    app.view.input_context = InputContext::PlaylistTrackSearch;

    handler(Key::Esc, &mut app);

    let current_route = app.get_current_route();
    assert_eq!(current_route.active_block, ActiveBlock::TrackTable);
    assert_eq!(current_route.hovered_block, ActiveBlock::TrackTable);
    assert_eq!(app.view.input_context, InputContext::GlobalSearch);
  }

  #[test]
  fn playlist_search_enter_dispatches_playlist_search() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(
      tx,
      crate::core::user_config::UserConfig::new(),
      Some(std::time::SystemTime::now()),
    );
    let playlist_id = PlaylistId::from_id("37i9dQZF1DX4WYpdgoIcn6")
      .unwrap()
      .into_static();

    app.track_table.context = Some(crate::core::app::TrackTableContext::MyPlaylists);
    app.playlist_track_table_id = Some(playlist_id.clone());
    app.view.input_context = InputContext::PlaylistTrackSearch;
    app.view.input = str_to_vec_char("queen rock");
    app.view.input_idx = app.view.input.len();
    app.view.input_cursor_position = app.view.input.len() as u16;

    handler(Key::Enter, &mut app);

    match rx.recv().unwrap() {
      IoEvent::SearchPlaylistTracks(id, query) => {
        assert_eq!(id, playlist_id.id());
        assert_eq!(query, "queen rock");
      }
      _ => panic!("unexpected event"),
    }
    assert_eq!(app.view.input_context, InputContext::GlobalSearch);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::TrackTable
    );
    assert_eq!(
      app.pending_playlist_track_search,
      Some("queen rock".to_string())
    );
    assert_eq!(
      app.status_message(),
      Some("Searching playlist for \"queen rock\"…")
    );
  }

  #[test]
  fn empty_playlist_search_clears_filter_without_dispatching() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(
      tx,
      crate::core::user_config::UserConfig::new(),
      Some(std::time::SystemTime::now()),
    );
    let playlist_id = PlaylistId::from_id("37i9dQZF1DX4WYpdgoIcn6")
      .unwrap()
      .into_static();

    app.track_table.context = Some(crate::core::app::TrackTableContext::MyPlaylists);
    app.playlist_track_table_id = Some(playlist_id);
    app.view.input_context = InputContext::PlaylistTrackSearch;
    app.active_playlist_track_filter = Some("old".to_string());

    handler(Key::Enter, &mut app);

    assert!(app.active_playlist_track_filter.is_none());
    assert!(rx.try_recv().is_err());
  }

  /// A Liked Songs table over a one-page cache whose ids are all liked, which
  /// is what the saved-track search reads.
  fn app_with_liked_songs_cache(ids: &[&str]) -> (App, std::sync::mpsc::Receiver<IoEvent>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, UserConfig::new(), Some(std::time::SystemTime::now()));
    let items = ids
      .iter()
      .enumerate()
      .map(|(index, id)| TrackInfo::from(&full_track(id, &format!("Track {index}"))))
      .collect();
    app.library_mut().saved_tracks.upsert_page_by_offset(Paged {
      items,
      limit: ids.len() as u32,
      next: None,
      offset: 0,
      previous: None,
      total: ids.len() as u32,
    });
    for id in ids {
      app.liked_song_ids_set_mut().insert(id.to_string());
    }
    // Loading the continuous table is what names the context SavedTracks.
    app.set_saved_tracks_to_table_continuous();
    (app, rx)
  }

  #[test]
  fn saved_track_search_esc_returns_focus_to_track_table() {
    let mut app = App::default();
    app.view.input_context = InputContext::SavedTrackSearch;

    handler(Key::Esc, &mut app);

    let current_route = app.get_current_route();
    assert_eq!(current_route.active_block, ActiveBlock::TrackTable);
    assert_eq!(current_route.hovered_block, ActiveBlock::TrackTable);
    assert_eq!(app.view.input_context, InputContext::GlobalSearch);
  }

  #[test]
  fn saved_track_search_enter_filters_the_cached_liked_rows() {
    let (mut app, rx) = app_with_liked_songs_cache(&[
      "0000000000000000000001",
      "0000000000000000000002",
      "0000000000000000000003",
    ]);
    app.view.input_context = InputContext::SavedTrackSearch;
    app.view.input = str_to_vec_char("Track 1");
    app.view.input_idx = app.view.input.len();
    app.view.input_cursor_position = app.view.input.len() as u16;

    handler(Key::Enter, &mut app);

    assert!(app.is_saved_track_filter_active());
    assert_eq!(
      app
        .track_table
        .tracks
        .iter()
        .map(|track| track.name.as_str())
        .collect::<Vec<_>>(),
      vec!["Track 1"]
    );
    assert_eq!(app.view.input_context, InputContext::GlobalSearch);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::TrackTable
    );
    assert!(
      rx.try_recv().is_err(),
      "the cached pages answer the search; nothing is dispatched"
    );
  }

  #[test]
  fn empty_saved_track_search_clears_the_filter_without_dispatching() {
    let (mut app, rx) = app_with_liked_songs_cache(&[
      "0000000000000000000001",
      "0000000000000000000002",
      "0000000000000000000003",
    ]);
    app.view.input_context = InputContext::SavedTrackSearch;
    assert!(app.try_search_saved_tracks_from_cached_pages("Track 1"));

    handler(Key::Enter, &mut app);

    assert!(!app.is_saved_track_filter_active());
    assert_eq!(app.track_table.tracks.len(), 3, "the cached rows come back");
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn saved_track_search_without_a_complete_cache_leaves_the_table_alone() {
    let (mut app, rx) = app_with_liked_songs_cache(&["0000000000000000000001"]);
    // The table still has a page to fetch, so the cache cannot answer yet.
    app.saved_tracks_mut().pages[0].next = Some("next".to_string());
    app.view.input_context = InputContext::SavedTrackSearch;
    app.view.input = str_to_vec_char("Track 0");
    app.view.input_idx = app.view.input.len();
    app.view.input_cursor_position = app.view.input.len() as u16;

    handler(Key::Enter, &mut app);

    assert!(!app.is_saved_track_filter_active());
    assert_eq!(app.track_table.tracks.len(), 1);
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn search_enter_on_search_route_moves_focus_to_results() {
    #[cfg_attr(feature = "youtube", allow(unused_variables))]
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(
      tx,
      crate::core::user_config::UserConfig::new(),
      Some(std::time::SystemTime::now()),
    );

    // Already on the Search route with focus in the input box. This is the case
    // that previously left focus trapped in the search box on submit (#191).
    app.push_navigation_stack(RouteId::Search, ActiveBlock::Input);
    app.view.input = str_to_vec_char("daft punk");
    app.view.input_idx = app.view.input.len();
    app.view.input_cursor_position = app.view.input.len() as u16;
    // A YouTube search runs from the YouTube scope; App::new starts on Spotify.
    #[cfg(feature = "youtube")]
    app.set_active_source(crate::core::source::Source::YouTube);

    handler(Key::Enter, &mut app);

    #[cfg(feature = "youtube")]
    assert_eq!(
      app.multi_search().map(|search| search.query()),
      Some("daft punk")
    );
    #[cfg(not(feature = "youtube"))]
    match rx.recv().unwrap() {
      IoEvent::GetSearchResults(query, _, _) => assert_eq!(query, "daft punk"),
      _ => panic!("unexpected event"),
    }

    let route = app.get_current_route();
    assert_eq!(route.active_block, ActiveBlock::SearchResultBlock);
    assert_eq!(route.hovered_block, ActiveBlock::SearchResultBlock);
  }

  #[test]
  fn test_input_handler_on_enter_text() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My tex");
    app.view.input_cursor_position = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();

    handler(Key::Char('t'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char("My text"));
  }

  #[test]
  fn test_input_handler_backspace() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");
    app.view.input_cursor_position = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();

    handler(Key::Backspace, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My tex"));

    // Test that backspace deletes from the cursor position
    app.view.input_idx = 2;
    app.view.input_cursor_position = 2;

    handler(Key::Backspace, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("M tex"));

    app.view.input_idx = 1;
    app.view.input_cursor_position = 1;

    handler(Key::Ctrl('h'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(" tex"));
  }

  #[test]
  fn test_input_handler_delete() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");
    app.view.input_idx = 3;
    app.view.input_cursor_position = 3;

    handler(Key::Delete, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My ext"));

    app.view.input = str_to_vec_char("ラスト");
    app.view.input_idx = 1;
    app.view.input_cursor_position = 1;

    handler(Key::Delete, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("ラト"));

    app.view.input = str_to_vec_char("Rust");
    app.view.input_idx = 2;
    app.view.input_cursor_position = 2;

    handler(Key::Ctrl('d'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("Rut"));
  }

  #[test]
  fn test_input_handler_left_event() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");
    let input_len = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();
    app.view.input_cursor_position = input_len;

    handler(Key::Left, &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 1);
    handler(Key::Left, &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 2);
    handler(Key::Left, &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 3);
    handler(Key::Ctrl('b'), &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 4);
    handler(Key::Ctrl('b'), &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 5);

    // Pretend to smash the left event to test the we have no out-of-bounds crash
    for _ in 0..20 {
      handler(Key::Left, &mut app);
    }

    assert_eq!(app.view.input_cursor_position, 0);
  }

  #[test]
  fn test_input_handler_on_enter_text_non_english_char() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("ыа");
    app.view.input_cursor_position = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();

    handler(Key::Char('ы'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char("ыаы"));
  }

  #[test]
  fn test_input_handler_on_enter_text_wide_char() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("你");
    app.view.input_cursor_position = 2; // 你 is 2 char wide
    app.view.input_idx = 1; // 1 char

    handler(Key::Char('好'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char("你好"));
    assert_eq!(app.view.input_idx, 2);
    assert_eq!(app.view.input_cursor_position, 4);
  }

  mod test_uri_parsing {
    use super::*;

    const URI_BASE: &str = "spotify:";
    const URL_BASE: &str = "https://open.spotify.com/";

    fn check_uri_parse(expected_id: &str, parsed: (String, bool)) {
      assert!(parsed.1);
      assert_eq!(parsed.0, expected_id);
    }

    fn run_test_for_id_and_resource_type(id: &str, resource_type: &str) {
      check_uri_parse(
        id,
        spotify_resource_id(
          URI_BASE,
          &format!("spotify:{}:{}", resource_type, id),
          ":",
          resource_type,
        ),
      );
      check_uri_parse(
        id,
        spotify_resource_id(
          URL_BASE,
          &format!("https://open.spotify.com/{}/{}", resource_type, id),
          "/",
          resource_type,
        ),
      )
    }

    #[test]
    fn artist() {
      let expected_artist_id = "2ye2Wgw4gimLv2eAKyk1NB";
      run_test_for_id_and_resource_type(expected_artist_id, "artist");
    }

    #[test]
    fn album() {
      let expected_album_id = "5gzLOflH95LkKYE6XSXE9k";
      run_test_for_id_and_resource_type(expected_album_id, "album");
    }

    #[test]
    fn playlist() {
      let expected_playlist_id = "1cJ6lPBYj2fscs0kqBHsVV";
      run_test_for_id_and_resource_type(expected_playlist_id, "playlist");
    }

    #[test]
    fn show() {
      let expected_show_id = "3aNsrV6lkzmcU1w8u8kA7N";
      run_test_for_id_and_resource_type(expected_show_id, "show");
    }

    #[test]
    fn track() {
      let expected_track_id = "10igKaIKsSB6ZnWxPxPvKO";
      run_test_for_id_and_resource_type(expected_track_id, "track");
    }

    #[test]
    fn invalid_format_doesnt_match() {
      let swapped = "show:spotify:3aNsrV6lkzmcU1w8u8kA7N";
      let totally_wrong = "hehe-haha-3aNsrV6lkzmcU1w8u8kA7N";
      let random = "random string";
      let (_, matched) = spotify_resource_id(URI_BASE, swapped, ":", "track");
      assert!(!matched);
      let (_, matched) = spotify_resource_id(URI_BASE, totally_wrong, ":", "track");
      assert!(!matched);
      let (_, matched) = spotify_resource_id(URL_BASE, totally_wrong, "/", "track");
      assert!(!matched);
      let (_, matched) = spotify_resource_id(URL_BASE, random, "/", "track");
      assert!(!matched);
    }

    #[test]
    fn parse_with_query_parameters() {
      // If this test ever fails due to some change to the parsing logic, it is likely a sign we
      // should just integrate the url crate instead of trying to do things ourselves.
      let playlist_url_with_query =
        "https://open.spotify.com/playlist/1cJ6lPBYj2fscs0kqBHsVV?si=OdwuJsbsSeuUAOadehng3A";
      let playlist_url = "https://open.spotify.com/playlist/1cJ6lPBYj2fscs0kqBHsVV";
      let expected_id = "1cJ6lPBYj2fscs0kqBHsVV";

      let (actual_id, matched) = spotify_resource_id(URL_BASE, playlist_url, "/", "playlist");
      assert!(matched);
      assert_eq!(actual_id, expected_id);

      let (actual_id, matched) =
        spotify_resource_id(URL_BASE, playlist_url_with_query, "/", "playlist");
      assert!(matched);
      assert_eq!(actual_id, expected_id);
    }

    #[test]
    fn mismatched_resource_types_do_not_match() {
      let playlist_url =
        "https://open.spotify.com/playlist/1cJ6lPBYj2fscs0kqBHsVV?si=OdwuJsbsSeuUAOadehng3A";
      let (_, matched) = spotify_resource_id(URL_BASE, playlist_url, "/", "album");
      assert!(!matched);
    }
  }
}
