//! Native queue playback routing.
//!
//! [`route_queue_event`] is wired **first** in the runtime IoEvent pump (before
//! the per-source dispatchers). It owns [`IoEvent::AdvanceNativeQueue`] and the
//! transport controls for the queue slot's player, and it relinquishes the queue
//! slot when the user starts an unrelated playback.
//!
//! Compiled unconditionally; the decoded-playback bodies are gated per source
//! feature. In a slim build the engine reduces to "skip every item with a
//! `not available in this build` status" — correct, and enough for the pump to
//! stay one shape across builds.

use std::sync::Arc;

use tokio::sync::{Mutex, MutexGuard};

use crate::core::app::App;
use crate::core::plugin_api::TrackInfo;
#[cfg(feature = "audio-decode-queue")]
use crate::core::queue::QueueItemSource;
use crate::core::queue::{queue_item_source, source_available, source_label};
#[cfg(feature = "audio-decode-queue")]
use crate::core::source::Source;
use crate::infra::network::IoEvent;
use crate::infra::queue::QueueEnd;

// The decoded queue slot exists only for the sources that own a finite track
// list; internet radio enables `audio-decode` but is never queueable.
#[cfg(feature = "audio-decode-queue")]
use crate::infra::audio::LocalPlayer;
#[cfg(feature = "audio-decode-queue")]
use std::time::Duration;

/// Intercept queue-owned events before the per-source dispatchers.
///
/// Returns `true` when the event was consumed and must **not** be forwarded,
/// `false` to let the normal dispatch run. [`IoEvent::StartPlayback`] variants
/// return `false` (the per-source teardowns/starts still run) but first clear
/// the queue slot so a new play cleanly takes over.
pub async fn route_queue_event(app: &Arc<Mutex<App>>, event: &IoEvent) -> bool {
  let guard = app.lock().await;
  #[cfg(feature = "queue-download")]
  if let IoEvent::AdvanceNativeQueueAfterFetchFailure(fetch_id) = event {
    use crate::infra::queue::QueueNowPlaying;
    // A skip may have been queued before the failure was reported. Check the
    // slot again under the same lock that removes the next item.
    if matches!(
      guard.queue_now.as_ref(),
      Some(QueueNowPlaying::Decoded(slot)) if slot.fetch_id == *fetch_id
    ) {
      advance_native_queue(app, guard).await;
    }
    return true;
  }
  // Music owns playback: the queue slot was cleared by the claim, and an
  // advance must not start a second player under it.
  if let IoEvent::AdvanceNativeQueue = event {
    advance_native_queue(app, guard).await;
    return true;
  }
  drop(guard);

  // The slot is done, with the rest of the queue left where it is: the driver's
  // tick sends this when the slot's device died and would not reopen.
  if let IoEvent::FinishNativeQueue = event {
    resume_or_finish(app, QueueEnd::DeviceLost).await;
    return true;
  }

  // Repeat has no meaning for the queue slot, which plays an explicit list over
  // a suspended context. Consume it so a plugin's request never cycles repeat
  // on the user's real Spotify device with nothing on screen to show for it;
  // the keyboard and MPRIS paths already refuse (#376).
  if let IoEvent::Repeat(_) = event {
    let mut guard = app.lock().await;
    if guard.queue_owns_playback() {
      {
        let strings = guard.strings();
        guard.set_status_message(strings.status.infra.queue_repeat_unsupported, 2)
      };
      return true;
    }
  }

  // Shuffle likewise. The keyboard and the Action path refuse inside
  // `App::shuffle`, but the deferred streaming startup and the MPRIS fallback
  // dispatch this straight at the pump, where it would reach spirc over the
  // suspended context.
  if let IoEvent::Shuffle(_) = event {
    let mut guard = app.lock().await;
    if guard.queue_owns_playback() {
      {
        let strings = guard.strings();
        guard.set_status_message(strings.status.infra.queue_shuffle_unsupported, 2)
      };
      return true;
    }
  }

  // Transport for the queue slot's own player (Pause / Seek / Volume / Next /
  // bare-resume). Only meaningful when a decoded queued track owns the sink;
  // compiles out entirely without a queueable decoded source.
  #[cfg(feature = "audio-decode-queue")]
  if let Some(handled) = route_queue_transport(app, event).await {
    return handled;
  }

  // A replay is the press it replays: a live explicit replay relinquishes the
  // queue slot exactly like a `StartPlayback`, so a slot published before it
  // cannot reload the queued track over the playlist. A dead replay leaves the
  // slot playing; the source routers apply the same rule.

  // An explicit new-playback start relinquishes the queue slot (keeping the
  // queued items) so the per-source teardowns/starts run against a clean state.
  if matches!(
    event,
    IoEvent::StartPlayback(Some(_), _, _) | IoEvent::StartPlayback(_, Some(_), _)
  ) {
    clear_queue_playback(app).await;
  }
  false
}

/// Transport controls for the queue slot's player, when a decoded queued track
/// owns the sink. Returns `Some(true)` when consumed, `None` when this event is
/// not a queue-slot transport control (so the caller falls through).
#[cfg(feature = "audio-decode-queue")]
async fn route_queue_transport(app: &Arc<Mutex<App>>, event: &IoEvent) -> Option<bool> {
  let player = {
    let guard = app.lock().await;
    guard.queue_now_decoded_player().map(Arc::clone)
  }?;
  match event {
    IoEvent::PausePlayback => {
      player.pause();
      app.lock().await.queue_slot_desired_playing = false;
      Some(true)
    }
    // Bare "resume current" while the queue owns playback resumes the queue slot.
    IoEvent::StartPlayback(None, None, None) => {
      player.resume();
      app.lock().await.queue_slot_desired_playing = true;
      Some(true)
    }
    // A replay of a bare resume is the same press: it resumes the slot too.
    // A dead replay leaves the slot as it is, like the Spotify arm below.
    IoEvent::Seek(position_ms) => {
      let _ = player.seek(Duration::from_millis(*position_ms as u64));
      Some(true)
    }
    IoEvent::ChangeVolume(volume) => {
      player.set_volume(*volume);
      let mut app = app.lock().await;
      app.runtime_state.volume_percent = *volume;
      app.schedule_state_save(crate::core::state::PersistedRuntimeState::volume_percent(
        *volume,
      ));
      Some(true)
    }
    // Skip the queued track: advance to the next queued item (or resume). A
    // skip while paused plays the next item, like the Spotify slot.
    IoEvent::NextTrack => {
      drop(player);
      let mut guard = app.lock().await;
      guard.queue_slot_desired_playing = true;
      advance_native_queue(app, guard).await;
      Some(true)
    }
    // A forward-only queue has no "previous"; restart the current queued track.
    IoEvent::PreviousTrack | IoEvent::ForcePreviousTrack => {
      let _ = player.seek(Duration::from_millis(0));
      Some(true)
    }
    _ => None,
  }
}

/// Drop the queue slot (stopping its player) and forget any suspended context,
/// but keep the queued items. Called when the user starts an unrelated playback.
async fn clear_queue_playback(app: &Arc<Mutex<App>>) {
  #[cfg(feature = "audio-decode-queue")]
  {
    let player = {
      let mut guard = app.lock().await;
      guard.queue_suspended = None;
      // The slot's desired play state belongs to the episode that just ended.
      guard.queue_slot_desired_playing = true;
      guard.take_queue_now_decoded_player()
    };
    if let Some(player) = player {
      player.stop();
    }
  }
  // No queueable source at all (includes a radio-only build): there is no queue
  // slot to clear, and `queue_suspended` is only ever set by a source that can
  // be suspended *under* the queue.
  #[cfg(not(feature = "queue"))]
  {
    let _ = app;
  }
}

// ---------------------------------------------------------------------------
// Advance
// ---------------------------------------------------------------------------

/// Pop the head of the native queue and play it, skipping unplayable items with
/// a status message (bounded by the queue length — never unbounded recursion).
/// When the queue drains, resume the suspended context (or finish).
async fn advance_native_queue<'a>(app: &'a Arc<Mutex<App>>, mut guard: MutexGuard<'a, App>) {
  // One mix per drain: if the mix's tracks all fail to play, the drain ends
  // as it would without autoplay.
  let mut mix_tried = false;
  loop {
    while !guard.native_queue.is_empty() {
      let track = guard.native_queue.remove(0);
      drop(guard);
      if try_play_queued(app, &track).await {
        return; // now playing this track
      }
      guard = app.lock().await;
    }
    // A suspended context resumes on drain, so a mix only follows a queue that
    // ran on its own.
    // The play queue (picks, or a Home mix) supplies the next track when it has one; a
    // mix from the listen history follows only with mix autoplay on.
    let queue_wanted = !mix_tried && guard.queue_suspended.is_none() && guard.play_queue_has_next();
    let mix_wanted =
      !mix_tried && guard.user_config.behavior.mix_autoplay && guard.queue_suspended.is_none();
    if !(queue_wanted || mix_wanted) {
      break;
    }
    mix_tried = true;
    drop(guard);
    let added = mix_into_queue(app).await;
    guard = app.lock().await;
    if added == 0 {
      break;
    }
  }
  drop(guard);
  resume_or_finish(app, QueueEnd::Drained).await;
}

/// Adds an autoplay mix to the native queue. Returns how many tracks it added.
#[cfg(feature = "youtube")]
async fn mix_into_queue(app: &Arc<Mutex<App>>) -> usize {
  crate::infra::youtube::mix::fill_native_queue(app).await
}

/// Without a queueable source there are no mix sources to draw on.
#[cfg(not(feature = "youtube"))]
async fn mix_into_queue(_app: &Arc<Mutex<App>>) -> usize {
  0
}

/// Try to play one queued track. Returns `true` if it is now playing, `false`
/// if it was skipped (feature off, no URI, download/decode error) — the caller
/// then advances to the next item.
async fn try_play_queued(app: &Arc<Mutex<App>>, track: &TrackInfo) -> bool {
  let Some(uri) = track.uri.clone() else {
    set_status(
      app,
      crate::infra::app_strings(app)
        .await
        .status
        .infra
        .queue_no_uri
        .to_string(),
    )
    .await;
    return false;
  };
  let source = queue_item_source(&uri);
  // A downloaded copy plays from disk in every mode; without one the track streams as before.
  #[cfg(feature = "youtube")]
  if let Some(path) = crate::infra::offline::local_copy_for_uri(app, &uri).await {
    let copy_source = match source {
      QueueItemSource::Bandcamp => Source::Bandcamp,
      QueueItemSource::SoundCloud => Source::SoundCloud,
      _ => Source::YouTube,
    };
    return play_queued_offline(app, track, path, copy_source).await;
  }
  let strings = crate::infra::app_strings(app).await;
  let source_name = source_label(source);
  if !source_available(source) {
    set_status(
      app,
      strings
        .status
        .infra
        .source_playback_unavailable(source_name),
    )
    .await;
    return false;
  }
  match source {
    #[cfg(feature = "youtube")]
    QueueItemSource::YouTube => play_queued_ytdlp(app, track, &uri, Source::YouTube).await,
    #[cfg(feature = "youtube")]
    QueueItemSource::Bandcamp => play_queued_ytdlp(app, track, &uri, Source::Bandcamp).await,
    #[cfg(feature = "youtube")]
    QueueItemSource::SoundCloud => play_queued_ytdlp(app, track, &uri, Source::SoundCloud).await,
    // `add_track_to_native_queue` refuses these; a hand-edited session file
    // is the only other way in.
    // Reached only when a source is `source_available` but its play arm is
    // cfg'd out — impossible (the check above *is* the cfg gate), but the match
    // must be exhaustive across builds.
    #[allow(unreachable_patterns)]
    _ => {
      set_status(
        app,
        strings
          .status
          .infra
          .source_playback_unavailable(source_name),
      )
      .await;
      false
    }
  }
}

// ---------------------------------------------------------------------------
// Per-source queue playback
// ---------------------------------------------------------------------------

/// Plays a downloaded copy from `path` on the queue's player, as a local file plays.
#[cfg(feature = "youtube")]
async fn play_queued_offline(
  app: &Arc<Mutex<App>>,
  track: &TrackInfo,
  path: std::path::PathBuf,
  source: Source,
) -> bool {
  release_librespot(app, source).await;
  let Some(player) = acquire_queue_player(app).await else {
    return false;
  };
  let _ = publish_pending_decoded(app, &player, track).await;
  let staged = {
    let player = Arc::clone(&player);
    tokio::task::spawn_blocking(move || player.stage_file(&path)).await
  };
  match staged {
    Ok(Ok(())) => {
      apply_volume(app, &player).await;
      publish_decoded(app, player, track.clone(), None).await;
      true
    }
    Ok(Err(error)) => {
      set_status(
        app,
        format!("Cannot play the offline copy of {}: {error:#}", track.name),
      )
      .await;
      false
    }
    Err(error) => {
      set_status(app, format!("Cannot play the offline copy: {error}")).await;
      false
    }
  }
}

/// Play a queued yt-dlp item (YouTube, Bandcamp or SoundCloud): download its
/// audio off the pump, then play it through the shared decoded sink.
#[cfg(feature = "youtube")]
async fn play_queued_ytdlp(
  app: &Arc<Mutex<App>>,
  track: &TrackInfo,
  uri: &str,
  source: Source,
) -> bool {
  release_librespot(app, source).await;
  let Some(player) = acquire_queue_player(app).await else {
    return false;
  };
  let fetch_id = publish_pending_decoded(app, &player, track).await;
  {
    let mut guard = app.lock().await;
    {
      let strings = guard.strings();
      guard.set_status_message(strings.status.infra.fetching(&track.name), 30)
    };
  }
  let stream_site = matches!(source, Source::YouTube | Source::SoundCloud);
  let source = crate::infra::youtube::dispatch::build_source(app).await;
  // Fetch off the IoEvent pump: awaiting yt-dlp here would freeze every other
  // event (skips included, for every source) for its whole duration.
  let app_for_spawn = Arc::clone(app);
  let uri = uri.to_string();
  let name = track.name.clone();
  let track_for_fallback = track.clone();
  let handle = tokio::spawn(async move {
    let mut result = crate::infra::youtube::dispatch::download_for_queue(&source, &uri)
      .await
      .map(|tmp| (tmp, None));
    // A YouTube or SoundCloud stream that is refused or drops out gets one try at the next
    // copy of the recording, for this play only: nothing is marked, so the next play starts
    // from the first copy again.
    let transient =
      matches!(&result, Err(error) if stream_site && is_transient_stream_failure(error));
    if transient {
      let copy =
        crate::infra::youtube::cross::stream_fallback_copy(&uri, &track_for_fallback).await;
      if let Some(next_uri) = copy.and_then(|copy| copy.uri) {
        result = crate::infra::youtube::dispatch::download_for_queue(&source, &next_uri)
          .await
          .map(|tmp| (tmp, None));
      }
    }
    // A Bandcamp copy with no streamable audio hands the track to its next copy
    // in the cross-playlist file, instead of ending the track.
    let fallback = match &result {
      Err(error) if is_not_streamable(error) => {
        crate::infra::youtube::cross::bandcamp_fallback(&app_for_spawn, &uri, &track_for_fallback)
          .await
      }
      _ => None,
    };
    finish_decoded_fetch(&app_for_spawn, fetch_id, result, &name, fallback).await;
  });

  attach_abort_handle(app, fetch_id, handle.abort_handle()).await;
  true
}

/// Monotonic source for [`DecodedQueuePlayback::fetch_id`] stamps.
#[cfg(feature = "audio-decode-queue")]
static QUEUE_FETCH_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(feature = "audio-decode-queue")]
fn next_fetch_id() -> u64 {
  QUEUE_FETCH_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Publish the queue slot for `track` *before* its (possibly multi-second)
/// download or decode, marked `advancing` so the runner tick doesn't read the
/// still-empty sink as end-of-track. From this instant `queue_owns_playback()`
/// is true, so the transport paths (skip, pause, playbar) see the queued track
/// as current during the fetch. Without this, a skip in the silent download
/// window fell through to the "context playing with items waiting" branch,
/// which re-suspended the context and dispatched a second advance — dropping
/// one queued item on the floor. Returns the slot's fetch stamp, which a
/// background fetch passes back to [`finish_decoded_fetch`].
#[cfg(feature = "audio-decode-queue")]
async fn publish_pending_decoded(
  app: &Arc<Mutex<App>>,
  player: &Arc<LocalPlayer>,
  track: &TrackInfo,
) -> u64 {
  use crate::infra::queue::{DecodedQueuePlayback, QueueNowPlaying};
  let fetch_id = next_fetch_id();
  let mut guard = app.lock().await;
  guard.queue_now = Some(QueueNowPlaying::Decoded(DecodedQueuePlayback {
    player: Arc::clone(player),
    track: track.clone(),
    advancing: true,
    fetch_id,
    #[cfg(feature = "queue-download")]
    tempfile: None,
    #[cfg(feature = "queue-download")]
    abort_handle: None,
    quality: None,
  }));
  fetch_id
}

/// Says why a queued item could not be fetched. A Qobuz track the account
/// may not stream in full gets the subscription message as an error, so the
/// advance that follows does not replace it with the next item's status. A
/// yt-dlp failure is an error for the same reason: it carries the
/// `SPOTATUI_YTDLP_ARGS` hint the user needs to act on.
#[cfg(feature = "queue-download")]
/// Whether a download failed because a Bandcamp copy has no streamable audio.
#[cfg(feature = "youtube")]
/// Whether a stream failure may pass on its own: a refused request (HTTP 403) or a network
/// error. Such a failure is not a verdict on the copy, so nothing is marked for it.
#[cfg(feature = "youtube")]
fn is_transient_stream_failure(error: &anyhow::Error) -> bool {
  let text = format!("{error:#}").to_ascii_lowercase();
  [
    "403",
    "forbidden",
    "unable to download",
    "timed out",
    "connection",
    "network",
    "temporary failure",
  ]
  .iter()
  .any(|needle| text.contains(needle))
}

#[cfg(feature = "youtube")]
fn is_not_streamable(error: &anyhow::Error) -> bool {
  matches!(
    error.downcast_ref::<crate::infra::youtube::YtdlpError>(),
    Some(crate::infra::youtube::YtdlpError::NotStreamable)
  )
}

#[cfg_attr(not(feature = "youtube"), allow(dead_code))]
fn report_fetch_failure(app: &mut App, track_name: &str, err: &anyhow::Error) {
  let strings = app.strings();
  #[cfg(feature = "youtube")]
  if let Some(detail) = crate::infra::youtube::ytdlp_error_detail(&strings.status.infra, err) {
    let message = strings.status.infra.queue_play_failed(track_name, &detail);
    app.set_last_playback_error(Some(message.clone()));
    app.set_error_status_message(message, 8);
    return;
  }
  let message = strings
    .status
    .infra
    .queue_play_failed(track_name, &err.to_string());
  app.set_last_playback_error(Some(message.clone()));
  app.set_status_message(message, 4);
}

/// Complete a background queue fetch: if the slot still carries `fetch_id`,
/// stage the downloaded file and finalize the slot (with the delivered format
/// label, when the source reports one); otherwise (skipped, torn down, or
/// replaced meanwhile) drop the result silently. On a download or decode
/// failure, the pump advances only if this fetch still owns the slot when it
/// handles the event. The stage runs off the `App` lock (its clear waits on the audio
/// thread, and the runner takes the lock on every frame); the slot is
/// re-checked before the finalize, and a stage that a later owner of the sink
/// superseded appends nothing.
#[cfg(feature = "queue-download")]
async fn finish_decoded_fetch(
  app: &Arc<Mutex<App>>,
  fetch_id: u64,
  result: anyhow::Result<(crate::infra::queue::QueuedAudio, Option<String>)>,
  track_name: &str,
  fallback: Option<TrackInfo>,
) {
  use crate::infra::queue::QueueNowPlaying;
  let mut guard = app.lock().await;
  let player = match guard.queue_now.as_ref() {
    Some(QueueNowPlaying::Decoded(d)) if d.fetch_id == fetch_id => Arc::clone(&d.player),
    _ => return, // superseded — the tempfile drops here
  };
  let (audio, quality) = match result {
    Ok(fetched) => fetched,
    Err(e) => {
      match fallback {
        Some(next) => guard.native_queue.insert(0, next),
        None => report_fetch_failure(&mut guard, track_name, &e),
      }
      guard.dispatch(IoEvent::AdvanceNativeQueueAfterFetchFailure(fetch_id));
      return;
    }
  };
  let path = audio.location();
  let decode_player = Arc::clone(&player);
  // Reserved while the slot is ours: a later owner of the sink supersedes it.
  let stage = player.begin_stage();
  drop(guard);
  let staged = tokio::task::spawn_blocking(move || decode_player.stage_file_at(stage, &path))
    .await
    .map(|r| r.map_err(|e| e.to_string()))
    .unwrap_or_else(|e| Err(e.to_string()));
  let mut guard = app.lock().await;
  if !matches!(
    guard.queue_now.as_ref(),
    Some(QueueNowPlaying::Decoded(d)) if d.fetch_id == fetch_id
  ) {
    return;
  }
  if let Err(e) = staged {
    {
      let strings = guard.strings();
      guard.set_status_message(
        strings
          .status
          .infra
          .queue_play_failed(track_name, &e.to_string()),
        4,
      )
    };
    guard.dispatch(IoEvent::AdvanceNativeQueueAfterFetchFailure(fetch_id));
    return;
  }
  player.set_volume(guard.runtime_state.volume_percent);
  // A user pause, or a device removal, holds the next item paused.
  if guard.queue_slot_desired_playing {
    player.resume();
  }
  if let Some(QueueNowPlaying::Decoded(d)) = guard.queue_now.as_mut() {
    if let crate::infra::queue::QueuedAudio::File(file) = audio {
      d.tempfile = Some(file);
    }
    d.quality = quality;
    d.advancing = false;
  }
  {
    let strings = guard.strings();
    guard.set_status_message(strings.status.infra.queue_playing(track_name), 4)
  };
}

/// Publish the decoded queue slot and announce the track. Only the local-file
/// path finalizes synchronously through here (it plays straight from disk);
/// downloaded sources finalize via [`finish_decoded_fetch`].
#[cfg(feature = "youtube")]
async fn publish_decoded(
  app: &Arc<Mutex<App>>,
  player: Arc<LocalPlayer>,
  track: TrackInfo,
  #[cfg(feature = "queue-download")] tempfile: Option<tempfile::NamedTempFile>,
  #[cfg(not(feature = "queue-download"))] _tempfile: Option<()>,
) {
  use crate::infra::queue::{DecodedQueuePlayback, QueueNowPlaying};
  let mut guard = app.lock().await;
  let name = track.display_name(guard.strings()).to_owned();
  // A user pause, or a device removal, holds the next item paused.
  if guard.queue_slot_desired_playing {
    player.resume();
  }
  guard.queue_now = Some(QueueNowPlaying::Decoded(DecodedQueuePlayback {
    player,
    track,
    advancing: false,
    fetch_id: next_fetch_id(),
    #[cfg(feature = "queue-download")]
    tempfile,
    #[cfg(feature = "queue-download")]
    abort_handle: None,
    quality: None,
  }));
  {
    let strings = guard.strings();
    guard.set_status_message(strings.status.infra.queue_playing(&name), 4)
  };
}

/// Acquire an output-device player for the queue slot, in priority order:
/// 1. reuse the queue slot's own player (advancing within the queue);
/// 2. reuse the suspended decoded context's player (device-handoff-free);
/// 3. open a fresh device.
///
/// Callers must [`release_librespot`] *before* acquiring, not just on the
/// fresh-device path: the outgoing queue slot can be a still-playing Spotify
/// track (mid-track skip / Enter-jump), and on the reuse paths nothing else
/// silences it — it would keep playing under the whole download window.
#[cfg(feature = "audio-decode-queue")]
async fn acquire_queue_player(app: &Arc<Mutex<App>>) -> Option<Arc<LocalPlayer>> {
  if let Some(p) = {
    let guard = app.lock().await;
    guard.queue_now_decoded_player().map(Arc::clone)
  } {
    return Some(p);
  }
  if let Some(p) = suspended_context_player(app).await {
    return Some(p);
  }
  match tokio::task::spawn_blocking(LocalPlayer::new).await {
    Ok(Ok(p)) => Some(Arc::new(p)),
    Ok(Err(e)) => {
      set_status(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .queue_audio_unavailable(&e.to_string()),
      )
      .await;
      None
    }
    Err(e) => {
      set_status(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .audio_init_failed(&e.to_string()),
      )
      .await;
      None
    }
  }
}

/// The player of whichever decoded context (local / Subsonic / YouTube) is
/// currently suspended under the queue, so the queue slot can reuse its output
/// device. Radio is excluded: it is torn down at suspension (a live stream can't
/// share the sink), so the queue opens a fresh player and reconnects on resume.
/// That exclusion is exactly why this is gated on the three queueable sources
/// rather than `audio-decode` — under radio alone every arm below is cfg'd out
/// and the function is unreachable.
#[cfg(feature = "audio-decode-queue")]
async fn suspended_context_player(app: &Arc<Mutex<App>>) -> Option<Arc<LocalPlayer>> {
  let guard = app.lock().await;
  #[cfg(feature = "youtube")]
  if let Some(s) = guard.youtube_playback.as_ref() {
    return Some(Arc::clone(&s.player));
  }
  None
}

#[cfg(feature = "queue-download")]
async fn attach_abort_handle(
  app: &Arc<Mutex<App>>,
  fetch_id: u64,
  abort_handle: tokio::task::AbortHandle,
) {
  let mut guard = app.lock().await;
  if let Some(crate::infra::queue::QueueNowPlaying::Decoded(ref mut d)) = guard.queue_now {
    if d.fetch_id == fetch_id {
      d.abort_handle = Some(crate::infra::queue::DownloadAbortHandle(abort_handle));
      return;
    }
  }
  abort_handle.abort();
}

/// Hand the sink to `source` before a decoded queue item takes over: claim it,
/// drop a Spotify slot that is being skipped mid-play, then pause librespot and
/// its play intent so no rebuild resumes Spotify under the queued track.
#[cfg(feature = "audio-decode-queue")]
async fn release_librespot(app: &Arc<Mutex<App>>, source: Source) {
  let mut guard = app.lock().await;
  guard.claim_decoded_sink(source);
  if guard.queue_now_is_spotify() {
    guard.queue_now = None;
  }
}

#[cfg(feature = "youtube")]
async fn apply_volume(app: &Arc<Mutex<App>>, player: &Arc<LocalPlayer>) {
  let volume = app.lock().await.runtime_state.volume_percent;
  player.set_volume(volume);
}

// ---------------------------------------------------------------------------
// Resume
// ---------------------------------------------------------------------------

/// Queue episode over: resume the suspended context, or finish if nothing was
/// suspended. A `DeviceLost` end resumes nothing. The queue slot's player is
/// stopped only when it is **not** shared with the context being resumed
/// (`Arc::ptr_eq`).
async fn resume_or_finish(app: &Arc<Mutex<App>>, end: QueueEnd) {
  #[cfg(feature = "queue")]
  use crate::core::queue::SuspendedContext;

  let suspended = { app.lock().await.queue_suspended.take() };
  // The slot's desired play state carries into the resume, then resets: a
  // device removal that paused the slot keeps the context paused, and the
  // next queue episode starts playing.
  #[cfg(feature = "queue")]
  let playing = std::mem::replace(&mut app.lock().await.queue_slot_desired_playing, true);
  #[cfg(not(feature = "queue"))]
  #[allow(unused_variables)]
  let playing = true;

  // A drain into a decoded context abandons librespot, whether the Spotify
  // slot was skipped mid-play or already ended at EndOfTrack. Any other drain
  // only silences a slot that is still playing (a mid-play skip with only
  // unplayable items left).

  // Take the queue slot's player so we can decide whether to stop it.
  #[cfg(feature = "audio-decode-queue")]
  let queue_player = { app.lock().await.take_queue_now_decoded_player() };

  // The slot gave its device up (see the driver's tick): a decoded context
  // sharing that player cannot restage onto it either. End it with the device
  // error instead of a failed track.
  #[cfg(feature = "audio-decode-queue")]
  if let Some(dead) = queue_player.as_ref().filter(|p| p.device_lost()) {
    let mut guard = app.lock().await;
    if drop_context_sharing(&mut guard, suspended.as_ref(), dead) {
      {
        let strings = guard.strings();
        guard.set_status_message(strings.status.infra.audio_disconnected.to_string(), 8)
      };
      return;
    }
  }

  // The device is gone, not the queue. A resume would load the context onto
  // the output the OS now calls default, the one the user just left. The
  // driver already reported the device.
  if matches!(end, QueueEnd::DeviceLost) {
    app.lock().await.release_decoded_sink_claim();
    return;
  }

  match suspended {
    None => {
      // Nothing was suspended: the queue was playing over an idle app (or a
      // context finished before the queue started). Stop the slot and note it.
      #[cfg(feature = "audio-decode-queue")]
      if let Some(player) = queue_player {
        player.stop();
        {
          let mut guard = app.lock().await;
          let message = guard.strings().status.infra.queue_finished;
          guard.set_status_message(message, 3);
        };
      }
      // No decoded context resumes, so the queue's hold on the sink ends here.
      app.lock().await.release_decoded_sink_claim();
    }
    #[cfg(feature = "youtube")]
    Some(SuspendedContext::YouTube {
      resume_index,
      resume_position_ms,
    }) => resume_youtube(app, resume_index, resume_position_ms, queue_player, playing).await,
    // In slim builds `SuspendedContext` is uninhabited, so every arm above is
    // cfg'd out and only `None` is reachable.
    #[allow(unreachable_patterns)]
    _ =>
    {
      #[cfg(feature = "audio-decode-queue")]
      if let Some(player) = queue_player {
        player.stop();
      }
    }
  }
}

/// Drop the suspended decoded context whose player is `dead` (the queue slot
/// shared it), returning whether there was one.
#[cfg(feature = "audio-decode-queue")]
fn drop_context_sharing(
  app: &mut App,
  suspended: Option<&crate::core::queue::SuspendedContext>,
  dead: &Arc<LocalPlayer>,
) -> bool {
  use crate::core::queue::SuspendedContext;
  match suspended {
    #[cfg(feature = "youtube")]
    Some(SuspendedContext::YouTube { .. }) => app
      .youtube_playback
      .take_if(|s| Arc::ptr_eq(&s.player, dead))
      .is_some(),
    _ => false,
  }
}

#[cfg(feature = "youtube")]
pub(crate) async fn resume_youtube(
  app: &Arc<Mutex<App>>,
  resume_index: Option<usize>,
  resume_position_ms: u64,
  queue_player: Option<Arc<LocalPlayer>>,
  playing: bool,
) {
  let Some(index) = resume_index else {
    let ended = {
      let mut guard = app.lock().await;
      guard.release_decoded_sink_claim();
      guard.youtube_playback.take()
    };
    if let Some(s) = ended {
      Arc::clone(&s.player).stop_detached_holding(s);
    }
    if let Some(player) = queue_player {
      player.stop();
    }
    return;
  };
  let resume = super::ResumePoint {
    position_ms: resume_position_ms,
    paused: !playing,
  };
  let target = {
    let mut guard = app.lock().await;
    guard.youtube_playback.as_mut().map(|s| {
      s.advancing = true;
      let same_row = index == s.index;
      if same_row {
        // The queue's restore point replaces one a device recovery left.
        s.resume_at = None;
      }
      (
        Arc::clone(&s.player),
        same_row.then(|| s.tempfile.path().to_path_buf()),
      )
    })
  };
  let _ = queue_player;
  match target {
    Some((player, Some(path))) => {
      super::replay_file(player, path, Some(resume)).await;
      // Clear the latch either way: on failure the sink is empty, so leaving
      // `advancing = true` would wedge the runner tick's advance off forever.
      if let Some(s) = app.lock().await.youtube_playback.as_mut() {
        s.advancing = false;
      }
    }
    Some((player, None)) => {
      // The download runs off the pump: a press during it must not resume the
      // queue item that the shared sink still holds, or one still staging.
      player.stop_stages();
      crate::infra::youtube::dispatch::play_index(app, index, Some(resume)).await
    }
    None => crate::infra::youtube::dispatch::play_index(app, index, Some(resume)).await,
  }
}

async fn set_status(app: &Arc<Mutex<App>>, message: String) {
  app.lock().await.set_status_message(message, 4);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;
  use std::time::SystemTime;

  #[cfg(feature = "queue-download")]
  #[test]
  fn any_other_fetch_failure_names_the_track() {
    let mut app = App::default();
    report_fetch_failure(&mut app, "Song", &anyhow::anyhow!("download failed"));
    let message = app.status_message().unwrap_or_default().to_string();
    assert!(message.contains("Song"), "{message}");
    assert!(!app.status_message_is_error());
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn a_queued_youtube_track_without_audio_uses_the_current_language() {
    use crate::core::i18n::Language;
    for language in [Language::En, Language::ZhHans, Language::ZhHant] {
      let mut app = App::default();
      app.user_config.behavior.language = language;
      app.refresh_language();
      let error = anyhow::Error::new(crate::infra::youtube::YtdlpError::NoAudioFile);
      report_fetch_failure(&mut app, "Song", &error);
      let strings = &language.strings().status.infra;
      assert_eq!(
        app.status_message(),
        Some(
          strings
            .queue_play_failed("Song", strings.youtube_no_audio_file)
            .as_str()
        )
      );
    }
  }

  #[cfg(feature = "youtube")]
  #[test]
  fn a_queued_youtube_failure_outlasts_the_next_items_status() {
    let mut app = App::default();
    let error = anyhow::Error::new(crate::infra::youtube::YtdlpError::NoAudioFile);
    report_fetch_failure(&mut app, "Song", &error);
    let reported = app.status_message().unwrap_or_default().to_string();
    assert!(app.status_message_is_error());
    // The advance that follows announces the next item.
    app.set_status_message("Fetching Next Song", 4);
    assert_eq!(app.status_message(), Some(reported.as_str()));
  }

  fn test_app() -> Arc<Mutex<App>> {
    let (tx, _rx) = channel();
    Arc::new(Mutex::new(App::new(
      tx,
      UserConfig::new(),
      Some(SystemTime::now()),
    )))
  }

  /// An empty queue with nothing suspended is a no-op advance: it must not
  /// panic and must leave the queue empty.
  #[tokio::test]
  async fn advance_on_empty_queue_is_a_noop() {
    let app = test_app();
    assert!(route_queue_event(&app, &IoEvent::AdvanceNativeQueue).await);
    assert!(app.lock().await.native_queue.is_empty());
  }

  #[tokio::test]
  async fn a_drained_queue_releases_the_decoded_sink_claim() {
    let app = test_app();
    app
      .lock()
      .await
      .claim_decoded_sink(crate::core::source::Source::YouTube);

    assert!(route_queue_event(&app, &IoEvent::AdvanceNativeQueue).await);

    assert!(!app.lock().await.decoded_sink_claimed());
  }

  #[tokio::test]
  async fn device_loss_releases_the_decoded_sink_claim() {
    let app = test_app();
    app
      .lock()
      .await
      .claim_decoded_sink(crate::core::source::Source::SoundCloud);

    assert!(route_queue_event(&app, &IoEvent::FinishNativeQueue).await);

    assert!(!app.lock().await.active_decoded_source());
  }
}

#[cfg(all(test, feature = "youtube"))]
mod transient_stream_failure_tests {
  use super::is_transient_stream_failure;

  #[test]
  fn a_refused_or_dropped_stream_may_pass_but_a_removed_video_does_not() {
    assert!(is_transient_stream_failure(&anyhow::anyhow!(
      "HTTP Error 403: Forbidden"
    )));
    assert!(is_transient_stream_failure(&anyhow::anyhow!(
      "Unable to download webpage: connection reset by peer"
    )));
    assert!(!is_transient_stream_failure(&anyhow::anyhow!(
      "Video unavailable. This video has been removed"
    )));
  }
}
