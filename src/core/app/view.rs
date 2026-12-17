use super::*;
/// Presentation state of the terminal frontend, grouped on [`App::view`].
///
/// Everything in here is a cursor, a scroll offset, an edit buffer, a focus
/// marker, a popup flag or the terminal geometry: state that tells a frontend
/// *where the user is looking*, not what the player or the library holds. It
/// lives on `App` today so the existing handlers and draw functions keep one
/// argument, but nothing outside the TUI should depend on it. Producers that
/// replace a list (the network layer, a source dispatcher, a script effect)
/// still reset or clamp a few of these cursors directly; the
/// `view_writes_outside_tui` ratchet in `src/gates.rs` counts those writes and
/// exists to burn them down to zero. The table cursors (`track_table_index`, the
/// `search_*` fields, `recently_played_index`, `library_selected`) are reset
/// through `App` methods such as `set_track_table` and `set_search_results`,
/// so a producer never writes them.
///
/// Add a field here only when it is presentation state. A pending operation or
/// a value another frontend would also need belongs on `App` itself.
#[derive(Default)]
pub struct ViewState {
  /// Terminal geometry as of the last frame. The small/large search limits
  /// derive from it.
  pub size: Viewport,
  /// The pane that gets the keys; `Pane::Main` is the normal layout.
  pub focused_pane: Pane,
  /// Whether the user asked for the now playing panel beside the main content.
  /// The layout still leaves it out on the search screen and when it would not fit.
  pub now_playing_panel: bool,
  /// The visualizer screen shows MilkDrop instead of the visualizer style.
  #[cfg(feature = "milkdrop")]
  pub milkdrop: bool,
  /// The pre-order index of the split border the mouse drags, from Down until Up.
  pub dragged_pane_split: Option<usize>,
  /// What the terminal can report about key presses, probed at startup and
  /// consulted when the rebind flow validates a capture.
  pub terminal_input_caps: TerminalInputCapabilities,

  // Inputs:
  // input is the string for input;
  // input_idx is the index of the cursor in terms of character;
  // input_cursor_position is the sum of the width of characters preceding the cursor.
  // Reason for this complication is due to non-ASCII characters, they may
  // take more than 1 bytes to store and more than 1 character width to display.
  pub input: Vec<char>,
  pub input_idx: usize,
  pub input_cursor_position: u16,
  pub input_context: InputContext,
  /// Horizontal scroll offset for the input box, computed during rendering.
  pub input_scroll_offset: Cell<u16>,

  // Sidebar, library and table cursors
  /// The startup screen card with focus: 0 Now playing, 1 Autoplay Mixes, 2 Top playlists,
  /// 3 Recently played.
  pub home_card: usize,
  /// Each startup card's cursor. The Top playlists cursor is the playlist's index in the file
  /// (the Playlists view shares it); the other cards count their own rows.
  pub home_cursor: [usize; 4],
  /// The Playlist Detail screen's row under the highlight.
  pub detail_cursor: usize,
  /// The playlist a rename prompt is renaming (the name prompt's target).
  pub playlist_rename_target: Option<String>,
  /// Whether the import prompt's focus is on the picked list (true) or the address line.
  pub import_on_list: bool,
  /// The highlighted row of the import picker.
  pub import_cursor: usize,
  /// The entry a removal confirmation would remove from the open Playlist Detail.
  pub playlist_entry_removal: Option<usize>,
  /// The play queue screen's row under the highlight: user rows first, then the algo buffer.
  pub play_queue_cursor: usize,
  pub selected_playlist_index: Option<usize>,
  pub active_playlist_index: Option<usize>,
  pub saved_album_tracks_index: usize,
  pub album_list_index: usize,
  pub artists_list_index: usize,
  pub shows_list_index: usize,
  pub episode_list_index: usize,
  pub queue_selected_index: usize,
  /// Cursor in the Local Files folder list.
  pub local_playlists_index: usize,
  /// Hold the last sidebar block the user was on.
  /// Defaults to [`SidebarBlock::Library`]
  pub last_sidebar_block: SidebarBlock,
  /// Block and focus state saved when the playbar takes focus.
  pub last_playbar_origin: Option<PlaybarOrigin>,

  // Table cursors. A producer that replaces a list resets or clamps these
  // through an `App` method (`set_track_table`, `set_search_results`, ...),
  // never directly.
  /// The row under the cursor in the shared track table.
  pub track_table_index: usize,
  /// First row the track table shows. Persisted across frames so the cursor
  /// can move inside the visible window without dragging the view; updated
  /// during draw, hence `Cell`.
  pub track_table_scroll_offset: Cell<usize>,
  /// The sidebar row the cursor is on, by identity.
  pub library_selected: LibraryTarget,
  /// The row under the cursor in the Recently Played table.
  pub recently_played_index: usize,
  // The search screen: one cursor per result block, plus its focus.
  pub search_selected_album_index: Option<usize>,
  pub search_selected_artists_index: Option<usize>,
  pub search_selected_playlists_index: Option<usize>,
  pub search_selected_tracks_index: Option<usize>,
  pub search_selected_shows_index: Option<usize>,
  pub search_hovered_block: SearchResultBlock,
  pub search_selected_block: SearchResultBlock,
  /// The combined search: the box that has focus (its index in `SearchSite::ALL`)...
  pub multi_search_focus: usize,
  /// ...and each box's cursor, the track under the highlight.
  pub multi_search_cursor: [Option<usize>; 3],
  /// The track under the cursor of the Album/set detail.
  pub collection_cursor: Option<usize>,

  // The `d` device/source picker
  pub selected_device_index: Option<usize>,
  /// Cursor within the Source panel of the `d` picker (index into [`Source::picker_sources`]).
  pub source_list_index: usize,
  /// Which panel of the `d` picker currently has focus.
  pub source_device_focus: SourceFocus,

  // Help menu
  pub help_docs_size: u32,
  pub help_menu_page: u32,
  pub help_menu_max_lines: u32,
  pub help_menu_offset: u32,
  /// Text filter applied to the rows in the Help menu.
  pub help_filter: String,
  /// Whether typed keys are currently editing [`Self::help_filter`].
  pub help_filter_editing: bool,
  /// Whether the help page is the Ctrl+h page of every command, not the per-view `?` menu.
  pub help_everything: bool,
  /// The first line the Ctrl+h page shows.
  pub help_scroll: usize,
  /// Formatted Help rows for the current width/keys/filter; `None` until the
  /// Help menu is first prepared for rendering.
  pub help_menu_model: Option<HelpMenuModel>,

  // Modal dialogs
  /// Which modal dialog is open, if any.
  pub dialog: Option<String>,
  /// The yes/no cursor of the open dialog.
  pub confirm: bool,

  /// Scroll/browse state for the lyrics view.
  pub lyrics_view: LyricsViewState,

  // Settings screen state
  pub settings_category: SettingsCategory,
  pub settings_selected_index: usize,
  pub settings_edit_mode: bool,
  pub settings_edit_buffer: String,
  /// Fuzzy filter over the current category's rows. Survives a tab switch, so
  /// one query can be walked across categories.
  pub settings_filter: String,
  /// Whether typed keys are currently editing [`Self::settings_filter`].
  pub settings_filter_editing: bool,
  pub settings_unsaved_prompt_visible: bool,
  /// Yes/no cursor of the unsaved-changes prompt. Set to `true` whenever the
  /// prompt opens; only read while the prompt is visible.
  pub settings_unsaved_prompt_save_selected: bool,

  // Discover and Stats screens
  /// Selected index in the Discover view
  pub discover_selected_index: usize,
  /// Selected index in the Stats screen's Top Tracks list
  pub stats_selected_track: usize,

  // Playlist sync screen and its picker
  /// Cursor in the link list.
  pub playlist_sync_selected_link: usize,
  /// Cursor in the mirror picker dialog.
  pub playlist_sync_picker_index: usize,

  // Sort menu state
  /// Whether the sort menu popup is visible
  pub sort_menu_visible: bool,
  /// Currently selected sort option in the menu
  pub sort_menu_selected: usize,
  /// Current sort context (what we're sorting)
  pub sort_context: Option<SortContext>,

  // Animation
  /// Animation frame counter for the "Liked" heart flash effect (0-10)
  pub liked_song_animation_frame: Option<u8>,
  /// Global animation tick counter, incremented every tick.
  pub animation_tick: u64,

  // Listening party inputs
  /// Input buffer for the party join code
  pub party_input: Vec<char>,
  /// Cursor position in party code input
  pub party_input_idx: usize,
  /// Input buffer for the required party guest name
  pub party_join_name: Vec<char>,

  // Add-to-playlist picker dialog
  /// Selected playlist index in the add-to-playlist picker dialog
  pub playlist_picker_selected_index: usize,
  /// Folder ID the add-to-playlist picker dialog is viewing (0 = root)
  pub playlist_picker_folder_id: usize,
  /// Search query narrowing the add-to-playlist picker to matching playlists
  pub playlist_picker_filter: String,
  /// Whether typed keys are currently editing [`Self::playlist_picker_filter`]
  pub playlist_picker_filter_editing: bool,

  // Friends screen state
  /// Cursor position in the friends list
  pub friend_selected_index: usize,
  /// Active filter (All / Online)
  pub friend_filter: FriendFilter,
  /// Inline search / filter input on the Friends screen
  pub friend_search_input: Vec<char>,
  /// Whether the "Add Friend" overlay dialog is open
  pub friend_add_dialog_visible: bool,
  /// Which tab is active inside the add-friend dialog
  pub friend_add_mode: FriendAddMode,
  /// Input buffer for the "add by friend code" text field
  pub friend_add_input: Vec<char>,
  /// Input buffer for the "search by username" text field in the add dialog
  pub friend_user_search_input: Vec<char>,
  /// Selected row in the user-search results list
  pub friend_user_search_selected: usize,

  // Create Playlist form state
  pub create_playlist_name: Vec<char>,
  pub create_playlist_name_idx: usize,
  pub create_playlist_name_cursor: u16,
  pub create_playlist_stage: CreatePlaylistStage,
  pub create_playlist_search_input: Vec<char>,
  pub create_playlist_search_idx: usize,
  pub create_playlist_search_cursor: u16,
  pub create_playlist_selected_result: usize,
  pub create_playlist_focus: CreatePlaylistFocus,

  // Plugin surfaces
  /// Vertical scroll for the focused plugin screen.
  pub plugin_screen_scroll: u16,
  /// Scroll offset for the plugin popup.
  pub plugin_popup_scroll: u16,

  pub search_tracks_scroll_offset: Cell<usize>,
  pub search_artists_scroll_offset: Cell<usize>,
  pub search_albums_scroll_offset: Cell<usize>,
  pub search_playlists_scroll_offset: Cell<usize>,
  pub search_shows_scroll_offset: Cell<usize>,
  pub library_scroll_offset: Cell<usize>,
  pub playlist_scroll_offset: Cell<usize>,
  pub local_files_scroll_offset: Cell<usize>,
  pub artist_top_tracks_scroll_offset: Cell<usize>,
  pub artist_albums_scroll_offset: Cell<usize>,
  pub artist_related_artists_scroll_offset: Cell<usize>,
  pub playlist_sync_scroll_offset: Cell<usize>,
  pub settings_scroll_offset: Cell<usize>,
  /// The areas the last frame drew for the mouse, each with what a click on it acts on. Written
  /// by the draw functions and read by the mouse handler; cleared at the start of every frame.
  pub click_regions: RefCell<Vec<(ClickArea, ClickTarget)>>,
  /// The last left click on a row, for telling a double click apart.
  pub last_click: Option<ClickMark>,
}

/// A rectangle the frontend drew, in terminal cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickArea {
  pub x: u16,
  pub y: u16,
  pub width: u16,
  pub height: u16,
}

impl ClickArea {
  /// Whether the cell at `column`, `row` lies inside the area.
  pub fn contains(self, column: u16, row: u16) -> bool {
    column >= self.x
      && column < self.x.saturating_add(self.width)
      && row >= self.y
      && row < self.y.saturating_add(self.height)
  }
}

/// What a click, or a wheel notch, on a drawn area acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickTarget {
  /// The query line of the Search view: a click focuses the query input.
  SearchBanner,
  /// A Home card's box: a click focuses the card.
  HomeCard(usize),
  /// One row of a Home card's list. `row` is the card's own cursor value (a playlist's file
  /// index on the Top playlists card, a mix row, a recent listen's index).
  HomeRow { card: usize, row: usize },
  /// One source box of the combined search, focused by a click on its frame.
  SearchBox(usize),
  /// One row of a source box in the combined search: the box's index and the row's index in
  /// the box's own order (tracks first, then albums and playlists).
  SearchRow { site: usize, row: usize },
  /// One row of the play queue screen, in its cursor order (user queue, then the continuation).
  QueueRow(usize),
  /// One playlist of the Playlists view, by its index in the playlist list.
  PlaylistRow(usize),
  /// One track of a playlist's detail screen.
  DetailRow(usize),
  /// One track of an Album/set detail screen.
  CollectionRow(usize),
  /// The Player view's progress bar: a click seeks to the fraction of the track it lands on.
  PlayerProgress,
}

/// A left click on a row: when it happened and which row it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickMark {
  pub at: std::time::Instant,
  pub row: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybarOrigin {
  pub route: RouteId,
  pub block: ActiveBlock,
  pub was_focused: bool,
}
