//! The Playlists view (key 5): every Playlist. Enter plays it, `s` shuffles it, `i` or `l`
//! opens its entries, `D` asks before deleting it. The cursor is shared with the Playlists pane
//! of the Home screen, so both point at the same Playlist.

use super::common_key_events;
use crate::core::app::{ActiveBlock, App, InputContext, RouteId};
use crate::tui::event::Key;
use crate::tui::ui::home::PLAYLISTS_PANE;
use unicode_width::UnicodeWidthStr;

/// `r`: the rename prompt, typed into the input box, prefilled with the playlist's name.
fn open_rename_prompt(app: &mut App) {
  let name = app.view.playlist_rename_target.clone().unwrap_or_default();
  app.view.input = name.chars().collect();
  app.view.input_idx = app.view.input.len();
  app.view.input_cursor_position = UnicodeWidthStr::width(name.as_str()) as u16;
  app.view.input_context = InputContext::RenamePlaylist;
  app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
}

/// `I`: the import prompt, with the picker of the signed-in accounts' playlists below it.
fn open_import_prompt(app: &mut App) {
  app.view.input.clear();
  app.view.input_idx = 0;
  app.view.input_cursor_position = 0;
  app.view.input_context = InputContext::ImportPlaylist;
  app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
  app.begin_import_prompt();
}

pub fn handler(key: Key, app: &mut App) {
  let len = app.cross_playlists().len();
  let cursor = app.view.home_cursor[PLAYLISTS_PANE].min(len.saturating_sub(1));
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if len > 0 {
        app.view.home_cursor[PLAYLISTS_PANE] = (cursor + 1).min(len - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.home_cursor[PLAYLISTS_PANE] = cursor.saturating_sub(1);
    }
    Key::Enter if cursor < len => app.play_home_playlist(cursor, false),
    Key::Char('s') if cursor < len => app.play_home_playlist(cursor, true),
    Key::Char('i' | 'l') => {
      app.view.home_cursor[PLAYLISTS_PANE] = cursor;
      if app.open_home_playlist_detail() {
        app.push_navigation_stack(RouteId::PlaylistDetail, ActiveBlock::PlaylistDetail);
      }
    }
    Key::Char('D') => {
      if let Some(name) = app
        .cross_playlists()
        .get(cursor)
        .map(|list| list.name.clone())
      {
        app.begin_delete_cross_playlist(&name);
      }
    }
    Key::Char('c') => super::home::open_new_playlist_prompt(app),
    k if k == app.user_config.keys.row_rename && cursor < len => {
      if app.begin_rename_home_playlist(cursor) {
        open_rename_prompt(app);
      }
    }
    Key::Char('x') if cursor < len => app.rescan_home_playlist(cursor),
    Key::Char('O') if cursor < len => {
      if let Some(name) = app
        .cross_playlists()
        .get(cursor)
        .map(|list| list.name.clone())
      {
        app.toggle_offline_playlist(&name);
      }
    }
    Key::Char('I') => open_import_prompt(app),
    Key::Char('f') => {
      app.set_status_message("Open a playlist (i) to find a track copy", 3);
    }
    _ => {}
  }
}

/// Keys this view takes before the global bindings (`s` and `l` are global otherwise).
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char('s' | 'i' | 'l' | 'D' | 'c' | 'E' | 'I' | 'r' | 'x' | 'O' | 'f') | Key::Enter
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::View;

  #[test]
  fn the_cursor_stays_put_without_playlists() {
    let mut app = App::default();
    app.switch_view(View::Playlists);
    handler(Key::Char('j'), &mut app);
    handler(Key::Char('k'), &mut app);
    assert_eq!(app.view.home_cursor[PLAYLISTS_PANE], 0);
  }
}

#[cfg(test)]
mod flow_tests {
  use super::*;
  use crate::core::app::{DialogContext, View};
  use crate::core::cross_playlists::{store, Candidates, CrossEntry};
  use crate::tui::handlers::home::key_flow_tests::file_with;
  use crate::tui::handlers::input_handler;

  fn entry(title: &str) -> CrossEntry {
    CrossEntry {
      artist: "Artist".into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: "2026-12-14T10:00:00Z".into(),
      candidates: Candidates::default(),
      local_path: None,
    }
  }

  /// The Playlists view with "Inbox" (One, Two) and "Late" (Three), the cursor on Inbox.
  fn playlists_app(dir: &tempfile::TempDir) -> (App, std::path::PathBuf) {
    let path = file_with(
      dir,
      vec![
        ("Inbox", vec![entry("One"), entry("Two")]),
        ("Late", vec![entry("Three")]),
      ],
    );
    let mut app = App::default();
    app.refresh_home_playlists();
    app.switch_view(View::Playlists);
    app.view.home_cursor[PLAYLISTS_PANE] = 0;
    (app, path)
  }

  fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
      input_handler(Key::Char(c), app);
    }
  }

  fn clear_input(app: &mut App) {
    app.view.input.clear();
    app.view.input_idx = 0;
    app.view.input_cursor_position = 0;
  }

  #[test]
  fn n_opens_the_name_prompt_and_esc_returns_focus_to_the_playlists_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    handler(Key::Char('c'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    assert_eq!(app.view.input_context, InputContext::NewPlaylistName);

    type_text(&mut app, "Mix");
    input_handler(Key::Esc, &mut app);
    assert_eq!(app.get_current_route().id, RouteId::Playlists);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
    assert!(store::load(&path).unwrap().playlist("Mix").is_none());
  }

  #[test]
  fn enter_on_the_name_prompt_creates_the_playlist_and_keeps_focus_on_the_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    handler(Key::Char('c'), &mut app);
    clear_input(&mut app);
    type_text(&mut app, "Mix");
    input_handler(Key::Enter, &mut app);
    assert!(store::load(&path).unwrap().playlist("Mix").is_some());
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
    assert_eq!(
      app.cross_playlists()[app.view.home_cursor[PLAYLISTS_PANE]].name,
      "Mix"
    );
  }

  #[test]
  fn r_prefills_the_rename_prompt_and_enter_renames_keeping_the_entries() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    handler(Key::Char('E'), &mut app);
    assert_eq!(app.view.input_context, InputContext::RenamePlaylist);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    let prefilled: String = app.view.input.iter().collect();
    assert_eq!(prefilled, "Inbox");

    clear_input(&mut app);
    type_text(&mut app, "Mixtape");
    input_handler(Key::Enter, &mut app);

    let file = store::load(&path).unwrap();
    assert!(file.playlist("Inbox").is_none());
    let renamed = file.playlist("Mixtape").unwrap();
    assert_eq!(renamed.entries.len(), 2);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
    assert_eq!(app.cross_playlists()[0].name, "Mixtape");
  }

  #[test]
  fn renaming_to_an_existing_or_empty_name_is_refused_and_the_file_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);

    handler(Key::Char('E'), &mut app);
    clear_input(&mut app);
    type_text(&mut app, "Late");
    input_handler(Key::Enter, &mut app);
    assert!(store::load(&path).unwrap().playlist("Inbox").is_some());
    assert!(app
      .status_message()
      .is_some_and(|message| message.contains("already exists")));
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);

    handler(Key::Char('E'), &mut app);
    clear_input(&mut app);
    input_handler(Key::Enter, &mut app);
    let file = store::load(&path).unwrap();
    assert!(file.playlist("Inbox").is_some());
    assert!(app
      .status_message()
      .is_some_and(|message| message.contains("needs a name")));
  }

  #[test]
  fn x_on_a_playlist_whose_tracks_have_every_copy_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = file_with(&dir, vec![("Full", vec![])]);
    let mut app = App::default();
    app.refresh_home_playlists();
    app.switch_view(View::Playlists);
    handler(Key::Char('x'), &mut app);
    assert!(app
      .status_message()
      .is_some_and(|message| message.contains("has all its copies")));
    assert!(store::load(&path).unwrap().playlist("Full").is_some());
  }

  fn picker_row(title: &str) -> crate::core::app::SearchCollection {
    crate::core::app::SearchCollection {
      site: crate::core::app::SearchSite::SoundCloud,
      title: title.into(),
      artist: "someone".into(),
      track_count: Some(3),
      url: format!(
        "https://soundcloud.com/someone/sets/{}",
        title.to_lowercase()
      ),
    }
  }

  #[test]
  fn capital_i_opens_the_import_prompt_and_esc_returns_to_the_playlists_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _path) = playlists_app(&dir);
    handler(Key::Char('I'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    assert_eq!(app.view.input_context, InputContext::ImportPlaylist);
    type_text(&mut app, "https://example.com");
    input_handler(Key::Esc, &mut app);
    assert_eq!(app.get_current_route().id, RouteId::Playlists);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
    assert!(!app.view.import_on_list);
  }

  #[test]
  fn an_address_that_is_not_a_playlist_keeps_the_prompt_open_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _path) = playlists_app(&dir);
    handler(Key::Char('I'), &mut app);
    type_text(&mut app, "https://example.com/list");
    input_handler(Key::Enter, &mut app);
    assert_eq!(
      app.import_picker().error.as_deref(),
      Some("not a playlist URL I can import: https://example.com/list")
    );
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    assert_eq!(app.view.input_context, InputContext::ImportPlaylist);

    input_handler(Key::Char('x'), &mut app);
    assert!(app.import_picker().error.is_none());
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn tab_moves_focus_to_the_picked_list_and_enter_there_imports_the_highlighted_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _path) = playlists_app(&dir);
    handler(Key::Char('I'), &mut app);
    app.set_import_picker(
      app.import_picker().generation,
      vec![picker_row("Lofi"), picker_row("Drive")],
      Vec::new(),
    );
    input_handler(Key::Tab, &mut app);
    assert!(app.view.import_on_list);
    input_handler(Key::Down, &mut app);
    assert_eq!(app.view.import_cursor, 1);
    input_handler(Key::Up, &mut app);
    assert_eq!(app.view.import_cursor, 0);
    input_handler(Key::Enter, &mut app);
    assert!(app
      .status_message()
      .is_some_and(|message| message == "Importing Lofi…"));
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
  }

  #[test]
  fn up_at_the_top_of_the_list_and_typing_on_it_both_return_focus_to_the_address_line() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _path) = playlists_app(&dir);
    handler(Key::Char('I'), &mut app);
    app.set_import_picker(
      app.import_picker().generation,
      vec![picker_row("Lofi")],
      Vec::new(),
    );
    input_handler(Key::Tab, &mut app);
    input_handler(Key::Up, &mut app);
    assert!(!app.view.import_on_list);

    input_handler(Key::Tab, &mut app);
    input_handler(Key::Char('h'), &mut app);
    assert!(!app.view.import_on_list);
    let typed: String = app.view.input.iter().collect();
    assert_eq!(typed, "h");
  }

  #[test]
  fn i_opens_the_detail_and_esc_on_it_returns_to_the_playlists_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _path) = playlists_app(&dir);
    handler(Key::Char('i'), &mut app);
    assert_eq!(app.get_current_route().id, RouteId::PlaylistDetail);
    crate::tui::handlers::handle_escape(&mut app);
    assert_eq!(app.get_current_route().id, RouteId::Playlists);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
    assert_eq!(app.current_view(), View::Playlists);
  }

  #[test]
  fn d_on_the_detail_asks_first_and_n_keeps_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    handler(Key::Char('i'), &mut app);
    crate::tui::handlers::playlist_detail::handler(Key::Char('d'), &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::RemoveCrossEntryConfirm)
    );
    crate::tui::handlers::dialog::handler(Key::Char('n'), &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::PlaylistDetail
    );
    assert_eq!(
      store::load(&path)
        .unwrap()
        .playlist("Inbox")
        .unwrap()
        .entries
        .len(),
      2
    );
  }

  #[test]
  fn y_on_the_detail_removes_the_entry_and_the_detail_stays_open() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    handler(Key::Char('i'), &mut app);
    app.view.detail_cursor = 1;
    crate::tui::handlers::playlist_detail::handler(Key::Char('d'), &mut app);
    crate::tui::handlers::dialog::handler(Key::Char('y'), &mut app);

    let titles: Vec<String> = store::load(&path)
      .unwrap()
      .playlist("Inbox")
      .unwrap()
      .entries
      .iter()
      .map(|e| e.title.clone())
      .collect();
    assert_eq!(titles, ["One"]);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::PlaylistDetail
    );
    assert_eq!(app.playlist_detail().unwrap().entries.len(), 1);
    assert!(app.view.playlist_entry_removal.is_none());
  }

  #[test]
  fn j_and_k_on_the_detail_reorder_the_file_and_the_cursor_follows_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    handler(Key::Char('i'), &mut app);
    crate::tui::handlers::playlist_detail::handler(Key::Char('J'), &mut app);
    assert_eq!(app.view.detail_cursor, 1);
    let titles = |path: &std::path::Path| -> Vec<String> {
      store::load(path)
        .unwrap()
        .playlist("Inbox")
        .unwrap()
        .entries
        .iter()
        .map(|e| e.title.clone())
        .collect()
    };
    assert_eq!(titles(&path), ["Two", "One"]);

    crate::tui::handlers::playlist_detail::handler(Key::Char('K'), &mut app);
    assert_eq!(app.view.detail_cursor, 0);
    assert_eq!(titles(&path), ["One", "Two"]);
  }

  #[test]
  fn capital_o_asks_before_turning_an_offline_playlist_off_and_n_keeps_it_offline() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    let mut file = store::load(&path).unwrap();
    file.playlist_or_create("Inbox").offline = true;
    store::save(&path, &file).unwrap();
    app.refresh_home_playlists();

    handler(Key::Char('O'), &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::OfflineOffConfirm)
    );
    crate::tui::handlers::dialog::handler(Key::Char('n'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
    assert!(
      store::load(&path)
        .unwrap()
        .playlist("Inbox")
        .unwrap()
        .offline
    );
  }

  #[test]
  fn capital_o_on_a_playlist_that_is_not_offline_takes_it_offline_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = playlists_app(&dir);
    handler(Key::Char('O'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
    assert!(
      store::load(&path)
        .unwrap()
        .playlist("Inbox")
        .unwrap()
        .offline
    );
  }

  #[test]
  fn a_on_the_detail_queues_the_entry_at_the_end_of_the_user_queue() {
    let dir = tempfile::tempdir().unwrap();
    let mut file_entries = vec![entry("One")];
    file_entries[0].candidates.set(
      crate::core::cross_playlists::CandidateSite::YouTube,
      crate::core::cross_playlists::Candidate {
        uri: "youtube:dQw4w9WgXcQ".into(),
        verified: false,
        streamable: None,
        evidence: None,
      },
    );
    file_with(&dir, vec![("Inbox", file_entries)]);
    let mut app = App::default();
    app.refresh_home_playlists();
    app.switch_view(View::Playlists);
    assert!(app.open_home_playlist_detail());
    app.push_navigation_stack(RouteId::PlaylistDetail, ActiveBlock::PlaylistDetail);
    crate::tui::handlers::playlist_detail::handler(Key::Char('a'), &mut app);
    assert_eq!(app.play_queue().user_len(), 1);
  }
}
