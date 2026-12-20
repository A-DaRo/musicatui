use super::*;

impl App {
  /// Whether the last tick saw any source play.
  pub fn playing_as_of_last_tick(&self) -> bool {
    self.playing_last_tick
  }

  /// Records what the tick saw, for [`App::visualizer_moves`].
  pub(crate) fn note_playing(&mut self, playing: bool) {
    self.playing_last_tick = playing;
  }

  /// Whether the visualizer still moves: a source plays, or its bars still fall after a pause.
  pub fn visualizer_moves(&self) -> bool {
    const SETTLED: f32 = 0.01;
    self.playing_as_of_last_tick()
      || self
        .spectrum_data
        .as_ref()
        .is_some_and(|spectrum| spectrum.bands.iter().any(|band| *band > SETTLED))
  }
}
