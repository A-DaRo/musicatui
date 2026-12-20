//! The play queue screen (key 3), live mode: the header with mode, engine and repeat, the track
//! playing (NOW), the user's picks (YOUR QUEUE), the suggestions below a dimmed divider, and one
//! hint line. In preview mode the same screen shows a mix's or playlist's opening.

use crate::core::app::{ActiveBlock, App, ClickTarget, InputContext};
use crate::core::cross_playlists::CandidateSite;
use crate::core::engine::{AlgoMode, Origin, Preview, QueueItem};
use crate::core::format::millis_to_minutes;
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use crate::tui::ui::click_regions;
use crate::tui::ui::playback_marks::PlaybackMarks;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{List, ListItem, ListState, Paragraph},
  Frame,
};

/// Keys shown on the hint line.
pub const HINT: &str = "[Enter] Play  [J/K] Move  [d] Drop  [+] Promote  [C] Clear  [S] Save  [w] Playlist  [c] Reroll  [a] Mode  [e] Engine  [R] Repeat";

/// The prompt that asks for the name of the playlist the picks are saved to.
pub const SAVE_PROMPT: &str = "Save queue as: ";

/// The tag and accent of a source, as the queue shows it.
pub fn site_badge(site: CandidateSite) -> (&'static str, Color) {
  match site {
    CandidateSite::YouTube => ("[YT] ", source_accent::YOUTUBE_MUSIC.into()),
    CandidateSite::SoundCloud => ("[SC] ", source_accent::SOUNDCLOUD.into()),
    CandidateSite::Bandcamp => ("[BC] ", source_accent::BANDCAMP.into()),
  }
}

/// The header: `Queue · Mode [Partial] · Engine [1:1 YT↔SC] · Repeat [off]`.
pub fn header_text(mode: &str, engine: &str, repeat: &str) -> String {
  format!("Queue · Mode [{mode}] · Engine [{engine}] · Repeat [{repeat}]")
}

/// The line a user row shows: `[SC] 1. Artist — Title  mm:ss`.
fn user_row_text(position: usize, item: &QueueItem, mark: &str) -> String {
  let (tag, _) = site_badge(item.site);
  format!(
    "{mark}{tag}{position}. {} — {}  {}",
    item.artist,
    item.title,
    duration_text(item.duration_ms)
  )
}

/// The line a suggestion shows, with the recommender it came from: `… (← SC Related)`.
fn algo_row_text(item: &QueueItem, mark: &str) -> String {
  let (tag, _) = site_badge(item.site);
  let hint = match &item.origin {
    Origin::Recommended { hint, .. } => format!("  (← {hint})"),
    _ => String::new(),
  };
  format!(
    "{mark}{tag}{} — {}  {}{hint}",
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

/// The divider between the user queue and the suggestions.
pub fn divider_text(engine: &str, seed: usize) -> String {
  format!("──── Suggestions [{engine} · seeded from #{seed}] ────")
}

/// The hint line of a preview.
pub const PREVIEW_HINT: &str = "[Enter] Play  [c] Reroll  [d] Drop  [e] Engine  [Esc] Discard";

pub fn draw_play_queue(f: &mut Frame<'_>, app: &App, area: Rect) {
  if let Some(preview) = app.preview() {
    draw_preview(f, app, area, preview);
    return;
  }
  let [header, body, hint] = area.layout(&Layout::vertical([
    Constraint::Length(1),
    Constraint::Min(0),
    Constraint::Length(1),
  ]));
  let queue = app.play_queue();
  let muted = Style::default().fg(app.user_config.theme.hint.into());
  let base = app.user_config.theme.base_style();

  f.render_widget(
    Paragraph::new(header_text(
      queue.mode().label(),
      queue.engine().label(),
      queue.repeat().label(),
    ))
    .style(base.add_modifier(Modifier::BOLD)),
    header,
  );

  draw_rows(f, app, body);

  let saving = app.get_current_route().active_block == ActiveBlock::Input
    && app.view.input_context == InputContext::SaveQueueName;
  if saving {
    let name: String = app.view.input.iter().collect();
    f.render_widget(
      Paragraph::new(format!("{SAVE_PROMPT}{name}")).style(base),
      hint,
    );
  } else {
    f.render_widget(Paragraph::new(HINT).style(muted), hint);
  }
}

/// NOW, YOUR QUEUE and the suggestions as one list. The cursor is mapped onto the list's lines,
/// which include the headings and the divider.
fn draw_rows(f: &mut Frame<'_>, app: &App, area: Rect) {
  let marks = PlaybackMarks::of(app);
  let queue = app.play_queue();
  let muted = Style::default().fg(app.user_config.theme.hint.into());
  let heading = Style::default().add_modifier(Modifier::BOLD);
  let user_len = queue.user_len();
  let algo_len = queue.algo_len();

  if user_len == 0 && algo_len == 0 && queue.now_playing().is_none() {
    f.render_widget(
      Paragraph::new("Nothing queued. Start a playlist or a mix from Home (key 1).").style(muted),
      area,
    );
    return;
  }

  let mut items: Vec<ListItem> = Vec::new();
  items.push(ListItem::new(Span::styled("NOW", heading)));
  match queue.now_playing() {
    Some(item) => {
      let (tag, accent) = site_badge(item.site);
      let position = millis_to_minutes(app.playback_position_ms().unwrap_or(0));
      let mut spans = vec![
        Span::raw(marks.row_prefix(Some(&item.uri))),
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
      items.push(ListItem::new(Line::from(spans)));
    }
    None => items.push(ListItem::new(Span::styled("  Nothing playing", muted))),
  }

  items.push(ListItem::new(Span::styled(
    format!("YOUR QUEUE ({user_len})"),
    heading,
  )));
  if user_len == 0 {
    items.push(ListItem::new(Span::styled("  nothing picked yet", muted)));
  }
  let partial = queue.mode() == AlgoMode::Partial;
  for (index, item) in queue.user_queue().enumerate() {
    let mut spans = vec![Span::styled(
      user_row_text(index + 1, item, &marks.row_prefix(Some(&item.uri))),
      Style::default().add_modifier(Modifier::BOLD),
    )];
    // In partial mode a suggestion based on this track plays right after it.
    if partial {
      if let Some(next) = queue.suggestion_after(&item.uri) {
        spans.push(Span::styled(
          format!("  ↳ {} — {}", next.artist, next.title),
          muted.add_modifier(Modifier::DIM),
        ));
      }
    }
    items.push(ListItem::new(Line::from(spans)));
  }
  let algo_top = items.len() + 1;
  if algo_len > 0 {
    items.push(ListItem::new(Span::styled(
      divider_text(queue.engine().label(), user_len.max(1)),
      muted,
    )));
    for item in queue.algo_buffer() {
      let mark = marks.row_prefix(Some(&item.uri));
      items
        .push(ListItem::new(algo_row_text(item, &mark)).style(muted.add_modifier(Modifier::DIM)));
    }
  }

  // Per line: the cursor row it is, or `None` for a heading, a placeholder or the divider.
  let mut targets: Vec<Option<ClickTarget>> = vec![None; items.len()];
  for index in 0..user_len {
    targets[3 + index] = Some(ClickTarget::QueueRow(index));
  }
  for index in 0..algo_len {
    if let Some(slot) = targets.get_mut(algo_top + index) {
      *slot = Some(ClickTarget::QueueRow(user_len + index));
    }
  }

  // Map the cursor row onto its list line: user rows follow their heading, suggestions follow
  // the divider.
  let cursor = app.play_queue_cursor();
  // The user rows start after NOW (two lines) and the YOUR QUEUE heading.
  let selected = if cursor < user_len {
    3 + cursor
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
  click_regions::record_list_rows(app, area, state.offset(), &targets);
}

/// The preview: the title says the current audio keeps playing, the origin line says where the
/// tracks come from, and the rows are the opening the mix or playlist would play.
fn draw_preview(f: &mut Frame<'_>, app: &App, area: Rect, preview: &Preview) {
  let marks = PlaybackMarks::of(app);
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
      .map(|(index, item)| {
        ListItem::new(user_row_text(
          index + 1,
          item,
          &marks.row_prefix(Some(&item.uri)),
        ))
      })
      .collect();
    let targets: Vec<Option<ClickTarget>> = (0..items.len())
      .map(|index| Some(ClickTarget::QueueRow(index)))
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
    click_regions::record_list_rows(app, body, state.offset(), &targets);
  }
  f.render_widget(Paragraph::new(PREVIEW_HINT).style(muted), hint);
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_divider_names_the_engine_and_the_seed_position() {
    assert_eq!(
      divider_text("1:1 YT↔SC", 2),
      "──── Suggestions [1:1 YT↔SC · seeded from #2] ────"
    );
  }

  #[test]
  fn the_header_shows_mode_engine_and_repeat() {
    assert_eq!(
      header_text("Partial", "1:1 YT↔SC", "off"),
      "Queue · Mode [Partial] · Engine [1:1 YT↔SC] · Repeat [off]"
    );
  }

  use crate::core::app::App;
  use crate::core::cross_playlists::CandidateSite;
  use crate::core::engine::{AlgoMode, Engine, Origin, QueueItem};
  use crate::core::mix::MixCandidate;
  use ratatui::{backend::TestBackend, Terminal};

  fn item(site: CandidateSite, artist: &str, title: &str) -> QueueItem {
    QueueItem {
      site,
      uri: format!("youtube:{title}"),
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(102_000),
      origin: Origin::Pick,
    }
  }

  fn candidate(artist: &str, title: &str) -> MixCandidate {
    MixCandidate {
      uri: format!("youtube:{title}"),
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(151_000),
    }
  }

  /// The rendered screen as text, one line per row, at `width` by `height`.
  fn screen(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
      .draw(|f| draw_play_queue(f, app, f.area()))
      .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
      .map(|y| {
        (0..width)
          .filter_map(|x| buffer.cell((x, y)))
          .map(|cell| cell.symbol())
          .collect::<String>()
          .trim_end()
          .to_string()
      })
      .collect()
  }

  /// A partial-mode queue: one pick queued, two suggestions buffered, one more pick queued.
  fn queue_with_picks_and_suggestions() -> App {
    let mut app = App::default();
    app.play_queue_mut().set_mode(AlgoMode::Partial);
    app
      .play_queue_mut()
      .enqueue(item(CandidateSite::Bandcamp, "Nina", "Blue"));
    let request = app.play_queue_mut().refill_request().unwrap();
    app.play_queue_mut().accept_refill(
      request.generation,
      vec![
        (
          CandidateSite::YouTube,
          "YTM Up Next".into(),
          vec![candidate("Ola", "Dusk")],
        ),
        (
          CandidateSite::SoundCloud,
          "SC Related".into(),
          vec![candidate("Pim", "Tide")],
        ),
      ],
    );
    app
      .play_queue_mut()
      .enqueue(item(CandidateSite::SoundCloud, "Kai", "Low"));
    app
  }

  #[test]
  fn the_live_screen_lists_now_the_picks_and_the_suggestions_at_140_by_40() {
    let app = queue_with_picks_and_suggestions();
    let lines = screen(&app, 140, 40);
    let text = lines.join("\n");
    assert!(
      lines[0].contains("Queue · Mode [Partial] · Engine [1:1 YT↔SC] · Repeat [off]"),
      "{text}"
    );
    assert!(lines[1].contains("NOW"), "{text}");
    assert!(text.contains("Nothing playing"), "{text}");
    assert!(text.contains("YOUR QUEUE (2)"), "{text}");
    assert!(text.contains("[BC] 1. Nina — Blue  1:42"), "{text}");
    assert!(text.contains("[SC] 2. Kai — Low  1:42"), "{text}");
    assert!(
      text.contains("──── Suggestions [1:1 YT↔SC · seeded from #2] ────"),
      "{text}"
    );
    assert!(
      text.contains("[SC] Pim — Tide  2:31  (← SC Related)"),
      "{text}"
    );
    assert!(text.contains(HINT), "{text}");
  }

  #[test]
  fn the_live_screen_fits_at_90_by_30() {
    let app = queue_with_picks_and_suggestions();
    let text = screen(&app, 90, 30).join("\n");
    assert!(text.contains("Queue · Mode [Partial]"), "{text}");
    assert!(text.contains("YOUR QUEUE (2)"), "{text}");
    assert!(text.contains("[SC] 2. Kai — Low"), "{text}");
    assert!(text.contains("Suggestions ["), "{text}");
  }

  #[test]
  fn the_header_shows_the_repeat_state_the_user_set() {
    let mut app = queue_with_picks_and_suggestions();
    app.play_queue_mut().cycle_repeat();
    let text = screen(&app, 140, 40).join("\n");
    assert!(text.contains("Repeat [list]"), "{text}");
  }

  #[test]
  fn the_save_prompt_replaces_the_hint_line_while_typing_a_name() {
    let mut app = queue_with_picks_and_suggestions();
    app.begin_save_play_queue_name();
    for c in "Mix".chars() {
      app.view.input.push(c);
    }
    let lines = screen(&app, 140, 40);
    assert!(
      lines[39].contains("Save queue as: Mix"),
      "{}",
      lines.join("\n")
    );
  }

  #[test]
  fn the_preview_screen_names_the_mix_and_says_the_audio_keeps_playing_at_140_by_40() {
    let mut app = App::default();
    app.install_preview(
      "Deep Focus",
      "YTM Focus Mix + SC Ambient",
      Some(Engine::YouTubeOnly),
      vec![item(CandidateSite::YouTube, "Ola", "Dusk")],
    );
    let lines = screen(&app, 140, 40);
    let text = lines.join("\n");
    assert!(
      lines[0].contains("PREVIEW: Deep Focus [Current audio keeps playing]"),
      "{text}"
    );
    assert!(lines[1].contains("YTM Focus Mix + SC Ambient"), "{text}");
    assert!(text.contains("[YT] 1. Ola — Dusk  1:42"), "{text}");
    assert!(
      text.contains("[Enter] Play  [c] Reroll  [d] Drop  [e] Engine  [Esc] Discard"),
      "{text}"
    );
  }
}
