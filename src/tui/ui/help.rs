use crate::core::app::App;
use ratatui::{
  layout::{Constraint, Layout},
  style::{Modifier, Style},
  text::{Line, Span},
  widgets::Paragraph,
  Frame,
};
use unicode_width::UnicodeWidthStr;

/// Truncate and pad a help-table cell by terminal columns, not UTF-8 bytes or
/// scalar values. Wide Chinese characters must not consume the next column.
pub(super) fn padded_help_cell(text: &str, width: usize) -> String {
  super::util::pad_to_width(&super::util::truncate_text(text, width), width)
}

/// Return Help rows matching the active filter.
/// Whitespace-separated terms are ANDed and matching is case-insensitive unless
/// a term contains an uppercase ASCII character.
pub fn get_filtered_help_docs(app: &App) -> Vec<Vec<String>> {
  filter_help_docs(crate::tui::keymap::help_rows(app), &app.view.help_filter)
}

fn filter_help_docs(rows: Vec<Vec<String>>, filter: &str) -> Vec<Vec<String>> {
  let terms = filter.split_whitespace().collect::<Vec<_>>();
  if terms.is_empty() {
    return rows;
  }

  rows
    .into_iter()
    .filter(|row| {
      terms
        .iter()
        .all(|term| row.iter().any(|field| help_field_contains(field, term)))
    })
    .collect()
}

fn help_field_contains(field: &str, term: &str) -> bool {
  if term.chars().any(|c| c.is_ascii_uppercase()) {
    field.contains(term)
  } else {
    field.to_lowercase().contains(&term.to_lowercase())
  }
}

/// All byte offsets where `needle` starts in `haystack`, including overlapping
/// occurrences, which `str::match_indices` skips (it resumes after each match).
/// After each hit the search resumes one char later, not one match later.
fn overlapping_match_starts(haystack: &str, needle: &str) -> Vec<usize> {
  let mut starts = Vec::new();
  let mut from = 0;
  while let Some(pos) = haystack[from..].find(needle) {
    let start = from + pos;
    starts.push(start);
    from = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
  }
  starts
}

/// Byte ranges within a rendered help line where filter terms match, sorted and
/// merged, so the Help table can highlight why each row survived the filter.
/// Case sensitivity follows the same smart-case rule as [`help_field_contains`].
pub fn help_match_ranges(line: &str, filter: &str) -> Vec<(usize, usize)> {
  let mut ranges: Vec<(usize, usize)> = Vec::new();
  // Lowercasing can change byte lengths for non-ASCII text, so offsets into the
  // lowercased haystack do not index `line` directly. Record, for every byte of
  // the lowercased haystack, the byte range of the original char it came from,
  // and map matches back through that table. Built lazily on the first
  // case-insensitive term.
  let mut haystack = String::new();
  let mut byte_map: Vec<(usize, usize)> = Vec::new();
  for term in filter.split_whitespace() {
    if term.chars().any(|c| c.is_ascii_uppercase()) {
      for start in overlapping_match_starts(line, term) {
        ranges.push((start, start + term.len()));
      }
    } else {
      if haystack.is_empty() {
        for (orig_start, c) in line.char_indices() {
          let orig_end = orig_start + c.len_utf8();
          for lowered in c.to_lowercase() {
            for _ in 0..lowered.len_utf8() {
              byte_map.push((orig_start, orig_end));
            }
            haystack.push(lowered);
          }
        }
      }
      let needle = term.to_lowercase();
      for start in overlapping_match_starts(&haystack, &needle) {
        // A match may start or end inside the multi-char lowering of a single
        // original char; widen it to whole original chars.
        ranges.push((byte_map[start].0, byte_map[start + needle.len() - 1].1));
      }
    }
  }
  ranges.sort_unstable();
  let mut merged: Vec<(usize, usize)> = Vec::new();
  for (start, end) in ranges {
    match merged.last_mut() {
      Some(last) if start <= last.1 => last.1 = last.1.max(end),
      _ => merged.push((start, end)),
    }
  }
  merged
}

#[cfg(test)]
mod tests {
  use super::*;

  fn rows() -> Vec<Vec<String>> {
    vec![
      vec![
        "Increase volume by 10%".to_string(),
        "+".to_string(),
        "General".to_string(),
      ],
      vec![
        "Search tracks in current playlist".to_string(),
        "<Ctrl+f>".to_string(),
        "Track table (playlist views)".to_string(),
      ],
      vec![
        "Open settings".to_string(),
        "<Alt+,>".to_string(),
        "General".to_string(),
      ],
    ]
  }

  #[test]
  fn help_filter_matches_terms_across_columns() {
    let filtered = filter_help_docs(rows(), "ctrl playlist");

    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0][0], "Search tracks in current playlist");
  }

  #[test]
  fn help_filter_uses_smart_case() {
    assert_eq!(filter_help_docs(rows(), "VOLUME").len(), 0);
    assert_eq!(filter_help_docs(rows(), "volume").len(), 1);
    assert_eq!(filter_help_docs(rows(), "Increase").len(), 1);
  }

  #[test]
  fn empty_help_filter_preserves_all_rows_and_order() {
    let rows = rows();

    assert_eq!(filter_help_docs(rows.clone(), "   "), rows);
  }

  #[test]
  fn help_match_ranges_finds_every_occurrence_of_every_term() {
    let ranges = help_match_ranges("Increase volume by 10%  +  General", "volume general");

    assert_eq!(ranges, vec![(9, 15), (27, 34)]);
  }

  #[test]
  fn help_match_ranges_uses_smart_case() {
    assert!(help_match_ranges("Increase volume", "VOLUME").is_empty());
    assert_eq!(
      help_match_ranges("Increase volume", "Increase"),
      vec![(0, 8)]
    );
  }

  #[test]
  fn help_match_ranges_merges_overlapping_matches() {
    assert_eq!(help_match_ranges("aaaa", "aa aaa"), vec![(0, 4)]);
  }

  #[test]
  fn help_match_ranges_finds_overlapping_occurrences_of_one_term() {
    // `str::match_indices` alone would stop at (0, 2), leaving the last 'a'
    // unhighlighted.
    assert_eq!(help_match_ranges("aaa", "aa"), vec![(0, 3)]);
    assert_eq!(help_match_ranges("AAA", "AA"), vec![(0, 3)]);
  }

  #[test]
  fn help_match_ranges_maps_offsets_when_lowercasing_changes_byte_lengths() {
    // 'İ' (2 bytes) lowercases to "i\u{307}" (3 bytes), shifting every
    // lowercased offset after it by one.
    assert_eq!(help_match_ranges("İ volume", "volume"), vec![(3, 9)]);

    // 'ẞ' (3 bytes) lowercases to 'ß' (2 bytes), so with a leading 'İ' the
    // total byte length is unchanged while offsets in between are still
    // shifted — a length check alone cannot catch this.
    let line = "İ volume ẞ";
    assert_eq!(line.len(), line.to_lowercase().len());
    let ranges = help_match_ranges(line, "volume");
    assert_eq!(ranges, vec![(3, 9)]);
    assert_eq!(&line[3..9], "volume");
  }

  #[test]
  fn help_match_ranges_widens_matches_to_original_char_boundaries() {
    // "i\u{307}" matches inside the lowering of 'İ'; the highlight covers the
    // whole original char rather than slicing mid-char.
    assert_eq!(help_match_ranges("İx", "i\u{307}"), vec![(0, 2)]);
  }
}

/// One line of the Ctrl+h page: the name of a view, or a command with its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeysLine {
  Group(String),
  Command { key: String, what: String },
}

/// The page's lines in order: each view's name, then its commands, after the filter.
pub fn keys_page_lines(app: &App) -> Vec<KeysLine> {
  let mut lines: Vec<KeysLine> = Vec::new();
  let mut current: Option<String> = None;
  for row in filter_help_docs(
    crate::tui::keymap::keys_page_rows(app),
    &app.view.help_filter,
  ) {
    let [what, key, group] = row.as_slice() else {
      continue;
    };
    if current.as_ref() != Some(group) {
      lines.push(KeysLine::Group(group.clone()));
      current = Some(group.clone());
    }
    lines.push(KeysLine::Command {
      key: key.clone(),
      what: what.clone(),
    });
  }
  lines
}

/// The key column's width for the commands on screen: the longest key label, at most 40% of
/// the table's width. A longer label is cut to that width.
fn key_column_width<'a>(lines: impl Iterator<Item = &'a KeysLine>, width: usize) -> usize {
  let longest = lines
    .filter_map(|line| match line {
      KeysLine::Command { key, .. } => Some(key.width()),
      KeysLine::Group(_) => None,
    })
    .max()
    .unwrap_or(0);
  longest.min(width * 2 / 5)
}

/// The key cell, padded to its column with the gap after it, and the description cut to the
/// width left. A key label longer than the column is cut with an ellipsis.
fn command_cells(key: &str, what: &str, width: usize, key_width: usize) -> (String, String) {
  let key = super::util::truncate_text(key, key_width);
  let what = super::util::truncate_text(what, width.saturating_sub(key_width + 1));
  (super::util::pad_to_width(&key, key_width + 1), what)
}

pub fn draw_keys_page(f: &mut Frame<'_>, app: &App) {
  let [area] = f
    .area()
    .layout(&Layout::vertical([Constraint::Percentage(100)]).margin(2));
  let [table, filter] = area.layout(&Layout::vertical([
    Constraint::Min(0),
    Constraint::Length(1),
  ]));
  let theme = app.user_config.theme;
  let lines = keys_page_lines(app);
  let visible = table.height as usize;
  let start = app
    .view
    .help_scroll
    .min(lines.len().saturating_sub(visible));
  let shown: Vec<&KeysLine> = lines.iter().skip(start).take(visible).collect();
  let width = table.width as usize;
  let key_width = key_column_width(shown.iter().copied(), width);
  let rendered: Vec<Line> = shown
    .into_iter()
    .map(|line| match line {
      KeysLine::Group(name) => Line::from(Span::styled(
        name.clone(),
        Style::default()
          .fg(theme.active.into())
          .add_modifier(Modifier::BOLD),
      )),
      KeysLine::Command { key, what } => {
        let (key, what) = command_cells(key, what, width, key_width);
        Line::from(vec![
          Span::styled(
            key,
            Style::default()
              .fg(theme.hint.into())
              .add_modifier(Modifier::BOLD),
          ),
          Span::styled(what, Style::default().fg(theme.text.into())),
        ])
      }
    })
    .collect();
  f.render_widget(Paragraph::new(rendered), table);
  let muted = Style::default().fg(theme.inactive.into());
  f.render_widget(
    Paragraph::new(format!(
      "Filter: {}_   j/k scroll · PgUp/PgDn page · g/G top/bottom · Esc or Ctrl+h close",
      app.view.help_filter
    ))
    .style(muted),
    filter,
  );
}

#[cfg(test)]
mod keys_page_tests {
  use super::*;
  use ratatui::{backend::TestBackend, Terminal};

  fn rendered(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw_keys_page(f, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
      .map(|y| {
        (0..width)
          .filter_map(|x| buffer.cell((x, y)))
          .map(|cell| cell.symbol())
          .collect::<String>()
      })
      .collect()
  }

  #[test]
  fn the_page_lists_every_command_under_its_view_at_140_by_40() {
    let mut app = App::default();
    app.view.help_everything = true;
    let rows = rendered(&app, 140, 40);
    let text = rows.join("\n");
    assert!(rows.iter().any(|row| row.trim() == "Global"), "{text}");
    assert!(text.contains("Scroll down to next result page"), "{text}");
    // Filtered to this page's own row, the row is on screen under the view it belongs to.
    app.view.help_filter = "every command".to_string();
    let filtered = rendered(&app, 140, 40).join("\n");
    assert!(
      filtered.contains("Show every command and key"),
      "{filtered}"
    );
    assert!(filtered.contains("Ctrl+h"), "{filtered}");
    assert!(rows.iter().any(|row| row.contains("Filter:")), "{text}");
  }

  #[test]
  fn typing_filters_the_page_and_drops_the_views_with_no_match() {
    let mut app = App::default();
    app.view.help_everything = true;
    app.view.help_filter = "ctrl+h".to_string();
    let lines = keys_page_lines(&app);
    assert!(lines
      .iter()
      .any(|line| matches!(line, KeysLine::Command { key, .. } if key == "Ctrl+h")));
    assert!(matches!(lines.first(), Some(KeysLine::Group(name)) if name == "Global"));
    assert!(lines.len() < 6, "{lines:?}");
  }

  fn page_app() -> App {
    let mut app = App::default();
    app.view.help_everything = true;
    app
  }

  fn filtered_rows(filter: &str) -> Vec<String> {
    let mut app = page_app();
    app.view.help_filter = filter.to_string();
    keys_page_lines(&app)
      .into_iter()
      .filter_map(|line| match line {
        KeysLine::Command { key, what } => Some(format!("{key} {what}")),
        KeysLine::Group(_) => None,
      })
      .collect()
  }

  #[test]
  fn the_key_cell_keeps_a_gap_before_the_description() {
    let (cell, what) = command_cells("<Shift+Tab>", "Previous column", 40, 12);
    assert_eq!(cell, "<Shift+Tab>  ");
    assert_eq!(what, "Previous column");
    let (cell, what) = command_cells("<Ctrl+Shift+Enter>", "Long label", 40, 8);
    assert_eq!(cell.width(), 9);
    assert!(cell.ends_with(' ') && cell.contains('…'), "{cell:?}");
    assert_eq!(what, "Long label");
    let (_, what) = command_cells(
      "k",
      "A description that is much too long for the width",
      20,
      4,
    );
    assert!(what.ends_with('…') && what.width() <= 15, "{what:?}");
  }

  #[test]
  fn the_views_bound_keys_are_on_the_page_and_filter_to_their_rows() {
    let page = filtered_rows("");
    assert!(page
      .iter()
      .any(|row| row.starts_with("m ") && row.contains("Link")));
    for word in ["link", "rematch", "offline", "like"] {
      assert!(
        !filtered_rows(word).is_empty(),
        "filtering {word:?} finds no row"
      );
    }
    assert!(filtered_rows("rematch")
      .iter()
      .any(|row| row.starts_with("r ")));
    assert!(filtered_rows("offline")
      .iter()
      .any(|row| row.starts_with("O ")));
  }

  #[test]
  fn without_a_spotify_session_the_page_names_no_unavailable_row() {
    let app = page_app();
    let rows = crate::tui::keymap::keys_page_rows(&app);
    assert!(rows.iter().all(|row| !row[0].contains("needs Spotify")));
    assert!(rows.iter().all(|row| !row[0].contains("(needs")));
  }

  #[test]
  fn the_key_column_is_as_wide_as_the_longest_visible_label_and_capped_at_40_percent() {
    let lines = vec![
      KeysLine::Group("Global".into()),
      KeysLine::Command {
        key: "Ctrl+r".into(),
        what: "x".into(),
      },
      KeysLine::Command {
        key: "Up/Down".into(),
        what: "y".into(),
      },
    ];
    assert_eq!(key_column_width(lines.iter(), 100), 7);
    assert_eq!(key_column_width(lines.iter(), 10), 4);
  }
}
