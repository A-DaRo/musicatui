extern crate unicode_width;

use crate::core::app::{ActiveBlock, App, InputContext, RouteId};
use crate::tui::event::Key;
use std::convert::TryInto;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// Handle event when the search input block is active
pub fn handler(key: Key, app: &mut App) {
  // Typing on the picked list moves focus back to the address line, which takes the letter.
  if app.view.input_context == InputContext::ImportPlaylist
    && app.view.import_on_list
    && matches!(key, Key::Char(_))
  {
    app.view.import_on_list = false;
  }
  // Typing edits the address, so the reason for the last refused address goes away.
  if app.view.input_context == InputContext::ImportPlaylist
    && matches!(key, Key::Char(_) | Key::Backspace)
  {
    app.clear_import_error();
  }
  match key {
    Key::Ctrl('k') => {
      app
        .view
        .input
        .drain(app.view.input_idx..app.view.input.len());
    }
    Key::Ctrl('u') => {
      app.view.input.drain(..app.view.input_idx);
      app.view.input_idx = 0;
      app.view.input_cursor_position = 0;
    }
    Key::Ctrl('l') => {
      app.view.input = vec![];
      app.view.input_idx = 0;
      app.view.input_cursor_position = 0;
    }
    Key::Ctrl('w') => {
      if app.view.input_cursor_position == 0 {
        return;
      }
      let word_end = match app.view.input[..app.view.input_idx]
        .iter()
        .rposition(|&x| x != ' ')
      {
        Some(index) => index + 1,
        None => 0,
      };
      let word_start = match app.view.input[..word_end].iter().rposition(|&x| x == ' ') {
        Some(index) => index + 1,
        None => 0,
      };
      let deleted: String = app.view.input[word_start..app.view.input_idx]
        .iter()
        .collect();
      let deleted_len: u16 = UnicodeWidthStr::width(deleted.as_str()).try_into().unwrap();
      app.view.input.drain(word_start..app.view.input_idx);
      app.view.input_idx = word_start;
      app.view.input_cursor_position -= deleted_len;
    }
    Key::End | Key::Ctrl('e') => {
      app.view.input_idx = app.view.input.len();
      let input_string: String = app.view.input.iter().collect();
      app.view.input_cursor_position = UnicodeWidthStr::width(input_string.as_str())
        .try_into()
        .unwrap();
    }
    Key::Home | Key::Ctrl('a') => {
      app.view.input_idx = 0;
      app.view.input_cursor_position = 0;
    }
    Key::Left | Key::Ctrl('b') if !app.view.input.is_empty() && app.view.input_idx > 0 => {
      let last_c = app.view.input[app.view.input_idx - 1];
      app.view.input_idx -= 1;
      app.view.input_cursor_position -= compute_character_width(last_c);
    }
    Key::Right | Key::Ctrl('f') if app.view.input_idx < app.view.input.len() => {
      let next_c = app.view.input[app.view.input_idx];
      app.view.input_idx += 1;
      app.view.input_cursor_position += compute_character_width(next_c);
    }
    Key::Esc => match app.view.input_context {
      // Leaving the query banner keeps the Search view: focus moves to the results.
      InputContext::GlobalSearch => leave_search_banner(app),
      InputContext::NewPlaylistName
      | InputContext::RenamePlaylist
      | InputContext::ImportPlaylist => close_playlist_prompt(app),
      InputContext::SaveQueueName => app.close_save_play_queue_prompt(),
    },
    Key::Enter => {
      let input_str: String = app.view.input.iter().collect();

      process_input(app, input_str);
    }
    Key::Tab if app.view.input_context == InputContext::ImportPlaylist => {
      app.toggle_import_focus();
    }
    // Down from the address line enters the picked list; Up at its top returns to the address line.
    Key::Down if app.view.input_context == InputContext::ImportPlaylist => {
      if app.view.import_on_list {
        app.move_import_cursor(true);
      } else if !app.import_picker().rows.is_empty() {
        app.toggle_import_focus();
      }
    }
    Key::Up
      if app.view.input_context == InputContext::ImportPlaylist && app.view.import_on_list =>
    {
      if app.view.import_cursor == 0 {
        app.toggle_import_focus();
      } else {
        app.move_import_cursor(false);
      }
    }
    Key::Down if app.view.input_context == InputContext::GlobalSearch => leave_search_banner(app),
    Key::Char(c) => {
      app.view.input.insert(app.view.input_idx, c);
      app.view.input_idx += 1;
      app.view.input_cursor_position += compute_character_width(c);
    }
    Key::Backspace | Key::Ctrl('h') if !app.view.input.is_empty() && app.view.input_idx > 0 => {
      let last_c = app.view.input.remove(app.view.input_idx - 1);
      app.view.input_idx -= 1;
      app.view.input_cursor_position -= compute_character_width(last_c);
    }
    Key::Delete | Key::Ctrl('d')
      if !app.view.input.is_empty() && app.view.input_idx < app.view.input.len() =>
    {
      app.view.input.remove(app.view.input_idx);
    }
    _ => {}
  }
}

/// Esc or Down in the search banner: focus moves to the results; the view stays Search.
fn leave_search_banner(app: &mut App) {
  app.set_current_route_state(
    Some(ActiveBlock::SearchResultBlock),
    Some(ActiveBlock::SearchResultBlock),
  );
}

/// Closes a playlist name prompt, dropping its text. Focus returns to the screen the prompt was
/// opened on: the Playlists view, or the startup screen otherwise.
fn close_playlist_prompt(app: &mut App) {
  let back = if app.get_current_route().id == RouteId::Playlists {
    ActiveBlock::Playlists
  } else {
    ActiveBlock::Home
  };
  app.view.input_context = InputContext::GlobalSearch;
  app.view.playlist_rename_target = None;
  app.view.import_on_list = false;
  app.set_current_route_state(Some(back), Some(back));
}

/// Enter in the import prompt: closes it, then imports the picked playlist when the list has
/// focus, else the address typed.
fn process_import_playlist(app: &mut App, input: String) {
  let from_list = app.view.import_on_list;
  if app.submit_import(&input, from_list) {
    close_playlist_prompt(app);
  }
}

/// Enter in the name prompt: creates the playlist and selects it in the Playlists pane.
fn process_new_playlist(app: &mut App, input: String) {
  close_playlist_prompt(app);
  if let Some(index) = app.create_home_playlist(&input) {
    app.view.home_card = crate::tui::ui::home::PLAYLISTS_PANE;
    app.view.home_cursor[crate::tui::ui::home::PLAYLISTS_PANE] = index;
  }
}

/// Enter in the rename prompt: renames the playlist the prompt was opened on.
fn process_rename_playlist(app: &mut App, input: String) {
  let target = app.view.playlist_rename_target.clone();
  close_playlist_prompt(app);
  if let Some(old) = target {
    app.rename_home_playlist(&old, &input);
  }
}

fn process_input(app: &mut App, input: String) {
  if app.view.input_context == InputContext::ImportPlaylist {
    process_import_playlist(app, input);
    return;
  }
  if app.view.input_context == InputContext::NewPlaylistName {
    process_new_playlist(app, input);
    return;
  }
  if app.view.input_context == InputContext::RenamePlaylist {
    process_rename_playlist(app, input);
    return;
  }
  if app.view.input_context == InputContext::SaveQueueName {
    app.close_save_play_queue_prompt();
    app.begin_save_play_queue_suggestions(&input);
    return;
  }

  // Don't do anything if there is no input
  if input.is_empty() {
    return;
  }

  // On searching for a track, clear the playlist selection
  app.view.selected_playlist_index = Some(0);

  // A source with its own catalog searches that catalog. The music sources
  // search together, one box each, when the YouTube sources are built in.
  #[cfg(feature = "youtube")]
  {
    app.start_multi_source_search(input);
  }
  #[cfg(not(feature = "youtube"))]
  app.apply(crate::core::action::Action::SearchActiveSource(input));
  app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);
  // push_navigation_stack is a no-op when the Search route is already on top, which
  // otherwise leaves focus trapped in the input box. Force focus onto the results so
  // submitting a search always escapes the search box (#191).
  app.set_current_route_state(
    Some(ActiveBlock::SearchResultBlock),
    Some(ActiveBlock::SearchResultBlock),
  );
}

fn compute_character_width(character: char) -> u16 {
  UnicodeWidthChar::width(character)
    .unwrap()
    .try_into()
    .unwrap()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn str_to_vec_char(s: &str) -> Vec<char> {
    String::from(s).chars().collect()
  }

  #[test]
  fn test_compute_character_width_with_multiple_characters() {
    assert_eq!(1, compute_character_width('a'));
    assert_eq!(1, compute_character_width('ß'));
    assert_eq!(1, compute_character_width('ç'));
  }

  #[test]
  fn test_input_handler_clear_input_on_ctrl_l() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('l'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char(""));
  }

  #[test]
  fn test_input_handler_ctrl_u() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('u'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My text"));

    app.view.input_cursor_position = 3;
    app.view.input_idx = 3;
    handler(Key::Ctrl('u'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("text"));
  }

  #[test]
  fn test_input_handler_ctrl_k() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('k'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(""));

    app.view.input = str_to_vec_char("My text");
    app.view.input_cursor_position = 2;
    app.view.input_idx = 2;
    handler(Key::Ctrl('k'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My"));

    handler(Key::Ctrl('k'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My"));
  }

  #[test]
  fn test_input_handler_ctrl_w() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");

    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My text"));

    app.view.input_cursor_position = 3;
    app.view.input_idx = 3;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("text"));
    assert_eq!(app.view.input_cursor_position, 0);
    assert_eq!(app.view.input_idx, 0);

    app.view.input = str_to_vec_char("    ");
    app.view.input_cursor_position = 3;
    app.view.input_idx = 3;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(" "));
    assert_eq!(app.view.input_cursor_position, 0);
    assert_eq!(app.view.input_idx, 0);
    app.view.input_cursor_position = 1;
    app.view.input_idx = 1;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(""));
    assert_eq!(app.view.input_cursor_position, 0);
    assert_eq!(app.view.input_idx, 0);

    app.view.input = str_to_vec_char("Hello there  ");
    app.view.input_cursor_position = 13;
    app.view.input_idx = 13;
    handler(Key::Ctrl('w'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("Hello "));
    assert_eq!(app.view.input_cursor_position, 6);
    assert_eq!(app.view.input_idx, 6);
  }

  #[test]
  fn esc_and_down_leave_the_search_banner_for_the_results() {
    for key in [Key::Esc, Key::Down] {
      let mut app = App::default();
      app.switch_view(crate::core::app::View::Search);
      assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
      handler(key, &mut app);
      let route = app.get_current_route();
      assert_eq!(route.id, crate::core::app::RouteId::Search);
      assert_eq!(route.active_block, ActiveBlock::SearchResultBlock);
    }
  }

  #[test]
  fn digits_and_q_are_typed_in_the_search_banner() {
    let mut app = App::default();
    app.switch_view(crate::core::app::View::Search);
    for c in ['1', 'q', '5'] {
      handler(Key::Char(c), &mut app);
    }
    assert_eq!(app.view.input.iter().collect::<String>(), "1q5");
  }

  #[test]
  fn test_input_handler_on_enter_text() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My tex");
    app.view.input_cursor_position = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();

    handler(Key::Char('t'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char("My text"));
  }

  #[test]
  fn test_input_handler_backspace() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");
    app.view.input_cursor_position = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();

    handler(Key::Backspace, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My tex"));

    // Test that backspace deletes from the cursor position
    app.view.input_idx = 2;
    app.view.input_cursor_position = 2;

    handler(Key::Backspace, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("M tex"));

    app.view.input_idx = 1;
    app.view.input_cursor_position = 1;

    handler(Key::Ctrl('h'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char(" tex"));
  }

  #[test]
  fn test_input_handler_delete() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");
    app.view.input_idx = 3;
    app.view.input_cursor_position = 3;

    handler(Key::Delete, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("My ext"));

    app.view.input = str_to_vec_char("ラスト");
    app.view.input_idx = 1;
    app.view.input_cursor_position = 1;

    handler(Key::Delete, &mut app);
    assert_eq!(app.view.input, str_to_vec_char("ラト"));

    app.view.input = str_to_vec_char("Rust");
    app.view.input_idx = 2;
    app.view.input_cursor_position = 2;

    handler(Key::Ctrl('d'), &mut app);
    assert_eq!(app.view.input, str_to_vec_char("Rut"));
  }

  #[test]
  fn test_input_handler_left_event() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("My text");
    let input_len = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();
    app.view.input_cursor_position = input_len;

    handler(Key::Left, &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 1);
    handler(Key::Left, &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 2);
    handler(Key::Left, &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 3);
    handler(Key::Ctrl('b'), &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 4);
    handler(Key::Ctrl('b'), &mut app);
    assert_eq!(app.view.input_cursor_position, input_len - 5);

    // Pretend to smash the left event to test the we have no out-of-bounds crash
    for _ in 0..20 {
      handler(Key::Left, &mut app);
    }

    assert_eq!(app.view.input_cursor_position, 0);
  }

  #[test]
  fn test_input_handler_on_enter_text_non_english_char() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("ыа");
    app.view.input_cursor_position = app.view.input.len().try_into().unwrap();
    app.view.input_idx = app.view.input.len();

    handler(Key::Char('ы'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char("ыаы"));
  }

  #[test]
  fn test_input_handler_on_enter_text_wide_char() {
    let mut app = App::default();

    app.view.input = str_to_vec_char("你");
    app.view.input_cursor_position = 2; // 你 is 2 char wide
    app.view.input_idx = 1; // 1 char

    handler(Key::Char('好'), &mut app);

    assert_eq!(app.view.input, str_to_vec_char("你好"));
    assert_eq!(app.view.input_idx, 2);
    assert_eq!(app.view.input_cursor_position, 4);
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn search_enter_on_search_route_moves_focus_to_results() {
    #[cfg_attr(feature = "youtube", allow(unused_variables))]
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, crate::core::user_config::UserConfig::new());

    // Already on the Search route with focus in the input box. This is the case
    // that previously left focus trapped in the search box on submit (#191).
    app.push_navigation_stack(RouteId::Search, ActiveBlock::Input);
    app.view.input = str_to_vec_char("daft punk");
    app.view.input_idx = app.view.input.len();
    app.view.input_cursor_position = app.view.input.len() as u16;
    // A YouTube search runs from the YouTube scope.
    #[cfg(feature = "youtube")]
    app.set_active_source(crate::core::source::Source::YouTube);

    handler(Key::Enter, &mut app);

    #[cfg(feature = "youtube")]
    assert_eq!(
      app.multi_search().map(|search| search.query()),
      Some("daft punk")
    );
    #[cfg(not(feature = "youtube"))]
    match rx.recv().unwrap() {
      IoEvent::GetSearchResults(query, _, _) => assert_eq!(query, "daft punk"),
      _ => panic!("unexpected event"),
    }

    let route = app.get_current_route();
    assert_eq!(route.active_block, ActiveBlock::SearchResultBlock);
    assert_eq!(route.hovered_block, ActiveBlock::SearchResultBlock);
  }
}
