use crate::core::app::App;
use crate::tui::event::Key;

/// Keys while the link overlay is open: the overlay is modal, so every key goes here. Typing
/// filters the rows; `j` and `k` move the highlight only while the filter is empty.
pub fn handler(key: Key, app: &mut App) {
  match key {
    Key::Esc => app.close_link_overlay(),
    Key::Enter => app.confirm_link_overlay(),
    Key::Backspace => app.link_overlay_backspace(),
    Key::Down | Key::Ctrl('n') => app.link_overlay_move(1),
    Key::Up | Key::Ctrl('p') => app.link_overlay_move(-1),
    Key::Char('j') if app.link_overlay_filter_is_empty() => app.link_overlay_move(1),
    Key::Char('k') if app.link_overlay_filter_is_empty() => app.link_overlay_move(-1),
    Key::Char(c) => app.link_overlay_type(c),
    _ => {}
  }
}
