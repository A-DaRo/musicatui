//! The ListenBrainz view (key 6): login gate, stats, listening activity, and friends' listens.

use crate::core::app::{App, LbAuthState};
use crate::infra::listenbrainz::StatsRange;
use crate::tui::theme::ThemeExt;
use ratatui::{
  layout::{Alignment, Constraint, Layout, Rect},
  style::{Color, Modifier, Style},
  text::{Line, Span},
  widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
  Frame,
};

const WIDE_FROM: u16 = 100;
const LB_HINTS: &str =
  "[Tab] Pane  [h/l] Range  [Enter] Search/Play  [L] Love  [s] Sync  [x] Refresh  [Esc] Back";
const LB_LOGGED_OUT_HINTS: &str = "[x] Retry sign-in  [Esc] Back";

/// Formats a ListenBrainz timestamp relative to `now_ts` (seconds).
pub(crate) fn format_listen_age(
  playing_now: bool,
  listened_at: Option<i64>,
  now_ts: i64,
) -> String {
  if playing_now {
    return "now".to_string();
  }
  let Some(ts) = listened_at else {
    return String::new();
  };
  let delta = now_ts.saturating_sub(ts).max(0);
  if delta < 60 {
    format!("{delta}s ago")
  } else if delta < 3600 {
    format!("{}m ago", delta / 60)
  } else if delta < 86_400 {
    format!("{}h ago", delta / 3600)
  } else {
    format!("{}d ago", delta / 86_400)
  }
}

pub fn draw_listenbrainz(f: &mut Frame<'_>, app: &App, area: Rect) {
  let theme = &app.user_config.theme;
  let active = Style::default().fg(theme.active.into());
  let muted = Style::default().fg(theme.inactive.into());
  let title = match &app.listenbrainz.auth {
    LbAuthState::LoggedIn { user_name } => format!(" ListenBrainz · @{user_name} "),
    _ => " ListenBrainz ".to_string(),
  };
  let block = Block::default()
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .title(Span::styled(title, active.add_modifier(Modifier::BOLD)))
    .border_style(active)
    .style(theme.base_style());
  let inner = block.inner(area);
  f.render_widget(block, area);
  if inner.width < 10 || inner.height < 5 {
    return;
  }

  let [body, footer] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);

  let default_hints = if app.listenbrainz.is_logged_in() {
    LB_HINTS
  } else {
    LB_LOGGED_OUT_HINTS
  };
  let (footer_text, footer_style) = match super::util::bottom_status_text(app) {
    Some((msg, true)) => (msg, Style::default().fg(theme.error_text.into())),
    Some((msg, false)) => (msg, active),
    None => (default_hints.to_string(), muted),
  };
  f.render_widget(Paragraph::new(footer_text).style(footer_style), footer);

  match &app.listenbrainz.auth {
    LbAuthState::Unknown | LbAuthState::Checking => {
      draw_centered_message(f, body, "Checking ListenBrainz sign-in…", muted);
    }
    LbAuthState::LoggedOut { reason } => {
      let lines = vec![
        Line::styled(
          "ListenBrainz is not connected",
          Style::default()
            .fg(theme.text.into())
            .add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
        Line::styled(reason.clone(), muted),
        Line::raw(""),
        Line::styled(
          "Store your user token with `webtoken login listenbrainz`",
          Style::default().fg(theme.text.into()),
        ),
        Line::styled(
          "or set MUSICATUI_LISTENBRAINZ_TOKEN in the environment.",
          Style::default().fg(theme.text.into()),
        ),
        Line::raw(""),
        Line::styled("Press x to retry after signing in.", active),
      ];
      let text = Paragraph::new(lines)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
      let height = 9.min(body.height);
      let y = body.y + body.height.saturating_sub(height) / 2;
      f.render_widget(text, Rect { y, height, ..body });
    }
    LbAuthState::LoggedIn { .. } => draw_logged_in(f, app, body),
  }
}

fn draw_centered_message(f: &mut Frame<'_>, area: Rect, msg: &str, style: Style) {
  let y = area.y + area.height / 2;
  f.render_widget(
    Paragraph::new(msg)
      .style(style)
      .alignment(Alignment::Center)
      .wrap(Wrap { trim: true }),
    Rect {
      y,
      height: 1.min(area.height),
      ..area
    },
  );
}

fn draw_logged_in(f: &mut Frame<'_>, app: &App, body: Rect) {
  let theme = &app.user_config.theme;
  let active = Style::default().fg(theme.active.into());
  let muted = Style::default().fg(theme.inactive.into());
  let lb = &app.listenbrainz;

  let [header_area, rest] =
    Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(body);

  // Range tabs + sync status
  let mut header_spans = Vec::new();
  for range in StatsRange::ALL {
    let selected = range == lb.range;
    if !header_spans.is_empty() {
      header_spans.push(Span::raw("  "));
    }
    if selected {
      header_spans.push(Span::styled(
        format!("[{}]", range.label()),
        active.add_modifier(Modifier::BOLD),
      ));
    } else {
      header_spans.push(Span::styled(range.label(), muted));
    }
  }
  header_spans.push(Span::raw("   "));
  header_spans.push(Span::styled("● LB", Style::default().fg(Color::Green)));
  if lb.loading {
    header_spans.push(Span::styled("  ⟳ refreshing…", active));
  } else if let Some(at) = lb.last_synced {
    header_spans.push(Span::styled(
      format!("  Synced {}s ago", at.elapsed().as_secs()),
      muted,
    ));
  }
  if lb.offline_pending > 0 {
    header_spans.push(Span::styled(
      format!("  ({} queued offline)", lb.offline_pending),
      Style::default().fg(theme.error_text.into()),
    ));
  }
  f.render_widget(Paragraph::new(Line::from(header_spans)), header_area);

  if rest.width >= WIDE_FROM && rest.height >= 12 {
    let [top_area, act_area, friends_area] = Layout::vertical([
      Constraint::Percentage(45),
      Constraint::Length(4),
      Constraint::Min(4),
    ])
    .areas(rest);
    let [artists_area, recs_area] =
      Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(top_area);
    draw_artists_panel(f, app, artists_area);
    draw_recordings_panel(f, app, recs_area);
    draw_activity_panel(f, app, act_area);
    draw_friends_panel(f, app, friends_area);
  } else {
    let [artists_area, recs_area, act_area, friends_area] = Layout::vertical([
      Constraint::Percentage(30),
      Constraint::Percentage(30),
      Constraint::Length(3),
      Constraint::Min(3),
    ])
    .areas(rest);
    draw_artists_panel(f, app, artists_area);
    draw_recordings_panel(f, app, recs_area);
    draw_activity_panel(f, app, act_area);
    draw_friends_panel(f, app, friends_area);
  }
}

fn pane_block<'a>(title: &'a str, focused: bool, app: &App) -> Block<'a> {
  let theme = &app.user_config.theme;
  let border = if focused {
    Style::default().fg(theme.active.into())
  } else {
    Style::default().fg(theme.inactive.into())
  };
  let title_style = if focused {
    border.add_modifier(Modifier::BOLD)
  } else {
    border
  };
  Block::default()
    .borders(Borders::ALL)
    .border_type(BorderType::Rounded)
    .border_style(border)
    .title(Span::styled(title, title_style))
}

fn draw_artists_panel(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = app.view.lb_pane == 0;
  let block = pane_block(" Top Artists ", focused, app);
  let lb = &app.listenbrainz;
  if lb.top_artists.is_empty() {
    let muted = Style::default().fg(app.user_config.theme.inactive.into());
    f.render_widget(
      Paragraph::new("No artist stats for this range.")
        .style(muted)
        .block(block),
      area,
    );
    return;
  }
  let items: Vec<ListItem> = lb
    .top_artists
    .iter()
    .enumerate()
    .map(|(i, a)| {
      ListItem::new(format!(
        "{:>2}. {}  ({})",
        i + 1,
        a.artist_name,
        a.listen_count
      ))
    })
    .collect();
  let selected = app
    .view
    .lb_artist_cursor
    .min(lb.top_artists.len().saturating_sub(1));
  let mut state = ListState::default().with_selected(if focused { Some(selected) } else { None });
  let list = List::new(items)
    .block(block)
    .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
    .highlight_symbol("> ");
  f.render_stateful_widget(list, area, &mut state);
}

fn draw_recordings_panel(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = app.view.lb_pane == 1;
  let block = pane_block(" Top Recordings ", focused, app);
  let lb = &app.listenbrainz;
  if lb.top_recordings.is_empty() {
    let muted = Style::default().fg(app.user_config.theme.inactive.into());
    f.render_widget(
      Paragraph::new("No recording stats for this range.")
        .style(muted)
        .block(block),
      area,
    );
    return;
  }
  let items: Vec<ListItem> = lb
    .top_recordings
    .iter()
    .enumerate()
    .map(|(i, r)| {
      ListItem::new(format!(
        "{:>2}. {} — {}  ({})",
        i + 1,
        r.track_name,
        r.artist_name,
        r.listen_count
      ))
    })
    .collect();
  let selected = app
    .view
    .lb_recording_cursor
    .min(lb.top_recordings.len().saturating_sub(1));
  let mut state = ListState::default().with_selected(if focused { Some(selected) } else { None });
  let list = List::new(items)
    .block(block)
    .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
    .highlight_symbol("> ");
  f.render_stateful_widget(list, area, &mut state);
}

fn draw_activity_panel(f: &mut Frame<'_>, app: &App, area: Rect) {
  let theme = &app.user_config.theme;
  let block = pane_block(" Listening Activity ", false, app);
  let inner = block.inner(area);
  f.render_widget(block, area);
  let bins = &app.listenbrainz.activity;
  if bins.is_empty() || inner.height == 0 {
    f.render_widget(
      Paragraph::new("No activity data yet.").style(Style::default().fg(theme.inactive.into())),
      inner,
    );
    return;
  }
  let max_count = bins
    .iter()
    .map(|b| b.listen_count)
    .max()
    .unwrap_or(1)
    .max(1);
  let bars = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
  let start = bins.len().saturating_sub(10);
  let spans: Vec<Span> = bins[start..]
    .iter()
    .flat_map(|bin| {
      let idx =
        ((bin.listen_count as usize * (bars.len() - 1)) / max_count as usize).min(bars.len() - 1);
      vec![
        Span::styled(
          format!("{} ", bin.label),
          Style::default().fg(theme.inactive.into()),
        ),
        Span::styled(bars[idx], Style::default().fg(theme.active.into())),
        Span::raw(format!(" {}   ", bin.listen_count)),
      ]
    })
    .collect();
  f.render_widget(
    Paragraph::new(Line::from(spans)).wrap(Wrap { trim: true }),
    inner,
  );
}

fn draw_friends_panel(f: &mut Frame<'_>, app: &App, area: Rect) {
  let focused = app.view.lb_pane == 2;
  let block = pane_block(" Friends & Following ", focused, app);
  let lb = &app.listenbrainz;
  if lb.friends.is_empty() {
    let muted = Style::default().fg(app.user_config.theme.inactive.into());
    let msg = if let Some(err) = lb.last_error.as_deref() {
      format!("No friends' listens ({err}).")
    } else {
      "No recent listens from followed users.".to_string()
    };
    f.render_widget(Paragraph::new(msg).style(muted).block(block), area);
    return;
  }
  let now_ts = chrono::Utc::now().timestamp();
  let items: Vec<ListItem> = lb
    .friends
    .iter()
    .map(|f_listen| {
      let marker = if f_listen.playing_now { "▶" } else { " " };
      let age = format_listen_age(f_listen.playing_now, f_listen.listened_at, now_ts);
      ListItem::new(format!(
        "{marker} @{:<12} {} — {}   {age}",
        f_listen.user_name, f_listen.artist_name, f_listen.track_name
      ))
    })
    .collect();
  let selected = app
    .view
    .lb_friend_cursor
    .min(lb.friends.len().saturating_sub(1));
  let mut state = ListState::default().with_selected(if focused { Some(selected) } else { None });
  let list = List::new(items)
    .block(block)
    .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
    .highlight_symbol("> ");
  f.render_stateful_widget(list, area, &mut state);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::View;
  use crate::core::geometry::Viewport;
  use crate::infra::listenbrainz::{FriendListen, LbActivityBin, LbArtistStat, LbRecordingStat};
  use ratatui::{backend::TestBackend, Terminal};

  fn render_text(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| draw_listenbrainz(f, app, f.area())).unwrap();
    let buf = term.backend().buffer();
    let mut out = String::new();
    for y in 0..h {
      for x in 0..w {
        out.push_str(buf[(x, y)].symbol());
      }
      out.push('\n');
    }
    out
  }

  #[test]
  fn logged_out_state_shows_setup_instructions() {
    let mut app = App::default();
    app.switch_view(View::ListenBrainz);
    app.listenbrainz.auth = LbAuthState::LoggedOut {
      reason: "No token configured".into(),
    };
    let text = render_text(&app, 100, 24);
    assert!(text.contains("ListenBrainz is not connected"));
    assert!(text.contains("webtoken login listenbrainz"));
    assert!(text.contains("Retry sign-in"));
  }

  #[test]
  fn logged_in_state_renders_stats_activity_and_friends() {
    let mut app = App::default();
    app.view.size = Viewport {
      width: 120,
      height: 36,
    };
    app.listenbrainz.auth = LbAuthState::LoggedIn {
      user_name: "daro".into(),
    };
    app.listenbrainz.top_artists = vec![LbArtistStat {
      artist_name: "Lone".into(),
      listen_count: 42,
    }];
    app.listenbrainz.top_recordings = vec![LbRecordingStat {
      artist_name: "Lone".into(),
      track_name: "Airglow Fires".into(),
      recording_mbid: None,
      listen_count: 18,
    }];
    app.listenbrainz.activity = vec![LbActivityBin {
      label: "Mon".into(),
      listen_count: 14,
    }];
    app.listenbrainz.friends = vec![FriendListen {
      user_name: "alice".into(),
      artist_name: "Four Tet".into(),
      track_name: "Two Thousand".into(),
      recording_mbid: None,
      playing_now: true,
      listened_at: None,
    }];
    let text = render_text(&app, 120, 32);
    assert!(text.contains("@daro"));
    assert!(text.contains("Lone"));
    assert!(text.contains("Airglow Fires"));
    assert!(text.contains("Mon"));
    assert!(text.contains("@alice"));
    assert!(text.contains("Four Tet"));
  }
}
