use super::common_key_events;
use crate::core::action::Action;
use crate::core::app::{App, TrackTable, TrackTableContext};
use crate::tui::event::Key;

pub fn handler(key: Key, app: &mut App) {
  match key {
    k if common_key_events::toward_sidebar_event(k, &app.user_config) => {
      common_key_events::focus_sidebar(app)
    }
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if app.track_table.tracks.is_empty() {
        return;
      }
      app.view.track_table_index = common_key_events::on_down_press_handler(
        &app.track_table.tracks,
        Some(app.view.track_table_index),
      );
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      if app.track_table.tracks.is_empty() {
        return;
      }
      app.view.track_table_index = common_key_events::on_up_press_handler(
        &app.track_table.tracks,
        Some(app.view.track_table_index),
      );
    }
    k if common_key_events::high_event(k) => {
      app.view.track_table_index = common_key_events::on_high_press_handler();
    }
    k if common_key_events::low_event(k) => {
      app.view.track_table_index = common_key_events::on_low_press_handler(&app.track_table.tracks);
    }
    Key::Enter => on_enter(app),
    k if k == app.user_config.keys.next_page => {
      let len = app.track_table.tracks.len();
      if len == 0 {
        return;
      }
      let target = app.view.track_table_index.saturating_add(page_step(app));
      app.view.track_table_index = target.min(len - 1);
    }
    k if k == app.user_config.keys.previous_page => {
      app.view.track_table_index = app.view.track_table_index.saturating_sub(page_step(app));
    }
    Key::Char('w') => {
      app.apply(Action::OpenAddTrackDialog);
    }
    Key::Char('x') => {
      app.apply(Action::OpenRemoveTrackDialog);
    }
    Key::Char('S') => play_random_song(app),
    k if k == app.user_config.keys.jump_to_end => jump_to_end(app),
    k if k == app.user_config.keys.jump_to_start => jump_to_start(app),
    _ if key == app.user_config.keys.add_item_to_queue => on_queue(app),
    _ => {}
  }
}

/// Queue the whole table and start at a random row, so Next/Previous and auto-advance keep
/// working within it. Cross playlists have their own shuffle.
fn play_random_song(app: &mut App) {
  if let Some(TrackTableContext::YouTubePlaylist) = &app.track_table.context {
    let uris: Vec<String> = app
      .track_table
      .tracks
      .iter()
      .filter_map(|track| track.uri.clone())
      .collect();
    if !uris.is_empty() {
      let offset = rand::random_range(0..uris.len());
      app.apply(Action::PlayUris {
        uris,
        offset: Some(offset),
      });
    }
  }
}

fn jump_to_end(app: &mut App) {
  if !app.track_table.tracks.is_empty() {
    app.view.track_table_index = app.track_table.tracks.len() - 1;
  }
}

fn on_enter(app: &mut App) {
  let TrackTable { context, tracks } = &app.track_table;
  let selected_index = &app.view.track_table_index;
  match context {
    Some(TrackTableContext::CrossPlaylist(name)) => {
      // Start the queue from the selected entry; the rest follow in file order.
      let name = name.clone();
      let start = *selected_index;
      app.apply(Action::PlayCrossPlaylist {
        name,
        start,
        shuffle: false,
      });
    }
    Some(TrackTableContext::YouTubePlaylist) => {
      // Queue the whole playlist (in displayed order) and start at the selected track, so
      // Next/Previous/auto-advance have a queue to move through.
      let (uris, offset) = common_key_events::uri_playback_request(
        tracks.iter().map(|track| track.uri.clone()),
        *selected_index,
      );
      if !uris.is_empty() {
        app.apply(Action::PlayUris {
          uris,
          offset: Some(offset.unwrap_or(0)),
        });
      }
    }
    None => {}
  }
}

fn on_queue(app: &mut App) {
  if app.track_table.context.is_none() {
    return;
  }
  if let Some(track) = app
    .track_table
    .tracks
    .get(app.view.track_table_index)
    .cloned()
  {
    app.apply(Action::QueueTrack(track));
  }
}

fn jump_to_start(app: &mut App) {
  app.view.track_table_index = 0;
}

/// Rows one `next_page`/`previous_page` press moves: half the terminal, like vim's Ctrl-D.
fn page_step(app: &App) -> usize {
  usize::from(app.view.size.height / 2).max(1)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::test_helpers::track_info;
  use crate::core::user_config::UserConfig;
  use crate::infra::network::IoEvent;
  use std::sync::mpsc::channel;

  fn app_with_youtube_table() -> (App, std::sync::mpsc::Receiver<IoEvent>) {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.track_table.context = Some(TrackTableContext::YouTubePlaylist);
    app.track_table.tracks = vec![
      track_info("a", "A"),
      track_info("b", "B"),
      track_info("c", "C"),
    ];
    (app, rx)
  }

  #[test]
  fn queue_key_pushes_the_selected_row_to_the_queue() {
    let (mut app, _rx) = app_with_youtube_table();
    app.view.track_table_index = 1;
    on_queue(&mut app);
    assert_eq!(app.native_queue.len(), 1);
    assert_eq!(app.native_queue[0].uri.as_deref(), Some("youtube:track:b"));
  }

  #[test]
  fn empty_track_table_down_event_does_not_panic() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    handler(app.user_config.keys.move_down, &mut app);
    assert_eq!(app.view.track_table_index, 0);
  }

  #[test]
  fn random_play_on_an_empty_table_does_nothing() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.track_table.context = Some(TrackTableContext::YouTubePlaylist);
    play_random_song(&mut app);
    assert!(rx.try_recv().is_err());
  }

  #[test]
  fn page_keys_stay_inside_the_table() {
    let (mut app, _rx) = app_with_youtube_table();
    app.view.size.height = 50;
    handler(app.user_config.keys.next_page, &mut app);
    assert_eq!(app.view.track_table_index, 2);
    handler(app.user_config.keys.previous_page, &mut app);
    assert!(app.view.track_table_index < 2);
  }
}
