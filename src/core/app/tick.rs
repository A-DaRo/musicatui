use super::*;

/// Grace window after the last tick before playback-position reads go stale.
const STALE_TICK_AFTER: Duration = Duration::from_secs(2);

// The window must cover at least two of the slowest allowed ticks, so one
// missed frame can never read as stale. The tick rate is bounded on every
// path (config load rejects out-of-range values, the settings screen clamps),
// and this assertion keeps the two constants coupled if either ever moves.
const _: () = assert!(
  STALE_TICK_AFTER.as_millis() >= 2 * crate::core::user_config::MAX_TICK_RATE_MILLISECONDS as u128
);

impl App {
  /// Milliseconds into the current track, or `None` when no tick has run for
  /// over [`STALE_TICK_AFTER`]. A frontend that stops driving
  /// `core::driver::Driver::tick` (or never starts) would otherwise show a
  /// silently frozen playbar; `None` is the loud version of that failure,
  /// rendered as an explicit stall by the playbar.
  pub fn playback_position_ms(&self) -> Option<u128> {
    (self.last_tick_at.elapsed() <= STALE_TICK_AFTER).then_some(self.song_progress_ms)
  }

  pub fn update_on_tick(&mut self, elapsed: Duration) {
    self.last_tick_at = Instant::now();
    self.refresh_cross_file_cache();
    self.drain_web_open_results();
    self.tick_home_mixes_refresh(elapsed);
    #[cfg(feature = "youtube")]
    self.sync_sign_ins();

    // Increment global animation tick (wraps after ~9.4 quintillion ticks, effectively never)
    self.view.animation_tick = self.view.animation_tick.wrapping_add(1);

    // Advance an adaptive-theme fade. Real elapsed time, not tick count, so
    // the fade speed is independent of the configured tick rates.
    #[cfg(feature = "art-decode")]
    if let Some(transition) = self.theme_transition.as_mut() {
      transition.advance(elapsed);
      let current = transition.current();
      if self.user_config.theme != current {
        self.user_config.theme = current;
        self.display_revisions.bump(DisplayDomain::Theme);
      }
      if transition.is_complete() {
        self.theme_transition = None;
        // A finished fade-out means the user's own theme is back in place.
        if let crate::core::cover_theme::CoverThemeState::Restoring { .. } = self.cover_theme_state
        {
          self.cover_theme_state = crate::core::cover_theme::CoverThemeState::Inactive;
        }
      }
    }

    // Periodic friends refresh: re-fetch when the Friends screen is active, every 30 seconds.
    if self.get_current_route().id == RouteId::Friends
      && self.last_friends_refresh_at.elapsed() >= Duration::from_secs(30)
      && !self.friends_loading
      && self.user_config.behavior.sync_token.is_some()
    {
      self.last_friends_refresh_at = Instant::now();
      self.dispatch(IoEvent::GetFriends);
    }

    if let Some(expires_at) = self.status_message_expires_at {
      if Instant::now() >= expires_at {
        self.clear_status_message();
      }
    }

    // Must stay above the early returns further down this fn, or the backstop
    // would silently stop running during playback.
    self.expire_api_error();

    self.advance_lyrics_scroll(elapsed);

    #[cfg_attr(any(target_os = "android", target_os = "ios"), allow(unused_variables))]
    let playing_now =
      self.user_config.behavior.keepawake_enabled && self.decoded_playing_state().unwrap_or(false);
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    self.keepawake.request(playing_now);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn playback_position_goes_stale_without_ticks_and_recovers_on_one() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.song_progress_ms = 1234;
    assert_eq!(app.playback_position_ms(), Some(1234));

    // A frontend that stops ticking: the position must read as stale rather
    // than freeze at its last value.
    app.last_tick_at = Instant::now() - Duration::from_secs(3);
    assert_eq!(app.playback_position_ms(), None);

    app.update_on_tick(Duration::from_millis(500));
    assert!(app.playback_position_ms().is_some());
  }
  #[test]
  fn a_live_error_survives_a_tick() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.handle_error(anyhow!("boom"));

    app.update_on_tick(Duration::from_millis(500));

    assert_eq!(app.api_error, "boom");
    assert_eq!(app.get_current_route().id, RouteId::Error);
  }

  #[test]
  fn an_expired_error_is_retired_by_the_tick_and_handed_to_the_status_bar() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.handle_error(anyhow!("boom"));
    app.api_error_expires_at = Some(Instant::now() - Duration::from_secs(1));

    app.update_on_tick(Duration::from_millis(500));

    assert!(app.api_error.is_empty());
    assert!(app.api_error_expires_at.is_none());
    assert_ne!(app.get_current_route().id, RouteId::Error);
    assert_eq!(app.status_message.as_deref(), Some("boom"));
    assert!(app.status_message_is_error);
  }

  // The load-bearing case for a frontend that never dismisses: a buried error
  // frame must not survive the expiry, or it resurfaces later rendering an
  // error page with nothing on it. It expires silently, because a toast about
  // a minute-old failure on a screen the user already left is noise.
  #[test]
  fn expiring_an_error_removes_an_error_route_left_under_another_screen() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.handle_error(anyhow!("boom"));
    app.push_navigation_stack(RouteId::Stats, ActiveBlock::Stats);
    app.api_error_expires_at = Some(Instant::now() - Duration::from_secs(1));

    app.update_on_tick(Duration::from_millis(500));

    assert!(app.api_error.is_empty());
    assert_eq!(app.get_current_route().id, RouteId::Stats);
    assert!(app.status_message.is_none());

    app.pop_navigation_stack();
    assert_eq!(app.get_current_route().id, RouteId::Home);
  }
}
