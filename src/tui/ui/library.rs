use crate::core::app::App;
use ratatui::{layout::Rect, Frame};

/// The sidebar: the views list (see `sidebar`).
pub fn draw_user_block(f: &mut Frame<'_>, app: &App, layout_chunk: Rect) {
  super::sidebar::draw_sidebar(f, app, layout_chunk);
}
