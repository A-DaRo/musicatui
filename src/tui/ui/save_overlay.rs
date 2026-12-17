//! The Save overlay: a box over the screen with the track, the typed name, and the Playlists
//! with their counts, the create row last when the name is new.

use crate::core::app::{App, SaveChoice};
use crate::tui::theme::ThemeExt;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph},
  Frame,
};

/// The box for an area: 60% of its width, up to 14 rows, centred.
fn centred_box(area: Rect) -> Rect {
  let width = (area.width * 3 / 5).max(30).min(area.width);
  let height = 14.min(area.height);
  Rect {
    x: area.x + (area.width - width) / 2,
    y: area.y + (area.height - height) / 2,
    width,
    height,
  }
}

pub fn draw_save_overlay(f: &mut Frame<'_>, app: &App) {
  let Some(overlay) = app.save_overlay() else {
    return;
  };
  let area = centred_box(f.area());
  f.render_widget(Clear, area);
  let style = Style::default().fg(app.user_config.theme.text.into());
  let block = Block::default()
    .title(Span::styled(
      " Save to playlist ",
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
  let entry = &overlay.entry;
  let dim = Style::default().fg(app.user_config.theme.inactive.into());
  f.render_widget(
    Paragraph::new(format!("{} — {}", entry.artist, entry.title)).style(style),
    track,
  );
  f.render_widget(
    Paragraph::new(format!("Playlist: {}_", overlay.filter)).style(style),
    input,
  );

  let choices = app.save_overlay_choices();
  let items: Vec<ListItem> = choices
    .iter()
    .map(|choice| match choice {
      SaveChoice::Existing { name, entries } => {
        let tracks = if *entries == 1 {
          "1 track".to_string()
        } else {
          format!("{entries} tracks")
        };
        ListItem::new(format!("{name}  {tracks}"))
      }
      SaveChoice::Create(name) => ListItem::new(format!("+ Create new playlist \"{name}\"")),
    })
    .collect();
  let highlight = Style::default().add_modifier(Modifier::REVERSED);
  let list_widget = List::new(items)
    .style(style)
    .highlight_style(highlight)
    .highlight_symbol("> ");
  let selected = (!choices.is_empty()).then_some(overlay.cursor.min(choices.len() - 1));
  let mut state = ListState::default().with_selected(selected);
  f.render_stateful_widget(list_widget, list, &mut state);

  f.render_widget(
    Paragraph::new(Line::from("Enter save  Esc close")).style(dim),
    hint,
  );
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::{entry_for_copy, App};
  use crate::core::cross_playlists::CrossPlaylistSummary;
  use crate::tui::ui::home::snapshot_tests::{assert_no_forbidden_words, screen_rows_with};

  #[test]
  fn the_overlay_names_the_track_and_offers_a_new_playlist_for_a_new_name() {
    let mut app = App::default();
    app.set_cross_playlists(vec![CrossPlaylistSummary {
      name: "Inbox".into(),
      entries: 2,
      copies: Default::default(),
      offline: false,
      offline_bytes: 0,
    }]);
    app.open_save_overlay(
      entry_for_copy("Kygo", "Firestone", Some(200_000), "youtube:dQw4w9WgXcQ").unwrap(),
    );
    for c in "Zed".chars() {
      app.save_overlay_type(c);
    }
    let rows = screen_rows_with(&app, 100, 30, |f, app, _area| draw_save_overlay(f, app));
    assert!(rows.iter().any(|row| row.contains("Save to playlist")));
    assert!(rows.iter().any(|row| row.contains("Kygo — Firestone")));
    assert!(rows
      .iter()
      .any(|row| row.contains("+ Create new playlist \"Zed\"")));
    assert_no_forbidden_words(&rows);
  }
}
