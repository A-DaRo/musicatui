use super::common_key_events;
use crate::core::app::{App, LikeTarget, PlayerFind};
use crate::core::cross_playlists::resolver;
use crate::tui::event::Key;

/// The keys the detail screen takes before the global bindings that share their letters
/// (`d` manages devices, for example).
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char('s' | 'd' | 'P' | 'w' | 'J' | 'K' | '+' | 'a' | 'x' | 'i' | 'D' | 'L' | 'f')
      | Key::Enter
  )
}

pub fn handler(key: Key, app: &mut App) {
  let Some(len) = app.playlist_detail().map(|detail| detail.entries.len()) else {
    return;
  };
  let cursor = app.view.detail_cursor;
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if len > 0 {
        app.view.detail_cursor = (cursor + 1).min(len - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.detail_cursor = cursor.saturating_sub(1);
    }
    Key::Enter => app.play_playlist_detail(cursor, false),
    Key::Char('s') => app.play_playlist_detail(0, true),
    Key::Char('d') => {
      if cursor < len {
        app.begin_remove_playlist_detail_entry(cursor);
      }
    }
    Key::Char('J') => app.move_playlist_detail_entry(true),
    Key::Char('K') => app.move_playlist_detail_entry(false),
    Key::Char('+') => app.add_playing_track_to_playlist_detail(),
    Key::Char('x') if cursor < len => app.rescan_playlist_detail_entry(cursor),
    Key::Char('a') if cursor < len => app.enqueue_playlist_detail_entry(cursor),
    Key::Char('P' | 'w') => app.open_save_overlay_from_detail(cursor),
    Key::Char('i') => {
      if let Some(entry) = app
        .playlist_detail()
        .and_then(|detail| detail.entries.get(cursor))
      {
        let track = crate::core::cross_playlists::table_row(entry);
        app.open_player_preview(track);
      }
    }
    Key::Char('D') => {
      if let Some(name) = app.playlist_detail().map(|detail| detail.name.clone()) {
        app.begin_delete_cross_playlist(&name);
      }
    }
    Key::Char('L') => {
      let track = app
        .playlist_detail()
        .and_then(|detail| detail.entries.get(cursor))
        .map(crate::core::cross_playlists::table_row);
      if let Some(track) = track {
        app.toggle_like(LikeTarget::from_track(&track));
      }
    }
    Key::Char('f') => {
      let target = app
        .playlist_detail()
        .and_then(|detail| detail.entries.get(cursor))
        .map(|entry| {
          let uri = resolver::play_order(entry)
            .first()
            .map(|p| p.uri.to_string());
          PlayerFind {
            artist: entry.artist.clone(),
            title: entry.title.clone(),
            duration_ms: entry.duration_ms,
            uri,
          }
        });
      if let Some(target) = target {
        app.open_player_find(target);
      }
    }
    _ => {}
  }
}
