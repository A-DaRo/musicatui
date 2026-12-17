use super::common_key_events;
use crate::core::app::{home_mix_rows, ActiveBlock, App, InputContext, RouteId};
use crate::tui::event::Key;
use crate::tui::ui::home::{MIXES_PANE, PLAYLISTS_PANE};

/// The keys the startup screen takes before the global bindings: they are local to the screen
/// and would otherwise be claimed by a global binding (`v` opens audio analysis, for example).
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char('h' | 'l' | 's' | 'e' | 'N' | 'v' | 'i' | 'P')
      | Key::Tab
      | Key::Enter
      | Key::Ctrl('r')
  )
}

/// How many rows a pane has.
fn pane_len(app: &App, pane: usize) -> usize {
  match pane {
    PLAYLISTS_PANE => app.cross_playlists().len(),
    _ => home_mix_rows(app.home_mixes()).len(),
  }
}

/// Enter or `s` on the focused row.
fn activate(app: &mut App, shuffle: bool) {
  let pane = app.view.home_pane;
  let cursor = app.view.home_cursor[pane];
  match pane {
    PLAYLISTS_PANE => {
      if cursor < app.cross_playlists().len() {
        app.play_home_playlist(cursor, shuffle);
      }
    }
    _ => {
      let rows = home_mix_rows(app.home_mixes());
      if let Some(row) = rows.get(cursor).cloned() {
        // A mix is already in recommendation order: `s` starts it as Enter does.
        if shuffle {
          app.set_status_message("Mixes are already in recommendation order", 3);
        }
        // A row that cannot play says why on the status line.
        app.start_home_mix(&row, false);
      }
    }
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
  let pane = app.view.home_pane;
  let cursor = app.view.home_cursor[pane];
  if pane == PLAYLISTS_PANE {
    app.open_home_playlist_preview(cursor);
  } else {
    let rows = home_mix_rows(app.home_mixes());
    if let Some(row) = rows.get(cursor).cloned() {
      app.open_home_mix_preview(&row);
    }
  }
}

pub fn handler(key: Key, app: &mut App) {
  let pane = app.view.home_pane;
  match key {
    Key::Char('h') => app.view.home_pane = PLAYLISTS_PANE,
    Key::Char('l') => app.view.home_pane = MIXES_PANE,
    Key::Tab => app.view.home_pane = (pane + 1) % 2,
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      let len = pane_len(app, pane);
      if len > 0 {
        let cursor = app.view.home_cursor[pane];
        app.view.home_cursor[pane] = (cursor + 1).min(len - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.home_cursor[pane] = app.view.home_cursor[pane].saturating_sub(1);
    }
    Key::Enter => activate(app, false),
    Key::Char('s') => activate(app, true),
    Key::Char('e') => {
      app.cycle_home_engine();
    }
    Key::Char('N') => open_new_playlist_prompt(app),
    Key::Char('v') => preview(app),
    Key::Ctrl('r') => {
      app.refresh_home_mixes();
      app.set_status_message("Refreshing autoplay mixes...", 3);
    }
    Key::Char('P') => app.open_save_overlay_for_now_playing(),
    Key::Char('i') if app.open_home_playlist_detail() => {
      app.push_navigation_stack(RouteId::PlaylistDetail, ActiveBlock::PlaylistDetail);
    }
    Key::Char('D') if pane == PLAYLISTS_PANE => {
      let cursor = app.view.home_cursor[pane];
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
  fn tab_and_h_l_move_between_the_panes() {
    let mut app = App::default();
    handler(Key::Char('l'), &mut app);
    assert_eq!(app.view.home_pane, MIXES_PANE);
    handler(Key::Char('h'), &mut app);
    assert_eq!(app.view.home_pane, PLAYLISTS_PANE);
    handler(Key::Tab, &mut app);
    assert_eq!(app.view.home_pane, MIXES_PANE);
  }

  #[test]
  fn the_cursor_stops_at_the_last_mix_row() {
    let mut app = App::default();
    app.view.home_pane = MIXES_PANE;
    for _ in 0..20 {
      handler(Key::Char('j'), &mut app);
    }
    let rows = home_mix_rows(app.home_mixes()).len();
    assert_eq!(app.view.home_cursor[MIXES_PANE], rows - 1);
  }

  #[test]
  fn n_opens_the_name_prompt_in_the_input_box() {
    let mut app = App::default();
    handler(Key::Char('N'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    assert_eq!(app.view.input_context, InputContext::NewPlaylistName);
  }

  #[test]
  fn v_without_a_playlist_says_there_is_nothing_to_preview() {
    let mut app = App::default();
    handler(Key::Char('v'), &mut app);
    assert_eq!(app.status_message(), Some("No playlist to preview yet"));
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
  fn enter_on_a_playlist_plays_it_in_zero_mode() {
    let dir = tempfile::tempdir().unwrap();
    file_with(&dir, vec![("Inbox", vec![entry("A", "One")])]);
    let mut app = App::default();
    app.refresh_home_playlists();
    handler(Key::Enter, &mut app);
    assert_eq!(app.play_queue().mode(), AlgoMode::Zero);
    assert_eq!(app.play_queue().user_len(), 1);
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
    app.view.home_pane = MIXES_PANE;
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
    handler(Key::Char('N'), &mut app);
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

  /// A Home screen with "Inbox" (two tracks) and "Late" in the Playlists pane, cursor on Inbox.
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
    app.view.home_pane = PLAYLISTS_PANE;
    app.view.home_cursor[PLAYLISTS_PANE] = 0;
    (app, path)
  }

  #[test]
  fn d_on_the_playlists_pane_opens_the_confirmation_for_the_highlighted_playlist() {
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
