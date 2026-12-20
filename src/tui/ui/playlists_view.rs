//! The Playlists view (key 5): every Playlist with its track count and copy coverage, the name
//! prompt when a playlist is being created or renamed, and the keys under it.

use crate::core::app::{ActiveBlock, App, ClickTarget, InputContext, SearchCollection};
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
  "[Enter] Play [s] Shuffle [i] Open [c] New [I] Import [E] Rename [D] Delete [O] Offline [x] Re-scan [1] Home";

/// A byte count as the row shows it: whole megabytes, or gigabytes with a decimal.
pub fn human_size(bytes: u64) -> String {
  const MB: u64 = 1024 * 1024;
  const GB: u64 = 1024 * MB;
  if bytes >= GB {
    format!("{:.1} GB", bytes as f64 / GB as f64)
  } else if bytes >= MB {
    format!("{} MB", bytes / MB)
  } else {
    format!("{} KB", bytes / 1024)
  }
}

/// The hint line while the import prompt is open.
pub const IMPORT_HINTS: &str = "[Enter] Import [Tab] Address / your playlists [Esc] Cancel";

/// The address line's placeholder while nothing is typed.
const IMPORT_PLACEHOLDER: &str = "paste a YouTube Music, SoundCloud or Bandcamp playlist address";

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

/// Whether the import prompt is open on this view.
fn importing(app: &App) -> bool {
  app.get_current_route().active_block == ActiveBlock::Input
    && app.view.input_context == InputContext::ImportPlaylist
}

/// One picked playlist's row: its name, its artist when it has one, and its track count.
fn import_row_line(list: &SearchCollection) -> String {
  let mut line = list.title.clone();
  if !list.artist.is_empty() {
    line.push_str("   ");
    line.push_str(&list.artist);
  }
  if let Some(count) = list.track_count {
    line.push_str(&format!("   {count} tracks"));
  }
  line
}

/// The import prompt: the address line above, the picker of the signed-in accounts' playlists
/// below it, and the hint for the prompt.
fn draw_import(f: &mut Frame<'_>, app: &App, list_area: Rect, hint_area: Rect) {
  let active = Style::default().fg(app.user_config.theme.active.into());
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let on_list = app.view.import_on_list;
  let [prompt_area, error_area, picker_area] = Layout::vertical([
    Constraint::Length(3),
    Constraint::Length(1),
    Constraint::Min(3),
  ])
  .areas(list_area);
  // The reason the last Enter refused, under the address line, in red until typing clears it.
  if let Some(reason) = &app.import_picker().error {
    f.render_widget(
      Paragraph::new(Line::styled(
        reason.clone(),
        Style::default().fg(Color::Red),
      )),
      error_area,
    );
  }

  let typed: String = app.view.input.iter().collect();
  let address = if typed.is_empty() {
    Line::styled(IMPORT_PLACEHOLDER, muted)
  } else {
    Line::from(format!("{typed}_"))
  };
  let address_border = if on_list { muted } else { active };
  f.render_widget(
    Paragraph::new(address).block(
      Block::default()
        .title(Span::styled(
          " Import a playlist ",
          address_border.add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(address_border)
        .style(app.user_config.theme.base_style()),
    ),
    prompt_area,
  );

  let picker = app.import_picker();
  let mut items: Vec<ListItem> = picker
    .rows
    .iter()
    .map(|list| ListItem::new(import_row_line(list)))
    .collect();
  if picker.loading {
    items.push(ListItem::new(Line::styled(
      "Loading your playlists…",
      muted,
    )));
  }
  for note in &picker.notes {
    items.push(ListItem::new(Line::styled(note.clone(), muted)));
  }
  let picker_border = if on_list { active } else { muted };
  let list = List::new(items)
    .block(
      Block::default()
        .title(Span::styled(
          " Your playlists ",
          picker_border.add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(picker_border)
        .style(app.user_config.theme.base_style()),
    )
    .highlight_style(
      Style::default()
        .fg(app.user_config.theme.selected.into())
        .add_modifier(Modifier::REVERSED),
    )
    .highlight_symbol("> ");
  let selected =
    (on_list && !picker.rows.is_empty()).then(|| app.view.import_cursor.min(picker.rows.len() - 1));
  let mut state = ListState::default().with_selected(selected);
  f.render_stateful_widget(list, picker_area, &mut state);

  f.render_widget(
    Paragraph::new(IMPORT_HINTS)
      .style(muted)
      .wrap(Wrap { trim: false }),
    hint_area,
  );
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
  let active = Style::default().fg(app.user_config.theme.active.into());
  let job = app.offline_job(&list.name);
  match job.filter(|job| job.running) {
    Some(job) => spans.push(Span::styled(
      format!("  ⇣ {}/{}", job.done, job.total),
      active,
    )),
    None if list.offline => {
      spans.push(Span::styled(
        format!("  ● {}", human_size(list.offline_bytes)),
        active,
      ));
      if let Some(failed) = job.map(|job| job.failed).filter(|failed| *failed > 0) {
        spans.push(Span::styled(format!("  ⚠ {failed} failed"), muted));
      }
    }
    None => {}
  }
  if app.copy_lookups_running_in(&list.name) {
    spans.push(Span::styled("  ⟳", muted));
  }
  Line::from(spans)
}

pub fn draw_playlists_view(f: &mut Frame<'_>, app: &App, area: Rect) {
  // The hint wraps onto a second line on a narrow view rather than losing its last keys.
  let status = super::util::bottom_status_text(app);
  let hint_rows = if status.is_some() || area.width as usize >= PLAYLISTS_VIEW_HINTS.chars().count()
  {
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
  if importing(app) {
    draw_import(f, app, list_area, hint_area);
    return;
  }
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
  } else if let Some((msg, is_error)) = status {
    let style = if is_error {
      Style::default().fg(app.user_config.theme.error_text.into())
    } else {
      active
    };
    f.render_widget(
      Paragraph::new(msg).style(style).wrap(Wrap { trim: false }),
      hint_area,
    );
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
      local_path: None,
    }
  }

  fn copy(uri: &str) -> Option<Candidate> {
    Some(Candidate {
      uri: uri.into(),
      verified: false,
      streamable: None,
      evidence: None,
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

  /// The Playlists view with "Inbox" set offline at `bytes` on disk, and nothing running.
  fn offline_inbox(dir: &tempfile::TempDir, bytes: u64) -> App {
    let mut app = app_with_two_playlists(dir);
    let mut summaries = app.cross_playlists().to_vec();
    summaries[0].offline = true;
    summaries[0].offline_bytes = bytes;
    app.set_cross_playlists(summaries);
    app
  }

  #[test]
  fn an_offline_playlist_shows_its_mark_and_the_size_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let app = offline_inbox(&dir, 412 * 1024 * 1024);
    for (width, height) in [(140, 40), (90, 30)] {
      let rows = screen_rows_with(&app, width, height, draw_playlists_view);
      let inbox = rows.iter().find(|row| row.contains("Inbox")).unwrap();
      assert!(inbox.contains("● 412 MB"), "{width}x{height}: {inbox}");
      assert!(!inbox.contains("⇣"), "{width}x{height}: {inbox}");
    }
  }

  #[test]
  fn a_running_download_shows_its_progress_in_place_of_the_mark() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = offline_inbox(&dir, 0);
    assert!(app.begin_offline_job("Inbox", 12, 24));
    for (width, height) in [(140, 40), (90, 30)] {
      let rows = screen_rows_with(&app, width, height, draw_playlists_view);
      let inbox = rows.iter().find(|row| row.contains("Inbox")).unwrap();
      assert!(inbox.contains("⇣ 12/24"), "{width}x{height}: {inbox}");
      assert!(!inbox.contains("●"), "{width}x{height}: {inbox}");
    }
  }

  #[test]
  fn a_finished_download_with_failures_says_how_many_failed() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = offline_inbox(&dir, 3 * 1024 * 1024);
    assert!(app.begin_offline_job("Inbox", 0, 3));
    app.finish_offline_job("Inbox", 2);
    // Finishing reloads the file, which does not yet mark the playlist offline in this test.
    let mut summaries = app.cross_playlists().to_vec();
    summaries[0].offline = true;
    summaries[0].offline_bytes = 3 * 1024 * 1024;
    app.set_cross_playlists(summaries);
    for (width, height) in [(140, 40), (90, 30)] {
      let rows = screen_rows_with(&app, width, height, draw_playlists_view);
      let inbox = rows.iter().find(|row| row.contains("Inbox")).unwrap();
      assert!(inbox.contains("● 3 MB"), "{width}x{height}: {inbox}");
      assert!(inbox.contains("⚠ 2 failed"), "{width}x{height}: {inbox}");
    }
  }

  #[test]
  fn sizes_read_in_megabytes_and_gigabytes() {
    assert_eq!(human_size(412 * 1024 * 1024), "412 MB");
    assert_eq!(human_size(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    assert_eq!(human_size(900 * 1024), "900 KB");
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

  /// The Playlists view with the import prompt open and a picker of two playlists and a note.
  fn app_with_import_picker(dir: &tempfile::TempDir) -> App {
    let mut app = app_with_two_playlists(dir);
    app.view.input_context = InputContext::ImportPlaylist;
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    app.begin_import_prompt();
    let generation = app.import_picker().generation;
    app.set_import_picker(
      generation,
      vec![
        SearchCollection {
          site: crate::core::app::SearchSite::SoundCloud,
          title: "Lofi Set".into(),
          artist: "someone".into(),
          track_count: Some(12),
          url: "https://soundcloud.com/someone/sets/lofi-set".into(),
        },
        SearchCollection {
          site: crate::core::app::SearchSite::YouTubeMusic,
          title: "Road Trip".into(),
          artist: String::new(),
          track_count: None,
          url: "https://music.youtube.com/playlist?list=PL1".into(),
        },
      ],
      vec!["sign in: webtoken login youtube".into()],
    );
    app
  }

  #[test]
  fn the_import_prompt_shows_the_address_line_the_picker_and_its_keys_at_wide_width() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_import_picker(&dir);
    let rows = screen_rows_with(&app, 140, 40, draw_playlists_view);
    assert!(
      rows.iter().any(|row| row.contains("Import a playlist")),
      "{rows:?}"
    );
    assert!(
      rows
        .iter()
        .any(|row| row.contains("Lofi Set   someone   12 tracks")),
      "{rows:?}"
    );
    assert!(rows.iter().any(|row| row.contains("Road Trip")), "{rows:?}");
    assert!(
      rows
        .iter()
        .any(|row| row.contains("sign in: webtoken login youtube")),
      "{rows:?}"
    );
    assert!(
      rows.iter().any(|row| row.contains(IMPORT_HINTS)),
      "{rows:?}"
    );
    assert!(!rows.iter().any(|row| row.contains("[N] New")), "{rows:?}");
  }

  #[test]
  fn a_refused_address_shows_its_reason_under_the_address_line_at_both_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_import_picker(&dir);
    app.set_import_error("not a playlist URL I can import: https://example.com/x".into());
    for (width, height) in [(140, 40), (90, 30)] {
      let rows = screen_rows_with(&app, width, height, draw_playlists_view);
      assert!(
        rows
          .iter()
          .any(|row| row.contains("not a playlist URL I can import: https://example.com/x")),
        "{width}x{height}: {rows:?}"
      );
      assert!(rows.iter().any(|row| row.contains("Import a playlist")));
    }
  }

  #[test]
  fn the_import_prompt_fits_a_narrow_view_and_shows_the_typed_address() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_import_picker(&dir);
    app.view.input = "https://band.bandcamp.com/album/x".chars().collect();
    let rows = screen_rows_with(&app, 90, 30, draw_playlists_view);
    assert!(
      rows
        .iter()
        .any(|row| row.contains("https://band.bandcamp.com/album/x_")),
      "{rows:?}"
    );
    assert!(rows.iter().any(|row| row.contains("Road Trip")), "{rows:?}");
    let hint = rows.join(" ");
    assert!(hint.contains("[Enter] Import"), "{hint}");
    assert!(hint.contains("[Esc] Cancel"), "{hint}");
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
