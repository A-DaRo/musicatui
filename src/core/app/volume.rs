use super::*;
use crate::infra::audio::system_volume;

impl App {
  /// Writes a volume to the system output (see `infra::audio::system_volume`) and shows it
  /// at once; the next reading confirms or corrects it.
  fn follow_system_volume(&mut self, percent: u8) {
    system_volume::request_percent(percent);
    self.show_volume(percent);
  }

  /// Records a volume in the UI state, the player display, and MPRIS.
  fn show_volume(&mut self, percent: u8) {
    self.runtime_state.volume_percent = percent;
    self.schedule_state_save(PersistedRuntimeState::volume_percent(percent));
    #[cfg(all(feature = "mpris", target_os = "linux"))]
    if let Some(ref mpris) = self.mpris_manager {
      mpris.set_volume(percent);
    }
  }

  /// Adopts a reading of the system volume taken by the driver. Only a changed value is shown.
  /// A running player is set again when the system volume comes into use or goes out of it.
  pub fn apply_system_volume(&mut self) {
    if system_volume::take_mode_change() && self.playback_owner() != PlaybackOwner::None {
      self.dispatch(IoEvent::ChangeVolume(self.runtime_state.volume_percent));
    }
    if !system_volume::active() {
      return;
    }
    if let Some(reading) = system_volume::take_reading() {
      if reading.percent != self.runtime_state.volume_percent {
        self.show_volume(reading.percent);
      }
    }
  }
}

impl App {
  /// Sets the sink gain through the owner's dispatcher and records the value
  /// in the runtime state, which is the one volume the UI shows. With nothing
  /// playing there is no sink to set, so the change is refused.
  fn set_sink_volume(&mut self, volume: u8) {
    if self.playback_owner() == PlaybackOwner::None {
      self.set_status_message(self.strings().status.app.nothing_playing, 4);
      return;
    }
    self.dispatch(IoEvent::ChangeVolume(volume));
    self.runtime_state.volume_percent = volume;
    self.schedule_state_save(PersistedRuntimeState::volume_percent(volume));
  }

  /// The volume the UI shows and volume-up/down use as a base.
  pub fn desired_volume(&self) -> u32 {
    self.runtime_state.volume_percent as u32
  }

  /// Set volume to an absolute percentage (0-100), the way the volume keys do,
  /// so Lua actions behave identically to keypresses.
  #[cfg_attr(not(feature = "scripting"), allow(dead_code))]
  pub fn set_volume_percent(&mut self, volume: u8) {
    let next_volume = volume.min(100);
    self.change_volume(next_volume);
  }

  /// Bump volume up by the configured increment.
  pub fn increase_volume(&mut self) {
    let current_volume = self.desired_volume() as u8;
    let next_volume = min(
      current_volume.saturating_add(self.user_config.behavior.volume_increment),
      100,
    );
    self.change_volume(next_volume);
  }

  /// Bump volume down by the configured increment.
  pub fn decrease_volume(&mut self) {
    let current_volume = self.desired_volume() as i16;
    let next_volume = max(
      current_volume - self.user_config.behavior.volume_increment as i16,
      0,
    );
    self.change_volume(next_volume as u8);
  }

  fn change_volume(&mut self, next_volume: u8) {
    let current_volume = self.desired_volume() as u8;
    if next_volume == current_volume {
      return;
    }
    if system_volume::active() {
      self.follow_system_volume(next_volume);
      return;
    }
    info!("setting volume: {} -> {}", current_volume, next_volume);
    self.set_sink_volume(next_volume);
  }
}

#[cfg(test)]
mod tests {
  use crate::core::app::test_support::*;

  #[test]
  fn desired_volume_is_the_configured_volume() {
    let mut app = make_app_simple();
    app.runtime_state.volume_percent = 42;

    assert_eq!(app.desired_volume(), 42);
  }

  #[test]
  fn a_volume_change_with_nothing_playing_is_refused() {
    use super::*;
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.runtime_state.volume_percent = 60;

    app.set_volume_percent(30);

    assert_eq!(app.desired_volume(), 60);
    assert!(rx.try_recv().is_err());
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn a_volume_change_under_a_decoded_owner_sets_the_sink_and_the_state() {
    use super::*;
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.claim_decoded_sink(Source::YouTube);
    app.runtime_state.volume_percent = 60;

    app.set_volume_percent(80);

    assert_eq!(app.desired_volume(), 80);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::ChangeVolume(80))));
  }
}
