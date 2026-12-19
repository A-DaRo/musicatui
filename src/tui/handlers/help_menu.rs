use super::common_key_events;
use super::filter_input::{self, FilterEdit};
use crate::{
  core::action::{Action, NavTarget},
  core::app::App,
  tui::event::Key,
};

#[derive(PartialEq)]
enum Direction {
  Up,
  Down,
}

pub(super) fn open(app: &mut App) {
  app.view.help_everything = false;
  clear_filter(app);
  app.apply(Action::Navigate(NavTarget::Help));
}

/// Ctrl+h: the help page of every command and key, grouped by view. Opens over the current
/// screen; the same page is the help menu's route, so closing it returns to where the user was.
pub(super) fn open_everything(app: &mut App) {
  clear_filter(app);
  app.view.help_scroll = 0;
  app.view.help_everything = true;
  app.apply(Action::Navigate(NavTarget::Help));
}

/// Closes the Ctrl+h page and returns to the screen it opened over.
fn close_everything(app: &mut App) {
  app.view.help_everything = false;
  clear_filter(app);
  app.pop_navigation_stack();
}

/// Lines the Ctrl+h page moves by for PgUp and PgDn.
const EVERYTHING_PAGE_LINES: usize = 10;

fn scroll_everything(app: &mut App, delta: isize) {
  let last = crate::tui::ui::help::keys_page_lines(app)
    .len()
    .saturating_sub(1);
  let next = app.view.help_scroll as isize + delta;
  app.view.help_scroll = next.clamp(0, last as isize) as usize;
}

/// Keys on the Ctrl+h page. Typing filters the rows; `q`, `j`, `k`, `g` and `G` act as keys only
/// while the filter is empty. Esc and Ctrl+h close the page.
fn everything_handler(key: Key, app: &mut App) {
  let unfiltered = app.view.help_filter.is_empty();
  match key {
    Key::Ctrl('h') | Key::Esc => close_everything(app),
    Key::Char('q') if unfiltered => close_everything(app),
    Key::Backspace => {
      app.view.help_filter.pop();
      app.view.help_scroll = 0;
    }
    Key::Down | Key::Ctrl('n') => scroll_everything(app, 1),
    Key::Up | Key::Ctrl('p') => scroll_everything(app, -1),
    Key::Char('j') if unfiltered => scroll_everything(app, 1),
    Key::Char('k') if unfiltered => scroll_everything(app, -1),
    Key::PageDown => scroll_everything(app, EVERYTHING_PAGE_LINES as isize),
    Key::PageUp => scroll_everything(app, -(EVERYTHING_PAGE_LINES as isize)),
    Key::Char('g') if unfiltered => app.view.help_scroll = 0,
    Key::Char('G') if unfiltered => {
      app.view.help_scroll = crate::tui::ui::help::keys_page_lines(app)
        .len()
        .saturating_sub(1);
    }
    Key::Char(c) => {
      app.view.help_filter.push(c);
      app.view.help_scroll = 0;
    }
    _ => {}
  };
}

pub(super) fn clear_filter(app: &mut App) {
  app.view.help_filter.clear();
  app.view.help_filter_editing = false;
  reset_page(app);
}

pub fn handler(key: Key, app: &mut App) {
  if app.view.help_everything {
    everything_handler(key, app);
    return;
  }
  if app.view.help_filter_editing {
    handle_filter_input(key, app);
    return;
  }

  match key {
    k if k == app.user_config.keys.search => begin_filter(app),
    Key::Esc if !app.view.help_filter.is_empty() => clear_filter(app),
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      move_page(Direction::Down, app);
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      move_page(Direction::Up, app);
    }
    k if k == app.user_config.keys.next_page => {
      move_page(Direction::Down, app);
    }
    k if k == app.user_config.keys.previous_page => {
      move_page(Direction::Up, app);
    }
    _ => {}
  };
}

fn begin_filter(app: &mut App) {
  app.view.help_filter.clear();
  app.view.help_filter_editing = true;
  reset_page(app);
}

fn handle_filter_input(key: Key, app: &mut App) {
  match filter_input::apply(key, &mut app.view.help_filter) {
    FilterEdit::Cancel => clear_filter(app),
    FilterEdit::Confirm => {
      if app.view.help_filter.split_whitespace().next().is_none() {
        clear_filter(app);
      } else {
        app.view.help_filter_editing = false;
        reset_page(app);
      }
    }
    FilterEdit::Changed => reset_page(app),
    FilterEdit::Ignored => {}
  }
}

fn reset_page(app: &mut App) {
  app.view.help_menu_page = 0;
  app.view.help_menu_offset = 0;
}

fn move_page(direction: Direction, app: &mut App) {
  if direction == Direction::Up {
    if app.view.help_menu_page > 0 {
      app.view.help_menu_page -= 1;
    }
  } else if direction == Direction::Down {
    app.view.help_menu_page = app.view.help_menu_page.saturating_add(1);
  }
  app.calculate_help_menu_offset();
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    core::app::{ActiveBlock, RouteId},
    core::source::Source,
    core::user_config::UserConfig,
    tui::{handlers::handle_app, keymap::help_rows, ui::ensure_help_menu_model},
  };
  use std::sync::mpsc::channel;
  use std::time::SystemTime;

  #[test]
  fn rebound_next_page_key_pages_the_help_menu() {
    let mut config = UserConfig::new();
    config.keys.next_page = Key::PageDown;
    let (tx, _rx) = channel();
    let mut app = App::new(tx, config, Some(SystemTime::now()));
    app.view.help_docs_size = 100;
    app.view.help_menu_max_lines = 10;

    handler(Key::PageDown, &mut app);
    assert_eq!(app.view.help_menu_page, 1);
    assert_eq!(app.view.help_menu_offset, 10);

    handler(Key::Ctrl('d'), &mut app);
    assert_eq!(app.view.help_menu_page, 1, "the literal Ctrl+d is gone");
  }

  #[test]
  fn test_help_menu_pagination() {
    let mut app = App::default();
    app.view.help_docs_size = 100;
    app.view.help_menu_max_lines = 10;

    // Test down navigation
    handler(Key::Down, &mut app);
    assert_eq!(app.view.help_menu_page, 1);
    assert_eq!(app.view.help_menu_offset, 10);

    handler(Key::Char('j'), &mut app);
    assert_eq!(app.view.help_menu_page, 2);
    assert_eq!(app.view.help_menu_offset, 20);

    handler(Key::Ctrl('d'), &mut app);
    assert_eq!(app.view.help_menu_page, 3);
    assert_eq!(app.view.help_menu_offset, 30);

    // Test up navigation
    handler(Key::Up, &mut app);
    assert_eq!(app.view.help_menu_page, 2);
    assert_eq!(app.view.help_menu_offset, 20);

    handler(Key::Char('k'), &mut app);
    assert_eq!(app.view.help_menu_page, 1);
    assert_eq!(app.view.help_menu_offset, 10);

    handler(Key::Ctrl('u'), &mut app);
    assert_eq!(app.view.help_menu_page, 0);
    assert_eq!(app.view.help_menu_offset, 0);
  }

  #[test]
  fn pagination_does_not_open_an_empty_last_page() {
    let mut app = App::default();
    app.view.help_docs_size = 20;
    app.view.help_menu_max_lines = 10;
    app.view.help_menu_page = 1;
    app.calculate_help_menu_offset();

    handler(Key::Down, &mut app);

    assert_eq!(app.view.help_menu_page, 1);
    assert_eq!(app.view.help_menu_offset, 10);
  }

  #[test]
  fn test_help_menu_navigation_stack() {
    let mut app = App::default();
    // Start at Home
    assert_eq!(app.get_current_route().id, RouteId::Home);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Empty);

    // Open help menu
    handle_app(Key::Char('?'), &mut app);
    assert_eq!(app.get_current_route().id, RouteId::HelpMenu);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::HelpMenu);

    // Close help menu with Esc (uses handle_escape via handle_app)
    handle_app(Key::Esc, &mut app);
    assert_eq!(app.get_current_route().id, RouteId::Home);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Empty);

    // Open help menu again
    handle_app(Key::Char('?'), &mut app);
    assert_eq!(app.get_current_route().id, RouteId::HelpMenu);

    // Close help menu with 'q' (simulating the back key handling in the runner)
    let back_key = app.user_config.keys.back;
    assert_eq!(back_key, Key::Char('q'));

    let pop_result = app.pop_navigation_stack();
    assert!(pop_result.is_some());
    assert_eq!(app.get_current_route().id, RouteId::Home);
  }

  #[test]
  fn search_key_starts_a_local_help_filter_and_captures_global_keys() {
    let mut app = App::default();
    app.active_source = Source::YouTube;
    handle_app(app.user_config.keys.help, &mut app);

    handle_app(app.user_config.keys.search, &mut app);
    handle_app(Key::Char('d'), &mut app);
    handle_app(Key::Char('q'), &mut app);

    assert_eq!(app.get_current_route().id, RouteId::HelpMenu);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::HelpMenu);
    assert!(app.view.help_filter_editing);
    assert_eq!(app.view.help_filter, "dq");
  }

  #[test]
  fn confirmed_filter_stays_applied_until_escape_clears_it() {
    let mut app = App::default();
    handle_app(app.user_config.keys.help, &mut app);
    let unfiltered_size = help_rows(&app).len() as u32;

    handle_app(app.user_config.keys.search, &mut app);
    for c in "volume".chars() {
      handle_app(Key::Char(c), &mut app);
    }

    // The frame that follows a keystroke rebuilds the help model, which
    // owns the row count the pager reads.
    ensure_help_menu_model(&mut app);
    assert!(app.view.help_filter_editing);
    assert!(app.view.help_docs_size > 0);
    assert!(app.view.help_docs_size < unfiltered_size);

    handle_app(Key::Enter, &mut app);
    assert!(!app.view.help_filter_editing);
    assert_eq!(app.view.help_filter, "volume");

    handle_app(Key::Esc, &mut app);
    ensure_help_menu_model(&mut app);
    assert_eq!(app.get_current_route().id, RouteId::HelpMenu);
    assert!(app.view.help_filter.is_empty());
    assert_eq!(app.view.help_docs_size, unfiltered_size);

    handle_app(Key::Esc, &mut app);
    assert_eq!(app.get_current_route().id, RouteId::Home);
  }

  #[test]
  fn help_filter_uses_the_configured_search_binding() {
    let mut app = App::default();
    app.user_config.keys.search = Key::Char('f');
    handle_app(app.user_config.keys.help, &mut app);

    handle_app(Key::Char('f'), &mut app);

    assert!(app.view.help_filter_editing);
    assert!(app.view.help_filter.is_empty());
  }
}
