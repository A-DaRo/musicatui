//! The play queue screen (key 3), live mode: the header with mode and engine, the line for the
//! track playing, the user queue, the algo continuation below a divider, and one hint line.

use crate::core::app::{ActiveBlock, App};
use crate::core::cross_playlists::CandidateSite;
use crate::core::engine::{Origin, Preview, QueueItem};
use crate::core::format::millis_to_minutes;
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{List, ListItem, ListState, Paragraph},
  Frame,
};

/// Keys shown on the hint line.
pub const HINT: &str = "[a] Mode  [e] Engine  [c] Reroll  [d] Drop  [J/K] Move  [P] Save  [1] Home";

/// The tag and accent of a source, as the queue shows it.
pub fn site_badge(site: CandidateSite) -> (&'static str, Color) {
  match site {
    CandidateSite::YouTube => ("[YT] ", source_accent::YOUTUBE_MUSIC.into()),
    CandidateSite::SoundCloud => ("[SC] ", source_accent::SOUNDCLOUD.into()),
    CandidateSite::Bandcamp => ("[BC] ", source_accent::BANDCAMP.into()),
  }
}

/// The header: `Queue · Mode: [Partial] · Engine: [1:1 YT ↔ SC]`.
pub fn header_text(mode: &str, engine: &str) -> String {
  format!("Queue · Mode: [{mode}] · Engine: [{engine}]")
}

/// The line a user row shows: `[SC] 1. Artist — Title  mm:ss`.
fn user_row_text(position: usize, item: &QueueItem) -> String {
  let (tag, _) = site_badge(item.site);
  format!(
    "{tag}{position}. {} — {}  {}",
    item.artist,
    item.title,
    duration_text(item.duration_ms)
  )
}

/// The line an algo row shows, with the recommender it came from: `… (← SC Related)`.
fn algo_row_text(item: &QueueItem) -> String {
  let (tag, _) = site_badge(item.site);
  let hint = match &item.origin {
    Origin::Recommended { hint, .. } => format!("  (← {hint})"),
    _ => String::new(),
  };
  format!(
    "{tag}{} — {}  {}{hint}",
    item.artist,
    item.title,
    duration_text(item.duration_ms)
  )
}

fn duration_text(duration_ms: Option<u64>) -> String {
  duration_ms
    .map(|ms| millis_to_minutes(u128::from(ms)))
    .unwrap_or_else(|| "--:--".to_string())
}

/// The divider between the user queue and the continuation.
pub fn divider_text(engine: &str, seed: usize) -> String {
  format!("──── Algo Continuation [{engine} · seeded from #{seed}] ────")
}

/// The hint line of a preview.
pub const PREVIEW_HINT: &str = "[Enter] Play  [c] Reroll  [d] Drop  [e] Engine  [Esc] Discard";

pub fn draw_play_queue(f: &mut Frame<'_>, app: &App, area: Rect) {
  if let Some(preview) = app.preview() {
    draw_preview(f, app, area, preview);
    return;
  }
  let [header, now, body, hint] = area.layout(&Layout::vertical([
    Constraint::Length(1),
    Constraint::Length(1),
    Constraint::Min(0),
    Constraint::Length(1),
  ]));
  let queue = app.play_queue();
  let muted = Style::default().fg(app.user_config.theme.hint.into());
  let base = app.user_config.theme.base_style();

  f.render_widget(
    Paragraph::new(header_text(queue.mode().label(), queue.engine().label()))
      .style(base.add_modifier(Modifier::BOLD)),
    header,
  );

  let now_line = match queue.now_playing() {
    Some(item) => {
      let (tag, accent) = site_badge(item.site);
      let position = millis_to_minutes(u128::from(app.playback_position_ms().unwrap_or(0)));
      let mut spans = vec![
        Span::raw("NOW PLAYING ▶ "),
        Span::styled(
          format!("{tag}{} — {}", item.artist, item.title),
          Style::default().fg(accent),
        ),
        Span::raw(format!(
          "  {position} / {}",
          duration_text(item.duration_ms)
        )),
      ];
      if let Origin::Playlist(name) = &item.origin {
        spans.push(Span::raw(format!("  [Playlist: {name}]")));
      }
      Line::from(spans)
    }
    None => Line::from(Span::styled("NOTHING PLAYING", muted)),
  };
  f.render_widget(Paragraph::new(now_line).style(base), now);

  draw_rows(f, app, body);

  f.render_widget(Paragraph::new(HINT).style(muted), hint);
}

/// The user queue and the continuation as one list. The cursor is mapped onto the list's lines,
/// which include the two headings and the divider.
fn draw_rows(f: &mut Frame<'_>, app: &App, area: Rect) {
  let queue = app.play_queue();
  let muted = Style::default().fg(app.user_config.theme.hint.into());
  let user_len = queue.user_len();
  let algo_len = queue.algo_len();

  if user_len == 0 && algo_len == 0 {
    f.render_widget(
      Paragraph::new("Nothing queued. Start a playlist or a mix from Home (key 1).").style(muted),
      area,
    );
    return;
  }

  let mut items: Vec<ListItem> = Vec::new();
  items.push(ListItem::new(Line::from(Span::styled(
    format!("USER QUEUE ({user_len})"),
    Style::default().add_modifier(Modifier::BOLD),
  ))));
  if user_len == 0 {
    items.push(ListItem::new(Span::styled("  nothing picked yet", muted)));
  }
  for (index, item) in queue.user_queue().enumerate() {
    items.push(
      ListItem::new(user_row_text(index + 1, item))
        .style(Style::default().add_modifier(Modifier::BOLD)),
    );
  }
  let algo_top = items.len() + 1;
  if algo_len > 0 {
    items.push(ListItem::new(Span::styled(
      divider_text(queue.engine().label(), user_len.max(1)),
      muted,
    )));
    for item in queue.algo_buffer() {
      items.push(ListItem::new(algo_row_text(item)).style(muted.add_modifier(Modifier::DIM)));
    }
  }

  // Map the cursor row onto its list line: user rows follow the heading, algo rows follow the
  // divider (which is placed after the user block, or after its one placeholder line).
  let cursor = app.play_queue_cursor();
  let selected = if cursor < user_len {
    1 + cursor
  } else {
    algo_top + (cursor - user_len)
  };
  let focused = app.get_current_route().active_block == ActiveBlock::PlayQueue;
  let highlight = if focused {
    Style::default()
      .fg(app.user_config.theme.selected.into())
      .add_modifier(Modifier::REVERSED)
  } else {
    Style::default()
  };
  let list = List::new(items)
    .style(app.user_config.theme.base_style())
    .highlight_style(highlight)
    .highlight_symbol(if focused { "> " } else { "  " });
  let mut state = ListState::default().with_selected(Some(selected));
  f.render_stateful_widget(list, area, &mut state);
}

/// The preview: the title says the current audio keeps playing, the origin line says where the
/// tracks come from, and the rows are the opening the mix or playlist would play.
fn draw_preview(f: &mut Frame<'_>, app: &App, area: Rect, preview: &Preview) {
  let [title, origin, body, hint] = area.layout(&Layout::vertical([
    Constraint::Length(1),
    Constraint::Length(1),
    Constraint::Min(0),
    Constraint::Length(1),
  ]));
  let muted = Style::default().fg(app.user_config.theme.hint.into());
  f.render_widget(
    Paragraph::new(format!(
      "PREVIEW: {} [Current audio keeps playing]",
      preview.title
    ))
    .style(
      app
        .user_config
        .theme
        .base_style()
        .add_modifier(Modifier::BOLD),
    ),
    title,
  );
  f.render_widget(Paragraph::new(preview.origin.as_str()).style(muted), origin);

  if preview.items().is_empty() {
    f.render_widget(
      Paragraph::new("Every track is dropped. Esc discards the preview.").style(muted),
      body,
    );
  } else {
    let items: Vec<ListItem> = preview
      .items()
      .iter()
      .enumerate()
      .map(|(index, item)| ListItem::new(user_row_text(index + 1, item)))
      .collect();
    let focused = app.get_current_route().active_block == ActiveBlock::PlayQueue;
    let highlight = Style::default()
      .fg(app.user_config.theme.selected.into())
      .add_modifier(Modifier::REVERSED);
    let list = List::new(items)
      .style(app.user_config.theme.base_style())
      .highlight_style(if focused { highlight } else { Style::default() })
      .highlight_symbol(if focused { "> " } else { "  " });
    let mut state = ListState::default().with_selected(Some(app.preview_cursor()));
    f.render_stateful_widget(list, body, &mut state);
  }
  f.render_widget(Paragraph::new(PREVIEW_HINT).style(muted), hint);
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_divider_names_the_engine_and_the_seed_position() {
    assert_eq!(
      divider_text("1:1 YT ↔ SC", 2),
      "──── Algo Continuation [1:1 YT ↔ SC · seeded from #2] ────"
    );
  }

  #[test]
  fn the_header_shows_mode_and_engine() {
    assert_eq!(
      header_text("Partial", "1:1 YT ↔ SC"),
      "Queue · Mode: [Partial] · Engine: [1:1 YT ↔ SC]"
    );
  }
}
