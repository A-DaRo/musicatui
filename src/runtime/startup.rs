//! Launching an interactive frontend: OS media integrations, the deferred
//! native-streaming startup, persisted-session restore, and the exit path,
//! shared by the terminal UI (`launch_ui`) and the browser frontend.

use super::bootstrap::Boot;
use super::pump::{start_tokio, RadioRestore};
use crate::core::app::App;
use crate::core::driver::{Driver, MprisHandle};
use crate::core::user_config::{StartupBehavior, UserConfig};
#[cfg(feature = "discord-rpc")]
use crate::infra::discord_rpc;
#[cfg(all(feature = "mpris", target_os = "linux"))]
use crate::infra::mpris;
#[cfg_attr(
  not(any(feature = "youtube", feature = "mpris")),
  allow(unused_imports)
)]
use crate::infra::network::{IoEvent, Network};
#[cfg(feature = "tui")]
use crate::tui::runner;
#[cfg(feature = "tui")]
use anyhow::Result;
use log::info;
use std::sync::Arc;
// Used by `restore_playback_session`'s per-source position seeks.
#[cfg(feature = "youtube")]
use std::time::Duration;
use tokio::sync::Mutex;

#[cfg(feature = "discord-rpc")]
type DiscordRpcHandle = Option<discord_rpc::DiscordRpcManager>;
#[cfg(not(feature = "discord-rpc"))]
type DiscordRpcHandle = Option<()>;

#[cfg(feature = "discord-rpc")]
const DEFAULT_DISCORD_CLIENT_ID: &str = "1464235043462447166";

#[cfg(feature = "discord-rpc")]
fn resolve_discord_app_id(user_config: &UserConfig) -> Option<String> {
  std::env::var("MUSICATUI_DISCORD_APP_ID")
    .ok()
    .filter(|value| !value.trim().is_empty())
    .or_else(|| user_config.behavior.discord_rpc_client_id.clone())
    .or_else(|| Some(DEFAULT_DISCORD_CLIENT_ID.to_string()))
}

/// What `prepare_frontend` hands the frontend that runs next.
pub(super) struct FrontendHandles {
  pub(super) app: Arc<Mutex<App>>,
  pub(super) user_config: UserConfig,
  pub(super) mpris: MprisHandle,
  pub(super) discord: DiscordRpcHandle,
  pub(super) history_collector: crate::infra::history::HistoryCollectorHandle,
}

/// OS media integrations, deferred streaming, session restore and the pump task, shared by every frontend.
pub(super) async fn prepare_frontend(boot: Boot) -> FrontendHandles {
  let app = boot.app;
  let sync_io_rx = boot.sync_io_rx;
  let user_config = boot.user_config;
  let restore_playback = boot.restore_playback;
  let restore_queue = boot.restore_queue;
  let restore_play_queue = boot.restore_play_queue;
  let initial_startup_behavior = boot.initial_startup_behavior;

  let history_collector = crate::infra::history::spawn_history_collector(Arc::clone(&app));

  // Opt-in MCP control socket. Nothing listens unless the user asked for it;
  // a bind failure is reported and shrugged off rather than blocking startup,
  // since the player is perfectly usable without it.
  #[cfg(feature = "mcp-server")]
  {
    let (enabled, io_tx) = {
      let app_ref = app.lock().await;
      (
        app_ref.user_config.behavior.mcp_enabled,
        app_ref.io_tx_clone(),
      )
    };
    crate::infra::mcp::remove_stale_handshake();
    if enabled {
      match io_tx {
        Some(io_tx) => match crate::infra::mcp::spawn_listener(Arc::clone(&app), io_tx).await {
          Ok(port) => {
            let mut app_mut = app.lock().await;
            if app_mut.status_message().is_none() {
              let message = app_mut.strings().status.runtime.mcp_listening(port);
              app_mut.set_status_message(message, 6);
            }
          }
          Err(e) => {
            log::warn!("MCP: could not start the control socket: {e}");
            let mut app_mut = app.lock().await;
            let message = app_mut
              .strings()
              .status
              .runtime
              .mcp_start_failed(&e.to_string());
            app_mut.set_error_status_message(message, 8);
          }
        },
        None => log::warn!("MCP: no IoEvent sender available; control socket not started"),
      }
    }
  }
  // Initialize MPRIS D-Bus integration for desktop media control
  // This registers musicatui as a controllable media player on the session bus
  #[cfg(all(feature = "mpris", target_os = "linux"))]
  let mpris_manager: Option<Arc<mpris::MprisManager>> = match mpris::MprisManager::new() {
    Ok(mgr) => {
      info!("mpris d-bus interface registered - media keys and playerctl enabled");
      Some(Arc::new(mgr))
    }
    Err(e) => {
      info!(
        "failed to initialize mpris: {} - media key control disabled",
        e
      );
      None
    }
  };

  // Store MPRIS manager reference in App for emitting Seeked signals from native seeks
  #[cfg(all(feature = "mpris", target_os = "linux"))]
  {
    let mut app_mut = app.lock().await;
    app_mut.mpris_manager = mpris_manager.clone();
  }

  #[cfg(feature = "discord-rpc")]
  let discord_rpc_manager: DiscordRpcHandle = if user_config.behavior.enable_discord_rpc {
    match resolve_discord_app_id(&user_config)
      .and_then(|app_id| discord_rpc::DiscordRpcManager::new(app_id).ok())
    {
      Some(mgr) => {
        info!("discord rich presence enabled");
        Some(mgr)
      }
      None => {
        info!("discord rich presence failed to initialize");
        None
      }
    }
  } else {
    info!("discord rich presence disabled");
    None
  };
  #[cfg(not(feature = "discord-rpc"))]
  let discord_rpc_manager: DiscordRpcHandle = None;

  // Spawn MPRIS event handler to process external control requests (media keys, playerctl)
  #[cfg(all(feature = "mpris", target_os = "linux"))]
  if let Some(ref mpris) = mpris_manager {
    if let Some(event_rx) = mpris.take_event_rx() {
      let mpris_for_seek = Arc::clone(mpris);
      let app_for_mpris = Arc::clone(&app);
      tokio::spawn(async move {
        handle_mpris_events(event_rx, mpris_for_seek, app_for_mpris).await;
      });
    }
  }

  // Clone MPRIS manager for UI loop (to update status on device changes)
  #[cfg(all(feature = "mpris", target_os = "linux"))]
  let mpris_for_ui = mpris_manager.clone();

  let cloned_app = Arc::clone(&app);
  info!("spawning the network event handler");
  tokio::spawn(async move {
    let mut network = Network::new(&app);

    // Resume a persisted session if there is one; it honors the startup
    // behavior for its own play/pause decision.
    // Restore the persisted native queue into app state before the runner
    // starts, independent of whether a source playback is resumed.
    if !restore_queue.is_empty() {
      network.app.lock().await.native_queue = restore_queue;
    }
    // The saved play queue comes back paused: its picks wait in the user queue until the user
    // starts them. Nothing is loaded or played here.
    if let Some(saved) = restore_play_queue {
      network.app.lock().await.restore_play_queue(saved);
    }
    let radio_restore = RadioRestore::new();
    if let Some(session) = restore_playback {
      // Keep slow sources off the event pump during startup. The local
      // restore reserves its generation here and publishes on the pump.
      let restore =
        prepare_playback_restore(Arc::clone(&network.app), session, initial_startup_behavior).await;
      tokio::spawn(restore);
    }

    start_tokio(sync_io_rx, &mut network, radio_restore).await;
  });
  FrontendHandles {
    app: cloned_app,
    user_config,
    #[cfg(all(feature = "mpris", target_os = "linux"))]
    mpris: mpris_for_ui,
    #[cfg(not(all(feature = "mpris", target_os = "linux")))]
    mpris: None,
    discord: discord_rpc_manager,
    history_collector,
  }
}

/// Launch the terminal UI on the shared frontend runtime.
#[cfg(feature = "tui")]
pub(super) async fn launch_ui(boot: Boot) -> Result<()> {
  info!("launching interactive terminal ui");
  crate::core::paths::enter_helper_working_dir();
  let FrontendHandles {
    app,
    user_config,
    mpris,
    discord,
    history_collector,
  } = prepare_frontend(boot).await;
  // The UI must run in the "main" thread
  info!("starting terminal ui event loop");
  info!("ui thread initialized");
  // The driver owns everything the app must do on a timer (see
  // `core::driver`); the terminal loop's job shrinks to drawing frames,
  // reading events, and calling `driver.tick` at the configured tick rate.
  let mut driver = Driver::new(mpris, discord);
  let ui_result = match runner::start_ui(user_config, &app, &mut driver).await {
    Ok(session) => {
      shutdown_frontend(&app, &mut driver, history_collector, |driver| {
        session.restore(driver)
      })
      .await;
      Ok(())
    }
    Err(e) => Err(e),
  };
  drop(driver);
  // The cookie files this run wrote are removed now; a refreshed sign-in is never left on disk.
  #[cfg(feature = "youtube")]
  crate::infra::credentials::remove_cookie_files();
  // Unpublish the control file on the way out, whether the UI exited cleanly
  // or not: leaving it behind sends the next `musicatui mcp` at a port nothing
  // is listening on, which reads as a broken MCP server rather than an absent
  // one.
  #[cfg(feature = "mcp-server")]
  crate::infra::mcp::clear_handshake();
  if ui_result.is_err() {
    let mut app = app.lock().await;
    app.flush_state_save(true);
  }
  ui_result?;

  Ok(())
}

/// The exit path after a clean quit; `restore_frontend` runs where the terminal restore always ran.
pub(super) async fn shutdown_frontend(
  app: &Arc<Mutex<App>>,
  driver: &mut Driver,
  history_collector: crate::infra::history::HistoryCollectorHandle,
  restore_frontend: impl FnOnce(&mut Driver),
) {
  // Capture the exact final position of a session on a graceful
  // quit (the throttled in-loop save is up to a few seconds stale). Done
  // synchronously before teardown so the player is still alive to read from.
  {
    let session = app.lock().await.current_persisted_session();
    if let Some(session) = session {
      if let Ok(path) = crate::core::persisted_playback::default_session_path() {
        if let Err(e) = crate::core::persisted_playback::save(&path, &session) {
          log::warn!("[session] failed to persist playback session on exit: {e}");
        }
      }
    }
  }

  {
    let mut app = app.lock().await;
    driver.on_quit(&mut app);
  }

  // A volume/resize/shuffle change may still be inside its debounce window;
  // persist it before the process exits.
  {
    let mut app = app.lock().await;
    app.flush_state_save(true);
  }

  // The session is saved; now end the decoded players (mpv) rather than leaving them to the
  // parent-death signal, so the audio stops with the UI.
  #[cfg(feature = "audio-decode")]
  {
    let players = app.lock().await.take_decoded_sessions_except(None);
    for player in players {
      player.stop();
    }
  }

  // Stop the collector and all network work it owns before the final sync and
  // clear. In particular, a pause-triggered now-playing push must not race the
  // exit clear and recreate a stale public widget.
  history_collector.shutdown().await;

  // Restore the frontend before the exit network calls: there is no reason to
  // hold the alternate screen and raw mode while waiting on HTTP.
  restore_frontend(driver);

  // Sync history to cloud on exit
  let sync_token_opt = {
    let app_guard = app.lock().await;
    app_guard.user_config.behavior.sync_token.clone()
  };

  if let Some(token) = sync_token_opt {
    info!("Synchronizing listening history to cloud before exit...");
    // Keep the clear strictly last after the collector has stopped: now-playing
    // updates are upserts, so a late push would otherwise recreate a stale
    // "paused" card on the public widget.
    //
    // Each call is bounded separately rather than sharing one budget, so a slow
    // history upload cannot starve the clear. Without these the shared client
    // allows a 10s connect plus a 30s request, stalling quit for up to a minute
    // on a half-open connection.
    let history_sync = crate::infra::history::sync_history_to_cloud(&token);
    match tokio::time::timeout(std::time::Duration::from_secs(2), history_sync).await {
      Ok(Err(e)) => log::warn!("failed to run exit history cloud sync: {}", e),
      Err(_) => log::warn!("exit history cloud sync timed out; records will sync next run"),
      Ok(Ok(())) => {}
    }

    let clear_now_playing = crate::infra::history::clear_now_playing_from_cloud(&token);
    match tokio::time::timeout(std::time::Duration::from_secs(1), clear_now_playing).await {
      Ok(Err(e)) => log::warn!("failed to clear now-playing on exit: {}", e),
      Err(_) => log::warn!("clearing now-playing on exit timed out"),
      Ok(Ok(())) => {}
    }
  }

  driver.clear_presence();

  // Last, so the terminal restore and the exit HTTP calls overlap the
  // teardown the park started.
}

pub(super) async fn prepare_playback_restore(
  app: Arc<Mutex<App>>,
  session: crate::core::persisted_playback::PersistedPlayback,
  startup_behavior: StartupBehavior,
) -> impl std::future::Future<Output = ()> {
  async move {
    restore_playback_session(&app, session, startup_behavior).await;
  }
}

/// Resume a persisted playback session at launch.
///
/// Drives the source's start path and applies the saved position and the
/// play/pause decision. That decision follows `startup_behavior`:
/// `Play` forces playing, `Pause` forces paused, and `Continue` restores the
/// exact state the session had when it was saved.
///
/// A failed start (removed video, dead network, macOS local playback, missing
/// yt-dlp) publishes no session, so the resume step simply finds nothing and
/// no-ops — startup is never blocked or crashed by a stale session. Any variant
/// whose source feature is disabled in this build is a no-op.
#[allow(unused_variables)]
async fn restore_playback_session(
  app: &Arc<Mutex<App>>,
  session: crate::core::persisted_playback::PersistedPlayback,
  startup_behavior: StartupBehavior,
) {
  #[cfg(feature = "youtube")]
  use crate::core::persisted_playback::PersistedPlayback;

  #[cfg(feature = "audio-decode")]
  let resolve_paused = |saved_paused| restore_paused(startup_behavior, saved_paused);

  match session {
    #[cfg(feature = "youtube")]
    PersistedPlayback::YouTube {
      tracks,
      index,
      position_ms,
      paused,
      repeat,
      shuffle_on,
      shuffle,
    } => {
      let uris: Vec<String> = tracks.iter().filter_map(|t| t.uri.clone()).collect();
      if uris.is_empty() {
        return;
      }
      app.lock().await.track_table.tracks = tracks;
      crate::infra::youtube::dispatch::route_youtube_event(
        app,
        &IoEvent::StartPlayback(None, Some(uris), Some(index)),
      )
      .await;
      let mut guard = app.lock().await;
      if guard.youtube_playback.is_some() {
        guard.decoded_repeat = repeat;
        guard.decoded_shuffle = shuffle_on;
      }
      if let Some(s) = guard.youtube_playback.as_mut() {
        if position_ms > 0 {
          let _ = s.player.seek(Duration::from_millis(position_ms));
        }
        if resolve_paused(paused) {
          s.player.pause();
        }
        s.shuffle_backup = shuffle;
      }
    }
    // Any variant whose source feature is disabled in this build.
    #[allow(unreachable_patterns)]
    _ => {}
  }
}

#[cfg(feature = "audio-decode")]
fn restore_paused(behavior: StartupBehavior, saved_paused: bool) -> bool {
  match behavior {
    StartupBehavior::Play => false,
    StartupBehavior::Pause => true,
    StartupBehavior::Continue => saved_paused,
  }
}

/// Handle MPRIS events from external clients (media keys, playerctl, etc.)
/// Transport goes to the audible source; the rest is dispatched as IoEvents
#[cfg(all(feature = "mpris", target_os = "linux"))]
async fn handle_mpris_events(
  mut event_rx: tokio::sync::mpsc::UnboundedReceiver<mpris::MprisEvent>,
  mpris_manager: Arc<mpris::MprisManager>,
  app: Arc<Mutex<App>>,
) {
  use mpris::MprisEvent;

  while let Some(event) = event_rx.recv().await {
    if !app.lock().await.user_config.behavior.enable_media_keys {
      continue;
    }

    // A playing source owns the session: route transport through the same IoEvents the
    // keyboard uses, so media keys follow the audible source.
    #[cfg(feature = "audio-decode")]
    if route_decoded_mpris_event(&event, &app, &mpris_manager).await {
      continue;
    }

    match event {
      MprisEvent::PlayPause => {
        app.lock().await.toggle_playback();
      }
      MprisEvent::Play => {
        let mut app_lock = app.lock().await;
        app_lock.dispatch_transport(IoEvent::StartPlayback(None, None, None));
      }
      MprisEvent::Pause => {
        let mut app_lock = app.lock().await;
        app_lock.dispatch_transport(IoEvent::PausePlayback);
      }
      MprisEvent::Next => {
        app.lock().await.next_track();
      }
      MprisEvent::Previous => {
        app.lock().await.previous_track();
      }
      MprisEvent::Stop => {
        let mut app_lock = app.lock().await;
        app_lock.dispatch_transport(IoEvent::PausePlayback);
      }
      MprisEvent::Seek(offset_micros) => {
        // MPRIS sends relative offset in microseconds (can be negative for rewind)
        // Fallback: read current position from app, dispatch Seek IoEvent
        let mut app_lock = app.lock().await;
        let current_ms = app_lock.song_progress_ms as i64;
        let offset_ms = offset_micros / 1000;
        let new_position_ms = (current_ms + offset_ms).max(0) as u32;
        app_lock.song_progress_ms = new_position_ms as u128;
        app_lock.dispatch_transport(IoEvent::Seek(new_position_ms));
        drop(app_lock);
        mpris_manager.emit_seeked(new_position_ms as u64);
      }
      MprisEvent::SetPosition(position_micros) => {
        // MPRIS SetPosition sends absolute position in microseconds
        let new_position_ms = (position_micros / 1000).max(0) as u32;
        // Fallback: dispatch Seek IoEvent
        let mut app_lock = app.lock().await;
        app_lock.song_progress_ms = new_position_ms as u128;
        app_lock.dispatch_transport(IoEvent::Seek(new_position_ms));
        drop(app_lock);
        mpris_manager.emit_seeked(new_position_ms as u64);
      }
      // Nothing audible takes shuffle or repeat here: push the true value back so
      // the client's optimistic flip is corrected.
      MprisEvent::SetShuffle(_) => mpris_manager.set_shuffle(false),
      MprisEvent::SetLoopStatus(_) => mpris_manager.set_loop_status(mpris::LoopStatusEvent::None),
      MprisEvent::SetVolume(volume_percent) => {
        let mut app_lock = app.lock().await;
        app_lock.set_volume_percent(volume_percent);
      }
    }
  }
}

/// Route an MPRIS transport event through the standard dispatch path when any
/// decoded source (local file, Subsonic, internet radio, or YouTube) owns the
/// session.
///
/// Returns `true` if the event was consumed. Play/pause/next/previous/stop/seek map onto the
/// same `IoEvent`s the keyboard uses, so the control lands on whichever source is
/// actually audible.
/// Non-transport events (shuffle/loop) return `false` so existing behaviour is
/// preserved.
#[cfg(all(feature = "mpris", target_os = "linux", feature = "audio-decode"))]
async fn route_decoded_mpris_event(
  event: &mpris::MprisEvent,
  app: &Arc<Mutex<App>>,
  mpris_manager: &Arc<mpris::MprisManager>,
) -> bool {
  use mpris::MprisEvent;

  let mut app_lock = app.lock().await;

  // The native queue slot owns playback: shuffle/repeat mean nothing over an
  // explicit queue, whatever it suspended, so reject them here rather than in the
  // match below. The corrective
  // push matches what the snapshot reports for a queue slot, so the runner's
  // dedup cache converges instead of stranding the property.
  if app_lock.queue_owns_playback() {
    match event {
      MprisEvent::SetShuffle(_) => {
        drop(app_lock);
        mpris_manager.set_shuffle(false);
        return true;
      }
      MprisEvent::SetLoopStatus(_) => {
        drop(app_lock);
        mpris_manager.set_loop_status(mpris::LoopStatusEvent::None);
        return true;
      }
      _ => {}
    }
  }

  // Next and Previous are left to the caller, which runs `App::next_track` and
  // `App::previous_track` exactly as the keyboard does. Dispatching the raw IoEvent
  // here skipped the play queue, and a decoded claim with no player swallowed the event.
  if matches!(event, MprisEvent::Next | MprisEvent::Previous) {
    return false;
  }

  // Read the live source-player state up front, then drop the borrow so the
  // immutable read does not conflict with the `&mut self` dispatch calls below.
  // A decoded claim with no player (a start in flight, a lost output device)
  // consumes the event: nothing can serve it. Volume
  // still falls through to `set_volume_percent`, which is owner-aware.
  let Some(player) = app_lock.active_decoded_player() else {
    return !matches!(event, MprisEvent::SetVolume(_)) && app_lock.active_decoded_source();
  };
  let is_paused = app_lock.decoded_player_paused(player);
  let position_ms = player.position().as_millis() as i64;

  match event {
    MprisEvent::PlayPause => {
      if is_paused {
        app_lock.dispatch(IoEvent::StartPlayback(None, None, None));
      } else {
        app_lock.dispatch(IoEvent::PausePlayback);
      }
      true
    }
    MprisEvent::Play => {
      app_lock.dispatch(IoEvent::StartPlayback(None, None, None));
      true
    }
    MprisEvent::Pause | MprisEvent::Stop => {
      app_lock.dispatch(IoEvent::PausePlayback);
      true
    }
    MprisEvent::Next => {
      app_lock.dispatch(IoEvent::NextTrack);
      true
    }
    MprisEvent::Previous => {
      app_lock.dispatch(IoEvent::PreviousTrack);
      true
    }
    MprisEvent::Seek(offset_micros) => {
      let offset_ms = offset_micros / 1000;
      let new_position_ms = (position_ms + offset_ms).max(0) as u32;
      app_lock.dispatch(IoEvent::Seek(new_position_ms));
      drop(app_lock);
      mpris_manager.emit_seeked(new_position_ms as u64);
      true
    }
    MprisEvent::SetPosition(position_micros) => {
      let new_position_ms = (position_micros / 1000).max(0) as u32;
      app_lock.dispatch(IoEvent::Seek(new_position_ms));
      drop(app_lock);
      mpris_manager.emit_seeked(new_position_ms as u64);
      true
    }
    // Shuffle/repeat drive the player-global decoded state so an external
    // controller changes the audible source. A queueable source consumes them; the
    // sources that cannot honour them reject them (below) rather than falling
    // through.
    // Volume is handled by the top-level `set_volume_percent`.
    MprisEvent::SetShuffle(on) => {
      if app_lock.set_decoded_shuffle(*on) {
        drop(app_lock);
        mpris_manager.set_shuffle(*on);
      } else {
        // A decoded source owns playback but has no shuffle of its own: radio is
        // an endless stream, and the queue slot plays an explicit list over a
        // suspended context. Consume the event instead of falling through.
        // Push the true value back so the client's optimistic flip is corrected:
        // the runner re-pushes only when the snapshot *changes* against its own
        // cache, and it never sees this out-of-band write, so leaving the client
        // at the rejected value would strand the property there for the session.
        drop(app_lock);
        mpris_manager.set_shuffle(false);
      }
      true
    }
    MprisEvent::SetLoopStatus(status) => {
      use crate::infra::queue::RepeatMode;
      let mode = match status {
        mpris::LoopStatusEvent::None => RepeatMode::Off,
        mpris::LoopStatusEvent::Track => RepeatMode::Track,
        mpris::LoopStatusEvent::Playlist => RepeatMode::Context,
      };
      if app_lock.set_decoded_repeat(mode) {
        drop(app_lock);
        mpris_manager.set_loop_status(*status);
      } else {
        // Rejected for the same reason as `SetShuffle` above, and corrected back
        // to the `None` the snapshot reports for these sources.
        drop(app_lock);
        mpris_manager.set_loop_status(mpris::LoopStatusEvent::None);
      }
      true
    }
    MprisEvent::SetVolume(_) => false,
  }
}
