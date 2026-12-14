//! The hand-over between the play queue and the playback (whether the queue has a track to
//! play next, and the refill that keeps the recommenders' buffer ahead of it), and the play
//! queue screen's own actions: mode, engine, reroll, drop, move and save.

use super::*;
use crate::core::engine::AlgoMode;

impl App {
  /// Whether the play queue can hand the playback a track: a mix (total mode) always can, since
  /// it refills itself; the other modes need a pick or a buffered track. Zero mode never does.
  pub(crate) fn play_queue_has_next(&self) -> bool {
    let queue = &self.play_queue;
    match queue.mode() {
      AlgoMode::Zero => false,
      AlgoMode::Total => true,
      AlgoMode::Partial => queue.user_len() > 0 || queue.algo_len() > 0,
    }
  }

  /// Dispatches the play queue's refill when one is due. The answer comes back through
  /// [`IoEvent::RefillPlayQueue`]; the queue's generation guard drops it if the queue changed.
  pub(crate) fn request_play_queue_refill(&mut self) {
    if let Some(request) = self.play_queue.refill_request() {
      self.dispatch(IoEvent::RefillPlayQueue(request));
    }
  }

  /// The rows the play queue screen's cursor moves over: the user queue, then the algo buffer.
  pub(crate) fn play_queue_row_count(&self) -> usize {
    self.play_queue.user_len() + self.play_queue.algo_len()
  }

  /// The cursor, kept inside the rows that exist.
  pub(crate) fn play_queue_cursor(&self) -> usize {
    self
      .view
      .play_queue_cursor
      .min(self.play_queue_row_count().saturating_sub(1))
  }

  /// `a` on the play queue screen: the next mode. Mode changes rebuild the buffer.
  pub(crate) fn play_queue_cycle_mode(&mut self) {
    let mode = self.play_queue.cycle_mode();
    self.set_status_message(format!("Mode: {}", mode.label()), 3);
    self.request_play_queue_refill();
  }

  /// `e` on the play queue screen: the next engine. Changes rebuild the buffer.
  pub(crate) fn play_queue_cycle_engine(&mut self) {
    let engine = self.play_queue.cycle_engine();
    self.set_status_message(format!("Engine: {}", engine.label()), 3);
    self.request_play_queue_refill();
  }

  /// `c` on the play queue screen: throws the algo buffer away and asks for a new one.
  pub(crate) fn play_queue_reroll(&mut self) {
    self.play_queue.reroll();
    self.set_status_message("Rerolled the continuation", 3);
    self.request_play_queue_refill();
  }

  /// `d` on row `index`: removes it. A user row leaves the user queue; an algo row leaves the
  /// buffer, and the buffer is topped up again.
  pub(crate) fn play_queue_drop(&mut self, index: usize) {
    let user_len = self.play_queue.user_len();
    let removed = if index < user_len {
      self.play_queue.remove_user(index)
    } else {
      self.play_queue.remove_algo(index - user_len)
    };
    if let Some(item) = removed {
      self.set_status_message(format!("Dropped {}", item.title), 3);
    }
    self.request_play_queue_refill();
    self.view.play_queue_cursor = self.play_queue_cursor();
  }

  /// `J` (down) or `K` (up) on user row `index`: moves it and the cursor follows it.
  pub(crate) fn play_queue_move(&mut self, index: usize, up: bool) {
    if index >= self.play_queue.user_len() {
      return;
    }
    if let Some(new_index) = self.play_queue.move_user(index, up) {
      self.view.play_queue_cursor = new_index;
    }
  }

  /// `P` on row `index`: the Save overlay for that track, with the copy it plays.
  pub(crate) fn open_save_overlay_for_play_queue_row(&mut self, index: usize) {
    let user_len = self.play_queue.user_len();
    let item = if index < user_len {
      self.play_queue.user_queue().nth(index).cloned()
    } else {
      self.play_queue.algo_buffer().nth(index - user_len).cloned()
    };
    let entry =
      item.and_then(|item| entry_for_copy(&item.artist, &item.title, item.duration_ms, &item.uri));
    match entry {
      Some(entry) => self.open_save_overlay(entry),
      None => self.set_status_message("Nothing to save on this row", 3),
    }
  }
}
