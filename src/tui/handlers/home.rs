use super::common_key_events;
use crate::core::app::{home_mix_rows, ActiveBlock, App, InputContext, RouteId};
use crate::tui::event::Key;
use crate::tui::ui::home::{MIXES_PANE, PLAYLISTS_PANE};

/// The keys the startup screen takes before the global bindings: they are local to the screen
/// and would otherwise be claimed by a global binding (`v` opens audio analysis, for example).
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char('h' | 'l' | 's' | 'e' | 'N' | 'v' | 'i' | 'P') | Key::Tab | Key::Enter
  )
}

/// How many rows a pane has.
fn pane_len(app: &App, pane: usize) -> usize {
  match pane {
    PLAYLISTS_PANE => app.cross_playlists().len(),
    _ => home_mix_rows(app.home_mixes()).len(),
  }
}

/// Enter or `s` on the focused row.
fn activate(app: &mut App, shuffle: bool) {
  let pane = app.view.home_pane;
  let cursor = app.view.home_cursor[pane];
  match pane {
    PLAYLISTS_PANE => {
      if cursor < app.cross_playlists().len() {
        app.play_home_playlist(cursor, shuffle);
      }
    }
    _ => {
      let rows = home_mix_rows(app.home_mixes());
      if let Some(row) = rows.get(cursor).filter(|row| row.is_playable()).cloned() {
        app.start_home_mix(&row, shuffle);
      }
    }
  }
}

/// `N`: the name prompt, typed into the input box, which closes back to the screen on Enter
/// or Esc.
fn open_new_playlist_prompt(app: &mut App) {
  app.view.input.clear();
  app.view.input_idx = 0;
  app.view.input_cursor_position = 0;
  app.view.input_context = InputContext::NewPlaylistName;
  app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
}

pub fn handler(key: Key, app: &mut App) {
  let pane = app.view.home_pane;
  match key {
    Key::Char('h') => app.view.home_pane = PLAYLISTS_PANE,
    Key::Char('l') => app.view.home_pane = MIXES_PANE,
    Key::Tab => app.view.home_pane = (pane + 1) % 2,
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      let len = pane_len(app, pane);
      if len > 0 {
        let cursor = app.view.home_cursor[pane];
        app.view.home_cursor[pane] = (cursor + 1).min(len - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.home_cursor[pane] = app.view.home_cursor[pane].saturating_sub(1);
    }
    Key::Enter => activate(app, false),
    Key::Char('s') => activate(app, true),
    Key::Char('e') => {
      app.cycle_home_engine();
    }
    Key::Char('N') => open_new_playlist_prompt(app),
    Key::Char('v') => app.set_status_message("Preview: coming soon", 4),
    Key::Char('P') => app.open_save_overlay_for_now_playing(),
    Key::Char('i') if app.open_home_playlist_detail() => {
      app.push_navigation_stack(RouteId::PlaylistDetail, ActiveBlock::PlaylistDetail);
    }
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn tab_and_h_l_move_between_the_panes() {
    let mut app = App::default();
    handler(Key::Char('l'), &mut app);
    assert_eq!(app.view.home_pane, MIXES_PANE);
    handler(Key::Char('h'), &mut app);
    assert_eq!(app.view.home_pane, PLAYLISTS_PANE);
    handler(Key::Tab, &mut app);
    assert_eq!(app.view.home_pane, MIXES_PANE);
  }

  #[test]
  fn the_cursor_stops_at_the_last_mix_row() {
    let mut app = App::default();
    app.view.home_pane = MIXES_PANE;
    for _ in 0..20 {
      handler(Key::Char('j'), &mut app);
    }
    let rows = home_mix_rows(app.home_mixes()).len();
    assert_eq!(app.view.home_cursor[MIXES_PANE], rows - 1);
  }

  #[test]
  fn n_opens_the_name_prompt_in_the_input_box() {
    let mut app = App::default();
    handler(Key::Char('N'), &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Input);
    assert_eq!(app.view.input_context, InputContext::NewPlaylistName);
  }

  #[test]
  fn v_shows_the_preview_placeholder() {
    let mut app = App::default();
    handler(Key::Char('v'), &mut app);
    assert_eq!(app.status_message(), Some("Preview: coming soon"));
  }
}
