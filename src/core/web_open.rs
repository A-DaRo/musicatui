//! Opening a track's web page in a browser.
//!
//! With `behavior.web_open_command` empty the system opener (`open::that_detached`) runs the URL.
//! When the setting names a program, it runs as `<program> <site> <url>`: the program's words are
//! split on whitespace, the site id and the URL are the last two arguments, and no shell is
//! involved. Its outcome comes back on a channel, so the UI never waits for the program: a
//! non-zero exit within [`EXIT_WAIT`] is an error, and a program still running after that counts
//! as opened.

use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// How long a configured program may run before it counts as opened.
pub const EXIT_WAIT: Duration = Duration::from_secs(2);

/// Opens `url` for the site `site` (`youtube`, `soundcloud` or `bandcamp`). The outcome arrives
/// on the returned receiver: `Ok` when the page opened, `Err` with the reason when it did not.
pub fn open_page(command: &str, site: &str, url: &str) -> Receiver<Result<(), String>> {
  let (tx, rx) = channel();
  let words: Vec<&str> = command.split_whitespace().collect();
  let Some((program, leading)) = words.split_first() else {
    let result = open::that_detached(url).map_err(|error| error.to_string());
    let _ = tx.send(result);
    return rx;
  };
  let spawned = crate::core::paths::helper_std_command(program)
    .args(leading)
    .arg(site)
    .arg(url)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn();
  let mut child = match spawned {
    Ok(child) => child,
    Err(error) => {
      let _ = tx.send(Err(format!("{program}: {error}")));
      return rx;
    }
  };
  let label = program.to_string();
  std::thread::spawn(move || {
    let started = Instant::now();
    let result = loop {
      match child.try_wait() {
        Ok(Some(status)) if status.success() => break Ok(()),
        Ok(Some(status)) => break Err(format!("{label} exited with {status}")),
        Ok(None) if started.elapsed() >= EXIT_WAIT => break Ok(()),
        Ok(None) => std::thread::sleep(Duration::from_millis(25)),
        Err(error) => break Err(format!("{label}: {error}")),
      }
    };
    if result.is_ok() {
      // Still running after the wait: reap it later, off this thread's answer.
      std::thread::spawn(move || {
        let _ = child.wait();
      });
    }
    let _ = tx.send(result);
  });
  rx
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_missing_program_is_an_error_naming_it() {
    let rx = open_page(
      "/nonexistent/spotatui-opener",
      "youtube",
      "https://example.com",
    );
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let error = result.unwrap_err();
    assert!(error.starts_with("/nonexistent/spotatui-opener"), "{error}");
  }

  #[test]
  fn a_program_that_exits_non_zero_is_an_error() {
    let rx = open_page("false", "bandcamp", "https://example.com");
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(result.is_err());
  }

  #[test]
  fn a_program_that_exits_zero_opened_the_page() {
    let rx = open_page("true", "soundcloud", "https://example.com");
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(result, Ok(()));
  }
}
