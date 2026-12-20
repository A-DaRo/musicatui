use crate::core::app::{ActiveBlock, AnnouncementLevel, App, DialogContext, HelpMenuModel};
use crate::core::plugin_api::PopupLine;
use crate::core::user_config::BehaviorConfig;
use ratatui::{
  layout::{Alignment, Constraint, Direction, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Row, Table, Wrap},
  Frame,
};

use super::help::{get_filtered_help_docs, help_match_ranges};
use crate::tui::theme::{EmphasisExt, ThemeExt};

/// Rebuild [`App::help_menu_model`] if the terminal width, keybindings, or
/// filter changed since the last build. Called from `runner::draw_frame` (and
/// tests) before Help renders, so [`draw_help_menu`] renders from immutable
/// `App` state instead of rebuilding ~80 owned Strings (plus per-cell
/// char-count truncation) on every redraw while Help is open.
pub fn ensure_help_menu_model(app: &mut App) {
  // Mirrors draw_help_menu's layout: a margin of 2 on each side of the frame.
  let total_width = (app.view.size.width as usize).saturating_sub(4);
  let stale = app.view.help_menu_model.as_ref().is_none_or(|m| {
    m.width != total_width
      || m.keys != app.user_config.keys
      || m.source != app.active_source
      || m.filter != app.view.help_filter
  });
  if !stale {
    return;
  }
  let (header, rows) = build_help_rows(app, total_width);
  // The pager counts the rows built here, so a source or session change
  // while Help is open cannot leave it paging over a stale count.
  app.view.help_docs_size = rows.len() as u32;
  let match_ranges = rows
    .iter()
    .map(|row| help_match_ranges(row, &app.view.help_filter))
    .collect();
  app.view.help_menu_model = Some(HelpMenuModel {
    width: total_width,
    keys: app.user_config.keys.clone(),
    source: app.active_source,
    filter: app.view.help_filter.clone(),
    header,
    rows,
    match_ranges,
  });
}

/// Split `text` into spans so every filter match renders in the highlight
/// style, making it obvious why a row survived the filter. `ranges` are
/// ascending, non-overlapping byte ranges (e.g. [`help_match_ranges`] from the
/// help model, or a settings row's fuzzy-match ranges).
pub(crate) fn highlighted_spans<'a>(
  text: &'a str,
  ranges: &[(usize, usize)],
  base: Style,
  highlight: Style,
) -> Vec<Span<'a>> {
  if ranges.is_empty() {
    return vec![Span::styled(text, base)];
  }
  let mut spans = Vec::with_capacity(ranges.len() * 2 + 1);
  let mut cursor = 0;
  for &(start, end) in ranges {
    if cursor < start {
      spans.push(Span::styled(&text[cursor..start], base));
    }
    spans.push(Span::styled(&text[start..end], highlight));
    cursor = end;
  }
  if cursor < text.len() {
    spans.push(Span::styled(&text[cursor..], base));
  }
  spans
}

fn build_help_rows(app: &App, total_width: usize) -> (String, Vec<String>) {
  // Create a one-column table to avoid flickering due to non-determinism when
  // resolving constraints on widths of table columns.
  // Calculate column widths based on available terminal width.
  let col1_width = (total_width as f32 * 0.40) as usize;
  let col2_width = (total_width as f32 * 0.30) as usize;
  let col3_width = total_width.saturating_sub(col1_width + col2_width + 2);

  let format_row = |r: Vec<String>| -> String {
    format!(
      "{}  {}  {}",
      super::help::padded_help_cell(&r[0], col1_width),
      super::help::padded_help_cell(&r[1], col2_width),
      super::help::padded_help_cell(&r[2], col3_width),
    )
  };

  let strings = &app.strings().help;
  let header = [
    strings.column_description,
    strings.column_event,
    strings.column_context,
  ];
  let header = format_row(header.iter().map(|s| s.to_string()).collect());
  // Filter before formatting/truncating so narrow terminals do not make hidden
  // parts of descriptions or contexts unsearchable.
  let rows = get_filtered_help_docs(app)
    .into_iter()
    .map(format_row)
    .collect();
  (header, rows)
}

pub fn draw_help_menu(f: &mut Frame<'_>, app: &App) {
  if app.view.help_everything {
    super::help::draw_keys_page(f, app);
    return;
  }
  let strings = &app.strings().help;
  let [area] = f
    .area()
    .layout(&Layout::vertical([Constraint::Percentage(100)]).margin(2));
  let [table_area, filter_area] = area.layout(&Layout::vertical([
    Constraint::Min(0),
    Constraint::Length(1),
  ]));

  // The runner (and tests) call `ensure_help_menu_model` before this function;
  // rendering itself never rebuilds the model, only reads it.
  let Some(model) = app.view.help_menu_model.as_ref() else {
    return;
  };

  let help_menu_style = app.user_config.theme.base_style();
  let header = &model.header;
  let start = (app.view.help_menu_offset as usize).min(model.rows.len());
  // Two border rows plus the table header leave this many data rows. This is
  // also the value used by the runner for page-size calculations.
  let visible_count = table_area.height.saturating_sub(3) as usize;
  let end = start.saturating_add(visible_count).min(model.rows.len());
  let help_docs = &model.rows[start..end];

  let rows: Vec<Row<'_>> = if model.rows.is_empty() && !app.view.help_filter.is_empty() {
    vec![Row::new([strings.no_matches(&app.view.help_filter)])
      .style(Style::default().fg(app.user_config.theme.inactive.into()))]
  } else {
    let highlight_style = Style::default()
      .fg(app.user_config.theme.active.into())
      .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD));
    help_docs
      .iter()
      .zip(&model.match_ranges[start..end])
      .map(|(item, ranges)| {
        Row::new([Line::from(highlighted_spans(
          item,
          ranges,
          help_menu_style,
          highlight_style,
        ))])
        .style(help_menu_style)
      })
      .collect()
  };

  let help_menu = Table::new(rows, &[Constraint::Percentage(100)])
    .header(Row::new([header.as_str()]))
    .block(
      Block::default()
        .borders(Borders::ALL)
        .style(help_menu_style)
        .title(Span::styled(strings.title, help_menu_style))
        .border_style(help_menu_style),
    )
    .style(help_menu_style);
  f.render_widget(help_menu, table_area);

  let theme = app.user_config.theme;
  let filter_line = if app.view.help_filter_editing {
    Line::from(vec![
      Span::styled(
        strings.filter_prompt,
        Style::default().fg(theme.active.into()),
      ),
      Span::styled(app.view.help_filter.as_str(), help_menu_style),
      Span::styled("▏", Style::default().fg(theme.active.into())),
      Span::styled(
        strings.filter_edit_hint,
        Style::default().fg(theme.inactive.into()),
      ),
    ])
  } else if !app.view.help_filter.is_empty() {
    Line::from(vec![
      Span::styled(
        strings.matches(&app.view.help_filter),
        Style::default().fg(theme.active.into()),
      ),
      Span::styled(
        strings.filter_count_hint(model.rows.len()),
        Style::default().fg(theme.inactive.into()),
      ),
    ])
  } else {
    Line::from(vec![
      Span::styled(
        app.user_config.keys.search.to_string(),
        Style::default().fg(theme.active.into()),
      ),
      Span::styled(
        strings.filter_hint,
        Style::default().fg(theme.inactive.into()),
      ),
    ])
  };
  f.render_widget(
    Paragraph::new(filter_line).style(help_menu_style),
    filter_area,
  );
}

#[cfg(test)]
mod help_menu_tests {
  use super::*;
  use ratatui::{backend::TestBackend, Terminal};

  fn rendered_help(app: &mut App) -> String {
    app.view.size = crate::core::geometry::Viewport {
      width: 100,
      height: 30,
    };
    ensure_help_menu_model(app);
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|f| draw_help_menu(f, app)).unwrap();
    let buffer = terminal.backend().buffer();

    (0..30)
      .map(|y| {
        (0..100)
          .filter_map(|x| buffer.cell((x, y)).map(|cell| cell.symbol().to_string()))
          .collect::<String>()
      })
      .collect::<Vec<_>>()
      .join("\n")
  }

  #[test]
  fn help_menu_renders_only_filtered_rows_and_live_prompt() {
    let mut app = App::default();
    app.view.help_filter = "volume".to_string();
    app.view.help_filter_editing = true;

    let rendered = rendered_help(&mut app);

    assert!(rendered.contains("Increase volume by 10%"));
    assert!(rendered.contains("Decrease volume by 10%"));
    assert!(!rendered.contains("Jump to start of playlist"));
    assert!(rendered.contains("Filter: volume▏"));
    assert!(rendered.contains("<Enter>: apply  <Esc>: cancel search"));
  }

  #[test]
  fn help_menu_shows_back_hint_when_filter_is_inactive() {
    let rendered = rendered_help(&mut App::default());

    assert!(rendered.contains("<Esc>: go back"));
    assert!(!rendered.contains("press <Esc> to go back"));
  }

  #[test]
  fn help_menu_highlights_matched_text_in_filtered_rows() {
    let mut app = App::default();
    app.view.help_filter = "volume".to_string();
    app.view.size = crate::core::geometry::Viewport {
      width: 100,
      height: 30,
    };
    ensure_help_menu_model(&mut app);

    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal.draw(|f| draw_help_menu(f, &app)).unwrap();
    let buffer = terminal.backend().buffer();

    // Locate the row and column of the first "volume" match in the buffer.
    // `find` returns a byte offset, but border symbols are multi-byte, so
    // convert to a cell column by counting the chars before the match.
    let (match_x, match_y) = (0..30)
      .find_map(|y| {
        let line: String = (0..100)
          .filter_map(|x| buffer.cell((x, y)).map(|cell| cell.symbol().to_string()))
          .collect();
        line.find("Increase volume").map(|byte_idx| {
          let cell_x = line[..byte_idx].chars().count() as u16;
          (cell_x + "Increase ".len() as u16, y)
        })
      })
      .expect("filtered help row should be rendered");

    let matched = buffer.cell((match_x, match_y)).unwrap();
    let unmatched = buffer
      .cell((match_x - "Increase ".len() as u16, match_y))
      .unwrap();
    assert_eq!(
      matched.style().fg,
      Some(app.user_config.theme.active.into())
    );
    assert_ne!(
      unmatched.style().fg,
      Some(app.user_config.theme.active.into())
    );
  }

  #[test]
  fn help_menu_renders_no_matches_and_clamps_a_stale_offset() {
    let mut app = App::default();
    app.view.help_filter = "not-a-real-help-row".to_string();
    app.view.help_menu_offset = u32::MAX;

    let rendered = rendered_help(&mut app);

    assert!(rendered.contains("No help rows match 'not-a-real-help-row'"));
    assert!(rendered.contains("matches for 'not-a-real-help-row' (0)"));
    assert!(rendered.contains("<Esc>: clear filter"));
  }
}

/// Build the dimmed "up next from context" preview rows shown under the native
/// queue: what resumes once the queue drains. Returns an empty vector when
/// nothing is suspended and no queued items are pending, so `draw_queue` omits
/// the section entirely.
///
/// The source of truth is [`App::queue_suspended`](crate::core::app::App) when
/// the queue is draining over a suspended context; otherwise (queued items
/// pending over a still-playing context) it is that context's own upcoming
/// tracks. Rows read from the still-alive per-source `*_playback` state.
#[cfg_attr(not(feature = "queue-download"), allow(unused_variables))]
fn context_preview_lines(app: &App, max: usize) -> Vec<String> {
  // Format the upcoming rows of a Subsonic/YouTube `TrackInfo` context list.
  #[cfg(feature = "queue-download")]
  fn track_rows(
    tracks: &[crate::core::plugin_api::TrackInfo],
    start: usize,
    max: usize,
  ) -> Vec<String> {
    tracks
      .iter()
      .skip(start)
      .take(max)
      .map(|t| format!("{} - {}", t.name, t.artists.join(", ")))
      .collect()
  }

  // Local queues are `file://` URIs only (no API metadata), so display the
  // file name stem for each upcoming track.

  // 1. A suspended context is authoritative: the queue is draining over it.
  #[cfg(feature = "queue")]
  if let Some(ctx) = app.queue_suspended.as_ref() {
    use crate::core::queue::SuspendedContext;
    return match ctx {
      // A shuffle session resumes a flat track list. An exhausted session (`resume_index` is `None`) plays nothing on resume, so it shows no
      // preview rows.
      #[cfg(feature = "youtube")]
      SuspendedContext::YouTube { resume_index, .. } => {
        match (resume_index, app.youtube_playback.as_ref()) {
          (Some(i), Some(s)) => track_rows(&s.tracks, *i, max),
          _ => Vec::new(),
        }
      }
    };
  }

  // 2. Queued items pending over a still-playing context: preview what resumes
  //    after them (the context's upcoming tracks, from the next index on).
  if !app.native_queue.is_empty() {
    #[cfg(feature = "youtube")]
    if let Some(s) = app.youtube_playback.as_ref() {
      return track_rows(&s.tracks, s.index + 1, max);
    }
    return Vec::new();
  }

  Vec::new()
}

pub fn draw_queue(f: &mut Frame<'_>, app: &App) {
  let [area] = f
    .area()
    .layout(&Layout::vertical([Constraint::Percentage(100)]).margin(2));
  draw_queue_in(f, app, area);
}

pub fn draw_queue_in(f: &mut Frame<'_>, app: &App, area: Rect) {
  let style = app.user_config.theme.base_style();
  let mut items: Vec<ListItem> = Vec::new();

  // Row 0: "Now playing" header: the native queue slot's current track.
  let now_text = app.queue_now_display().unwrap_or_else(|| "—".to_string());
  items.push(
    ListItem::new(Line::from(vec![
      Span::styled(
        app.strings().popups.now_playing,
        style.add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
      ),
      Span::raw(now_text),
    ]))
    .style(style),
  );

  // The native queue is the selectable list.
  if app.native_queue.is_empty() {
    if !app.queue_owns_playback() {
      // While the queue owns playback the last queued track is the "Now playing"
      // row above, so an "empty" hint would contradict it — omit it there.
      items.push(
        ListItem::new(Span::raw(
          app
            .strings()
            .popups
            .queue_empty(&app.user_config.keys.add_item_to_queue.to_string()),
        ))
        .style(style),
      );
    }
  } else {
    for track in &app.native_queue {
      let source = crate::core::queue::queue_item_source(track.uri.as_deref().unwrap_or(""));
      let label = crate::core::queue::source_label(source);
      let line = format!(
        "{} - {}  [{}]",
        track.display_name(app.strings()),
        track.artists.join(", "),
        label
      );
      items.push(ListItem::new(line).style(style));
    }
  }

  // Dimmed, non-selectable preview of what resumes once the queue drains. It is
  // appended after the selectable queue rows; selection stays confined to
  // those rows (see `row_count` in queue_menu.rs), so these extra rows never
  // receive the highlight.
  let preview = context_preview_lines(app, 5);
  if !preview.is_empty() {
    let header_style = Style::default().fg(app.user_config.theme.hint.into());
    let row_style = Style::default()
      .fg(app.user_config.theme.inactive.into())
      .add_modifier(Modifier::DIM);
    items.push(
      ListItem::new(Span::styled(
        app.strings().popups.queue_up_next,
        header_style,
      ))
      .style(style),
    );
    for line in preview {
      items.push(ListItem::new(Span::styled(line, row_style)).style(style));
    }
  }

  let mut state = ListState::default();
  let len = items.len();
  let selected = if len == 0 {
    None
  } else {
    Some(app.view.queue_selected_index.min(len.saturating_sub(1)))
  };
  state.select(selected);
  let list = List::new(items)
    .block(
      Block::default()
        .borders(Borders::ALL)
        .style(style)
        .title(Span::styled(
          app
            .strings()
            .popups
            .queue_title(&app.user_config.keys.remove_from_queue.to_string()),
          style,
        ))
        .border_style(style),
    )
    .style(style)
    .highlight_style(
      Style::default()
        .fg(app.user_config.theme.active.into())
        .bg(app.user_config.theme.inactive.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    )
    .highlight_symbol(
      Line::from("▶ ").style(Style::default().fg(app.user_config.theme.active.into())),
    );
  f.render_stateful_widget(list, area, &mut state);
}

pub fn draw_error_screen(f: &mut Frame<'_>, app: &App) {
  let chunks = Layout::default()
    .direction(Direction::Vertical)
    .constraints([Constraint::Percentage(100)])
    .margin(5)
    .split(f.area());

  let playing_text = vec![
    Line::from(vec![
      Span::raw(app.strings().popups.api_response),
      Span::styled(
        app.api_error(),
        Style::default().fg(app.user_config.theme.error_text.into()),
      ),
    ]),
    Line::from(Span::styled(
      app.strings().popups.error_back,
      Style::default().fg(app.user_config.theme.inactive.into()),
    )),
  ];

  // The log path gets its own reserved rows instead of a place in the list
  // above: `api_error` has no length limit, and at 80x24 the margin and the
  // border leave twelve text lines, so a wrapping API error can fill the
  // frame on its own. Ordering alone would hold only for errors short enough
  // to leave room — pinning holds for all of them, which matters because the
  // user who is reading this screen is the one with something to report.
  let block = Block::default()
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .title(Span::styled(
      app.strings().popups.error_title,
      Style::default().fg(app.user_config.theme.error_border.into()),
    ))
    .border_style(Style::default().fg(app.user_config.theme.error_border.into()));
  let inner = block.inner(chunks[0]);
  f.render_widget(block, chunks[0]);

  let log_hint = app.strings().popups.log_hint;
  let log_label = app.strings().popups.log_file;
  let log_text = vec![
    Line::from(vec![
      Span::styled(
        log_label,
        Style::default().fg(app.user_config.theme.text.into()),
      ),
      Span::styled(
        app.log_path.clone(),
        Style::default().fg(app.user_config.theme.hint.into()),
      ),
    ]),
    Line::from(Span::styled(
      log_hint,
      Style::default().fg(app.user_config.theme.hint.into()),
    )),
  ];

  // Measured rather than assumed to be two rows: at 80 columns the margin and
  // the border leave 68, and a temp-directory log path is routinely longer
  // than what is left of that after the label. A reserved row count that is
  // too small would cut the filename off the one line a bug reporter needs.
  let log_rows = wrapped_rows(&format!("{log_label}{}", app.log_path), inner.width)
    + wrapped_rows(log_hint, inner.width);

  let sections = Layout::default()
    .direction(Direction::Vertical)
    .constraints([
      Constraint::Min(0),
      // Capped so a pathological path cannot leave no room for the error
      // itself, which is the other half of the report.
      Constraint::Length(log_rows.min(inner.height.saturating_sub(2).max(1))),
    ])
    .split(inner);

  f.render_widget(
    Paragraph::new(playing_text)
      .wrap(Wrap { trim: true })
      .style(app.user_config.theme.base_style()),
    sections[0],
  );
  f.render_widget(
    Paragraph::new(log_text)
      .wrap(Wrap { trim: true })
      .style(app.user_config.theme.base_style()),
    sections[1],
  );
}

/// Rows `text` occupies once ratatui has word-wrapped it to `width`: greedy,
/// and a word longer than a row is broken across rows rather than clipped.
/// Pure so the reserved height can be tested without a terminal.
///
/// Measured in terminal cells rather than characters, because that is what
/// ratatui wraps on: a path under a CJK user directory is twice as wide as it
/// is long, and counting characters would reserve too few rows and clip it.
fn wrapped_rows(text: &str, width: u16) -> u16 {
  use unicode_width::UnicodeWidthStr;

  let width = usize::from(width);
  if width == 0 {
    return 1;
  }

  let mut rows = 1usize;
  let mut used = 0usize;
  for word in text.split_whitespace() {
    let len = UnicodeWidthStr::width(word);
    if used > 0 {
      if used + 1 + len <= width {
        used += 1 + len;
        continue;
      }
      rows += 1;
    }
    // The word now starts a row of its own, and may outgrow it.
    let overflow = len.saturating_sub(1) / width;
    rows += overflow;
    used = len - overflow * width;
  }

  u16::try_from(rows).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod error_screen_tests {
  use super::*;
  use ratatui::{backend::TestBackend, Terminal};

  fn rendered_error_screen_at(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw_error_screen(f, app)).unwrap();
    let buffer = terminal.backend().buffer();

    (0..height)
      .map(|y| {
        (0..width)
          .filter_map(|x| buffer.cell((x, y)).map(|cell| cell.symbol().to_string()))
          .collect::<String>()
      })
      .collect::<Vec<_>>()
      .join("\n")
  }

  fn rendered_error_screen(app: &App) -> String {
    rendered_error_screen_at(app, 100, 30)
  }

  #[test]
  fn error_screen_names_the_log_file_and_the_debug_flag() {
    let mut app = App::default();
    app.log_path = "/tmp/musicatui_logs/musicatuilog42".to_string();

    let rendered = rendered_error_screen(&app);

    assert!(
      rendered.contains("/tmp/musicatui_logs/musicatuilog42"),
      "the error screen must name the log file a reporter has to attach:\n{rendered}"
    );
    assert!(
      rendered.contains("--debug"),
      "the error screen must point at the debug mode:\n{rendered}"
    );
  }

  /// 80x24 is the floor a terminal is allowed to be, and a wrapping API error
  /// is the normal case on this screen rather than an exotic one.
  #[test]
  fn wrapped_rows_counts_word_wrapping_and_oversized_words() {
    assert_eq!(wrapped_rows("", 10), 1);
    assert_eq!(wrapped_rows("short", 10), 1);
    assert_eq!(wrapped_rows("one two three", 7), 2);
    // A path is one unbreakable word: 25 characters over rows of 10.
    assert_eq!(wrapped_rows(&"x".repeat(25), 10), 3);
    assert_eq!(wrapped_rows(&"x".repeat(20), 10), 2);
    // Exactly full must not spill into an extra row.
    assert_eq!(wrapped_rows(&"x".repeat(10), 10), 1);
    assert_eq!(wrapped_rows("anything", 0), 1);
    // Double-width characters take two cells each, so half as many fit.
    assert_eq!(wrapped_rows(&"中".repeat(5), 10), 1);
    assert_eq!(wrapped_rows(&"中".repeat(6), 10), 2);
  }

  /// A log path under a CJK user directory is twice as wide as it is long.
  #[test]
  fn error_screen_shows_a_double_width_log_path_in_full() {
    let path = format!("{}/musicatui.log", "中".repeat(65));
    let mut app = App::default();
    app.log_path = path.clone();

    let rendered = rendered_error_screen_at(&app, 80, 24);
    let unbroken = rendered.replace([' ', '\n', '\u{2502}'], "");

    assert!(
      unbroken.contains(&path),
      "a double-width path must not be clipped:\n{rendered}"
    );
    assert!(
      rendered.contains("--debug"),
      "reserving too few rows would push the hint out:\n{rendered}"
    );
  }

  /// A temp-directory log path is routinely longer than the columns an 80-wide
  /// terminal leaves after the label, and a cut-off filename is useless to the
  /// person filing the report.
  #[test]
  fn error_screen_shows_a_long_log_path_in_full() {
    let path = "/tmp/musicatui_logs/a_very_long_directory_name/musicatuilog_2026_09_24_181205.log";
    let mut app = App::default();
    app.log_path = path.to_string();
    app.handle_error(anyhow::anyhow!(
      "{}",
      "Player command failed: No active device found. ".repeat(40)
    ));

    let rendered = rendered_error_screen_at(&app, 80, 24);
    // The path wraps across rows, so the row padding and the frame have to go
    // before the pieces sit next to each other again.
    let unbroken = rendered.replace([' ', '\n', '\u{2502}'], "");

    assert!(
      unbroken.contains(path),
      "the full log path must survive an 80 column terminal:\n{rendered}"
    );
  }

  #[test]
  fn error_screen_still_names_the_log_file_on_a_small_terminal() {
    let mut app = App::default();
    app.log_path = "/tmp/musicatui_logs/musicatuilog42".to_string();
    app.handle_error(anyhow::anyhow!(
      "{}",
      "Player command failed: No active device found. ".repeat(40)
    ));

    let rendered = rendered_error_screen_at(&app, 80, 24);

    assert!(
      rendered.contains("/tmp/musicatui_logs/musicatuilog42"),
      "a long error must not push the log path off an 80x24 screen:\n{rendered}"
    );
    assert!(
      rendered.contains("--debug"),
      "the debug hint must survive the same squeeze:\n{rendered}"
    );
  }
}

#[cfg(test)]
mod queue_tests {
  use super::*;
  use crate::tui::event::Key;
  use ratatui::{backend::TestBackend, Terminal};

  #[test]
  fn empty_queue_hint_names_the_configured_add_key() {
    let mut app = App::default();
    app.user_config.keys.add_item_to_queue = Key::Char('a');

    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    terminal.draw(|f| draw_queue(f, &app)).unwrap();
    let buffer = terminal.backend().buffer();
    let content: String = (0..20)
      .flat_map(|y| (0..100).map(move |x| (x, y)))
      .filter_map(|(x, y)| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
      .collect();

    assert!(
      content.contains("press a on a track"),
      "empty queue hint should name the rebound key: {content}"
    );
    assert!(
      !content.contains("press z"),
      "empty queue hint must not still show the default key: {content}"
    );
  }
}

pub fn draw_dialog(f: &mut Frame<'_>, app: &App) {
  let dialog_context = match app.get_current_route().active_block {
    ActiveBlock::Dialog(context) => context,
    _ => return,
  };

  match dialog_context {
    DialogContext::DeleteCrossPlaylistConfirm => draw_delete_cross_playlist_dialog(f, app),
    DialogContext::OfflineOffConfirm => draw_offline_off_dialog(f, app),
    DialogContext::RemoveCrossEntryConfirm => draw_remove_cross_entry_dialog(f, app),
    DialogContext::ClearPlayQueueConfirm => draw_clear_play_queue_dialog(f, app),
    DialogContext::SavePlayQueueConfirm => draw_save_play_queue_dialog(f, app),
    DialogContext::YouTubePlaylistWindow => {
      if let Some(playlist) = app.view.dialog.as_ref() {
        let text = vec![
          Line::from(Span::raw(app.strings().popups.delete_playlist_question)),
          Line::from(Span::styled(
            playlist.as_str(),
            Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
          )),
          Line::from(Span::raw(app.strings().popups.question_mark)),
        ];
        draw_confirmation_dialog(f, app, app.strings().popups.confirm, text, 45);
      }
    }
    DialogContext::RemoveTrackFromPlaylistConfirm => {
      if let Some(pending_remove) = app.pending_playlist_track_removal.as_ref() {
        let text = vec![
          Line::from(Span::raw(app.strings().popups.remove_track_question)),
          Line::from(Span::styled(
            app.strings().popups.track(&pending_remove.track_name),
            Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
          )),
          Line::from(Span::styled(
            app.strings().popups.playlist(&pending_remove.playlist_name),
            Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
          )),
        ];
        draw_confirmation_dialog(f, app, app.strings().popups.remove_track, text, 60);
      }
    }
    DialogContext::PersistKeybindingFallback => {
      if let Some(open_settings_key) = app.pending_keybinding_persist_key() {
        let text = vec![
          Line::from(Span::raw(app.strings().popups.fallback_terminal)),
          Line::from(Span::raw(app.strings().popups.fallback_question)),
          Line::from(Span::styled(
            app
              .strings()
              .popups
              .save_shortcut(&open_settings_key.to_string()),
            Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
          )),
        ];
        draw_confirmation_dialog(
          f,
          app,
          app.strings().popups.save_shortcut_fallback,
          text,
          66,
        );
      }
    }
    DialogContext::AddTrackToPlaylistPicker => {
      draw_add_track_to_playlist_picker_dialog(f, app);
    }
  }
}

/// The confirmation for deleting a cross playlist: its name, track count and the two keys.
fn draw_remove_cross_entry_dialog(f: &mut Frame<'_>, app: &App) {
  let (Some(title), Some(playlist)) = (
    app.view.dialog.as_deref(),
    app.playlist_detail().map(|detail| detail.name.as_str()),
  ) else {
    return;
  };
  let bold = Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD));
  let text = vec![
    Line::from(vec![
      Span::raw("Remove "),
      Span::styled(format!("\"{title}\""), bold),
      Span::raw(format!(" from \"{playlist}\"?")),
    ]),
    Line::from(""),
    Line::from("[y] Remove  [n] Cancel"),
  ];
  let rect = centered_modal_rect(f.area(), 60, 9);
  f.render_widget(Clear, rect);
  let block = Block::default()
    .title(Span::styled(
      " Remove track ",
      Style::default()
        .fg(app.user_config.theme.header.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    ))
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .border_style(Style::default().fg(app.user_config.theme.inactive.into()));
  let inner = block.inner(rect);
  f.render_widget(block, rect);
  f.render_widget(
    Paragraph::new(text)
      .wrap(Wrap { trim: true })
      .style(app.user_config.theme.base_style())
      .alignment(Alignment::Center),
    inner,
  );
}

/// The turn-off prompt: says that the playlist's downloaded copies are deleted.
fn draw_offline_off_dialog(f: &mut Frame<'_>, app: &App) {
  let Some(name) = app.view.dialog.as_deref() else {
    return;
  };
  let bold = Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD));
  let text = vec![
    Line::from(vec![
      Span::raw("Stop keeping "),
      Span::styled(format!("\"{name}\""), bold),
      Span::raw(" offline? Its downloaded copies are deleted."),
    ]),
    Line::from(""),
    Line::from("[y] Delete copies  [n] Keep them"),
  ];
  let rect = centered_modal_rect(f.area(), 60, 9);
  f.render_widget(Clear, rect);
  let block = Block::default()
    .title(Span::styled(
      " Offline playlist ",
      Style::default()
        .fg(app.user_config.theme.header.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    ))
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .border_style(Style::default().fg(app.user_config.theme.inactive.into()));
  let inner = block.inner(rect);
  f.render_widget(block, rect);
  f.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), inner);
}

fn draw_delete_cross_playlist_dialog(f: &mut Frame<'_>, app: &App) {
  let Some(name) = app.view.dialog.as_deref() else {
    return;
  };
  let tracks = format!(
    "{} tracks",
    app.cross_playlist_track_count(name).unwrap_or(0)
  );
  let bold = Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD));
  let text = vec![
    Line::from(vec![
      Span::raw("Delete playlist "),
      Span::styled(format!("\"{name}\""), bold),
      Span::raw(format!(" ({tracks})? This cannot be undone.")),
    ]),
    Line::from(""),
    Line::from("[y] Delete  [n] Cancel"),
  ];
  let rect = centered_modal_rect(f.area(), 60, 9);
  f.render_widget(Clear, rect);
  let block = Block::default()
    .title(Span::styled(
      " Delete playlist ",
      Style::default()
        .fg(app.user_config.theme.header.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    ))
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .border_style(Style::default().fg(app.user_config.theme.inactive.into()));
  let inner = block.inner(rect);
  f.render_widget(block, rect);
  f.render_widget(
    Paragraph::new(text)
      .wrap(Wrap { trim: true })
      .style(app.user_config.theme.base_style())
      .alignment(Alignment::Center),
    inner,
  );
}

/// The play queue's two confirmations, drawn as the delete-playlist box is.
fn draw_play_queue_confirm(f: &mut Frame<'_>, app: &App, title: &str, lines: Vec<Line<'_>>) {
  let rect = centered_modal_rect(f.area(), 60, 9);
  f.render_widget(Clear, rect);
  let block = Block::default()
    .title(Span::styled(
      format!(" {title} "),
      Style::default()
        .fg(app.user_config.theme.header.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    ))
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .border_style(Style::default().fg(app.user_config.theme.inactive.into()));
  let inner = block.inner(rect);
  f.render_widget(block, rect);
  f.render_widget(
    Paragraph::new(lines)
      .wrap(Wrap { trim: true })
      .style(app.user_config.theme.base_style())
      .alignment(Alignment::Center),
    inner,
  );
}

fn draw_clear_play_queue_dialog(f: &mut Frame<'_>, app: &App) {
  let count = app.play_queue().user_len();
  draw_play_queue_confirm(
    f,
    app,
    "Clear queue",
    vec![
      Line::from(format!("Clear the {count} picks from your queue?")),
      Line::from(""),
      Line::from("[y] Clear  [n] Cancel"),
    ],
  );
}

fn draw_save_play_queue_dialog(f: &mut Frame<'_>, app: &App) {
  let name = app.view.dialog.clone().unwrap_or_default();
  draw_play_queue_confirm(
    f,
    app,
    "Save queue",
    vec![
      Line::from(format!("Save to \"{name}\". Include the suggestions too?")),
      Line::from(""),
      Line::from("[y] Yes  [n] Picks only  [Esc] Cancel"),
    ],
  );
}

/// A modal box centred horizontally and a third of the way down `bounds`, clamped
/// to fit. Shared so every overlay in the app sits in the same place.
pub(crate) fn centered_modal_rect(
  bounds: Rect,
  requested_width: u16,
  requested_height: u16,
) -> Rect {
  let width = requested_width.min(bounds.width.saturating_sub(2).max(1));
  let height = requested_height.min(bounds.height.saturating_sub(2).max(1));
  let left = bounds.x + bounds.width.saturating_sub(width) / 2;
  let top = bounds.y + bounds.height.saturating_sub(height) / 3;
  Rect::new(left, top, width, height)
}

fn draw_confirmation_dialog(
  f: &mut Frame<'_>,
  app: &App,
  title: &str,
  text: Vec<Line<'_>>,
  requested_width: u16,
) {
  let rect = centered_modal_rect(f.area(), requested_width, 10);
  f.render_widget(Clear, rect);

  let block = Block::default()
    .title(Span::styled(
      title,
      Style::default()
        .fg(app.user_config.theme.header.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    ))
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .border_style(Style::default().fg(app.user_config.theme.inactive.into()));
  f.render_widget(block, rect);

  let vchunks = Layout::default()
    .direction(Direction::Vertical)
    .margin(1)
    .constraints([Constraint::Min(3), Constraint::Length(3)])
    .split(rect);

  let text = Paragraph::new(text)
    .wrap(Wrap { trim: true })
    .style(app.user_config.theme.base_style())
    .alignment(Alignment::Center);
  f.render_widget(text, vchunks[0]);

  let hchunks = Layout::default()
    .direction(Direction::Horizontal)
    .horizontal_margin(3)
    .constraints([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)])
    .split(vchunks[1]);

  let ok = Paragraph::new(Span::raw(app.strings().popups.ok))
    .style(Style::default().fg(if app.view.confirm {
      app.user_config.theme.hovered.into()
    } else {
      app.user_config.theme.inactive.into()
    }))
    .alignment(Alignment::Center);
  f.render_widget(ok, hchunks[0]);

  let cancel = Paragraph::new(Span::raw(app.strings().popups.cancel))
    .style(Style::default().fg(if app.view.confirm {
      app.user_config.theme.inactive.into()
    } else {
      app.user_config.theme.hovered.into()
    }))
    .alignment(Alignment::Center);
  f.render_widget(cancel, hchunks[1]);
}

fn draw_add_track_to_playlist_picker_dialog(f: &mut Frame<'_>, app: &App) {
  let rect = centered_modal_rect(f.area(), 70, 20);
  f.render_widget(Clear, rect);

  let block = Block::default()
    .title(Span::styled(
      app.strings().popups.add_track_title,
      Style::default()
        .fg(app.user_config.theme.header.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    ))
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .border_style(Style::default().fg(app.user_config.theme.inactive.into()));
  f.render_widget(block, rect);

  let vchunks = Layout::default()
    .direction(Direction::Vertical)
    .margin(1)
    .constraints([
      Constraint::Length(2),
      Constraint::Length(1),
      Constraint::Min(3),
      Constraint::Length(1),
    ])
    .split(rect);

  let track_name = app
    .pending_playlist_track_add
    .as_ref()
    .map(|p| p.track_name.as_str())
    .unwrap_or(app.strings().popups.selected_track);

  let header = Paragraph::new(Line::from(Span::raw(
    app.strings().popups.choose_playlist(track_name),
  )))
  .wrap(Wrap { trim: true })
  .style(app.user_config.theme.base_style());
  f.render_widget(header, vchunks[0]);

  let theme = app.user_config.theme;
  let popups = &app.strings().popups;
  let filter = app.view.playlist_picker_filter.as_str();
  let search_line = if app.view.playlist_picker_filter_editing {
    Line::from(vec![
      Span::styled(
        popups.playlist_picker_search_prompt,
        Style::default().fg(theme.active.into()),
      ),
      Span::raw(filter),
      Span::styled("▏", Style::default().fg(theme.active.into())),
      Span::styled(
        popups.playlist_picker_search_edit_hint,
        Style::default().fg(theme.inactive.into()),
      ),
    ])
  } else if !filter.is_empty() {
    Line::from(vec![
      Span::styled(
        popups.playlist_picker_search_prompt,
        Style::default().fg(theme.active.into()),
      ),
      Span::raw(filter),
    ])
  } else {
    Line::from(Span::styled(
      popups.playlist_picker_search_hint(&app.user_config.keys.search.to_string()),
      Style::default().fg(theme.inactive.into()),
    ))
  };
  f.render_widget(
    Paragraph::new(search_line).style(theme.base_style()),
    vchunks[1],
  );

  let mut list_state = ListState::default();
  // The local YouTube playlists (must stay in sync with the picker's key handler).
  let picker_rows = app.playlist_picker_items();

  if picker_rows.is_empty() {
    let empty_message = if filter.trim().is_empty() {
      popups.no_editable_playlists.to_string()
    } else {
      popups.no_matching_playlists(filter.trim())
    };
    let empty_text = Paragraph::new(empty_message)
      .style(Style::default().fg(app.user_config.theme.inactive.into()))
      .alignment(Alignment::Center);
    f.render_widget(empty_text, vchunks[2]);
  } else {
    let items: Vec<ListItem> = picker_rows
      .iter()
      .map(|playlist| ListItem::new(Span::raw(playlist.name.clone())))
      .collect();
    let selected = app
      .view
      .playlist_picker_selected_index
      .min(picker_rows.len() - 1);
    list_state.select(Some(selected));

    let list = List::new(items)
      .style(app.user_config.theme.base_style())
      .highlight_style(Style::default().fg(app.user_config.theme.hovered.into()))
      .highlight_symbol("▶ ");

    f.render_stateful_widget(list, vchunks[2], &mut list_state);
  }

  let footer = Paragraph::new(app.strings().popups.playlist_picker_controls(
    &app.user_config.keys.move_down.to_string(),
    &app.user_config.keys.move_up.to_string(),
  ))
  .style(Style::default().fg(app.user_config.theme.inactive.into()))
  .alignment(Alignment::Center);
  f.render_widget(footer, vchunks[3]);
}

pub fn draw_announcement_prompt(f: &mut Frame<'_>, app: &App) {
  let Some(announcement) = &app.active_announcement else {
    return;
  };

  let width = std::cmp::min(f.area().width.saturating_sub(4), 74);
  let height = std::cmp::min(f.area().height.saturating_sub(4), 16);
  let rect = f
    .area()
    .centered(Constraint::Length(width), Constraint::Length(height));

  f.render_widget(Clear, rect);

  let (level_label, accent_color) = match announcement.level {
    AnnouncementLevel::Info => (
      app.strings().popups.announcement_info,
      app.user_config.theme.active,
    ),
    AnnouncementLevel::Warning => (
      app.strings().popups.announcement_warning,
      app.user_config.theme.hint,
    ),
    AnnouncementLevel::Critical => (
      app.strings().popups.announcement_critical,
      app.user_config.theme.error_text,
    ),
  };

  let mut text = vec![
    Line::from(Span::styled(
      format!("{}  {}", level_label, announcement.title),
      Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    )),
    Line::from(""),
  ];

  for line in announcement.body.lines() {
    text.push(Line::from(line.to_string()));
  }

  if let Some(url) = &announcement.url {
    text.push(Line::from(""));
    text.push(Line::from(Span::styled(
      app.strings().popups.announcement_more(url),
      Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::ITALIC)),
    )));
  }

  text.push(Line::from(""));
  text.push(Line::from(Span::styled(
    app.strings().popups.announcement_dismiss,
    Style::default().fg(app.user_config.theme.inactive.into()),
  )));

  let paragraph = Paragraph::new(text)
    .style(app.user_config.theme.base_style())
    .alignment(Alignment::Left)
    .wrap(Wrap { trim: false })
    .block(
      Block::default()
        .borders(Borders::ALL)
        .style(app.user_config.theme.base_style())
        .border_style(Style::default().fg(accent_color.into()))
        .title(app.strings().popups.announcement_title),
    );

  f.render_widget(paragraph, rect);
}

pub fn draw_recap_prompt(f: &mut Frame<'_>, app: &App) {
  let Some(prompt) = app.recap_prompt() else {
    return;
  };

  let width = std::cmp::min(f.area().width.saturating_sub(4), 64);
  let height = 10;
  let rect = f
    .area()
    .centered(Constraint::Length(width), Constraint::Length(height));

  f.render_widget(Clear, rect);

  let popups = &app.strings().popups;
  let (title, ready, listens) = popups.recap_lines(prompt.year, prompt.listens);
  let text = vec![
    Line::from(Span::styled(
      ready,
      Style::default()
        .fg(app.user_config.theme.active.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    )),
    Line::from(""),
    Line::from(listens),
    Line::from(app.strings().popups.recap_browser),
    Line::from(""),
    Line::from(Span::styled(
      app.strings().popups.recap_controls,
      Style::default().fg(app.user_config.theme.inactive.into()),
    )),
  ];

  let paragraph = Paragraph::new(text)
    .style(app.user_config.theme.base_style())
    .alignment(Alignment::Center)
    .wrap(Wrap { trim: false })
    .block(
      Block::default()
        .borders(Borders::ALL)
        .style(app.user_config.theme.base_style())
        .border_style(Style::default().fg(app.user_config.theme.active.into()))
        .title(title),
    );

  f.render_widget(paragraph, rect);
}

#[cfg(test)]
mod recap_prompt_tests {
  use super::*;
  use crate::core::app::RecapPromptState;
  use ratatui::{backend::TestBackend, Terminal};

  fn rendered_prompt(year: Option<i32>) -> String {
    let mut app = App::default();
    app.show_recap_prompt(RecapPromptState {
      path: std::path::PathBuf::from("recap.html"),
      listens: 321,
      year,
    });
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    terminal.draw(|f| draw_recap_prompt(f, &app)).unwrap();
    let buffer = terminal.backend().buffer();

    (0..20)
      .map(|y| {
        (0..80)
          .filter_map(|x| buffer.cell((x, y)).map(|cell| cell.symbol().to_string()))
          .collect::<String>()
      })
      .collect::<Vec<_>>()
      .join("\n")
  }

  #[test]
  fn the_year_recap_popup_names_the_year() {
    let screen = rendered_prompt(Some(2026));

    assert!(screen.contains(" 2026 Recap "), "{screen}");
    assert!(screen.contains("Your 2026 listening recap is ready!"));
    assert!(screen.contains("321 listens made it into your 2026 recap."));
  }

  #[test]
  fn the_monthly_recap_popup_keeps_its_text() {
    let screen = rendered_prompt(None);

    assert!(screen.contains(" Monthly Recap "), "{screen}");
    assert!(screen.contains("321 listens made it into your 30-day recap."));
  }
}

pub fn draw_exit_prompt(f: &mut Frame<'_>, app: &App) {
  let width = std::cmp::min(f.area().width.saturating_sub(4), 56);
  let height = 8;
  let rect = f
    .area()
    .centered(Constraint::Length(width), Constraint::Length(height));

  f.render_widget(Clear, rect);

  let text = vec![
    Line::from(Span::styled(
      app.strings().popups.exit_question,
      Style::default().add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    )),
    Line::from(""),
    Line::from(app.strings().popups.exit_yes_no),
    Line::from(Span::styled(
      app.strings().popups.exit_controls,
      Style::default().fg(app.user_config.theme.inactive.into()),
    )),
  ];

  let paragraph = Paragraph::new(text)
    .style(app.user_config.theme.base_style())
    .alignment(Alignment::Center)
    .block(
      Block::default()
        .borders(Borders::ALL)
        .style(app.user_config.theme.base_style())
        .border_style(Style::default().fg(app.user_config.theme.active.into()))
        .title(app.strings().popups.exit_title),
    );

  f.render_widget(paragraph, rect);
}

/// Draw the plugin popup overlay, if one is active.
///
/// Called last in the terminal draw closure so it overlays every screen.
pub fn draw_plugin_popup(f: &mut Frame<'_>, app: &App) {
  let popup = match &app.plugin_popup {
    Some(p) => p,
    None => return,
  };

  // Compute width: fit to longest line/title, clamped to 70% of area.
  let area = f.area();
  let max_width = (area.width as u32 * 70 / 100).min(u16::MAX as u32) as u16;
  let content_width = popup
    .lines
    .iter()
    .map(|l| l.text.len() as u16)
    .chain(std::iter::once(popup.title.len() as u16))
    .max()
    .unwrap_or(0)
    .saturating_add(4); // 2 border + 2 padding
  let width = content_width.clamp(20, max_width);

  // Height: line count + 2 borders + 1 footer, clamped.
  let footer_lines = 1u16;
  let content_height = popup.lines.len() as u16 + 2 + footer_lines;
  let max_height = area.height.saturating_sub(2).max(3);
  let height = content_height.clamp(4, max_height);

  let rect = centered_modal_rect(area, width, height);
  f.render_widget(Clear, rect);

  // Build styled lines.
  let mut ratatui_lines: Vec<Line> = popup
    .lines
    .iter()
    .map(|pl| build_popup_line(pl, &app.user_config.behavior))
    .collect();

  // Footer hint.
  ratatui_lines.push(Line::from(Span::styled(
    app.strings().popups.plugin_close_hint,
    Style::default().fg(app.user_config.theme.hint.into()),
  )));

  let block = Block::default()
    .borders(Borders::ALL)
    .style(app.user_config.theme.base_style())
    .border_style(Style::default().fg(app.user_config.theme.active.into()))
    .title(Span::styled(
      popup.title.clone(),
      Style::default()
        .fg(app.user_config.theme.header.into())
        .add_modifier(app.user_config.behavior.emphasis(Modifier::BOLD)),
    ));

  let paragraph = Paragraph::new(ratatui_lines)
    .block(block)
    .scroll((app.view.plugin_popup_scroll, 0));

  f.render_widget(paragraph, rect);
}

fn build_popup_line<'a>(pl: &'a PopupLine, behavior: &BehaviorConfig) -> Line<'a> {
  let mut style = Style::default();
  if let Some(fg) = pl.fg {
    style = style.fg(fg.into());
  }
  if pl.bold {
    style = style.add_modifier(behavior.emphasis(Modifier::BOLD));
  }
  if pl.italic {
    style = style.add_modifier(behavior.emphasis(Modifier::ITALIC));
  }
  Line::from(Span::styled(pl.text.clone(), style))
}

#[cfg(test)]
mod plugin_popup_tests {
  use super::*;

  fn emphasized_line() -> PopupLine {
    PopupLine {
      text: "loud".to_string(),
      fg: None,
      bold: true,
      italic: true,
    }
  }

  #[test]
  fn plugin_popup_line_is_not_bold_when_text_emphasis_is_off() {
    let mut behavior = App::default().user_config.behavior;
    behavior.enable_text_emphasis = false;
    let pl = emphasized_line();

    let line = build_popup_line(&pl, &behavior);

    let modifier = line.spans[0].style.add_modifier;
    assert!(!modifier.contains(Modifier::BOLD));
    assert!(!modifier.contains(Modifier::ITALIC));
  }

  #[test]
  fn plugin_popup_line_stays_bold_when_text_emphasis_is_on() {
    let behavior = App::default().user_config.behavior;
    assert!(behavior.enable_text_emphasis);
    let pl = emphasized_line();

    let line = build_popup_line(&pl, &behavior);

    let modifier = line.spans[0].style.add_modifier;
    assert!(modifier.contains(Modifier::BOLD));
    assert!(modifier.contains(Modifier::ITALIC));
  }
}

#[cfg(test)]
mod playlist_sync_picker_tests {}

#[cfg(test)]
mod playlist_picker_localization_tests {
  use super::*;

  use ratatui::{backend::TestBackend, Terminal};

  #[test]
  fn the_playlist_picker_shows_the_search_hint_query_and_no_match_message() {
    let mut app = App::default();
    let render = |app: &App| {
      let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
      terminal
        .draw(|frame| draw_add_track_to_playlist_picker_dialog(frame, app))
        .unwrap();
      let buffer = terminal.backend().buffer();
      (0..buffer.area.height)
        .map(|y| {
          (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
    };

    assert!(render(&app).contains("/ search playlists"));

    app.view.playlist_picker_filter = "zzz".to_string();
    app.view.playlist_picker_filter_editing = true;
    let text = render(&app);
    assert!(text.contains("Search: zzz"), "{text}");
    assert!(text.contains("No playlists match \"zzz\""), "{text}");
  }
}
