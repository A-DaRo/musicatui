//! The ListenBrainz view (key 6): login gate, stats, activity, and friends' listens.

use super::common_key_events;
use crate::core::app::{App, LikeTarget, View};
use crate::tui::event::Key;

/// Keys this view takes before global bindings (`h`, `l`, `s`, `x`, `Tab`, `Enter`, `L`).
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Tab | Key::Enter | Key::Char('h' | 'l' | 'x' | 's' | 'L') | Key::Left | Key::Right
  )
}

pub fn handler(key: Key, app: &mut App) {
  match key {
    Key::Char('x') => {
      app.request_listenbrainz_refresh(true);
      return;
    }
    Key::Char('s') => {
      app.request_listenbrainz_sync();
      return;
    }
    _ => {}
  }

  if !app.listenbrainz.is_logged_in() {
    return;
  }

  match key {
    Key::Tab => app.view.lb_pane = (app.view.lb_pane + 1) % 3,
    Key::Char('l') | Key::Right => app.set_listenbrainz_range(app.listenbrainz.range.next()),
    Key::Char('h') | Key::Left => app.set_listenbrainz_range(app.listenbrainz.range.prev()),
    k if common_key_events::down_event(k, &app.user_config.keys) => move_cursor(app, 1),
    k if common_key_events::up_event(k, &app.user_config.keys) => move_cursor(app, -1),
    Key::Enter => open_selected(app),
    Key::Char('L') => like_selected(app),
    _ => {}
  }
}

fn move_cursor(app: &mut App, delta: isize) {
  match app.view.lb_pane {
    0 => {
      let len = app.listenbrainz.top_artists.len();
      if len > 0 {
        let next = app.view.lb_artist_cursor as isize + delta;
        app.view.lb_artist_cursor = next.clamp(0, len as isize - 1) as usize;
      }
    }
    1 => {
      let len = app.listenbrainz.top_recordings.len();
      if len > 0 {
        let next = app.view.lb_recording_cursor as isize + delta;
        app.view.lb_recording_cursor = next.clamp(0, len as isize - 1) as usize;
      }
    }
    _ => {
      let len = app.listenbrainz.friends.len();
      if len > 0 {
        let next = app.view.lb_friend_cursor as isize + delta;
        app.view.lb_friend_cursor = next.clamp(0, len as isize - 1) as usize;
      }
    }
  }
}

fn open_selected(app: &mut App) {
  let query = match app.view.lb_pane {
    0 => app
      .listenbrainz
      .top_artists
      .get(app.view.lb_artist_cursor)
      .map(|a| a.artist_name.clone()),
    1 => app
      .listenbrainz
      .top_recordings
      .get(app.view.lb_recording_cursor)
      .map(|r| format!("{} {}", r.artist_name, r.track_name)),
    _ => app
      .listenbrainz
      .friends
      .get(app.view.lb_friend_cursor)
      .map(|f| format!("{} {}", f.artist_name, f.track_name)),
  };
  let Some(query) = query.filter(|q| !q.trim().is_empty()) else {
    return;
  };
  app.switch_view(View::Search);
  app.start_multi_source_search(query);
}

fn like_selected(app: &mut App) {
  let target = match app.view.lb_pane {
    1 => app
      .listenbrainz
      .top_recordings
      .get(app.view.lb_recording_cursor)
      .map(|r| LikeTarget {
        uri: None,
        artist: r.artist_name.clone(),
        title: r.track_name.clone(),
        duration_ms: None,
      }),
    2 => app
      .listenbrainz
      .friends
      .get(app.view.lb_friend_cursor)
      .map(|f| LikeTarget {
        uri: None,
        artist: f.artist_name.clone(),
        title: f.track_name.clone(),
        duration_ms: None,
      }),
    _ => None,
  };
  if let Some(target) = target {
    app.toggle_like(target);
  }
}
