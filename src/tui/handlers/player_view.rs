//! The Player view (key 4): the playing track, or a track another screen previewed. The playback
//! keys are global; this view adds the track actions. Its letters (`a`, `o`, `P`, `v`, `r`) come
//! before the globals that share them, since the view needs them.

use crate::core::app::{App, LikeTarget, PlayerFind};
use crate::core::cross_playlists::CandidateSite;
use crate::core::plugin_api::TrackInfo;
use crate::infra::media_metadata::current_playback_snapshot;
use crate::tui::event::Key;

/// The keys the Player view takes before the global bindings that share their letters. While the
/// copies row has the focus, that also covers the keys that move in it, act on it and leave it.
pub fn captures_key_before_globals(key: Key, app: &App) -> bool {
  matches!(
    key,
    Key::Char('a' | 'o' | 'P' | 'w' | 'v' | 'r' | 'L' | 'f') | Key::Enter | Key::Tab
  ) || (app.player_copy_focus().is_some()
    && matches!(
      key,
      Key::Left | Key::Right | Key::Char('h' | 'l' | 'x') | Key::Esc
    ))
}

/// The keys of the copies row while it has the focus. Returns whether the key was one of them.
fn copies_handler(key: Key, app: &mut App) -> bool {
  match key {
    Key::Left | Key::Char('h') => app.move_player_copy(false),
    Key::Right | Key::Char('l') => app.move_player_copy(true),
    Key::Enter => app.play_player_copy(),
    Key::Char('o') => app.open_player_copy_page(),
    Key::Char('x') => app.begin_unlink_player_copy(),
    Key::Esc => app.toggle_player_copy_focus(),
    _ => return false,
  }
  true
}

pub fn handler(key: Key, app: &mut App) {
  if app.player_find().is_some() {
    find_chooser_handler(key, app);
    return;
  }
  if key == Key::Tab {
    app.toggle_player_copy_focus();
    return;
  }
  if app.player_copy_focus().is_some() && copies_handler(key, app) {
    return;
  }
  match app.player_preview().cloned() {
    Some(track) => preview_handler(key, app, &track),
    None => playing_handler(key, app),
  }
}

/// The find chooser is a modal: its three site keys choose, Esc cancels, and every other key is
/// ignored until it closes.
pub(crate) fn find_chooser_handler(key: Key, app: &mut App) {
  match key {
    Key::Char('y') => app.choose_player_find_site(CandidateSite::YouTube),
    Key::Char('s') => app.choose_player_find_site(CandidateSite::SoundCloud),
    Key::Char('b') => app.choose_player_find_site(CandidateSite::Bandcamp),
    Key::Esc => app.cancel_player_find(),
    _ => {}
  }
}

/// The find target of a previewed track.
fn find_target_of_track(track: &TrackInfo) -> PlayerFind {
  PlayerFind {
    artist: track.artists.join(", "),
    title: track.name.clone(),
    duration_ms: (track.duration_ms > 0).then_some(track.duration_ms),
    uri: track.uri.clone(),
  }
}

/// The keys of a preview: play it, queue it, sample it, save it or open its page.
fn preview_handler(key: Key, app: &mut App, track: &TrackInfo) {
  match key {
    Key::Enter => app.play_multi_search_track(track),
    Key::Char('a') => app.enqueue_multi_search_track(track),
    Key::Char('v') => app.toggle_player_sample(track),
    Key::Char('P' | 'w') => app.open_save_overlay_for_track(track),
    Key::Char('o') => app.open_track_page(track.uri.as_deref()),
    Key::Char('L') => app.toggle_like(LikeTarget::from_track(track)),
    Key::Char('f') => app.open_player_find(find_target_of_track(track)),
    _ => {}
  }
}

/// The keys while the playing track shows: save it, open its page, re-match its copies.
fn playing_handler(key: Key, app: &mut App) {
  match key {
    Key::Char('P' | 'w') => app.open_save_overlay_for_now_playing(),
    Key::Char('L') => match current_playback_snapshot(app) {
      Some(snapshot) => {
        let target = LikeTarget {
          uri: snapshot.item_uri.clone(),
          artist: snapshot.primary_artist(),
          title: snapshot.metadata.title.clone(),
          duration_ms: (snapshot.metadata.duration_ms > 0)
            .then_some(u64::from(snapshot.metadata.duration_ms)),
        };
        app.toggle_like(target);
      }
      None => {
        let message = app.strings().screens.player_like_nothing;
        app.set_status_message(message, 3);
      }
    },
    Key::Char('o') => {
      let uri = current_playback_snapshot(app).and_then(|snapshot| snapshot.item_uri);
      app.open_track_page(uri.as_deref());
    }
    Key::Char('f') => {
      if let Some(snapshot) = current_playback_snapshot(app) {
        app.open_player_find(PlayerFind {
          artist: snapshot.primary_artist(),
          title: snapshot.metadata.title.clone(),
          duration_ms: (snapshot.metadata.duration_ms > 0)
            .then_some(u64::from(snapshot.metadata.duration_ms)),
          uri: snapshot.item_uri,
        });
      }
    }
    Key::Char('r') => {
      if let Some(snapshot) = current_playback_snapshot(app) {
        let artist = snapshot.primary_artist();
        let title = snapshot.metadata.title.clone();
        let duration_ms =
          (snapshot.metadata.duration_ms > 0).then_some(u64::from(snapshot.metadata.duration_ms));
        app.rematch_player_track(snapshot.item_uri, artist, title, duration_ms);
      }
    }
    _ => {}
  }
}

#[cfg(test)]
mod find_tests {
  use super::*;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;

  fn app_with_find_open() -> App {
    let (tx, _rx) = channel();
    let mut config = UserConfig::new();
    // A program that exits at once and successfully, so no browser opens.
    config.behavior.web_open = crate::core::user_config::WebOpen::Custom;
    config.behavior.web_open_command = "true".into();
    let mut app = App::new(tx, config);
    app.open_player_find(PlayerFind {
      artist: "Lone".into(),
      title: "Airglow".into(),
      duration_ms: Some(151_000),
      uri: None,
    });
    app
  }

  #[test]
  fn the_chooser_ignores_every_key_but_its_site_keys_and_esc() {
    let mut app = app_with_find_open();
    for key in [Key::Char('x'), Key::Char('q'), Key::Char('1'), Key::Enter] {
      handler(key, &mut app);
      assert!(app.player_find().is_some(), "{key:?} closed the chooser");
    }
  }

  #[test]
  fn esc_cancels_the_chooser_without_recording_anything() {
    let mut app = app_with_find_open();
    handler(Key::Esc, &mut app);
    assert!(app.player_find().is_none());
    assert_eq!(app.status_message(), None);
  }

  #[test]
  fn a_site_key_records_the_waiting_track_and_closes_the_chooser() {
    let mut app = app_with_find_open();
    handler(Key::Char('s'), &mut app);
    assert!(app.player_find().is_none());
    let path = crate::core::pending_match::path().expect("a state dir in tests");
    let waiting = crate::core::pending_match::load(&path)
      .unwrap()
      .expect("a waiting track");
    assert_eq!(waiting.artist, "Lone");
    assert_eq!(waiting.title, "Airglow");
    assert_eq!(waiting.site, "soundcloud");
    crate::core::pending_match::clear(&path).unwrap();
  }
}
