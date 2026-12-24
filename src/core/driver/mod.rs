//! The frontend-neutral scheduler ("the driver"): everything the app must do
//! on a timer, extracted from the terminal event loop so any frontend can run
//! playback correctly by calling [`Driver::tick`] at its tick rate.
//!
//! One tick advances playback state (`App::update_on_tick` plus the debounced
//! seek/volume/state flushes), syncs OS presence (Discord, MPRIS, window title), detects track changes (lyrics + cover
//! art), counts plays for the global song counter, auto-advances the native
//! queue and the decoded sources, persists the session, and feeds
//! the audio visualizer.
//!
//! What stays with the frontend, injected through [`TickEnv`] or kept at the
//! call site: the visualizer bar count (a function of frontend geometry), the
//! terminal image-protocol probe behind `TickEnv::cover_art_full_image_support`,
//! and the macOS `NSRunLoop` pump (the frontend owns the main thread).
//!
//! A frontend that stops ticking is a bug this module makes loud:
//! `App::playback_position_ms` reports stale once no tick has run for two
//! seconds, instead of leaving a silently frozen playbar.

mod plan;
mod presence;
#[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
mod viz_capture;

use crate::core::app::{App, RouteId};
#[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
use crate::infra::audio;
#[cfg(feature = "discord-rpc")]
use crate::infra::discord_rpc;
#[cfg(all(feature = "mpris", target_os = "linux"))]
use crate::infra::mpris;
use crate::infra::network::IoEvent;
#[cfg(feature = "scripting")]
use crate::infra::scripting::ScriptEngine;
#[cfg(feature = "scripting")]
use log::info;
use std::time::{Duration, Instant};

#[cfg(feature = "discord-rpc")]
pub type DiscordRpcHandle = Option<discord_rpc::DiscordRpcManager>;
#[cfg(not(feature = "discord-rpc"))]
pub type DiscordRpcHandle = Option<()>;

#[cfg(all(feature = "mpris", target_os = "linux"))]
pub type MprisHandle = Option<std::sync::Arc<mpris::MprisManager>>;
#[cfg(not(all(feature = "mpris", target_os = "linux")))]
pub type MprisHandle = Option<()>;

/// Identity of the currently-playing track, used by the shared track-change
/// detector to fire lyrics + cover-art fetches exactly once per track (rather
/// than every tick). Title + artists + album + duration distinguishes tracks
/// across every source without depending on a source-specific id.
type TrackIdentity = (String, Vec<String>, String, u32);

fn track_identity(snapshot: &crate::infra::media_metadata::PlaybackSnapshot) -> TrackIdentity {
  (
    snapshot.metadata.title.clone(),
    snapshot.metadata.artists.clone(),
    snapshot.metadata.album.clone(),
    snapshot.metadata.duration_ms,
  )
}

/// Fetch a track's lyrics, or publish "not found" at once when the user turned lyrics off.
fn request_track_lyrics(app: &mut App, title: String, artists: Vec<String>, duration_secs: f64) {
  app.desired_lyrics_identity = Some((title.clone(), artists.join(", ")));
  if app.user_config.behavior.enable_lyrics {
    app.dispatch(IoEvent::GetLyrics(title, artists, duration_secs));
  } else {
    app.set_lyrics(crate::core::app::LyricsStatus::NotFound, None, false);
    app
      .plugin_data_generations
      .bump(crate::core::app::PluginDataKind::Lyrics);
  }
}

/// Resolve what cover art to fetch for the track described by `snapshot`.
///
/// A source that can supply art (a YouTube thumbnail, for one) surfaces it
/// through `cover_fetch_url`. `None` means the current track has no art to show.
#[cfg(feature = "art-decode")]
fn cover_art_request_for(
  app: &App,
  snapshot: &crate::infra::media_metadata::PlaybackSnapshot,
) -> Option<crate::core::art::CoverArtRequest> {
  use crate::core::art::CoverArtRequest;

  crate::infra::media_metadata::cover_fetch_url(app, snapshot).map(CoverArtRequest::Url)
}

/// Per-tick inputs only the frontend can supply.
pub struct TickEnv {
  /// Wall-clock instant of this tick; injected so the driver's throttling
  /// decisions stay deterministic under test.
  pub now: Instant,
  /// What the frontend's visualizer reads from the capture, or `None` while
  /// no visualizer shows (which releases the capture).
  #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
  pub viz: Option<VizNeed>,
  /// Whether the frontend renders real pixels for cover art (the terminal
  /// image-protocol probe); false in a decode-only build, where art is
  /// fetched solely for the adaptive theme.
  #[cfg(feature = "art-decode")]
  pub cover_art_full_image_support: bool,
}

#[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VizNeed {
  /// cava's bands, as many as the frontend's geometry fits, into `App::spectrum_data`.
  Bars(usize),
  /// Only the capture: the frontend reads `Driver::recent_audio` or
  /// `Driver::spectrum` itself and closes a failed capture to try again; no
  /// status message.
  #[allow(dead_code)]
  Samples,
}

/// The scheduler's own state: everything that used to live as locals of the
/// terminal event loop, one instance per frontend session.
pub struct Driver {
  #[cfg(all(feature = "mpris", target_os = "linux"))]
  mpris_manager: MprisHandle,
  #[cfg(feature = "discord-rpc")]
  discord_rpc_manager: DiscordRpcHandle,
  #[cfg(feature = "scripting")]
  script_engine: Option<ScriptEngine>,
  #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
  audio_capture: viz_capture::VizCapture<audio::AudioCaptureManager>,
  /// Time since the system volume was last read (see `infra::audio::system_volume`).
  volume_poll_elapsed: std::time::Duration,
  #[cfg(feature = "discord-rpc")]
  discord_presence: presence::DiscordPresenceState,
  #[cfg(all(feature = "mpris", target_os = "linux"))]
  mpris_state: presence::MprisState,
  lb_track_key: Option<String>,
  lb_played_ms: u64,
  lb_scrobbled: bool,
  window_title: presence::WindowTitleState,
  /// Last track the shared detector fired lyrics for, so the lookup re-fires
  /// only on an actual track change rather than every tick.
  last_track_identity: Option<TrackIdentity>,
  /// Cache key (URL / file URI) of the cover art last requested, so the
  /// per-tick cover-art evaluation dispatches a fetch only when the resolved
  /// art changes.
  #[cfg(feature = "art-decode")]
  last_cover_art_key: Option<String>,
  /// Throttle state for `last_session.yml` (see `plan::session_persist_action`):
  /// `last_session_save` spaces the periodic writes; `session_was_present`
  /// lets a Some -> None transition (the queue ended) clear
  /// the file so a stale session is never resurrected.
  last_session_save: Option<Instant>,
  session_was_present: bool,
}

/// The startup route's data fetch.
fn fetch_startup_route(app: &mut App) {
  let route = app.get_current_route().id.clone();
  if route == RouteId::Stats {
    app.reload_stats()
  }
}

impl Driver {
  pub fn new(mpris_manager: MprisHandle, discord_rpc_manager: DiscordRpcHandle) -> Self {
    #[cfg(not(all(feature = "mpris", target_os = "linux")))]
    let _ = mpris_manager;
    #[cfg(not(feature = "discord-rpc"))]
    let _ = discord_rpc_manager;

    // The Lua VM (plus its HTTP client) is only constructed when the user
    // actually has script files; a zero-plugin install skips the engine — and
    // its per-tick `on_tick` dispatch — entirely.
    #[cfg(feature = "scripting")]
    let script_engine: Option<ScriptEngine> = {
      let config_dir = crate::core::user_config::default_app_config_dir();
      match config_dir {
        Some(config_dir) if ScriptEngine::has_user_scripts(&config_dir) => {
          match ScriptEngine::new() {
            Ok(mut engine) => {
              let loaded = engine.load_user_scripts(&config_dir);
              info!("loaded {loaded} lua plugin file(s)");
              Some(engine)
            }
            Err(e) => {
              log::error!("failed to initialize lua scripting engine: {e}");
              None
            }
          }
        }
        _ => {
          info!("no lua plugin files found; scripting engine not started");
          None
        }
      }
    };

    Driver {
      volume_poll_elapsed: std::time::Duration::MAX,
      #[cfg(all(feature = "mpris", target_os = "linux"))]
      mpris_manager,
      #[cfg(feature = "discord-rpc")]
      discord_rpc_manager,
      #[cfg(feature = "scripting")]
      script_engine,
      #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
      audio_capture: viz_capture::VizCapture::new(),
      #[cfg(feature = "discord-rpc")]
      discord_presence: presence::DiscordPresenceState::default(),
      #[cfg(all(feature = "mpris", target_os = "linux"))]
      mpris_state: presence::MprisState::default(),
      lb_track_key: None,
      lb_played_ms: 0,
      lb_scrobbled: false,
      window_title: presence::WindowTitleState::default(),
      last_track_identity: None,
      #[cfg(feature = "art-decode")]
      last_cover_art_key: None,
      last_session_save: None,
      session_was_present: false,
    }
  }

  /// One tick. The frontend calls this at its tick rate with the `App` lock
  /// held; everything slow (file I/O, network) is dispatched off-lock. Must
  /// run inside a Tokio runtime: session persistence goes through
  /// `tokio::task::spawn_blocking`, which panics without one.
  pub fn tick(&mut self, app: &mut App, elapsed: Duration, env: TickEnv) {
    app.update_on_tick(elapsed);

    self.volume_poll_elapsed = self.volume_poll_elapsed.saturating_add(elapsed);
    if self.volume_poll_elapsed >= crate::infra::audio::system_volume::poll_interval() {
      self.volume_poll_elapsed = std::time::Duration::ZERO;
      crate::infra::audio::system_volume::refresh_in_background();
    }
    app.apply_system_volume();

    app.flush_pending_source_seek();
    app.flush_state_save(false);

    #[cfg(feature = "scripting")]
    if let Some(engine) = self.script_engine.as_mut() {
      engine.on_tick(app);
    }

    #[cfg(feature = "discord-rpc")]
    if let Some(ref manager) = self.discord_rpc_manager {
      presence::update_discord_presence(manager, &mut self.discord_presence, app);
    }

    #[cfg(all(feature = "mpris", target_os = "linux"))]
    if let Some(ref mpris) = self.mpris_manager {
      presence::update_mpris_state(mpris, &mut self.mpris_state, app);
    }

    // Shared track-change detector. One place decides "the playing track
    // changed" off the source-agnostic snapshot, then drives BOTH lyrics
    // (every source) and cover art (cover-art feature) — so both light up
    // through a single path.
    let playing = {
      let snapshot = crate::infra::media_metadata::tracking_playback_snapshot(app);

      // Lyrics fire once per track (identity latch): their inputs — title,
      // artist, duration — ARE the identity, so they are correct at the
      // instant the identity changes.
      let identity = snapshot.as_ref().map(track_identity);
      let track_changed = identity != self.last_track_identity;
      if let Some(timer) = app.sleep_timer {
        if timer.is_due(env.now, track_changed && self.last_track_identity.is_some()) {
          app.sleep_timer = None;
          app.apply(crate::core::action::Action::Pause);
          app.set_status_message("Sleep timer ended", 5);
        }
      }
      if let Some(snap) = snapshot.as_ref() {
        let key = format!("{} — {}", snap.primary_artist(), snap.metadata.title);
        if self.lb_track_key.as_deref() != Some(key.as_str()) {
          self.lb_track_key = Some(key);
          self.lb_played_ms = 0;
          self.lb_scrobbled = false;
          if snap.is_playing {
            let helper = app.user_config.behavior.credential_command.clone();
            let (origin_url, music_service) =
              crate::infra::listenbrainz::origin_and_service_for_uri(snap.item_uri.as_deref());
            let mbid_key =
              crate::core::app::lb_track_key(&snap.primary_artist(), &snap.metadata.title);
            let recording_mbid = app.listenbrainz.known_mbids.get(&mbid_key).cloned();
            let now_payload = crate::infra::listenbrainz::PlayingNow {
              artist_name: snap.primary_artist(),
              track_name: snap.metadata.title.clone(),
              release_name: (!snap.metadata.album.is_empty()).then(|| snap.metadata.album.clone()),
              origin_url,
              music_service,
              recording_mbid,
            };
            spawn_listenbrainz_playing_now(helper, now_payload);
          }
        } else if snap.is_playing {
          self.lb_played_ms = self.lb_played_ms.saturating_add(elapsed.as_millis() as u64);
          let dur = u64::from(snap.metadata.duration_ms);
          if !self.lb_scrobbled
            && crate::infra::listenbrainz::should_submit_listen(self.lb_played_ms, dur)
          {
            self.lb_scrobbled = true;
            let helper = app.user_config.behavior.credential_command.clone();
            let (origin_url, music_service) =
              crate::infra::listenbrainz::origin_and_service_for_uri(snap.item_uri.as_deref());
            let mbid_key =
              crate::core::app::lb_track_key(&snap.primary_artist(), &snap.metadata.title);
            let recording_mbid = app.listenbrainz.known_mbids.get(&mbid_key).cloned();
            let listen = crate::infra::listenbrainz::QueuedListen {
              listened_at: chrono::Utc::now().timestamp(),
              artist_name: snap.primary_artist(),
              track_name: snap.metadata.title.clone(),
              release_name: (!snap.metadata.album.is_empty()).then(|| snap.metadata.album.clone()),
              origin_url,
              music_service,
              recording_mbid,
            };
            spawn_listenbrainz_scrobble(helper, listen);
          }
        }
      } else {
        self.lb_track_key = None;
        self.lb_played_ms = 0;
        self.lb_scrobbled = false;
      }
      if track_changed {
        self.last_track_identity = identity;
        app.view.lyrics_view.reset();
        match snapshot.as_ref() {
          Some(snapshot) => {
            // LRCLIB lookup by title + artist + duration. Source agnostic;
            // radio (duration 0) simply resolves to "not found".
            {
              let title = snapshot.metadata.title.clone();
              // The identity latch keys on the joined display credit, but the
              // LRCLIB lookup needs the structured artist list so it can fall
              // back to the primary artist alone for collaborations (#410).
              let artists = snapshot.metadata.artists.clone();
              request_track_lyrics(
                app,
                title,
                artists,
                snapshot.metadata.duration_ms as f64 / 1000.0,
              );
            }
          }
          None => {
            app.desired_lyrics_identity = None;
            // Nothing is playing: reset so no stale lyrics linger.
            app.set_lyrics(crate::core::app::LyricsStatus::NotStarted, None, false);
            app
              .plugin_data_generations
              .bump(crate::core::app::PluginDataKind::Lyrics);
          }
        }
      }

      // Cover art is re-evaluated EVERY tick against the desired image key,
      // NOT latched to the identity change. A snapshot's `image_url` can catch
      // up after the identity flips, so an identity-latched fetch would fire
      // once with the previous track's URL (or none) and never see the real
      // one, leaving the art stuck or missing until restart. Comparing against
      // `last_cover_art_key` keeps this a no-op on quiet ticks and fires
      // exactly once whenever the resolved art actually changes.
      #[cfg(feature = "art-decode")]
      {
        use crate::core::art::CoverArtStatus;
        let enabled = app
          .user_config
          .needs_cover_art(env.cover_art_full_image_support);
        let desired = if enabled {
          snapshot
            .as_ref()
            .and_then(|snapshot| cover_art_request_for(app, snapshot))
        } else {
          None
        };
        // A Bandcamp or SoundCloud track with no cover anywhere gets one lookup; its answer lands
        // in the per-URI record, which the next tick's cover request reads.
        if enabled && desired.is_none() {
          if let Some(uri) = snapshot.as_ref().and_then(|s| s.item_uri.as_deref()) {
            app.request_track_art(uri);
          }
        }
        match plan::cover_art_action(
          desired.as_ref().map(|request| request.key()),
          self.last_cover_art_key.as_deref(),
          app.cover_art.available(),
          enabled,
          snapshot.is_some(),
        ) {
          plan::CoverArtAction::Fetch => {
            let request = desired.expect("Fetch is only planned with a desired request");
            app.desired_cover_art_key = Some(request.key().to_string());
            self.last_cover_art_key = Some(request.key().to_string());
            // Keep the previous image on screen until the new one
            // resolves (smooth swap); the fetch runs off-lock.
            app.cover_art.status = CoverArtStatus::Loading;
            app.dispatch(IoEvent::FetchCoverArt(request));
          }
          plan::CoverArtAction::Keep => {
            app.desired_cover_art_key = desired.map(|request| request.key().to_string());
          }
          plan::CoverArtAction::Drop { clear, status } => {
            app.desired_cover_art_key = None;
            self.last_cover_art_key = None;
            // No art to show (radio, art disabled, nothing playing): drop
            // any stale image once, so the pane shows the placeholder.
            if clear {
              app.clear_cover_art();
            }
            app.cover_art.status = status;
          }
        }
      }

      snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.is_playing)
    };

    // Output device lost mid-track (Bluetooth headphones disconnected, a USB
    // DAC unplugged). cpal pauses the stream and reports it, after which no
    // audio callback runs again: `LocalPlayer` then refuses the transport calls
    // that would wait on one, so nothing hangs, but the session sits silent and
    // still looks like it is playing (`is_finished` stays false — the source is
    // queued on a sink that will never drain it). That is why this runs before
    // every advance block below: a dead device must not read as end-of-track.
    //
    // Rebuild the output on the new default device (with retries: a Bluetooth
    // output takes seconds to come back) and restage the track there, at the
    // position it stopped. Whether it stays paused depends on which of the
    // two shapes this was: cpal reporting the device *removed* (headphones
    // out) pauses, like macOS itself does — nobody wants the music jumping to
    // the laptop speakers. A default that merely moved (headphones *in*) keeps
    // whatever play/pause state the session had. The seek and the pause ride
    // on the session as `resume_at`, applied by the path that stages the
    // track, never as events queued behind it.
    #[cfg(feature = "audio-decode-queue")]
    macro_rules! decoded_device_recovery {
      ($app:ident, $playback:ident) => {
        // Not while the queue owns the sink: the session below is suspended, and
        // its player is the *same* handle the queue slot is using (see
        // `suspended_context_player`). The queue branch further down recovers it.
        if !$app.queue_owns_playback()
          && $app
            .$playback
            .as_ref()
            .is_some_and(|s| s.player.device_lost())
        {
          use crate::infra::audio::Reopen;
          // Read before the reopen: it swaps in a fresh sink that is paused,
          // empty, and reports no removal. A change already in flight stages a
          // different track, so its position is the top.
          let (position_ms, paused) = $app.$playback.as_ref().map_or((0, false), |s| {
            (
              if s.advancing {
                0
              } else {
                s.player.position().as_millis() as u64
              },
              s.player.device_removed() || $app.decoded_player_paused(&s.player),
            )
          });
          match $app.$playback.as_ref().map(|s| s.player.recover_device()) {
            Some(Reopen::Reopened) => {
              // The fresh sink is empty, so `is_finished()` is true from here
              // on: hold the advance latch or the block below would read that
              // as end-of-track and skip a song while the replay is in flight.
              if let Some(s) = $app.$playback.as_mut() {
                s.advancing = true;
                s.resume_at = Some(crate::infra::queue::ResumePoint {
                  position_ms,
                  paused,
                });
              }
              $app.dispatch_decoded_followup(IoEvent::ReplayCurrentTrack);
              $app.set_status_message(
                if paused {
                  $app.strings().status.app.audio_device_paused
                } else {
                  $app.strings().status.app.audio_device_moved
                },
                8,
              );
            }
            Some(Reopen::Retrying) => {
              $app.set_status_message($app.strings().status.app.audio_device_waiting, 8);
            }
            Some(Reopen::GaveUp) => {
              $app.$playback = None;
              $app.set_status_message($app.strings().status.infra.audio_disconnected, 8);
            }
            Some(Reopen::Waiting) | None => {}
          }
        }
      };
    }
    #[cfg(feature = "youtube")]
    decoded_device_recovery!(app, youtube_playback);

    // Radio has no track to restage: a station is an infinite stream with no
    // position, and pausing one only stalls its ring buffer. Drop the session
    // and say so, rather than leave a dead player behind the playbar.

    // The native queue slot's own sink. There is no "replay this queued item"
    // event, so recovery here reopens the device and lets the advance block
    // below take it from the top of the next item: the interrupted queued track
    // is skipped rather than restaged. Same split as the context path above:
    // a removal clears the slot's desired play state, which every path that
    // stages the next item (and the suspended context's resume) reads, so the
    // queue does not play out loud on a device the user just left.
    #[cfg(feature = "audio-decode-queue")]
    {
      use crate::infra::audio::Reopen;
      use crate::infra::queue::QueueNowPlaying;
      let lost = match app.queue_now.as_ref() {
        Some(QueueNowPlaying::Decoded(d)) if d.player.device_lost() => Some((
          std::sync::Arc::clone(&d.player),
          d.player.device_removed() || d.player.is_paused(),
        )),
        _ => None,
      };
      if let Some((player, paused)) = lost {
        match player.recover_device() {
          Reopen::Reopened => {
            if paused {
              app.queue_slot_desired_playing = false;
            }
            app.set_status_message(
              if paused {
                app.strings().status.app.audio_device_paused
              } else {
                app.strings().status.app.audio_device_moved
              },
              8,
            );
          }
          Reopen::Retrying => {
            app.set_status_message(app.strings().status.app.audio_device_waiting, 8);
          }
          // No device to play on. Hand the slot to the same teardown a drained
          // queue uses: clearing `queue_now` here would strand the suspended
          // context (latched `advancing`) and the remaining queued items.
          Reopen::GaveUp => {
            if paused {
              app.queue_slot_desired_playing = false;
            }
            app.dispatch_decoded_followup(IoEvent::FinishNativeQueue);
            app.set_status_message(app.strings().status.infra.audio_disconnected, 8);
          }
          Reopen::Waiting => {}
        }
      }
    }

    // Native queue slot: when the queued track finishes, advance the queue
    // (play the next queued item, or resume the suspended context). Runs
    // before the per-source blocks so it takes precedence over them.
    #[cfg(feature = "audio-decode-queue")]
    {
      use crate::infra::queue::QueueNowPlaying;
      let mut failed: Option<(String, String)> = None;
      let advance = match app.queue_now.as_mut() {
        Some(QueueNowPlaying::Decoded(d))
          if plan::native_queue_advance_due(d.player.is_finished(), d.advancing) =>
        {
          d.advancing = true; // atomic check-and-set: one dispatch only
                              // A stream mpv could not play ends at once: say why before the next track starts.
          failed = d
            .player
            .take_load_error()
            .map(|reason| (d.track.name.clone(), reason));
          true
        }
        _ => false,
      };
      if let Some((name, reason)) = failed {
        log::warn!("playback: {name} could not be played: {reason}");
        let message = format!("Skipped {name}: {reason}");
        app.set_last_playback_error(Some(message.clone()));
        app.set_error_status_message(message, 8);
      }
      if advance {
        app.dispatch_decoded_followup(IoEvent::AdvanceNativeQueue);
      }
    }

    // Auto-queue refill. Dispatch only: this path holds `&mut App`, so the
    // brain call itself must happen on the detached service lane. The
    // generation goes along for the ride so a refill the user has since
    // abandoned (DJ off, vibe shift, source change) can be dropped when it
    // lands instead of queueing tracks for a session that is gone.

    // Decoded-source auto-advance, one macro invocation per source (the
    // blocks are identical except for which `*_playback` session and queue
    // field they read). Each session reads its progress live from the
    // player at render time; the only state self-managed here is
    // end-of-track. When the sink drains and no track change is already in
    // flight (`!advancing`), `plan::decoded_advance` picks the move: advance /
    // replay (repeat-one) / suspend to the native queue / tear down.
    //
    // Decide under one borrow, then act after the borrow ends. `advancing`
    // is set *synchronously here* (atomic check-and-set, before
    // dispatching) because the sink stays empty for the whole decode — or,
    // for Subsonic/YouTube, multi-second download — window; without it the
    // next tick would re-dispatch and skip several tracks per advance.
    #[cfg(feature = "audio-decode-queue")]
    macro_rules! decoded_auto_advance {
      ($app:ident, $playback:ident, $queue:ident) => {
        if !$app.queue_owns_playback() {
          use crate::infra::queue::next_index;
          let queue_len = $app.native_queue.len();
          let repeat = $app.decoded_repeat;
          // The play queue owns the playback: a track that ended moves to its next item,
          // through the same path as Next (advance, then refill).
          let takes_end = $app.$playback.as_ref().is_some_and(|s| {
            plan::play_queue_takes_track_end(
              $app.play_queue_owns_playback(),
              s.player.is_finished(),
              s.advancing,
              repeat,
            )
          });
          if takes_end {
            if let Some(s) = $app.$playback.as_mut() {
              s.advancing = true; // atomic check-and-set: one hand-over only
            }
            $app.next_track();
          }
          let advance = if takes_end {
            None
          } else {
            $app.$playback.as_ref().map(|s| {
              plan::decoded_advance(
                s.player.is_finished(),
                s.advancing,
                next_index(s.index, s.$queue.len()).is_some(),
                queue_len,
                repeat,
              )
            })
          };
          match advance {
            Some(plan::DecodedAdvance::Dispatch { replay }) => {
              if let Some(s) = $app.$playback.as_mut() {
                s.advancing = true; // atomic check-and-set: one dispatch only
              }
              $app.dispatch_decoded_followup(if replay {
                IoEvent::ReplayCurrentTrack
              } else {
                IoEvent::NextTrack
              });
            }
            Some(plan::DecodedAdvance::SuspendToQueue) => {
              // End-of-track handoff: under Repeat One the context resumes
              // the same track, so a queued song can't consume the repeat.
              $app.suspend_active_decoded_context_for_skip(
                crate::infra::queue::SuspendCause::AutoAdvance,
              );
              $app.dispatch_decoded_followup(IoEvent::AdvanceNativeQueue);
            }
            Some(plan::DecodedAdvance::Teardown) => {
              $app.$playback = None;
              $app.release_decoded_sink_claim();
            }
            Some(plan::DecodedAdvance::None) | None => {}
          }
        }
      };
    }
    #[cfg(feature = "youtube")]
    decoded_auto_advance!(app, youtube_playback, tracks);

    // Apply any shuffle toggle that was deferred while a track change was in
    // flight, now that the advance may have committed (a cheap no-op when the
    // queue order already matches the decoded shuffle state).
    #[cfg(feature = "audio-decode-queue")]
    app.reconcile_decoded_shuffle();

    // A radio session is published after its decoder is attached. An empty
    // sink then means the stream ended, unless the pump is retuning it.

    // A decoded source owns the sink while its `*_playback` is
    // `Some`. Drive `song_progress_ms` from its live player.
    #[allow(unused_mut)]
    let mut source_owns_playback = false;
    // The native queue slot owns the sink when playing a decoded track; read
    // progress from its player first (it may share the suspended context's
    // player, in which case a per-source block below reads the same value).
    #[cfg(feature = "audio-decode-queue")]
    if let Some(crate::infra::queue::QueueNowPlaying::Decoded(d)) = app.queue_now.as_ref() {
      source_owns_playback = true;
      app.song_progress_ms = d.player.position().as_millis();
    }
    #[cfg(feature = "youtube")]
    if let Some(youtube) = app.youtube_playback.as_ref() {
      source_owns_playback = true;
      let position_ms = youtube.player.position().as_millis();
      app.song_progress_ms = position_ms;
    }

    // Persist the active session so it resumes on next launch.
    // Throttled to avoid churning the file every tick; a Some -> None
    // transition (the queue ended) clears it instead.
    let has_session = app.has_persistable_session();
    match plan::session_persist_action(
      has_session,
      self.session_was_present,
      self.last_session_save,
      env.now,
    ) {
      plan::SessionPersist::Save => {
        self.last_session_save = Some(env.now);
        // Snapshot (clones the queue) only when a save is actually due,
        // not on every tick.
        if let Some(session) = app.current_persisted_session() {
          // Fire-and-forget on the blocking pool: file I/O never blocks the
          // UI tick, and a dropped handle still runs to completion.
          tokio::task::spawn_blocking(move || {
            if let Ok(path) = crate::core::persisted_playback::default_session_path() {
              if let Err(e) = crate::core::persisted_playback::save(&path, &session) {
                log::warn!("[session] failed to persist playback session: {e}");
              }
            }
          });
        }
      }
      plan::SessionPersist::Clear => {
        self.last_session_save = None;
        tokio::task::spawn_blocking(|| {
          if let Ok(path) = crate::core::persisted_playback::default_session_path() {
            if let Err(e) = crate::core::persisted_playback::clear(&path) {
              log::warn!("[session] failed to clear playback session: {e}");
            }
          }
        });
      }
      plan::SessionPersist::None => {}
    }
    self.session_was_present = has_session;

    // Only the native position below reads the flag.
    let _ = source_owns_playback;
    app.note_playing(playing);

    #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
    match env.viz {
      Some(need) => {
        // Built at the count we are about to ask for, so the first frame
        // does not immediately throw the fresh cavacore plan away. Samples
        // start at the smallest plan; `Driver::spectrum` sizes it later.
        let desired_bars = match need {
          VizNeed::Bars(bars) => bars,
          VizNeed::Samples => 2,
        };
        // A frontend that reads samples retries a failed capture by itself, quietly.
        let report = matches!(need, VizNeed::Bars(_));
        let capture = self.audio_capture.poll(app, report, move || {
          audio::AudioCaptureManager::new(desired_bars)
        });
        match capture {
          Some(capture) => {
            if let VizNeed::Bars(bars) = need {
              if let Some(spectrum) = capture.get_spectrum(bars) {
                app.spectrum_data = Some(spectrum);
              }
            }
            // Kept outside the spectrum arm: a dead stream must drop the
            // "Capturing audio" status instead of freezing it on.
            app.audio_capture_active = capture.is_active();
          }
          None => app.audio_capture_active = false,
        }
      }
      None => {
        if self.audio_capture.close() {
          app.audio_capture_active = false;
          app.spectrum_data = None;
        }
      }
    }

    app.note_display_changes();
  }

  /// The open capture's newest tenth of a second, for `VizNeed::Samples`.
  #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
  #[allow(dead_code)]
  pub fn recent_audio(&self) -> Option<audio::RecentAudio> {
    self.audio_capture.current()?.recent_audio()
  }

  /// cava's next frame from the open capture at `bars` bands, for a frontend
  /// that asked for `VizNeed::Samples` and draws the terminal's styles.
  #[cfg(any(feature = "audio-viz", feature = "audio-viz-cpal"))]
  #[allow(dead_code)]
  pub fn spectrum(&self, bars: usize) -> Option<audio::SpectrumData> {
    self.audio_capture.current()?.get_spectrum(bars)
  }

  /// The one-shot startup dispatch, fired by the frontend right after its
  /// first frame: the startup route's data and the persisted active source's
  /// sidebar data.
  pub fn dispatch_startup(&mut self, app: &mut App) {
    // startup_route seeds the nav stack directly (App::new), bypassing the
    // handlers that normally fetch a screen's data on navigation — kick
    // off that fetch here or the screen renders empty until re-entered.
    // (Home needs nothing extra.)
    fetch_startup_route(app);
    // A persisted active source needs its sidebar data loaded
    // too (all of these are inert no-ops when the feature is off).
    app.load_source_sidebar(app.active_source);

    #[cfg(feature = "scripting")]
    if let Some(engine) = self.script_engine.as_mut() {
      engine.on_start(app);
    }
  }

  /// Run any plugin commands a keypress queued; the frontend calls this after
  /// each key event. No-op without the `scripting` feature.
  pub fn run_pending_script_commands(&mut self, app: &mut App) {
    #[cfg(feature = "scripting")]
    if let Some(engine) = self.script_engine.as_mut() {
      engine.run_pending_commands(app);
    }
    #[cfg(not(feature = "scripting"))]
    let _ = app;
  }

  /// The window title the frontend should apply now, or `None` when it is
  /// unchanged. Called once per frame (cheaper than a tick, and a title
  /// change should not wait for one).
  pub fn next_window_title(&mut self, app: &App) -> Option<String> {
    presence::next_window_title(&mut self.window_title, app)
  }

  /// On teardown: the default title to restore if this session changed it.
  pub fn window_title_reset(&mut self) -> Option<&'static str> {
    presence::window_title_reset(&mut self.window_title)
  }

  /// The scripting quit hook. No-op without the `scripting` feature.
  pub fn on_quit(&mut self, app: &mut App) {
    #[cfg(feature = "scripting")]
    if let Some(engine) = self.script_engine.as_mut() {
      engine.on_quit(app);
    }
    #[cfg(not(feature = "scripting"))]
    let _ = app;
  }

  /// Clear any published rich presence on the way out.
  pub fn clear_presence(&self) {
    #[cfg(feature = "discord-rpc")]
    if let Some(ref manager) = self.discord_rpc_manager {
      manager.clear();
    }
  }
}

fn spawn_listenbrainz_playing_now(
  helper_command: String,
  now: crate::infra::listenbrainz::PlayingNow,
) {
  let Ok(handle) = tokio::runtime::Handle::try_current() else {
    return;
  };
  handle.spawn(async move {
    let token = tokio::task::spawn_blocking(move || {
      let env_val = std::env::var(crate::infra::listenbrainz::LISTENBRAINZ_TOKEN_ENV).ok();
      crate::infra::listenbrainz::resolve_token_with(env_val.as_deref(), &helper_command)
    })
    .await
    .ok()
    .flatten();
    if let Some(token) = token {
      let base = crate::infra::listenbrainz::base_url_with(
        std::env::var(crate::infra::listenbrainz::LISTENBRAINZ_BASE_URL_ENV)
          .ok()
          .as_deref(),
      );
      let client = crate::infra::listenbrainz::ListenBrainzClient::new(base, token);
      if let Err(err) = client.submit_playing_now(&now).await {
        log::debug!("[listenbrainz] playing_now failed: {err:#}");
      }
    }
  });
}

fn spawn_listenbrainz_scrobble(
  helper_command: String,
  listen: crate::infra::listenbrainz::QueuedListen,
) {
  let Ok(handle) = tokio::runtime::Handle::try_current() else {
    return;
  };
  handle.spawn(async move {
    let queue_path = crate::core::paths::app_state_dir().map(|d| d.join("listenbrainz_queue.json"));
    let token = tokio::task::spawn_blocking(move || {
      let env_val = std::env::var(crate::infra::listenbrainz::LISTENBRAINZ_TOKEN_ENV).ok();
      crate::infra::listenbrainz::resolve_token_with(env_val.as_deref(), &helper_command)
    })
    .await
    .ok()
    .flatten();
    let Some(token) = token else {
      return;
    };
    let base = crate::infra::listenbrainz::base_url_with(
      std::env::var(crate::infra::listenbrainz::LISTENBRAINZ_BASE_URL_ENV)
        .ok()
        .as_deref(),
    );
    let client = crate::infra::listenbrainz::ListenBrainzClient::new(base, token);
    let mut queue = queue_path
      .as_deref()
      .and_then(|p| crate::infra::listenbrainz::OfflineQueue::load(p).ok())
      .unwrap_or_default();
    queue.enqueue(listen);
    if let Err(err) = client.flush_offline_queue(&mut queue, 25).await {
      log::debug!("[listenbrainz] queued listen offline: {err:#}");
    }
    if let Some(path) = queue_path.as_deref() {
      if queue.is_empty() {
        let _ = std::fs::remove_file(path);
      } else {
        let _ = queue.save(path);
      }
    }
  });
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::ActiveBlock;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::{channel, Receiver};

  fn app_on(route: RouteId, block: ActiveBlock) -> (App, Receiver<IoEvent>) {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.push_navigation_stack(route, block);
    (app, rx)
  }

  #[test]
  fn a_track_change_fetches_lyrics_when_lyrics_are_on() {
    let (mut app, rx) = app_on(RouteId::Home, ActiveBlock::Home);

    request_track_lyrics(&mut app, "One".into(), vec!["Two".into()], 180.0);

    assert!(matches!(rx.try_recv(), Ok(IoEvent::GetLyrics(..))));
  }

  #[test]
  fn a_track_change_sends_no_lyrics_request_when_lyrics_are_off() {
    let (mut app, rx) = app_on(RouteId::Home, ActiveBlock::Home);
    app.user_config.behavior.enable_lyrics = false;

    request_track_lyrics(&mut app, "One".into(), vec!["Two".into()], 180.0);

    assert!(rx.try_recv().is_err());
    assert_eq!(
      app.lyrics_status(),
      crate::core::app::LyricsStatus::NotFound
    );
    assert_eq!(
      app.desired_lyrics_identity,
      Some(("One".to_string(), "Two".to_string()))
    );
  }

  #[test]
  fn the_stats_startup_route_loads_without_a_session() {
    let (mut app, rx) = app_on(RouteId::Stats, ActiveBlock::Stats);

    fetch_startup_route(&mut app);

    assert!(app.stats_loading());
    assert!(rx
      .try_iter()
      .any(|event| matches!(event, IoEvent::LoadListeningStats(_))));
  }
}
