//! The Player view (key 4): the playing track, its cover, details and what comes next.

use crate::core::app::App;
use ratatui::{layout::Rect, Frame};

pub fn draw_player_view(f: &mut Frame<'_>, app: &App, area: Rect) {
  super::now_playing::draw_now_playing(f, app, area);
}
