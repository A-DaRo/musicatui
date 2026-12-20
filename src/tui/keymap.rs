//! The terminal's key surface: the help rows, each with the [`Requirement`]
//! it needs and filtered by the active source and the session, and the
//! registry naming the key or gesture that produces each [`Action`].

#![deny(
  clippy::wildcard_enum_match_arm,
  clippy::match_wildcard_for_single_variants
)]

use crate::core::action::{Action, CopyTarget, LibraryTarget, NavTarget};
use crate::core::app::App;
use crate::core::input::Key;
use crate::core::requirement::{Capability, Requirement};
use crate::core::user_config::KeyBindings;

/// How a help row names its key.
pub enum HelpKey {
  /// A rebindable key from `config.yml`; an unmet row stays listed, marked.
  Binding(fn(&KeyBindings) -> Key),
  /// A key the screen hard-codes; an unmet row is hidden.
  Literal(&'static str),
  /// A rebindable key expression built from the running app; treated like
  /// `Binding`.
  Custom(fn(&App) -> String),
}

pub struct HelpEntry {
  pub description: &'static str,
  pub key: HelpKey,
  pub context: &'static str,
  pub needs: Requirement,
}

fn row(description: &'static str, key: HelpKey, context: &'static str) -> HelpEntry {
  HelpEntry {
    description,
    key,
    context,
    needs: Requirement::None,
  }
}

/// A pane key with its fixed arrow alias, for example `<Alt+h> | <Alt+Left>`.
fn with_arrow_alias(app: &App, key: Key, modifiers: &str, arrow: &str) -> String {
  format!(
    "{} | <{}+{}>",
    key,
    modifiers,
    app.strings().help.arrow_key(arrow)
  )
}

impl HelpEntry {
  fn needs(mut self, needs: Requirement) -> Self {
    self.needs = needs;
    self
  }
}

const PLAYLIST_WRITE: Requirement = Requirement::Capability(Capability::PlaylistWrite);
const SEARCH: Requirement = Requirement::Capability(Capability::Search);

/// Every help row using the selected language, before the availability filter.
pub fn help_entries_for(strings: &crate::core::i18n::Strings) -> Vec<HelpEntry> {
  let help = &strings.help;
  use HelpKey::{Binding, Custom, Literal};
  vec![
    row(
      help.next_page,
      Binding(|k| k.next_page),
      help.context_pagination,
    ),
    row(
      help.previous_page,
      Binding(|k| k.previous_page),
      help.context_pagination,
    ),
    row(
      help.playlist_start,
      Binding(|k| k.jump_to_start),
      help.context_pagination,
    ),
    row(
      help.playlist_end,
      Binding(|k| k.jump_to_end),
      help.context_pagination,
    ),
    row(
      help.volume_up,
      Binding(|k| k.increase_volume),
      help.context_general,
    ),
    row(
      help.volume_down,
      Binding(|k| k.decrease_volume),
      help.context_general,
    ),
    row(
      help.next_track,
      Binding(|k| k.next_track),
      help.context_general,
    ),
    row(
      help.previous_track,
      Binding(|k| k.previous_track),
      help.context_general,
    ),
    row(
      help.force_previous_track,
      Binding(|k| k.force_previous_track),
      help.context_general,
    ),
    row(
      help.seek_backward,
      Binding(|k| k.seek_backwards),
      help.context_general,
    ),
    row(
      help.seek_forward,
      Binding(|k| k.seek_forwards),
      help.context_general,
    ),
    row(
      help.toggle_shuffle,
      Binding(|k| k.shuffle),
      help.context_general,
    ),
    row(
      help.copy_song_url,
      Binding(|k| k.copy_song_url),
      help.context_general,
    ),
    row(
      help.cycle_repeat,
      Binding(|k| k.repeat),
      help.context_general,
    ),
    row(
      help.move_left,
      Custom(|app| {
        format!(
          "{} | <{}> | <Ctrl+b>",
          app.user_config.keys.move_left,
          app.strings().help.arrow_key("Left")
        )
      }),
      help.context_general,
    ),
    row(
      help.move_down,
      Custom(|app| {
        format!(
          "{} | <{}> | <Ctrl+n>",
          app.user_config.keys.move_down,
          app.strings().help.arrow_key("Down")
        )
      }),
      help.context_general,
    ),
    row(
      help.move_up,
      Custom(|app| {
        format!(
          "{} | <{}>",
          app.user_config.keys.move_up,
          app.strings().help.arrow_key("Up")
        )
      }),
      help.context_general,
    ),
    row(
      help.move_right,
      Custom(|app| {
        format!(
          "{} | <{}> | <Ctrl+f>",
          app.user_config.keys.move_right,
          app.strings().help.arrow_key("Right")
        )
      }),
      help.context_general_playlist_search,
    ),
    row(help.list_top, Literal("H"), help.context_general),
    row(help.add_to_inbox, Literal("I"), help.context_general),
    row(help.list_bottom, Literal("L"), help.context_general),
    row(help.search, Binding(|k| k.search), help.context_general).needs(SEARCH),
    row(help.filter_help, Binding(|k| k.search), help.context_help),
    row(
      help.filter_settings,
      Binding(|k| k.search),
      help.context_settings,
    ),
    row(
      help.search_playlist_picker,
      Binding(|k| k.search),
      help.context_playlist_picker,
    )
    .needs(PLAYLIST_WRITE),
    row(
      help.toggle_playback,
      Binding(|k| k.toggle_playback),
      help.context_general,
    ),
    row(help.active_mode, Literal("<Enter>"), help.context_general),
    row(
      help.audio_analysis,
      Binding(|k| k.audio_analysis),
      help.context_general,
    ),
    row(help.visualizer_style, Literal("V"), help.context_general),
    row(
      help.lyrics_view,
      Binding(|k| k.lyrics_view),
      help.context_general,
    ),
    row(
      help.lyrics_scroll,
      Custom(|app| {
        format!(
          "{}/{} | <Up>/<Down> | <Ctrl+n>",
          app.user_config.keys.move_up, app.user_config.keys.move_down
        )
      }),
      help.context_lyrics,
    ),
    row(
      help.lyrics_follow,
      Custom(|app| app.strings().help.key_alternative("f", "<Esc>")),
      help.context_lyrics,
    ),
    row(
      help.lyrics_timing,
      Custom(|app| {
        format!(
          "{}/{} | <Right>/<Left> | <Ctrl+f>/<Ctrl+b>",
          app.user_config.keys.move_right, app.user_config.keys.move_left
        )
      }),
      help.context_lyrics,
    ),
    row(
      help.lyrics_seek,
      Custom(|app| {
        let submit = app.user_config.keys.submit;
        if submit == Key::Enter {
          "<Enter>".to_string()
        } else {
          format!("{submit} | <Enter>")
        }
      }),
      help.context_lyrics,
    ),
    row(
      help.miniplayer,
      Binding(|k| k.miniplayer_view),
      help.context_general,
    ),
    #[cfg(feature = "cover-art")]
    row(
      help.cover_art,
      Binding(|k| k.cover_art_view),
      help.context_general,
    ),
    row(help.back, Binding(|k| k.back), help.context_general),
    row(
      help.source_device,
      Binding(|k| k.manage_devices),
      help.context_general,
    ),
    row(
      help.settings_open,
      Custom(|app| app.effective_open_settings_key().to_string()),
      help.context_general,
    ),
    row(
      help.settings_save,
      Custom(|app| app.effective_save_settings_key().to_string()),
      help.context_settings,
    ),
    row(
      help.hover_mode,
      Literal("<Esc>"),
      help.context_selected_block,
    ),
    row(
      help.add_selected_to_playlist,
      Literal("w"),
      help.context_add_track,
    )
    .needs(PLAYLIST_WRITE),
    row(
      help.add_playing_to_playlist,
      Literal("w"),
      help.context_playbar,
    )
    .needs(PLAYLIST_WRITE),
    row(
      help.now_playing_panel,
      Literal("<Enter>"),
      help.context_playbar,
    ),
    row(help.quick_add_playing, Literal("W"), help.context_global).needs(PLAYLIST_WRITE),
    row(help.sidebar_narrower, Literal("{"), help.context_layout),
    row(help.sidebar_wider, Literal("}"), help.context_layout),
    row(help.panels_shorter, Literal("("), help.context_layout),
    row(help.panels_taller, Literal(")"), help.context_layout),
    row(help.layout_reset, Literal("|"), help.context_layout),
    row(
      help.pane_detach,
      Binding(|k| k.detach_pane),
      help.context_layout,
    ),
    row(
      help.pane_close,
      Binding(|k| k.close_pane),
      help.context_layout,
    ),
    row(
      help.pane_focus_left,
      Custom(|app| with_arrow_alias(app, app.user_config.keys.focus_pane_left, "Alt", "Left")),
      help.context_layout,
    ),
    row(
      help.pane_focus_down,
      Custom(|app| with_arrow_alias(app, app.user_config.keys.focus_pane_down, "Alt", "Down")),
      help.context_layout,
    ),
    row(
      help.pane_focus_up,
      Custom(|app| with_arrow_alias(app, app.user_config.keys.focus_pane_up, "Alt", "Up")),
      help.context_layout,
    ),
    row(
      help.pane_focus_right,
      Custom(|app| with_arrow_alias(app, app.user_config.keys.focus_pane_right, "Alt", "Right")),
      help.context_layout,
    ),
    row(
      help.pane_move_left,
      Custom(|app| {
        with_arrow_alias(
          app,
          app.user_config.keys.move_pane_left,
          "Alt+Shift",
          "Left",
        )
      }),
      help.context_layout,
    ),
    row(
      help.pane_move_down,
      Custom(|app| {
        with_arrow_alias(
          app,
          app.user_config.keys.move_pane_down,
          "Alt+Shift",
          "Down",
        )
      }),
      help.context_layout,
    ),
    row(
      help.pane_move_up,
      Custom(|app| with_arrow_alias(app, app.user_config.keys.move_pane_up, "Alt+Shift", "Up")),
      help.context_layout,
    ),
    row(
      help.pane_move_right,
      Custom(|app| {
        with_arrow_alias(
          app,
          app.user_config.keys.move_pane_right,
          "Alt+Shift",
          "Right",
        )
      }),
      help.context_layout,
    ),
    row(
      help.pane_rotate,
      Binding(|k| k.rotate_pane),
      help.context_layout,
    ),
    row(
      help.pane_grow,
      Binding(|k| k.grow_pane),
      help.context_layout,
    ),
    row(
      help.pane_shrink,
      Binding(|k| k.shrink_pane),
      help.context_layout,
    ),
    row(
      help.pane_reset,
      Binding(|k| k.reset_panes),
      help.context_layout,
    ),
    row(
      help.remove_playlist_track,
      Literal("x"),
      help.context_playlist_tracks,
    )
    .needs(PLAYLIST_WRITE),
    row(
      help.play_selection,
      Binding(|k| k.submit),
      help.context_selected_block,
    ),
    row(
      help.search_submit,
      Literal("<Enter>"),
      help.context_search_input,
    )
    .needs(SEARCH),
    row(
      help.cursor_left,
      Custom(|app| format!("<{}>", app.strings().help.arrow_key("Left"))),
      help.context_search_input,
    ),
    row(
      help.cursor_right,
      Custom(|app| format!("<{}>", app.strings().help.arrow_key("Right"))),
      help.context_search_input,
    ),
    row(
      help.input_clear,
      Literal("<Ctrl+l>"),
      help.context_search_input,
    ),
    row(
      help.input_delete_before,
      Literal("<Ctrl+u>"),
      help.context_search_input,
    ),
    row(
      help.input_delete_after,
      Literal("<Ctrl+k>"),
      help.context_search_input,
    ),
    row(
      help.input_delete_word,
      Literal("<Ctrl+w>"),
      help.context_search_input,
    ),
    row(
      help.input_start,
      Literal("<Ctrl+a>"),
      help.context_search_input,
    ),
    row(
      help.input_end,
      Literal("<Ctrl+e>"),
      help.context_search_input,
    ),
    row(
      help.input_escape,
      Literal("<Esc>"),
      help.context_search_input,
    ),
    row(help.playlist_delete, Literal("D"), help.context_playlist).needs(PLAYLIST_WRITE),
    row(
      help.playlist_random,
      Literal("S"),
      help.context_selected_playlist,
    ),
    row(
      help.queue_add,
      Binding(|k| k.add_item_to_queue),
      help.context_hovered_track,
    ),
    row(
      help.queue_show,
      Binding(|k| k.show_queue),
      help.context_general,
    ),
    row(
      help.queue_remove,
      Binding(|k| k.remove_from_queue),
      help.context_queue,
    ),
    row(help.queue_move, Literal("J / K"), help.context_queue),
    row(help.queue_play, Literal("<Enter>"), help.context_queue),
    row(
      help.listening_recap,
      Binding(|k| k.generate_recap),
      help.context_general,
    ),
    row(
      help.stats_open,
      Literal(help.library_sidebar),
      help.context_stats,
    ),
    row(help.stats_period, Literal("[ / ]"), help.context_stats),
    row(help.stats_play, Literal("<Enter>"), help.context_stats),
    // Append new rows here so the pinned English table keeps its indices.
    row(help.settings_button, Literal("o"), help.context_settings),
    row(help.search_screen, Literal("2"), help.context_general),
    row(help.play_queue_screen, Literal("3"), help.context_general),
    row(help.player_view_screen, Literal("4"), help.context_general),
    row(
      help.playlists_view_screen,
      Literal("5"),
      help.context_general,
    ),
    row(help.home_preview, Literal("v"), help.context_general),
    row(help.home_shuffle, Literal("s"), help.context_general),
    row(help.home_engine, Literal("e"), help.context_general),
    row(help.home_refresh, Literal("Ctrl+r"), help.context_general),
    row(
      help.queue_keys,
      Literal("a / e / c / d / J K / w"),
      help.context_queue,
    ),
    row(
      help.queue_more_keys,
      Literal("Enter / + / C / S / R"),
      help.context_queue,
    ),
    row(help.queue_mode_key, Literal("M"), help.context_general),
    row(
      help.preview_keys,
      Literal("Enter / c / d / e / Esc"),
      help.context_queue,
    ),
    row(
      help.detail_keys,
      Literal("Enter / s / d / w"),
      help.context_playlist,
    ),
    row(
      help.save_keys,
      Literal("Enter / Esc"),
      help.context_playlist_picker,
    ),
    // Appended after the table's other rows: the pinned English table counts rows by index.
    row(
      help.playlist_delete,
      Literal("D"),
      help.context_cross_playlists,
    ),
    row(
      help.cross_list_keys,
      Literal("N / r / x"),
      help.context_playlists_view,
    ),
    row(
      help.cross_offline_keys,
      Literal("O"),
      help.context_playlists_view,
    ),
    row(
      help.import_playlist,
      Literal("I"),
      help.context_playlists_view,
    ),
    row(
      help.cross_detail_keys,
      Literal("J / K / d / + / x / a"),
      help.context_playlist,
    ),
    row(help.player_preview_open, Literal("i"), help.context_queue),
    row(
      help.player_keys,
      Literal("w / o / r / v"),
      help.context_player,
    ),
    row(
      help.player_preview_keys,
      Literal("Enter / a / v / w / o"),
      help.context_player,
    ),
    row(help.player_find, Literal("f"), help.context_player),
    row(help.player_like, Literal("L"), help.context_player),
    row(help.player_like, Literal("L"), help.context_playlist),
    // The Home cards, appended after the Player rows like them.
    row(
      help.home_cards,
      Literal("Tab / h / l"),
      help.context_general,
    ),
    row(
      help.home_now_playing,
      Literal("Enter"),
      help.context_general,
    ),
    row(
      help.home_top_playlists,
      Literal("Enter / s / i / D"),
      help.context_general,
    ),
    row(
      help.home_recent,
      Literal("Enter / a / w / i"),
      help.context_general,
    ),
    row(help.keys_help_page, Literal("Ctrl+h"), help.context_general),
  ]
}

/// The help rows the app can serve now, as `[description, key, context]`;
/// an unmet rebindable row stays, marked with the reason.
pub fn help_rows(app: &App) -> Vec<Vec<String>> {
  help_entries_for(app.strings())
    .into_iter()
    .filter_map(|entry| {
      let availability = app.availability(entry.needs);
      let description = if availability.is_available() {
        entry.description.to_string()
      } else if matches!(entry.key, HelpKey::Literal(_)) {
        return None;
      } else {
        app.strings().help.unavailable_description(
          entry.description,
          &availability.localized_hint(app.strings())?,
        )
      };
      let key = key_label(app, &entry.key);
      Some(vec![description, key, entry.context.to_string()])
    })
    .collect()
}

/// The key label of a help row as this build binds it.
fn key_label(app: &App, key: &HelpKey) -> String {
  match key {
    HelpKey::Binding(read) => {
      let key = read(&app.user_config.keys);
      if key == Key::Unknown {
        app.strings().help.key_disabled.to_string()
      } else {
        key.to_string()
      }
    }
    HelpKey::Literal(text) => text.to_string(),
    HelpKey::Custom(build) => build(app),
  }
}

/// The views the Ctrl+h page groups its rows under, in page order. A help row whose context
/// is none of these keeps its own context as its group, after them.
pub const PAGE_GROUPS: [&str; 8] = [
  "Global",
  "Home",
  "Search",
  "Queue",
  "Player",
  "Playlists",
  "Playlist detail",
  "Overlays/Link",
];

/// A key a view binds that the help table does not name. Listed on the Ctrl+h page only when
/// its requirement is met and the group does not already show the same key.
struct PageExtra {
  group: &'static str,
  key: &'static str,
  what: &'static str,
  needs: Requirement,
}

const fn extra(group: &'static str, key: &'static str, what: &'static str) -> PageExtra {
  PageExtra {
    group,
    key,
    what,
    needs: Requirement::None,
  }
}

const EXTRAS: &[PageExtra] = &[
  extra("Home", "Tab", "Show the next home card"),
  extra("Home", "h", "Show the previous home card"),
  extra("Home", "l", "Show the next home card"),
  extra("Home", "Enter", "Open the selected home item"),
  extra("Home", "s", "Shuffle-play the selected home item"),
  extra("Home", "e", "Cycle the autoplay engine"),
  extra("Home", "N", "Create a new playlist"),
  extra("Home", "v", "Preview the selected home item"),
  extra("Home", "Ctrl+r", "Refresh the autoplay mixes"),
  extra(
    "Home",
    "w | P",
    "Add the now playing track, or the selected recent track, to a playlist",
  ),
  extra("Home", "a", "Queue the selected recent track"),
  extra(
    "Home",
    "i",
    "Preview the selected recent track, or open the selected playlist",
  ),
  extra("Home", "D", "Delete the selected playlist"),
  extra(
    "Search",
    "m",
    "Link this result as a copy or pair it across sites",
  ),
  extra("Search", "Enter", "Play the selected result"),
  extra("Search", "a", "Queue the selected result"),
  extra(
    "Search",
    "A",
    "Queue every track of the selected album or set",
  ),
  extra(
    "Search",
    "i",
    "Preview the selected track in the Player view",
  ),
  extra(
    "Search",
    "v",
    "Play a 30-second sample of the selected track",
  ),
  extra(
    "Search",
    "o",
    "Open the selected track's copy in the web page",
  ),
  extra("Search", "I", "Add the selected track to the inbox"),
  extra("Search", "w | P", "Add the selected track to a playlist"),
  extra("Search", "Tab | l", "Switch to the next results column"),
  extra("Search", "h", "Switch to the previous results column"),
  extra("Queue", "Enter", "Play the selected row"),
  extra("Queue", "C", "Clear the queue"),
  extra("Queue", "S", "Save the queue as a playlist"),
  extra("Queue", "R", "Cycle repeat"),
  extra("Queue", "a", "Cycle the queue mode"),
  extra("Queue", "e", "Cycle the queue engine"),
  extra("Queue", "c", "Reroll the queued mix"),
  extra("Queue", "d", "Remove the selected row from the queue"),
  extra("Queue", "J", "Move the selected row down"),
  extra("Queue", "K", "Move the selected row up"),
  extra("Queue", "w | P", "Add the selected row to a playlist"),
  extra("Queue", "i", "Preview the selected row"),
  extra(
    "Queue",
    "+",
    "Play the selected queued track next, or raise the volume",
  ),
  extra("Player", "Enter", "Play this copy"),
  extra("Player", "r", "Rematch this copy with the other sites"),
  extra("Player", "y", "Find this track on YouTube"),
  extra("Player", "s", "Find this track on SoundCloud"),
  extra("Player", "b", "Find this track on Bandcamp"),
  extra("Player", "f", "Find this track on the other sites"),
  extra("Player", "v", "Sample the track"),
  extra("Player", "o", "Open the track page"),
  extra("Player", "L", "Like or unlike the track"),
  extra("Player", "a", "Queue this copy"),
  extra("Player", "w | P", "Add this track to a playlist"),
  extra("Playlists", "Enter", "Play the selected playlist"),
  extra("Playlists", "s", "Shuffle the selected playlist"),
  extra("Playlists", "O", "Keep the selected playlist offline"),
  extra("Playlists", "D", "Delete the selected playlist"),
  extra("Playlists", "N", "Create a new playlist"),
  extra("Playlists", "r", "Rename the selected playlist"),
  extra("Playlists", "x", "Rescan the selected playlist's links"),
  extra("Playlists", "I", "Import a playlist"),
  extra("Playlist detail", "Enter", "Play from the selected entry"),
  extra("Playlist detail", "s", "Shuffle-play this playlist"),
  extra("Playlist detail", "J", "Move the selected entry down"),
  extra("Playlist detail", "K", "Move the selected entry up"),
  extra(
    "Playlist detail",
    "+",
    "Add the playing track to this playlist",
  ),
  extra("Playlist detail", "x", "Rescan the selected entry"),
  extra("Playlist detail", "a", "Queue the selected entry"),
  extra(
    "Playlist detail",
    "d",
    "Remove the selected entry from this playlist",
  ),
  extra(
    "Playlist detail",
    "w | P",
    "Add the selected entry to another playlist",
  ),
  extra("Playlist detail", "i", "Preview the selected entry"),
  extra("Playlist detail", "D", "Delete this playlist"),
  extra("Playlist detail", "L", "Like the selected entry"),
  extra(
    "Overlays/Link",
    "Enter",
    "Link the copy to the chosen track",
  ),
  extra("Overlays/Link", "Esc", "Close the link menu"),
  extra("Overlays/Link", "Up/Down", "Move the choice"),
  extra("Overlays/Link", "Ctrl+n/p", "Move the choice"),
  extra(
    "Overlays/Link",
    "j/k",
    "Move the choice while the filter is empty",
  ),
  extra("Overlays/Link", "Backspace", "Shorten the filter"),
  extra("Overlays/Link", "letters", "Filter the choices"),
];

fn add_page_row(
  groups: &mut Vec<(String, Vec<Vec<String>>)>,
  group: String,
  what: String,
  key: String,
) {
  let row = vec![what, key, group.clone()];
  match groups.iter_mut().find(|(name, _)| *name == group) {
    Some((_, rows)) => rows.push(row),
    None => groups.push((group, vec![row])),
  }
}

/// The rows of the Ctrl+h page as `[description, key, group]`, grouped by view in
/// [`PAGE_GROUPS`] order. It draws the same help table as [`help_rows`] and the view key
/// list in [`EXTRAS`], and leaves out every row whose requirement this session does not meet.
pub fn keys_page_rows(app: &App) -> Vec<Vec<String>> {
  let help = &app.strings().help;
  let mut groups: Vec<(String, Vec<Vec<String>>)> = Vec::new();
  for entry in help_entries_for(app.strings()) {
    if !app.availability(entry.needs).is_available() {
      continue;
    }
    let group = match entry.context {
      context
        if [
          help.context_general,
          help.context_global,
          help.context_pagination,
          help.context_layout,
          help.context_help,
          help.context_playbar,
        ]
        .contains(&context) =>
      {
        PAGE_GROUPS[0].to_string()
      }
      context
        if [
          help.context_search_input,
          help.context_search_results,
          help.context_general_playlist_search,
        ]
        .contains(&context) =>
      {
        PAGE_GROUPS[2].to_string()
      }
      context if context == help.context_queue => PAGE_GROUPS[3].to_string(),
      context if context == help.context_player || context == help.context_lyrics => {
        PAGE_GROUPS[4].to_string()
      }
      context
        if [
          help.context_playlists_view,
          help.context_cross_playlists,
          help.context_sidebar_playlists,
          help.context_playlist_sync,
          help.context_sortable_lists,
        ]
        .contains(&context) =>
      {
        PAGE_GROUPS[5].to_string()
      }
      context
        if [
          help.context_playlist,
          help.context_playlist_tracks,
          help.context_filtered_playlist_tracks,
          help.context_selected_playlist,
        ]
        .contains(&context) =>
      {
        PAGE_GROUPS[6].to_string()
      }
      context
        if [
          help.context_playlist_picker,
          help.context_add_track,
          help.context_save_album,
        ]
        .contains(&context) =>
      {
        PAGE_GROUPS[7].to_string()
      }
      other => other.to_string(),
    };
    add_page_row(
      &mut groups,
      group,
      entry.description.to_string(),
      key_label(app, &entry.key),
    );
  }
  for extra in EXTRAS {
    if !app.availability(extra.needs).is_available() {
      continue;
    }
    let shown = groups
      .iter()
      .any(|(group, rows)| group == extra.group && rows.iter().any(|row| row[1] == extra.key));
    if !shown {
      add_page_row(
        &mut groups,
        extra.group.to_string(),
        extra.what.to_string(),
        extra.key.to_string(),
      );
    }
  }
  groups.sort_by_key(|(name, _)| {
    PAGE_GROUPS
      .iter()
      .position(|group| group == name)
      .unwrap_or(PAGE_GROUPS.len())
  });
  groups.into_iter().flat_map(|(_, rows)| rows).collect()
}

/// Where the terminal offers a shared [`Action`].
// Read by the meta-test only, until the GUI affordance table lands.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub enum TuiSurface {
  /// A rebindable key from `config.yml`, read like [`HelpKey::Binding`].
  Binding(fn(&KeyBindings) -> Key),
  /// A key one screen hard-codes; `context` names the screen like the help table.
  Literal {
    key: &'static str,
    context: &'static str,
  },
  /// A pointer gesture with no key at all.
  Mouse(&'static str),
}

/// Whether a frontend offers an [`Action`] at all.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub enum Exposure<S> {
  Bound(S),
  /// No producer in this build, and why.
  Unbound(&'static str),
}

const ENTER: &str = "<Enter>";
const ESC: &str = "<Esc>";
const PLUGIN_ONLY: &str = "plugin-only: the scripting engine is its only producer";
const NO_AI_DJ: Exposure<TuiSurface> =
  Exposure::Unbound("the AI DJ keys exist only in ai-dj builds");

fn binding(read: fn(&KeyBindings) -> Key) -> Exposure<TuiSurface> {
  Exposure::Bound(TuiSurface::Binding(read))
}

fn literal(key: &'static str, context: &'static str) -> Exposure<TuiSurface> {
  Exposure::Bound(TuiSurface::Literal { key, context })
}

/// Each [`Action`]'s primary terminal surface; `Bound` means reachable in this build.
// No production caller yet: the meta-test below and the GUI affordance table read it.
#[allow(dead_code)]
pub fn default_binding(action: &Action) -> Exposure<TuiSurface> {
  use Exposure::Unbound;
  match action {
    Action::Play => Unbound("the terminal binds the play/pause toggle, not the play intent"),
    Action::Pause => Unbound("the terminal binds the play/pause toggle, not the pause intent"),
    Action::TogglePlayback => binding(|k| k.toggle_playback),
    Action::NextTrack => binding(|k| k.next_track),
    Action::PreviousTrack => binding(|k| k.previous_track),
    Action::ForcePreviousTrack => binding(|k| k.force_previous_track),
    Action::SeekTo(_) => Exposure::Bound(TuiSurface::Mouse(
      "a click or drag on the playbar progress line",
    )),
    Action::SeekForward => binding(|k| k.seek_forwards),
    Action::SeekBackward => binding(|k| k.seek_backwards),
    Action::SetVolume(_) => Unbound("the terminal steps the volume, it never sets it"),
    Action::VolumeUp => binding(|k| k.increase_volume),
    Action::VolumeDown => binding(|k| k.decrease_volume),
    Action::SetShuffle(_) => Unbound("the terminal toggles shuffle, it never sets it"),
    Action::ToggleShuffle => binding(|k| k.shuffle),
    Action::CycleRepeat => binding(|k| k.repeat),
    Action::SetRepeat(_) => Unbound("the terminal cycles repeat, it never sets it"),
    Action::PlayUris { .. } => literal(
      ENTER,
      "Track table / search songs / artist top tracks / recently played",
    ),
    Action::QueueTrack(_) => binding(|k| k.add_item_to_queue),
    Action::PlayQueueItem { .. } => literal(ENTER, "Queue"),
    Action::PlayCrossPlaylist { .. } => literal(ENTER, "Play cross playlist"),
    Action::RemoveFromQueue { .. } => binding(|k| k.remove_from_queue),
    Action::MoveQueueItem { .. } => literal("J / K", "Queue"),
    Action::ClearQueue => Unbound("the terminal queue removes one item at a time"),
    Action::SearchActiveSource(_) => literal(ENTER, "Search input"),
    Action::AddTrackToPlaylist { .. } => literal(ENTER, "Add to playlist picker"),
    Action::RemoveTrackFromPlaylist { .. } => literal(ENTER, "Remove track confirmation"),
    Action::DeletePlaylist(_) => literal("D", "Playlist"),
    Action::AddFriendByCode(_) => literal(ENTER, "Add friend dialog"),
    Action::AddFriendById(_) => literal(ENTER, "Add friend dialog"),
    Action::UnfollowFriend(_) => literal("u", "Friends"),
    Action::SearchFriendUsers(_) => literal("typing", "Add friend dialog"),
    Action::Notify(..) => Unbound("a status message is a consequence, never a gesture"),
    Action::NotifyError(..) => Unbound("a status message is a consequence, never a gesture"),
    Action::Navigate(NavTarget::Home) => {
      Unbound("the terminal reaches Home by popping the stack, never by a key")
    }
    Action::Navigate(NavTarget::Queue) => binding(|k| k.show_queue),
    Action::Navigate(NavTarget::Settings) => binding(|k| k.open_settings),
    Action::Navigate(NavTarget::Devices) => binding(|k| k.manage_devices),
    Action::Navigate(NavTarget::Help) => binding(|k| k.help),
    Action::Navigate(NavTarget::Lyrics) => binding(|k| k.lyrics_view),
    Action::Navigate(NavTarget::Analysis) => binding(|k| k.audio_analysis),
    Action::Navigate(NavTarget::MiniPlayer) => binding(|k| k.miniplayer_view),
    Action::Back => Unbound(
      "the back key runs the runner's richer path: filter clear, settings prompt, announcement dismissal, search double-pop, exit prompt",
    ),
    Action::Open(_) => literal(ENTER, "Selected block"),
    Action::OpenLibrary(LibraryTarget::Friends | LibraryTarget::Stats) => {
      literal(ENTER, "Library sidebar")
    }
    Action::SelectSource(_) => literal(ENTER, "Source picker"),
    Action::OpenAddTrackDialog => literal("w", "Track table"),
    Action::OpenAddTrackDialogFor { .. } => literal(
      "w",
      "Track table / search songs / artist top tracks / recently played",
    ),
    Action::OpenAddPlayingTrackDialog => literal("W", "Global"),
    Action::OpenRemoveTrackDialog => literal("x", "Track table (playlist views)"),
    Action::CopyUrl(CopyTarget::CurrentSong) => binding(|k| k.copy_song_url),
    Action::GenerateRecap => binding(|k| k.generate_recap),
    Action::GenerateStatsRecap => Unbound("the terminal's recap key reads the Stats route"),
    Action::CycleStatsPeriod { .. } => literal("[ / ]", "Stats"),
    Action::SetPlaybarSegment { .. } => Unbound(PLUGIN_ONLY),
    Action::ShowPopup(_) => Unbound(PLUGIN_ONLY),
    Action::ClosePopup => literal("<Esc>", "Plugin popup"),
    Action::SetTheme(_) => Unbound(PLUGIN_ONLY),
    Action::SaveSettings => binding(|k| k.save_settings),
    Action::SetSetting { .. } => Unbound("the GUI's settings page sets one row"),
    Action::CycleVisualizerStyle => literal("V", "Audio analysis"),
    Action::SetScreenContent { .. } => Unbound(PLUGIN_ONLY),
    Action::ShowScreen(_) => Unbound(PLUGIN_ONLY),
    Action::CloseScreen(_) => Unbound(PLUGIN_ONLY),
    Action::QueueTracks(_) => Unbound("the DJ and MCP queue tools have no gesture"),
    Action::SetDjVibe(_) => Unbound("the DJ and MCP vibe tools have no gesture"),
    Action::AskDj(_) => {
      {
        NO_AI_DJ
      }
    }
    Action::DjVibeShift => {
      {
        NO_AI_DJ
      }
    }
    Action::ToggleDjAutoQueue => {
      {
        NO_AI_DJ
      }
    }
    Action::ToggleDjFreshOnly => {
      {
        NO_AI_DJ
      }
    }
    Action::OpenDjSetup => {
      {
        NO_AI_DJ
      }
    }
    Action::DismissDjSetup => {
      {
        NO_AI_DJ
      }
    }
    Action::CommitDjSetup => {
      {
        NO_AI_DJ
      }
    }
    Action::OpenRecap => literal(ENTER, "Recap prompt"),
    Action::DismissRecapPrompt => literal(ESC, "Recap prompt"),
    Action::DisableRecapPrompt => literal("d", "Recap prompt"),
    Action::DismissAnnouncement { .. } => literal(ENTER, "Announcement prompt"),
    Action::OpenAnnouncementUrl { .. } => {
      Unbound("the announcement prompt shows its link as text; the GUI strip opens it")
    }
    Action::OpenChangelogLink { .. } => {
      Unbound("the terminal Home shows its links as text; the GUI Welcome page opens them")
    }
  }
}

#[cfg(test)]
mod tests {
  /// Without ai-dj no help row, sidebar row or settings row names the AI DJ.
  #[test]
  fn a_build_without_ai_dj_lists_no_dj_help_rows() {
    let rows = super::help_entries_for(&crate::core::i18n::EN);
    for row in &rows {
      assert!(
        !row.description.contains("DJ") && !row.context.contains("DJ"),
        "help row names the AI DJ: {}",
        row.description
      );
    }
  }

  use std::collections::BTreeSet;
  use std::path::{Path, PathBuf};

  use super::*;
  use crate::core::action::{OpenTarget, RepeatSetting, SettingInput};
  use crate::core::plugin_api::{PluginPopup, PluginScreenContent};
  use crate::core::source::Source;
  use crate::core::theme::{Color, ThemeField};

  fn descriptions(app: &App) -> Vec<String> {
    help_rows(app)
      .into_iter()
      .map(|mut row| row.swap_remove(0))
      .collect()
  }

  #[test]
  fn help_events_translate_words_without_changing_literal_keys() {
    use crate::core::i18n::Language;
    let mut app = App::default();
    for language in [Language::En, Language::ZhHans, Language::ZhHant] {
      app.user_config.behavior.language = language;
      app.refresh_language();
      let help = &app.strings().help;
      let rows = help_rows(&app);
      let event = |description| rows.iter().find(|row| row[0] == description).unwrap()[1].clone();
      assert_eq!(
        event(help.move_left),
        format!(
          "{} | <{}> | <Ctrl+b>",
          app.user_config.keys.move_left,
          help.arrow_key("Left")
        )
      );
      assert_eq!(
        event(help.move_down),
        format!(
          "{} | <{}> | <Ctrl+n>",
          app.user_config.keys.move_down,
          help.arrow_key("Down")
        )
      );
      assert_eq!(
        event(help.move_up),
        format!(
          "{} | <{}>",
          app.user_config.keys.move_up,
          help.arrow_key("Up")
        )
      );
      assert_eq!(
        event(help.move_right),
        format!(
          "{} | <{}> | <Ctrl+f>",
          app.user_config.keys.move_right,
          help.arrow_key("Right")
        )
      );
      assert_eq!(
        event(help.lyrics_follow),
        help.key_alternative("f", "<Esc>")
      );
      assert_eq!(event(help.lyrics_seek), "<Enter>");
    }
  }

  #[test]
  fn the_help_page_lists_random_play_for_a_source_without_likes() {
    let mut app = App::default();
    app.active_source = Source::YouTube;
    let rows = descriptions(&app);
    assert!(rows.contains(&"Play random song in playlist".to_string()));
  }

  #[test]
  fn the_key_column_follows_the_configured_binding() {
    let mut app = App::default();
    app.user_config.keys.next_track = Key::Char('N');
    let row = help_rows(&app)
      .into_iter()
      .find(|row| row[0] == "Skip to next track")
      .expect("the next-track row");
    assert_eq!(row[1], "N");
    assert_eq!(row[2], "General");
  }

  /// The variants no terminal gesture produces, in every build.
  const UNBOUND: &[&str] = &[
    "Back",
    "ClearQueue",
    "CloseScreen",
    "GenerateStatsRecap",
    "Notify",
    "NotifyError",
    "OpenAnnouncementUrl",
    "OpenChangelogLink",
    "Pause",
    "Play",
    "QueueTracks",
    "SetDjVibe",
    "SetPlaybarSegment",
    "SetRepeat",
    "SetScreenContent",
    "SetSetting",
    "SetShuffle",
    "SetTheme",
    "SetVolume",
    "ShowPopup",
    "ShowScreen",
  ];

  /// Bound only with `ai-dj`: their producers are on disk but compiled out here.
  const FEATURE_UNBOUND: &[&str] = &[
    "AskDj",
    "CommitDjSetup",
    "DismissDjSetup",
    "DjVibeShift",
    "OpenDjSetup",
    "ToggleDjAutoQueue",
    "ToggleDjFreshOnly",
  ];

  fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
  }

  fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
      return;
    };
    for entry in entries.flatten() {
      let path = entry.path();
      if path.is_dir() {
        rs_files(&path, out);
      } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
        out.push(path);
      }
    }
  }

  /// `source` without its test items and comment lines: a gated block item
  /// runs to its column-0 `}` (rustfmt's shape), a braceless one to its `;`.
  fn production_half(source: &str) -> String {
    let mut out = String::new();
    let mut gated = false;
    let mut in_block = false;
    let mut in_item = false;
    for line in source.lines() {
      if in_block {
        in_block = line != "}";
        continue;
      }
      if in_item {
        in_item = !line.ends_with(';');
        continue;
      }
      if gated {
        gated = line.starts_with("#[");
        if !gated {
          in_block = line.ends_with('{');
          in_item = !in_block && !line.ends_with(';') && !line.ends_with('}');
        }
        continue;
      }
      if line.starts_with("#[cfg(test)]") || line.starts_with("#[cfg(all(test") {
        gated = true;
        continue;
      }
      if line.trim_start().starts_with("//") {
        continue;
      }
      out.push_str(line);
      out.push('\n');
    }
    out
  }

  fn leading_ident(text: &str) -> &str {
    let end = text
      .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
      .unwrap_or(text.len());
    &text[..end]
  }

  /// The variant names of `pub enum Action`, read from its source: the lines
  /// at exactly two spaces whose identifier is followed by `,`, `(` or ` {`.
  fn action_variant_names() -> BTreeSet<String> {
    let source = std::fs::read_to_string(repo_root().join("src/core/action/mod.rs")).unwrap();
    source
      .lines()
      .skip_while(|line| *line != "pub enum Action {")
      .skip(1)
      .take_while(|line| *line != "}")
      .filter_map(|line| {
        let rest = line.strip_prefix("  ")?;
        let name = leading_ident(rest);
        let tail = &rest[name.len()..];
        let is_variant = !name.is_empty()
          && (tail.starts_with(',') || tail.starts_with('(') || tail.starts_with(" {"));
        is_variant.then(|| name.to_string())
      })
      .collect()
  }

  /// `Action::<Name>` in `source`, bounded on both sides so `PlaybackAction::`
  /// is skipped and `Action::Play` is not found inside `Action::PlayUris`.
  fn producers_in(source: &str) -> BTreeSet<String> {
    let production = production_half(source);
    let mut found = BTreeSet::new();
    for (start, needle) in production.match_indices("Action::") {
      let before = start.checked_sub(1).map(|i| production.as_bytes()[i]);
      if before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
        continue;
      }
      let name = leading_ident(&production[start + needle.len()..]);
      if !name.is_empty() {
        found.insert(name.to_string());
      }
    }
    found
  }

  /// Every variant some production file under `src/tui/` builds. The
  /// registry itself is skipped: it names every variant and produces none.
  fn tui_producers() -> BTreeSet<String> {
    let mut files = Vec::new();
    rs_files(&repo_root().join("src/tui"), &mut files);
    let registry = repo_root().join("src/tui/keymap.rs");
    files
      .iter()
      .filter(|path| **path != registry)
      .flat_map(|path| producers_in(&std::fs::read_to_string(path).unwrap()))
      .collect()
  }

  /// Derived `Debug` starts with the variant name: `Play`, `SeekTo(0)`,
  /// `PlayUris { .. }`.
  fn variant_name(action: &Action) -> String {
    format!("{action:?}")
      .split(['(', ' '])
      .next()
      .unwrap()
      .to_string()
  }

  /// One value per `Action` variant, with a reachable payload where the
  /// registry answers per payload.
  fn sample_actions() -> Vec<Action> {
    let text = String::new;
    let track = || crate::core::test_helpers::track_info("4uLU6hMCjMI75M1A2tKUQC", "T");
    vec![
      Action::Play,
      Action::Pause,
      Action::TogglePlayback,
      Action::NextTrack,
      Action::PreviousTrack,
      Action::ForcePreviousTrack,
      Action::SeekTo(0),
      Action::SeekForward,
      Action::SeekBackward,
      Action::SetVolume(0),
      Action::VolumeUp,
      Action::VolumeDown,
      Action::SetShuffle(false),
      Action::ToggleShuffle,
      Action::CycleRepeat,
      Action::SetRepeat(RepeatSetting::Off),
      Action::PlayUris {
        uris: vec![],
        offset: None,
      },
      Action::QueueTrack(track()),
      Action::PlayQueueItem {
        uri: text(),
        position: 0,
      },
      Action::PlayCrossPlaylist {
        name: text(),
        start: 0,
        shuffle: false,
      },
      Action::RemoveFromQueue {
        uri: text(),
        position: 0,
      },
      Action::MoveQueueItem {
        uri: text(),
        from: 0,
        to: 0,
      },
      Action::ClearQueue,
      Action::SearchActiveSource(text()),
      Action::AddTrackToPlaylist {
        playlist: text(),
        track: text(),
      },
      Action::RemoveTrackFromPlaylist {
        playlist: text(),
        track: text(),
        position: 0,
      },
      Action::DeletePlaylist(text()),
      Action::AddFriendByCode(text()),
      Action::AddFriendById(text()),
      Action::UnfollowFriend(text()),
      Action::SearchFriendUsers(text()),
      Action::Notify(text(), 0),
      Action::NotifyError(text(), 0),
      Action::Navigate(NavTarget::Queue),
      Action::Back,
      Action::Open(OpenTarget::SourcePlaylist(text())),
      Action::OpenLibrary(LibraryTarget::Stats),
      Action::SelectSource(Source::YouTube),
      Action::OpenAddTrackDialog,
      Action::OpenAddTrackDialogFor {
        track_id: None,
        track_name: text(),
      },
      Action::OpenAddPlayingTrackDialog,
      Action::OpenRemoveTrackDialog,
      Action::CopyUrl(CopyTarget::CurrentSong),
      Action::GenerateRecap,
      Action::GenerateStatsRecap,
      Action::CycleStatsPeriod { forward: true },
      Action::SetPlaybarSegment {
        plugin: text(),
        text: None,
      },
      Action::ShowPopup(PluginPopup {
        title: text(),
        lines: vec![],
      }),
      Action::ClosePopup,
      Action::SetTheme(vec![(ThemeField::Active, Color::Reset)]),
      Action::SaveSettings,
      Action::SetSetting {
        id: text(),
        value: SettingInput::Bool(true),
      },
      Action::CycleVisualizerStyle,
      Action::OpenRecap,
      Action::DismissRecapPrompt,
      Action::DisableRecapPrompt,
      Action::DismissAnnouncement { id: text() },
      Action::OpenAnnouncementUrl { id: text() },
      Action::OpenChangelogLink { url: text() },
      Action::SetScreenContent {
        name: text(),
        content: PluginScreenContent::default(),
      },
      Action::ShowScreen(text()),
      Action::CloseScreen(text()),
      Action::QueueTracks(vec![]),
      Action::SetDjVibe(None),
      Action::AskDj(text()),
      Action::DjVibeShift,
      Action::ToggleDjAutoQueue,
      Action::ToggleDjFreshOnly,
      Action::OpenDjSetup,
      Action::DismissDjSetup,
      Action::CommitDjSetup,
    ]
  }

  #[test]
  fn every_action_variant_has_exactly_one_sample() {
    let names: Vec<String> = sample_actions().iter().map(variant_name).collect();
    let sampled: BTreeSet<String> = names.iter().cloned().collect();
    assert_eq!(sampled.len(), names.len(), "a variant is sampled twice");
    assert_eq!(
      sampled,
      action_variant_names(),
      "sample_actions() and `pub enum Action` disagree"
    );
  }

  #[test]
  fn the_unbound_set_is_pinned_by_name() {
    let measured: BTreeSet<String> = sample_actions()
      .iter()
      .filter(|action| matches!(default_binding(action), Exposure::Unbound(_)))
      .map(variant_name)
      .collect();
    let pinned: BTreeSet<String> = UNBOUND
      .iter()
      .chain(FEATURE_UNBOUND)
      .map(|name| name.to_string())
      .collect();
    assert_eq!(measured, pinned, "move UNBOUND together with the registry");
  }

  #[test]
  fn bound_variants_have_a_terminal_producer_and_unbound_ones_have_none() {
    let producers = tui_producers();
    for action in sample_actions() {
      let name = variant_name(&action);
      match default_binding(&action) {
        Exposure::Bound(_) => assert!(
          producers.contains(&name),
          "Action::{name} claims a surface but nothing under src/tui/ builds it"
        ),
        Exposure::Unbound(reason) => assert!(
          FEATURE_UNBOUND.contains(&name.as_str()) || !producers.contains(&name),
          "Action::{name} is Unbound ({reason}) but src/tui/ builds it"
        ),
      }
    }
  }

  #[test]
  fn the_payloads_no_gesture_reaches_are_pinned_by_hand() {
    let unreached = [Action::Navigate(NavTarget::Home)];
    for action in &unreached {
      assert!(
        matches!(default_binding(action), Exposure::Unbound(_)),
        "{action:?}"
      );
    }
    for target in NavTarget::ALL {
      if target != NavTarget::Home {
        assert!(
          matches!(
            default_binding(&Action::Navigate(target)),
            Exposure::Bound(_)
          ),
          "{target:?}"
        );
      }
    }
  }

  #[test]
  fn the_enum_scanner_keeps_variants_and_drops_docs_attributes_and_fields() {
    let names = action_variant_names();
    assert!(
      names.contains("QueueTracks"),
      "a variant after a cfg_attr line"
    );
    assert!(names.contains("DjVibeShift"), "a variant with no doc line");
    assert!(names.contains("PlayUris"), "a struct variant");
    assert!(!names.contains("position"), "a struct field");
    assert!(!names.contains("cfg_attr"));
  }

  #[test]
  fn the_producer_scan_is_identifier_bounded_and_skips_tests_and_comments() {
    let source = "app.apply(Action::PlayUris { uris: vec![] });\n\
      PlaybackAction::Play;\n\
      /// through the shared `Action::Pause` vocabulary\n\
      #[cfg(test)]\n\
      mod tests {\n  Action::Back\n}\n\
      #[cfg(test)]\n\
      const HIDDEN: Option<Action> = Some(\n  Action::Notify(String::new(), 0),\n);\n\
      #[cfg(test)]\n\
      #[allow(dead_code)]\n\
      fn probe() -> Action { Action::Play }\n\
      let seek = Action::Search(query);\n";
    let expected: BTreeSet<String> = ["PlayUris", "Search"]
      .into_iter()
      .map(str::to_string)
      .collect();
    assert_eq!(producers_in(source), expected);
  }
}
