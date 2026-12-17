//! The Player view (key 4): the playing track, or a track another screen previewed. The playback
//! keys are global; this view adds the track actions. Its letters (`a`, `o`, `P`, `v`, `r`) come
//! before the globals that share them, since the view needs them.

use crate::core::app::{App, LikeTarget};
use crate::core::plugin_api::TrackInfo;
use crate::infra::media_metadata::current_playback_snapshot;
use crate::tui::event::Key;

/// The keys the Player view takes before the global bindings that share their letters.
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char('a' | 'o' | 'P' | 'v' | 'r' | 'L') | Key::Enter
  )
}

pub fn handler(key: Key, app: &mut App) {
  match app.player_preview().cloned() {
    Some(track) => preview_handler(key, app, &track),
    None => playing_handler(key, app),
  }
}

/// The keys of a preview: play it, queue it, sample it, save it or open its page.
fn preview_handler(key: Key, app: &mut App, track: &TrackInfo) {
  match key {
    Key::Enter => app.play_multi_search_track(track),
    Key::Char('a') => app.enqueue_multi_search_track(track),
    Key::Char('v') => app.toggle_player_sample(track),
    Key::Char('P') => app.open_save_overlay_for_track(track),
    Key::Char('o') => app.open_track_page(track.uri.as_deref()),
    Key::Char('L') => app.toggle_like(LikeTarget::from_track(track)),
    _ => {}
  }
}

/// The keys while the playing track shows: save it, open its page, re-match its copies.
fn playing_handler(key: Key, app: &mut App) {
  match key {
    Key::Char('P') => app.open_save_overlay_for_now_playing(),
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
