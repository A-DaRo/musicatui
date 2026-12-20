//! Opening a track's web page in a browser.
//!
//! Opening a track's web page in a browser.
//!
//! `behavior.web_open` picks how the page opens; [`launch_plan`] turns that choice into a
//! [`LaunchPlan`] without touching the system:
//!
//! - `system`: the system opener (`open::that_detached`) hands the URL to the default browser.
//! - `firefox-profile`: `firefox -P <profile> --new-window <url>`, or without `-P` when the
//!   profile is empty.
//! - `chromium-app`: `<browser> --app=<url>`, a window without tabs or an address bar.
//! - `custom`: `behavior.web_open_command` as `<words…> <site> <url>`: the words are split on
//!   whitespace, and the site id and the URL are the last two arguments.
//!
//! No shell is involved in any of them. [`open_page`] spawns the program and reports its outcome
//! on a channel, so the UI never waits for it: a non-zero exit within [`EXIT_WAIT`] is an error,
//! and a program still running after that counts as opened.

use std::process::Stdio;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use crate::core::user_config::WebOpen;

/// How long a configured program may run before it counts as opened.
pub const EXIT_WAIT: Duration = Duration::from_secs(2);

/// The browser a `chromium-app` preset runs when `behavior.web_open_browser` is left empty.
const DEFAULT_CHROMIUM: &str = "chromium";

/// How a page opens: through the system opener, or by running a program with arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchPlan {
  System(String),
  Program { program: String, args: Vec<String> },
}

/// Chooses how `url` (a page of `site`: `youtube`, `soundcloud` or `bandcamp`) opens, from the
/// settings a user can change. Pure: nothing is spawned here.
pub fn launch_plan(
  open: &WebOpen,
  profile: &str,
  browser: &str,
  command: &str,
  site: &str,
  url: &str,
) -> LaunchPlan {
  let program = |program: &str, args: Vec<String>| LaunchPlan::Program {
    program: program.to_string(),
    args,
  };
  match open {
    WebOpen::System => LaunchPlan::System(url.to_string()),
    WebOpen::FirefoxProfile => {
      let mut args = Vec::new();
      let profile = profile.trim();
      if !profile.is_empty() {
        args.push("-P".to_string());
        args.push(profile.to_string());
      }
      args.push("--new-window".to_string());
      args.push(url.to_string());
      program("firefox", args)
    }
    WebOpen::ChromiumApp => {
      let browser = match browser.trim() {
        "" => DEFAULT_CHROMIUM,
        browser => browser,
      };
      program(browser, vec![format!("--app={url}")])
    }
    WebOpen::Custom => {
      let words: Vec<&str> = command.split_whitespace().collect();
      match words.split_first() {
        None => LaunchPlan::System(url.to_string()),
        Some((program_name, leading)) => {
          let mut args: Vec<String> = leading.iter().map(|word| word.to_string()).collect();
          args.push(site.to_string());
          args.push(url.to_string());
          program(program_name, args)
        }
      }
    }
  }
}

/// Opens `url` for the site `site` as `open`, `profile`, `browser` and `command` configure it
/// (see [`launch_plan`]). The outcome arrives on the returned receiver: `Ok` when the page
/// opened, `Err` with the reason when it did not.
pub fn open_page(
  open: &WebOpen,
  profile: &str,
  browser: &str,
  command: &str,
  site: &str,
  url: &str,
) -> Receiver<Result<(), String>> {
  let (tx, rx) = channel();
  let (program, args) = match launch_plan(open, profile, browser, command, site, url) {
    LaunchPlan::System(url) => {
      let result = open::that_detached(&url).map_err(|error| error.to_string());
      let _ = tx.send(result);
      return rx;
    }
    LaunchPlan::Program { program, args } => (program, args),
  };
  let spawned = crate::core::paths::helper_std_command(&program)
    .args(&args)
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
  let label = program;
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

  const URL: &str = "https://example.com/track";

  fn program(name: &str, args: &[&str]) -> LaunchPlan {
    LaunchPlan::Program {
      program: name.to_string(),
      args: args.iter().map(|arg| arg.to_string()).collect(),
    }
  }

  #[test]
  fn the_system_preset_hands_the_url_to_the_system_opener() {
    let plan = launch_plan(&WebOpen::System, "work", "brave", "true", "youtube", URL);
    assert_eq!(plan, LaunchPlan::System(URL.to_string()));
  }

  #[test]
  fn firefox_opens_a_new_window_in_the_named_profile() {
    let plan = launch_plan(&WebOpen::FirefoxProfile, " work ", "", "", "youtube", URL);
    assert_eq!(
      plan,
      program("firefox", &["-P", "work", "--new-window", URL])
    );
  }

  #[test]
  fn firefox_without_a_profile_opens_a_new_window_in_the_default_profile() {
    let plan = launch_plan(&WebOpen::FirefoxProfile, "  ", "", "", "youtube", URL);
    assert_eq!(plan, program("firefox", &["--new-window", URL]));
  }

  #[test]
  fn chromium_app_opens_an_app_window_in_chromium_by_default() {
    let plan = launch_plan(&WebOpen::ChromiumApp, "", "", "", "bandcamp", URL);
    assert_eq!(plan, program("chromium", &[&format!("--app={URL}")]));
  }

  #[test]
  fn chromium_app_runs_the_configured_browser() {
    let plan = launch_plan(
      &WebOpen::ChromiumApp,
      "work",
      "google-chrome-stable",
      "",
      "bandcamp",
      URL,
    );
    assert_eq!(
      plan,
      program("google-chrome-stable", &[&format!("--app={URL}")])
    );
  }

  #[test]
  fn a_blank_browser_falls_back_to_chromium() {
    let plan = launch_plan(&WebOpen::ChromiumApp, "", "   ", "", "bandcamp", URL);
    assert_eq!(plan, program("chromium", &[&format!("--app={URL}")]));
  }

  #[test]
  fn custom_command_words_come_before_the_site_and_the_url() {
    let plan = launch_plan(
      &WebOpen::Custom,
      "",
      "",
      "  /usr/bin/opener --tab  ",
      "soundcloud",
      URL,
    );
    assert_eq!(
      plan,
      program("/usr/bin/opener", &["--tab", "soundcloud", URL])
    );
  }

  #[test]
  fn an_empty_custom_command_opens_with_the_system_opener() {
    let plan = launch_plan(&WebOpen::Custom, "", "", "   ", "youtube", URL);
    assert_eq!(plan, LaunchPlan::System(URL.to_string()));
  }

  #[test]
  fn a_missing_program_is_an_error_naming_it() {
    let rx = open_page(
      &WebOpen::Custom,
      "",
      "",
      "/nonexistent/musicatui-opener",
      "youtube",
      "https://example.com",
    );
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let error = result.unwrap_err();
    assert!(
      error.starts_with("/nonexistent/musicatui-opener"),
      "{error}"
    );
  }

  #[test]
  fn a_program_that_exits_non_zero_is_an_error() {
    let rx = open_page(
      &WebOpen::Custom,
      "",
      "",
      "false",
      "bandcamp",
      "https://example.com",
    );
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(result.is_err());
  }

  #[test]
  fn a_program_that_exits_zero_opened_the_page() {
    let rx = open_page(
      &WebOpen::Custom,
      "",
      "",
      "true",
      "soundcloud",
      "https://example.com",
    );
    let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(result, Ok(()));
  }
}
