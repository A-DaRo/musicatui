//! The link overlay: a box over the screen with the result being linked, the typed filter, and
//! the rows it can link to (the waiting track, the playing track, the pair row, and the library).

use crate::core::app::App;
use crate::core::cross_playlists::CandidateSite;
use crate::core::pending_match::site_name;
use crate::tui::theme::ThemeExt;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph},
  Frame,
};

/// The box for an area: 70% of its width, up to 16 rows, centred.
fn centred_box(area: Rect) -> Rect {
  let width = (area.width * 7 / 10).max(30).min(area.width);
  let height = 16.min(area.height);
  Rect {
    x: area.x + (area.width - width) / 2,
    y: area.y + (area.height - height) / 2,
    width,
    height,
  }
}

pub fn draw_link_overlay(f: &mut Frame<'_>, app: &App) {
  let Some(overlay) = app.link_overlay() else {
    return;
  };
  let site = overlay
    .result
    .uri
    .as_deref()
    .and_then(crate::core::cross_playlists::candidate_site_for_uri)
    .unwrap_or(CandidateSite::YouTube);
  let area = centred_box(f.area());
  f.render_widget(Clear, area);
  let style = Style::default().fg(app.user_config.theme.text.into());
  let block = Block::default()
    .title(Span::styled(
      format!(" Link this {} copy to… ", site_name(site)),
      style.add_modifier(Modifier::BOLD),
    ))
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(style)
    .style(app.user_config.theme.base_style());
  let inner = block.inner(area);
  f.render_widget(block, area);

  let [track, input, list, hint] = inner.layout(&Layout::vertical([
    Constraint::Length(1),
    Constraint::Length(1),
    Constraint::Min(0),
    Constraint::Length(1),
  ]));
  let dim = Style::default().fg(app.user_config.theme.inactive.into());
  let artists = overlay.result.artists.join(", ");
  f.render_widget(
    Paragraph::new(format!("{} — {}", overlay.result.name, artists)).style(style),
    track,
  );
  f.render_widget(
    Paragraph::new(format!("Find: {}_", overlay.filter)).style(style),
    input,
  );

  let rows = app.link_overlay_rows();
  let items: Vec<ListItem> = rows
    .iter()
    .map(|row| ListItem::new(row.label.clone()))
    .collect();
  let highlight = Style::default().add_modifier(Modifier::REVERSED);
  let list_widget = List::new(items)
    .style(style)
    .highlight_style(highlight)
    .highlight_symbol("> ");
  let selected = (!rows.is_empty()).then_some(overlay.cursor.min(rows.len() - 1));
  let mut state = ListState::default().with_selected(selected);
  f.render_stateful_widget(list_widget, list, &mut state);

  f.render_widget(
    Paragraph::new(Line::from("Enter link  Esc close")).style(dim),
    hint,
  );
}
