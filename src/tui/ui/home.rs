//! The startup screen: two panes, Playlists and Autoplay Mixes, over the full canvas, with a
//! playing line and one hint line under them.

use crate::core::app::{home_mix_rows, ActiveBlock, App, HomeMixRow, HomeNowPlaying, InputContext};
use crate::core::cross_playlists::CandidateSite;
use crate::core::format::millis_to_minutes;
use crate::tui::theme::{source_accent, ThemeExt};
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span, Text},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph},
  Frame,
};

/// At this width or more the two panes sit side by side; below it they stack.
pub const HOME_SIDE_BY_SIDE_MIN_WIDTH: u16 = 115;

/// Keys shown on the hint line.
const HINT: &str =
  "h/l pane  j/k move  Enter play  s shuffle  e engine  N new playlist  v preview  / search";

/// The Playlists pane's index in `app.view.home_cursor` and `app.view.home_pane`.
pub const PLAYLISTS_PANE: usize = 0;
/// The Autoplay Mixes pane's index.
pub const MIXES_PANE: usize = 1;

pub fn draw_home(f: &mut Frame<'_>, app: &App, area: Rect) {
  let [body, playing, hint] = area.layout(&Layout::vertical([
    Constraint::Min(0),
    Constraint::Length(1),
    Constraint::Length(1),
  ]));
  let [left, right]: [Rect; 2] = if area.width >= HOME_SIDE_BY_SIDE_MIN_WIDTH {
    body.layout(&Layout::horizontal([Constraint::Ratio(1, 2); 2]))
  } else {
    body.layout(&Layout::vertical([Constraint::Ratio(1, 2); 2]))
  };
  draw_playlists_pane(f, app, left);
  draw_mixes_pane(f, app, right);

  if let Some(now) = app.home_now_playing() {
    f.render_widget(
      Paragraph::new(playing_line(&now)).style(app.user_config.theme.base_style()),
      playing,
    );
  }
  let muted = Style::default().fg(app.user_config.theme.hint.into());
  let prompting = app.get_current_route().active_block == ActiveBlock::Input
    && app.view.input_context == InputContext::NewPlaylistName;
  if prompting {
    let name: String = app.view.input.iter().collect();
    f.render_widget(
      Paragraph::new(format!("New playlist name: {name}_")).style(muted),
      hint,
    );
  } else {
    f.render_widget(Paragraph::new(HINT).style(muted), hint);
  }
}

/// The Playing line: `Playing: [BC] Artist — Title (01:42/02:31)  [Mode: Zero]`, the source
/// tag coloured by its platform.
fn playing_line(now: &HomeNowPlaying) -> Line<'static> {
  let (tag, accent) = match now.site {
    Some(CandidateSite::YouTube) => ("[YT] ", source_accent::YOUTUBE_MUSIC),
    Some(CandidateSite::SoundCloud) => ("[SC] ", source_accent::SOUNDCLOUD),
    Some(CandidateSite::Bandcamp) => ("[BC] ", source_accent::BANDCAMP),
    None => ("", ratatui::style::Color::Reset),
  };
  let position = millis_to_minutes(now.progress_ms);
  let total = millis_to_minutes(u128::from(now.duration_ms));
  Line::from(vec![
    Span::raw("Playing: "),
    Span::styled(
      format!("{tag}{} — {} ({position}/{total})", now.artist, now.title),
      Style::default().fg(accent),
    ),
    Span::raw(format!("  [Mode: {}]", now.mode.label())),
  ])
}

/// The block of a pane: rounded when unfocused, thick when focused.
fn pane_block<'a>(app: &App, title: &'a str, focused: bool) -> Block<'a> {
  let style = if focused {
    Style::default().fg(app.user_config.theme.active.into())
  } else {
    Style::default().fg(app.user_config.theme.inactive.into())
  };
  Block::default()
    .title(Span::styled(title, style.add_modifier(Modifier::BOLD)))
    .borders(Borders::ALL)
    .border_type(if focused {
      BorderType::Thick
    } else {
      BorderType::Rounded
    })
    .border_style(style)
    .style(app.user_config.theme.base_style())
}

fn highlight_style(app: &App, focused: bool) -> Style {
  if focused {
    Style::default()
      .fg(app.user_config.theme.selected.into())
      .add_modifier(Modifier::REVERSED)
  } else {
    Style::default().add_modifier(Modifier::BOLD)
  }
}

fn pane_focused(app: &App, pane: usize) -> bool {
  app.view.home_pane == pane && app.get_current_route().active_block == ActiveBlock::Home
}

fn draw_playlists_pane(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = pane_focused(app, PLAYLISTS_PANE);
  let block = pane_block(app, " Playlists ", focused);
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let playlists = app.cross_playlists();
  if playlists.is_empty() {
    f.render_widget(
      Paragraph::new("No playlists yet. Press N to create one.")
        .style(muted)
        .block(block),
      area,
    );
    return;
  }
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
    .highlight_style(highlight_style(app, focused))
    .highlight_symbol(if focused { "> " } else { "  " });
  let mut state = ListState::default().with_selected(Some(selected));
  f.render_stateful_widget(list, area, &mut state);
}

/// The mix row's line (and, for a Total Mix, its dim subtitle). Total Mix rows stay monochrome;
/// platform mixes take their platform's colour.
fn mix_item(app: &App, row: &HomeMixRow) -> ListItem<'static> {
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  match row {
    HomeMixRow::Total { theme } => ListItem::new(Text::from(vec![
      Line::from(format!("▶ Total Mix · {theme} (1:1 YT ↔ SC)")),
      Line::from(Span::styled("  YTM + SC", muted)),
    ])),
    HomeMixRow::Platform(mix) => {
      let (tag, accent) = match mix.site {
        CandidateSite::YouTube => ("[YT]", source_accent::YOUTUBE_MUSIC),
        CandidateSite::SoundCloud => ("[SC]", source_accent::SOUNDCLOUD),
        CandidateSite::Bandcamp => ("[BC]", source_accent::BANDCAMP),
      };
      ListItem::new(Span::styled(
        format!("{tag} {} — {}", mix.name, mix.subtitle),
        Style::default().fg(accent),
      ))
    }
    HomeMixRow::Placeholder(text) => ListItem::new(Span::styled(text.clone(), muted)),
  }
}

/// The index into the drawn list of mix row `row`: the divider after the three Total Mixes
/// takes a line of its own when there are rows below it.
fn drawn_mix_index(row: usize, row_count: usize) -> usize {
  let totals = crate::core::app::TOTAL_MIX_THEMES.len();
  if row_count > totals && row >= totals {
    row + 1
  } else {
    row
  }
}

fn draw_mixes_pane(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = pane_focused(app, MIXES_PANE);
  let block = pane_block(app, " Autoplay Mixes ", focused);
  let rows = home_mix_rows(app.home_mixes());
  let width = usize::from(area.width.saturating_sub(4));
  let mut items: Vec<ListItem> = Vec::with_capacity(rows.len() + 1);
  for (index, row) in rows.iter().enumerate() {
    if index == crate::core::app::TOTAL_MIX_THEMES.len() {
      items.push(ListItem::new(Span::styled(
        "─".repeat(width),
        Style::default().fg(app.user_config.theme.inactive.into()),
      )));
    }
    items.push(mix_item(app, row));
  }
  let cursor = app.view.home_cursor[MIXES_PANE].min(rows.len().saturating_sub(1));
  let list = List::new(items)
    .block(block)
    .highlight_style(highlight_style(app, focused))
    .highlight_symbol(if focused { "> " } else { "  " });
  let mut state = ListState::default().with_selected(Some(drawn_mix_index(cursor, rows.len())));
  f.render_stateful_widget(list, area, &mut state);
}
