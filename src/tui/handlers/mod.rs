mod analysis;
mod common_key_events;
#[cfg(feature = "cover-art")]
mod cover_art_view;
mod dialog;
mod empty;
mod error_screen;
mod filter_input;
mod help_menu;
mod home;
mod input;
mod library;
mod link_overlay;
mod listenbrainz;
mod lyrics_view;
mod miniplayer;
mod mouse;
mod panes;
mod play_queue;
mod playbar;
mod player_view;
mod playlist;
mod playlist_detail;
mod playlists_view;
mod plugin_screen;
mod queue_menu;
pub mod resize;
mod save_overlay;
mod search_collection;
mod search_results;
mod settings;
mod source_picker;
mod stats;
mod track_table;
mod view_mouse;

use crate::core::action::{Action, CopyTarget, NavTarget};
use crate::core::app::{
  ActiveBlock, App, DialogContext, InputContext, RouteId, SearchResultBlock, View,
};
use crate::core::requirement::{Availability, Capability, Requirement};
use crate::tui::event::Key;

pub(crate) use dialog::playlist_picker_captures_key;
pub use input::handler as input_handler;
pub use mouse::handler as mouse_handler;
pub use panes::{leave_focused_pane, pane_arrows_apply, show_main_for_new_screen};

#[cfg(target_os = "macos")]
fn key_matches_open_settings_binding(key: Key, binding: Key) -> bool {
  key == binding
    || (binding == Key::Alt(',') && key == Key::Char('≤'))
    || (binding == Key::Ctrl(',')
      && (key == Key::Ctrl('l')
        || key == Key::Ctrl('L')
        || key == Key::Ctrl('4')
        || key == Key::Ctrl('<')))
}

#[cfg(not(target_os = "macos"))]
fn key_matches_open_settings_binding(key: Key, binding: Key) -> bool {
  key == binding
}

/// Ctrl+h: the page of every command and key, over the current screen.
pub fn open_keys_page(app: &mut App) {
  help_menu::open_everything(app);
}

pub fn handle_app(key: Key, app: &mut App) {
  // The find chooser (`f` + [y|s|b]) is a modal wherever it was opened (Player, Playlist Detail).
  if app.player_find().is_some() {
    player_view::find_chooser_handler(key, app);
    return;
  }
  // Command palette (`:`) is modal: intercept all keys while open.
  if app.view.palette_open {
    handle_palette_key(key, app);
    return;
  }
  // Plugin popup is a modal: intercept all keys before anything else.
  if app.plugin_popup.is_some() {
    match key {
      Key::Esc | Key::Char('q') => {
        app.apply(Action::ClosePopup);
      }
      k if k == app.user_config.keys.back => {
        app.apply(Action::ClosePopup);
      }
      k if common_key_events::up_event(k, &app.user_config.keys) => {
        app.view.plugin_popup_scroll = app.view.plugin_popup_scroll.saturating_sub(1);
      }
      k if common_key_events::down_event(k, &app.user_config.keys) => {
        let max_scroll = app
          .plugin_popup
          .as_ref()
          .map(|p| p.lines.len().saturating_sub(1) as u16)
          .unwrap_or(0);
        app.view.plugin_popup_scroll = app
          .view
          .plugin_popup_scroll
          .saturating_add(1)
          .min(max_scroll);
      }
      _ => {} // swallow all other keys
    }
    return;
  }

  // The link overlay is modal too: it takes every key until it closes.
  if app.link_overlay().is_some() {
    link_overlay::handler(key, app);
    return;
  }

  // The Save overlay is modal: it takes every key until it closes.
  if app.save_overlay().is_some() {
    save_overlay::handler(key, app);
    return;
  }

  // Help filtering is an inline modal input. Give it priority over global
  // bindings so queries can contain keys such as d, n, p, q, or ?.
  if app.get_current_route().active_block == ActiveBlock::HelpMenu
    && (app.view.help_filter_editing
      || app.view.help_everything
      || key == app.user_config.keys.search)
  {
    help_menu::handler(key, app);
    return;
  }

  // The add-to-playlist picker's search is an inline input too: typed playlist
  // names must not trigger global bindings.
  if dialog::playlist_picker_captures_key(app, key) {
    handle_block_events(key, app);
    return;
  }

  // A yes-or-no confirmation reads its answer before the global keys: `n` cancels it and must not
  // skip the playing track.
  if key != Key::Esc
    && matches!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(
        DialogContext::DeleteCrossPlaylistConfirm
          | DialogContext::OfflineOffConfirm
          | DialogContext::RemoveCrossEntryConfirm
          | DialogContext::UnlinkCopyConfirm
          | DialogContext::ClearPlayQueueConfirm
          | DialogContext::SavePlayQueueConfirm
      )
    )
  {
    dialog::handler(key, app);
    return;
  }

  // Settings has the same inline modal inputs: an open edit, the unsaved-changes
  // prompt, and the row filter. Each needs the raw key before global bindings
  // claim it, and the search binding is what opens the filter in the first place.
  if app.get_current_route().active_block == ActiveBlock::Settings
    && (app.view.settings_unsaved_prompt_visible
      || app.view.settings_edit_mode
      || app.view.settings_filter_editing
      || key == app.user_config.keys.search)
  {
    settings::handler(key, app);
    return;
  }

  // The DJ prompt is a typing surface, so it needs first refusal on every key —
  // otherwise global bindings eat any character that happens to be a shortcut
  // ('d' for devices, space for play/pause, and so on).

  if app.maybe_activate_open_settings_fallback(key) {
    app.open_settings_screen();
    if app.pending_keybinding_persist_key().is_some() {
      app.push_navigation_stack(
        RouteId::Dialog,
        ActiveBlock::Dialog(crate::core::app::DialogContext::PersistKeybindingFallback),
      );
    }
    return;
  }

  let effective_open_settings = app.effective_open_settings_key();
  if key_matches_open_settings_binding(key, app.user_config.keys.open_settings)
    || key_matches_open_settings_binding(key, effective_open_settings)
  {
    app.apply(Action::Navigate(NavTarget::Settings));
    return;
  }

  // The combined search and its Album/set detail take keys that are also global: `P` (save,
  // the global previous-track key) on both, and `A` (queue all, the global jump-to-artist-album
  // key) on the detail and on a collection row of the combined search.
  if search_screen_captures_key(app, key) {
    handle_block_events(key, app);
    return;
  }

  // The startup screen.s own keys (pane switch, shuffle, engine, new playlist, preview) come
  // before the global bindings that share their letters.
  if (app.get_current_route().active_block == ActiveBlock::Home
    && home::captures_key_before_globals(key))
    || (app.get_current_route().active_block == ActiveBlock::PlaylistDetail
      && playlist_detail::captures_key_before_globals(key))
    || (app.get_current_route().active_block == ActiveBlock::PlayQueue
      && play_queue::captures_key_before_globals(key))
    || (app.get_current_route().active_block == ActiveBlock::Playlists
      && playlists_view::captures_key_before_globals(key))
    || (app.get_current_route().active_block == ActiveBlock::Player
      && player_view::captures_key_before_globals(key, app))
    || (app.get_current_route().active_block == ActiveBlock::ListenBrainz
      && listenbrainz::captures_key_before_globals(key))
  {
    handle_block_events(key, app);
    return;
  }

  if !is_input_mode(app) && panes::handle_pane_key(key, app) {
    return;
  }

  // First handle any global event and then move to block event
  match key {
    Key::Esc => {
      if app.get_current_route().active_block == ActiveBlock::Settings {
        settings::handler(key, app);
      } else {
        handle_escape(app);
      }
    }
    // Reachable from anywhere, without a trip through the sidebar row.
    _ if key != Key::Unknown && key == app.user_config.keys.manage_devices => {
      app.apply(Action::Navigate(NavTarget::Devices));
    }
    _ if key == app.user_config.keys.decrease_volume => {
      app.apply(Action::VolumeDown);
    }
    _ if key == app.user_config.keys.increase_volume => {
      app.apply(Action::VolumeUp);
    }
    // Press space to toggle playback
    _ if key == app.user_config.keys.toggle_playback => {
      app.apply(Action::TogglePlayback);
    }
    _ if key == app.user_config.keys.seek_backwards => {
      app.apply(Action::SeekBackward);
    }
    _ if key == app.user_config.keys.seek_forwards => {
      app.apply(Action::SeekForward);
    }
    _ if key == app.user_config.keys.next_track => {
      app.apply(Action::NextTrack);
    }
    _ if key == app.user_config.keys.previous_track => {
      app.apply(Action::PreviousTrack);
    }
    _ if key != Key::Unknown && key == app.user_config.keys.force_previous_track => {
      app.apply(Action::ForcePreviousTrack);
    }
    _ if key == app.user_config.keys.help => {
      help_menu::open(app);
    }
    _ if key != Key::Unknown && key == app.user_config.keys.show_queue => {
      app.apply(Action::Navigate(NavTarget::Queue));
    }

    _ if key != Key::Unknown && key == app.user_config.keys.shuffle => {
      app.apply(Action::ToggleShuffle);
    }
    _ if key != Key::Unknown && key == app.user_config.keys.repeat => {
      app.play_queue_cycle_repeat();
    }
    // The digits switch between the five views (Home, Search, Queue, Player, Playlists),
    // unless a text input has focus. A switch replaces the view; it never stacks one.
    Key::Char(c)
      if app.get_current_route().active_block != ActiveBlock::Input
        && View::from_digit(c).is_some() =>
    {
      if let Some(view) = View::from_digit(c) {
        app.switch_view(view);
      }
    }
    _ if key == app.user_config.keys.search => {
      open_global_search(app);
    }
    _ if key != Key::Unknown && key == app.user_config.keys.copy_song_url => {
      app.apply(Action::CopyUrl(CopyTarget::CurrentSong));
    }
    Key::Char(':') if !is_input_mode(app) => {
      app.view.palette_open = true;
      app.view.palette_query.clear();
      app.view.palette_cursor = 0;
    }
    _ if key != Key::Unknown && key == app.user_config.keys.like_track && !is_input_mode(app) => {
      like_selected_or_playing(app);
    }
    _ if key == app.user_config.keys.audio_analysis => {
      app.apply(Action::Navigate(NavTarget::Analysis));
    }
    _ if key == app.user_config.keys.lyrics_view => {
      app.apply(Action::Navigate(NavTarget::Lyrics));
    }
    _ if key == app.user_config.keys.miniplayer_view => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        app.apply(Action::Navigate(NavTarget::MiniPlayer));
      }
    }
    #[cfg(feature = "cover-art")]
    _ if key == app.user_config.keys.cover_art_view => {
      app.push_navigation_stack(RouteId::CoverArtView, ActiveBlock::CoverArtView);
    }
    #[cfg(feature = "scripting")]
    _ if app.user_config.plugin_command_keys.contains_key(&key) => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else if let Some(name) = app.user_config.plugin_command_keys.get(&key).cloned() {
        app.queue_plugin_command(name);
      }
    }
    _ if key != Key::Unknown && key == app.user_config.keys.generate_recap => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        app.apply(Action::GenerateRecap);
      }
    }
    // Resize sidebar: { decreases, } increases width
    Key::Char('{') => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        resize::decrease_sidebar_width(app);
      }
    }
    Key::Char('}') => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        resize::increase_sidebar_width(app);
      }
    }
    // Resize playbar or library/playlist split depending on hovered pane:
    // ( decreases height, ) increases height
    Key::Char('(') => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        match app.get_current_route().hovered_block {
          ActiveBlock::Library | ActiveBlock::MyPlaylists => resize::decrease_library_height(app),
          _ => resize::decrease_playbar_height(app),
        }
      }
    }
    Key::Char(')') => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        match app.get_current_route().hovered_block {
          ActiveBlock::Library | ActiveBlock::MyPlaylists => resize::increase_library_height(app),
          _ => resize::increase_playbar_height(app),
        }
      }
    }
    // Reset all pane sizes to defaults
    Key::Char('|') => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        resize::reset_layout(app);
      }
    }
    Key::Char('W') => {
      if is_input_mode(app) {
        handle_block_events(key, app);
      } else {
        app.apply(Action::OpenAddPlayingTrackDialog);
      }
    }
    // The queue's mode and engine cycle from anywhere, except on a screen that uses the same
    // letter for its own action (the letters are then handled by that screen).
    Key::Char('M') | Key::Char('e') if !is_input_mode(app) && !letter_is_local(app, key) => {
      if key == Key::Char('M') {
        app.play_queue_cycle_mode();
      } else {
        app.play_queue_cycle_engine();
      }
    }
    _ => {
      if !panes::handle_focused_pane_key(key, app) {
        handle_block_events(key, app);
      }
    }
  }
}

/// Entries offered by the command palette (`:`).
pub(crate) fn palette_entries() -> Vec<crate::core::palette::PaletteEntry> {
  use crate::core::palette::PaletteEntry;
  vec![
    PaletteEntry {
      id: "toggle_playback",
      label: "Play / pause",
      key_hint: "space".into(),
    },
    PaletteEntry {
      id: "next_track",
      label: "Next track",
      key_hint: "n".into(),
    },
    PaletteEntry {
      id: "previous_track",
      label: "Previous track",
      key_hint: "p".into(),
    },
    PaletteEntry {
      id: "home",
      label: "Go to Home",
      key_hint: "1".into(),
    },
    PaletteEntry {
      id: "search",
      label: "Search",
      key_hint: "2 /".into(),
    },
    PaletteEntry {
      id: "queue",
      label: "Open Queue",
      key_hint: "3".into(),
    },
    PaletteEntry {
      id: "player",
      label: "Open Player",
      key_hint: "4".into(),
    },
    PaletteEntry {
      id: "playlists",
      label: "Open Playlists",
      key_hint: "5".into(),
    },
    PaletteEntry {
      id: "listenbrainz",
      label: "Open ListenBrainz",
      key_hint: "6".into(),
    },
    PaletteEntry {
      id: "settings",
      label: "Open Settings",
      key_hint: "Alt+,".into(),
    },
    PaletteEntry {
      id: "stop_after_track",
      label: "Sleep: stop after current track",
      key_hint: "".into(),
    },
    PaletteEntry {
      id: "sleep_30m",
      label: "Sleep timer: 30 minutes",
      key_hint: "".into(),
    },
    PaletteEntry {
      id: "sleep_cancel",
      label: "Cancel sleep timer",
      key_hint: "".into(),
    },
  ]
}

fn handle_palette_key(key: Key, app: &mut App) {
  let entries = palette_entries();
  let ranked = crate::core::palette::rank_entries(&entries, &app.view.palette_query);
  match key {
    Key::Esc => {
      app.view.palette_open = false;
      app.view.palette_query.clear();
      app.view.palette_cursor = 0;
    }
    Key::Up | Key::Ctrl('p') => {
      app.view.palette_cursor = app.view.palette_cursor.saturating_sub(1);
    }
    Key::Down | Key::Ctrl('n') => {
      if !ranked.is_empty() {
        app.view.palette_cursor = (app.view.palette_cursor + 1).min(ranked.len() - 1);
      }
    }
    Key::Backspace => {
      app.view.palette_query.pop();
      app.view.palette_cursor = 0;
    }
    Key::Char(c) => {
      app.view.palette_query.push(c);
      app.view.palette_cursor = 0;
    }
    Key::Enter => {
      let chosen = ranked.get(app.view.palette_cursor).map(|e| e.id);
      app.view.palette_open = false;
      app.view.palette_query.clear();
      app.view.palette_cursor = 0;
      match chosen {
        Some("toggle_playback") => {
          app.apply(Action::TogglePlayback);
        }
        Some("next_track") => {
          app.apply(Action::NextTrack);
        }
        Some("previous_track") => {
          app.apply(Action::PreviousTrack);
        }
        Some("home") => app.switch_view(View::Home),
        Some("search") => app.switch_view(View::Search),
        Some("queue") => app.switch_view(View::Queue),
        Some("player") => app.switch_view(View::Player),
        Some("playlists") => app.switch_view(View::Playlists),
        Some("listenbrainz") => app.switch_view(View::ListenBrainz),
        Some("settings") => {
          app.apply(Action::Navigate(NavTarget::Settings));
        }
        Some("stop_after_track") => {
          app.sleep_timer = Some(crate::core::sleep_timer::SleepTimer::StopAfterTrack);
          app.set_status_message("Sleep: stop after current track", 4);
        }
        Some("sleep_30m") => {
          app.sleep_timer = Some(crate::core::sleep_timer::SleepTimer::after_minutes(
            std::time::Instant::now(),
            30,
            15,
          ));
          app.set_status_message("Sleep timer set for 30 minutes", 4);
        }
        Some("sleep_cancel") => {
          app.sleep_timer = None;
          app.set_status_message("Sleep timer cancelled", 3);
        }
        _ => {}
      }
    }
    _ => {}
  }
}

/// Likes the selected track in the active view, falling back to the playing track.
fn like_selected_or_playing(app: &mut App) {
  use crate::core::app::LikeTarget;
  use crate::infra::media_metadata::current_playback_snapshot;
  let route = app.get_current_route().active_block;
  let target = match route {
    ActiveBlock::SearchResultBlock if app.multi_search().is_some() => {
      let site = crate::core::app::SearchSite::ALL[app
        .view
        .multi_search_focus
        .min(crate::core::app::SearchSite::ALL.len() - 1)];
      app.view.multi_search_cursor[site.index()]
        .and_then(|idx| app.multi_search_row(site, idx))
        .and_then(|row| match row {
          crate::core::app::MultiSearchRow::Track(track) => Some(LikeTarget::from_track(&track)),
          _ => None,
        })
    }
    ActiveBlock::PlayQueue => app
      .play_queue()
      .user_queue()
      .chain(app.play_queue().algo_buffer())
      .nth(app.view.play_queue_cursor)
      .map(|item| LikeTarget {
        uri: Some(item.uri.clone()),
        artist: item.artist.clone(),
        title: item.title.clone(),
        duration_ms: item.duration_ms,
      }),
    ActiveBlock::PlaylistDetail => app
      .playlist_detail()
      .and_then(|d| d.entries.get(app.view.detail_cursor))
      .map(|e| LikeTarget::from_track(&crate::core::cross_playlists::table_row(e))),
    ActiveBlock::Player => app
      .player_preview()
      .map(LikeTarget::from_track)
      .or_else(|| {
        current_playback_snapshot(app).map(|snapshot| LikeTarget {
          uri: snapshot.item_uri.clone(),
          artist: snapshot.primary_artist(),
          title: snapshot.metadata.title.clone(),
          duration_ms: (snapshot.metadata.duration_ms > 0)
            .then_some(u64::from(snapshot.metadata.duration_ms)),
        })
      }),
    _ => current_playback_snapshot(app).map(|snapshot| LikeTarget {
      uri: snapshot.item_uri.clone(),
      artist: snapshot.primary_artist(),
      title: snapshot.metadata.title.clone(),
      duration_ms: (snapshot.metadata.duration_ms > 0)
        .then_some(u64::from(snapshot.metadata.duration_ms)),
    }),
  };
  if let Some(target) = target {
    app.toggle_like(target);
  } else {
    let message = app.strings().screens.player_like_nothing;
    app.set_status_message(message, 3);
  }
}

/// Open the global search box. Never rewrite the error frame in place to
/// `{Error, Input}`: push dedupes on the top frame's id, so a surviving Error
/// frame makes every later error silently fail to render. Dismiss the error
/// and open search on the screen below.
pub(super) fn focus_global_search(app: &mut App) {
  if app.get_current_route().id == RouteId::Error {
    app.clear_api_error();
  }
  // The combined Search screen is where the typed query goes, so `/` opens it from
  // any screen, as the digit 2 key does, instead of focusing the input of the screen
  // underneath.
  if app.get_current_route().id != RouteId::Search {
    app.switch_view(View::Search);
  }
  app.view.input_context = InputContext::GlobalSearch;
  app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
}

/// Whether a query typed now goes to the combined search: the YouTube sources are built in and the
/// active source has no catalog of its own (the rule `input::process_input` follows).
fn combined_search_answers(app: &App) -> bool {
  #[cfg(feature = "youtube")]
  {
    let _ = app;
    true
  }
  #[cfg(not(feature = "youtube"))]
  {
    let _ = app;
    false
  }
}

/// Focuses the search input, or reports why the key does nothing now.
pub(super) fn open_global_search(app: &mut App) -> bool {
  // The combined search queries YouTube Music, SoundCloud and Bandcamp, none of which needs
  // a login, so it opens from every view.
  if combined_search_answers(app) {
    focus_global_search(app);
    return true;
  }
  match app.availability(Requirement::Capability(Capability::Search)) {
    Availability::Available => {
      focus_global_search(app);
      true
    }
    Availability::NotForSource(_) => {
      app.set_status_message(
        app
          .strings()
          .status
          .app
          .search_source_unavailable(app.strings().sidebar.source_label(app.active_source)),
        4,
      );
      false
    }
  }
}

/// Whether the screen in front takes `key` for its own action, so the global queue control
/// (`e` for the engine, `M` for the mode) must not run there.
fn letter_is_local(app: &App, key: Key) -> bool {
  let block = app.get_current_route().active_block;
  match key {
    Key::Char('e') => block == ActiveBlock::Home,
    Key::Char('M') => matches!(
      block,
      ActiveBlock::MyPlaylists
        | ActiveBlock::Playlists
        | ActiveBlock::PlaylistDetail
        | ActiveBlock::TrackTable
    ),
    _ => false,
  }
}

fn is_input_mode(app: &App) -> bool {
  matches!(
    app.get_current_route().active_block,
    ActiveBlock::Input | ActiveBlock::Dialog(_) | ActiveBlock::ExitPrompt
  ) || {
    {
      false
    }
  }
}

// Handle event for the current active block
fn handle_block_events(key: Key, app: &mut App) {
  let current_route = app.get_current_route();
  match current_route.active_block {
    ActiveBlock::Analysis => {
      analysis::handler(key, app);
    }
    ActiveBlock::Input => {
      input::handler(key, app);
    }
    ActiveBlock::MyPlaylists => {
      playlist::handler(key, app);
    }
    ActiveBlock::TrackTable => {
      track_table::handler(key, app);
    }
    ActiveBlock::HelpMenu => {
      help_menu::handler(key, app);
    }
    ActiveBlock::Error => {
      error_screen::handler(key, app);
    }
    ActiveBlock::SourcePicker => {
      source_picker::handler(key, app);
    }
    ActiveBlock::SearchResultBlock => {
      search_results::handler(key, app);
    }
    ActiveBlock::SearchCollection => {
      search_collection::handler(key, app);
    }
    ActiveBlock::Home => {
      home::handler(key, app);
    }
    ActiveBlock::PlayQueue => {
      play_queue::handler(key, app);
    }
    ActiveBlock::Player => {
      player_view::handler(key, app);
    }
    ActiveBlock::Playlists => {
      playlists_view::handler(key, app);
    }
    ActiveBlock::ListenBrainz => {
      listenbrainz::handler(key, app);
    }
    ActiveBlock::PlaylistDetail => {
      playlist_detail::handler(key, app);
    }
    ActiveBlock::Library => {
      library::handler(key, app);
    }
    ActiveBlock::Empty => {
      empty::handler(key, app);
    }
    ActiveBlock::PlayBar => {
      playbar::handler(key, app);
    }
    ActiveBlock::LyricsView => {
      lyrics_view::handler(key, app);
    }
    ActiveBlock::MiniPlayer => {
      miniplayer::handler(key, app);
    }
    ActiveBlock::CoverArtView => {
      #[cfg(feature = "cover-art")]
      cover_art_view::handler(key, app);
    }
    ActiveBlock::Dialog(_) => {
      dialog::handler(key, app);
    }

    ActiveBlock::ExitPrompt => {}
    ActiveBlock::Settings => {
      settings::handler(key, app);
    }
    ActiveBlock::Queue => {
      queue_menu::handler(key, app);
    }
    ActiveBlock::Stats => {
      stats::handler(key, app);
    }
    ActiveBlock::PluginScreen => {
      plugin_screen::handler(key, app);
    }
  }
}

/// Closes the open dialog without acting on it: Esc and the runner's back key
/// both end here, so the two keys clear the same state.
pub(crate) fn dismiss_dialog(app: &mut App, dialog_context: crate::core::app::DialogContext) {
  if dialog_context == crate::core::app::DialogContext::PersistKeybindingFallback {
    app.set_status_message(app.strings().status.app.shortcut_session_only, 4);
  }
  app.pop_navigation_stack();
  app.clear_dialog_state();
}

/// Whether the combined search or its Album/set detail takes `key` ahead of the global keys.
/// On the combined search `A` only does so on a collection row; elsewhere it stays the global key.
fn search_screen_captures_key(app: &App, key: Key) -> bool {
  let route = app.get_current_route();
  match (route.id.clone(), route.active_block) {
    (RouteId::SearchCollection, ActiveBlock::SearchCollection) => {
      matches!(key, Key::Char('P' | 'w' | 'A' | 'a'))
    }
    (RouteId::Search, ActiveBlock::SearchResultBlock) => {
      key == Key::Char('P')
        // `a` (queue, the global jump-to-album key) and `w` (add to a playlist) on a result.
        || (app.multi_search().is_some() && matches!(key, Key::Char('a' | 'w')))
        || (key == Key::Char('A')
          && app.multi_search().is_some()
          && app.selected_multi_row_is_collection())
        // `v` (the global visualizer key) and `o` (the global jump-to-context key) are the
        // sample and web page keys of a combined-search result.
        || (app.multi_search().is_some() && matches!(key, Key::Char('v' | 'o')))
    }
    _ => false,
  }
}

fn handle_escape(app: &mut App) {
  match app.get_current_route().active_block {
    // The DJ's Esc is now three-state (step back through the picker, clear a
    // half-typed prompt, leave the screen), so a second copy of the rule here would
    // go stale the moment either side changed.
    // The Search view: back to Home (the query and results stay for the next visit).
    ActiveBlock::SearchResultBlock if app.get_current_route().id == RouteId::Search => {
      app.go_back();
    }
    ActiveBlock::SearchResultBlock => {
      app.view.search_selected_block = SearchResultBlock::Empty;
    }
    ActiveBlock::SearchCollection => app.close_search_collection(),
    ActiveBlock::Home
    | ActiveBlock::Player
    | ActiveBlock::Playlists
    | ActiveBlock::ListenBrainz => {
      app.go_back();
    }
    ActiveBlock::PlayQueue => {
      app.go_back();
    }
    // Esc on the detail screen returns to the list it was opened from (Home or the Playlists view).
    ActiveBlock::PlaylistDetail => {
      app.go_back();
    }
    ActiveBlock::Error => {
      app.pop_navigation_stack();
    }
    ActiveBlock::Dialog(dialog_context) => dismiss_dialog(app, dialog_context),
    ActiveBlock::HelpMenu => {
      if app.view.help_filter_editing || !app.view.help_filter.is_empty() {
        help_menu::clear_filter(app);
      } else {
        app.pop_navigation_stack();
      }
    }
    ActiveBlock::TrackTable => {
      app.set_current_route_state(Some(ActiveBlock::Empty), None);
    }
    ActiveBlock::Queue => {
      app.pop_navigation_stack();
    }
    ActiveBlock::LyricsView => {
      // Esc first leaves lyrics browsing mode; a second Esc closes the view.
      if app.view.lyrics_view.manual_index.is_some() {
        app.view.lyrics_view.manual_index = None;
      } else {
        app.pop_navigation_stack();
      }
    }
    ActiveBlock::SourcePicker
    | ActiveBlock::CoverArtView
    | ActiveBlock::MiniPlayer
    | ActiveBlock::PluginScreen
    | ActiveBlock::Analysis => {
      app.pop_navigation_stack();
    }

    ActiveBlock::ExitPrompt => {}
    _ => {
      app.set_current_route_state(Some(ActiveBlock::Empty), None);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::TrackTableContext;

  #[test]
  fn digit_two_opens_the_search_screen_outside_text_input() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, crate::core::user_config::UserConfig::new());

    handle_app(Key::Char('2'), &mut app);

    let route = app.get_current_route();
    assert_eq!(route.id, RouteId::Search);
    assert_eq!(route.active_block, ActiveBlock::Input);
  }

  #[test]
  fn digit_two_is_typed_into_the_search_input() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, crate::core::user_config::UserConfig::new());
    app.push_navigation_stack(RouteId::Search, ActiveBlock::Input);
    app.view.input_context = InputContext::GlobalSearch;

    handle_app(Key::Char('2'), &mut app);

    assert_eq!(app.view.input.iter().collect::<String>(), "2");
  }

  #[test]
  fn search_key_on_the_error_page_dismisses_the_error_first() {
    let mut app = App::default();
    app.handle_error(anyhow::anyhow!("boom"));
    assert_eq!(app.get_current_route().id, RouteId::Error);

    handle_app(app.user_config.keys.search, &mut app);

    let route = app.get_current_route();
    assert_ne!(route.id, RouteId::Error, "the error frame must not survive");
    assert_eq!(route.active_block, ActiveBlock::Input);
    assert!(
      app.api_error().is_empty(),
      "the dismissal drops the message with the frame"
    );

    // A later error must still render: the dismissal above is what keeps the
    // navigation stack free of a deduping `{Error, ...}` frame.
    handle_app(Key::Esc, &mut app);
    app.handle_error(anyhow::anyhow!("again"));
    assert_eq!(app.get_current_route().id, RouteId::Error);
  }

  #[test]
  fn global_shift_w_adds_current_track_from_anywhere() {
    let mut app = App::default();
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));

    handle_app(Key::Char('W'), &mut app);

    assert_eq!(app.status_message(), Some("No track currently playing"));
  }

  #[test]
  fn global_shift_w_is_not_intercepted_in_input_mode() {
    let mut app = App::default();
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));

    handle_app(Key::Char('W'), &mut app);

    assert_eq!(app.view.input, vec!['W']);
    assert!(app.status_message().is_none());
  }

  #[test]
  fn force_previous_track_dispatches_from_anywhere() {
    let mut app = App::default();
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));

    // Default force_previous_track is Key::Char('P')
    handle_app(Key::Char('P'), &mut app);

    // force_previous_track dispatches through App which requires no io_tx in tests,
    // so just confirm the route didn't change (it shouldn't navigate anywhere)
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Empty);
  }

  #[test]
  fn global_shift_f_is_not_intercepted_in_input_mode() {
    let mut app = App::default();
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));

    handle_app(Key::Char('F'), &mut app);

    // In input mode, 'F' should be added to the input buffer
    assert_eq!(app.view.input, vec!['F']);
  }

  #[test]
  fn search_key_outside_playlist_track_table_opens_global_search_input() {
    let mut app = App::default();
    app.track_table.context = Some(TrackTableContext::YouTubePlaylist);
    app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);

    handle_app(app.user_config.keys.search, &mut app);

    assert_eq!(app.view.input_context, InputContext::GlobalSearch);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
  }

  #[test]
  fn slash_opens_the_combined_search_screen_from_other_screens() {
    for route in [RouteId::Home, RouteId::PlayQueue, RouteId::PlaylistDetail] {
      let mut app = App::default();
      app.push_navigation_stack(route.clone(), ActiveBlock::Empty);

      handle_app(Key::Char('/'), &mut app);

      assert_eq!(
        app.get_current_route().id,
        RouteId::Search,
        "from {route:?}"
      );
      assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
      assert_eq!(app.view.input_context, InputContext::GlobalSearch);
    }
  }

  #[test]
  fn slash_from_home_shows_the_three_source_columns_before_any_query() {
    use ratatui::{backend::TestBackend, Terminal};
    let mut app = App::default();
    app.set_active_source(crate::core::source::Source::YouTube);
    app.view.size = crate::core::geometry::Viewport {
      width: 120,
      height: 30,
    };
    app.push_navigation_stack(RouteId::Home, ActiveBlock::Home);

    handle_app(app.user_config.keys.search, &mut app);

    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal
      .draw(|f| crate::tui::ui::draw_main_layout(f, &app))
      .unwrap();
    let text: String = terminal
      .backend()
      .buffer()
      .content()
      .iter()
      .map(|cell| cell.symbol())
      .collect();
    for title in ["YouTube Music", "SoundCloud", "Bandcamp"] {
      assert!(text.contains(title), "missing {title}: {text}");
    }
    assert!(!text.contains("Songs"), "{text}");
    assert!(!text.contains("Artists"), "{text}");
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn plain_comma_fallback_opens_settings_and_prompts_to_persist() {
    let mut app = App::default();
    app.user_config.keys.open_settings = Key::Ctrl(',');
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));

    handle_app(Key::Char(','), &mut app);

    assert_eq!(
      app.keybinding_runtime.effective_open_settings,
      Some(Key::Alt(','))
    );
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(crate::core::app::DialogContext::PersistKeybindingFallback)
    );
    assert!(app.status_message().is_some());
  }

  #[test]
  fn the_copy_key_without_a_clipboard_says_the_clipboard_is_not_available() {
    let mut app = App::default().without_clipboard();
    app.user_config.keys.copy_song_url = Key::Char('c');
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));

    handle_app(app.user_config.keys.copy_song_url, &mut app);

    assert_eq!(app.status_message(), Some("Clipboard not available"));
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn the_search_key_opens_the_combined_search_without_any_login() {
    let mut app = App::default();
    app.set_current_route_state(Some(ActiveBlock::Empty), Some(ActiveBlock::Library));

    handle_app(app.user_config.keys.search, &mut app);

    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
  }
  #[test]
  fn esc_closes_the_audio_analysis_screen() {
    let mut app = App::default();
    app.get_audio_analysis();
    assert_eq!(app.get_current_route().id, RouteId::Analysis);

    handle_app(Key::Esc, &mut app);

    assert_eq!(app.get_current_route().id, RouteId::Home);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Empty);
  }
}

#[cfg(test)]
mod search_banner_focus_tests {
  use super::*;
  use crate::core::app::InputContext;

  #[test]
  fn slash_from_the_results_returns_focus_to_the_banner_and_keeps_the_query() {
    let mut app = App::default();
    app.view.input = "kygo".chars().collect();
    app.view.input_idx = 4;
    app.view.input_cursor_position = 4;
    app.start_multi_source_search("kygo".to_string());
    app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);

    handle_app(Key::Char('/'), &mut app);

    assert_eq!(app.get_current_route().id, RouteId::Search);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    assert_eq!(app.view.input_context, InputContext::GlobalSearch);
    assert_eq!(app.view.input.iter().collect::<String>(), "kygo");
    assert_eq!(
      app.multi_search().map(|s| s.query().to_string()),
      Some("kygo".into())
    );
  }
}
