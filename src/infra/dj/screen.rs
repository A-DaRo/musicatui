//! The `tui_*` tools: read the terminal screen as text and press keys, through the same socket a
//! terminal client uses. They exist so an agent can use the real app the way a person does, and
//! they work only while the player runs as the background server (`--serve`).
//!
//! The driver keeps one connection between calls so the screen it reads stays current. A terminal
//! client attached meanwhile is told to leave, because one client holds the screen at a time.

use super::tools::{DjToolCall, ToolOutcome};

/// What the screen tools say when the player is not the background server.
const NOT_SERVING: &str = "the screen tools need musicatui running as the background player \
  (started by `musicatui` in a terminal, or `musicatui --serve`)";

/// Runs one screen call. Blocking work stays off the async executor.
pub async fn run(call: DjToolCall) -> ToolOutcome {
  match tokio::task::spawn_blocking(move || run_blocking(&call)).await {
    Ok(outcome) => outcome,
    Err(error) => ToolOutcome::error(format!("the screen tool stopped: {error}")),
  }
}

#[cfg(all(feature = "tui", target_os = "linux"))]
fn run_blocking(call: &DjToolCall) -> ToolOutcome {
  use crate::runtime::drive::{encode_keys, Driver, DEFAULT_SIZE};
  use std::sync::Mutex;
  use std::time::Duration;

  static DRIVER: Mutex<Option<Driver>> = Mutex::new(None);

  if !crate::runtime::attach::serving() {
    return ToolOutcome::error(NOT_SERVING);
  }
  let mut slot = DRIVER.lock().unwrap_or_else(|p| p.into_inner());
  let fresh = slot
    .as_ref()
    .is_none_or(|driver| driver.closed() || driver.detached());
  if fresh {
    let connected =
      crate::runtime::attach::socket_path().and_then(|path| Driver::connect(&path, DEFAULT_SIZE));
    match connected {
      Ok(driver) => *slot = Some(driver),
      Err(error) => return ToolOutcome::error(format!("cannot reach the screen: {error:#}")),
    }
  }
  let Some(driver) = slot.as_ref() else {
    return ToolOutcome::error(NOT_SERVING);
  };
  if fresh {
    // A new client makes the UI redraw in full; wait for it before reading.
    driver.settle(Duration::from_millis(120), Duration::from_secs(2));
  }
  match call {
    DjToolCall::TuiScreen => ToolOutcome::ok(driver.screen()),
    DjToolCall::TuiPress { keys } => {
      if let Err(error) = encode_keys(keys) {
        return ToolOutcome::error(format!("{error:#}"));
      }
      if let Err(error) = driver.press(keys) {
        return ToolOutcome::error(format!("{error:#}"));
      }
      ToolOutcome::ok(driver.settle(Duration::from_millis(80), Duration::from_millis(800)))
    }
    DjToolCall::TuiWaitFor { text, timeout_ms } => {
      match driver.wait_for(text, Duration::from_millis(*timeout_ms)) {
        Ok(()) => ToolOutcome::ok(driver.screen()),
        Err(error) => ToolOutcome::error(format!("{error:#}")),
      }
    }
    _ => ToolOutcome::error("not a screen tool"),
  }
}

#[cfg(not(all(feature = "tui", target_os = "linux")))]
fn run_blocking(_call: &DjToolCall) -> ToolOutcome {
  ToolOutcome::error(NOT_SERVING)
}
