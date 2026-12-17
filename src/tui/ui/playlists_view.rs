//! The Playlists view (key 5): every Playlist with its track count and copy coverage, the name
//! prompt when a playlist is being created or renamed, and the keys under it.

use crate::core::app::{ActiveBlock, App, ClickTarget, InputContext};
use crate::core::cross_playlists::{CandidateSite, CrossPlaylistSummary};
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use crate::tui::ui::click_regions;
use crate::tui::ui::home::PLAYLISTS_PANE;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
  Frame,
};

/// The hint line under the list.
pub const PLAYLISTS_VIEW_HINTS: &str =
  "[Enter] Play [s] Shuffle [i] Open [N] New [r] Rename [D] Delete [x] Re-scan [1] Home";

/// The platforms in coverage order, with the short label each one shows.
const COVERAGE: [(CandidateSite, &str); 3] = [
  (CandidateSite::Bandcamp, "BC"),
  (CandidateSite::SoundCloud, "SC"),
  (CandidateSite::YouTube, "YT"),
];

fn accent(site: CandidateSite) -> Color {
  match site {
    CandidateSite::Bandcamp => source_accent::BANDCAMP.into(),
    CandidateSite::SoundCloud => source_accent::SOUNDCLOUD.into(),
    CandidateSite::YouTube => source_accent::YOUTUBE_MUSIC.into(),
  }
}

/// Whether the name prompt is open on this view.
fn prompting(app: &App) -> bool {
  app.get_current_route().active_block == ActiveBlock::Input
    && matches!(
      app.view.input_context,
      InputContext::NewPlaylistName | InputContext::RenamePlaylist
    )
}

/// The prompt's line: what is being typed, with the cursor after it.
fn prompt_line(app: &App) -> String {
  let name: String = app.view.input.iter().collect();
  match app.view.input_context {
    InputContext::RenamePlaylist => format!("Rename playlist: {name}_"),
    _ => format!("New playlist: {name}_"),
  }
}

/// One playlist's row: `name   24 tracks   BC 18/24 SC 22/24 YT 24/24`, each coverage figure in
/// its platform's colour, and a ⟳ while a copy lookup runs in it.
fn row_line(app: &App, list: &CrossPlaylistSummary) -> Line<'static> {
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let tracks = if list.entries == 1 {
    "1 track".to_string()
  } else {
    format!("{} tracks", list.entries)
  };
  let mut spans = vec![Span::raw(format!("{}   {}   ", list.name, tracks))];
  for (position, (site, label)) in COVERAGE.iter().enumerate() {
    if position > 0 {
      spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(
      format!("{label} {}/{}", list.copies.get(*site), list.entries),
      Style::default().fg(accent(*site)),
    ));
  }
  if app.copy_lookups_running_in(&list.name) {
    spans.push(Span::styled("  ⟳", muted));
  }
  Line::from(spans)
}

pub fn draw_playlists_view(f: &mut Frame<'_>, app: &App, area: Rect) {
  // The hint wraps onto a second line on a narrow view rather than losing its last keys.
  let hint_rows = if area.width as usize >= PLAYLISTS_VIEW_HINTS.chars().count() {
    1
  } else {
    2
  };
  let [list_area, hint_area] =
    Layout::vertical([Constraint::Min(3), Constraint::Length(hint_rows)]).areas(area);
  let active = Style::default().fg(app.user_config.theme.active.into());
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let block = Block::default()
    .title(Span::styled(
      " Playlists ",
      active.add_modifier(Modifier::BOLD),
    ))
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(active)
    .style(app.user_config.theme.base_style());
  let playlists = app.cross_playlists();
  if playlists.is_empty() {
    f.render_widget(
      Paragraph::new("No playlists yet. Save a track with P to start one.")
        .style(muted)
        .block(block),
      list_area,
    );
  } else {
    let items: Vec<ListItem> = playlists
      .iter()
      .map(|list| ListItem::new(row_line(app, list)))
      .collect();
    let selected = app.view.home_cursor[PLAYLISTS_PANE].min(playlists.len() - 1);
    let inner = block.inner(list_area);
    let targets: Vec<Option<ClickTarget>> = (0..playlists.len())
      .map(|index| Some(ClickTarget::PlaylistRow(index)))
      .collect();
    let list = List::new(items)
      .block(block)
      .highlight_style(
        Style::default()
          .fg(app.user_config.theme.selected.into())
          .add_modifier(Modifier::REVERSED),
      )
      .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(selected));
    f.render_stateful_widget(list, list_area, &mut state);
    click_regions::record_list_rows(app, inner, state.offset(), &targets);
  }
  if prompting(app) {
    f.render_widget(Paragraph::new(prompt_line(app)).style(muted), hint_area);
  } else {
    f.render_widget(
      Paragraph::new(PLAYLISTS_VIEW_HINTS)
        .style(muted)
        .wrap(Wrap { trim: false }),
      hint_area,
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::View;
  use crate::core::cross_playlists::{store, Candidate, Candidates, CrossEntry, CrossFile};
  use crate::core::geometry::Viewport;
  use crate::tui::ui::home::snapshot_tests::screen_rows_with;
  use ratatui::{backend::TestBackend, Terminal};

  fn entry(title: &str, copies: Candidates) -> CrossEntry {
    CrossEntry {
      artist: "Artist".into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: "2026-12-14T10:00:00Z".into(),
      candidates: copies,
    }
  }

  fn copy(uri: &str) -> Option<Candidate> {
    Some(Candidate {
      uri: uri.into(),
      verified: false,
      streamable: None,
    })
  }

  /// Two playlists in a temp file: "Inbox" with 3 entries (2 on Bandcamp, 1 on YouTube) and
  /// "Late" with one entry and no copies.
  fn app_with_two_playlists(dir: &tempfile::TempDir) -> App {
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    let inbox = file.playlist_or_create("Inbox");
    inbox.entries = vec![
      entry(
        "One",
        Candidates {
          bandcamp: copy("bandcamp:one"),
          ..Candidates::default()
        },
      ),
      entry(
        "Two",
        Candidates {
          bandcamp: copy("bandcamp:two"),
          youtube: copy("youtube:dQw4w9WgXcQ"),
          ..Candidates::default()
        },
      ),
      entry("Three", Candidates::default()),
    ];
    file.playlist_or_create("Late").entries = vec![entry("Four", Candidates::default())];
    store::save(&path, &file).unwrap();
    store::set_test_path(path);
    let mut app = App::default();
    app.refresh_home_playlists();
    app.switch_view(View::Playlists);
    app
  }

  #[test]
  fn an_empty_view_says_how_to_start_a_playlist() {
    let mut app = App::default();
    app.view.size = Viewport {
      width: 90,
      height: 30,
    };
    app.switch_view(View::Playlists);
    let mut terminal = Terminal::new(TestBackend::new(90, 30)).unwrap();
    terminal
      .draw(|f| draw_playlists_view(f, &app, f.area()))
      .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = buffer.content().iter().map(|c| c.symbol()).collect();
    assert!(text.contains("No playlists yet"), "{text}");
    assert!(text.contains("[Enter] Play"), "{text}");
  }

  #[test]
  fn each_row_shows_its_tracks_and_copy_coverage_at_wide_width() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_two_playlists(&dir);
    let rows = screen_rows_with(&app, 140, 40, draw_playlists_view);
    let inbox = rows.iter().find(|row| row.contains("Inbox")).unwrap();
    assert!(inbox.contains("3 tracks"), "{inbox}");
    assert!(inbox.contains("BC 2/3 SC 0/3 YT 1/3"), "{inbox}");
    let late = rows.iter().find(|row| row.contains("Late")).unwrap();
    assert!(late.contains("1 track"), "{late}");
    assert!(late.contains("BC 0/1 SC 0/1 YT 0/1"), "{late}");
    assert!(rows.iter().any(|row| row.contains(PLAYLISTS_VIEW_HINTS)));
  }

  #[test]
  fn the_list_and_its_hint_fit_a_narrow_view() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_two_playlists(&dir);
    let rows = screen_rows_with(&app, 90, 30, draw_playlists_view);
    assert!(rows.iter().any(|row| row.contains("Inbox")));
    assert!(rows.iter().any(|row| row.contains("BC 2/3")));
    let hint: String = rows.join(" ");
    assert!(hint.contains("[x] Re-scan"), "{hint}");
    assert!(hint.contains("[1] Home"), "{hint}");
  }

  #[test]
  fn the_name_prompt_replaces_the_hint_with_the_typed_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_two_playlists(&dir);
    app.view.input = "Mix".chars().collect();
    app.view.input_context = InputContext::NewPlaylistName;
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    let rows = screen_rows_with(&app, 140, 40, draw_playlists_view);
    assert!(
      rows.iter().any(|row| row.contains("New playlist: Mix_")),
      "{rows:?}"
    );
    assert!(!rows.iter().any(|row| row.contains("[N] New")));
  }

  #[test]
  fn the_rename_prompt_shows_the_name_being_edited_at_narrow_width() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_two_playlists(&dir);
    app.view.playlist_rename_target = Some("Inbox".into());
    app.view.input = "Inbox 2".chars().collect();
    app.view.input_context = InputContext::RenamePlaylist;
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    let rows = screen_rows_with(&app, 90, 30, draw_playlists_view);
    assert!(
      rows
        .iter()
        .any(|row| row.contains("Rename playlist: Inbox 2_")),
      "{rows:?}"
    );
  }
}
