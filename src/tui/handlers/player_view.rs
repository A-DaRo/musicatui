//! The Player view (key 4): the playing track. The playback keys are global; this view adds the
//! track actions.

use crate::core::app::App;
use crate::tui::event::Key;

pub fn handler(key: Key, app: &mut App) {
  if key == Key::Char('P') {
    app.open_save_overlay_for_now_playing();
  }
}
