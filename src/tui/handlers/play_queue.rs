use super::common_key_events;
use crate::core::app::App;
use crate::tui::event::Key;

/// The keys the play queue screen takes before the global bindings: its letters (`a`, `c`,
/// `d`, `e`, `J`, `K`, `P`) are local to it, and Enter commits a preview.
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char('a' | 'c' | 'd' | 'e' | 'J' | 'K' | 'P') | Key::Enter
  )
}

pub fn handler(key: Key, app: &mut App) {
  if app.preview().is_some() {
    preview_handler(key, app);
    return;
  }
  let rows = app.play_queue_row_count();
  let cursor = app.play_queue_cursor();
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if rows > 0 {
        app.view.play_queue_cursor = (cursor + 1).min(rows - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.play_queue_cursor = cursor.saturating_sub(1);
    }
    Key::Char('a') => app.play_queue_cycle_mode(),
    Key::Char('e') => app.play_queue_cycle_engine(),
    Key::Char('c') => app.play_queue_reroll(),
    Key::Char('d') if rows > 0 => app.play_queue_drop(cursor),
    Key::Char('J') => app.play_queue_move(cursor, false),
    Key::Char('K') => app.play_queue_move(cursor, true),
    Key::Char('P') if rows > 0 => app.open_save_overlay_for_play_queue_row(cursor),
    _ => {}
  }
}

/// The keys of a preview on the play queue screen. The play queue is not touched until Enter.
fn preview_handler(key: Key, app: &mut App) {
  let rows = app.preview().map_or(0, |preview| preview.items().len());
  let cursor = app.preview_cursor();
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if rows > 0 {
        app.view.play_queue_cursor = (cursor + 1).min(rows - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.play_queue_cursor = cursor.saturating_sub(1);
    }
    Key::Enter => app.commit_preview(),
    Key::Char('c') => app.preview_refetch(),
    Key::Char('e') => app.preview_cycle_engine(),
    Key::Char('d') if rows > 0 => app.preview_drop(cursor),
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_screen_keys_are_captured_before_the_globals() {
    assert!(captures_key_before_globals(Key::Char('d')));
    assert!(captures_key_before_globals(Key::Enter));
    assert!(!captures_key_before_globals(Key::Char('j')));
  }
}
