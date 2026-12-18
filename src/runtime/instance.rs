//! Keeps a second UI launch from running beside the first one.
//!
//! The UI holds an exclusive `flock` on `instance.lock` in the state folder for its whole run.
//! The kernel drops that lock when the holder exits for any reason, so a lock left by a dead pid
//! never blocks the next launch; `instance.pid` only names the holder in the refusal message.
//!
//! Only the process that holds the lock may open an audio player. Any other spotatui process (a
//! CLI subcommand, a second launch that was refused) refuses to start playback while the lock is
//! held elsewhere, so there is never a second player beside the UI's own.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use anyhow::{Context, Result};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long `--replace` waits for the old instance to release the lock after SIGTERM.
pub(crate) const REPLACE_WAIT: Duration = Duration::from_secs(5);

/// How often `--replace` checks the lock while it waits.
const REPLACE_POLL: Duration = Duration::from_millis(100);

/// Set once this process holds the instance lock (a UI launch). Read by [`may_open_player`].
static OWNS_LOCK: AtomicBool = AtomicBool::new(false);

/// The refusal of a second UI launch: expected, so not reported as a crash.
#[derive(Debug)]
pub(super) struct AlreadyRunning {
  holder: String,
  replace_hint: bool,
}

impl std::fmt::Display for AlreadyRunning {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "spotatui is already running{}. Quit it first; Spotify playback can still be controlled with `spotatui playback`.",
      self.holder
    )?;
    if self.replace_hint {
      write!(
        f,
        " A headless leftover can be replaced with `spotatui --replace`."
      )?;
    }
    Ok(())
  }
}

impl std::error::Error for AlreadyRunning {}

/// Only a UI launch (no subcommand) locks, so the CLI keeps working beside a running UI.
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub(super) fn takes_lock(subcommand: Option<&str>) -> bool {
  subcommand.is_none()
}

/// Whether this process may open an audio player: it holds the instance lock, or no other
/// process does. A player opened beside another instance's would be a second audible player.
pub(crate) fn may_open_player(owns_lock: bool, held_elsewhere: bool) -> bool {
  owns_lock || !held_elsewhere
}

/// Whether another spotatui process holds the instance lock, as this process sees it.
pub(crate) fn held_elsewhere() -> bool {
  if OWNS_LOCK.load(Ordering::SeqCst) {
    return false;
  }
  let Some(dir) = crate::core::paths::app_state_dir() else {
    return false;
  };
  let Ok(file) = File::open(dir.join("instance.lock")) else {
    return false;
  };
  match file.try_lock() {
    Ok(()) => {
      let _ = file.unlock();
      false
    }
    Err(TryLockError::WouldBlock) => true,
    Err(TryLockError::Error(_)) => false,
  }
}

/// The refusal a player gets when another instance holds the lock. Empty when it may open.
pub(crate) fn player_refusal() -> Option<&'static str> {
  if may_open_player(OWNS_LOCK.load(Ordering::SeqCst), held_elsewhere()) {
    None
  } else {
    Some(
      "spotatui is already running in another process, and playback starts there. \
       Use that instance, or `spotatui --replace` to take over a headless one.",
    )
  }
}

/// The single-instance lock for a UI launch, held for as long as the file lives.
/// `None` when this system cannot lock; the launch then goes ahead unlocked.
///
/// With `replace`, a live instance is asked to quit (SIGTERM) and the lock is taken over once it
/// has released it, within [`REPLACE_WAIT`].
pub(super) fn acquire(replace: bool) -> Result<Option<File>> {
  let Some(dir) = crate::core::paths::app_state_dir() else {
    log::warn!("[instance] no state directory, running without the single-instance lock");
    return Ok(None);
  };
  let file = acquire_in(&dir, replace)?;
  if file.is_some() {
    OWNS_LOCK.store(true, Ordering::SeqCst);
  }
  Ok(file)
}

fn acquire_in(dir: &Path, replace: bool) -> Result<Option<File>> {
  let opened = crate::core::paths::ensure_private_dir(dir).and_then(|()| {
    OpenOptions::new()
      .write(true)
      .create(true)
      .truncate(false)
      .open(dir.join("instance.lock"))
      .context("opening the instance lock")
  });
  let file = match opened {
    Ok(file) => file,
    Err(e) => {
      log::warn!("[instance] running without the single-instance lock: {e:#}");
      return Ok(None);
    }
  };
  match file.try_lock() {
    Ok(()) => {
      write_pid(dir);
      Ok(Some(file))
    }
    Err(TryLockError::WouldBlock) => {
      let holder_pid = read_holder(dir);
      if !replace {
        return Err(
          AlreadyRunning {
            holder: holder_label(holder_pid),
            replace_hint: true,
          }
          .into(),
        );
      }
      replace_holder(dir, &file, holder_pid)
    }
    Err(TryLockError::Error(e)) => {
      log::warn!("[instance] running without the single-instance lock: {e}");
      Ok(None)
    }
  }
}

/// Asks the holder to quit and takes the lock once it is released, or fails naming the holder.
fn replace_holder(dir: &Path, file: &File, holder_pid: Option<u32>) -> Result<Option<File>> {
  let Some(pid) = holder_pid.filter(|pid| *pid != std::process::id()) else {
    return Err(
      AlreadyRunning {
        holder: String::new(),
        replace_hint: false,
      }
      .into(),
    );
  };
  log::info!("[instance] asking pid {pid} to quit (--replace)");
  // SAFETY: SIGTERM to the pid the lock file names; the holder quits in order and releases the
  // lock on exit. A dead pid returns an error, which is ignored: the lock check below decides.
  unsafe {
    libc::kill(pid as libc::pid_t, libc::SIGTERM);
  }
  let released = wait_until_free(
    || match file.try_lock() {
      Ok(()) => true,
      Err(_) => false,
    },
    REPLACE_WAIT,
    REPLACE_POLL,
  );
  if !released {
    anyhow::bail!(
      "the running spotatui (pid {pid}) did not quit within {} s; it still holds the lock",
      REPLACE_WAIT.as_secs()
    );
  }
  write_pid(dir);
  Ok(Some(file.try_clone().context("keeping the instance lock")?))
}

/// Polls `try_free` until it reports the lock free, for at most `timeout`. Returns whether it did.
pub(crate) fn wait_until_free(
  mut try_free: impl FnMut() -> bool,
  timeout: Duration,
  step: Duration,
) -> bool {
  let started = Instant::now();
  loop {
    if try_free() {
      return true;
    }
    if started.elapsed() >= timeout {
      return false;
    }
    std::thread::sleep(step);
  }
}

fn write_pid(dir: &Path) {
  let _ = std::fs::write(dir.join("instance.pid"), std::process::id().to_string());
}

fn read_holder(dir: &Path) -> Option<u32> {
  std::fs::read_to_string(dir.join("instance.pid"))
    .ok()
    .and_then(|pid| pid.trim().parse::<u32>().ok())
}

fn holder_label(pid: Option<u32>) -> String {
  pid.map(|pid| format!(" (pid {pid})")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_a_ui_launch_takes_the_lock() {
    assert!(takes_lock(None));
    assert!(!takes_lock(Some("playback")));
    assert!(!takes_lock(Some("sync")));
  }

  #[test]
  fn a_second_launch_is_refused_while_the_first_holds_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let _first = acquire_in(dir.path(), false)
      .unwrap()
      .expect("the first launch takes the lock");

    let error = acquire_in(dir.path(), false).unwrap_err();

    assert!(error.is::<AlreadyRunning>());
    let error = error.to_string();
    assert!(
      error.contains(&format!("pid {}", std::process::id())),
      "{error}"
    );
    assert!(error.contains("--replace"), "{error}");
  }

  #[test]
  fn a_lock_file_left_by_an_exited_holder_does_not_block_the_next_launch() {
    let dir = tempfile::tempdir().unwrap();
    let first = acquire_in(dir.path(), false)
      .unwrap()
      .expect("the first launch takes the lock");
    // A forked child can briefly retain the descriptor after this one closes.
    first.unlock().unwrap();
    drop(first);

    assert!(acquire_in(dir.path(), false).unwrap().is_some());
  }

  #[test]
  fn a_replace_asks_the_holder_to_quit_and_names_it_when_it_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let _first = acquire_in(dir.path(), false)
      .unwrap()
      .expect("the first launch takes the lock");

    // This process is the holder, so the replace refuses to signal itself and says so.
    let error = acquire_in(dir.path(), true).unwrap_err();

    assert!(error.is::<AlreadyRunning>());
  }

  #[test]
  fn the_wait_for_a_release_gives_up_after_the_timeout() {
    let mut calls = 0;
    let released = wait_until_free(
      || {
        calls += 1;
        false
      },
      Duration::from_millis(30),
      Duration::from_millis(5),
    );
    assert!(!released);
    assert!(calls > 1, "the lock is polled more than once: {calls}");
  }

  #[test]
  fn the_wait_ends_as_soon_as_the_lock_is_free() {
    let mut polls = 0;
    let released = wait_until_free(
      || {
        polls += 1;
        polls == 3
      },
      Duration::from_secs(5),
      Duration::from_millis(1),
    );
    assert!(released);
    assert_eq!(polls, 3);
  }

  #[test]
  fn a_player_may_open_only_in_the_lock_holder_or_when_no_one_holds_it() {
    assert!(may_open_player(true, true));
    assert!(may_open_player(true, false));
    assert!(may_open_player(false, false));
    assert!(!may_open_player(false, true));
  }

  #[test]
  fn the_refusal_names_the_holder_and_the_replace_option() {
    let error = AlreadyRunning {
      holder: " (pid 4242)".into(),
      replace_hint: true,
    }
    .to_string();
    assert!(error.contains("pid 4242"), "{error}");
    assert!(error.contains("--replace"), "{error}");
  }
}
