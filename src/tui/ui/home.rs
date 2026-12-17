//! The startup screen: two panes, Playlists and Autoplay Mixes, over the full canvas, with a
//! playing line and one hint line under them.

use crate::core::app::{home_mix_rows, ActiveBlock, App, HomeMixRow, HomeNowPlaying, InputContext};
use crate::core::cross_playlists::CandidateSite;
use crate::core::format::millis_to_minutes;
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Modifier, Style},
  text::{Line, Span, Text},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph},
  Frame,
};
use unicode_width::UnicodeWidthStr;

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
  // The sign-in header is drawn only in builds with the sites it reports.
  let header_height = if cfg!(feature = "youtube") { 1 } else { 0 };
  let [header, body, playing, hint] = area.layout(&Layout::vertical([
    Constraint::Length(header_height),
    Constraint::Min(0),
    Constraint::Length(1),
    Constraint::Length(1),
  ]));
  #[cfg(feature = "youtube")]
  f.render_widget(
    Paragraph::new(sign_in_header(app)).style(app.user_config.theme.base_style()),
    header,
  );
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
      Paragraph::new(format!("{NEW_PLAYLIST_PROMPT}{name}")).style(muted),
      hint,
    );
  } else if let Some(message) = app.status_message() {
    // The status line is the only place a result shows on this screen (playback has no bar
    // of its own), so a played or failed start is said here, in place of the key hints.
    let style = if app.status_message_is_error() {
      Style::default().fg(app.user_config.theme.error_text.into())
    } else {
      muted
    };
    f.render_widget(Paragraph::new(message.to_string()).style(style), hint);
  } else {
    f.render_widget(Paragraph::new(HINT).style(muted), hint);
  }
}

/// The label the new playlist prompt writes before the name.
const NEW_PLAYLIST_PROMPT: &str = "New playlist: ";

/// The text cursor of the new playlist prompt, on its line at the foot of the screen (the hint
/// row `draw_home` leaves last), when the prompt is open.
pub fn prompt_cursor(app: &App, area: Rect) -> Option<(u16, u16)> {
  let prompting = app.get_current_route().active_block == ActiveBlock::Input
    && app.view.input_context == InputContext::NewPlaylistName;
  if !prompting || area.width == 0 || area.height == 0 {
    return None;
  }
  let label = UnicodeWidthStr::width(NEW_PLAYLIST_PROMPT) as u16;
  let row = area.bottom() - 1;
  let column = label.saturating_add(app.view.input_cursor_position);
  Some(((area.x + column).min(area.right().saturating_sub(1)), row))
}

/// The sign-in header: `YT ● SC ● BC ●`, each source in its colour when signed in and dim with
/// a ○ when signed out. The first service signed out names the command that signs it in.
#[cfg(feature = "youtube")]
fn sign_in_header(app: &App) -> Line<'static> {
  use crate::core::theme::source_accent;
  use crate::infra::credentials::Service;
  use ratatui::style::Color;
  let signs = app.sign_ins();
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let services = [
    (
      "YT",
      Service::YouTube,
      signs.youtube,
      source_accent::YOUTUBE_MUSIC,
    ),
    (
      "SC",
      Service::SoundCloud,
      signs.soundcloud,
      source_accent::SOUNDCLOUD,
    ),
    (
      "BC",
      Service::Bandcamp,
      signs.bandcamp,
      source_accent::BANDCAMP,
    ),
  ];
  let mut spans = Vec::new();
  let mut signed_out: Option<Service> = None;
  for (label, service, signed_in, accent) in services {
    if !spans.is_empty() {
      spans.push(Span::raw(" "));
    }
    spans.push(Span::raw(format!("{label} ")));
    if signed_in {
      let accent: Color = accent.into();
      spans.push(Span::styled("●", Style::default().fg(accent)));
    } else {
      spans.push(Span::styled("○", muted));
      signed_out.get_or_insert(service);
    }
  }
  if let Some(service) = signed_out {
    spans.push(Span::styled(
      format!("   webtoken login {}", service.name()),
      muted,
    ));
  }
  Line::from(spans)
}

/// The Playing line: `Playing: [BC] Artist — Title (01:42/02:31)  [Mode: Zero]`, the source
/// tag coloured by its platform.
fn playing_line(now: &HomeNowPlaying) -> Line<'static> {
  let (tag, accent) = match now.site {
    Some(CandidateSite::YouTube) => ("[YT] ", source_accent::YOUTUBE_MUSIC.into()),
    Some(CandidateSite::SoundCloud) => ("[SC] ", source_accent::SOUNDCLOUD.into()),
    Some(CandidateSite::Bandcamp) => ("[BC] ", source_accent::BANDCAMP.into()),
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
    HomeMixRow::Total { theme, .. } => ListItem::new(Text::from(vec![
      Line::from(format!("▶ Total Mix · {theme} (1:1 YT ↔ SC)")),
      Line::from(Span::styled("  YTM + SC", muted)),
    ])),
    HomeMixRow::Platform(mix) => {
      let (tag, accent) = match mix.site {
        CandidateSite::YouTube => ("[YT]", source_accent::YOUTUBE_MUSIC.into()),
        CandidateSite::SoundCloud => ("[SC]", source_accent::SOUNDCLOUD.into()),
        CandidateSite::Bandcamp => ("[BC]", source_accent::BANDCAMP.into()),
      };
      let (state, style) = match mix.load.blocked_reason() {
        Some(reason) => (reason, muted),
        None => match mix.load {
          crate::core::app::MixLoad::Seeded => (String::new(), Style::default().fg(accent)),
          _ => (
            format!("{} tracks", mix.tracks.len()),
            Style::default().fg(accent),
          ),
        },
      };
      let mut text = format!("{tag} {}", mix.name);
      if !mix.subtitle.is_empty() {
        text.push_str(&format!(" — {}", mix.subtitle));
      }
      if !state.is_empty() {
        text.push_str(&format!("  [{state}]"));
      }
      ListItem::new(Span::styled(text, style))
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

#[cfg(test)]
pub(crate) mod snapshot_tests {
  use super::*;
  use crate::core::app::{HomeMixes, PlatformMix};
  use crate::core::cross_playlists::CrossPlaylistSummary;
  use ratatui::{backend::TestBackend, Terminal};

  /// The rows of a screen drawn by `draw` at `width` x `height`.
  pub(crate) fn screen_rows_with(
    app: &App,
    width: u16,
    height: u16,
    draw: impl Fn(&mut Frame<'_>, &App, Rect),
  ) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw(f, app, f.area())).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
      .map(|y| {
        (0..width)
          .filter_map(|x| buffer.cell((x, y)).map(|c| c.symbol().to_string()))
          .collect::<String>()
      })
      .collect()
  }

  pub(crate) fn assert_no_forbidden_words(rows: &[String]) {
    for row in rows {
      let lower = row.to_lowercase();
      assert!(!lower.contains("cross"), "forbidden word in: {row}");
      assert!(!lower.contains("spotify"), "forbidden word in: {row}");
      assert!(!lower.contains("welcome"), "forbidden word in: {row}");
    }
  }

  fn screen_rows(app: &App, width: u16, height: u16) -> Vec<String> {
    screen_rows_with(app, width, height, draw_home)
  }

  #[test]
  fn the_status_line_shows_the_result_of_the_last_action_in_place_of_the_hints() {
    let mut app = app_with_content();
    app.set_status_message("Playing Inbox", 3);
    let rows = screen_rows(&app, 100, 12);
    let last = rows.last().unwrap();
    assert!(last.contains("Playing Inbox"), "{last}");
    assert!(!last.contains("search"), "{last}");
  }

  fn app_with_content() -> App {
    let mut app = App::default();
    app.set_cross_playlists(vec![
      CrossPlaylistSummary {
        name: "Inbox".into(),
        entries: 2,
        copies: Default::default(),
        offline: false,
        offline_bytes: 0,
      },
      CrossPlaylistSummary {
        name: "Late".into(),
        entries: 1,
        copies: Default::default(),
        offline: false,
        offline_bytes: 0,
      },
    ]);
    app.publish_home_mixes(
      0,
      HomeMixes {
        loaded: true,
        themes: vec!["Kygo".into()],
        platform: vec![
          PlatformMix {
            site: CandidateSite::SoundCloud,
            name: "Gold Mix".into(),
            subtitle: "Avicii".into(),
            load: crate::core::app::MixLoad::Seeded,
            tracks: vec![],
          },
          PlatformMix {
            site: CandidateSite::YouTube,
            name: "Lovely Mix".into(),
            subtitle: "Billie".into(),
            load: crate::core::app::MixLoad::Seeded,
            tracks: vec![],
          },
        ],
      },
    );
    app
  }

  #[test]
  fn at_140_columns_the_panes_sit_side_by_side_with_every_mix_row() {
    let rows = screen_rows(&app_with_content(), 140, 40);
    let title_row = rows
      .iter()
      .find(|row| row.contains("Playlists"))
      .expect("the Playlists pane is drawn");
    assert!(title_row.contains("Autoplay Mixes"));
    assert!(rows
      .iter()
      .any(|row| row.contains("▶ Total Mix · Kygo (1:1 YT ↔ SC)")));
    assert!(rows
      .iter()
      .any(|row| row.contains("[SC] Gold Mix — Avicii")));
    assert!(rows
      .iter()
      .any(|row| row.contains("[YT] Lovely Mix — Billie")));
    assert!(rows.iter().any(|row| row.contains("Inbox  2 tracks")));
    assert_no_forbidden_words(&rows);
  }

  #[test]
  fn at_90_columns_the_panes_stack_one_above_the_other() {
    let rows = screen_rows(&app_with_content(), 90, 40);
    let playlists = rows
      .iter()
      .position(|row| row.contains("Playlists"))
      .unwrap();
    let mixes = rows
      .iter()
      .position(|row| row.contains("Autoplay Mixes"))
      .unwrap();
    assert!(playlists < mixes, "Playlists sits above the mixes");
    assert!(!rows[playlists].contains("Autoplay Mixes"));
    assert_no_forbidden_words(&rows);
  }

  #[test]
  fn a_loading_mix_pane_says_so_and_names_no_platform_mix() {
    let mut app = App::default();
    app.set_cross_playlists(vec![]);
    let rows = screen_rows(&app, 140, 40);
    assert!(rows
      .iter()
      .any(|row| row.contains("Loading autoplay mixes")));
    assert!(rows.iter().any(|row| row.contains("▶ Total Mix · Mix 1")));
    assert!(rows
      .iter()
      .any(|row| row.contains("No playlists yet. Press N to create one.")));
    assert_no_forbidden_words(&rows);
  }
}

#[cfg(all(test, feature = "youtube"))]
mod sign_in_header_tests {
  use super::snapshot_tests::screen_rows_with;
  use super::*;
  use crate::core::app::SignIns;
  use crate::core::theme::source_accent;
  use ratatui::{backend::TestBackend, style::Color, Terminal};

  fn header_cells(app: &App) -> (String, Vec<(String, Color)>) {
    let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
    terminal.draw(|f| draw_home(f, app, f.area())).unwrap();
    let buffer = terminal.backend().buffer();
    let row: Vec<(String, Color)> = (0..100)
      .filter_map(|x| buffer.cell((x, 0)))
      .map(|cell| (cell.symbol().to_string(), cell.fg))
      .collect();
    let text = row.iter().map(|(symbol, _)| symbol.as_str()).collect();
    (text, row)
  }

  #[test]
  fn the_header_shows_each_source_coloured_when_signed_in() {
    let mut app = App::default();
    app.set_sign_ins(SignIns {
      youtube: true,
      soundcloud: true,
      bandcamp: true,
    });
    let (text, cells) = header_cells(&app);
    assert!(text.contains("YT ● SC ● BC ●"), "{text}");
    let dot_colour = |symbol: &str| {
      cells
        .iter()
        .find(|(s, _)| s == symbol)
        .map(|(_, fg)| *fg)
        .unwrap()
    };
    let expected: Color = source_accent::YOUTUBE_MUSIC.into();
    assert_eq!(dot_colour("●"), expected);
    assert!(!text.contains("webtoken login"), "{text}");
  }

  #[test]
  fn a_source_signed_out_is_dim_and_the_header_names_its_sign_in_command() {
    let mut app = App::default();
    app.set_sign_ins(SignIns {
      youtube: false,
      soundcloud: true,
      bandcamp: true,
    });
    let (text, cells) = header_cells(&app);
    assert!(text.contains("YT ○ SC ● BC ●"), "{text}");
    assert!(text.contains("webtoken login youtube"), "{text}");
    let hollow = cells
      .iter()
      .find(|(s, _)| s == "○")
      .map(|(_, fg)| *fg)
      .unwrap();
    let muted: Color = app.user_config.theme.inactive.into();
    assert_eq!(hollow, muted);
    // The header takes the top row; the Playlists pane sits below it.
    let rows = screen_rows_with(&app, 100, 12, draw_home);
    assert!(rows[0].starts_with("YT ○"), "{}", rows[0]);
  }
}

#[cfg(test)]
mod prompt_tests {
  use super::*;
  use crate::core::app::{ActiveBlock, App, InputContext};
  use ratatui::{backend::TestBackend, Terminal};

  #[test]
  fn the_new_playlist_prompt_is_one_line_at_the_foot_with_its_cursor() {
    let mut app = App::default();
    app.view.input = "Mix".chars().collect();
    app.view.input_cursor_position = 3;
    app.view.input_context = InputContext::NewPlaylistName;
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    let area = Rect::new(0, 0, 100, 20);
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    terminal.draw(|f| draw_home(f, &app, area)).unwrap();
    let buffer = terminal.backend().buffer();
    let foot: String = (0..100).map(|x| buffer[(x, 19)].symbol()).collect();
    assert!(foot.starts_with("New playlist: Mix"), "{foot}");
    assert_eq!(prompt_cursor(&app, area), Some((14 + 3, 19)));
    app.set_current_route_state(Some(ActiveBlock::Home), Some(ActiveBlock::Home));
    assert_eq!(prompt_cursor(&app, area), None);
  }
}
