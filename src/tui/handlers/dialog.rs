use super::common_key_events;
use super::filter_input::{self, FilterEdit};
use crate::core::action::Action;
use crate::core::app::{ActiveBlock, App, DialogContext, PlaylistPickerRow, RouteId};
use crate::tui::event::Key;

pub fn handler(key: Key, app: &mut App) {
  let dialog_context = match app.get_current_route().active_block {
    ActiveBlock::Dialog(context) => context,
    _ => return,
  };

  match dialog_context {
    DialogContext::AddTrackToPlaylistPicker => handle_add_to_playlist_picker(key, app),
    DialogContext::PlaylistSyncPicker => handle_playlist_sync_picker(key, app),
    DialogContext::DeleteCrossPlaylistConfirm => handle_delete_cross_playlist(key, app),
    DialogContext::RemoveCrossEntryConfirm => handle_remove_cross_entry(key, app),
    DialogContext::OfflineOffConfirm => handle_offline_off(key, app),
    DialogContext::ClearPlayQueueConfirm => handle_clear_play_queue(key, app),
    DialogContext::SavePlayQueueConfirm => handle_save_play_queue(key, app),
    DialogContext::PlaylistSearch
    | DialogContext::RemoveTrackFromPlaylistConfirm
    | DialogContext::PersistKeybindingFallback
    | DialogContext::RemovePlaylistSyncLinkConfirm
    | DialogContext::YouTubePlaylistWindow => handle_confirmation_dialog(key, app, dialog_context),
  }
}

/// `y` deletes the cross playlist named in the dialog; any other key keeps it.
fn handle_delete_cross_playlist(key: Key, app: &mut App) {
  match key {
    Key::Char('y') => match app.view.dialog.clone() {
      Some(name) => app.delete_cross_playlist(&name),
      None => close_dialog(app),
    },
    _ => close_dialog(app),
  }
}

/// `y` turns the playlist named in the dialog back to online and deletes its copies; any other
/// key keeps the playlist offline.
fn handle_offline_off(key: Key, app: &mut App) {
  match (key, app.view.dialog.clone()) {
    (Key::Char('y'), Some(name)) => app.turn_off_offline_playlist(&name),
    _ => close_dialog(app),
  }
}

/// `y` removes the entry the dialog was opened for from the open Playlist Detail; any other key
/// keeps it. The detail screen stays open underneath.
fn handle_remove_cross_entry(key: Key, app: &mut App) {
  let index = app.view.playlist_entry_removal.take();
  close_dialog(app);
  if let (Key::Char('y'), Some(index)) = (key, index) {
    app.remove_playlist_detail_entry(index);
  }
}

/// `y` empties the user queue; any other key keeps it.
fn handle_clear_play_queue(key: Key, app: &mut App) {
  close_dialog(app);
  if key == Key::Char('y') {
    app.clear_play_queue_picks();
  }
}

/// `y` saves the queue's picks and suggestions, `n` only the picks; Esc cancels the save, and
/// other keys wait for an answer.
fn handle_save_play_queue(key: Key, app: &mut App) {
  let include_suggestions = match key {
    Key::Char('y') => true,
    Key::Char('n') => false,
    Key::Esc | Key::Char('q') => {
      close_dialog(app);
      return;
    }
    _ => return,
  };
  let name = app.view.dialog.clone();
  close_dialog(app);
  if let Some(name) = name {
    app.save_play_queue_as(&name, include_suggestions);
  }
}

fn handle_confirmation_dialog(key: Key, app: &mut App, dialog_context: DialogContext) {
  match key {
    Key::Enter => {
      if app.view.confirm {
        match dialog_context {
          DialogContext::PlaylistSearch => handle_playlist_search_dialog(app),
          DialogContext::RemoveTrackFromPlaylistConfirm => {
            handle_remove_track_from_playlist_confirm(app);
          }
          DialogContext::PersistKeybindingFallback => {
            app.persist_open_settings_fallback();
          }
          DialogContext::YouTubePlaylistWindow => handle_youtube_playlist_dialog(app),
          DialogContext::RemovePlaylistSyncLinkConfirm => {
            handle_remove_playlist_sync_link_dialog(app);
          }
          DialogContext::AddTrackToPlaylistPicker => {}
          DialogContext::DeleteCrossPlaylistConfirm => {}
          DialogContext::OfflineOffConfirm => {}
          DialogContext::RemoveCrossEntryConfirm => {}
          DialogContext::ClearPlayQueueConfirm => {}
          DialogContext::SavePlayQueueConfirm => {}
          DialogContext::PlaylistSyncPicker => {}
        }
      } else if dialog_context == DialogContext::PersistKeybindingFallback {
        app.set_status_message(app.strings().popups.fallback_session_only, 4);
      }
      close_dialog(app);
    }
    Key::Char('q') => {
      if dialog_context == DialogContext::PersistKeybindingFallback {
        app.set_status_message(app.strings().popups.fallback_session_only, 4);
      }
      close_dialog(app);
    }
    k if common_key_events::right_event(k, &app.user_config.keys) => {
      app.view.confirm = !app.view.confirm
    }
    k if common_key_events::left_event(k, &app.user_config.keys) => {
      app.view.confirm = !app.view.confirm
    }
    _ => {}
  }
}

/// Whether the add-to-playlist picker's search must see `key` before the
/// global bindings and the runner's back key claim it.
pub(crate) fn playlist_picker_captures_key(app: &App, key: Key) -> bool {
  app.get_current_route().active_block
    == ActiveBlock::Dialog(DialogContext::AddTrackToPlaylistPicker)
    && (app.view.playlist_picker_filter_editing
      || key == app.user_config.keys.search
      || (key == Key::Esc && !app.view.playlist_picker_filter.is_empty()))
}

fn clear_playlist_picker_filter(app: &mut App) {
  app.view.playlist_picker_filter.clear();
  app.view.playlist_picker_filter_editing = false;
  app.view.playlist_picker_selected_index = 0;
}

fn handle_playlist_picker_filter_input(key: Key, app: &mut App) {
  let row_count = app.playlist_picker_items().len();
  match key {
    Key::Down if row_count > 0 => {
      app.view.playlist_picker_selected_index =
        (app.view.playlist_picker_selected_index + 1) % row_count;
      return;
    }
    Key::Up if row_count > 0 => {
      app.view.playlist_picker_selected_index = app
        .view
        .playlist_picker_selected_index
        .checked_sub(1)
        .unwrap_or(row_count - 1);
      return;
    }
    _ => {}
  }
  match filter_input::apply(key, &mut app.view.playlist_picker_filter) {
    FilterEdit::Cancel => clear_playlist_picker_filter(app),
    FilterEdit::Confirm => {
      if app.view.playlist_picker_filter.trim().is_empty() {
        clear_playlist_picker_filter(app);
      } else {
        app.view.playlist_picker_filter_editing = false;
      }
    }
    FilterEdit::Changed => app.view.playlist_picker_selected_index = 0,
    FilterEdit::Ignored => {}
  }
}

fn handle_add_to_playlist_picker(key: Key, app: &mut App) {
  if app.view.playlist_picker_filter_editing {
    handle_playlist_picker_filter_input(key, app);
    return;
  }
  if key == app.user_config.keys.search {
    app.view.playlist_picker_filter.clear();
    app.view.playlist_picker_filter_editing = true;
    app.view.playlist_picker_selected_index = 0;
    return;
  }
  if key == Key::Esc && !app.view.playlist_picker_filter.is_empty() {
    clear_playlist_picker_filter(app);
    return;
  }

  // Rows follow the active source: local YouTube playlists under YouTube,
  // editable Spotify playlists plus navigable folder rows otherwise.
  let picker_rows = app.playlist_picker_items();
  let row_count = picker_rows.len();
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) && row_count > 0 => {
      let next = common_key_events::on_down_press_handler(
        &picker_rows,
        Some(app.view.playlist_picker_selected_index),
      );
      app.view.playlist_picker_selected_index = next;
    }
    k if common_key_events::up_event(k, &app.user_config.keys) && row_count > 0 => {
      let next = common_key_events::on_up_press_handler(
        &picker_rows,
        Some(app.view.playlist_picker_selected_index),
      );
      app.view.playlist_picker_selected_index = next;
    }
    k if common_key_events::high_event(k) && row_count > 0 => {
      app.view.playlist_picker_selected_index = common_key_events::on_high_press_handler();
    }
    k if common_key_events::low_event(k) && row_count > 0 => {
      app.view.playlist_picker_selected_index =
        common_key_events::on_low_press_handler(&picker_rows);
    }
    Key::Enter => {
      let selected = app
        .view
        .playlist_picker_selected_index
        .min(row_count.saturating_sub(1));
      match picker_rows.get(selected) {
        // Descend into (or back out of) the folder; the dialog stays open,
        // same semantics as Enter in the sidebar (handlers/playlist.rs).
        Some(PlaylistPickerRow::Folder(folder)) => {
          let target_id = folder.target_id;
          app.view.playlist_picker_folder_id = target_id;
          app.view.playlist_picker_selected_index = 0;
        }
        Some(PlaylistPickerRow::Playlist(playlist)) => {
          // `id` stays the presence guard; the payload is the URI, which carries the source.
          let playlist_uri = playlist.id.is_some().then(|| playlist.uri.clone());
          let track = app
            .pending_playlist_track_add
            .as_ref()
            .map(|pending| pending.track_id.clone());
          if let (Some(playlist), Some(track)) = (playlist_uri, track) {
            app.apply(Action::AddTrackToPlaylist { playlist, track });
          }
          close_dialog(app);
        }
        None if !app.view.playlist_picker_filter.is_empty() => {}
        None => close_dialog(app),
      }
    }
    Key::Char('q') => {
      close_dialog(app);
    }
    _ => {}
  }
}

/// The mirror picker: pick the source the highlighted playlist is mirrored onto.
fn handle_playlist_sync_picker(key: Key, app: &mut App) {
  let rows = app.playlist_sync_picker_sources();
  let row_count = rows.len();
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) && row_count > 0 => {
      app.view.playlist_sync_picker_index =
        common_key_events::on_down_press_handler(&rows, Some(app.view.playlist_sync_picker_index));
    }
    k if common_key_events::up_event(k, &app.user_config.keys) && row_count > 0 => {
      app.view.playlist_sync_picker_index =
        common_key_events::on_up_press_handler(&rows, Some(app.view.playlist_sync_picker_index));
    }
    k if common_key_events::high_event(k) && row_count > 0 => {
      app.view.playlist_sync_picker_index = common_key_events::on_high_press_handler();
    }
    k if common_key_events::low_event(k) && row_count > 0 => {
      app.view.playlist_sync_picker_index = common_key_events::on_low_press_handler(&rows);
    }
    Key::Enter => {
      // No clamp: the offered list follows live state, so a stale cursor picks nothing.
      let source = rows.get(app.view.playlist_sync_picker_index).copied();
      if let Some(source) = source {
        app.apply(Action::LinkPlaylistTo(source));
      }
      close_dialog(app);
      // The run's progress shows on the sync screen, so open it.
      if source.is_some() {
        app.push_navigation_stack(RouteId::PlaylistSync, ActiveBlock::PlaylistSync);
      }
    }
    Key::Char('q') => close_dialog(app),
    _ => {}
  }
}

/// Confirmed removal of the highlighted playlist-sync link.
fn handle_remove_playlist_sync_link_dialog(app: &mut App) {
  let id = app.pending_playlist_sync_remove().map(str::to_string);
  if let Some(id) = id {
    app.apply(Action::RemovePlaylistSyncLink(id));
  }
}

fn handle_playlist_search_dialog(app: &mut App) {
  if let Some(playlist_id) = app.selected_search_result_playlist_id() {
    app.apply(Action::UnfollowPlaylist(playlist_id));
  }
}

/// Confirmed deletion of the sidebar-selected local YouTube playlist.
fn handle_youtube_playlist_dialog(app: &mut App) {
  let uri = app
    .view
    .selected_playlist_index
    .and_then(|idx| app.youtube_playlists().get(idx))
    .map(|playlist| playlist.uri.clone());
  if let Some(uri) = uri {
    app.apply(Action::DeletePlaylist(uri));
  }
}

fn handle_remove_track_from_playlist_confirm(app: &mut App) {
  if let Some(pending_remove) = app.pending_playlist_track_removal.clone() {
    app.apply(Action::RemoveTrackFromPlaylist {
      playlist: pending_remove.playlist_id,
      track: pending_remove.track_id,
      position: pending_remove.position,
    });
  }
}

fn close_dialog(app: &mut App) {
  app.pop_navigation_stack();
  app.clear_dialog_state();
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::{
    app::{PlaylistFolder, PlaylistFolderItem, RouteId},
    pagination::Paged,
    test_helpers::{playlist_info, user_info},
    user_config::UserConfig,
  };
  use crate::infra::network::IoEvent;
  use std::{sync::mpsc::channel, time::SystemTime};

  #[test]
  fn confirmation_dialog_toggles_with_vim_hl() {
    let mut app = App::default();
    app.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::RemoveTrackFromPlaylistConfirm),
    );
    app.view.confirm = false;

    handler(Key::Char('l'), &mut app);
    assert!(app.view.confirm);

    handler(Key::Char('h'), &mut app);
    assert!(!app.view.confirm);
  }

  #[test]
  fn confirming_the_remove_dialog_forgets_the_link() {
    use crate::core::playlist_sync::{Endpoint, Link};
    use crate::core::source::Source;

    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new(), Some(SystemTime::now()));
    app.set_playlist_sync_links(vec![Link {
      id: "aaaaaaaaaaaa".to_string(),
      master: Endpoint {
        source: Source::SoundCloud,
        playlist_uri: "youtube:playlist:9".to_string(),
        name: "Mine".to_string(),
      },
      mirrors: Vec::new(),
    }]);
    app.begin_remove_playlist_sync_link();
    assert_eq!(app.pending_playlist_sync_remove(), Some("aaaaaaaaaaaa"));
    app.view.confirm = true;

    handler(Key::Enter, &mut app);

    assert_ne!(app.get_current_route().id, RouteId::Dialog);
    assert!(app.view.dialog.is_none());
    assert!(app.pending_playlist_sync_remove().is_none());
    assert!(rx.try_recv().is_ok());
  }
}
