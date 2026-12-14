//! The Playlists view (key 5): every Playlist. Enter plays it, `s` shuffles it, `i` or `l`
//! opens its entries, `D` asks before deleting it. The cursor is shared with the Playlists pane
//! of the Home screen, so both point at the same Playlist.

use super::common_key_events;
use crate::core::app::{ActiveBlock, App, RouteId};
use crate::tui::event::Key;
use crate::tui::ui::home::PLAYLISTS_PANE;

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
    _ => {}
  }
}

/// Keys this view takes before the global bindings (`s` and `l` are global otherwise).
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(key, Key::Char('s' | 'i' | 'l' | 'D') | Key::Enter)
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
