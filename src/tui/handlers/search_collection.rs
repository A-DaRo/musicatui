//! Keys on the Album/set detail: the cursor moves over the collection's tracks, Enter plays
//! from the track under it, `a` queues it, `A` queues them all, and `P` saves it to a
//! Playlist. Esc, which returns to the results, is handled by `handlers::handle_escape`.

use super::common_key_events;
use crate::core::app::App;
use crate::tui::event::Key;

/// The cursor after one step down, wrapping from the last track to the first.
fn next_row(count: usize, cursor: Option<usize>) -> usize {
  match cursor {
    Some(index) if index + 1 < count => index + 1,
    _ => 0,
  }
}

/// The cursor after one step up, wrapping from the first track to the last.
fn previous_row(count: usize, cursor: Option<usize>) -> usize {
  match cursor {
    Some(index) if index > 0 => index - 1,
    _ => count.saturating_sub(1),
  }
}

pub fn handler(key: Key, app: &mut App) {
  let count = app.search_collection_tracks().len();
  let cursor = app.view.collection_cursor;
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if count > 0 {
        app.view.collection_cursor = Some(next_row(count, cursor));
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      if count > 0 {
        app.view.collection_cursor = Some(previous_row(count, cursor));
      }
    }
    k if common_key_events::high_event(k) => {
      if count > 0 {
        app.view.collection_cursor = Some(0);
      }
    }
    k if common_key_events::low_event(k) => {
      if count > 0 {
        app.view.collection_cursor = Some(count - 1);
      }
    }
    Key::Enter => {
      if let Some(track) = cursor.and_then(|index| app.search_collection_tracks().get(index)) {
        let track = track.clone();
        app.play_multi_search_track(&track);
      }
    }
    Key::Char('a') => {
      if let Some(track) = cursor.and_then(|index| app.search_collection_tracks().get(index)) {
        let track = track.clone();
        app.enqueue_multi_search_track(&track);
      }
    }
    Key::Char('A') => app.queue_open_collection_tracks(),
    Key::Char('P' | 'w') => {
      if let Some(track) = cursor.and_then(|index| app.search_collection_tracks().get(index)) {
        let track = track.clone();
        app.open_save_overlay_for_track(&track);
      }
    }
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::{RouteId, SearchCollection, SearchSite, View};
  use crate::core::plugin_api::TrackInfo;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;
  use std::time::SystemTime;

  #[test]
  fn the_cursor_wraps_at_both_ends() {
    assert_eq!(next_row(3, Some(2)), 0);
    assert_eq!(next_row(3, Some(0)), 1);
    assert_eq!(next_row(3, None), 0);
    assert_eq!(previous_row(3, Some(0)), 2);
    assert_eq!(previous_row(3, Some(2)), 1);
  }

  fn track(name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(format!("youtube:{name}")),
      name: name.to_string(),
      artists: vec!["Artist".to_string()],
      album: String::new(),
      duration_ms: 1000,
      id: Some(name.to_string()),
      album_id: None,
      artist_refs: vec![],
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    }
  }

  /// An app whose detail is open on a collection of two tracks, with the tracks listed.
  fn detail_app() -> App {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.switch_view(View::Search);
    app.start_multi_source_search("kygo".to_string());
    app.open_search_collection(SearchCollection {
      site: SearchSite::Bandcamp,
      title: "Album".to_string(),
      artist: "Band".to_string(),
      track_count: None,
      url: "https://band.bandcamp.com/album/album".to_string(),
    });
    let generation = app.latest_collection_request();
    app.set_collection_tracks(generation, Ok(vec![track("one"), track("two")]));
    app
  }

  #[test]
  fn esc_returns_from_the_detail_to_the_results() {
    let mut app = detail_app();
    super::super::handle_escape(&mut app);
    assert_eq!(app.get_current_route().id, RouteId::Search);
    assert_ne!(app.get_current_route().id, RouteId::SearchCollection);
  }

  #[test]
  fn capital_a_queues_every_track_of_the_detail() {
    let mut app = detail_app();
    handler(Key::Char('A'), &mut app);
    assert_eq!(app.play_queue().user_len(), 2);
    assert_eq!(app.get_current_route().id, RouteId::SearchCollection);
  }

  #[test]
  fn down_moves_the_detail_cursor_through_its_tracks() {
    let mut app = detail_app();
    assert_eq!(app.view.collection_cursor, Some(0));
    handler(Key::Down, &mut app);
    assert_eq!(app.view.collection_cursor, Some(1));
    handler(Key::Down, &mut app);
    assert_eq!(app.view.collection_cursor, Some(0));
  }
}
