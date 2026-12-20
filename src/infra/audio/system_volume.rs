//! The system output volume as musicatui's volume (Linux, `wpctl` on PipeWire/WirePlumber).
//!
//! With `behavior.volume_follows_system` on and `wpctl` working, the default sink's volume
//! is the only volume: the keys, MPRIS, the CLI and MCP write it, and the UI reads it back
//! on a poll. Every player then plays at full gain (see [`engine_percent`]), so the system
//! attenuates the sound exactly once.
//!
//! Commands never run on the UI thread: writes go to one background writer that coalesces
//! them (the latest value wins, and writes stay in order), and reads run on a short-lived
//! thread whose result is picked up on a later driver tick. When `wpctl` is missing or
//! fails, [`active`] turns false, the failure is logged once, and musicatui keeps its own
//! volume as it did before.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use std::fmt;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// How often the driver reads the system volume to follow changes made outside musicatui.
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// The default sink as `wpctl` names it.
const SINK: &str = "@DEFAULT_AUDIO_SINK@";

/// A reading of the default sink: the volume as a whole percent (never above 100, though
/// `wpctl` can report boosted volumes) and whether the sink is muted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemVolume {
  pub percent: u8,
  pub muted: bool,
}

/// Parses `wpctl get-volume` output such as `Volume: 0.45` or `Volume: 0.45 [MUTED]`.
pub fn parse_wpctl_volume(output: &str) -> Option<SystemVolume> {
  let rest = output.trim().strip_prefix("Volume:")?.trim();
  let (number, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
  let fraction: f64 = number.parse().ok()?;
  if !fraction.is_finite() || fraction < 0.0 {
    return None;
  }
  Some(SystemVolume {
    percent: (fraction * 100.0).round().min(100.0) as u8,
    muted: tail.contains("[MUTED]"),
  })
}

/// The argument `wpctl set-volume` takes for a percent, clamped to 0 to 100 (no boost).
pub fn volume_argument(percent: u8) -> String {
  format!("{:.2}", f64::from(percent.min(100)) / 100.0)
}

/// The percent a player should be given: the system volume follows the user's percent
/// through the system, so the player runs at full gain while the system volume is in use.
pub fn engine_percent_for(following: bool, user_percent: u8) -> u8 {
  if following {
    100
  } else {
    user_percent
  }
}

/// Failure of a `wpctl` call, shown once in the log.
#[derive(Debug)]
struct WpctlError(String);

impl fmt::Display for WpctlError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

/// Runs `wpctl` with the given arguments and returns its stdout.
#[cfg(not(test))]
fn run_wpctl(args: &[&str]) -> io::Result<String> {
  let output = crate::core::paths::helper_std_command("wpctl")
    .args(args)
    .output()?;
  if !output.status.success() {
    return Err(io::Error::other(format!(
      "wpctl exited with {}",
      output.status
    )));
  }
  Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Tests never reach the real sink: every call fails here, which turns the feature off
/// for that process exactly as a missing `wpctl` would.
#[cfg(test)]
fn run_wpctl(_args: &[&str]) -> io::Result<String> {
  Err(io::Error::new(
    io::ErrorKind::Unsupported,
    "wpctl is not run from tests",
  ))
}

#[derive(Default)]
struct Shared {
  /// The latest reading and its generation; the App applies each generation once.
  reading: Option<SystemVolume>,
  reading_generation: u64,
  applied_generation: u64,
  /// The next percent the writer should set, if it has not been taken yet.
  wanted: Option<u8>,
  writer_busy: bool,
  poll_busy: bool,
  /// Bumped on every queued write, so a read that started before it is discarded.
  write_seq: u64,
}

static FOLLOWING: AtomicBool = AtomicBool::new(false);
static UNAVAILABLE: AtomicBool = AtomicBool::new(false);
static SHARED: Mutex<Shared> = Mutex::new(Shared {
  reading: None,
  reading_generation: 0,
  applied_generation: 0,
  wanted: None,
  writer_busy: false,
  poll_busy: false,
  write_seq: 0,
});

fn shared() -> std::sync::MutexGuard<'static, Shared> {
  SHARED
    .lock()
    .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Turns the feature on or off (`behavior.volume_follows_system`). Turning it on again
/// retries `wpctl` after an earlier failure.
pub fn set_following(on: bool) {
  // Tests never switch the process-wide flag: a test that set it would turn the volume
  // keys of every other test into writes.
  if cfg!(test) {
    return;
  }
  FOLLOWING.store(on, Ordering::Relaxed);
  if on {
    UNAVAILABLE.store(false, Ordering::Relaxed);
  }
}

/// Whether the system volume is the volume in use right now.
pub fn active() -> bool {
  FOLLOWING.load(Ordering::Relaxed) && !UNAVAILABLE.load(Ordering::Relaxed)
}

/// The percent a player should run at: full gain while [`active`], the user's percent otherwise.
pub fn engine_percent(user_percent: u8) -> u8 {
  engine_percent_for(active(), user_percent)
}

/// The newest reading not yet taken by the caller, once per reading.
pub fn take_reading() -> Option<SystemVolume> {
  let mut state = shared();
  if state.reading_generation == state.applied_generation {
    return None;
  }
  state.applied_generation = state.reading_generation;
  state.reading
}

fn mark_unavailable(error: impl fmt::Display) {
  if !UNAVAILABLE.swap(true, Ordering::Relaxed) {
    log::warn!("system volume unavailable, keeping musicatui's own volume: {error}");
  }
}

/// Queues `percent` for the sink. Only the latest queued value is written, in order.
pub fn request_percent(percent: u8) {
  let start_writer = {
    let mut state = shared();
    state.wanted = Some(percent.min(100));
    state.write_seq += 1;
    !std::mem::replace(&mut state.writer_busy, true)
  };
  if start_writer {
    spawn("system-volume-writer", write_loop);
  }
}

fn write_loop() {
  loop {
    let next = {
      let mut state = shared();
      match state.wanted.take() {
        Some(percent) => percent,
        None => {
          state.writer_busy = false;
          return;
        }
      }
    };
    let argument = volume_argument(next);
    if let Err(error) = run_wpctl(&["set-volume", SINK, &argument]) {
      mark_unavailable(WpctlError(error.to_string()));
    }
  }
}

/// Starts a read of the sink on a background thread, unless one is running or a write is
/// pending (its answer would be stale). The result is published by [`take_reading`].
pub fn refresh_in_background() {
  if !active() {
    return;
  }
  let seq = {
    let mut state = shared();
    if state.poll_busy || state.writer_busy || state.wanted.is_some() {
      return;
    }
    state.poll_busy = true;
    state.write_seq
  };
  spawn("system-volume-reader", move || read_once(seq));
}

fn read_once(seq: u64) {
  let result = run_wpctl(&["get-volume", SINK])
    .map_err(|error| WpctlError(error.to_string()))
    .and_then(|output| {
      parse_wpctl_volume(&output)
        .ok_or_else(|| WpctlError(format!("unreadable wpctl output: {}", output.trim())))
    });
  let mut state = shared();
  state.poll_busy = false;
  match result {
    Ok(reading) => {
      if state.write_seq == seq {
        state.reading = Some(reading);
        state.reading_generation += 1;
      }
    }
    Err(error) => {
      drop(state);
      mark_unavailable(error);
    }
  }
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
  if let Err(error) = std::thread::Builder::new()
    .name(name.to_string())
    .spawn(work)
  {
    mark_unavailable(format!("cannot start {name}: {error}"));
    shared().writer_busy = false;
    shared().poll_busy = false;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_plain_wpctl_volume_reads_as_a_whole_percent() {
    assert_eq!(
      parse_wpctl_volume("Volume: 0.45\n"),
      Some(SystemVolume {
        percent: 45,
        muted: false
      })
    );
  }

  #[test]
  fn a_muted_sink_reads_as_muted_at_its_volume() {
    assert_eq!(
      parse_wpctl_volume("Volume: 0.30 [MUTED]"),
      Some(SystemVolume {
        percent: 30,
        muted: true
      })
    );
  }

  #[test]
  fn a_boosted_sink_reads_as_one_hundred_percent() {
    assert_eq!(
      parse_wpctl_volume("Volume: 1.20").map(|v| v.percent),
      Some(100)
    );
  }

  #[test]
  fn an_unreadable_wpctl_answer_is_no_reading() {
    assert_eq!(parse_wpctl_volume(""), None);
    assert_eq!(parse_wpctl_volume("Volume: loud"), None);
    assert_eq!(parse_wpctl_volume("Volume: -0.1"), None);
    assert_eq!(parse_wpctl_volume("No default sink"), None);
  }

  #[test]
  fn a_set_volume_argument_is_clamped_to_the_unboosted_range() {
    assert_eq!(volume_argument(0), "0.00");
    assert_eq!(volume_argument(45), "0.45");
    assert_eq!(volume_argument(100), "1.00");
    assert_eq!(volume_argument(140), "1.00");
  }

  #[test]
  fn a_player_runs_at_full_gain_while_the_system_volume_is_followed() {
    assert_eq!(engine_percent_for(true, 45), 100);
    assert_eq!(engine_percent_for(false, 45), 45);
  }
}
