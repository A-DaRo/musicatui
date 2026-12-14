use super::common_key_events;
use crate::core::app::App;
use crate::tui::event::Key;

/// Keys while the Save overlay is open: the overlay is modal, so every key goes here.
pub fn handler(key: Key, app: &mut App) {
  match key {
    Key::Esc => app.close_save_overlay(),
    Key::Enter => app.confirm_save_overlay(),
    Key::Backspace => app.save_overlay_backspace(),
    Key::Char(c) => app.save_overlay_type(c),
    k if common_key_events::down_event(k, &app.user_config.keys) => app.save_overlay_move(1),
    k if common_key_events::up_event(k, &app.user_config.keys) => app.save_overlay_move(-1),
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::store;
  use crate::tui::handlers::home::key_flow_tests::file_with;

  fn entry(artist: &str, title: &str) -> crate::core::cross_playlists::CrossEntry {
    crate::core::app::entry_for_copy(artist, title, Some(200_000), "youtube:dQw4w9WgXcQ").unwrap()
  }

  #[test]
  fn p_on_a_detail_entry_then_enter_writes_it_to_the_chosen_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let path = file_with(
      &dir,
      vec![
        ("Inbox", vec![entry("Kygo", "Firestone")]),
        ("Late", vec![]),
      ],
    );
    let mut app = App::default();
    app.refresh_home_playlists();
    assert!(app.load_playlist_detail("Inbox"));

    crate::tui::handlers::playlist_detail::handler(Key::Char('P'), &mut app);
    assert!(app.save_overlay().is_some());
    // Inbox is first in the list; one step down is Late.
    handler(Key::Down, &mut app);
    handler(Key::Enter, &mut app);

    let file = store::load(&path).unwrap();
    assert_eq!(file.playlist("Late").unwrap().entries.len(), 1);
    assert!(app.save_overlay().is_none());
  }
}
