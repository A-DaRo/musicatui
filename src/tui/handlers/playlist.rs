use super::common_key_events;
use crate::core::action::{Action, OpenTarget};
use crate::core::app::{ActiveBlock, RouteId, SidebarBlock};
use crate::core::app::{App, DialogContext};
use crate::core::requirement::{Capability, Requirement};
use crate::core::source::Source;
use crate::tui::event::Key;

/// Total rows in the sidebar Playlists panel. For Spotify this is the leading
/// "+ Add Playlist" row + playlists/folders; for Local it is the folder count
/// (no write capability, so no "Add Playlist").
pub(crate) fn total_display_count(app: &App) -> usize {
  match app.active_source {
    // Local YouTube playlists + the "+ New Playlist" entry.
    Source::YouTube => app.youtube_playlists().len() + app.cross_playlists().len() + 1,
    Source::Bandcamp | Source::SoundCloud => 0,
  }
}

/// Open a non-Spotify playlist's tracks in the shared track table.
pub(super) fn open_source_playlist(app: &mut App, uri: Option<String>) {
  if let Some(uri) = uri {
    app.apply(Action::Open(OpenTarget::SourcePlaylist(uri)));
  }
}

/// The track-table address of the highlighted cross playlist row, when the
/// highlight is on one in the YouTube sidebar.
fn cross_row_address(app: &App) -> Option<String> {
  if app.active_source != Source::YouTube {
    return None;
  }
  let idx = app.view.selected_playlist_index?;
  let local = app.youtube_playlists().len();
  let playlist = app.cross_playlists().get(idx.checked_sub(local)?)?;
  Some(format!(
    "{}{}",
    crate::core::cross_playlists::TABLE_URI_PREFIX,
    playlist.name
  ))
}

/// YouTube: open the highlighted local playlist's saved videos in the shared
/// track table, or the create-playlist form on the trailing "+ New Playlist"
/// entry.
fn open_youtube_playlist(app: &mut App) {
  let Some(idx) = app.view.selected_playlist_index else {
    return;
  };
  let local = app.youtube_playlists().len();
  let cross = app.cross_playlists().len();
  if idx >= local && idx < local + cross {
    // Enter plays a cross playlist from its first entry; Right lists its entries.
    if let Some(name) = app
      .cross_playlists()
      .get(idx - local)
      .map(|p| p.name.clone())
    {
      app.apply(Action::PlayCrossPlaylist {
        name,
        start: 0,
        shuffle: false,
      });
    }
    return;
  }
  if idx == local + cross {
    // "+ New Playlist" — reuse the create form; its name stage dispatches
    // CreateYouTubePlaylist under the YouTube source.
    app.push_navigation_stack(RouteId::CreatePlaylist, ActiveBlock::CreatePlaylistForm);
    return;
  }
  let uri = app
    .youtube_playlists()
    .get(idx)
    .map(|playlist| playlist.uri.clone());
  open_source_playlist(app, uri);
}

pub fn handler(key: Key, app: &mut App) {
  match key {
    Key::Char(',') if app.availability(Requirement::SpotifySession).is_available() => {
      super::sort_menu::open_sort_menu(app, crate::core::sort::SortContext::SidebarPlaylists);
    }
    // Right on a cross playlist row opens its entries; Enter plays it.
    k if common_key_events::right_event(k, &app.user_config.keys)
      && cross_row_address(app).is_some() =>
    {
      common_key_events::remember_sidebar_block(app, ActiveBlock::MyPlaylists);
      open_source_playlist(app, cross_row_address(app));
    }
    k if common_key_events::toward_content_event(k, &app.user_config) => {
      common_key_events::focus_content(app)
    }
    k if common_key_events::down_event(k, &app.user_config.keys) => select_next(app),
    k if common_key_events::up_event(k, &app.user_config.keys) => select_previous(app),
    k if common_key_events::high_event(k) && total_display_count(app) > 0 => {
      app.view.selected_playlist_index = Some(0);
    }
    k if common_key_events::low_event(k) => {
      let count = total_display_count(app);
      if count > 0 {
        app.view.selected_playlist_index = Some(count - 1);
      }
    }
    Key::Enter => {
      common_key_events::remember_sidebar_block(app, ActiveBlock::MyPlaylists);
      activate_selected(app);
    }
    // Deleting a local YouTube playlist: same confirm dialog UX as Spotify.
    Key::Char('D') if app.active_source == Source::YouTube => {
      if let Some(playlist) = app
        .view
        .selected_playlist_index
        .and_then(|idx| app.youtube_playlists().get(idx))
      {
        app.view.dialog = Some(playlist.name.clone());
        app.view.confirm = false;
        app.push_navigation_stack(
          RouteId::Dialog,
          ActiveBlock::Dialog(DialogContext::YouTubePlaylistWindow),
        );
      }
    }
    Key::Char('M')
      if app
        .availability(Requirement::Capability(Capability::PlaylistSync))
        .is_available() =>
    {
      app.apply(Action::OpenPlaylistSyncPicker);
    }
    // Config files may bind pinning to an existing sidebar key. Keep navigation
    // and the other sidebar actions above it so those bindings retain priority.
    k if k == app.user_config.keys.pin_playlist
      && app.availability(Requirement::SpotifySession).is_available() =>
    {
      let uri = app
        .view
        .selected_playlist_index
        .and_then(|row| row.checked_sub(1))
        .and_then(|index| app.get_playlist_display_item_at(index))
        .and_then(|item| app.get_playlist_for_item(item))
        .map(|playlist| playlist.uri.clone());
      if let Some(uri) = uri {
        let pinned = !app.is_playlist_pinned(&uri);
        app.apply(Action::SetPlaylistPinned { uri, pinned });
      }
    }
    _ => {}
  }
}

/// The down key's cursor move, named for the mouse wheel.
pub(super) fn select_next(app: &mut App) {
  let count = total_display_count(app);
  if count > 0 {
    let current = app.view.selected_playlist_index.unwrap_or(0);
    app.view.selected_playlist_index = Some((current + 1) % count);
  }
}

pub(super) fn select_previous(app: &mut App) {
  let count = total_display_count(app);
  if count > 0 {
    let current = app.view.selected_playlist_index.unwrap_or(0);
    app.view.selected_playlist_index = Some(if current == 0 { count - 1 } else { current - 1 });
  }
}

/// The Enter consequence, routed by the active browse source.
pub(super) fn activate_selected(app: &mut App) {
  app.view.last_sidebar_block = SidebarBlock::Playlists;
  match app.active_source {
    Source::YouTube => open_youtube_playlist(app),
    Source::Bandcamp | Source::SoundCloud => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn opening_a_playlist_row_remembers_the_playlist_panel() {
    let mut app = App::default();
    app.view.last_sidebar_block = SidebarBlock::Library;
    activate_selected(&mut app);
    assert_eq!(app.view.last_sidebar_block, SidebarBlock::Playlists);
  }
}
