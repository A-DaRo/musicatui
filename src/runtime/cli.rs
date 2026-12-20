//! The command-line surface: clap assembly, the self-update plumbing, and
//! CLI-mode dispatch of one subcommand against the network layer.

use super::bootstrap::{Boot, BootOptions};
use crate::cli;
use crate::core::banner::BANNER;
use crate::infra::network::Network;
use anyhow::{anyhow, Context, Result};
use clap::{builder::PossibleValue, Arg, ArgMatches, Command as ClapApp};
use std::path::PathBuf;
use std::sync::Arc;

pub(super) fn boot_options(matches: &ArgMatches) -> BootOptions {
  BootOptions {
    system_language: None,
    config_path: matches.get_one::<String>("config").map(PathBuf::from),
    tick_rate: matches.get_one::<u64>("tick-rate").copied(),
    subcommand: matches.subcommand_name().map(str::to_owned),
    reconfigure_auth: matches.get_flag("reconfigure-auth"),
    play_file: matches.get_one::<String>("play-file").cloned(),
  }
}

pub(super) fn build_clap_app() -> ClapApp {
  // `mut` is only exercised by the feature-gated subcommand additions below.
  #[cfg_attr(not(any(feature = "scripting", feature = "mcp-server")), allow(unused_mut))]
  let mut clap_app = ClapApp::new(env!("CARGO_PKG_NAME"))
    .version(env!("CARGO_PKG_VERSION"))
    .author(env!("CARGO_PKG_AUTHORS"))
    .about(env!("CARGO_PKG_DESCRIPTION"))
    .override_usage("Press `?` while running the app to see keybindings")
    .before_help(BANNER)
    .after_help(
      "The Spotify login is cached in the spotatui cache directory (use --reconfigure-auth to log in again)",
    )
    .arg(
      Arg::new("tick-rate")
        .short('t')
        .long("tick-rate")
        .value_parser(clap::value_parser!(u64))
        .help("Set the normal UI tick rate in milliseconds.")
        .long_help(
          "Specify the normal UI tick rate in milliseconds. Lower values refresh non-animated \
screens more often and cost more CPU. Animation-heavy views keep their separate animation tick rate.",
        ),
    )
    .arg(
      Arg::new("config")
        .short('c')
        .long("config")
        .help("Specify configuration file path."),
    )
    .arg(
      Arg::new("reconfigure-auth")
        .long("reconfigure-auth")
        .action(clap::ArgAction::SetTrue)
        .help("Forget the cached Spotify login and log in again"),
    )
    .arg(
      Arg::new("foreground")
        .long("foreground")
        .action(clap::ArgAction::SetTrue)
        .help("Run the UI in this terminal only: playback stops when it closes"),
    )
    .arg(
      Arg::new("serve")
        .long("serve")
        .action(clap::ArgAction::SetTrue)
        .hide(true)
        .help("Run the UI on a pseudo-terminal for attaching clients (started by the client)"),
    )
    .arg(
      Arg::new("replace")
        .long("replace")
        .action(clap::ArgAction::SetTrue)
        .help("Ask a running spotatui to quit (SIGTERM, up to 5 s) and take over, e.g. a headless leftover"),
    )
    .arg(
      Arg::new("play-file")
        .long("play-file")
        .value_name("PATH")
        .help("Play a local audio file on startup (requires the local-files build feature)."),
    )
    .arg(
      Arg::new("completions")
        .long("completions")
        .help("Generates completions for your preferred shell")
        .value_parser([
          PossibleValue::new("bash"),
          PossibleValue::new("zsh"),
          PossibleValue::new("fish"),
          PossibleValue::new("powershell").alias("power-shell"),
          PossibleValue::new("elvish"),
        ])
        .value_name("SHELL"),
    )
    .arg(
      Arg::new("debug")
        .long("debug")
        .global(true)
        .action(clap::ArgAction::SetTrue)
        .help("Enable verbose debug logging for bug reports (also SPOTATUI_LOG=debug)")
        .long_help(
          "Enable verbose debug logging for spotatui and the native streaming crates it embeds \
(equivalent to SPOTATUI_LOG=debug). At this level the log records identifying details such as \
your Spotify user id and playlist ids. SPOTATUI_LOG=trace goes further and adds raw audio packet \
activity and full API response bodies, which include your country. Access \
tokens and request headers are never logged, but read through the file before posting it \
publicly.",
        ),
    )
    // Control spotify from the command line
    .subcommand(cli::playback_subcommand())
    .subcommand(cli::play_subcommand())
    .subcommand(cli::list_subcommand())
    .subcommand(cli::history_subcommand())
    .subcommand(cli::search_subcommand())
    .subcommand(cli::sync_subcommand());

  #[cfg(feature = "scripting")]
  {
    clap_app = clap_app.subcommand(cli::plugin_subcommand());
  }

  #[cfg(feature = "youtube")]
  {
    clap_app = clap_app.subcommand(cli::cross_subcommand());
  }

  #[cfg(feature = "mcp-server")]
  {
    clap_app = clap_app.subcommand(cli::mcp_subcommand());
    clap_app = clap_app.subcommand(cli::status_subcommand());
  }

  clap_app
}

/// CLI mode: run one subcommand against the network layer and print its
/// result.
pub(super) async fn run_subcommand(boot: Boot, cmd: &str, matches: &ArgMatches) -> Result<()> {
  if cmd == "sync" {
    return run_sync(boot, matches).await;
  }
  let app = boot.app;
  // Held (unread) for the length of the command; see the field doc on `Boot`.
  let _sync_io_rx = boot.sync_io_rx;
  let network = Network::new(boot.spotify, &app);
  let cli_result = cli::handle_matches(matches, cmd.to_string(), network, boot.user_config).await;
  app.lock().await.flush_state_save(true);
  println!("{}", cli_result?);
  Ok(())
}

/// The `sync` subcommand: no device probe, no Spotify requirement, its own exit signal.
async fn run_sync(boot: Boot, matches: &ArgMatches) -> Result<()> {
  let app = boot.app;
  // Held (unread) for the length of the command; see the field doc on `Boot`.
  let _sync_io_rx = boot.sync_io_rx;
  let args = cli::sync_args(matches);
  let ctx = crate::infra::playlist_sync::SyncContext::new(Arc::clone(&app));
  let run = crate::infra::playlist_sync::run_guarded(ctx, args.link, args.dry_run, true);
  let report = tokio::spawn(run)
    .await
    .context("playlist sync task failed")?;
  app.lock().await.flush_state_save(true);
  println!("{}", report.printable());
  if report.failed() {
    return Err(anyhow!("playlist sync failed"));
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  /// `--debug` is the flag every bug report in issue #566 is going to be asked
  /// for, and the help text is the only place a user learns that the log can
  /// carry personal data. Renaming either is a silent regression otherwise:
  /// nothing else in the suite builds the clap app.
  #[test]
  fn debug_flag_parses_and_defaults_to_off() {
    let app = build_clap_app();
    let matches = app
      .clone()
      .try_get_matches_from(["spotatui", "--debug"])
      .expect("--debug must parse");
    assert!(matches.get_flag("debug"));

    let matches = app
      .try_get_matches_from(["spotatui"])
      .expect("no args must parse");
    assert!(!matches.get_flag("debug"));
  }

  /// `--debug` needs `global(true)` to parse after a subcommand
  /// (`spotatui playback --status --debug`), not just before one. `run_cli`
  /// reads it off the root `ArgMatches` (`matches.get_flag("debug")` in
  /// `runtime/mod.rs`), and clap copies a global flag's value back up to
  /// every parent level it was propagated through, so that read keeps working
  /// once the flag is placed on the subcommand line instead of the root one.
  #[test]
  fn debug_flag_parses_after_a_subcommand() {
    let matches = build_clap_app()
      .try_get_matches_from(["spotatui", "playback", "--status", "--debug"])
      .expect("--debug after a subcommand must parse");
    assert!(matches.get_flag("debug"));
  }

  #[test]
  fn debug_flag_long_help_warns_about_personal_data() {
    let help = build_clap_app()
      .get_arguments()
      .find(|arg| arg.get_id() == "debug")
      .and_then(|arg| arg.get_long_help().or_else(|| arg.get_help()))
      .map(ToString::to_string)
      .expect("--debug must document itself");
    let help = help.to_lowercase();
    assert!(
      help.contains("before posting"),
      "the long help must tell the user to read the log before posting it:\n{help}"
    );
    assert!(
      help.contains("country"),
      "the long help must name what trace adds to the log:\n{help}"
    );
  }

  #[test]
  fn tick_rate_flag_rejects_invalid_values() {
    for bad in ["fast", "250ms", "1.5", "-5"] {
      let err = build_clap_app()
        .try_get_matches_from(["spotatui", &format!("--tick-rate={bad}")])
        .expect_err("invalid tick-rate must be rejected at parse time");
      assert!(
        err.to_string().contains("tick-rate"),
        "error must name the flag: {err}"
      );
    }
  }

  #[test]
  fn out_of_range_tick_rate_still_reaches_boot_options() {
    // The 1..=999 range check stays in `bootstrap.rs`, shared with `config.yml`
    // loading, so an out-of-range value must still parse here and reach boot.
    let matches = build_clap_app()
      .try_get_matches_from(["spotatui", "-t", "5000"])
      .expect("out-of-range tick-rate must parse; the range check lives in bootstrap");
    assert_eq!(boot_options(&matches).tick_rate, Some(5000));
  }

  #[test]
  fn completions_accepts_powershell() {
    let matches = build_clap_app()
      .try_get_matches_from(["spotatui", "--completions", "powershell"])
      .unwrap();
    assert_eq!(
      matches.get_one::<String>("completions").map(String::as_str),
      Some("powershell")
    );
  }

  #[test]
  fn completions_still_accepts_the_old_power_shell_spelling() {
    let matches = build_clap_app()
      .try_get_matches_from(["spotatui", "--completions", "power-shell"])
      .unwrap();
    assert_eq!(
      matches.get_one::<String>("completions").map(String::as_str),
      Some("power-shell")
    );
  }

  #[test]
  fn completions_rejects_an_unknown_shell() {
    assert!(build_clap_app()
      .try_get_matches_from(["spotatui", "--completions", "nushell"])
      .is_err());
  }

  #[test]
  fn boot_options_carry_the_launch_flags() {
    let matches = build_clap_app()
      .try_get_matches_from([
        "spotatui",
        "-c",
        "x.yml",
        "-t",
        "100",
        "--reconfigure-auth",
        "--play-file",
        "a.mp3",
      ])
      .unwrap();
    let options = boot_options(&matches);
    assert_eq!(options.config_path, Some(PathBuf::from("x.yml")));
    assert_eq!(options.tick_rate, Some(100));
    assert_eq!(options.subcommand, None);
    assert!(options.reconfigure_auth);
    assert_eq!(options.play_file.as_deref(), Some("a.mp3"));

    let matches = build_clap_app()
      .try_get_matches_from(["spotatui", "sync"])
      .unwrap();
    assert_eq!(boot_options(&matches).subcommand.as_deref(), Some("sync"));
  }
}
