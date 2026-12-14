//! The Playlist Detail screen: one row per entry, with a chip for each platform that holds a
//! copy of the entry (coloured) or none (a dim `[──]`).

use crate::core::app::App;
use crate::core::cross_playlists::{CandidateSite, CrossEntry};
use crate::core::format::millis_to_minutes;
use crate::tui::theme::{source_accent, ThemeExt};
use ratatui::{
  layout::Rect,
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph},
  Frame,
};

/// The copy chips of an entry, in display order.
const CHIPS: [(CandidateSite, &str); 3] = [
  (CandidateSite::Bandcamp, "[BC]"),
  (CandidateSite::SoundCloud, "[SC]"),
  (CandidateSite::YouTube, "[YT]"),
];

fn accent(site: CandidateSite) -> Color {
  match site {
    CandidateSite::Bandcamp => source_accent::BANDCAMP,
    CandidateSite::SoundCloud => source_accent::SOUNDCLOUD,
    CandidateSite::YouTube => source_accent::YOUTUBE_MUSIC,
  }
}

/// One entry's line: `n. Artist — Title  mm:ss  [BC] [SC] [YT]`.
fn entry_line(app: &App, index: usize, entry: &CrossEntry, pending: bool) -> Line<'static> {
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let mut spans = vec![Span::raw(format!(
    "{:>3}. {} — {}  {}  ",
    index + 1,
    entry.artist,
    entry.title,
    millis_to_minutes(u128::from(entry.duration_ms.unwrap_or(0)))
  ))];
  for (position, (site, label)) in CHIPS.iter().enumerate() {
    if position > 0 {
      spans.push(Span::raw(" "));
    }
    if entry.candidates.get(*site).is_some() {
      spans.push(Span::styled(*label, Style::default().fg(accent(*site))));
    } else {
      spans.push(Span::styled("[──]", muted));
    }
  }
  if pending {
    spans.push(Span::styled("  ⟳", muted));
  }
  Line::from(spans)
}

pub fn draw_playlist_detail(f: &mut Frame<'_>, app: &App, area: Rect) {
  let Some(detail) = app.playlist_detail() else {
    return;
  };
  let style = Style::default().fg(app.user_config.theme.active.into());
  let block = Block::default()
    .title(Span::styled(
      format!(" {} ", detail.name),
      style.add_modifier(Modifier::BOLD),
    ))
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(style)
    .style(app.user_config.theme.base_style());
  if detail.entries.is_empty() {
    let muted = Style::default().fg(app.user_config.theme.inactive.into());
    f.render_widget(
      Paragraph::new("This playlist has no tracks yet.")
        .style(muted)
        .block(block),
      area,
    );
    return;
  }
  let items: Vec<ListItem> = detail
    .entries
    .iter()
    .enumerate()
    .map(|(index, entry)| {
      let pending = app.copy_lookup_pending(&detail.name, &entry.artist, &entry.title);
      ListItem::new(entry_line(app, index, entry, pending))
    })
    .collect();
  let selected = app
    .view
    .detail_cursor
    .min(detail.entries.len().saturating_sub(1));
  let list = List::new(items)
    .block(block)
    .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
    .highlight_symbol("> ");
  let mut state = ListState::default().with_selected(Some(selected));
  f.render_stateful_widget(list, area, &mut state);
}
