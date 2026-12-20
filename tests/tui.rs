//! Drives the real binary through its detachable-UI socket: the server runs on its own
//! pseudo-terminal, and the driver reads the screen as text and presses keys.
//!
//! This is an integration test, not a colocated one, because it needs the built `musicatui`
//! executable. The driver and the frame format are included from the sources so the test and the
//! MCP screen tools share one client.
#![cfg(target_os = "linux")]
#![allow(dead_code)]

#[path = "../src/runtime/frame.rs"]
mod frame;

#[path = "../src/runtime/drive.rs"]
mod drive;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use drive::Driver;

const SERVER_START: Duration = Duration::from_secs(8);
const SHORT: Duration = Duration::from_secs(5);

/// A server running in a scratch home, removed with the test.
struct Server {
  child: Child,
  root: tempfile::TempDir,
}

impl Server {
  /// Starts `musicatui --serve` in temporary folders, with stand-ins for the helper programs the
  /// app would otherwise find on the machine. `None` when there is no pseudo-terminal device.
  fn start() -> Option<Server> {
    if !Path::new("/dev/ptmx").exists() {
      eprintln!("skipped: /dev/ptmx is missing");
      return None;
    }
    let root = tempfile::tempdir().expect("a scratch folder");
    let base = root.path();
    for dir in ["home", "config", "state", "cache", "data", "run", "bin"] {
      std::fs::create_dir_all(base.join(dir)).unwrap();
    }
    std::fs::set_permissions(base.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
    for helper in ["mpv", "yt-dlp"] {
      let path = base.join("bin").join(helper);
      std::fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
      std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path_var = format!("{}:/usr/bin:/bin", base.join("bin").display());
    let child = Command::new(env!("CARGO_BIN_EXE_musicatui"))
      .arg("--serve")
      .env_clear()
      .env("PATH", path_var)
      .env("HOME", base.join("home"))
      .env("XDG_CONFIG_HOME", base.join("config"))
      .env("XDG_STATE_HOME", base.join("state"))
      .env("XDG_CACHE_HOME", base.join("cache"))
      .env("XDG_DATA_HOME", base.join("data"))
      .env("XDG_RUNTIME_DIR", base.join("run"))
      .env("TERM", "xterm-256color")
      .env("HTTP_PROXY", "http://127.0.0.1:9")
      .env("HTTPS_PROXY", "http://127.0.0.1:9")
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(std::fs::File::create(base.join("stderr.log")).unwrap())
      .spawn()
      .expect("starting musicatui");
    Some(Server { child, root })
  }

  fn socket(&self) -> PathBuf {
    self.root.path().join("run/musicatui/tui.sock")
  }

  /// Connects a driver, waiting for the server to listen.
  fn connect(&mut self) -> Driver {
    let deadline = Instant::now() + SERVER_START;
    loop {
      match Driver::connect(&self.socket(), drive::DEFAULT_SIZE) {
        Ok(driver) => return driver,
        Err(error) => {
          if let Ok(Some(status)) = self.child.try_wait() {
            let log =
              std::fs::read_to_string(self.root.path().join("stderr.log")).unwrap_or_default();
            panic!("the server exited at start ({status}); stderr:\n{log}");
          }
          assert!(
            Instant::now() < deadline,
            "the server never listened: {error:#}"
          );
          std::thread::sleep(Duration::from_millis(20));
        }
      }
    }
  }

  /// Waits for the server process to end.
  fn wait_exit(&mut self, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
      if matches!(self.child.try_wait(), Ok(Some(_))) {
        return true;
      }
      std::thread::sleep(Duration::from_millis(20));
    }
    false
  }
}

impl Drop for Server {
  fn drop(&mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

fn started() -> Option<(Server, Driver)> {
  let mut server = Server::start()?;
  let driver = server.connect();
  driver
    .wait_for("Recently played", SERVER_START)
    .unwrap_or_else(|error| panic!("{error:#}"));
  Some((server, driver))
}

#[test]
fn the_home_screen_appears() {
  let Some((_server, driver)) = started() else {
    return;
  };
  let screen = driver.screen();
  assert!(screen.contains("Autoplay Mixes"), "{screen}");
  assert!(screen.contains("Recently played"), "{screen}");
}

#[test]
fn question_mark_opens_the_help_and_escape_closes_it() {
  let Some((_server, driver)) = started() else {
    return;
  };
  driver.press("?").unwrap();
  driver.wait_for("Help", SHORT).unwrap();
  driver.wait_for("Enter input for search", SHORT).unwrap();
  driver.press("<Esc>").unwrap();
  driver
    .wait_for_gone("Enter input for search", SHORT)
    .unwrap();
  driver.wait_for("Nothing playing", SHORT).unwrap();
}

#[test]
fn slash_opens_the_search_and_typed_text_shows() {
  let Some((_server, driver)) = started() else {
    return;
  };
  driver.press("/").unwrap();
  driver.press("slow rivers").unwrap();
  driver.wait_for("Search: slow rivers", SHORT).unwrap();
}

#[test]
fn q_with_nothing_playing_ends_the_server() {
  let Some((mut server, driver)) = started() else {
    return;
  };
  // `q` acts at once: with nothing playing it exits the server immediately.
  driver.press("q").unwrap();
  assert!(
    server.wait_exit(SHORT),
    "the server kept running; the screen shows:\n{}",
    driver.screen()
  );
}

#[test]
fn capital_q_with_nothing_playing_ends_the_server() {
  let Some((mut server, driver)) = started() else {
    return;
  };
  driver.press("Q").unwrap();
  assert!(
    server.wait_exit(SHORT),
    "the server kept running; the screen shows:\n{}",
    driver.screen()
  );
}

#[test]
fn a_second_client_takes_over_and_the_first_is_told_to_detach() {
  let Some((mut server, first)) = started() else {
    return;
  };
  let second = server.connect();
  assert!(
    first.wait_for_detach(SHORT),
    "the first client was not detached"
  );
  assert!(first.detached());
  second
    .wait_for("Nothing playing", SHORT)
    .unwrap_or_else(|error| panic!("the second client got no screen: {error:#}"));
  // The server keeps running for the client that took over.
  second.press("?").unwrap();
  second.wait_for("Help", SHORT).unwrap();
}

#[test]
fn colon_opens_command_palette_and_escape_closes_it() {
  let Some((_server, driver)) = started() else {
    return;
  };
  driver.press(":").unwrap();
  driver.wait_for("Command Palette", SHORT).unwrap();
  driver.press("slp").unwrap();
  driver.wait_for("Sleep timer: 30 minutes", SHORT).unwrap();
  driver.press("<Esc>").unwrap();
  driver.wait_for_gone("Command Palette", SHORT).unwrap();
}

#[test]
fn a_key_reaches_the_screen_within_fifty_milliseconds_at_the_95th_percentile() {
  let Some((_server, driver)) = started() else {
    return;
  };
  let mut millis = Vec::new();
  for round in 0..20 {
    let open = round % 2 == 0;
    let start = Instant::now();
    driver.press(if open { "?" } else { "<Esc>" }).unwrap();
    let shown = driver.wait_until(
      |screen| screen.contains("Enter input for search") == open,
      SHORT,
    );
    assert!(
      shown.is_ok(),
      "press {round} never showed:\n{}",
      shown.unwrap_err()
    );
    millis.push(start.elapsed().as_secs_f64() * 1000.0);
  }
  millis.sort_by(f64::total_cmp);
  let p95 = millis[18];
  eprintln!(
    "key-to-frame over 20 presses: min {:.1} ms, median {:.1} ms, p95 {:.1} ms, max {:.1} ms",
    millis[0], millis[10], p95, millis[19]
  );
  assert!(p95 < 50.0, "p95 was {p95:.1} ms");
}
