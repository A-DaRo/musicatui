//! The 30-second sample of a previewed track. Its stream is resolved with yt-dlp, played through
//! a player of its own, and stopped when the sample length is reached, when the stop flag is set
//! (Esc or `v`), when the stream ends, or when main playback becomes audible (which silences the
//! sample: one audible player per process). The app paused the main playback when the sample
//! began; finishing the sample resumes it when it was playing and the sample was not silenced by
//! main playback.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::core::app::{App, SAMPLE_SECONDS};
use crate::infra::audio::LocalPlayer;
use crate::infra::youtube::site::Site;

/// How often the sample checks its stop flag and its length.
const POLL: Duration = Duration::from_millis(200);

/// Runs sample `id` of `uri` to its end. Meant to be spawned: it sleeps for the sample's length.
pub(crate) async fn run_player_sample(app: Arc<Mutex<App>>, id: u64, uri: String) {
  let Some(stop) = app.lock().await.player_sample_stop(id) else {
    return;
  };
  let outcome = play(&app, id, &uri, &stop).await;
  let mut guard = app.lock().await;
  // A sample that main playback silenced must not resume the main playback it was paused for.
  let yielded = matches!(outcome, Ok(true));
  if let Err(reason) = &outcome {
    let message = crate::core::i18n::format_template(
      guard.strings().screens.player_sample_failed,
      &[("reason", reason.as_str())],
    );
    guard.set_error_status_message(message, 6);
  }
  guard.finish_player_sample(id, yielded);
}

/// Plays the sample. `Ok(true)` when main playback silenced it before its end.
async fn play(
  app: &Arc<Mutex<App>>,
  id: u64,
  uri: &str,
  stop: &Arc<AtomicBool>,
) -> Result<bool, String> {
  let (site, target) = Site::target_from_uri(uri).map_err(|error| error.to_string())?;
  let source = super::dispatch::build_source(app).await;
  let url = source
    .stream_url(site, &target)
    .await
    .map_err(|error| error.to_string())?;
  if stop.load(Ordering::SeqCst) {
    return Ok(false);
  }
  let player = tokio::task::spawn_blocking(LocalPlayer::new_sample)
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
  let player = Arc::new(player);
  // Registered before the stage: main playback that starts from here on silences this sample.
  LocalPlayer::register_sample(&player);
  let outcome = play_registered(app, id, &player, &url, stop).await;
  LocalPlayer::unregister_sample(&player);
  let yielded = player.yielded_to_main();
  player.stop_detached();
  outcome.map(|()| yielded)
}

/// The sample's audio, once its player is registered.
async fn play_registered(
  app: &Arc<Mutex<App>>,
  id: u64,
  player: &Arc<LocalPlayer>,
  url: &str,
  stop: &Arc<AtomicBool>,
) -> Result<(), String> {
  let volume = app.lock().await.runtime_state.volume_percent;
  player.set_volume(volume);
  let stage = player.begin_stage();
  let staging = Arc::clone(player);
  let location = std::path::PathBuf::from(url);
  tokio::task::spawn_blocking(move || staging.stage_file_at(stage, &location))
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;

  // Staged paused: start it now, unless main playback already silenced the sample.
  player.play_sample();
  app.lock().await.player_sample_started(id);
  let began = Instant::now();
  let length = Duration::from_secs(SAMPLE_SECONDS);
  loop {
    tokio::time::sleep(POLL).await;
    if stop.load(Ordering::SeqCst)
      || player.yielded_to_main()
      || began.elapsed() >= length
      || player.is_finished()
    {
      break;
    }
  }
  if let Some(error) = player.take_load_error() {
    return Err(error);
  }
  Ok(())
}
