//! The Playlists view (key 5): every Playlist with its track count, and the keys under it.

use crate::core::app::App;
use crate::tui::theme::ThemeExt;
use crate::tui::ui::home::PLAYLISTS_PANE;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::Span,
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph},
  Frame,
};

/// The hint line under the list.
pub const PLAYLISTS_VIEW_HINTS: &str = "[Enter] Play  [s] Shuffle  [i] Open  [D] Delete  [1] Home";

pub fn draw_playlists_view(f: &mut Frame<'_>, app: &App, area: Rect) {
  let [list_area, hint_area] =
    Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(area);
  let active = Style::default().fg(app.user_config.theme.active.into());
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let block = Block::default()
    .title(Span::styled(
      " Playlists ",
      active.add_modifier(Modifier::BOLD),
    ))
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(active)
    .style(app.user_config.theme.base_style());
  let playlists = app.cross_playlists();
  if playlists.is_empty() {
    f.render_widget(
      Paragraph::new("No playlists yet. Save a track with P to start one.")
        .style(muted)
        .block(block),
      list_area,
    );
  } else {
    let items: Vec<ListItem> = playlists
      .iter()
      .map(|list| {
        let tracks = if list.entries == 1 {
          "1 track".to_string()
        } else {
          format!("{} tracks", list.entries)
        };
        ListItem::new(format!("{}  {}", list.name, tracks))
      })
      .collect();
    let selected = app.view.home_cursor[PLAYLISTS_PANE].min(playlists.len() - 1);
    let list = List::new(items)
      .block(block)
      .highlight_style(
        Style::default()
          .fg(app.user_config.theme.selected.into())
          .add_modifier(Modifier::REVERSED),
      )
      .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(selected));
    f.render_stateful_widget(list, list_area, &mut state);
  }
  f.render_widget(Paragraph::new(PLAYLISTS_VIEW_HINTS).style(muted), hint_area);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::View;
  use crate::core::geometry::Viewport;
  use ratatui::{backend::TestBackend, Terminal};

  #[test]
  fn an_empty_view_says_how_to_start_a_playlist() {
    let mut app = App::default();
    app.view.size = Viewport {
      width: 90,
      height: 30,
    };
    app.switch_view(View::Playlists);
    let mut terminal = Terminal::new(TestBackend::new(90, 30)).unwrap();
    terminal
      .draw(|f| draw_playlists_view(f, &app, f.area()))
      .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content().iter().map(|c| c.symbol()).collect();
    assert!(text.contains("No playlists yet"), "{text}");
    assert!(text.contains("[Enter] Play"), "{text}");
  }
}
