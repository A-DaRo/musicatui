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
