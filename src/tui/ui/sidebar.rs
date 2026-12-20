//! The sidebar: the five views with their digit keys, the current one highlighted, and the
//! sign-in state of each source at the bottom. It is not a focus target: digits and clicks
//! switch the view. In a terminal narrower than `STRIP_BELOW_WIDTH` it shrinks to a strip of
//! digits, and the Queue row counts the user queue and the Player row shows what plays.

use crate::core::app::{App, View};
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use crate::tui::ui::playback_marks::PlaybackMarks;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, Paragraph},
  Frame,
};

/// Below this terminal width the sidebar is a strip of digits instead of the full list.
pub const STRIP_BELOW_WIDTH: u16 = 115;

/// The strip's width in columns, borders included.
pub const STRIP_WIDTH: u16 = 4;

/// Whether the sidebar is the strip. A terminal whose size is not known yet (width 0, before the
/// first frame) gets the full sidebar.
pub fn sidebar_is_strip(app: &App) -> bool {
  let width = app.view.size.width;
  width != 0 && width < STRIP_BELOW_WIDTH
}

/// The sidebar row of one view: its digit and name.
pub fn view_row(view: View) -> String {
  format!("{} {}", view.digit(), view.title())
}

/// The view whose row sits at terminal `row` in a sidebar drawn in `area`, one row per view
/// starting at the top inside the border.
pub fn view_at_row(area: Rect, row: u16) -> Option<View> {
  let first = area.y.checked_add(1)?;
  if row < first || row >= area.bottom().saturating_sub(1) {
    return None;
  }
  View::ALL.get(usize::from(row - first)).copied()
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

  let marks = PlaybackMarks::of(app);
  let current = app.current_view();
  let style_for = |view: View, text: String| {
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
  };

  if sidebar_is_strip(app) {
    let lines: Vec<Line> = View::ALL
      .iter()
      .map(|&view| {
        let mut text = view.digit().to_string();
        if view == View::Player {
          if let Some(glyph) = marks.strip_glyph() {
            text.push_str(&glyph);
          }
        }
        style_for(view, text)
      })
      .collect();
    f.render_widget(Paragraph::new(lines), inner);
    return;
  }

  let [views_area, sign_in_area] =
    Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
  let queued = app.play_queue().user_len();
  let lines: Vec<Line> = View::ALL
    .iter()
    .map(|&view| {
      let mut text = view_row(view);
      if view == View::Queue && queued > 0 {
        text.push_str(&format!(" ({queued})"));
      }
      if view == View::Player {
        if let Some(glyph) = marks.player_glyph() {
          text.push_str(&format!(" {glyph}"));
        }
      }
      style_for(view, text)
    })
    .collect();
  f.render_widget(Paragraph::new(lines), views_area);
  f.render_widget(Paragraph::new(sign_in_line(app)), sign_in_area);
}

/// `YT ● SC ● BC ● LB ●`: a dot in the source's colour when it is signed in, hollow when it is not.
fn sign_in_line(app: &App) -> Line<'static> {
  let signs = app.sign_ins();
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let mut spans = Vec::new();
  for (label, signed_in, accent) in [
    ("YT", signs.youtube, source_accent::YOUTUBE_MUSIC),
    ("SC", signs.soundcloud, source_accent::SOUNDCLOUD),
    ("BC", signs.bandcamp, source_accent::BANDCAMP),
    (
      "LB",
      app.listenbrainz.is_logged_in(),
      crate::core::theme::Color::Rgb(100, 210, 140),
    ),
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
  use crate::core::geometry::Viewport;
  use ratatui::{backend::TestBackend, Terminal};

  fn screen_text(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw_sidebar(f, app, f.area())).unwrap();
    terminal
      .backend()
      .buffer()
      .content()
      .iter()
      .map(|c| c.symbol())
      .collect()
  }

  #[test]
  fn the_sidebar_lists_the_five_views_with_their_digits() {
    let mut app = App::default();
    app.switch_view(View::Queue);
    let text = screen_text(&app, 20, 10);
    for row in [
      "1 Home",
      "2 Search",
      "3 Queue",
      "4 Player",
      "5 Playlists",
      "6 ListenBrainz",
    ] {
      assert!(text.contains(row), "{row} missing:\n{text}");
    }
  }

  #[test]
  fn the_queue_row_counts_the_user_queue_when_it_is_not_empty() {
    let mut app = App::default();
    app.view.size = Viewport {
      width: 140,
      height: 40,
    };
    assert!(!screen_text(&app, 20, 10).contains("3 Queue ("));
    app
      .play_queue_mut()
      .enqueue(crate::core::engine::QueueItem {
        site: crate::core::cross_playlists::CandidateSite::YouTube,
        uri: "youtube:one".into(),
        artist: "A".into(),
        title: "One".into(),
        duration_ms: Some(1_000),
        origin: crate::core::engine::Origin::Pick,
      });
    assert!(screen_text(&app, 20, 10).contains("3 Queue (1)"));
  }

  #[test]
  fn a_narrow_terminal_draws_the_four_column_digit_strip() {
    let mut app = App::default();
    app.view.size = Viewport {
      width: 90,
      height: 30,
    };
    let mut terminal = Terminal::new(TestBackend::new(4, 8)).unwrap();
    terminal
      .draw(|f| draw_sidebar(f, &app, Rect::new(0, 0, 4, 8)))
      .unwrap();
    let buffer = terminal.backend().buffer().clone();
    let row = |y: u16| -> String {
      (1..3)
        .map(|x| buffer[(x, y)].symbol().to_string())
        .collect()
    };
    assert_eq!(row(1), "1 ");
    assert_eq!(row(2), "2 ");
    assert_eq!(row(3), "3 ");
    assert_eq!(row(4), "4 ");
    assert_eq!(row(5), "5 ");
    assert_eq!(row(6), "6 ");
    assert!(!screen_text(&app, 4, 8).contains("Home"));
  }

  #[test]
  fn a_click_on_a_row_names_its_view_and_the_border_names_none() {
    let area = Rect::new(0, 0, 20, 8);
    assert_eq!(view_at_row(area, 0), None);
    assert_eq!(view_at_row(area, 1), Some(View::Home));
    assert_eq!(view_at_row(area, 3), Some(View::Queue));
    assert_eq!(view_at_row(area, 5), Some(View::Playlists));
    assert_eq!(view_at_row(area, 6), Some(View::ListenBrainz));
    assert_eq!(view_at_row(area, 7), None);
  }
}
