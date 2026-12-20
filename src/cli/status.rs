//! `musicatui status`: the status-bar line for the running instance.
//!
//! Without `--follow` it prints one line and exits. With `--follow` it keeps running:
//! one line at start, then one whenever the track, source, pause state or playlist
//! changes, and the position at most every five seconds. With no instance running it
//! prints the offline line and retries every two seconds; it never exits on its own.
//! The state comes from the running instance over the MCP control channel, the same
//! one `musicatui cross play` uses.

use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::json;

use crate::core::now_status::{offline_line, status_line, NowStatus};
use crate::infra::mcp::relay;

const POLL: Duration = Duration::from_secs(1);
const OFFLINE_RETRY: Duration = Duration::from_secs(2);
const POSITION_EVERY: Duration = Duration::from_secs(5);

pub fn status_subcommand() -> Command {
  Command::new("status")
    .about("Print the playing source and track as one status-bar JSON line")
    .long_about(
      "Prints the JSON line an ashell custom module reads: the icon colour and `alt` \
       follow the source, and the tooltip names the track. With --follow it keeps \
       running and prints a new line on each change. Needs the running musicatui to have \
       behavior.mcp_enabled set; without it the line says musicatui is not running.",
    )
    .arg(
      Arg::new("follow")
        .long("follow")
        .action(ArgAction::SetTrue)
        .help("Keep running, printing a line on each change"),
    )
}

/// The running instance's state, or `None` when no instance answers.
async fn probe() -> Option<NowStatus> {
  let text = relay::call_tool("get_playback_status", json!({}))
    .await
    .ok()?;
  serde_json::from_str(&text).ok()
}

pub async fn run_status(matches: &ArgMatches) -> Result<()> {
  if !matches.get_flag("follow") {
    let line = match probe().await {
      Some(now) => status_line(&now),
      None => offline_line(),
    };
    println!("{line}");
    return Ok(());
  }

  // What was printed last: the state without its position, the line, and when it went out.
  let mut printed: Option<(Option<NowStatus>, String, Instant)> = None;
  loop {
    let now = probe().await;
    let line = match &now {
      Some(now) => status_line(now),
      None => offline_line(),
    };
    let key = now.clone().map(|mut now| {
      now.position_ms = 0;
      now
    });
    let due = match &printed {
      None => true,
      Some((previous_key, previous_line, at)) => {
        *previous_key != key || (*previous_line != line && at.elapsed() >= POSITION_EVERY)
      }
    };
    if due {
      println!("{line}");
      let _ = std::io::stdout().flush();
      printed = Some((key, line, Instant::now()));
    }
    tokio::time::sleep(if now.is_some() { POLL } else { OFFLINE_RETRY }).await;
  }
}
