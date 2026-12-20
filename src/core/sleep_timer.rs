//! Sleep timer and stop-after-track control with linear end fade.

use std::time::{Duration, Instant};

/// Active stop timer mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepTimer {
  StopAfterTrack,
  After { deadline: Instant, fade: Duration },
}

impl SleepTimer {
  pub fn after_minutes(now: Instant, minutes: u64, fade_secs: u64) -> Self {
    Self::After {
      deadline: now + Duration::from_secs(minutes.saturating_mul(60)),
      fade: Duration::from_secs(fade_secs),
    }
  }

  /// Whether playback should stop now.
  pub fn is_due(&self, now: Instant, track_finished: bool) -> bool {
    match *self {
      Self::StopAfterTrack => track_finished,
      Self::After { deadline, .. } => now >= deadline,
    }
  }

  /// Volume multiplier in `0.0..=1.0` (fades linearly over the final `fade` duration).
  pub fn volume_factor(&self, now: Instant) -> f32 {
    match *self {
      Self::StopAfterTrack => 1.0,
      Self::After { deadline, fade } => {
        if now >= deadline {
          return 0.0;
        }
        let remaining = deadline.saturating_duration_since(now);
        if fade.is_zero() || remaining >= fade {
          1.0
        } else {
          (remaining.as_secs_f32() / fade.as_secs_f32()).clamp(0.0, 1.0)
        }
      }
    }
  }

  /// Compact footer label for the active timer.
  pub fn footer_label(&self, now: Instant) -> String {
    match *self {
      Self::StopAfterTrack => "stop after track".to_string(),
      Self::After { deadline, .. } => {
        let secs = deadline.saturating_duration_since(now).as_secs();
        format!("sleep {}:{:02}", secs / 60, secs % 60)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn stop_after_track_fires_only_when_track_finishes() {
    let now = Instant::now();
    let timer = SleepTimer::StopAfterTrack;
    assert!(!timer.is_due(now, false));
    assert!(timer.is_due(now, true));
    assert_eq!(timer.volume_factor(now), 1.0);
    assert_eq!(timer.footer_label(now), "stop after track");
  }

  #[test]
  fn timed_sleep_fades_linearly_and_fires_at_deadline() {
    let start = Instant::now();
    let timer = SleepTimer::after_minutes(start, 1, 10);
    assert_eq!(timer.volume_factor(start), 1.0);
    assert_eq!(timer.footer_label(start), "sleep 1:00");
    let mid_fade = start + Duration::from_secs(55);
    let factor = timer.volume_factor(mid_fade);
    assert!((factor - 0.5).abs() < 0.01, "{factor}");
    assert!(!timer.is_due(mid_fade, false));
    let end = start + Duration::from_secs(60);
    assert!(timer.is_due(end, false));
    assert_eq!(timer.volume_factor(end), 0.0);
  }
}
