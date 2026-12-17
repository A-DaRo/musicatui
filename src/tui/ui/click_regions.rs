//! The mouse targets of the frame being drawn. A draw function records each area it fills and
//! what a click on it acts on; the mouse handler then matches a pointer position against the
//! areas of the last frame. Drawing only writes these records, and the list is emptied at the
//! start of every frame.

use crate::core::app::{App, ClickArea, ClickTarget};
use ratatui::layout::Rect;

fn area_of(rect: Rect) -> ClickArea {
  ClickArea {
    x: rect.x,
    y: rect.y,
    width: rect.width,
    height: rect.height,
  }
}

/// Empties the record at the start of a frame.
pub fn clear(app: &App) {
  app.view.click_regions.borrow_mut().clear();
}

/// Records that a click on `area` acts on `target`. Areas recorded later win where they overlap,
/// so a row drawn inside a box is hit before the box.
pub fn record(app: &App, area: Rect, target: ClickTarget) {
  if area.width == 0 || area.height == 0 {
    return;
  }
  app
    .view
    .click_regions
    .borrow_mut()
    .push((area_of(area), target));
}

/// Records one row per visible line of a list drawn in `inner` and scrolled to `offset`.
/// `lines[i]` is the target of the list's i-th line, or `None` for a heading or a divider.
pub fn record_list_rows(app: &App, inner: Rect, offset: usize, lines: &[Option<ClickTarget>]) {
  for row in 0..inner.height {
    let Some(Some(target)) = lines.get(offset + usize::from(row)) else {
      continue;
    };
    let line = Rect {
      x: inner.x,
      y: inner.y + row,
      width: inner.width,
      height: 1,
    };
    record(app, line, *target);
  }
}

/// The recorded area under a terminal cell and what it acts on, the topmost one first.
pub fn target_at(app: &App, column: u16, row: u16) -> Option<(ClickArea, ClickTarget)> {
  app
    .view
    .click_regions
    .borrow()
    .iter()
    .rev()
    .find(|(area, _)| area.contains(column, row))
    .copied()
}
