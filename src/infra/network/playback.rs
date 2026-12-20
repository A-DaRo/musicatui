use super::requests::{is_not_found_error, is_transient_network_error};
use super::{IoEvent, Network};
use crate::core::app::PlaybackOwner;
use anyhow::anyhow;
use chrono::TimeDelta;
use log::{info, warn};
use reqwest::Method;
use rspotify::model::{
  context::CurrentUserQueue,
  enums::RepeatState,
  idtypes::{PlayContextId, PlayableId},
  PlayableItem,
};
use rspotify::prelude::*;
use serde_json::{json, Value};
use std::time::Instant;

use std::sync::Arc;

const MAX_API_PLAYBACK_URIS: usize = 100;

/// Playback polls that must fail 401 back-to-back before the full-screen error
/// route is shown. Below the threshold the poll simply tries again on its next
/// tick, which is what actually recovers the intermittent player-service 401s
/// of issue #395 (users were pressing Esc and finding playback untouched).
const MAX_CONSECUTIVE_PLAYBACK_AUTH_FAILURES: u8 = 4;

pub type StartPlaybackCarry = ();

pub trait PlaybackNetwork {
  /// Refresh the cached state and return any read failure, including failures
  /// a background poll handles by showing a retry status.
  async fn get_current_playback(&mut self) -> anyhow::Result<()>;
  async fn start_playback(
    &mut self,
    context_id: Option<PlayContextId<'static>>,
    uris: Option<Vec<PlayableId<'static>>>,
    offset: Option<usize>,
    carried: Option<StartPlaybackCarry>,
  );
  async fn pause_playback(&mut self);
  async fn next_track(&mut self);
  async fn previous_track(&mut self);
  async fn force_previous_track(&mut self);
  async fn seek(&mut self, position_ms: u32);
  async fn shuffle(&mut self, shuffle_state: bool);
  async fn repeat(&mut self, repeat_state: RepeatState);
  async fn change_volume(&mut self, volume: u8);
  async fn transfert_playback_to_device(&mut self, device_id: String, persist_device_id: bool);
  async fn ensure_playback_continues(&mut self, previous_track_id: String);
  /// Resume a native-Spotify context suspended under the native queue, targeting
  /// the resume track via an offset URI. Falls back to playing just the track
  /// when there is no context, and to a "Queue finished" status when neither is
  /// known.
  async fn resume_spotify_context(
    &mut self,
    context_uri: Option<String>,
    resume_track_uri: Option<String>,
  );
  #[allow(dead_code)]
  async fn add_item_to_queue(&mut self, item: PlayableId<'static>);
  async fn get_queue(&mut self);
  /// Fetch, decode and store the current track's cover art (off the `App` lock).
  #[cfg(feature = "art-decode")]
  async fn fetch_cover_art(&mut self, request: crate::core::art::CoverArtRequest);
}

fn trim_api_playback_uris(
  track_uris: Vec<PlayableId<'static>>,
  offset: Option<usize>,
) -> (Vec<PlayableId<'static>>, Option<usize>) {
  if track_uris.len() <= MAX_API_PLAYBACK_URIS {
    return (track_uris, offset);
  }

  let selected_index = offset.unwrap_or(0).min(track_uris.len().saturating_sub(1));
  let preferred_history = MAX_API_PLAYBACK_URIS / 5;
  let mut start = selected_index.saturating_sub(preferred_history);
  let end = (start + MAX_API_PLAYBACK_URIS).min(track_uris.len());

  if end - start < MAX_API_PLAYBACK_URIS {
    start = end.saturating_sub(MAX_API_PLAYBACK_URIS);
  }

  // Spotify rejects oversized URI payloads, so URI-list playback is capped
  // to a window that still contains the selected track.
  let trimmed_uris = track_uris[start..end]
    .iter()
    .map(PlayableId::clone_static)
    .collect::<Vec<_>>();

  (trimmed_uris, Some(selected_index - start))
}

fn api_playback_offset_json(
  context_uris: Option<&[PlayableId<'static>]>,
  offset: Option<usize>,
) -> Option<Value> {
  if let Some(first_uri) = context_uris.and_then(|uris| uris.first()) {
    return Some(json!({ "uri": first_uri.uri() }));
  }

  offset.map(|index| json!({ "position": index }))
}

fn api_playback_body(
  context_id: Option<&PlayContextId<'static>>,
  uris: Option<&[PlayableId<'static>]>,
  offset: Option<usize>,
) -> Option<Value> {
  match (context_id, uris) {
    (Some(context), track_uris) => {
      let mut body = json!({ "context_uri": context.uri() });
      if let Some(offset) = api_playback_offset_json(track_uris, offset) {
        body["offset"] = offset;
      }
      Some(body)
    }
    (None, Some(track_uris)) => {
      let mut body = json!({
        "uris": track_uris.iter().map(|uri| uri.uri()).collect::<Vec<_>>()
      });
      if let Some(offset) = api_playback_offset_json(None, offset) {
        body["offset"] = offset;
      }
      Some(body)
    }
    (None, None) => None,
  }
}

fn playable_item_id(item: &PlayableItem) -> Option<String> {
  match item {
    PlayableItem::Track(track) => track.id.as_ref().map(|id| id.id().to_string()),
    PlayableItem::Episode(episode) => Some(episode.id.id().to_string()),
    PlayableItem::Unknown(_) => None,
  }
}

fn playable_item_name(item: &PlayableItem) -> Option<&str> {
  match item {
    PlayableItem::Track(track) => Some(&track.name),
    PlayableItem::Episode(episode) => Some(&episode.name),
    PlayableItem::Unknown(_) => None,
  }
}

fn spotify_item_identity(value: &str) -> &str {
  value.rsplit(':').next().unwrap_or(value)
}

fn is_no_active_device_error(e: &anyhow::Error) -> bool {
  let text = e.to_string().to_ascii_lowercase();
  text.contains("no_active_device") || text.contains("no active device")
}

/// A decoded source (or a decoded queue item) owns the sink: every Spotify
/// transport call is refused, since the paused librespot and the Web API
/// device are both the wrong player. A queued Spotify track keeps Native.
async fn decoded_source_owns_playback(network: &Network) -> bool {
  let refused = network.app.lock().await.active_decoded_source();
  if refused {
    log::debug!("Spotify transport refused: a decoded source owns playback");
  }
  refused
}

/// Whether a native backend is positioned to claim a failed player command:
/// an available player (`start_playback` activates it on `NO_ACTIVE_DEVICE`),
/// or a backend/activation still materializing (the `suppressed_*` handlers
/// classify on the original error).
async fn native_can_claim_player_command(network: &Network) -> bool {
  {
    let _ = network;
    false
  }
}

/// The saved device to retry a player command on, or `None` to surface the
/// original error. Sending `device_id` with `me/player/*` both targets and
/// activates the device, which a bare command cannot do — without it every
/// command 404s once all devices are idle, the steady state of CLI mode
/// (#464). Never retries while a native backend could claim the command.
fn saved_device_retry(
  error_is_no_active_device: bool,
  saved_device_id: Option<&str>,
  native_can_claim: bool,
) -> Option<String> {
  if !error_is_no_active_device || native_can_claim {
    return None;
  }
  saved_device_id.map(str::to_string)
}

/// Run a player command against the Web API, retrying once on the saved
/// device (`App::saved_spotify_device_id`) when Spotify rejects the bare command
/// with `NO_ACTIVE_DEVICE`. A failed retry surfaces the *original* error so
/// downstream classification (native fallback, transient suppression) is
/// unchanged.
async fn player_command_with_saved_device_retry(
  network: &Network,
  method: Method,
  path: &str,
  query: &[(&str, String)],
  body: Option<Value>,
) -> anyhow::Result<Value> {
  let result = network
    .spotify_api_request_json(method.clone(), path, query, body.clone())
    .await;
  let Err(e) = result else {
    network.app.lock().await.poll_playback_soon();
    return result;
  };

  let saved_device_id = network.app.lock().await.saved_spotify_device_id();
  let Some(device_id) = saved_device_retry(
    is_no_active_device_error(&e),
    saved_device_id.as_deref(),
    native_can_claim_player_command(network).await,
  ) else {
    return Err(e);
  };

  info!("{path}: no active device; retrying on the saved device {device_id}");
  let mut query = query.to_vec();
  query.push(("device_id", device_id));
  match network
    .spotify_api_request_json(method, path, &query, body)
    .await
  {
    Ok(value) => {
      network.app.lock().await.poll_playback_soon();
      Ok(value)
    }
    Err(retry_err) => {
      warn!("saved-device retry failed: {retry_err}");
      Err(e)
    }
  }
}

fn api_confirms_native_info_is_current(
  native_name: &str,
  item: &PlayableItem,
  last_track_id: Option<&str>,
) -> bool {
  if playable_item_name(item) == Some(native_name) {
    return true;
  }

  playable_item_id(item)
    .as_deref()
    .is_some_and(|api_id| Some(api_id) == last_track_id)
}

/// Whether `get_current_playback`'s poll failure is a dropped connection that
/// should retry quietly instead of escalating to the full-screen error route.
/// Delegates to the central classifier, kept as its own function so the exact
/// decision `get_current_playback` makes can be pinned by a test without
/// building a Spotify client.
fn current_playback_poll_is_transient(err: &anyhow::Error) -> bool {
  is_transient_network_error(err)
}

/// The `me/player` context's uri and its non-empty name.
fn player_context_name(value: &Value) -> Option<(String, String)> {
  let context = value.get("context")?;
  let uri = context.get("uri")?.as_str()?;
  let name = context.get("name")?.as_str()?.trim();
  (!name.is_empty()).then(|| (uri.to_string(), name.to_string()))
}

impl PlaybackNetwork for Network {
  async fn get_current_playback(&mut self) -> anyhow::Result<()> {
    // When using native streaming, the Spotify API returns stale server-side state
    // that doesn't reflect recent local changes (volume, shuffle, repeat, play/pause).
    // We need to preserve these local states and restore them after getting the API response.

    // Read the context's name before the typed parse: rspotify's Context has no name.
    let response = self
      .spotify_api_request_json(
        Method::GET,
        "me/player",
        &[("additional_types", "episode,track".to_string())],
        None,
      )
      .await;
    let context_name = response.as_ref().ok().and_then(player_context_name);
    let context = response.and_then(|mut value| {
      super::requests::normalize_spotify_payload(&mut value);
      Ok(serde_json::from_value::<
        Option<rspotify::model::CurrentPlaybackContext>,
      >(value)?)
    });

    let mut app = self.app.lock().await;

    // Cover-art download (network + synchronous image decode) must NOT happen
    // in this handler: art is fetched by the shared track-change detector
    // (see `core/driver/`), which dispatches `IoEvent::FetchCoverArt` off the
    // `App` lock for every source.
    match context {
      #[allow(unused_mut)]
      Ok(Some(mut c)) => {
        app.instant_since_last_current_playback_poll = Instant::now();
        self.consecutive_playback_auth_failures = 0;

        // Detect whether the native spotatui streaming device is the active Spotify device.

        let native_track_id_before_api = app.last_track_id.clone();
        let api_item_confirms_native_info = app
          .native_track_info
          .as_ref()
          .zip(c.item.as_ref())
          .is_some_and(|(native_info, item)| {
            api_confirms_native_info_is_current(
              &native_info.name,
              item,
              native_track_id_before_api.as_deref(),
            )
          });
        let stale_api_item_for_native =
          app.native_track_info.is_some() && c.item.is_some() && !api_item_confirms_native_info;

        // Process track info before storing context (avoids cloning)
        if !stale_api_item_for_native {
          if let Some(ref item) = c.item {
            match item {
              PlayableItem::Track(track) => {
                if let Some(ref track_id) = track.id {
                  let track_id_str = track_id.id().to_string();

                  // Check if this is a new track
                  if app.last_track_id.as_ref() != Some(&track_id_str) {
                    // Lyrics (and cover art) are now driven by the shared
                    // track-change detector in the UI tick, which works for every
                    // source — see `core/driver/`. No per-source dispatch here.

                    app.dispatch(IoEvent::CurrentUserSavedTracksContains(vec![
                      track_id_str.clone()
                    ]));
                  }

                  app.last_track_id = Some(track_id_str);
                };
              }
              PlayableItem::Episode(_episode) => { /*should map this to following the podcast show*/
              }
              _ => {}
            }
          };
        }

        // Preserve local streaming states (API returns stale server-side state)

        // Check if Spotify finally caught up to the user's volume change.
        // If the API now returns what the user asked for, we can clear pending_volume
        // and let the API take over again. If not, this response is stale — ignore it.
        if let Some(pending) = app.pending_volume {
          let api_vol = c.device.volume_percent.unwrap_or(0) as u8;
          if api_vol == pending {
            app.pending_volume = None;
            app.last_dispatched_volume = None;
          } else {
            // API hasn't caught up yet — keep showing the user's intended value
            if let Some(ctx) = app.current_playback_context.as_ref() {
              c.device.volume_percent = ctx.device.volume_percent;
            }
          }
        }

        // On first load with native streaming AND native device is active,
        // override API shuffle with saved preference.

        // A parked backend plays nothing, whatever Spotify still reports for
        // its device.
        if !stale_api_item_for_native {
          // Cover art (Spotify album/episode image) is fetched by the shared
          // track-change detector in `core/driver/`, from the snapshot's image URL.
          app.current_playback_context = Some(c);
          app.set_spotify_context_name(context_name);
          // Soloist's WebSocket is newer than the cluster the poll read.
        }

        // Update is_streaming_active based on whether the current device matches native streaming

        // Keep native metadata authoritative while the native player is active.
        // Spotify's playback endpoint can lag behind librespot by several seconds
        // and report a different item; TrackChanged/Stopped events own this field.
      }
      Ok(None) => {
        app.clear_idle_spotify_playback();
        app.instant_since_last_current_playback_poll = Instant::now();
        // Idle is still a poll the API answered: the session is fine.
        self.consecutive_playback_auth_failures = 0;
      }
      Err(err) => {
        app.is_fetching_current_playback = false;

        if err.to_string().contains("429")
          || err.to_string().contains("Too Many Requests")
          || err.to_string().contains("Too many requests")
        {
          let strings = app.strings();
          app.set_status_message(strings.status.infra.spotify_rate_retry, 6);
          app.instant_since_last_current_playback_poll = Instant::now();
          return Err(err);
        }

        if current_playback_poll_is_transient(&err) {
          let strings = app.strings();
          app.set_status_message(strings.status.infra.spotify_poll_retry, 5);
          app.instant_since_last_current_playback_poll = Instant::now();
          return Err(err);
        }

        if err.to_string().contains("504")
          || err.to_string().contains("503")
          || err.to_string().contains("502")
          || err.to_string().contains("Gateway Timeout")
          || err.to_string().contains("Service Unavailable")
          || err.to_string().contains("Bad Gateway")
        {
          let strings = app.strings();
          app.set_status_message(strings.status.infra.spotify_server_retry, 10);
          app.instant_since_last_current_playback_poll = Instant::now();
          return Err(err);
        }

        // A 401 here is usually not a broken session: Spotify's player service
        // intermittently rejects a valid token (issue #395, typically right at a
        // track transition) and the very next poll succeeds with the same token.
        // Escalating the first one to the full-screen error route interrupted
        // playback the user could see was fine. Tolerate a short run, then
        // surface it — a genuinely dead session fails every poll.
        if err.to_string().contains("401")
          || err.to_string().to_lowercase().contains("unauthorized")
        {
          self.consecutive_playback_auth_failures =
            self.consecutive_playback_auth_failures.saturating_add(1);

          log::warn!(
            "playback poll rejected with 401 ({}/{}): {}",
            self.consecutive_playback_auth_failures,
            MAX_CONSECUTIVE_PLAYBACK_AUTH_FAILURES,
            err
          );

          if self.consecutive_playback_auth_failures < MAX_CONSECUTIVE_PLAYBACK_AUTH_FAILURES {
            // Stay quiet on the first one (the self-healing case); only say
            // something once it starts looking persistent.
            if self.consecutive_playback_auth_failures > 1 {
              let strings = app.strings();
              app.set_status_message(strings.status.infra.spotify_poll_rejected.to_string(), 5);
            }
            app.instant_since_last_current_playback_poll = Instant::now();
            return Err(err);
          }

          // Sustained failure: surface it, and start counting again so a still
          // broken session re-reports periodically instead of every poll.
          self.consecutive_playback_auth_failures = 0;
        }

        // The player route returns null when idle. A 404 can also come from
        // its observer or metadata reads, so require an explicit device error.
        if is_not_found_error(&err) && is_no_active_device_error(&err) {
          app.current_playback_context = None;
          // The API answered, so the token is good.
          self.consecutive_playback_auth_failures = 0;
          app.instant_since_last_current_playback_poll = Instant::now();
          app.is_fetching_current_playback = false;
          return Ok(());
        }

        super::report_request_error(&mut app, &err);
        return Err(err);
      }
    }

    app.seek_ms.take();
    app.is_fetching_current_playback = false;
    Ok(())
  }

  /// Fetch and decode the current track's cover art, then store it. Runs entirely
  /// off the `App` lock (the download/decode is the slow part and must never hold
  /// the render loop's mutex, #142); the guard is only re-acquired at the end to
  /// store the finished image and update the status. Cover art is non-essential,
  /// so a failure only logs and flips the status to `Failed` (never surfaces a
  /// blocking error).
  #[cfg(feature = "art-decode")]
  async fn fetch_cover_art(&mut self, request: crate::core::art::CoverArtRequest) {
    use crate::core::art::{fetch_and_decode, CoverArtRequest, CoverArtStatus};

    let key = request.key().to_string();

    // Skip the download/decode when we already hold art for this exact key
    // (e.g. consecutive tracks that share an album cover): just mark it loaded.
    {
      let mut app = self.app.lock().await;
      if app.desired_cover_art_key.as_deref() != Some(key.as_str()) {
        return;
      }
      if app.cover_art.key() == Some(key.as_str()) {
        app.cover_art.status = CoverArtStatus::Loaded;
        return;
      }
    }

    let result = match request {
      CoverArtRequest::Url(url) => fetch_and_decode(&url).await,
    };

    // Dominant-color extraction for the adaptive theme: one pass over a 64x64
    // thumbnail, but still done here, off the App lock, like the decode above.
    let palette = result
      .as_ref()
      .ok()
      .and_then(crate::core::cover_theme::extract_palette);

    let mut app = self.app.lock().await;
    if app.desired_cover_art_key.as_deref() != Some(key.as_str()) {
      return;
    }
    match result {
      Ok(img) => {
        app.store_cover_art(key, img, palette);
        app.cover_art.status = CoverArtStatus::Loaded;
      }
      Err(err) => {
        log::warn!("cover art load failed: {err}");
        // Drop any stale art so the pane shows the "unavailable" placeholder
        // rather than the previous track's image.
        app.clear_cover_art();
        app.cover_art.status = CoverArtStatus::Failed;
      }
    }
  }

  async fn start_playback(
    &mut self,
    context_id: Option<PlayContextId<'static>>,
    uris: Option<Vec<PlayableId<'static>>>,
    offset: Option<usize>,
    carried: Option<StartPlaybackCarry>,
  ) {
    // Only the streaming park reads the carried request.
    let _ = carried;
    // A rate-limit window can hold a replay past its press's window; check
    // the age before any playback effect.
    // An explicit Spotify start that reached this handler passed every source
    // router and the pump's prelude: Spotify takes the sink, so the decoded
    // claim ends here. A bare resume never releases it.
    #[cfg(feature = "audio-decode")]
    if context_id.is_some() || uris.is_some() {
      self.app.lock().await.release_decoded_sink_claim();
    }
    if decoded_source_owns_playback(self).await {
      return;
    }
    // A restored Soloist is paused and inactive: activate it, then play.
    // A handed-off device holds no track: a bare resume pulls the last playback
    // over first, Spirc ignores a transfer once activated (#693).
    let (uris, offset) = if context_id.is_none() {
      match uris {
        Some(track_uris) => {
          let (trimmed_uris, trimmed_offset) = trim_api_playback_uris(track_uris, offset);
          (Some(trimmed_uris), trimmed_offset)
        }
        None => (None, offset),
      }
    } else {
      (uris, offset)
    };

    let desired_shuffle_state = {
      let app = self.app.lock().await;
      app
        .current_playback_context
        .as_ref()
        .map(|ctx| ctx.shuffle_state)
        .unwrap_or(app.runtime_state.shuffle_enabled)
    };

    // Any explicit new playback target invalidates the app-owned shuffle
    // session; the interception below re-creates one when it applies. A bare
    // resume (no context, no uris) keeps the session.

    // Wait for a rebuilt backend when needed, parking the press under the same
    // lock as the check: cancellation cleanup must not land between them.

    let body = api_playback_body(context_id.as_ref(), uris.as_deref(), offset);
    // WS `play` takes no offset, so Soloist starts go over connect-state, aimed at its id.
    let query: Vec<(&str, String)> = Vec::new();
    let result =
      player_command_with_saved_device_retry(self, Method::PUT, "me/player/play", &query, body)
        .await;

    match result {
      Ok(_) => {
        let shuffle_applied = match self
          .spotify_api_request_json(
            Method::PUT,
            "me/player/shuffle",
            &[("state", desired_shuffle_state.to_string())],
            None,
          )
          .await
        {
          Ok(_) => true,
          Err(e) => {
            log::warn!("start succeeded but shuffle toggle was rejected: {e}");
            self
              .show_status_message(
                self
                  .strings()
                  .await
                  .status
                  .infra
                  .shuffle_not_applied
                  .to_string(),
                6,
              )
              .await;
            false
          }
        };

        let mut app = self.app.lock().await;
        if let Some(ctx) = &mut app.current_playback_context {
          ctx.is_playing = true;
          if shuffle_applied {
            ctx.shuffle_state = desired_shuffle_state;
          }
        }
        if shuffle_applied {
          app.runtime_state.shuffle_enabled = desired_shuffle_state;
          app.schedule_state_save(crate::core::state::PersistedRuntimeState::shuffle_enabled(
            desired_shuffle_state,
          ));
        }
      }
      Err(e) => {
        // De-escalate a native-settling restriction violation; don't park it
        // (no replay-owner guarantee). External plays succeed rather than 403.

        let mut app = self.app.lock().await;
        super::report_request_error(&mut app, e);
      }
    }
  }

  async fn pause_playback(&mut self) {
    if decoded_source_owns_playback(self).await {
      return;
    }
    // A pause on the Connect route must not leave a deferred play armed (#693).
    // Check if using native streaming

    match player_command_with_saved_device_retry(self, Method::PUT, "me/player/pause", &[], None)
      .await
    {
      Ok(_) => {
        let mut app = self.app.lock().await;
        if let Some(ctx) = &mut app.current_playback_context {
          ctx.is_playing = false;
        }
      }
      Err(e) => {
        // With no active device nothing plays anywhere, so the pause already holds.
        if is_no_active_device_error(&e) {
          info!("pause: no active device, nothing to pause");
          return;
        }
        let mut app = self.app.lock().await;
        super::report_request_error(&mut app, anyhow!(e));
      }
    }
  }

  async fn next_track(&mut self) {
    if decoded_source_owns_playback(self).await {
      return;
    }

    if let Err(e) =
      player_command_with_saved_device_retry(self, Method::POST, "me/player/next", &[], None).await
    {
      let mut app = self.app.lock().await;
      super::report_request_error(&mut app, anyhow!(e));
    }
  }

  async fn previous_track(&mut self) {
    if decoded_source_owns_playback(self).await {
      return;
    }

    if let Err(e) =
      player_command_with_saved_device_retry(self, Method::POST, "me/player/previous", &[], None)
        .await
    {
      let mut app = self.app.lock().await;
      super::report_request_error(&mut app, anyhow!(e));
    }
  }

  async fn force_previous_track(&mut self) {
    if decoded_source_owns_playback(self).await {
      return;
    }

    // First previous_track restarts the current track (if past Spotify's ~3s
    // threshold). After a short delay the second call actually skips to the
    // previous track, since the position is now back at 0.
    if let Err(e) =
      player_command_with_saved_device_retry(self, Method::POST, "me/player/previous", &[], None)
        .await
    {
      let mut app = self.app.lock().await;
      super::report_request_error(&mut app, anyhow!(e));
      return;
    }

    // Re-dispatch the second call after the delay instead of sleeping on the
    // pump: a plain PreviousTrack with the position back at 0 skips to the
    // previous track, which is exactly the second half of the double-press
    // semantics.
    // The re-send is dropped when the sink changed hands during the gap.
    let app = Arc::clone(&self.app);
    tokio::spawn(async move {
      tokio::time::sleep(std::time::Duration::from_millis(500)).await;
      let app = app.lock().await;
      if app.playback_owner() != PlaybackOwner::Spotify {
        return;
      }
      if let Some(io_tx) = app.io_tx_clone() {
        let _ = io_tx.send(IoEvent::PreviousTrack);
      }
    });
  }

  async fn seek(&mut self, position_ms: u32) {
    if decoded_source_owns_playback(self).await {
      return;
    }

    if let Err(e) = player_command_with_saved_device_retry(
      self,
      Method::PUT,
      "me/player/seek",
      &[("position_ms", position_ms.to_string())],
      None,
    )
    .await
    {
      let mut app = self.app.lock().await;
      super::report_request_error(&mut app, anyhow!(e));
    }
  }

  async fn shuffle(&mut self, shuffle_state: bool) {
    if decoded_source_owns_playback(self).await {
      return;
    }

    match player_command_with_saved_device_retry(
      self,
      Method::PUT,
      "me/player/shuffle",
      &[("state", shuffle_state.to_string())],
      None,
    )
    .await
    {
      Ok(_) => {
        let mut app = self.app.lock().await;
        if let Some(ctx) = &mut app.current_playback_context {
          ctx.shuffle_state = shuffle_state;
        }
        app.runtime_state.shuffle_enabled = shuffle_state;
        app.schedule_state_save(crate::core::state::PersistedRuntimeState::shuffle_enabled(
          shuffle_state,
        ));
      }
      Err(e) => {
        let mut app = self.app.lock().await;
        super::report_request_error(&mut app, anyhow!(e));
      }
    }
  }

  async fn repeat(&mut self, repeat_state: RepeatState) {
    if decoded_source_owns_playback(self).await {
      return;
    }

    let repeat_state_param: &'static str = repeat_state.into();
    match player_command_with_saved_device_retry(
      self,
      Method::PUT,
      "me/player/repeat",
      &[("state", repeat_state_param.to_string())],
      None,
    )
    .await
    {
      Ok(_) => {
        let mut app = self.app.lock().await;
        if let Some(ctx) = &mut app.current_playback_context {
          ctx.repeat_state = repeat_state;
        }
      }
      Err(e) => {
        let mut app = self.app.lock().await;
        super::report_request_error(&mut app, anyhow!(e));
      }
    }
  }

  /// Sends the volume change to Spotify, either through the native streaming
  /// player or the Web API depending on which device is active.
  ///
  /// On success we clear the in-flight flag but keep `pending_volume` around.
  /// It only gets cleared when `get_current_playback` comes back with a matching
  /// volume — that's our signal that Spotify actually caught up.
  ///
  /// On error we bail and clear everything so the UI falls back to whatever
  /// the API last reported.
  async fn change_volume(&mut self, volume: u8) {
    if decoded_source_owns_playback(self).await {
      return;
    }

    match player_command_with_saved_device_retry(
      self,
      Method::PUT,
      "me/player/volume",
      &[("volume_percent", volume.to_string())],
      None,
    )
    .await
    {
      Ok(_) => {
        let mut app = self.app.lock().await;
        if let Some(ctx) = &mut app.current_playback_context {
          ctx.device.volume_percent = Some(volume.into());
        }
        app.runtime_state.volume_percent = volume.min(100);
        app.schedule_state_save(crate::core::state::PersistedRuntimeState::volume_percent(
          volume.min(100),
        ));
        app.is_volume_change_in_flight = false;
        app.last_dispatched_volume = Some(volume);
        // Keep pending_volume set — cleared when get_current_playback confirms
      }
      Err(e) => {
        self.app.lock().await.cancel_volume_change();
        let mut app = self.app.lock().await;
        super::report_request_error(&mut app, anyhow!(e));
      }
    }
  }

  async fn transfert_playback_to_device(&mut self, device_id: String, persist_device_id: bool) {
    // Both targets are wrong while a decoded source holds the sink: librespot
    // is paused or parked underneath, and the Web API transfer starts a second player.
    if decoded_source_owns_playback(self).await {
      self
        .show_status_message(
          self
            .strings()
            .await
            .status
            .infra
            .other_source_playing
            .to_string(),
          4,
        )
        .await;
      return;
    }
    // Enter on the parked spotatui row is the explicit rebuild.
    // A device change moves playback off the session's `from_tracks` load;
    // the app-owned shuffle order no longer describes what plays.

    if let Err(e) = self
      .spotify_api_request_json(
        Method::PUT,
        "me/player",
        &[],
        Some(json!({
          "device_ids": [device_id.clone()],
          "play": true
        })),
      )
      .await
    {
      let mut app = self.app.lock().await;
      super::report_request_error(&mut app, anyhow!(e));
    } else {
      let mut app = self.app.lock().await;
      if persist_device_id {
        app.remember_spotify_device(&device_id);
      }
      app.current_playback_context = None;
      app.poll_playback_soon();
    }
  }

  async fn ensure_playback_continues(&mut self, previous_track_id: String) {
    if !self.app.lock().await.native_context_should_drive() {
      info!("continuation for {previous_track_id}: skipped, another player owns the sink");
      return;
    }

    // Check if we are paused/stopped
    let context = self
      .spotify_get_typed::<Option<rspotify::model::CurrentPlaybackContext>>("me/player", &[])
      .await;

    if let Ok(Some(ctx)) = context {
      if !ctx.is_playing {
        let current_id = ctx.item.as_ref().and_then(|item| match item {
          PlayableItem::Track(t) => t.id.as_ref().map(|id| id.id().to_string()),
          PlayableItem::Episode(e) => Some(e.id.id().to_string()),
          _ => None,
        });
        let still_on_finished_track = current_id.as_deref().is_some_and(|current| {
          spotify_item_identity(current) == spotify_item_identity(&previous_track_id)
        }) && ctx
          .progress
          .map(|d: TimeDelta| d.num_milliseconds())
          .unwrap_or(0)
          == 0;

        if still_on_finished_track {
          log::info!(
            "continuation for {previous_track_id}: still on finished track, skipping ahead"
          );

          self.next_track().await;
        } else if current_id.is_some() {
          // Spirc may already have selected the next item but left it paused.
          // Resume that item instead of issuing another skip and losing a track.
          log::info!(
            "continuation for {previous_track_id}: resuming the already-selected next item"
          );
          self.start_playback(None, None, None, None).await;
        } else {
          warn!(
            "continuation for {previous_track_id}: paused with no current item; nothing to resume"
          );
        }
      } else {
        info!("continuation for {previous_track_id}: the API already reports playback running");
      }
    } else {
      warn!(
        "continuation for {previous_track_id}: no playback context from the API; nothing to resume"
      );
    }
  }

  async fn resume_spotify_context(
    &mut self,
    context_uri: Option<String>,
    resume_track_uri: Option<String>,
  ) {
    use crate::infra::network::ids;
    let context = context_uri.as_deref().and_then(ids::play_context_id);
    let track = resume_track_uri.as_deref().and_then(ids::playable_id);

    // Reuse the existing `start_playback` machinery (device activation/transfer
    // included). Passing the resume track as a single-item `uris` alongside the
    // context yields an offset-by-uri start (see `api_playback_offset_json` /
    // `native_load_request`), i.e. the context resumes at that track. A plain
    // `spirc.play()` can't do this after a direct `player.load`, which is why
    // the context is re-loaded here.
    match (context, track) {
      (Some(context), Some(track)) => {
        self
          .start_playback(Some(context), Some(vec![track]), None, None)
          .await;
      }
      (Some(context), None) => {
        self.start_playback(Some(context), None, None, None).await;
      }
      (None, Some(track)) => {
        self
          .start_playback(None, Some(vec![track]), None, None)
          .await;
      }
      (None, None) => {
        let mut app = self.app.lock().await;
        let strings = app.strings();
        app.set_status_message(strings.status.infra.queue_finished, 3);
      }
    }
  }

  async fn add_item_to_queue(&mut self, item: PlayableId<'static>) {
    match self
      .spotify_api_request_json(
        Method::POST,
        "me/player/queue",
        &[("uri", item.uri())],
        None,
      )
      .await
    {
      Ok(_) => {
        let mut app = self.app.lock().await;
        let strings = app.strings();
        app.set_status_message(strings.status.infra.queue_added.to_string(), 3);
        // The now playing panel lists the queue: show the new item now.
        app.request_up_next();
      }
      Err(e) => {
        let mut app = self.app.lock().await;
        super::report_request_error(&mut app, anyhow!(e));
      }
    }
  }

  async fn get_queue(&mut self) {
    match self
      .spotify_get_typed::<CurrentUserQueue>("me/player/queue", &[])
      .await
    {
      Ok(q) => {
        use crate::core::app::QueueState;
        use crate::infra::network::mapping;
        let domain_queue = QueueState {
          currently_playing: q
            .currently_playing
            .as_ref()
            .and_then(mapping::playable_info),
          queue: q.queue.iter().filter_map(mapping::playable_info).collect(),
        };
        let mut app = self.app.lock().await;
        app.queue = Some(domain_queue);
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::Queue);
      }
      Err(e) => {
        let mut app = self.app.lock().await;
        app.queue = None;
        // Bump on failure too: completion (not success) is what plugin data
        // requests wait on.
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::Queue);
        let strings = app.strings();
        app.set_status_message(strings.status.infra.queue_load_failed.to_string(), 3);
        log::warn!("get_queue failed: {}", e);
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use rspotify::model::{
    artist::SimplifiedArtist, idtypes::TrackId, track::FullTrack, SimplifiedAlbum,
  };
  use rspotify::prelude::Id;
  use std::collections::HashMap;

  fn playable_track(id: &str) -> PlayableId<'static> {
    PlayableId::Track(TrackId::from_id(id).unwrap().into_static())
  }

  #[test]
  fn player_context_name_reads_the_named_context() {
    let named = json!({ "context": { "uri": "spotify:playlist:x", "name": " Mix " } });
    assert_eq!(
      player_context_name(&named),
      Some(("spotify:playlist:x".to_string(), "Mix".to_string()))
    );
    for value in [
      json!({ "context": { "uri": "spotify:playlist:x", "name": null } }),
      json!({ "context": { "uri": "spotify:playlist:x", "name": "  " } }),
      json!({ "context": null }),
    ] {
      assert_eq!(player_context_name(&value), None, "{value}");
    }
  }

  #[test]
  fn no_active_device_error_matches_spotify_404_payload() {
    let e = anyhow!(
      "{}",
      r#"Spotify API 404 Not Found failed: {
  "error" : {
    "status" : 404,
    "message" : "Player command failed: No active device found",
    "reason" : "NO_ACTIVE_DEVICE"
  }
}"#
    );
    assert!(is_no_active_device_error(&e));
    assert!(!is_no_active_device_error(&anyhow!(
      "Spotify API 404 Not Found failed: Device not found"
    )));
  }

  /// Every classifier in this file matches on the *text* of a failure, and
  /// every test around them hand-builds that text with `anyhow!`. So a change
  /// to `SpotifyApiError`'s `Display` would stop spotatui recognising "no
  /// active device" at runtime while all of those tests still passed. This one
  /// renders a real error value through the real `Display` — endpoint and all
  /// — and re-asks the classifiers.
  #[test]
  fn the_real_error_text_still_reads_as_no_active_device() {
    let error: anyhow::Error = crate::infra::network::requests::SpotifyApiError {
      localized_body: None,
      status: reqwest::StatusCode::NOT_FOUND,
      body: r#"{"error":{"status":404,"message":"Player command failed: No active device found","reason":"NO_ACTIVE_DEVICE"}}"#
        .to_string(),
      detail: None,
      endpoint: Some("PUT /v1/me/player/play?device_id=1a2b3c".to_string()),
    }
    .into();
    let text = error.to_string();

    assert!(is_no_active_device_error(&error), "{text}");
    assert!(is_not_found_error(&error), "{text}");
    assert!(
      !crate::infra::network::requests::is_rate_limited_error(&error),
      "{text}"
    );
    assert!(
      !crate::infra::network::requests::is_transient_network_error(&error),
      "{text}"
    );
  }

  /// The playback poll's inline branches key off the bare status text.
  #[test]
  fn the_real_error_text_still_carries_the_status_the_playback_poll_matches() {
    for (status, needle) in [
      (401u16, "401"),
      (429, "Too Many Requests"),
      (503, "Service Unavailable"),
      (504, "504"),
    ] {
      let error: anyhow::Error = crate::infra::network::requests::SpotifyApiError {
        localized_body: None,
        status: reqwest::StatusCode::from_u16(status).unwrap(),
        body: "upstream said no".to_string(),
        detail: None,
        endpoint: Some("GET /v1/me/player?additional_types=episode,track".to_string()),
      }
      .into();

      assert!(error.to_string().contains(needle), "{error}");
    }
  }

  /// Regression test for `current_playback_poll_is_transient`: it used to
  /// hand-check `"error sending request for url"`, a needle `without_url()`
  /// deletes, which fell through to the full-screen error route on a dropped
  /// connection instead of retrying quietly. Binds a real listener and closes
  /// it immediately so nothing answers, then rebuilds the exact wrapping
  /// `get_current_playback` applies around the transport failure - a
  /// hand-built string using only the old long needle would not have caught
  /// this regression.
  #[tokio::test]
  async fn a_dropped_connection_still_reads_as_transient_after_the_url_is_stripped() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    let reqwest_err = reqwest::Client::new()
      .get(format!("http://{addr}/"))
      .send()
      .await
      .expect_err("nothing listens on the closed port");
    let err = anyhow!("Spotify API request failed: {}", reqwest_err.without_url());

    assert!(current_playback_poll_is_transient(&err), "{err}");
  }

  #[test]
  fn saved_device_retry_needs_the_error_and_a_device_and_no_native_claim() {
    assert_eq!(
      saved_device_retry(true, Some("dev1"), false),
      Some("dev1".to_string())
    );
    assert_eq!(saved_device_retry(true, Some("dev1"), true), None);
    assert_eq!(saved_device_retry(true, None, false), None);
    assert_eq!(saved_device_retry(false, Some("dev1"), false), None);
  }

  #[tokio::test]
  async fn an_idle_playback_response_clears_the_previous_remote_track() {
    use crate::core::app::App;
    use crate::core::test_helpers::playing_with_art;
    use crate::infra::media_metadata::current_playback_snapshot;
    use crate::infra::network::requests::fake::use_in_memory_spotify;
    use tokio::sync::Mutex;

    let mut app = App::default();
    app.current_playback_context = Some(playing_with_art("a", "https://example.invalid/art"));
    assert!(current_playback_snapshot(&app).is_some());
    let app = Arc::new(Mutex::new(app));
    let mut network = Network::new(Some(crate::core::auth::SpotifyLogin::new()), &app);
    let _spotify = use_in_memory_spotify(vec![("me/player", None, Value::Null)]);

    network.get_current_playback().await;

    let app = app.lock().await;
    assert!(app.api_error().is_empty());
    assert!(current_playback_snapshot(&app).is_none());
    assert!(!app.spotify_external_device_active());
  }

  #[tokio::test]
  async fn an_unrelated_playback_404_keeps_the_original_error_and_context() {
    use crate::core::app::App;
    use crate::core::test_helpers::playing_with_art;
    use crate::infra::media_metadata::current_playback_snapshot;
    use crate::infra::network::requests::{fake::use_scripted_spotify, SpotifyApiError};
    use tokio::sync::Mutex;

    let mut app = App::default();
    app.current_playback_context = Some(playing_with_art("a", "https://example.invalid/art"));
    let app = Arc::new(Mutex::new(app));
    let mut network = Network::new(Some(crate::core::auth::SpotifyLogin::new()), &app);
    let _spotify = use_scripted_spotify(|method, path| {
      assert_eq!(*method, Method::GET);
      assert_eq!(path, "me/player");
      Err(
        SpotifyApiError {
          status: reqwest::StatusCode::NOT_FOUND,
          body: "Playback metadata not found".into(),
          localized_body: None,
          detail: None,
          endpoint: None,
        }
        .into(),
      )
    });

    let error = network.get_current_playback().await.unwrap_err();

    assert!(is_not_found_error(&error), "{error}");
    let app = app.lock().await;
    assert!(current_playback_snapshot(&app).is_some());
    assert!(app.api_error().contains("Playback metadata not found"));
  }

  #[tokio::test]
  async fn pause_with_no_active_device_is_not_an_error() {
    use crate::core::app::{App, RouteId};
    use crate::infra::network::metadata::tests::{fake_spotify_login, read_http_request};
    use tokio::io::AsyncWriteExt;
    use tokio::sync::Mutex;

    tokio::time::timeout(std::time::Duration::from_secs(5), async {
      let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
      let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
      let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = read_http_request(&mut stream).await;
        assert!(request.starts_with("PUT /v1/me/player/pause"), "{request}");
        let body = r#"{"error":{"status":404,"message":"Player command failed: No active device found","reason":"NO_ACTIVE_DEVICE"}}"#;
        let response = format!(
          "HTTP/1.1 404 Not Found\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
          body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
      });

      let (tx, _rx) = std::sync::mpsc::channel();
      let app = Arc::new(Mutex::new(App::new(
        tx,
        crate::core::user_config::UserConfig::new(),
        Some(std::time::SystemTime::now()),
      )));
      let (spotify, _fake) = fake_spotify_login(base_url);
      let mut network = Network::new(Some(spotify), &app);

      network.pause_playback().await;
      server.await.unwrap();

      let app = app.lock().await;
      assert_eq!(app.api_error(), "");
      assert_ne!(app.get_current_route().id, RouteId::Error);
    })
    .await
    .expect("pause test timed out");
  }

  #[tokio::test]
  async fn only_a_successful_command_polls_sooner() {
    use crate::core::app::App;
    use crate::infra::network::metadata::tests::{fake_spotify_login, read_http_request};
    use tokio::io::AsyncWriteExt;
    use tokio::sync::Mutex;

    // Generous: every HTTP test shares the API pacing limiter.
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
      let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
      let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
      let server = tokio::spawn(async move {
        let forbidden = r#"{"error":{"status":403,"message":"Restricted device"}}"#;
        for response in [
          format!(
            "HTTP/1.1 403 Forbidden\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{forbidden}",
            forbidden.len()
          ),
          "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n".to_string(),
        ] {
          let (mut stream, _) = listener.accept().await.unwrap();
          let request = read_http_request(&mut stream).await;
          assert!(request.starts_with("POST /v1/me/player/next"), "{request}");
          stream.write_all(response.as_bytes()).await.unwrap();
        }
      });

      let (tx, _rx) = std::sync::mpsc::channel();
      let app = Arc::new(Mutex::new(App::new(
        tx,
        crate::core::user_config::UserConfig::new(),
        Some(std::time::SystemTime::now()),
      )));
      let (spotify, _fake) = fake_spotify_login(base_url);
      let network = Network::new(Some(spotify), &app);
      let failed =
        player_command_with_saved_device_retry(&network, Method::POST, "me/player/next", &[], None)
          .await;
      assert!(failed.is_err());
      assert!(app.lock().await.command_poll_at().is_none());

      let sent_at = Instant::now();
      player_command_with_saved_device_retry(&network, Method::POST, "me/player/next", &[], None)
        .await
        .unwrap();
      server.await.unwrap();
      // About a second after the command went through.
      assert!(app
        .lock()
        .await
        .command_poll_at()
        .is_some_and(|at| at >= sent_at + std::time::Duration::from_secs(1)));
    })
    .await
    .unwrap();
  }

  #[allow(deprecated)]
  fn full_track(id: &str, name: &str) -> PlayableItem {
    PlayableItem::Track(FullTrack {
      album: SimplifiedAlbum {
        name: "Album".to_string(),
        ..Default::default()
      },
      artists: vec![SimplifiedArtist {
        name: "Artist".to_string(),
        ..Default::default()
      }],
      available_markets: Vec::new(),
      disc_number: 1,
      duration: TimeDelta::milliseconds(180_000),
      explicit: false,
      external_ids: HashMap::new(),
      external_urls: HashMap::new(),
      href: None,
      id: Some(TrackId::from_id(id).unwrap().into_static()),
      is_local: false,
      is_playable: Some(true),
      linked_from: None,
      restrictions: None,
      name: name.to_string(),
      popularity: 50,
      preview_url: None,
      track_number: 1,
      r#type: rspotify::model::Type::Track,
    })
  }

  #[test]
  fn trim_api_playback_uris_leaves_small_requests_unchanged() {
    let uris = vec![
      playable_track("0000000000000000000001"),
      playable_track("0000000000000000000002"),
    ];

    let (trimmed, offset) = trim_api_playback_uris(uris.clone(), Some(1));

    assert_eq!(trimmed, uris);
    assert_eq!(offset, Some(1));
  }

  #[test]
  fn trim_api_playback_uris_keeps_selected_track_inside_window() {
    let uris = (0..150)
      .map(|index| playable_track(&format!("{index:022}")))
      .collect::<Vec<_>>();

    let (trimmed, offset) = trim_api_playback_uris(uris.clone(), Some(60));

    assert_eq!(trimmed.len(), MAX_API_PLAYBACK_URIS);
    assert_eq!(offset, Some(20));
    assert_eq!(trimmed[offset.unwrap()].uri(), uris[60].uri());
  }

  #[test]
  fn trim_api_playback_uris_slides_window_near_end() {
    let uris = (0..150)
      .map(|index| playable_track(&format!("{index:022}")))
      .collect::<Vec<_>>();

    let (trimmed, offset) = trim_api_playback_uris(uris.clone(), Some(149));

    assert_eq!(trimmed.len(), MAX_API_PLAYBACK_URIS);
    assert_eq!(offset, Some(99));
    assert_eq!(trimmed[offset.unwrap()].uri(), uris[149].uri());
  }

  #[test]
  fn api_playback_offset_uses_track_uri_for_context_playback() {
    let uris = vec![
      playable_track("0000000000000000000001"),
      playable_track("0000000000000000000002"),
    ];

    let offset = api_playback_offset_json(Some(&uris), Some(1));

    assert_eq!(
      offset,
      Some(json!({ "uri": "spotify:track:0000000000000000000001" }))
    );
  }

  #[test]
  fn api_playback_offset_uses_position_for_uri_list_playback() {
    let offset = api_playback_offset_json(None, Some(1));

    assert_eq!(offset, Some(json!({ "position": 1 })));
  }

  #[test]
  fn api_playback_offset_falls_back_to_position_when_context_has_no_uri() {
    let offset = api_playback_offset_json(None, Some(3));

    assert_eq!(offset, Some(json!({ "position": 3 })));
  }

  #[test]
  fn api_confirms_native_info_when_names_match() {
    let item = full_track("0000000000000000000001", "Current Song");

    assert!(api_confirms_native_info_is_current(
      "Current Song",
      &item,
      Some("different-id")
    ));
  }

  #[test]
  fn api_confirms_native_info_when_current_id_matches_even_if_name_differs() {
    let item = full_track("0000000000000000000001", "Stranger Thing");

    assert!(api_confirms_native_info_is_current(
      "Greater Together",
      &item,
      Some("0000000000000000000001")
    ));
  }

  #[test]
  fn api_does_not_confirm_stale_api_item_for_different_native_track() {
    let item = full_track("0000000000000000000001", "Old API Song");

    assert!(!api_confirms_native_info_is_current(
      "New Native Song",
      &item,
      Some("0000000000000000000002")
    ));
  }

  /// With neither a context uri nor a resume track, resuming has nothing to do:
  /// it reports the queue as finished rather than issuing a playback request.
  #[tokio::test]
  async fn resume_spotify_context_with_nothing_known_finishes_the_queue() {
    use crate::core::app::App;
    use crate::core::user_config::UserConfig;
    use std::sync::mpsc::channel;
    use std::time::SystemTime;

    let (io_tx, _rx) = channel();
    let app = std::sync::Arc::new(tokio::sync::Mutex::new(App::new(
      io_tx,
      UserConfig::new(),
      Some(SystemTime::now()),
    )));
    // No Spotify client is needed: the both-None arm never reaches `spotify()`.
    let mut network = Network::new(None, &app);

    network.resume_spotify_context(None, None).await;

    let guard = app.lock().await;
    assert_eq!(guard.status_message(), Some("Queue finished"));
  }

  #[tokio::test]
  async fn a_decoded_owner_refuses_the_end_of_track_continuation() {
    use crate::core::app::App;
    use crate::core::source::Source;
    use crate::core::user_config::UserConfig;
    use std::sync::mpsc::channel;
    use std::time::SystemTime;

    let (io_tx, rx) = channel();
    let mut seeded = App::new(io_tx, UserConfig::new(), Some(SystemTime::now()));
    seeded.claim_decoded_sink(Source::YouTube);
    let app = std::sync::Arc::new(tokio::sync::Mutex::new(seeded));
    // No Spotify client: reaching the `me/player` GET panics in `spotify()`.
    let mut network = Network::new(None, &app);

    network
      .ensure_playback_continues("0000000000000000000001".to_string())
      .await;

    assert!(rx.try_recv().is_err());
  }

  #[tokio::test]
  async fn transfer_to_an_external_device_is_refused_while_a_decoded_source_owns_playback() {
    use crate::core::app::App;
    use crate::core::source::Source;
    use crate::core::user_config::UserConfig;
    use std::sync::mpsc::channel;
    use std::time::SystemTime;

    let (io_tx, _rx) = channel();
    let mut seeded = App::new(io_tx, UserConfig::new(), Some(SystemTime::now()));
    seeded.claim_decoded_sink(Source::YouTube);
    let app = std::sync::Arc::new(tokio::sync::Mutex::new(seeded));
    // No Spotify client: reaching the `me/player` PUT panics in `spotify()`.
    let mut network = Network::new(None, &app);

    network
      .transfert_playback_to_device("external-device".to_string(), true)
      .await;

    assert_eq!(
      app.lock().await.status_message(),
      Some("Another source owns playback")
    );
    assert!(app.lock().await.saved_spotify_device_id().is_none());
  }
}
