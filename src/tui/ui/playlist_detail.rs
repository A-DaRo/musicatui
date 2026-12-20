//! The Playlist Detail screen: one row per entry, with a chip for each platform that holds a
//! copy of the entry (coloured) or none (a dim `[──]`).

use crate::core::app::{App, ClickTarget};
use crate::core::cross_playlists::{CandidateSite, CrossEntry};
use crate::core::format::millis_to_minutes;
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use crate::tui::ui::click_regions;
use crate::tui::ui::playback_marks::{PlaybackMarks, ROW_MARK_WIDTH};
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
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
    CandidateSite::Bandcamp => source_accent::BANDCAMP.into(),
    CandidateSite::SoundCloud => source_accent::SOUNDCLOUD.into(),
    CandidateSite::YouTube => source_accent::YOUTUBE_MUSIC.into(),
  }
}

/// One entry's line: `n. Artist — Title  mm:ss  [BC] [SC] [YT]`.
fn entry_line(
  app: &App,
  index: usize,
  entry: &CrossEntry,
  pending: bool,
  mark: &str,
) -> Line<'static> {
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let mut spans = vec![Span::raw(format!(
    "{mark}{:>3}. {} — {}  {}  ",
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

/// The hint line under the entries.
pub const DETAIL_HINTS: &str = "[Enter] Play [s] Shuffle [J/K] Move [d] Remove [+] Add playing [x] Re-scan [f] Find [a] Queue [w] Playlist [Esc] Back";

pub fn draw_playlist_detail(f: &mut Frame<'_>, app: &App, area: Rect) {
  let Some(detail) = app.playlist_detail() else {
    return;
  };
  let marks = PlaybackMarks::of(app);
  let status = super::util::bottom_status_text(app);
  let hint_rows = if status.is_some() || area.width as usize >= DETAIL_HINTS.chars().count() {
    1
  } else {
    2
  };
  let [area, hint_area] =
    Layout::vertical([Constraint::Min(3), Constraint::Length(hint_rows)]).areas(area);
  let (hint_text, hint_style) = match status {
    Some((msg, true)) => (
      msg,
      Style::default().fg(app.user_config.theme.error_text.into()),
    ),
    Some((msg, false)) => (
      msg,
      Style::default().fg(app.user_config.theme.active.into()),
    ),
    None => (
      DETAIL_HINTS.to_string(),
      Style::default().fg(app.user_config.theme.inactive.into()),
    ),
  };
  f.render_widget(
    Paragraph::new(hint_text)
      .style(hint_style)
      .wrap(Wrap { trim: false }),
    hint_area,
  );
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
      // The row is playing when any of its copies is the item the player is on.
      let mark = [
        CandidateSite::Bandcamp,
        CandidateSite::SoundCloud,
        CandidateSite::YouTube,
      ]
      .iter()
      .filter_map(|site| entry.candidates.get(*site))
      .find_map(|copy| marks.row_mark(Some(copy.uri.as_str())))
      .unwrap_or_else(|| " ".repeat(ROW_MARK_WIDTH));
      ListItem::new(entry_line(app, index, entry, pending, &mark))
    })
    .collect();
  let selected = app
    .view
    .detail_cursor
    .min(detail.entries.len().saturating_sub(1));
  let inner = block.inner(area);
  let targets: Vec<Option<ClickTarget>> = (0..detail.entries.len())
    .map(|index| Some(ClickTarget::DetailRow(index)))
    .collect();
  let list = List::new(items)
    .block(block)
    .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
    .highlight_symbol("> ");
  let mut state = ListState::default().with_selected(Some(selected));
  f.render_stateful_widget(list, area, &mut state);
  click_regions::record_list_rows(app, inner, state.offset(), &targets);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::App;
  use crate::core::cross_playlists::{store, Candidate, Candidates, CrossEntry, CrossFile};
  use crate::tui::ui::home::snapshot_tests::{assert_no_forbidden_words, screen_rows_with};

  fn entry(artist: &str, title: &str, candidates: Candidates) -> CrossEntry {
    CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: "2026-12-14T10:00:00Z".into(),
      candidates,
      local_path: None,
    }
  }

  #[test]
  fn each_row_chips_the_copies_it_has_and_boxes_the_ones_it_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    let mut copies = Candidates::default();
    copies.set(
      CandidateSite::Bandcamp,
      Candidate {
        uri: "bandcamp:x".into(),
        verified: true,
        streamable: None,
        evidence: None,
      },
    );
    copies.set(
      CandidateSite::YouTube,
      Candidate {
        uri: "youtube:dQw4w9WgXcQ".into(),
        verified: false,
        streamable: None,
        evidence: None,
      },
    );
    file.playlist_or_create("Inbox").entries = vec![
      entry("Kygo", "Firestone", copies),
      entry("Avicii", "Wake Me", Candidates::default()),
    ];
    store::save(&path, &file).unwrap();
    store::set_test_path(path);

    let mut app = App::default();
    assert!(app.load_playlist_detail("Inbox"));
    let rows = screen_rows_with(&app, 120, 12, draw_playlist_detail);

    let first = rows.iter().find(|row| row.contains("Firestone")).unwrap();
    assert!(first.contains("[BC]") && first.contains("[YT]") && first.contains("[──]"));
    let second = rows.iter().find(|row| row.contains("Wake Me")).unwrap();
    assert!(!second.contains("[BC]") && !second.contains("[YT]"));
    assert_no_forbidden_words(&rows);
  }

  #[test]
  fn an_empty_playlist_says_it_has_no_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    file.playlist_or_create("Late");
    store::save(&path, &file).unwrap();
    store::set_test_path(path);
    let mut app = App::default();
    assert!(app.load_playlist_detail("Late"));
    let rows = screen_rows_with(&app, 80, 8, draw_playlist_detail);
    assert!(rows
      .iter()
      .any(|row| row.contains("This playlist has no tracks yet.")));
  }
}
