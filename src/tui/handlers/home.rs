use super::common_key_events;
use crate::core::app::{
  home_mix_rows, ActiveBlock, App, InputContext, RouteId, View, TOP_PLAYLISTS_CARD,
};
use crate::tui::event::Key;
use crate::tui::ui::home::{HOME_CARDS, MIXES_PANE, NOW_PLAYING_CARD, PLAYLISTS_PANE, RECENT_CARD};

/// The keys the startup screen takes before the global bindings: they are local to the screen
/// and would otherwise be claimed by a global binding (`v` opens audio analysis, `a` jumps to
/// the album, for example).
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char('h' | 'l' | 's' | 'e' | 'c' | 'v' | 'i' | 'P' | 'w' | 'a')
      | Key::Tab
      | Key::Enter
      | Key::Ctrl('r')
  )
}

/// How many rows a card has. The Now playing card has none to move through.
fn card_len(app: &App, card: usize) -> usize {
  match card {
    MIXES_PANE => home_mix_rows(app.home_mixes()).len(),
    PLAYLISTS_PANE => app.cross_playlists().len(),
    RECENT_CARD => app.home_recent_listens().len(),
    _ => 0,
  }
}

/// `j` or `k` on the Top playlists card: the highlight moves through the playlists in their
/// Top playlists order. The cursor stores the playlist's file index.
fn move_playlist_cursor(app: &mut App, down: bool) {
  let order = app.home_top_playlist_order();
  let Some(&first) = order.first() else {
    return;
  };
  let cursor = app.view.home_cursor[PLAYLISTS_PANE];
  let Some(position) = order.iter().position(|&index| index == cursor) else {
    app.view.home_cursor[PLAYLISTS_PANE] = first;
    return;
  };
  let next = if down {
    (position + 1).min(order.len() - 1)
  } else {
    position.saturating_sub(1)
  };
  app.view.home_cursor[PLAYLISTS_PANE] = order[next];
}

/// `j` or `k` on the focused card.
fn move_cursor(app: &mut App, down: bool) {
  let card = app.view.home_card;
  if card == PLAYLISTS_PANE {
    move_playlist_cursor(app, down);
    return;
  }
  let len = card_len(app, card);
  if len == 0 {
    return;
  }
  let cursor = app.view.home_cursor[card];
  app.view.home_cursor[card] = if down {
    (cursor + 1).min(len - 1)
  } else {
    cursor.saturating_sub(1)
  };
}

/// Enter or `s` on the focused card. Now playing opens the Player view; a mix or a playlist
/// plays (`s` shuffles a playlist); a recent track plays now.
fn activate(app: &mut App, shuffle: bool) {
  match app.view.home_card {
    NOW_PLAYING_CARD => app.switch_view(View::Player),
    MIXES_PANE => {
      let rows = home_mix_rows(app.home_mixes());
      let cursor = app.view.home_cursor[MIXES_PANE];
      if let Some(row) = rows.get(cursor).cloned() {
        // A mix is already in recommendation order: `s` starts it as Enter does.
        if shuffle {
          app.set_status_message("Mixes are already in recommendation order", 3);
        }
        // A row that cannot play says why on the status line.
        app.start_home_mix(&row, false);
      }
    }
    PLAYLISTS_PANE => {
      let index = app.view.home_cursor[PLAYLISTS_PANE];
      if index < app.cross_playlists().len() {
        app.play_home_playlist(index, shuffle);
      }
    }
    RECENT_CARD if !shuffle => {
      let index = app.view.home_cursor[RECENT_CARD];
      app.play_home_recent(index);
    }
    _ => {}
  }
}

/// `N`: the name prompt, typed into the input box, which closes back to the screen on Enter
/// or Esc.
pub(super) fn open_new_playlist_prompt(app: &mut App) {
  app.view.input.clear();
  app.view.input_idx = 0;
  app.view.input_cursor_position = 0;
  app.view.input_context = InputContext::NewPlaylistName;
  app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
}

/// `v`: opens the preview of the highlighted playlist or mix on the play queue screen.
fn preview(app: &mut App) {
  match app.view.home_card {
    PLAYLISTS_PANE => {
      let index = app.view.home_cursor[PLAYLISTS_PANE];
      app.open_home_playlist_preview(index);
    }
    MIXES_PANE => {
      let rows = home_mix_rows(app.home_mixes());
      let cursor = app.view.home_cursor[MIXES_PANE];
      if let Some(row) = rows.get(cursor).cloned() {
        app.open_home_mix_preview(&row);
      }
    }
    _ => {}
  }
}

pub fn handler(key: Key, app: &mut App) {
  let card = app.view.home_card;
  match key {
    Key::Tab => app.view.home_card = (card + 1) % HOME_CARDS,
    Key::Char('h') => app.view.home_card = card.saturating_sub(1),
    Key::Char('l') => app.view.home_card = (card + 1).min(HOME_CARDS - 1),
    k if common_key_events::down_event(k, &app.user_config.keys) => move_cursor(app, true),
    k if common_key_events::up_event(k, &app.user_config.keys) => move_cursor(app, false),
    Key::Enter => activate(app, false),
    Key::Char('s') => activate(app, true),
    Key::Char('e') => {
      app.cycle_home_engine();
    }
    Key::Char('c') => open_new_playlist_prompt(app),
    Key::Char('v') => preview(app),
    Key::Ctrl('r') => {
      app.refresh_home_mixes();
      app.set_status_message("Refreshing autoplay mixes...", 3);
    }
    Key::Char('P' | 'w') if card == RECENT_CARD => {
      let index = app.view.home_cursor[RECENT_CARD];
      app.save_home_recent(index);
    }
    Key::Char('P' | 'w') => app.open_save_overlay_for_now_playing(),
    Key::Char('a') if card == RECENT_CARD => {
      let index = app.view.home_cursor[RECENT_CARD];
      app.enqueue_home_recent(index);
    }
    Key::Char('i') => match card {
      PLAYLISTS_PANE => {
        if app.open_home_playlist_detail() {
          app.push_navigation_stack(RouteId::PlaylistDetail, ActiveBlock::PlaylistDetail);
        }
      }
      RECENT_CARD => {
        let index = app.view.home_cursor[RECENT_CARD];
        app.preview_home_recent(index);
      }
      _ => {}
    },
    Key::Char('D') if card == PLAYLISTS_PANE => {
      let cursor = app.view.home_cursor[TOP_PLAYLISTS_CARD];
      if let Some(name) = app
        .cross_playlists()
        .get(cursor)
        .map(|list| list.name.clone())
      {
        app.begin_delete_cross_playlist(&name);
      }
    }
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn tab_cycles_the_cards_and_wraps_back_to_now_playing() {
    let mut app = App::default();
    for expected in [1, 2, 3, 0] {
      handler(Key::Tab, &mut app);
      assert_eq!(app.view.home_card, expected);
    }
  }

  #[test]
  fn h_and_l_step_between_neighbouring_cards_and_stop_at_the_ends() {
    let mut app = App::default();
    handler(Key::Char('h'), &mut app);
    assert_eq!(app.view.home_card, NOW_PLAYING_CARD);
    for _ in 0..5 {
      handler(Key::Char('l'), &mut app);
    }
    assert_eq!(app.view.home_card, RECENT_CARD);
    handler(Key::Char('h'), &mut app);
    assert_eq!(app.view.home_card, PLAYLISTS_PANE);
  }

  #[test]
  fn the_cursor_stops_at_the_last_mix_row() {
    let mut app = App::default();
    app.view.home_card = MIXES_PANE;
    for _ in 0..20 {
      handler(Key::Char('j'), &mut app);
    }
    let rows = home_mix_rows(app.home_mixes()).len();
    assert_eq!(app.view.home_cursor[MIXES_PANE], rows - 1);
  }

  #[test]
  fn enter_on_now_playing_opens_the_player_view() {
    let mut app = App::default();
    handler(Key::Enter, &mut app);
    assert_eq!(app.current_view(), View::Player);
  }

  #[test]
  fn n_opens_the_name_prompt_in_the_input_box() {
    let mut app = App::default();
    handler(Key::Char('c'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    assert_eq!(app.view.input_context, InputContext::NewPlaylistName);
  }

  #[test]
  fn v_without_a_playlist_says_there_is_nothing_to_preview() {
    let mut app = App::default();
    app.view.home_card = PLAYLISTS_PANE;
    handler(Key::Char('v'), &mut app);
    assert_eq!(app.status_message(), Some("No playlist to preview yet"));
  }

  #[test]
  fn enter_on_an_empty_recent_card_plays_nothing() {
    let mut app = App::default();
    app.view.home_card = RECENT_CARD;
    handler(Key::Enter, &mut app);
    assert!(app.play_queue().now_playing().is_none());
    assert_eq!(app.current_view(), View::Home);
  }
}

#[cfg(test)]
pub(crate) mod key_flow_tests {
  use super::*;
  use crate::core::app::{ActiveBlock, HomeMixes, PlatformMix};
  use crate::core::cross_playlists::{
    store, Candidate, CandidateSite, Candidates, CrossEntry, CrossFile,
  };
  use crate::core::engine::{AlgoMode, Engine};

  fn entry(artist: &str, title: &str) -> CrossEntry {
    let mut candidates = Candidates::default();
    candidates.set(
      CandidateSite::YouTube,
      Candidate {
        uri: "youtube:dQw4w9WgXcQ".into(),
        verified: false,
        streamable: None,
        evidence: None,
      },
    );
    CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: "2026-12-14T10:00:00Z".into(),
      candidates,
      local_path: None,
    }
  }

  /// Writes a playlist file into `dir` and points the store at it for this test thread.
  pub(crate) fn file_with(
    dir: &tempfile::TempDir,
    lists: Vec<(&str, Vec<CrossEntry>)>,
  ) -> std::path::PathBuf {
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    for (name, entries) in lists {
      file.playlist_or_create(name).entries = entries;
    }
    store::save(&path, &file).unwrap();
    store::set_test_path(path.clone());
    path
  }

  #[test]
  fn enter_on_a_playlist_plays_it_in_partial_mode() {
    let dir = tempfile::tempdir().unwrap();
    file_with(&dir, vec![("Inbox", vec![entry("A", "One")])]);
    let mut app = App::default();
    app.refresh_home_playlists();
    app.view.home_card = PLAYLISTS_PANE;
    handler(Key::Enter, &mut app);
    assert_eq!(app.play_queue().mode(), AlgoMode::Partial);
    assert_eq!(app.play_queue().user_len(), 1);
  }

  #[test]
  fn s_on_a_top_playlist_shuffles_it_in_partial_mode() {
    let dir = tempfile::tempdir().unwrap();
    file_with(
      &dir,
      vec![(
        "Inbox",
        vec![entry("A", "One"), entry("B", "Two"), entry("C", "Three")],
      )],
    );
    let mut app = App::default();
    app.refresh_home_playlists();
    app.view.home_card = PLAYLISTS_PANE;
    handler(Key::Char('s'), &mut app);
    assert_eq!(app.play_queue().mode(), AlgoMode::Partial);
    assert_eq!(app.play_queue().user_len(), 3);
  }

  #[test]
  fn i_on_a_top_playlist_opens_its_detail() {
    let dir = tempfile::tempdir().unwrap();
    file_with(&dir, vec![("Inbox", vec![entry("A", "One")])]);
    let mut app = App::default();
    app.refresh_home_playlists();
    app.view.home_card = PLAYLISTS_PANE;
    handler(Key::Char('i'), &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::PlaylistDetail
    );
    assert_eq!(
      app.playlist_detail().map(|d| d.name.as_str()),
      Some("Inbox")
    );
  }

  #[test]
  fn enter_on_a_soundcloud_mix_locks_the_engine_and_plays_in_total_mode() {
    let mut app = App::default();
    app.publish_home_mixes(
      0,
      HomeMixes {
        loaded: true,
        themes: vec![],
        platform: vec![PlatformMix {
          site: CandidateSite::SoundCloud,
          name: "Song Mix".into(),
          subtitle: "Artist".into(),
          load: crate::core::app::MixLoad::Seeded,
          tracks: vec![],
        }],
      },
    );
    app.view.home_card = MIXES_PANE;
    // Three Total Mix rows come first, so the platform mix is row 3.
    app.view.home_cursor[MIXES_PANE] = 3;
    handler(Key::Enter, &mut app);
    assert_eq!(app.play_queue().engine(), Engine::SoundCloudOnly);
    assert_eq!(app.play_queue().mode(), AlgoMode::Total);
  }

  #[test]
  fn a_name_typed_into_the_new_playlist_prompt_creates_the_playlist_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = file_with(&dir, vec![]);
    let mut app = App::default();
    app.refresh_home_playlists();
    handler(Key::Char('c'), &mut app);
    for c in "Late".chars() {
      crate::tui::handlers::input_handler(Key::Char(c), &mut app);
    }
    crate::tui::handlers::input_handler(Key::Enter, &mut app);
    let file = store::load(&path).unwrap();
    assert_eq!(file.playlists[0].name, "Late");
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Home);
  }
}

#[cfg(test)]
mod delete_flow_tests {
  use super::key_flow_tests::file_with;
  use super::*;
  use crate::core::app::DialogContext;
  use crate::core::cross_playlists::Candidates;
  use crate::core::cross_playlists::{store, CrossEntry};
  use crate::tui::handlers::dialog;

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

  /// A Home screen with "Inbox" (two tracks) and "Late" in the Top playlists card, cursor on
  /// Inbox.
  fn home_with_two_playlists(dir: &tempfile::TempDir) -> (App, std::path::PathBuf) {
    let path = file_with(
      dir,
      vec![
        ("Inbox", vec![entry("One"), entry("Two")]),
        ("Late", vec![entry("Three")]),
      ],
    );
    let mut app = App::default();
    app.refresh_home_playlists();
    app.set_current_route_state(Some(ActiveBlock::Home), Some(ActiveBlock::Home));
    app.view.home_card = PLAYLISTS_PANE;
    app.view.home_cursor[PLAYLISTS_PANE] = 0;
    (app, path)
  }

  #[test]
  fn d_on_the_playlists_card_opens_the_confirmation_for_the_highlighted_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _path) = home_with_two_playlists(&dir);
    handler(Key::Char('D'), &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::DeleteCrossPlaylistConfirm)
    );
    assert_eq!(app.view.dialog.as_deref(), Some("Inbox"));
  }

  #[test]
  fn y_deletes_the_playlist_and_the_home_screen_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = home_with_two_playlists(&dir);
    handler(Key::Char('D'), &mut app);
    dialog::handler(Key::Char('y'), &mut app);
    let file = store::load(&path).unwrap();
    assert!(file.playlist("Inbox").is_none());
    assert!(file.playlist("Late").is_some());
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Home);
    assert_eq!(app.status_message(), Some("Deleted Inbox"));
    assert_eq!(app.cross_playlists().len(), 1);
  }

  #[test]
  fn n_and_esc_keep_the_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = home_with_two_playlists(&dir);
    handler(Key::Char('D'), &mut app);
    dialog::handler(Key::Char('n'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Home);
    assert!(store::load(&path).unwrap().playlist("Inbox").is_some());

    handler(Key::Char('D'), &mut app);
    crate::tui::handlers::handle_escape(&mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Home);
    assert!(store::load(&path).unwrap().playlist("Inbox").is_some());
    assert!(app.view.dialog.is_none());
  }

  #[test]
  fn y_in_the_playlist_detail_deletes_it_and_returns_to_home() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, path) = home_with_two_playlists(&dir);
    assert!(app.load_playlist_detail("Inbox"));
    app.push_navigation_stack(RouteId::PlaylistDetail, ActiveBlock::PlaylistDetail);
    crate::tui::handlers::playlist_detail::handler(Key::Char('D'), &mut app);
    dialog::handler(Key::Char('y'), &mut app);
    assert!(store::load(&path).unwrap().playlist("Inbox").is_none());
    assert!(app.playlist_detail().is_none());
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Home);
    assert_eq!(app.status_message(), Some("Deleted Inbox"));
  }

  #[test]
  fn the_confirmation_names_the_playlist_and_its_track_count() {
    use ratatui::{backend::TestBackend, Terminal};
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _path) = home_with_two_playlists(&dir);
    handler(Key::Char('D'), &mut app);
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    terminal
      .draw(|f| crate::tui::ui::popups::draw_dialog(f, &app))
      .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = (0..20)
      .map(|y| {
        (0..100)
          .filter_map(|x| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
          .collect::<String>()
          + "\n"
      })
      .collect();
    assert!(
      text.contains("Delete playlist \"Inbox\" (2 tracks)? This cannot be undone."),
      "{text}"
    );
    assert!(text.contains("[y] Delete  [n] Cancel"), "{text}");
  }
}

#[cfg(test)]
mod recent_card_tests {
  use super::*;
  use crate::core::app::listen_for_tests;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;

  /// An App on the Home screen with the Recently played card focused and one listen of
  /// "Song" by "Artist" on a YouTube copy.
  fn app_with_one_listen() -> App {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.set_home_listens(vec![listen_for_tests(
      "Song",
      "Artist",
      Some("youtube:abc"),
    )]);
    app.view.home_card = RECENT_CARD;
    app
  }

  #[test]
  fn enter_on_a_recent_track_plays_it_now() {
    let mut app = app_with_one_listen();
    handler(Key::Enter, &mut app);
    assert_eq!(
      app.play_queue().now_playing().map(|item| item.uri.as_str()),
      Some("youtube:abc")
    );
  }

  #[test]
  fn a_queues_the_recent_track_at_the_end_of_the_user_queue() {
    let mut app = app_with_one_listen();
    handler(Key::Char('a'), &mut app);
    assert_eq!(app.play_queue().user_len(), 1);
    assert_eq!(app.status_message(), Some("Queued Song"));
  }

  #[test]
  fn i_on_a_recent_track_opens_it_in_the_player_view_as_a_preview() {
    let mut app = app_with_one_listen();
    handler(Key::Char('i'), &mut app);
    assert_eq!(app.current_view(), View::Player);
    assert_eq!(
      app.player_preview().map(|track| track.name.as_str()),
      Some("Song")
    );
  }

  #[test]
  fn p_on_a_recent_track_opens_the_save_overlay_on_it() {
    let mut app = app_with_one_listen();
    handler(Key::Char('P'), &mut app);
    assert!(app.save_overlay().is_some());
  }
}
