use super::common_key_events;
use crate::core::action::{Action, OpenTarget};
use crate::core::app::{
  next_focus, step_focus, ActiveBlock, App, DialogContext, MultiSearchRow, RouteId,
  SearchResultBlock, SearchSite,
};
use crate::core::plugin_api::{ShowInfo, TrackInfo};
use crate::core::source::Source;
use crate::tui::event::Key;

fn handle_down_press_on_selected_block(app: &mut App) {
  // Start selecting within the selected block
  match app.view.search_selected_block {
    SearchResultBlock::AlbumSearch => {
      if let Some(result) = &app.search_results().albums {
        let next_index = common_key_events::on_down_press_handler(
          &result.items,
          app.view.search_selected_album_index,
        );
        app.view.search_selected_album_index = Some(next_index);
      }
    }
    SearchResultBlock::SongSearch => {
      if let Some(result) = &app.search_results().tracks {
        let next_index = common_key_events::on_down_press_handler(
          &result.items,
          app.view.search_selected_tracks_index,
        );
        app.view.search_selected_tracks_index = Some(next_index);
      }
    }
    SearchResultBlock::ArtistSearch => {
      if let Some(result) = &app.search_results().artists {
        let next_index = common_key_events::on_down_press_handler(
          &result.items,
          app.view.search_selected_artists_index,
        );
        app.view.search_selected_artists_index = Some(next_index);
      }
    }
    SearchResultBlock::PlaylistSearch => {
      if let Some(result) = &app.search_results().playlists {
        let next_index = common_key_events::on_down_press_handler(
          &result.items,
          app.view.search_selected_playlists_index,
        );
        app.view.search_selected_playlists_index = Some(next_index);
      }
    }
    SearchResultBlock::ShowSearch => {
      if let Some(result) = &app.search_results().shows {
        let next_index = common_key_events::on_down_press_handler(
          &result.items,
          app.view.search_selected_shows_index,
        );
        app.view.search_selected_shows_index = Some(next_index);
      }
    }
    SearchResultBlock::Empty => {}
  }
}

fn handle_down_press_on_hovered_block(app: &mut App) {
  match app.view.search_hovered_block {
    SearchResultBlock::AlbumSearch => {
      app.view.search_hovered_block = SearchResultBlock::ShowSearch;
    }
    SearchResultBlock::SongSearch => {
      app.view.search_hovered_block = SearchResultBlock::AlbumSearch;
    }
    SearchResultBlock::ArtistSearch => {
      app.view.search_hovered_block = SearchResultBlock::PlaylistSearch;
    }
    SearchResultBlock::PlaylistSearch => {
      app.view.search_hovered_block = SearchResultBlock::ShowSearch;
    }
    SearchResultBlock::ShowSearch => {
      app.view.search_hovered_block = SearchResultBlock::SongSearch;
    }
    SearchResultBlock::Empty => {}
  }
}

fn handle_up_press_on_selected_block(app: &mut App) {
  // Start selecting within the selected block
  match app.view.search_selected_block {
    SearchResultBlock::AlbumSearch => {
      if let Some(result) = &app.search_results().albums {
        let next_index = common_key_events::on_up_press_handler(
          &result.items,
          app.view.search_selected_album_index,
        );
        app.view.search_selected_album_index = Some(next_index);
      }
    }
    SearchResultBlock::SongSearch => {
      if let Some(result) = &app.search_results().tracks {
        let next_index = common_key_events::on_up_press_handler(
          &result.items,
          app.view.search_selected_tracks_index,
        );
        app.view.search_selected_tracks_index = Some(next_index);
      }
    }
    SearchResultBlock::ArtistSearch => {
      if let Some(result) = &app.search_results().artists {
        let next_index = common_key_events::on_up_press_handler(
          &result.items,
          app.view.search_selected_artists_index,
        );
        app.view.search_selected_artists_index = Some(next_index);
      }
    }
    SearchResultBlock::PlaylistSearch => {
      if let Some(result) = &app.search_results().playlists {
        let next_index = common_key_events::on_up_press_handler(
          &result.items,
          app.view.search_selected_playlists_index,
        );
        app.view.search_selected_playlists_index = Some(next_index);
      }
    }
    SearchResultBlock::ShowSearch => {
      if let Some(result) = &app.search_results().shows {
        let next_index = common_key_events::on_up_press_handler(
          &result.items,
          app.view.search_selected_shows_index,
        );
        app.view.search_selected_shows_index = Some(next_index);
      }
    }
    SearchResultBlock::Empty => {}
  }
}

fn handle_up_press_on_hovered_block(app: &mut App) {
  match app.view.search_hovered_block {
    SearchResultBlock::AlbumSearch => {
      app.view.search_hovered_block = SearchResultBlock::SongSearch;
    }
    SearchResultBlock::SongSearch => {
      app.view.search_hovered_block = SearchResultBlock::ShowSearch;
    }
    SearchResultBlock::ArtistSearch => {
      app.view.search_hovered_block = SearchResultBlock::ShowSearch;
    }
    SearchResultBlock::PlaylistSearch => {
      app.view.search_hovered_block = SearchResultBlock::ArtistSearch;
    }
    SearchResultBlock::ShowSearch => {
      app.view.search_hovered_block = SearchResultBlock::AlbumSearch;
    }
    SearchResultBlock::Empty => {}
  }
}

fn handle_high_press_on_selected_block(app: &mut App) {
  match app.view.search_selected_block {
    SearchResultBlock::AlbumSearch => {
      if let Some(_result) = &app.search_results().albums {
        let next_index = common_key_events::on_high_press_handler();
        app.view.search_selected_album_index = Some(next_index);
      }
    }
    SearchResultBlock::SongSearch => {
      if let Some(_result) = &app.search_results().tracks {
        let next_index = common_key_events::on_high_press_handler();
        app.view.search_selected_tracks_index = Some(next_index);
      }
    }
    SearchResultBlock::ArtistSearch => {
      if let Some(_result) = &app.search_results().artists {
        let next_index = common_key_events::on_high_press_handler();
        app.view.search_selected_artists_index = Some(next_index);
      }
    }
    SearchResultBlock::PlaylistSearch => {
      if let Some(_result) = &app.search_results().playlists {
        let next_index = common_key_events::on_high_press_handler();
        app.view.search_selected_playlists_index = Some(next_index);
      }
    }
    SearchResultBlock::ShowSearch => {
      if let Some(_result) = &app.search_results().shows {
        let next_index = common_key_events::on_high_press_handler();
        app.view.search_selected_shows_index = Some(next_index);
      }
    }
    SearchResultBlock::Empty => {}
  }
}

fn handle_low_press_on_selected_block(app: &mut App) {
  match app.view.search_selected_block {
    SearchResultBlock::AlbumSearch => {
      if let Some(result) = &app.search_results().albums {
        let next_index = common_key_events::on_low_press_handler(&result.items);
        app.view.search_selected_album_index = Some(next_index);
      }
    }
    SearchResultBlock::SongSearch => {
      if let Some(result) = &app.search_results().tracks {
        let next_index = common_key_events::on_low_press_handler(&result.items);
        app.view.search_selected_tracks_index = Some(next_index);
      }
    }
    SearchResultBlock::ArtistSearch => {
      if let Some(result) = &app.search_results().artists {
        let next_index = common_key_events::on_low_press_handler(&result.items);
        app.view.search_selected_artists_index = Some(next_index);
      }
    }
    SearchResultBlock::PlaylistSearch => {
      if let Some(result) = &app.search_results().playlists {
        let next_index = common_key_events::on_low_press_handler(&result.items);
        app.view.search_selected_playlists_index = Some(next_index);
      }
    }
    SearchResultBlock::ShowSearch => {
      if let Some(result) = &app.search_results().shows {
        let next_index = common_key_events::on_low_press_handler(&result.items);
        app.view.search_selected_shows_index = Some(next_index);
      }
    }
    SearchResultBlock::Empty => {}
  }
}

fn handle_add_item_to_queue(app: &mut App) {
  if let SearchResultBlock::SongSearch = app.view.search_selected_block {
    let track = app.view.search_selected_tracks_index.and_then(|index| {
      app
        .search_results()
        .tracks
        .as_ref()
        .and_then(|tracks| tracks.items.get(index).cloned())
    });
    if let Some(track) = track {
      app.apply(Action::QueueTrack(track));
    }
  }
}

/// The highlighted album's id; `.get()` guards a stale index.
fn selected_search_album_id(app: &App) -> Option<String> {
  let index = app.view.search_selected_album_index?;
  app
    .search_results()
    .albums
    .as_ref()?
    .items
    .get(index)?
    .id
    .clone()
}

/// The highlighted artist's (id, name).
fn selected_search_artist_identity(app: &App) -> Option<(String, String)> {
  let index = app.view.search_selected_artists_index?;
  let artist = app.search_results().artists.as_ref()?.items.get(index)?;
  Some((artist.id.clone()?, artist.name.clone()))
}

/// The highlighted track row; `None` without a selection.
fn selected_search_track_row(app: &App) -> Option<&TrackInfo> {
  let index = app.view.search_selected_tracks_index?;
  app.search_results().tracks.as_ref()?.items.get(index)
}

/// The highlighted show row; `None` without a selection.
fn selected_search_show_row(app: &App) -> Option<&ShowInfo> {
  let index = app.view.search_selected_shows_index?;
  app.search_results().shows.as_ref()?.items.get(index)
}

/// The highlighted show's Spotify id, for the save/unsave keys.
fn selected_search_show_id(app: &App) -> Option<String> {
  selected_search_show_row(app)?.id.clone()
}

fn handle_enter_event_on_selected_block(app: &mut App) {
  match &app.view.search_selected_block {
    SearchResultBlock::AlbumSearch => {
      if let Some(id) = selected_search_album_id(app) {
        app.apply(Action::Open(OpenTarget::Album {
          id,
          from_search: true,
        }));
      }
    }
    SearchResultBlock::SongSearch => {
      let Some(paged) = app.search_results().tracks.as_ref() else {
        return;
      };
      // No selection: an out-of-range index yields `offset: None`.
      let selected = app
        .view
        .search_selected_tracks_index
        .unwrap_or(paged.items.len());
      let (uris, offset) = common_key_events::uri_playback_request(
        paged.items.iter().map(|track| track.uri.clone()),
        selected,
      );
      app.apply(Action::PlayUris { uris, offset });
    }
    SearchResultBlock::ArtistSearch => {
      if let Some((id, name)) = selected_search_artist_identity(app) {
        app.apply(Action::Open(OpenTarget::Artist { id, name }));
      }
    }
    SearchResultBlock::PlaylistSearch => {
      // Go to playlist tracks table: navigates immediately with the cleared
      // table as the loading state (see open_playlist_tracks).
      if let Some(id) = app.selected_search_result_playlist_id() {
        app.apply(Action::Open(OpenTarget::Playlist {
          id,
          from_search: true,
        }));
      }
    }
    SearchResultBlock::ShowSearch => {
      // OpenShowEpisodes populates app.library().show_episodes (opening the show
      // by id sets EpisodeTableContext::Full but does NOT populate it, leaving
      // a blank episode list). `show` is already a domain ShowInfo.
      if let Some(show) = selected_search_show_row(app).cloned() {
        app.apply(Action::OpenShowEpisodes(show));
      }
    }
    SearchResultBlock::Empty => {}
  };
}

fn handle_enter_event_on_hovered_block(app: &mut App) {
  match app.view.search_hovered_block {
    SearchResultBlock::AlbumSearch => {
      let next_index = app.view.search_selected_album_index.unwrap_or(0);

      app.view.search_selected_album_index = Some(next_index);
      app.view.search_selected_block = SearchResultBlock::AlbumSearch;
    }
    SearchResultBlock::SongSearch => {
      let next_index = app.view.search_selected_tracks_index.unwrap_or(0);

      app.view.search_selected_tracks_index = Some(next_index);
      app.view.search_selected_block = SearchResultBlock::SongSearch;
    }
    SearchResultBlock::ArtistSearch => {
      let next_index = app.view.search_selected_artists_index.unwrap_or(0);

      app.view.search_selected_artists_index = Some(next_index);
      app.view.search_selected_block = SearchResultBlock::ArtistSearch;
    }
    SearchResultBlock::PlaylistSearch => {
      let next_index = app.view.search_selected_playlists_index.unwrap_or(0);

      app.view.search_selected_playlists_index = Some(next_index);
      app.view.search_selected_block = SearchResultBlock::PlaylistSearch;
    }
    SearchResultBlock::ShowSearch => {
      let next_index = app.view.search_selected_shows_index.unwrap_or(0);

      app.view.search_selected_shows_index = Some(next_index);
      app.view.search_selected_block = SearchResultBlock::ShowSearch;
    }
    SearchResultBlock::Empty => {}
  };
}

fn handle_recommended_tracks(app: &mut App) {
  match app.view.search_selected_block {
    SearchResultBlock::AlbumSearch => {}
    SearchResultBlock::SongSearch => {
      if let Some(index) = app.view.search_selected_tracks_index {
        let identity = app
          .search_results()
          .tracks
          .as_ref()
          .and_then(|paged| paged.items.get(index))
          .and_then(|track| Some((track.id.clone()?, track.name.clone())));
        if let Some((id, name)) = identity {
          app.apply(Action::RecommendFromTrackId { id, name });
        }
      };
    }
    SearchResultBlock::ArtistSearch => {
      if let Some((id, name)) = selected_search_artist_identity(app) {
        app.apply(Action::RecommendFromArtist { id, name });
      }
    }
    SearchResultBlock::PlaylistSearch => {}
    SearchResultBlock::ShowSearch => {}
    SearchResultBlock::Empty => {}
  }
}

fn selected_radio_station(app: &App) -> Option<TrackInfo> {
  let index = app.view.search_selected_tracks_index?;
  app
    .search_results()
    .tracks
    .as_ref()?
    .items
    .get(index)
    .cloned()
}

pub(super) fn favorite_selected_radio_station(app: &mut App) {
  let Some(station) = selected_radio_station(app) else {
    app.set_status_message(app.strings().status.app.no_radio_selected.to_string(), 4);
    return;
  };
  app.apply(Action::FavoriteRadioStation(station));
}

#[cfg(feature = "internet-radio")]
pub(super) fn favorite_current_radio_station(app: &mut App) -> bool {
  let Some(station) = app
    .radio_playback
    .as_ref()
    .map(|session| session.station.clone())
  else {
    return false;
  };
  app.apply(Action::FavoriteRadioStation(station));
  true
}

#[cfg(not(feature = "internet-radio"))]
pub(super) fn favorite_current_radio_station(_app: &mut App) -> bool {
  false
}

/// Key handling for the internet-radio results view: a single full-area
/// Stations panel (see `draw_radio_station_results`), backed by the
/// `SongSearch` block. Navigation is pinned to that one block so focus can
/// never wander into the four Spotify-only blocks that aren't drawn, and
/// Enter plays the highlighted station directly (no select-the-block first —
/// there is only one block). Spotify-only actions (`w`/`D`/`r`/queue) are
/// inert here.
fn handle_radio_key(key: Key, app: &mut App) {
  // Whatever mouse hovering or stale state did, the only visible block is
  // the station list.
  app.view.search_hovered_block = SearchResultBlock::SongSearch;
  match key {
    Key::Esc => {
      app.view.search_selected_block = SearchResultBlock::Empty;
    }
    k if common_key_events::toward_sidebar_event(k, &app.user_config) => {
      app.view.search_selected_block = SearchResultBlock::Empty;
      common_key_events::focus_sidebar(app);
    }
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      app.view.search_selected_block = SearchResultBlock::SongSearch;
      handle_down_press_on_selected_block(app);
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.search_selected_block = SearchResultBlock::SongSearch;
      handle_up_press_on_selected_block(app);
    }
    k if common_key_events::high_event(k) => {
      app.view.search_selected_block = SearchResultBlock::SongSearch;
      handle_high_press_on_selected_block(app);
    }
    k if common_key_events::low_event(k) => {
      app.view.search_selected_block = SearchResultBlock::SongSearch;
      handle_low_press_on_selected_block(app);
    }
    k if k == app.user_config.keys.like_track => {
      app.view.search_selected_block = SearchResultBlock::SongSearch;
      favorite_selected_radio_station(app);
    }
    Key::Enter => {
      app.view.search_selected_block = SearchResultBlock::SongSearch;
      handle_enter_event_on_selected_block(app);
    }
    _ => {}
  }
}

/// The row under the cursor of one box of the combined search.
fn selected_multi_row(app: &App, site: SearchSite) -> Option<MultiSearchRow> {
  let index = app.view.multi_search_cursor[site.index()]?;
  app.multi_search_row(site, index)
}

/// The track under the cursor of one box, when the row there is a track.
fn selected_multi_track(app: &App, site: SearchSite) -> Option<TrackInfo> {
  match selected_multi_row(app, site)? {
    MultiSearchRow::Track(track) => Some(track),
    MultiSearchRow::Collection(_) => None,
  }
}

/// Keys while the combined three-source search is on screen. Left and Right move
/// between boxes, Tab moves on and wraps. Up and Down move the cursor in the
/// focused box. Enter plays a track from its highlighted row, or opens an album or
/// playlist. `a` queues a track, or every track of a collection, `A` queues the
/// collection's tracks. On a track, `i` opens it in the Player view as a preview, `I` adds it to
/// the Inbox, `v` plays its 30-second sample and `o` opens its web page. Collections take no
/// preview, sample, web page or Inbox entry: those keys say so in the status line.
fn handle_multi_search_key(key: Key, app: &mut App) {
  let last = SearchSite::ALL.len() - 1;
  let focus = app.view.multi_search_focus.min(last);
  let site = SearchSite::ALL[focus];
  let index = site.index();
  let row = selected_multi_row(app, site);
  match key {
    k if common_key_events::left_event(k, &app.user_config.keys) && focus > 0 => {
      app.view.multi_search_focus = step_focus(focus, false);
    }
    k if common_key_events::right_event(k, &app.user_config.keys) && focus < last => {
      app.view.multi_search_focus = step_focus(focus, true);
    }
    Key::Tab | Key::Char('l') => app.view.multi_search_focus = next_focus(focus),
    Key::Char('h') => {
      app.view.multi_search_focus = (focus + last) % SearchSite::ALL.len();
    }
    Key::Char('m') => {
      if let Some(track) = selected_multi_track(app, site) {
        app.multi_search_mark(&track);
      }
    }
    Key::Char('P') => match row {
      Some(MultiSearchRow::Track(track)) => app.open_save_overlay_for_track(&track),
      Some(MultiSearchRow::Collection(_)) => app.set_status_message(
        "Save one track at a time: open the album or set with Enter, then press P on a track",
        4,
      ),
      None => {}
    },
    k if common_key_events::toward_sidebar_event(k, &app.user_config) => {
      common_key_events::focus_sidebar(app);
    }
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      let count = app.multi_search_row_count(site);
      if count > 0 {
        let cursor = app.view.multi_search_cursor[index];
        app.view.multi_search_cursor[index] = Some(match cursor {
          Some(i) if i + 1 < count => i + 1,
          _ => 0,
        });
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      let count = app.multi_search_row_count(site);
      if count > 0 {
        let cursor = app.view.multi_search_cursor[index];
        app.view.multi_search_cursor[index] = Some(match cursor {
          Some(i) if i > 0 => i - 1,
          _ => count - 1,
        });
      }
    }
    k if common_key_events::high_event(k) => {
      if app.multi_search_row_count(site) > 0 {
        app.view.multi_search_cursor[index] = Some(common_key_events::on_high_press_handler());
      }
    }
    k if common_key_events::low_event(k) => {
      let count = app.multi_search_row_count(site);
      if count > 0 {
        app.view.multi_search_cursor[index] = Some(count - 1);
      }
    }
    Key::Enter => match row {
      Some(MultiSearchRow::Track(track)) => app.play_multi_search_track(&track),
      Some(MultiSearchRow::Collection(collection)) => app.open_search_collection(collection),
      None => {}
    },
    Key::Char('a') => match row {
      Some(MultiSearchRow::Track(track)) => app.enqueue_multi_search_track(&track),
      Some(MultiSearchRow::Collection(collection)) => app.queue_search_collection(collection),
      None => {}
    },
    Key::Char('A') => {
      if let Some(MultiSearchRow::Collection(collection)) = row {
        app.queue_search_collection(collection);
      }
    }
    Key::Char('w') => {
      if let Some(track) = selected_multi_track(app, site) {
        app.begin_multi_search_playlist_add(&track);
      }
    }
    Key::Char('i') => match row {
      Some(MultiSearchRow::Track(track)) => app.open_player_preview(track),
      Some(MultiSearchRow::Collection(_)) => {
        app.set_status_message("Albums and sets have no preview: open one with Enter", 3)
      }
      None => {}
    },
    Key::Char('I') => match row {
      Some(MultiSearchRow::Track(track)) => app.add_multi_search_track_to_inbox(&track),
      Some(MultiSearchRow::Collection(_)) => app.set_status_message(
        "Albums and sets do not go to the Inbox: open one with Enter and add a track",
        4,
      ),
      None => {}
    },
    Key::Char('v') => match row {
      Some(MultiSearchRow::Track(track)) => app.toggle_player_sample(&track),
      Some(MultiSearchRow::Collection(_)) => app.set_status_message(
        "Albums and sets have no sample: open one with Enter and press v on a track",
        4,
      ),
      None => {}
    },
    Key::Char('o') => match row {
      Some(MultiSearchRow::Track(track)) => app.open_track_page(track.uri.as_deref()),
      Some(MultiSearchRow::Collection(_)) => app.set_status_message(
        "Albums and sets have no web page of their own: open one with Enter and press o on a track",
        4,
      ),
      None => {}
    },
    _ if key == app.user_config.keys.add_item_to_queue => match row {
      Some(MultiSearchRow::Track(track)) => {
        app.apply(Action::QueueTrack(track));
      }
      Some(MultiSearchRow::Collection(collection)) => app.queue_search_collection(collection),
      None => {}
    },
    _ => {}
  }
}

pub fn handler(key: Key, app: &mut App) {
  if app.multi_search().is_some() {
    handle_multi_search_key(key, app);
    return;
  }
  if app.active_source == Source::Radio {
    handle_radio_key(key, app);
    return;
  }
  match key {
    Key::Esc => {
      app.view.search_selected_block = SearchResultBlock::Empty;
    }
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if app.view.search_selected_block != SearchResultBlock::Empty {
        handle_down_press_on_selected_block(app);
      } else {
        handle_down_press_on_hovered_block(app);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      if app.view.search_selected_block != SearchResultBlock::Empty {
        handle_up_press_on_selected_block(app);
      } else {
        handle_up_press_on_hovered_block(app);
      }
    }
    k if common_key_events::left_event(k, &app.user_config.keys) => {
      app.view.search_selected_block = SearchResultBlock::Empty;
      match app.view.search_hovered_block {
        SearchResultBlock::AlbumSearch => {
          if !common_key_events::sidebar_on_right(&app.user_config) {
            common_key_events::focus_sidebar(app);
          } else {
            app.view.search_hovered_block = SearchResultBlock::PlaylistSearch;
          }
        }
        SearchResultBlock::SongSearch => {
          if !common_key_events::sidebar_on_right(&app.user_config) {
            common_key_events::focus_sidebar(app);
          } else {
            app.view.search_hovered_block = SearchResultBlock::ArtistSearch;
          }
        }
        SearchResultBlock::ArtistSearch => {
          app.view.search_hovered_block = SearchResultBlock::SongSearch;
        }
        SearchResultBlock::PlaylistSearch => {
          app.view.search_hovered_block = SearchResultBlock::AlbumSearch;
        }
        SearchResultBlock::ShowSearch => {
          if !common_key_events::sidebar_on_right(&app.user_config) {
            common_key_events::focus_sidebar(app);
          }
        }
        SearchResultBlock::Empty => {}
      }
    }
    k if common_key_events::right_event(k, &app.user_config.keys) => {
      app.view.search_selected_block = SearchResultBlock::Empty;
      match app.view.search_hovered_block {
        SearchResultBlock::AlbumSearch => {
          app.view.search_hovered_block = SearchResultBlock::PlaylistSearch;
        }
        SearchResultBlock::SongSearch => {
          app.view.search_hovered_block = SearchResultBlock::ArtistSearch;
        }
        SearchResultBlock::ArtistSearch => {
          if common_key_events::sidebar_on_right(&app.user_config) {
            common_key_events::focus_sidebar(app);
          } else {
            app.view.search_hovered_block = SearchResultBlock::SongSearch;
          }
        }
        SearchResultBlock::PlaylistSearch => {
          if common_key_events::sidebar_on_right(&app.user_config) {
            common_key_events::focus_sidebar(app);
          } else {
            app.view.search_hovered_block = SearchResultBlock::AlbumSearch;
          }
        }
        SearchResultBlock::ShowSearch => {
          if common_key_events::sidebar_on_right(&app.user_config) {
            common_key_events::focus_sidebar(app);
          }
        }
        SearchResultBlock::Empty => {}
      }
    }
    k if common_key_events::high_event(k)
      && app.view.search_selected_block != SearchResultBlock::Empty =>
    {
      handle_high_press_on_selected_block(app);
    }
    k if common_key_events::low_event(k)
      && app.view.search_selected_block != SearchResultBlock::Empty =>
    {
      handle_low_press_on_selected_block(app)
    }
    // Handle pressing enter when block is selected to start playing track
    Key::Enter => match app.view.search_selected_block {
      SearchResultBlock::Empty => handle_enter_event_on_hovered_block(app),
      _ => handle_enter_event_on_selected_block(app),
    },
    Key::Char('w') => match app.view.search_selected_block {
      SearchResultBlock::AlbumSearch => {
        if let Some(id) = selected_search_album_id(app) {
          app.apply(Action::SaveAlbum(id));
        }
      }
      SearchResultBlock::SongSearch => {
        let track =
          selected_search_track_row(app).map(|track| (track.id.clone(), track.name.clone()));
        if let Some((track_id, track_name)) = track {
          app.apply(Action::OpenAddTrackDialogFor {
            track_id,
            track_name,
          });
        }
      }
      SearchResultBlock::ArtistSearch => {
        if let Some((id, _name)) = selected_search_artist_identity(app) {
          app.apply(Action::FollowArtist(id));
        }
      }
      SearchResultBlock::PlaylistSearch => {
        if let Some(id) = app.selected_search_result_playlist_id() {
          app.apply(Action::FollowPlaylist(id));
        }
      }
      SearchResultBlock::ShowSearch => {
        if let Some(id) = selected_search_show_id(app) {
          app.apply(Action::SaveShow(id));
        }
      }
      SearchResultBlock::Empty => {}
    },
    Key::Char('D') => match app.view.search_selected_block {
      SearchResultBlock::AlbumSearch => {
        if let Some(id) = selected_search_album_id(app) {
          app.apply(Action::UnsaveAlbum(id));
        }
      }
      SearchResultBlock::SongSearch => {}
      SearchResultBlock::ArtistSearch => {
        if let Some((id, _name)) = selected_search_artist_identity(app) {
          app.apply(Action::UnfollowArtist(id));
        }
      }
      SearchResultBlock::PlaylistSearch => {
        if let (Some(playlists), Some(selected_index)) = (
          &app.search_results().playlists,
          app.view.search_selected_playlists_index,
        ) {
          if let Some(selected_playlist) = playlists.items.get(selected_index) {
            let selected_playlist = selected_playlist.name.clone();
            app.view.dialog = Some(selected_playlist);
            app.view.confirm = false;

            app.push_navigation_stack(
              RouteId::Dialog,
              ActiveBlock::Dialog(DialogContext::PlaylistSearch),
            );
          }
        }
      }
      SearchResultBlock::ShowSearch => {
        if let Some(id) = selected_search_show_id(app) {
          app.apply(Action::UnsaveShow(id));
        }
      }
      SearchResultBlock::Empty => {}
    },
    Key::Char('r') => handle_recommended_tracks(app),
    _ if key == app.user_config.keys.add_item_to_queue => handle_add_item_to_queue(app),
    Key::Char('s') => handle_save_track_event(app),
    _ => {}
  }
}

fn handle_save_track_event(app: &mut App) {
  if let SearchResultBlock::SongSearch = app.view.search_selected_block {
    let uri = app.view.search_selected_tracks_index.and_then(|index| {
      app
        .search_results()
        .tracks
        .as_ref()
        .and_then(|tracks| tracks.items.get(index))
        .and_then(|track| track.uri.clone())
    });
    if let Some(uri) = uri {
      app.apply(Action::ToggleSaveTrack(uri));
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::{
    app::{ActiveBlock, RouteId, TrackTableContext, View},
    pagination::Paged,
    plugin_api::TrackInfo,
    test_helpers::{full_track, playlist_info, user_info},
    user_config::UserConfig,
  };
  use crate::infra::network::IoEvent;
  use std::{sync::mpsc::channel, time::SystemTime};

  fn station(uri: &str, name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(uri.to_string()),
      name: name.to_string(),
      artists: vec!["ambient".to_string()],
      album: "US \u{2022} MP3 \u{2022} 128 kbps".to_string(),
      duration_ms: 0,
      id: None,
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

  /// Radio results are a single panel: navigation must stay pinned to the
  /// SongSearch block (the others aren't drawn) and Enter must start the
  /// highlighted station.
  #[test]
  fn radio_results_pin_navigation_and_enter_plays_station() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.active_source = Source::Radio;
    app.set_search_results(crate::core::app::SearchResult {
      tracks: Some(Paged {
        items: vec![
          station("radio:https://a.example/one", "One FM"),
          station("radio:https://b.example/two", "Two FM"),
        ],
        total: 2,
        ..Default::default()
      }),
      ..Default::default()
    });
    app.view.search_selected_tracks_index = Some(0);
    app.view.search_hovered_block = SearchResultBlock::SongSearch;
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    // Down/right-style keys must never hover/select another block.
    handler(Key::Down, &mut app);
    assert_eq!(app.view.search_hovered_block, SearchResultBlock::SongSearch);
    assert_eq!(
      app.view.search_selected_block,
      SearchResultBlock::SongSearch
    );
    assert_eq!(app.view.search_selected_tracks_index, Some(1));

    // Enter plays the highlighted station via the shared StartPlayback path.
    handler(Key::Enter, &mut app);
    match rx.try_recv().unwrap() {
      IoEvent::StartPlayback(None, Some(uris), Some(1)) => {
        assert_eq!(uris[1], "radio:https://b.example/two");
      }
      _ => panic!("expected a StartPlayback of the station uris"),
    }
  }

  #[test]
  fn radio_results_favorite_key_saves_selected_station() {
    use crate::core::user_config::UserConfigPaths;

    let dir = tempfile::tempdir().unwrap();
    let mut user_config = UserConfig::new();
    user_config.path_to_config = Some(UserConfigPaths {
      config_file_path: dir.path().join("config.yml"),
    });
    let (tx, _rx) = channel();
    let mut app = App::new(tx, user_config, Some(SystemTime::now()));
    app.state_path = Some(dir.path().join("state.yml"));
    app.active_source = Source::Radio;
    app.set_search_results(crate::core::app::SearchResult {
      tracks: Some(Paged {
        items: vec![station(
          "radio:https://ice1.somafm.com/groovesalad-128-mp3",
          "Groove Salad",
        )],
        total: 1,
        ..Default::default()
      }),
      ..Default::default()
    });
    app.view.search_selected_tracks_index = Some(0);
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    let favorite_key = app.user_config.keys.like_track;
    handler(favorite_key, &mut app);

    assert_eq!(app.runtime_state.radio_stations.len(), 1);
    assert_eq!(
      app.runtime_state.radio_stations[0].url,
      "https://ice1.somafm.com/groovesalad-128-mp3"
    );
    assert_eq!(app.radio_stations().len(), 1);
    assert_eq!(
      app.status_message(),
      Some("Favorited radio station: Groove Salad")
    );
  }

  #[test]
  fn pressing_w_on_search_song_opens_add_to_playlist_picker() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    *app.user_mut() = Some(user_info("spotatui-owner"));
    *app.playlists_mut() = Some(Paged {
      total: 1,
      ..Default::default()
    });
    *app.all_playlists_mut() = vec![playlist_info(
      "37i9dQZF1DXcBWIGoYBM5M",
      "Owned Playlist",
      "spotatui-owner",
      false,
    )];
    app.set_search_results(crate::core::app::SearchResult {
      tracks: Some(Paged {
        items: vec![TrackInfo::from(&full_track(
          "0000000000000000000001",
          "Search Track",
        ))],
        offset: 0,
        limit: 1,
        total: 1,
        next: None,
        previous: None,
      }),
      ..Default::default()
    });
    app.view.search_selected_block = SearchResultBlock::SongSearch;
    app.view.search_selected_tracks_index = Some(0);
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    handler(Key::Char('w'), &mut app);

    assert_eq!(
      app
        .pending_playlist_track_add
        .as_ref()
        .map(|pending| pending.track_name.as_str()),
      Some("Search Track")
    );
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::AddTrackToPlaylistPicker)
    );
  }

  /// Issue #348 regression: `s` on a highlighted search-result track must
  /// toggle its saved/liked state, matching the track-table binding shown in
  /// the help menu ("Save track in list or table").
  #[test]
  fn pressing_s_on_search_song_toggles_saved_track() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.set_search_results(crate::core::app::SearchResult {
      tracks: Some(Paged {
        items: vec![TrackInfo::from(&full_track(
          "0000000000000000000001",
          "Search Track",
        ))],
        offset: 0,
        limit: 1,
        total: 1,
        next: None,
        previous: None,
      }),
      ..Default::default()
    });
    app.view.search_selected_block = SearchResultBlock::SongSearch;
    app.view.search_selected_tracks_index = Some(0);
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    handler(Key::Char('s'), &mut app);

    match rx.try_recv().unwrap() {
      IoEvent::ToggleSaveTrack(uri) => {
        assert_eq!(uri, "spotify:track:0000000000000000000001");
      }
      _ => panic!("expected a ToggleSaveTrack for the selected search track"),
    }
  }

  /// panic-1 regression: a stale `selected_playlists_index` left over from a
  /// longer search page must not panic when a shorter page has since replaced
  /// it (the root-cause clamp lives in `infra/network/search.rs`; this test
  /// guards the handler-side defense in depth: `.get()` instead of `[..]`).
  #[test]
  fn pressing_shift_d_with_stale_index_past_shorter_playlist_page_does_not_panic() {
    let (_tx, _rx) = channel();
    let mut app = App::new(_tx, UserConfig::new(), Some(SystemTime::now()));
    app.set_search_results(crate::core::app::SearchResult {
      playlists: Some(Paged {
        items: vec![playlist_info(
          "37i9dQZF1DXcBWIGoYBM5M",
          "Only Playlist",
          "spotatui-owner",
          false,
        )],
        offset: 0,
        limit: 1,
        total: 1,
        next: None,
        previous: None,
      }),
      ..Default::default()
    });
    // Stale index from a previous, longer page — out of range for the page above.
    app.view.search_selected_playlists_index = Some(20);
    app.view.search_selected_block = SearchResultBlock::PlaylistSearch;
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    // Must not panic.
    handler(Key::Char('D'), &mut app);

    // Out-of-range index: the dialog is not opened (no-op), matching sibling
    // `.get()`-guarded handlers elsewhere in this file.
    assert!(app.view.dialog.is_none());
  }

  #[test]
  fn right_and_tab_move_focus_between_the_three_source_boxes() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    assert_eq!(app.view.multi_search_focus, 0);

    handler(Key::Right, &mut app);
    assert_eq!(app.view.multi_search_focus, 1);
    handler(Key::Right, &mut app);
    assert_eq!(app.view.multi_search_focus, 2);
    handler(Key::Right, &mut app);
    assert_eq!(
      app.view.multi_search_focus, 2,
      "arrows stop at the last box"
    );
    handler(Key::Tab, &mut app);
    assert_eq!(app.view.multi_search_focus, 0, "Tab wraps to the first box");
  }

  fn result_track(name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(format!("youtube:{name}")),
      name: name.to_string(),
      artists: vec!["Artist".to_string()],
      album: String::new(),
      duration_ms: 180_000,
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

  #[test]
  fn enter_on_a_result_in_total_mode_leaves_total_for_partial() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app
      .play_queue_mut()
      .set_mode(crate::core::engine::AlgoMode::Total);
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("one")]));

    handler(Key::Enter, &mut app);

    assert_eq!(
      app.play_queue().mode(),
      crate::core::engine::AlgoMode::Partial
    );
  }

  #[test]
  fn h_and_l_switch_columns_and_wrap_like_tab() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());

    handler(Key::Char('l'), &mut app);
    assert_eq!(app.view.multi_search_focus, 1);
    handler(Key::Char('h'), &mut app);
    assert_eq!(app.view.multi_search_focus, 0);
    handler(Key::Char('h'), &mut app);
    assert_eq!(
      app.view.multi_search_focus, 2,
      "h wraps from the first column"
    );
  }

  #[test]
  fn m_on_a_result_opens_the_link_overlay() {
    let dir = tempfile::tempdir().unwrap();
    crate::core::cross_playlists::store::set_test_path(dir.path().join("cross.yml"));
    crate::core::pending_match::set_test_path(dir.path().join("pending.json"));
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("yt")]));
    app.set_multi_source_results(1, SearchSite::SoundCloud, Ok(vec![result_track("sc")]));

    handler(Key::Char('m'), &mut app);
    assert!(app.link_overlay().is_some(), "m opens the link overlay");
  }

  #[test]
  fn capital_p_opens_the_save_overlay_on_the_highlighted_track() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("kygo")]));
    app.view.multi_search_focus = SearchSite::YouTubeMusic.index();
    handler(Key::Char('P'), &mut app);
    assert!(app.save_overlay().is_some());
  }

  /// The combined search on the Search view, Bandcamp's box holding one album and focused on it.
  fn collection_row_app() -> App {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.switch_view(crate::core::app::View::Search);
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_answer(
      1,
      SearchSite::Bandcamp,
      Ok((
        vec![],
        vec![crate::core::app::SearchCollection {
          site: SearchSite::Bandcamp,
          title: "Album".to_string(),
          artist: "Band".to_string(),
          track_count: Some(2),
          url: "https://band.bandcamp.com/album/album".to_string(),
        }],
      )),
    );
    app.view.multi_search_focus = SearchSite::Bandcamp.index();
    app
  }

  #[test]
  fn enter_on_a_collection_row_opens_its_detail() {
    let mut app = collection_row_app();
    handler(Key::Enter, &mut app);
    assert_eq!(app.get_current_route().id, RouteId::SearchCollection);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::SearchCollection
    );
  }

  #[test]
  fn i_on_a_collection_row_says_it_has_no_preview_and_stays_on_the_search() {
    let mut app = collection_row_app();
    handler(Key::Char('i'), &mut app);
    assert_eq!(app.get_current_route().id, RouteId::Search);
    assert_eq!(
      app.status_message(),
      Some("Albums and sets have no preview: open one with Enter")
    );
  }

  #[test]
  fn i_on_a_track_result_opens_it_in_the_player_view_as_a_preview() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("one")]));
    app.view.multi_search_focus = SearchSite::YouTubeMusic.index();
    handler(Key::Char('i'), &mut app);
    assert_eq!(app.current_view(), View::Player);
    assert_eq!(
      app.player_preview().map(|track| track.name.as_str()),
      Some("one")
    );
  }

  #[test]
  fn capital_i_on_a_track_result_adds_it_to_the_inbox_not_the_player() {
    let dir = tempfile::tempdir().unwrap();
    crate::core::cross_playlists::store::set_test_path(dir.path().join("cross.yml"));
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("one")]));
    app.view.multi_search_focus = SearchSite::YouTubeMusic.index();
    handler(Key::Char('I'), &mut app);
    assert!(app.player_preview().is_none(), "I must not preview");
    assert!(app.status_message().is_some(), "I reports the Inbox write");
  }

  #[test]
  fn i_on_a_collection_row_leaves_the_player_untouched_and_says_so() {
    let mut app = collection_row_app();
    handler(Key::Char('I'), &mut app);
    assert!(app.player_preview().is_none());
    assert_eq!(app.get_current_route().id, RouteId::Search);
    assert!(app.status_message().is_some());
  }

  #[test]
  fn v_on_a_track_result_starts_its_sample_or_says_why_it_cannot() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("one")]));
    app.view.multi_search_focus = SearchSite::YouTubeMusic.index();
    handler(Key::Char('v'), &mut app);
    assert!(
      app.player_sample().is_some() || app.status_message().is_some(),
      "v either starts the sample or names what is missing"
    );
  }

  #[test]
  fn v_on_a_collection_row_says_it_has_no_sample() {
    let mut app = collection_row_app();
    handler(Key::Char('v'), &mut app);
    assert!(app.player_sample().is_none());
    assert_eq!(
      app.status_message(),
      Some("Albums and sets have no sample: open one with Enter and press v on a track")
    );
  }

  #[test]
  fn o_on_a_track_result_without_a_copy_page_says_there_is_none() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    let mut track = result_track("one");
    track.uri = None;
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![track]));
    app.view.multi_search_focus = SearchSite::YouTubeMusic.index();
    handler(Key::Char('o'), &mut app);
    assert_eq!(
      app.status_message(),
      Some(app.strings().screens.player_no_web_page)
    );
  }

  #[test]
  fn o_on_a_collection_row_says_it_has_no_web_page_of_its_own() {
    let mut app = collection_row_app();
    handler(Key::Char('o'), &mut app);
    assert_eq!(app.get_current_route().id, RouteId::Search);
    assert!(app
      .status_message()
      .is_some_and(|message| message.contains("no web page of their own")));
  }

  #[test]
  fn capital_a_on_a_collection_row_queues_all_its_tracks_without_opening_it() {
    let mut app = collection_row_app();
    handler(Key::Char('A'), &mut app);
    let generation = app.latest_collection_request();

    app.set_collection_tracks(
      generation,
      Ok(vec![result_track("one"), result_track("two")]),
    );

    assert_eq!(app.play_queue().user_len(), 2);
    assert_eq!(app.get_current_route().id, RouteId::Search);
  }

  #[test]
  fn capital_a_on_a_track_row_does_nothing() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("one")]));
    handler(Key::Char('A'), &mut app);
    assert_eq!(app.play_queue().user_len(), 0);
  }

  #[test]
  fn a_queues_the_result_in_the_user_queue() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![result_track("one")]));

    handler(Key::Char('a'), &mut app);

    assert_eq!(app.play_queue().user_len(), 1);
  }

  #[test]
  fn down_moves_the_cursor_within_the_focused_box_only() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.start_multi_source_search("kygo".to_string());
    let track = |name: &str| TrackInfo {
      generated_name: None,
      uri: Some(format!("youtube:{name}")),
      name: name.to_string(),
      artists: vec![],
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
    };
    app.set_multi_source_results(
      1,
      SearchSite::YouTubeMusic,
      Ok(vec![track("one"), track("two")]),
    );

    handler(Key::Down, &mut app);

    assert_eq!(
      app.view.multi_search_cursor,
      [Some(1), None, None],
      "Down moves the cursor of the focused box, not the others"
    );
  }

  #[test]
  fn enter_on_song_search_without_results_starts_nothing() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    handler(Key::Enter, &mut app);
    handler(Key::Enter, &mut app);

    assert_eq!(
      app.view.search_selected_block,
      SearchResultBlock::SongSearch
    );
    assert!(rx.try_recv().is_err(), "no results means nothing starts");
  }

  #[test]
  fn enter_on_playlist_search_opens_the_track_table_in_the_search_context() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    // No public setter for search results: seeded directly.
    app.set_search_results(crate::core::app::SearchResult {
      playlists: Some(Paged {
        items: vec![playlist_info(
          "37i9dQZF1DXcBWIGoYBM5M",
          "Search Playlist",
          "spotatui-owner",
          false,
        )],
        offset: 0,
        limit: 1,
        total: 1,
        next: None,
        previous: None,
      }),
      ..Default::default()
    });
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    handler(Key::Right, &mut app);
    handler(Key::Down, &mut app);
    handler(Key::Enter, &mut app);
    handler(Key::Enter, &mut app);

    assert_eq!(
      app.track_table.context,
      Some(TrackTableContext::PlaylistSearch)
    );
    assert_eq!(app.get_current_route().id, RouteId::TrackTable);
    assert_eq!(
      app.pending_playlist_open.as_deref(),
      Some("37i9dQZF1DXcBWIGoYBM5M")
    );
  }
}
