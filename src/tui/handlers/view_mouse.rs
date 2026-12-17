//! Mouse use of the five views (Home, Search, Queue, Player, Playlists) and the screens they open
//! (the Playlist detail and the Album/set detail). The areas come from what the last frame drew
//! (`tui::ui::click_regions`). A left click selects the row under the pointer, and a second click
//! on the same row within the double-click window does what Enter does there. The wheel moves
//! the list under the pointer by one row, and a click on the Player's progress bar seeks.

use super::{handle_block_events, open_global_search};
use crate::core::app::{ActiveBlock, App, ClickArea, ClickMark, ClickTarget, TOP_PLAYLISTS_CARD};
use crate::tui::event::Key;
use crate::tui::ui::click_regions;
use crate::tui::ui::player_view::player_facts;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use std::time::{Duration, Instant};

/// How long after a left click on a row a second click on that row still counts as a double click.
pub const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(400);

/// Whether a left click on `row` at `now` completes a double click: the previous click was on the
/// same row, and no more than the double-click window before.
pub fn is_double_click(previous: Option<ClickMark>, now: Instant, row: u16) -> bool {
  previous.is_some_and(|mark| {
    mark.row == row && now.saturating_duration_since(mark.at) <= DOUBLE_CLICK_WINDOW
  })
}

/// The track position a click at `column` on a progress bar of `area` seeks to: the first cell is
/// the start of the track and the last cell its end. `None` when the bar or the track has no
/// length.
pub fn seek_position_ms(area: ClickArea, column: u16, duration_ms: u64) -> Option<u32> {
  if area.width == 0 || duration_ms == 0 {
    return None;
  }
  let span = u64::from(area.width.saturating_sub(1).max(1));
  let offset = u64::from(column.saturating_sub(area.x).min(area.width - 1));
  let ms = (duration_ms.saturating_mul(offset) / span).min(duration_ms);
  Some(u32::try_from(ms).unwrap_or(u32::MAX))
}

/// Handles a mouse event that landed on a region of the last frame. Returns false when the event
/// is not for a region here, so the caller goes on to the other mouse handling.
pub(super) fn handle(mouse: MouseEvent, app: &mut App) -> bool {
  let Some((area, target)) = click_regions::target_at(app, mouse.column, mouse.row) else {
    return false;
  };
  // A text input or a prompt has the keys: only the query banner takes a click then.
  let typing = app.get_current_route().active_block == ActiveBlock::Input;
  match mouse.kind {
    MouseEventKind::Down(MouseButton::Left) => {
      let now = Instant::now();
      let double = is_double_click(app.view.last_click, now, mouse.row);
      app.view.last_click = (!double).then_some(ClickMark {
        at: now,
        row: mouse.row,
      });
      if typing && target != ClickTarget::SearchBanner {
        return true;
      }
      click(app, area, target, mouse.column, double);
      true
    }
    MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
      if typing
        || matches!(
          target,
          ClickTarget::SearchBanner | ClickTarget::PlayerProgress
        )
      {
        return true;
      }
      let key = if matches!(mouse.kind, MouseEventKind::ScrollDown) {
        Key::Down
      } else {
        Key::Up
      };
      focus(app, target);
      handle_block_events(key, app);
      true
    }
    _ => false,
  }
}

fn click(app: &mut App, area: ClickArea, target: ClickTarget, column: u16, double: bool) {
  match target {
    ClickTarget::PlayerProgress => {
      let duration = player_facts(app).track.map(|track| track.duration_ms);
      if let Some(ms) = duration.and_then(|ms| seek_position_ms(area, column, ms)) {
        app.seek_to(ms);
      }
      return;
    }
    ClickTarget::SearchBanner => {
      open_global_search(app);
      return;
    }
    _ => {}
  }
  focus(app, target);
  select(app, target);
  if double && is_row(target) {
    handle_block_events(Key::Enter, app);
  }
}

fn is_row(target: ClickTarget) -> bool {
  matches!(
    target,
    ClickTarget::HomeRow { .. }
      | ClickTarget::SearchRow { .. }
      | ClickTarget::QueueRow(_)
      | ClickTarget::PlaylistRow(_)
      | ClickTarget::DetailRow(_)
      | ClickTarget::CollectionRow(_)
  )
}

/// Moves the focus to the box or screen the target is in, without moving any cursor.
fn focus(app: &mut App, target: ClickTarget) {
  match target {
    ClickTarget::SearchBanner | ClickTarget::PlayerProgress => {}
    ClickTarget::HomeCard(card) | ClickTarget::HomeRow { card, .. } => {
      app.view.home_card = card;
      app.set_current_route_state(Some(ActiveBlock::Home), Some(ActiveBlock::Home));
    }
    ClickTarget::SearchBox(site) | ClickTarget::SearchRow { site, .. } => {
      app.view.multi_search_focus = site;
      app.set_current_route_state(
        Some(ActiveBlock::SearchResultBlock),
        Some(ActiveBlock::SearchResultBlock),
      );
    }
    ClickTarget::QueueRow(_) => {
      app.set_current_route_state(Some(ActiveBlock::PlayQueue), Some(ActiveBlock::PlayQueue));
    }
    ClickTarget::PlaylistRow(_) => {
      app.set_current_route_state(Some(ActiveBlock::Playlists), Some(ActiveBlock::Playlists));
    }
    ClickTarget::DetailRow(_) => {
      app.set_current_route_state(
        Some(ActiveBlock::PlaylistDetail),
        Some(ActiveBlock::PlaylistDetail),
      );
    }
    ClickTarget::CollectionRow(_) => {
      app.set_current_route_state(
        Some(ActiveBlock::SearchCollection),
        Some(ActiveBlock::SearchCollection),
      );
    }
  }
}

/// Moves the cursor of the list the target is a row of onto that row.
fn select(app: &mut App, target: ClickTarget) {
  match target {
    ClickTarget::HomeRow { card, row } => app.view.home_cursor[card] = row,
    ClickTarget::SearchRow { site, row } => app.view.multi_search_cursor[site] = Some(row),
    ClickTarget::QueueRow(row) => app.view.play_queue_cursor = row,
    ClickTarget::PlaylistRow(row) => app.view.home_cursor[TOP_PLAYLISTS_CARD] = row,
    ClickTarget::DetailRow(row) => app.view.detail_cursor = row,
    ClickTarget::CollectionRow(row) => app.view.collection_cursor = Some(row),
    ClickTarget::HomeCard(_)
    | ClickTarget::SearchBox(_)
    | ClickTarget::SearchBanner
    | ClickTarget::PlayerProgress => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::{RouteId, View};
  use crate::core::cross_playlists::CandidateSite;
  use crate::core::engine::{Origin, QueueItem};
  use crate::core::geometry::Viewport;
  use crate::tui::ui::draw_main_layout;
  use crossterm::event::KeyModifiers;
  use ratatui::{backend::TestBackend, Terminal};

  const SIZES: [(u16, u16); 2] = [(140, 40), (90, 30)];

  fn mouse_event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
      kind,
      column,
      row,
      modifiers: KeyModifiers::NONE,
    }
  }

  fn left_click(column: u16, row: u16) -> MouseEvent {
    mouse_event(MouseEventKind::Down(MouseButton::Left), column, row)
  }

  /// Draws the app at the given size, which records the mouse targets of the frame.
  fn draw(app: &mut App, width: u16, height: u16) {
    app.view.size = Viewport { width, height };
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw_main_layout(f, app)).unwrap();
  }

  /// A cell inside the first recorded area whose target matches.
  fn cell_of(app: &App, wanted: impl Fn(ClickTarget) -> bool) -> Option<(u16, u16)> {
    app
      .view
      .click_regions
      .borrow()
      .iter()
      .find(|(_, target)| wanted(*target))
      .map(|(area, _)| (area.x + 1, area.y))
  }

  fn queued(title: &str) -> QueueItem {
    QueueItem {
      site: CandidateSite::YouTube,
      uri: format!("youtube:{title}"),
      artist: "Artist".into(),
      title: title.into(),
      duration_ms: Some(180_000),
      origin: Origin::Pick,
    }
  }

  #[test]
  fn a_second_click_on_the_same_row_within_the_window_is_a_double_click() {
    let start = Instant::now();
    let first = Some(ClickMark { at: start, row: 7 });
    assert!(is_double_click(
      first,
      start + Duration::from_millis(399),
      7
    ));
    assert!(is_double_click(first, start + DOUBLE_CLICK_WINDOW, 7));
  }

  #[test]
  fn a_click_later_than_the_window_or_on_another_row_is_not_a_double_click() {
    let start = Instant::now();
    let first = Some(ClickMark { at: start, row: 7 });
    assert!(!is_double_click(
      first,
      start + DOUBLE_CLICK_WINDOW + Duration::from_millis(1),
      7
    ));
    assert!(!is_double_click(
      first,
      start + Duration::from_millis(50),
      8
    ));
    assert!(!is_double_click(None, start, 7));
  }

  #[test]
  fn a_progress_click_maps_its_column_to_the_fraction_of_the_track() {
    let bar = ClickArea {
      x: 10,
      y: 3,
      width: 11,
      height: 1,
    };
    // The first cell is the start, the last cell the end, the middle cell half way.
    assert_eq!(seek_position_ms(bar, 10, 200_000), Some(0));
    assert_eq!(seek_position_ms(bar, 15, 200_000), Some(100_000));
    assert_eq!(seek_position_ms(bar, 20, 200_000), Some(200_000));
    // Columns past the bar clamp to its ends, and a track with no length seeks nowhere.
    assert_eq!(seek_position_ms(bar, 2, 200_000), Some(0));
    assert_eq!(seek_position_ms(bar, 90, 200_000), Some(200_000));
    assert_eq!(seek_position_ms(bar, 15, 0), None);
  }

  #[test]
  fn a_click_on_a_home_card_at_both_sizes_focuses_that_card() {
    for (width, height) in SIZES {
      let mut app = App::default();
      app.push_navigation_stack(RouteId::Home, ActiveBlock::Home);
      draw(&mut app, width, height);
      let (column, row) = cell_of(&app, |t| t == ClickTarget::HomeCard(1)).expect("mixes card");
      assert!(
        handle(left_click(column, row), &mut app),
        "{width}x{height}"
      );
      assert_eq!(app.view.home_card, 1, "{width}x{height}");
    }
  }

  #[test]
  fn a_click_on_a_queue_row_selects_it_at_both_sizes() {
    for (width, height) in SIZES {
      let mut app = App::default();
      app.play_queue_mut().enqueue(queued("One"));
      app.play_queue_mut().enqueue(queued("Two"));
      app.play_queue_mut().enqueue(queued("Three"));
      app.switch_view(View::Queue);
      draw(&mut app, width, height);
      let (column, row) =
        cell_of(&app, |t| t == ClickTarget::QueueRow(1)).expect("second queue row");
      assert!(
        handle(left_click(column, row), &mut app),
        "{width}x{height}"
      );
      assert_eq!(app.view.play_queue_cursor, 1, "{width}x{height}");
    }
  }

  #[test]
  fn the_wheel_moves_the_queue_cursor_one_row_per_notch() {
    for (width, height) in SIZES {
      let mut app = App::default();
      app.play_queue_mut().enqueue(queued("One"));
      app.play_queue_mut().enqueue(queued("Two"));
      app.switch_view(View::Queue);
      draw(&mut app, width, height);
      let (column, row) =
        cell_of(&app, |t| t == ClickTarget::QueueRow(0)).expect("first queue row");
      let down = mouse_event(MouseEventKind::ScrollDown, column, row);
      assert!(handle(down, &mut app));
      assert_eq!(app.view.play_queue_cursor, 1, "{width}x{height}");
      let up = mouse_event(MouseEventKind::ScrollUp, column, row);
      assert!(handle(up, &mut app));
      assert_eq!(app.view.play_queue_cursor, 0, "{width}x{height}");
    }
  }

  #[test]
  fn a_click_on_the_search_banner_focuses_the_query_even_while_it_has_focus() {
    for (width, height) in SIZES {
      let mut app = App::default();
      app.switch_view(View::Search);
      app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
      draw(&mut app, width, height);
      let (column, row) = cell_of(&app, |t| t == ClickTarget::SearchBanner).expect("banner");
      assert!(
        handle(left_click(column, row), &mut app),
        "{width}x{height}"
      );
    }
  }

  #[test]
  fn a_click_on_a_row_is_swallowed_while_the_query_has_focus() {
    let mut app = App::default();
    app.switch_view(View::Search);
    app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
    app.view.click_regions.borrow_mut().push((
      ClickArea {
        x: 0,
        y: 10,
        width: 20,
        height: 1,
      },
      ClickTarget::SearchRow { site: 0, row: 2 },
    ));
    assert!(handle(left_click(1, 10), &mut app));
    assert_eq!(app.view.multi_search_cursor[0], None);
  }

  #[test]
  fn a_click_outside_every_recorded_area_is_not_handled() {
    let mut app = App::default();
    app.switch_view(View::Queue);
    draw(&mut app, 140, 40);
    assert!(!handle(left_click(0, 0), &mut app));
  }
}
