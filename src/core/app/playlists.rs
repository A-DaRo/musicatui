use super::*;

/// Playlist URIs with this scheme address the local YouTube playlists file.
pub(crate) const YOUTUBE_PLAYLIST_PREFIX: &str = "youtube:playlist:";

#[derive(Clone)]
pub struct PendingPlaylistTrackAdd {
  /// Track id/URI passed through to `AddTrackToYouTubePlaylist`.
  pub track_id: String,
  pub track_name: String,
}

#[derive(Clone)]
pub struct PendingPlaylistTrackRemoval {
  /// Playlist id/URI the entry is removed from.
  pub playlist_id: String,
  pub playlist_name: String,
  /// Track id/URI to remove.
  pub track_id: String,
  pub track_name: String,
  pub position: usize,
}

/// Whether every whitespace-separated term occurs in `name`. Matching is
/// case-insensitive unless the term contains an uppercase character.
fn playlist_name_matches(name: &str, terms: &[&str]) -> bool {
  let lowered = name.to_lowercase();
  terms.iter().all(|term| {
    if term.chars().any(char::is_uppercase) {
      name.contains(term)
    } else {
      lowered.contains(&term.to_lowercase())
    }
  })
}

impl App {
  // The per-source sidebar lists, part of the Library display state.

  pub(crate) fn cross_playlists(&self) -> &[crate::core::cross_playlists::CrossPlaylistSummary] {
    &self.cross_playlists
  }

  pub(crate) fn set_cross_playlists(
    &mut self,
    playlists: Vec<crate::core::cross_playlists::CrossPlaylistSummary>,
  ) {
    self.display_revisions.bump(DisplayDomain::Library);
    self.cross_playlists = playlists;
  }

  pub(crate) fn youtube_playlists(&self) -> &Vec<PlaylistInfo> {
    &self.youtube_playlists
  }

  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn youtube_playlists_mut(&mut self) -> &mut Vec<PlaylistInfo> {
    self.display_revisions.bump(DisplayDomain::Library);
    &mut self.youtube_playlists
  }
}

impl App {
  pub fn clear_playlist_track_dialog_state(&mut self) {
    self.pending_playlist_track_add = None;
    self.pending_playlist_track_removal = None;
    self.view.playlist_picker_selected_index = 0;
    self.view.playlist_picker_filter.clear();
    self.view.playlist_picker_filter_editing = false;
  }

  pub fn clear_dialog_state(&mut self) {
    self.view.dialog = None;
    self.view.confirm = false;
    self.copy_unlink = None;
    self.pending_keybinding_persist = None;
    self.clear_playlist_track_dialog_state();
  }

  /// The destinations the add-track picker offers: the local YouTube
  /// playlists, narrowed by the picker's filter terms.
  pub fn playlist_picker_items(&self) -> Vec<&PlaylistInfo> {
    let terms: Vec<&str> = self
      .view
      .playlist_picker_filter
      .split_whitespace()
      .collect();
    self
      .youtube_playlists
      .iter()
      .filter(|playlist| terms.is_empty() || playlist_name_matches(&playlist.name, &terms))
      .collect()
  }

  /// Open the picker over the local YouTube playlists for `track_id`.
  pub fn begin_add_track_to_playlist_flow(&mut self, track_id: Option<String>, track_name: String) {
    let Some(track_id) = track_id else {
      self.set_status_message(self.strings().status.app.track_cannot_add.to_string(), 4);
      return;
    };
    if self.youtube_playlists.is_empty() {
      // Kick a (re)load in case the file changed on disk; if it is
      // genuinely empty the user needs to create a playlist first.
      self.dispatch(IoEvent::GetYouTubePlaylists);
      self.set_status_message(
        self.strings().status.app.youtube_no_playlists.to_string(),
        4,
      );
      return;
    }
    self.clear_dialog_state();
    self.pending_playlist_track_add = Some(PendingPlaylistTrackAdd {
      track_id,
      track_name,
    });
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::AddTrackToPlaylistPicker),
    );
  }

  /// Add a track to a local YouTube playlist.
  pub(crate) fn add_track_to_playlist(&mut self, playlist: String, track: String) {
    if playlist.starts_with(YOUTUBE_PLAYLIST_PREFIX) {
      self.dispatch(IoEvent::AddTrackToYouTubePlaylist(playlist, track));
    }
  }

  /// Remove a track from a playlist, routed by the playlist URI's scheme.
  pub(crate) fn remove_track_from_playlist(
    &mut self,
    playlist: String,
    track: String,
    position: usize,
  ) {
    if let Some(name) = playlist.strip_prefix(crate::core::cross_playlists::TABLE_URI_PREFIX) {
      // For a cross playlist, `position` is the entry index.
      let name = name.to_string();
      self.remove_cross_entry(&name, position);
      return;
    }
    if playlist.starts_with(YOUTUBE_PLAYLIST_PREFIX) {
      self.dispatch(IoEvent::RemoveTrackFromYouTubePlaylist(playlist, track));
    }
  }

  /// Resolve the track table's current selection and open the
  /// add-to-playlist picker for it. Silent no-op when no row is selected.
  pub fn begin_add_track_to_playlist_flow_from_selection(&mut self) {
    let Some(track) = self.track_table.tracks.get(self.view.track_table_index) else {
      return;
    };
    let track_id = track.id.clone();
    let track_name = track.name.clone();
    self.begin_add_track_to_playlist_flow(track_id, track_name);
  }

  /// Open the add-to-playlist picker for the track playing now.
  pub fn begin_add_playing_track_to_playlist_flow(&mut self) {
    let playing = self.queue_now_track().cloned();
    match playing {
      Some(track) => self.begin_add_track_to_playlist_flow(track.uri.clone(), track.name.clone()),
      None => self.set_status_message(self.strings().status.app.no_current_track.to_string(), 4),
    }
  }

  pub fn begin_remove_track_from_playlist_flow(&mut self) {
    // Local YouTube playlist: same confirm dialog, routed (by the
    // `youtube:playlist:` prefix in the pending target) to the local file edit.
    // No snapshot position — removal is by video id.
    if let Some(TrackTableContext::CrossPlaylist(name)) = &self.track_table.context {
      let name = name.clone();
      // A cross-playlist entry is removed by its index in the file.
      let index = self.view.track_table_index;
      let Some(track) = self.track_table.tracks.get(index) else {
        return;
      };
      let track_name = track.name.clone();
      self.clear_dialog_state();
      self.pending_playlist_track_removal = Some(PendingPlaylistTrackRemoval {
        playlist_id: format!("{}{name}", crate::core::cross_playlists::TABLE_URI_PREFIX),
        playlist_name: name,
        track_id: index.to_string(),
        track_name,
        position: index,
      });
      self.push_navigation_stack(
        RouteId::Dialog,
        ActiveBlock::Dialog(DialogContext::RemoveTrackFromPlaylistConfirm),
      );
      return;
    }
    if self.track_table.context == Some(TrackTableContext::YouTubePlaylist) {
      let Some(playlist_uri) = self.youtube_open_playlist.clone() else {
        self.set_status_message(
          self
            .strings()
            .status
            .app
            .youtube_no_open_playlist
            .to_string(),
          4,
        );
        return;
      };
      let playlist_name = self
        .youtube_playlists
        .iter()
        .find(|p| p.uri == playlist_uri)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| self.strings().status.app.youtube_playlist.to_string());
      let Some(track) = self.track_table.tracks.get(self.view.track_table_index) else {
        return;
      };
      let Some(track_id) = track.id.clone() else {
        self.set_status_message(self.strings().status.app.track_cannot_edit.to_string(), 4);
        return;
      };
      let track_name = track.name.clone();
      self.clear_dialog_state();
      self.pending_playlist_track_removal = Some(PendingPlaylistTrackRemoval {
        playlist_id: playlist_uri,
        playlist_name,
        track_id,
        track_name,
        position: 0, // unused for local YouTube playlists
      });
      self.push_navigation_stack(
        RouteId::Dialog,
        ActiveBlock::Dialog(DialogContext::RemoveTrackFromPlaylistConfirm),
      );
      return;
    }

    self.set_status_message(
      self
        .strings()
        .status
        .app
        .remove_requires_playlist
        .to_string(),
      4,
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::test_helpers::playlist_info;

  #[test]
  fn the_picker_lists_youtube_playlists_narrowed_by_its_filter() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.youtube_playlists = vec![
      playlist_info("a", "Road trip", "me", false),
      playlist_info("b", "Focus", "me", false),
    ];
    assert_eq!(app.playlist_picker_items().len(), 2);

    app.view.playlist_picker_filter = "road".to_string();
    let names: Vec<&str> = app
      .playlist_picker_items()
      .iter()
      .map(|p| p.name.as_str())
      .collect();
    assert_eq!(names, vec!["Road trip"]);
  }
}
