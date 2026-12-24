//! The system output volume as musicatui's volume (Linux, `wpctl` on PipeWire/WirePlumber).
//!
//! With `behavior.volume_follows_system` on and `wpctl` working, the default sink's volume
//! is the only volume: the keys, MPRIS, the CLI and MCP write it, and the UI reads it back
//! as soon as PipeWire reports a change (`pw-mon`), with a poll behind it. Every player then plays at full gain (see [`engine_percent`]), so the system
//! attenuates the sound exactly once.
//!
//! Commands never run on the UI thread: writes go to one background writer that coalesces
//! them (the latest value wins, and writes stay in order), and reads run on a short-lived
//! thread whose result is picked up on a later driver tick. While `wpctl` has never worked
//! (it is missing, or there is no sink yet), [`active`] is false and musicatui keeps its own
//! volume; the poll keeps trying, and [`take_mode_change`] says when to set the player again.
//! Once it has worked, a failure is taken as passing (the sink or the session manager is
//! restarting): falling back then would attenuate the sound twice.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use std::fmt;
use std::io::{self, BufRead, BufReader};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// How often the driver reads the system volume while no change events arrive, or after a
/// failed read.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// The same while [`watch_events`] reports changes: only a safety net.
const POLL_INTERVAL_WITH_EVENTS: Duration = Duration::from_secs(30);

/// How long to wait before starting `pw-mon` again after it ended (PipeWire restarted).
const MONITOR_RESTART_DELAY: Duration = Duration::from_secs(5);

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

/// Whether `wpctl` answers, and whether it ever has.
#[derive(Clone, Copy, Debug, Default)]
struct Health {
  worked: bool,
  failing: bool,
}

impl Health {
  /// Only a `wpctl` that has never worked hands the volume back to musicatui.
  fn usable(self) -> bool {
    self.worked || !self.failing
  }

  fn succeed(&mut self) {
    self.worked = true;
    self.failing = false;
  }

  /// Records a failure; true for the first one in a row, which is the one to log.
  fn fail(&mut self) -> bool {
    !std::mem::replace(&mut self.failing, true)
  }
}

/// Whether a line of `pw-mon` names an object whose change can move the default sink's
/// volume. Clients are left out: every `wpctl` call is one, so reading on them would loop.
fn is_volume_event(line: &str) -> bool {
  line
    .trim()
    .strip_prefix("type: PipeWire:Interface:")
    .and_then(|rest| rest.split_whitespace().next())
    .is_some_and(|kind| matches!(kind, "Node" | "Device" | "Metadata"))
}

fn poll_interval_for(events: bool, failing: bool) -> Duration {
  if events && !failing {
    POLL_INTERVAL_WITH_EVENTS
  } else {
    POLL_INTERVAL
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
  /// A read was asked for while one ran or a write was pending; it runs after that.
  read_again: bool,
  /// Bumped on every queued write, so a read that started before it is discarded.
  write_seq: u64,
}

static FOLLOWING: AtomicBool = AtomicBool::new(false);
static HEALTH: Mutex<Health> = Mutex::new(Health {
  worked: false,
  failing: false,
});
/// What [`active`] was when [`take_mode_change`] last looked.
static APPLIED_ACTIVE: AtomicBool = AtomicBool::new(false);
static MONITOR_STARTED: AtomicBool = AtomicBool::new(false);
static EVENTS_LIVE: AtomicBool = AtomicBool::new(false);
static SHARED: Mutex<Shared> = Mutex::new(Shared {
  reading: None,
  reading_generation: 0,
  applied_generation: 0,
  wanted: None,
  writer_busy: false,
  poll_busy: false,
  read_again: false,
  write_seq: 0,
});

fn shared() -> std::sync::MutexGuard<'static, Shared> {
  SHARED
    .lock()
    .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn health() -> std::sync::MutexGuard<'static, Health> {
  HEALTH
    .lock()
    .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Turns the feature on or off (`behavior.volume_follows_system`).
pub fn set_following(on: bool) {
  // Tests never switch the process-wide flag: a test that set it would turn the volume
  // keys of every other test into writes.
  if cfg!(test) {
    return;
  }
  FOLLOWING.store(on, Ordering::Relaxed);
}

/// Whether the system volume is the volume in use right now.
pub fn active() -> bool {
  FOLLOWING.load(Ordering::Relaxed) && health().usable()
}

/// Whether [`active`] changed since the last call. The gain of a running player depends on
/// it, so the caller sets the player's volume again.
pub fn take_mode_change() -> bool {
  let now = active();
  APPLIED_ACTIVE.swap(now, Ordering::Relaxed) != now
}

/// How long the driver waits between two reads.
pub fn poll_interval() -> Duration {
  poll_interval_for(EVENTS_LIVE.load(Ordering::Relaxed), health().failing)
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

fn mark_failed(error: impl fmt::Display) {
  let mut health = health();
  if health.fail() {
    if health.usable() {
      log::warn!("system volume not readable for now, trying again: {error}");
    } else {
      log::warn!("system volume unavailable, keeping musicatui's own volume until it is: {error}");
    }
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
          let again = std::mem::take(&mut state.read_again);
          drop(state);
          if again {
            refresh_in_background();
          }
          return;
        }
      }
    };
    let argument = volume_argument(next);
    if let Err(error) = run_wpctl(&["set-volume", SINK, &argument]) {
      mark_failed(WpctlError(error.to_string()));
    }
  }
}

/// Starts a read of the sink on a background thread. While one is running or a write is
/// pending, whose answer would be stale, the read waits for it instead. The result is
/// published by [`take_reading`].
pub fn refresh_in_background() {
  if !FOLLOWING.load(Ordering::Relaxed) {
    return;
  }
  if !MONITOR_STARTED.swap(true, Ordering::Relaxed) {
    spawn_monitor();
  }
  let seq = {
    let mut state = shared();
    if state.poll_busy || state.writer_busy || state.wanted.is_some() {
      state.read_again = true;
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
  let again = std::mem::take(&mut state.read_again);
  match result {
    Ok(reading) => {
      health().succeed();
      if state.write_seq == seq {
        state.reading = Some(reading);
        state.reading_generation += 1;
      }
    }
    Err(error) => mark_failed(error),
  }
  drop(state);
  if again {
    refresh_in_background();
  }
}

/// Follows PipeWire's changes for the rest of the process. Without `pw-mon` the poll alone
/// follows the volume.
fn spawn_monitor() {
  let monitor = || loop {
    let ended = watch_events();
    EVENTS_LIVE.store(false, Ordering::Relaxed);
    if let Err(error) = ended {
      log::info!("no system volume events, polling instead: {error}");
      if error.kind() == io::ErrorKind::NotFound {
        return;
      }
    }
    std::thread::sleep(MONITOR_RESTART_DELAY);
  };
  if let Err(error) = std::thread::Builder::new()
    .name("system-volume-events".to_string())
    .spawn(monitor)
  {
    log::warn!("cannot start the system volume event reader: {error}");
  }
}

/// Runs `pw-mon` and reads the volume on each change that can concern it, until it ends.
/// `pw-mon` outlives musicatui only until its next line, which finds the pipe closed.
fn watch_events() -> io::Result<()> {
  let mut child = crate::core::paths::helper_std_command("pw-mon")
    .args(["--no-colors", "--hide-props", "--hide-params"])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .spawn()?;
  if let Some(stdout) = child.stdout.take() {
    for line in BufReader::new(stdout).lines() {
      let Ok(line) = line else { break };
      if is_volume_event(&line) {
        EVENTS_LIVE.store(true, Ordering::Relaxed);
        refresh_in_background();
      }
    }
  }
  let _ = child.kill();
  child.wait().map(|_| ())
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
  if let Err(error) = std::thread::Builder::new()
    .name(name.to_string())
    .spawn(work)
  {
    mark_failed(format!("cannot start {name}: {error}"));
    shared().writer_busy = false;
    shared().poll_busy = false;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_failure_after_a_working_read_keeps_following_the_system() {
    let mut health = Health::default();
    assert!(health.usable());
    health.succeed();
    assert!(health.fail());
    assert!(health.usable());
  }

  #[test]
  fn a_wpctl_that_never_worked_is_unusable_until_it_answers() {
    let mut health = Health::default();
    assert!(health.fail());
    assert!(!health.fail(), "only the first failure in a row is logged");
    assert!(!health.usable());
    health.succeed();
    assert!(health.usable());
  }

  #[test]
  fn sink_changes_are_volume_events_and_wpctl_clients_are_not() {
    assert!(is_volume_event(
      "\ttype: PipeWire:Interface:Node (version 3)"
    ));
    assert!(is_volume_event(
      "\ttype: PipeWire:Interface:Device (version 3)"
    ));
    assert!(is_volume_event(
      "\ttype: PipeWire:Interface:Metadata (version 3)"
    ));
    assert!(!is_volume_event(
      "\ttype: PipeWire:Interface:Client (version 3)"
    ));
    assert!(!is_volume_event(
      "\ttype: PipeWire:Interface:ClientNode (version 6)"
    ));
    assert!(!is_volume_event("changed:"));
  }

  #[test]
  fn the_poll_slows_down_only_while_events_arrive_and_reads_work() {
    assert_eq!(poll_interval_for(true, false), POLL_INTERVAL_WITH_EVENTS);
    assert_eq!(poll_interval_for(true, true), POLL_INTERVAL);
    assert_eq!(poll_interval_for(false, false), POLL_INTERVAL);
  }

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
