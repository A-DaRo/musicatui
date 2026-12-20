mod analysis;
mod announcement_prompt;
mod common_key_events;
#[cfg(feature = "cover-art")]
mod cover_art_view;
mod dialog;
mod empty;
mod error_screen;
mod filter_input;
mod friends;
mod help_menu;
mod home;
mod input;
mod library;
mod link_overlay;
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
mod recap_prompt;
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
use crate::core::app::{ActiveBlock, App, InputContext, RouteId, SearchResultBlock, View};
use crate::core::requirement::{Availability, Capability, Requirement};
use crate::tui::event::Key;

pub use announcement_prompt::dismiss as dismiss_announcement;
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

fn should_route_friends_before_globals(key: Key, app: &App) -> bool {
  if app.get_current_route().active_block != ActiveBlock::Friends {
    return false;
  }

  app.view.friend_add_dialog_visible
    || !app.view.friend_search_input.is_empty()
    || matches!(
      key,
      Key::Char('a') | Key::Char('c') | Key::Char('u') | Key::Tab
    )
}

/// Ctrl+h: the page of every command and key, over the current screen.
pub fn open_keys_page(app: &mut App) {
  help_menu::open_everything(app);
}

pub fn handle_app(key: Key, app: &mut App) {
  // The Player's find chooser is a modal: it takes its own keys before any global binding.
  if app.get_current_route().active_block == ActiveBlock::Player && app.player_find().is_some() {
    player_view::handler(key, app);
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

  // The recap and announcement popups map keys ('d', 'o', space) that are also
  // global bindings, so they need the keys before the globals claim them.
  if matches!(
    app.get_current_route().active_block,
    ActiveBlock::RecapPrompt | ActiveBlock::AnnouncementPrompt
  ) {
    handle_block_events(key, app);
    return;
  }

  // Friends has a few local keys that conflict with globals, plus inline input modes
  // that need first chance to consume typed characters.
  if should_route_friends_before_globals(key, app) {
    handle_block_events(key, app);
    return;
  }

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
      && player_view::captures_key_before_globals(key))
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
    _ if key == app.user_config.keys.manage_devices => {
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
    _ if key == app.user_config.keys.force_previous_track => {
      app.apply(Action::ForcePreviousTrack);
    }
    _ if key == app.user_config.keys.help => {
      help_menu::open(app);
    }
    _ if key == app.user_config.keys.show_queue => {
      app.apply(Action::Navigate(NavTarget::Queue));
    }

    _ if key == app.user_config.keys.shuffle => {
      app.apply(Action::ToggleShuffle);
    }
    _ if key == app.user_config.keys.repeat => {
      app.apply(Action::CycleRepeat);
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
    _ if key == app.user_config.keys.copy_song_url => {
      app.apply(Action::CopyUrl(CopyTarget::CurrentSong));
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
    // The play queue's repeat cycles from anywhere outside a text field.
    Key::Char('R') if !is_input_mode(app) => app.play_queue_cycle_repeat(),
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
    ActiveBlock::Input
      | ActiveBlock::Dialog(_)
      | ActiveBlock::AnnouncementPrompt
      | ActiveBlock::ExitPrompt
      | ActiveBlock::RecapPrompt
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

    ActiveBlock::AnnouncementPrompt => {
      announcement_prompt::handler(key, app);
    }
    ActiveBlock::ExitPrompt => {}
    ActiveBlock::Settings => {
      settings::handler(key, app);
    }
    ActiveBlock::Queue => {
      queue_menu::handler(key, app);
    }
    ActiveBlock::Friends => {
      friends::handler(key, app);
    }
    ActiveBlock::Stats => {
      stats::handler(key, app);
    }
    ActiveBlock::RecapPrompt => {
      recap_prompt::handler(key, app);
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
    // Delegated rather than duplicated, the way `ActiveBlock::Friends` is below.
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
    ActiveBlock::Home | ActiveBlock::Player | ActiveBlock::Playlists => {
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

    // Esc hands the popup its own dismissal, like Enter does
    ActiveBlock::AnnouncementPrompt => {
      announcement_prompt::handler(Key::Esc, app);
    }
    ActiveBlock::ExitPrompt => {}
    ActiveBlock::Friends => {
      friends::handler(Key::Esc, app);
    }
    // "[ESC] Later" on the recap popup: dismiss without opening.
    ActiveBlock::RecapPrompt => {
      app.apply(Action::DismissRecapPrompt);
    }
    _ => {
      app.set_current_route_state(Some(ActiveBlock::Empty), None);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::TrackTableContext;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::{channel, TryRecvError};

  fn friends_app() -> App {
    let mut app = App::default();
    app.push_navigation_stack(RouteId::Friends, ActiveBlock::Friends);
    app
  }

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
  fn friends_a_opens_add_dialog_before_the_global_queue_key() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.push_navigation_stack(RouteId::Friends, ActiveBlock::Friends);

    handle_app(Key::Char('a'), &mut app);

    assert!(app.view.friend_add_dialog_visible);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Friends);
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
  }

  #[test]
  fn friends_c_prefers_friend_code_copy_over_global_song_copy() {
    let mut app = friends_app();
    app.friend_code = Some("jay-1234".to_string());
    app.clipboard = None;

    handle_app(Key::Char('c'), &mut app);

    assert_eq!(app.status_message(), Some("Clipboard not available"));
    assert!(!app.view.friend_add_dialog_visible);
  }

  #[test]
  fn friends_search_buffer_keeps_globally_bound_characters_local() {
    let mut app = friends_app();
    app.view.friend_search_input = vec!['j'];

    handle_app(Key::Char('a'), &mut app);
    handle_app(Key::Char('c'), &mut app);

    assert_eq!(app.view.friend_search_input, vec!['j', 'a', 'c']);
    assert!(!app.view.friend_add_dialog_visible);
    assert!(app.status_message().is_none());
  }

  #[test]
  fn friends_without_local_state_still_allows_non_conflicting_globals() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.push_navigation_stack(RouteId::Friends, ActiveBlock::Friends);

    handle_app(app.user_config.keys.next_track, &mut app);

    // With nothing playing the key answers with a status instead of an event.
    assert!(rx.try_recv().is_err());
    assert_eq!(
      app.status_message(),
      Some(app.strings().status.app.nothing_playing)
    );
    assert!(app.view.friend_search_input.is_empty());
    assert!(!app.view.friend_add_dialog_visible);
  }

  #[test]
  fn friends_add_dialog_keeps_priority_for_conflicting_keys() {
    let mut app = friends_app();
    app.open_friend_add_dialog();

    handle_app(Key::Char('c'), &mut app);

    assert!(app.view.friend_add_dialog_visible);
    assert_eq!(app.view.friend_add_input, vec!['c']);
    assert!(app.status_message().is_none());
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

  fn app_with_recap_prompt() -> App {
    let mut app = App::default();
    app.show_recap_prompt(crate::core::app::RecapPromptState {
      path: std::path::PathBuf::from("recap.html"),
      listens: 42,
      year: None,
    });
    app
  }

  #[test]
  fn d_on_the_recap_prompt_disables_it_instead_of_opening_devices() {
    let mut app = app_with_recap_prompt();

    handle_app(Key::Char('d'), &mut app);

    assert!(!app.user_config.behavior.enable_monthly_recap_prompt);
    assert!(app.recap_prompt().is_none());
    assert_ne!(
      app.get_current_route().active_block,
      ActiveBlock::RecapPrompt
    );
  }

  #[test]
  fn esc_on_the_recap_prompt_dismisses_it() {
    let mut app = app_with_recap_prompt();

    handle_app(Key::Esc, &mut app);

    assert!(app.recap_prompt().is_none());
    assert!(app.user_config.behavior.enable_monthly_recap_prompt);
    assert_ne!(
      app.get_current_route().active_block,
      ActiveBlock::RecapPrompt
    );
  }

  #[test]
  fn space_on_the_announcement_prompt_dismisses_it() {
    use crate::core::app::{Announcement, AnnouncementLevel};

    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new_with_state(
      std::sync::mpsc::channel().0,
      crate::core::user_config::UserConfig::new(),
      crate::core::state::RuntimeState::default(),
      Some(dir.path().join("state.yml")),
      crate::core::i18n::Language::En,
    );
    app.enqueue_announcements(vec![Announcement {
      id: "only".to_string(),
      title: "only".to_string(),
      body: "only body".to_string(),
      level: AnnouncementLevel::Info,
      url: None,
      received_at: std::time::Instant::now(),
    }]);
    app.push_navigation_stack(RouteId::AnnouncementPrompt, ActiveBlock::AnnouncementPrompt);

    handle_app(Key::Char(' '), &mut app);

    assert!(app.active_announcement.is_none());
    assert_ne!(
      app.get_current_route().active_block,
      ActiveBlock::AnnouncementPrompt
    );
  }

  #[test]
  fn esc_dismisses_the_announcement_prompt() {
    use crate::core::app::{Announcement, AnnouncementLevel, RouteId};

    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new_with_state(
      std::sync::mpsc::channel().0,
      crate::core::user_config::UserConfig::new(),
      crate::core::state::RuntimeState::default(),
      Some(dir.path().join("state.yml")),
      crate::core::i18n::Language::En,
    );
    let announcement = |id: &str| Announcement {
      id: id.to_string(),
      title: id.to_string(),
      body: format!("{id} body"),
      level: AnnouncementLevel::Info,
      url: None,
      received_at: std::time::Instant::now(),
    };
    app.enqueue_announcements(vec![announcement("first"), announcement("second")]);
    app.push_navigation_stack(RouteId::AnnouncementPrompt, ActiveBlock::AnnouncementPrompt);

    handle_app(Key::Esc, &mut app);
    let active = app.active_announcement.as_ref().map(|a| a.id.as_str());
    assert_eq!(active, Some("second"));
    assert_eq!(app.get_current_route().id, RouteId::AnnouncementPrompt);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::AnnouncementPrompt
    );

    handle_app(Key::Esc, &mut app);
    assert!(app.active_announcement.is_none());
    assert_ne!(app.get_current_route().id, RouteId::AnnouncementPrompt);
    assert_ne!(
      app.get_current_route().active_block,
      ActiveBlock::AnnouncementPrompt
    );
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
