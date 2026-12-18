//! The startup screen: four cards over the full canvas. Now playing and Autoplay Mixes sit on
//! top, Top playlists and Recently played under them; narrow terminals stack the cards. One hint
//! line under them names the keys of the focused card.

use crate::core::app::{
  home_mix_rows, ActiveBlock, App, ClickTarget, HomeMixRow, InputContext, TOP_PLAYLISTS_CARD,
};
use crate::core::cross_playlists::{candidate_site_for_uri, CandidateSite};
use crate::core::format::millis_to_minutes;
use crate::core::theme::source_accent;
use crate::tui::theme::ThemeExt;
use crate::tui::ui::click_regions;
use crate::tui::ui::player_view::{player_facts, PlayerFacts};
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span, Text},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph},
  Frame,
};
use unicode_width::UnicodeWidthStr;

/// At this width or more the cards form a 2×2 grid; below it they stack.
pub const HOME_SIDE_BY_SIDE_MIN_WIDTH: u16 = 115;

/// The Now playing card's index in `app.view.home_cursor` and `app.view.home_card`.
pub const NOW_PLAYING_CARD: usize = 0;
/// The Autoplay Mixes card's index.
pub const MIXES_PANE: usize = 1;
/// The Top playlists card's index (shared with the Playlists view's cursor).
pub const PLAYLISTS_PANE: usize = TOP_PLAYLISTS_CARD;
/// The Recently played card's index.
pub const RECENT_CARD: usize = 3;

/// How many cards there are, in focus order.
pub const HOME_CARDS: usize = 4;

/// The Now playing card's height when the cards stack: its three lines and the border.
const NOW_PLAYING_STACKED_HEIGHT: u16 = 5;

/// The keys shown on the hint line, per focused card.
const HINTS: [&str; HOME_CARDS] = [
  "Tab/h/l card  Enter open the Player view  w playlist  N new playlist",
  "Tab/h/l card  j/k move  Enter play  v preview  e engine  Ctrl+r refresh  N new playlist",
  "Tab/h/l card  j/k move  Enter play  s shuffle  i detail  v preview  D delete  N new playlist",
  "Tab/h/l card  j/k move  Enter play  a queue  w playlist  i preview  N new playlist",
];

pub fn draw_home(f: &mut Frame<'_>, app: &App, area: Rect) {
  let facts = player_facts(app);
  render_home(f, app, &facts, area);
}

/// Draws the startup screen with the Player view's facts for the Now playing card. A plain
/// function of its inputs, so tests can render any state.
pub(crate) fn render_home(f: &mut Frame<'_>, app: &App, facts: &PlayerFacts, area: Rect) {
  // The sign-in header is drawn only in builds with the sites it reports.
  let header_height = if cfg!(feature = "youtube") { 1 } else { 0 };
  let [_header, body, hint] = area.layout(&Layout::vertical([
    Constraint::Length(header_height),
    Constraint::Min(0),
    Constraint::Length(1),
  ]));
  #[cfg(feature = "youtube")]
  f.render_widget(
    Paragraph::new(sign_in_header(app)).style(app.user_config.theme.base_style()),
    _header,
  );
  let [now, mixes, playlists, recent] = card_areas(body, f.area().width);
  for (card, rect) in [now, mixes, playlists, recent].into_iter().enumerate() {
    click_regions::record(app, rect, ClickTarget::HomeCard(card));
  }
  draw_now_playing_card(f, app, facts, now);
  draw_mixes_pane(f, app, mixes);
  draw_playlists_pane(f, app, playlists);
  draw_recent_card(f, app, recent);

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
    let card = app.view.home_card.min(HOME_CARDS - 1);
    f.render_widget(Paragraph::new(HINTS[card]).style(muted), hint);
  }
}

/// The four cards' areas, in card order. Wide terminals show the 2×2 grid: Now playing and
/// Autoplay Mixes over Top playlists and Recently played. Narrower ones stack the cards, the
/// Now playing card at its compact height.
fn card_areas(body: Rect, width: u16) -> [Rect; HOME_CARDS] {
  if width >= HOME_SIDE_BY_SIDE_MIN_WIDTH {
    let [top, bottom]: [Rect; 2] = body.layout(&Layout::vertical([Constraint::Ratio(1, 2); 2]));
    let [now, mixes]: [Rect; 2] = top.layout(&Layout::horizontal([Constraint::Ratio(1, 2); 2]));
    let [playlists, recent]: [Rect; 2] =
      bottom.layout(&Layout::horizontal([Constraint::Ratio(1, 2); 2]));
    [now, mixes, playlists, recent]
  } else {
    let [now, rest]: [Rect; 2] = body.layout(&Layout::vertical([
      Constraint::Length(NOW_PLAYING_STACKED_HEIGHT),
      Constraint::Min(0),
    ]));
    let [mixes, playlists, recent]: [Rect; 3] =
      rest.layout(&Layout::vertical([Constraint::Ratio(1, 3); 3]));
    [now, mixes, playlists, recent]
  }
}

/// The source tag and its colour: `[YT]`, `[SC]` or `[BC]` in the platform's colour, nothing
/// for a track from no known platform.
fn source_tag(site: Option<CandidateSite>) -> (&'static str, Color) {
  match site {
    Some(CandidateSite::YouTube) => ("[YT] ", source_accent::YOUTUBE_MUSIC.into()),
    Some(CandidateSite::SoundCloud) => ("[SC] ", source_accent::SOUNDCLOUD.into()),
    Some(CandidateSite::Bandcamp) => ("[BC] ", source_accent::BANDCAMP.into()),
    None => ("", Color::Reset),
  }
}

/// The Now playing card: the track with its source badge, its progress and mode, and where it
/// comes from. "Nothing playing" when no track plays. Enter opens the Player view.
fn draw_now_playing_card(f: &mut Frame<'_>, app: &App, facts: &PlayerFacts, area: Rect) {
  let focused = pane_focused(app, NOW_PLAYING_CARD);
  let block = pane_block(app, " Now playing ", focused);
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let Some(track) = facts.track.as_ref() else {
    f.render_widget(
      Paragraph::new("Nothing playing").style(muted).block(block),
      area,
    );
    return;
  };
  let (tag, accent) = source_tag(track.site);
  let position = millis_to_minutes(track.position_ms.unwrap_or(0));
  let total = millis_to_minutes(u128::from(track.duration_ms));
  let mut lines = vec![
    Line::from(Span::styled(
      format!("{tag}{} — {}", track.artists, track.title),
      Style::default().fg(accent).add_modifier(Modifier::BOLD),
    )),
    Line::from(format!("{position}/{total}  [Mode: {}]", facts.mode)),
  ];
  if let Some(from) = facts.from.as_ref() {
    lines.push(Line::from(Span::styled(from.clone(), muted)));
  }
  f.render_widget(
    Paragraph::new(lines)
      .style(app.user_config.theme.base_style())
      .block(block),
    area,
  );
}

/// The Recently played card: the latest listens, newest first, with their source badges.
fn draw_recent_card(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = pane_focused(app, RECENT_CARD);
  let block = pane_block(app, " Recently played ", focused);
  let muted = Style::default().fg(app.user_config.theme.inactive.into());
  let recent = app.home_recent_listens();
  if recent.is_empty() {
    f.render_widget(
      Paragraph::new("No history yet").style(muted).block(block),
      area,
    );
    return;
  }
  let items: Vec<ListItem> = recent
    .iter()
    .map(|listen| {
      let site = listen.item_uri.as_deref().and_then(candidate_site_for_uri);
      let (tag, accent) = source_tag(site);
      ListItem::new(Span::styled(
        format!("{tag}{} — {}", listen.artists.join(", "), listen.title),
        Style::default().fg(accent),
      ))
    })
    .collect();
  let selected = app.view.home_cursor[RECENT_CARD].min(recent.len() - 1);
  let inner = block.inner(area);
  let targets: Vec<Option<ClickTarget>> = (0..recent.len())
    .map(|row| {
      Some(ClickTarget::HomeRow {
        card: RECENT_CARD,
        row,
      })
    })
    .collect();
  let list = List::new(items)
    .block(block)
    .highlight_style(highlight_style(app, focused))
    .highlight_symbol(if focused { "> " } else { "  " });
  let mut state = ListState::default().with_selected(Some(selected));
  f.render_stateful_widget(list, area, &mut state);
  click_regions::record_list_rows(app, inner, state.offset(), &targets);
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
  app.view.home_card == pane && app.get_current_route().active_block == ActiveBlock::Home
}

/// The Top playlists card: every local playlist, most listened first, with its track count and
/// its listen count. The cursor is a playlist's file index; the highlight sits on its row.
fn draw_playlists_pane(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = pane_focused(app, PLAYLISTS_PANE);
  let block = pane_block(app, " Top playlists ", focused);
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
  let order = app.home_top_playlist_order();
  let items: Vec<ListItem> = order
    .iter()
    .map(|&index| {
      let list = &playlists[index];
      let tracks = if list.entries == 1 {
        "1 track".to_string()
      } else {
        format!("{} tracks", list.entries)
      };
      let plays = app.home_playlist_plays(&list.name);
      let listens = if plays == 1 {
        "1 play".to_string()
      } else {
        format!("{plays} plays")
      };
      ListItem::new(format!("{}  {tracks}  {listens}", list.name))
    })
    .collect();
  let cursor = app.view.home_cursor[PLAYLISTS_PANE];
  let selected = order.iter().position(|&index| index == cursor).unwrap_or(0);
  let inner = block.inner(area);
  let targets: Vec<Option<ClickTarget>> = order
    .iter()
    .map(|&index| {
      Some(ClickTarget::HomeRow {
        card: PLAYLISTS_PANE,
        row: index,
      })
    })
    .collect();
  let list = List::new(items)
    .block(block)
    .highlight_style(highlight_style(app, focused))
    .highlight_symbol(if focused { "> " } else { "  " });
  let mut state = ListState::default().with_selected(Some(selected));
  f.render_stateful_widget(list, area, &mut state);
  click_regions::record_list_rows(app, inner, state.offset(), &targets);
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
      // The name keeps the platform accent whatever the load; only the bracketed state is
      // muted (a sign-in hint or a loading note) or the error colour (a failure).
      let accent_style = Style::default().fg(accent);
      let (state, state_style) = match mix.load.blocked_reason() {
        Some(reason) => {
          let style = if matches!(mix.load, crate::core::app::MixLoad::Failed(_)) {
            Style::default().fg(app.user_config.theme.error_text.into())
          } else {
            muted
          };
          (reason, style)
        }
        None => match mix.load {
          crate::core::app::MixLoad::Seeded => (String::new(), accent_style),
          _ => (format!("{} tracks", mix.tracks.len()), accent_style),
        },
      };
      let mut text = format!("{tag} {}", mix.name);
      if !mix.subtitle.is_empty() {
        text.push_str(&format!(" — {}", mix.subtitle));
      }
      let mut spans = vec![Span::styled(text, accent_style)];
      if !state.is_empty() {
        spans.push(Span::styled(format!("  [{state}]"), state_style));
      }
      ListItem::new(Line::from(spans))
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
  use crate::tui::ui::player_view::{PlayerFacts, ShownTrack};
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

  /// The Player view's facts for a SoundCloud track playing from the Late Focus playlist.
  fn playing_facts() -> PlayerFacts {
    PlayerFacts {
      preview: false,
      track: Some(ShownTrack {
        title: "Airglow Fires".into(),
        artists: "Lone".into(),
        album: "Dusk".into(),
        duration_ms: 151_000,
        uri: Some("soundcloud:airglow".into()),
        site: Some(CandidateSite::SoundCloud),
        playing: true,
        is_playing: true,
        position_ms: Some(102_000),
      }),
      copies: Vec::new(),
      in_playlists: Vec::new(),
      up_next: Vec::new(),
      from: Some("from Playlist: Late Focus".into()),
      like: None,
      mode: "Zero",
      engine: "1:1 YT ↔ SC",
      repeat: "off",
      volume: 70,
      last_error: None,
      sample_elapsed_secs: None,
    }
  }

  fn nothing_playing_facts() -> PlayerFacts {
    PlayerFacts {
      track: None,
      from: None,
      ..playing_facts()
    }
  }

  fn render_with(app: &App, facts: &PlayerFacts, width: u16, height: u16) -> Vec<String> {
    screen_rows_with(app, width, height, |f, app, area| {
      render_home(f, app, facts, area)
    })
  }

  #[test]
  fn the_now_playing_card_shows_the_track_its_badge_and_its_origin_at_140_columns() {
    let rows = render_with(&app_with_content(), &playing_facts(), 140, 40);
    assert!(
      rows.iter().any(|row| row.contains("Now playing")),
      "{rows:#?}"
    );
    assert!(
      rows
        .iter()
        .any(|row| row.contains("[SC] Lone — Airglow Fires")),
      "{rows:#?}"
    );
    assert!(rows.iter().any(|row| row.contains("[Mode: Zero]")));
    assert!(rows
      .iter()
      .any(|row| row.contains("from Playlist: Late Focus")));
    assert_no_forbidden_words(&rows);
  }

  #[test]
  fn the_now_playing_card_stacks_compact_at_90_columns() {
    let rows = render_with(&app_with_content(), &playing_facts(), 90, 30);
    let title = rows
      .iter()
      .position(|row| row.contains("Now playing"))
      .expect("the Now playing card is drawn");
    let mixes = rows
      .iter()
      .position(|row| row.contains("Autoplay Mixes"))
      .unwrap();
    assert!(title < mixes, "Now playing sits above the mixes");
    assert!(rows
      .iter()
      .any(|row| row.contains("[SC] Lone — Airglow Fires")));
    assert_no_forbidden_words(&rows);
  }

  #[test]
  fn nothing_playing_says_so_at_both_sizes() {
    for (width, height) in [(140, 40), (90, 30)] {
      let rows = render_with(&app_with_content(), &nothing_playing_facts(), width, height);
      assert!(
        rows.iter().any(|row| row.contains("Nothing playing")),
        "{width}x{height}: {rows:#?}"
      );
    }
  }

  #[test]
  fn the_recently_played_card_says_no_history_yet_when_nothing_was_played() {
    let rows = render_with(&app_with_content(), &nothing_playing_facts(), 140, 40);
    assert!(rows.iter().any(|row| row.contains("No history yet")));
  }

  #[test]
  fn the_recently_played_card_lists_the_newest_listen_first() {
    let mut app = app_with_content();
    app.set_home_listens(vec![
      crate::core::app::listen_for_tests("Older", "Artist", Some("youtube:old")),
      crate::core::app::listen_for_tests("Newer", "Artist", Some("soundcloud:new")),
    ]);
    let rows = render_with(&app, &nothing_playing_facts(), 140, 40);
    let newer = rows
      .iter()
      .position(|row| row.contains("[SC] Artist — Newer"));
    let older = rows
      .iter()
      .position(|row| row.contains("[YT] Artist — Older"));
    assert!(newer.is_some() && older.is_some(), "{rows:#?}");
    assert!(newer < older, "the newest listen is listed first");
  }

  #[test]
  fn at_140_columns_the_cards_form_a_grid_with_every_mix_row() {
    let rows = screen_rows(&app_with_content(), 140, 40);
    let title_row = rows
      .iter()
      .find(|row| row.contains("Autoplay Mixes"))
      .expect("the Autoplay Mixes card is drawn");
    assert!(title_row.contains("Now playing"));
    assert!(rows.iter().any(|row| row.contains("Top playlists")));
    assert!(rows.iter().any(|row| row.contains("Recently played")));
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
  fn at_90_columns_the_cards_stack_in_order() {
    let rows = screen_rows(&app_with_content(), 90, 40);
    let mixes = rows
      .iter()
      .position(|row| row.contains("Autoplay Mixes"))
      .unwrap();
    let playlists = rows
      .iter()
      .position(|row| row.contains("Top playlists"))
      .unwrap();
    let recent = rows
      .iter()
      .position(|row| row.contains("Recently played"))
      .unwrap();
    assert!(mixes < playlists, "the mixes card sits above Top playlists");
    assert!(
      playlists < recent,
      "Top playlists sits above Recently played"
    );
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

#[cfg(test)]
mod mix_row_colour_tests {
  use super::*;
  use crate::core::app::{HomeMixes, MixLoad, PlatformMix};
  use crate::core::cross_playlists::CandidateSite;
  use ratatui::{backend::TestBackend, style::Color, Terminal};

  /// The foreground colour of each cell of the first screen row that contains `needle`,
  /// keyed by the column where `needle` starts.
  fn colour_at_needle(app: &App, needle: &str) -> Option<(Color, Vec<(String, Color)>)> {
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
      .draw(|f| draw_mixes_pane(f, app, f.area()))
      .unwrap();
    let buffer = terminal.backend().buffer();
    for y in 0..30u16 {
      let cells: Vec<(String, Color)> = (0..100u16)
        .filter_map(|x| buffer.cell((x, y)))
        .map(|cell| (cell.symbol().to_string(), cell.fg))
        .collect();
      let line: String = cells.iter().map(|(s, _)| s.as_str()).collect();
      if let Some(byte) = line.find(needle) {
        let column = line[..byte].chars().count();
        return Some((cells[column].1, cells));
      }
    }
    None
  }

  #[test]
  fn a_failed_soundcloud_row_keeps_the_soundcloud_accent_on_its_tag() {
    let mut app = App::default();
    let generation = app.begin_home_mixes_load();
    app.publish_home_mixes(
      generation,
      HomeMixes {
        loaded: true,
        themes: Vec::new(),
        platform: vec![PlatformMix {
          site: CandidateSite::SoundCloud,
          name: "Related tracks: Morphology".to_string(),
          subtitle: String::new(),
          load: MixLoad::Failed("the mix has no tracks".to_string()),
          tracks: Vec::new(),
        }],
      },
    );
    let accent: Color = source_accent::SOUNDCLOUD.into();
    let error: Color = app.user_config.theme.error_text.into();
    let (_, cells) = colour_at_needle(&app, "[SC]").expect("the SoundCloud row is drawn");
    let tag_colour = |cells: &[(String, Color)], needle: &str| {
      let line: String = cells.iter().map(|(s, _)| s.as_str()).collect();
      let column = line
        .find(needle)
        .map(|b| line[..b].chars().count())
        .unwrap();
      cells[column + 1].1
    };
    assert_eq!(tag_colour(&cells, "[SC]"), accent);
    assert_eq!(tag_colour(&cells, "Related"), accent);
    assert_eq!(tag_colour(&cells, "failed"), error);
  }
}
