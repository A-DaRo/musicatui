//! The sidebar: the five views with their digit keys, the current one highlighted, and the
//! sign-in state of each source at the bottom. It is not a focus target: digits and clicks
//! switch the view.

use crate::core::app::{App, View};
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, Paragraph},
  Frame,
};

/// The sidebar row of one view: its digit and name.
pub fn view_row(view: View) -> String {
  format!("{} {}", view.digit(), view.title())
}

pub fn draw_sidebar(f: &mut Frame<'_>, app: &App, area: Rect) {
  let theme = &app.user_config.theme;
  let muted = Style::default().fg(theme.inactive.into());
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(muted)
    .style(theme.base_style());
  let inner = block.inner(area);
  f.render_widget(block, area);

  let [views_area, sign_in_area] =
    Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
  let current = app.current_view();
  let lines: Vec<Line> = View::ALL
    .iter()
    .map(|&view| {
      let text = view_row(view);
      if view == current {
        Line::from(Span::styled(
          text,
          Style::default()
            .fg(theme.selected.into())
            .add_modifier(Modifier::REVERSED | Modifier::BOLD),
        ))
      } else {
        Line::from(Span::raw(text))
      }
    })
    .collect();
  f.render_widget(Paragraph::new(lines), views_area);
  f.render_widget(Paragraph::new(sign_in_line(app)), sign_in_area);
}

/// `YT ● SC ● BC ●`: a dot in the source's colour when it is signed in, hollow when it is not.
fn sign_in_line(app: &App) -> Line<'static> {
  let signs = app.sign_ins();
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let mut spans = Vec::new();
  for (label, signed_in, accent) in [
    ("YT", signs.youtube, source_accent::YOUTUBE_MUSIC),
    ("SC", signs.soundcloud, source_accent::SOUNDCLOUD),
    ("BC", signs.bandcamp, source_accent::BANDCAMP),
  ] {
    if !spans.is_empty() {
      spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(format!("{label} "), muted));
    if signed_in {
      spans.push(Span::styled("●", Style::default().fg(accent.into())));
    } else {
      spans.push(Span::styled("○", muted));
    }
  }
  Line::from(spans)
}

#[cfg(test)]
mod tests {
  use super::*;
  use ratatui::{backend::TestBackend, Terminal};

  #[test]
  fn the_sidebar_lists_the_five_views_with_their_digits() {
    let mut app = App::default();
    app.switch_view(View::Queue);
    let mut terminal = Terminal::new(TestBackend::new(20, 10)).unwrap();
    terminal.draw(|f| draw_sidebar(f, &app, f.area())).unwrap();
    let text: String = terminal
      .backend()
      .buffer()
      .content()
      .iter()
      .map(|c| c.symbol())
      .collect();
    for row in ["1 Home", "2 Search", "3 Queue", "4 Player", "5 Playlists"] {
      assert!(text.contains(row), "{row} missing:\n{text}");
    }
  }
}
