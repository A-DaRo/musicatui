//! The hand-over between the play queue and the playback: whether the queue has a track
//! to play next, and the refill that keeps the recommenders' buffer ahead of it.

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
}
