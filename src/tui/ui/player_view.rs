//! The Player view (key 4): the playing track, or a track another screen previewed, with its
//! cover, the copies it has on each platform, the Playlists that hold it, what plays next, the
//! mode and the last playback error. Wide terminals put the cover left of the text; narrower ones
//! stack the text under a strip in the source's colour.

use crate::core::app::{App, ClickTarget, COPY_SITES, SAMPLE_SECONDS};
use crate::core::cross_playlists::{candidate_site_for_uri, playlists_holding, CandidateSite};
use crate::core::engine::Origin;
use crate::core::format::millis_to_minutes;
use crate::core::theme::source_accent;
use crate::infra::media_metadata::current_playback_snapshot;
use crate::infra::queue::RepeatMode;
use crate::tui::theme::EmphasisExt;
use crate::tui::ui::click_regions;
use ratatui::{
  layout::{Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, Paragraph, Wrap},
  Frame,
};

/// The width from which the cover sits beside the text.
const WIDE_FROM: u16 = 115;
/// The label column width of the detail rows.
const LABEL_WIDTH: usize = 13;

/// One track as the Player view shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShownTrack {
  pub title: String,
  pub artists: String,
  pub album: String,
  pub duration_ms: u64,
  pub uri: Option<String>,
  pub site: Option<CandidateSite>,
  /// Whether this track is the one playing now (a preview of another track is not).
  pub playing: bool,
  pub is_playing: bool,
  pub position_ms: Option<u128>,
}

/// One platform's copy of the shown track: whether it exists, and whether it is the one playing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CopyMark {
  pub site: CandidateSite,
  pub present: bool,
  pub playing: bool,
  /// Whether the copies row's cursor is on it.
  pub focused: bool,
}

/// Everything the Player view shows, read from the app in one place.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlayerFacts {
  /// Whether a preview is open, so the shown track is not the playing one.
  pub preview: bool,
  pub track: Option<ShownTrack>,
  /// Bandcamp, SoundCloud, YouTube, in that order.
  pub copies: Vec<CopyMark>,
  pub in_playlists: Vec<String>,
  /// The ♥ line for the last like of the shown track, when there was one.
  pub like: Option<String>,
  pub up_next: Vec<(CandidateSite, String)>,
  pub from: Option<String>,
  pub mode: &'static str,
  pub engine: &'static str,
  pub repeat: &'static str,
  pub volume: u8,
  pub last_error: Option<String>,
  /// The seconds the running sample has played, when a sample runs.
  pub sample_elapsed_secs: Option<u64>,
}

/// Reads what the Player view shows from the app.
pub(crate) fn player_facts(app: &App) -> PlayerFacts {
  let strings = &app.strings().screens;
  let snapshot = current_playback_snapshot(app);
  let playing_uri = snapshot.as_ref().and_then(|s| s.item_uri.clone());
  let is_playing_now = snapshot.as_ref().is_some_and(|s| s.is_playing);

  let track = match app.player_preview() {
    Some(preview) => {
      let playing = preview.uri.is_some() && preview.uri == playing_uri;
      Some(ShownTrack {
        title: preview.name.clone(),
        artists: preview.artists.join(", "),
        album: preview.album.clone(),
        duration_ms: preview.duration_ms,
        uri: preview.uri.clone(),
        site: preview.uri.as_deref().and_then(candidate_site_for_uri),
        playing,
        is_playing: playing && is_playing_now,
        position_ms: playing.then(|| app.playback_position_ms()).flatten(),
      })
    }
    None => snapshot.as_ref().map(|s| ShownTrack {
      title: s.metadata.title.clone(),
      artists: s.primary_artist(),
      album: s.metadata.album.clone(),
      duration_ms: u64::from(s.metadata.duration_ms),
      uri: s.item_uri.clone(),
      site: s.item_uri.as_deref().and_then(candidate_site_for_uri),
      playing: true,
      is_playing: s.is_playing,
      position_ms: app.playback_position_ms(),
    }),
  };

  let cross = app.cross_file();
  let shown_uri = track.as_ref().and_then(|t| t.uri.clone());
  let own = app.player_copies();
  let focus = app.player_copy_focus().map(|(site, _)| site);
  let mark = |site: CandidateSite| {
    let copy = own.iter().find(|(found, _)| *found == site);
    CopyMark {
      site,
      present: copy.is_some(),
      playing: copy.is_some_and(|(_, uri)| playing_uri.as_ref() == Some(uri)),
      focused: focus == Some(site),
    }
  };
  let in_library = shown_uri
    .as_deref()
    .is_some_and(|uri| app.copy_in_library(uri));
  // A track in no playlist has only its own copy, so the row does not call the others missing.
  let copies = COPY_SITES
    .into_iter()
    .map(mark)
    .filter(|mark| in_library || mark.present)
    .collect();

  let uris: Vec<&str> = shown_uri.iter().map(String::as_str).collect();
  let in_playlists = track
    .as_ref()
    .map(|t| playlists_holding(cross, &uris, &t.artists, &t.title))
    .unwrap_or_default();

  let like = app
    .like_state()
    .filter(|state| {
      track
        .as_ref()
        .is_some_and(|t| t.uri == state.uri && t.title == state.title)
    })
    .map(|state| app.like_label(&state.report));

  let queue = app.play_queue();
  let up_next = queue
    .user_queue()
    .chain(queue.algo_buffer())
    .take(3)
    .map(|item| (item.site, format!("{} — {}", item.artist, item.title)))
    .collect();
  let from = shown_uri
    .as_deref()
    .and_then(|uri| queue.now_playing().filter(|item| item.uri == uri))
    .map(|item| match &item.origin {
      Origin::Playlist(name) => format!("{}: {name}", strings.player_from_playlist),
      Origin::Recommended { hint, .. } => format!("{}: {hint}", strings.player_from_mix),
      Origin::Pick => strings.player_from_search.to_string(),
    });

  // The play queue's own repeat (off, list, track) is the one in force while it plays.
  let repeat = match snapshot.as_ref().and_then(|s| s.repeat.as_ref()) {
    _ if app.play_queue_owns_playback() => match queue.repeat() {
      crate::core::engine::PlayRepeat::Off => strings.off,
      crate::core::engine::PlayRepeat::List => strings.repeat_all,
      crate::core::engine::PlayRepeat::Track => strings.repeat_track,
    },
    Some(RepeatMode::Track) => strings.repeat_track,
    Some(RepeatMode::Context) => strings.repeat_all,
    _ => strings.off,
  };

  PlayerFacts {
    preview: app.player_preview().is_some(),
    track,
    copies,
    in_playlists,
    like,
    up_next,
    from,
    mode: queue.mode().label(),
    engine: queue.engine().label(),
    repeat,
    volume: app.runtime_state.volume_percent,
    last_error: app.last_playback_error().map(str::to_string),
    sample_elapsed_secs: app.player_sample().map(|sample| {
      sample
        .started
        .map_or(0, |started| started.elapsed().as_secs())
    }),
  }
}

pub fn draw_player_view(f: &mut Frame<'_>, app: &App, area: Rect) {
  let facts = player_facts(app);
  render(f, app, &facts, area);
}

/// Draws the Player view from `facts`. A plain function of its inputs, so tests can render any
/// state.
pub(crate) fn render(f: &mut Frame<'_>, app: &App, facts: &PlayerFacts, area: Rect) {
  let theme = &app.user_config.theme;
  let strings = &app.strings().screens;
  let title = if facts.preview {
    strings.player_preview_title
  } else {
    strings.player_title
  };
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .title(Span::styled(
      title,
      Style::default().fg(theme.header.into()),
    ))
    .border_style(Style::default().fg(theme.inactive.into()));
  let inner = block.inner(area);
  f.render_widget(block, area);
  if inner.width < 4 || inner.height < 3 {
    return;
  }

  let [body, footer] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
  let quit_hint = if app.active_decoded_source() || app.play_queue_has_next() {
    "q detach"
  } else {
    "q quit"
  };
  let timer_hint = app
    .sleep_timer
    .map(|t| format!(" · {}", t.footer_label(std::time::Instant::now())))
    .unwrap_or_default();
  let keys = format!(
    "{} · {quit_hint}{timer_hint}",
    if facts.copies.iter().any(|mark| mark.focused) {
      strings.player_keys_copies
    } else if facts.preview {
      strings.player_keys_preview
    } else {
      strings.player_keys_playing
    }
  );
  // The last status message takes the footer's place while it lasts, so every outcome of a key
  // here shows on this screen, whatever the playbar has room for.
  let footer_line = match super::util::bottom_status_text(app) {
    Some((message, true)) => {
      Paragraph::new(message).style(Style::default().fg(theme.error_text.into()))
    }
    Some((message, false)) => {
      Paragraph::new(message).style(Style::default().fg(theme.active.into()))
    }
    None => Paragraph::new(keys).style(Style::default().fg(theme.inactive.into())),
  };
  f.render_widget(footer_line, footer);

  let Some(track) = facts.track.as_ref() else {
    f.render_widget(
      Paragraph::new(strings.player_nothing)
        .style(Style::default().fg(theme.inactive.into()))
        .wrap(Wrap { trim: true })
        .alignment(ratatui::layout::Alignment::Center),
      Rect {
        y: body.y + body.height / 2,
        height: body.height.min(3),
        ..body
      },
    );
    return;
  };

  let accent = track.site.map(site_color);
  let text_area = if f.area().width >= WIDE_FROM {
    let cover_width = (body.height * 2).min(body.width / 3).max(6);
    let cover = Rect {
      width: cover_width,
      ..body
    };
    let drawn = if track.playing {
      super::now_playing::draw_cover(f, app, cover)
    } else {
      0
    };
    if drawn == 0 {
      f.render_widget(
        Block::default().style(match accent {
          Some(color) => Style::default().bg(color),
          None => Style::default().bg(theme.inactive.into()),
        }),
        cover,
      );
      // No art to draw: a dimmed label in the lower half of the cover column.
      f.render_widget(
        Paragraph::new(strings.player_no_cover)
          .style(Style::default().fg(theme.inactive.into()))
          .wrap(Wrap { trim: true })
          .alignment(ratatui::layout::Alignment::Center),
        Rect {
          y: cover.y + cover.height / 2,
          height: cover.height - cover.height / 2,
          ..cover
        },
      );
    }
    Rect {
      x: body.x + cover_width + 2,
      width: body.width.saturating_sub(cover_width + 2),
      ..body
    }
  } else {
    let strip = Rect { height: 1, ..body };
    f.render_widget(
      Block::default().style(match accent {
        Some(color) => Style::default().bg(color),
        None => Style::default().bg(theme.inactive.into()),
      }),
      strip,
    );
    Rect {
      y: body.y + 1,
      height: body.height.saturating_sub(1),
      ..body
    }
  };

  let mut bar = None;
  let lines = info_lines(app, facts, track, text_area.width, &mut bar);
  if let Some(bar) = bar {
    if bar.row < usize::from(text_area.height) {
      click_regions::record(
        app,
        Rect {
          x: text_area.x + bar.column,
          y: text_area.y + bar.row as u16,
          width: bar.width,
          height: 1,
        },
        ClickTarget::PlayerProgress,
      );
    }
  }
  f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), text_area);
}

/// Where the progress bar sits in the Player view's text rows: its row, and the first column and
/// width of the bar itself, relative to the text area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProgressBar {
  row: usize,
  column: u16,
  width: u16,
}

/// The text rows of the Player view, from the shown track down to the last error. `bar` receives
/// the progress bar's place when the track plays.
fn info_lines(
  app: &App,
  facts: &PlayerFacts,
  track: &ShownTrack,
  width: u16,
  bar: &mut Option<ProgressBar>,
) -> Vec<Line<'static>> {
  let theme = &app.user_config.theme;
  let strings = &app.strings().screens;
  let behavior = &app.user_config.behavior;
  let label_style = Style::default().fg(theme.inactive.into());
  let text_style = Style::default().fg(theme.text.into());
  let width = usize::from(width);
  let label = |text: &str| Span::styled(format!("{text:<LABEL_WIDTH$}"), label_style);

  let mut lines = vec![Line::from(Span::styled(
    track.title.clone(),
    text_style.add_modifier(behavior.emphasis(Modifier::BOLD)),
  ))];
  let mut artist_line = track.artists.clone();
  if !track.album.is_empty() {
    artist_line = format!("{artist_line} · {}", track.album);
  }
  lines.push(Line::from(Span::styled(
    artist_line,
    Style::default().fg(theme.active.into()),
  )));

  // The playing indicator, the source badge and where the track comes from.
  let mut badge = Vec::new();
  if track.playing {
    let bars = if track.is_playing {
      "▂▅▇ "
    } else {
      "▁▁▁ "
    };
    badge.push(Span::styled(bars, Style::default().fg(theme.active.into())));
  }
  if let Some(site) = track.site {
    let (text, color) = super::play_queue::site_badge(site);
    badge.push(Span::styled(text, Style::default().fg(color)));
  }
  if let Some(from) = facts.from.as_ref() {
    badge.push(Span::styled(from.clone(), label_style));
  }
  if !badge.is_empty() {
    lines.push(Line::from(badge));
  }

  // Progress while the track plays; its length otherwise.
  let volume = format!("{} {}%", strings.player_volume, facts.volume);
  if track.playing {
    let (line, column, bar_width) = progress_line(
      track,
      width,
      &volume,
      Style::default().fg(theme.active.into()),
      label_style,
    );
    *bar = Some(ProgressBar {
      row: lines.len(),
      column,
      width: bar_width,
    });
    lines.push(line);
  } else {
    lines.push(Line::from(vec![
      Span::styled(
        format!("{}  ", millis_to_minutes(u128::from(track.duration_ms))),
        label_style,
      ),
      Span::styled(volume, label_style),
    ]));
  }

  if let Some(elapsed) = facts.sample_elapsed_secs {
    lines.push(Line::from(Span::styled(
      format!(
        "{} {}:{:02} / 0:{:02}",
        strings.player_sample,
        elapsed / 60,
        elapsed % 60,
        SAMPLE_SECONDS
      ),
      Style::default().fg(theme.active.into()),
    )));
  }

  lines.push(Line::from(Span::styled(
    format!(
      "{} {} · {} {} · {} {}",
      strings.player_mode,
      facts.mode,
      strings.player_engine,
      facts.engine,
      strings.player_repeat,
      facts.repeat
    ),
    label_style,
  )));

  lines.push(Line::default());
  let mut copies = vec![label(strings.player_copies)];
  if facts.copies.is_empty() {
    copies.push(Span::styled("—", label_style));
  }
  for mark in &facts.copies {
    let (badge, color) = super::play_queue::site_badge(mark.site);
    let name = badge.trim().trim_matches(['[', ']']);
    let text = if !mark.present {
      format!("── {name}")
    } else if mark.playing {
      format!("■ {name}")
    } else {
      format!("□ {name}")
    };
    let mut style = Style::default().fg(if mark.present {
      color
    } else {
      theme.inactive.into()
    });
    if mark.focused {
      style = style.add_modifier(Modifier::REVERSED);
    }
    copies.push(Span::styled(format!(" {text} "), style));
    copies.push(Span::raw(" "));
  }
  if facts.copies.len() > 1 && !facts.copies.iter().any(|mark| mark.focused) {
    copies.push(Span::styled(strings.player_copies_hint, label_style));
  }
  lines.push(Line::from(copies));

  let playlists = if facts.in_playlists.is_empty() {
    "—".to_string()
  } else {
    facts.in_playlists.join(", ")
  };
  lines.push(Line::from(vec![
    label(strings.player_in_playlists),
    Span::styled(playlists, text_style),
  ]));
  if let Some(like) = facts.like.as_ref() {
    lines.push(Line::from(Span::styled(like.clone(), text_style)));
  }

  let mut next = vec![label(strings.player_up_next)];
  if facts.up_next.is_empty() {
    next.push(Span::styled("—", label_style));
  }
  for (index, (site, text)) in facts.up_next.iter().enumerate() {
    let (badge, color) = super::play_queue::site_badge(*site);
    next.push(Span::styled(format!("{} ", index + 1), label_style));
    next.push(Span::styled(badge, Style::default().fg(color)));
    next.push(Span::styled(format!("{text}   "), text_style));
  }
  lines.push(Line::from(next));

  lines.push(Line::from(vec![
    label(strings.player_last_error),
    match facts.last_error.as_ref() {
      Some(error) => Span::styled(error.clone(), Style::default().fg(theme.active.into())),
      None => Span::styled("—", label_style),
    },
  ]));
  lines
}

/// `01:42 ━━━━━━━━●────── 02:31   vol 70%`, the bar sized to the width left over. Also returns the
/// bar's first column and its width.
fn progress_line(
  track: &ShownTrack,
  width: usize,
  volume: &str,
  bar_style: Style,
  label_style: Style,
) -> (Line<'static>, u16, u16) {
  let position = track.position_ms.unwrap_or(0);
  let position_text = millis_to_minutes(position);
  let length_text = millis_to_minutes(u128::from(track.duration_ms));
  let fixed =
    position_text.chars().count() + length_text.chars().count() + volume.chars().count() + 4;
  let bar_width = width.saturating_sub(fixed).clamp(6, 40);
  let filled = if track.duration_ms == 0 {
    0
  } else {
    let done = (position * bar_width as u128) / u128::from(track.duration_ms);
    (done as usize).min(bar_width.saturating_sub(1))
  };
  let bar = format!(
    "{}●{}",
    "━".repeat(filled),
    "─".repeat(bar_width.saturating_sub(filled + 1))
  );
  let bar_column = (position_text.chars().count() + 1) as u16;
  let line = Line::from(vec![
    Span::styled(format!("{position_text} "), label_style),
    Span::styled(bar, bar_style),
    Span::styled(format!(" {length_text}   "), label_style),
    Span::styled(volume.to_string(), label_style),
  ]);
  (line, bar_column, bar_width as u16)
}

fn site_color(site: CandidateSite) -> Color {
  match site {
    CandidateSite::YouTube => source_accent::YOUTUBE_MUSIC.into(),
    CandidateSite::SoundCloud => source_accent::SOUNDCLOUD.into(),
    CandidateSite::Bandcamp => source_accent::BANDCAMP.into(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::user_config::UserConfig;
  use ratatui::{backend::TestBackend, Terminal};
  use std::sync::mpsc::channel;

  /// The screen as text, one line per row.
  fn screen(facts: &PlayerFacts, width: u16, height: u16) -> String {
    let (tx, _rx) = channel();
    let app = App::new(tx, UserConfig::new());
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| render(f, &app, facts, f.area())).unwrap();
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..height {
      for x in 0..width {
        text.push_str(buffer[(x, y)].symbol());
      }
      text.push('\n');
    }
    text
  }

  fn nothing_playing() -> PlayerFacts {
    PlayerFacts {
      preview: false,
      track: None,
      copies: Vec::new(),
      in_playlists: Vec::new(),
      like: None,
      up_next: Vec::new(),
      from: None,
      mode: "Partial",
      engine: "1:1 YT ↔ SC",
      repeat: "off",
      volume: 70,
      last_error: None,
      sample_elapsed_secs: None,
    }
  }

  /// A SoundCloud track playing from the Late Focus Playlist, with a Bandcamp and a SoundCloud
  /// copy (the SoundCloud one playing) and no YouTube copy.
  fn playing() -> PlayerFacts {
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
      copies: vec![
        CopyMark {
          site: CandidateSite::Bandcamp,
          present: true,
          playing: false,
          focused: false,
        },
        CopyMark {
          site: CandidateSite::SoundCloud,
          present: true,
          playing: true,
          focused: false,
        },
        CopyMark {
          site: CandidateSite::YouTube,
          present: false,
          playing: false,
          focused: false,
        },
      ],
      in_playlists: vec!["Late Focus".into(), "Liked".into()],
      like: None,
      up_next: vec![
        (CandidateSite::SoundCloud, "Lone — Lone Two".into()),
        (CandidateSite::YouTube, "Nina — Blue".into()),
      ],
      from: Some("from Playlist: Late Focus".into()),
      mode: "Partial",
      engine: "1:1 YT ↔ SC",
      repeat: "off",
      volume: 70,
      last_error: Some("Skipped Blue: stream refused".into()),
      sample_elapsed_secs: None,
    }
  }

  fn preview() -> PlayerFacts {
    PlayerFacts {
      preview: true,
      track: Some(ShownTrack {
        title: "Blue".into(),
        artists: "Nina Kraviz".into(),
        album: String::new(),
        duration_ms: 240_000,
        uri: Some("bandcamp:blue".into()),
        site: Some(CandidateSite::Bandcamp),
        playing: false,
        is_playing: false,
        position_ms: None,
      }),
      copies: vec![CopyMark {
        site: CandidateSite::Bandcamp,
        present: true,
        playing: false,
        focused: false,
      }],
      in_playlists: Vec::new(),
      like: None,
      up_next: Vec::new(),
      from: None,
      mode: "Partial",
      engine: "1:1 YT ↔ SC",
      repeat: "off",
      volume: 70,
      last_error: None,
      sample_elapsed_secs: Some(12),
    }
  }

  #[test]
  fn nothing_playing_says_where_to_pick_a_track_at_both_sizes() {
    for (width, height) in [(140, 40), (90, 30)] {
      let text = screen(&nothing_playing(), width, height);
      assert!(
        text.contains("Nothing is playing"),
        "{width}x{height}:\n{text}"
      );
      assert!(text.contains("Search (2)"), "{width}x{height}:\n{text}");
    }
  }

  #[test]
  fn a_playing_track_shows_copies_playlists_queue_and_error_wide() {
    let text = screen(&playing(), 140, 40);
    assert!(text.contains("Airglow Fires"), "{text}");
    assert!(text.contains("from Playlist: Late Focus"), "{text}");
    assert!(text.contains("■ SC"), "{text}");
    assert!(text.contains("□ BC"), "{text}");
    assert!(text.contains("── YT"), "{text}");
    assert!(text.contains("Late Focus, Liked"), "{text}");
    assert!(text.contains("Mode Partial"), "{text}");
    assert!(text.contains("vol 70%"), "{text}");
    assert!(text.contains("Lone Two"), "{text}");
    assert!(text.contains("Skipped Blue: stream refused"), "{text}");
  }

  #[test]
  fn the_focused_copies_row_shows_its_keys_and_marks_the_cursor_at_both_sizes() {
    let mut facts = playing();
    facts.copies[0].focused = true;
    for (width, height) in [(140, 40), (90, 30)] {
      let text = screen(&facts, width, height);
      assert!(text.contains("□ BC"), "{text}");
      assert!(text.contains("■ SC"), "{text}");
      assert!(text.contains("[x] Unlink"), "{text}");
      assert!(!text.contains("Tab: choose"), "{text}");
    }
    assert!(screen(&playing(), 90, 30).contains("Tab: choose"));
  }

  #[test]
  fn a_playing_track_stacks_its_details_under_a_strip_narrow() {
    let text = screen(&playing(), 90, 30);
    assert!(text.contains("Airglow Fires"), "{text}");
    assert!(text.contains("■ SC"), "{text}");
    assert!(text.contains("Late Focus, Liked"), "{text}");
    assert!(text.contains("[Space] Pause"), "{text}");
  }

  #[test]
  fn a_preview_shows_its_own_title_keys_and_sample_length() {
    let text = screen(&preview(), 140, 40);
    assert!(
      text.contains("Preview · current audio keeps playing"),
      "{text}"
    );
    assert!(text.contains("Blue"), "{text}");
    assert!(text.contains("Nina Kraviz"), "{text}");
    assert!(text.contains("[Enter] Play"), "{text}");
    assert!(text.contains("Sample 0:12 / 0:30"), "{text}");
    assert!(text.contains("In playlists"), "{text}");
  }

  #[test]
  fn a_preview_at_narrow_size_keeps_its_keys_visible() {
    let text = screen(&preview(), 90, 30);
    assert!(text.contains("[Esc] Back"), "{text}");
    assert!(text.contains("Blue"), "{text}");
  }

  fn with_like(report: &str) -> PlayerFacts {
    let mut facts = playing();
    facts.like = Some(report.to_string());
    facts
  }

  #[test]
  fn the_heart_line_shows_synced_at_wide_and_narrow_sizes() {
    let wide = screen(&with_like("♥ synced"), 140, 40);
    assert!(wide.contains("♥ synced"), "{wide}");
    assert!(wide.contains("[L] Like"), "{wide}");
    let narrow = screen(&with_like("♥ synced"), 90, 30);
    assert!(narrow.contains("♥ synced"), "{narrow}");
    assert!(narrow.contains("[L] Like"), "{narrow}");
  }

  #[test]
  fn the_heart_line_shows_a_local_only_reason_and_is_absent_without_a_like() {
    let text = screen(&with_like("♥ local only: not signed in"), 140, 40);
    assert!(text.contains("♥ local only: not signed in"), "{text}");
    let none = screen(&playing(), 140, 40);
    assert!(!none.contains("♥"), "{none}");
  }

  #[test]
  fn a_live_status_message_takes_the_footer_line_and_the_keys_return_after_it() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.set_status_message("Copies matched: 2", 6);
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    let facts = nothing_playing();
    terminal
      .draw(|f| render(f, &app, &facts, f.area()))
      .unwrap();
    let text: String = terminal
      .backend()
      .buffer()
      .content()
      .iter()
      .map(|cell| cell.symbol())
      .collect();
    assert!(text.contains("Copies matched: 2"), "{text}");
    assert!(!text.contains("[r] Re-match"), "{text}");
  }

  #[test]
  fn a_wide_playing_track_reserves_a_cover_column_and_says_when_it_has_no_art() {
    let text = screen(&playing(), 140, 40);
    assert!(text.contains("no cover art"), "{text}");
    let row = text
      .lines()
      .find(|line| line.contains("Airglow Fires"))
      .unwrap_or_default();
    let column = row.find("Airglow Fires").unwrap_or(0);
    assert!(column >= 48, "title starts at column {column}:\n{text}");
  }

  #[test]
  fn a_narrow_player_keeps_the_text_full_width_without_a_cover_column() {
    let text = screen(&playing(), 90, 30);
    assert!(!text.contains("no cover art"), "{text}");
    let row = text
      .lines()
      .find(|line| line.contains("Airglow Fires"))
      .unwrap_or_default();
    assert!(row.find("Airglow Fires").unwrap_or(99) < 4, "{text}");
  }
}
