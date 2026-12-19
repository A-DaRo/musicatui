//! YouTube search/playback routing.
//!
//! [`route_youtube_event`] is called from the runtime IoEvent pump *after* the
//! local/Subsonic/radio dispatches and *before* `handle_network_event`. When an
//! event targets the YouTube source (a search request, or a `youtube:` playback
//! URI) it is handled here and consumed; otherwise it falls through to the
//! normal Spotify dispatch.
//!
//! ## Decoupling & device ownership
//!
//! YouTube playback owns a single piece of state, [`App::youtube_playback`],
//! and never writes Spotify/librespot fields — the playbar reads progress/pause
//! live from the player. Only one backend holds the audio device at a time:
//! starting YouTube pauses or parks librespot **and** tears down any local/Subsonic/
//! radio session; the reciprocal teardowns live in those sources' start paths.
//!
//! ## Streaming
//!
//! Each video's audio is downloaded by `yt-dlp` to a tempfile (off the `App`
//! lock — this is the slowest download window of any source), then played from
//! disk through the shared [`LocalPlayer`]. Like Subsonic, a download failure
//! tears the session down rather than skipping past, so a broken extractor or
//! dead network can't cascade error toasts across the whole queue.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tempfile::NamedTempFile;
use tokio::sync::Mutex;

use super::site::Site;
use super::{
  is_youtube_uri, next_fetch_id, uri_for_video_id, video_id_from_uri, YouTubePlaybackState,
  YouTubeSource,
};
use crate::core::app::App;
use crate::core::plugin_api::TrackInfo;
use crate::core::source::{Searcher, Source};
use crate::infra::audio::LocalPlayer;
use crate::infra::network::IoEvent;
use crate::infra::queue::{
  advance_index, apply_resolved, is_placeholder, replay_file, snapshot_tracks, ResumePoint,
};

/// Skip direction within the YouTube queue.
#[derive(Clone, Copy)]
enum Direction {
  Next,
  Prev,
}

/// Intercept events that target the YouTube source.
///
/// Returns `true` if the event was handled (and must **not** be forwarded to
/// the Spotify network), `false` to let the normal dispatch run.
pub async fn route_youtube_event(app: &Arc<Mutex<App>>, event: &IoEvent) -> bool {
  match event {
    IoEvent::GetYouTubeSearchResults(query, source_rev, generation) => {
      let task_app = Arc::clone(app);
      let (query, source_rev, generation) = (query.clone(), *source_rev, *generation);
      track_youtube_search(app, generation, source_rev, async move {
        run_youtube_search(&task_app, &query, source_rev, generation).await;
      })
      .await;
      true
    }
    IoEvent::GetSiteSearchResults(source, query, source_rev) => {
      let task_app = Arc::clone(app);
      let (source, query, source_rev) = (*source, query.clone(), *source_rev);
      tokio::spawn(async move {
        run_site_search(&task_app, source, &query, source_rev).await;
      });
      true
    }
    IoEvent::GetMultiSourceSearch(site, query, generation) => {
      let task_app = Arc::clone(app);
      let (site, query, generation) = (*site, query.clone(), *generation);
      tokio::spawn(async move {
        run_multi_source_search(&task_app, site, &query, generation).await;
      });
      true
    }
    IoEvent::GetCollectionTracks(collection, generation) => {
      let task_app = Arc::clone(app);
      let (collection, generation) = (collection.clone(), *generation);
      tokio::spawn(async move {
        run_collection_tracks(&task_app, collection, generation).await;
      });
      true
    }
    IoEvent::GetImportPicker(generation) => {
      let task_app = Arc::clone(app);
      let generation = *generation;
      tokio::spawn(async move {
        run_import_picker(&task_app, generation).await;
      });
      true
    }
    IoEvent::ImportPlaylist(collection) => {
      let task_app = Arc::clone(app);
      let collection = collection.clone();
      tokio::spawn(async move {
        run_import(&task_app, collection).await;
      });
      true
    }
    IoEvent::GetYouTubePlaylists => {
      load_playlists(app).await;
      // The sidebar's cross playlists come from a file the CLI and the browser
      // add-on write, so they are read again whenever the YouTube sidebar loads.
      super::cross::load_summaries(app).await;
      true
    }
    IoEvent::GetYouTubeTracks(uri, epoch) => {
      load_playlist_tracks(app, uri, *epoch).await;
      true
    }
    IoEvent::CreateYouTubePlaylist(name) => {
      create_playlist(app, name).await;
      true
    }
    IoEvent::DeleteYouTubePlaylist(uri) => {
      delete_playlist(app, uri).await;
      true
    }
    IoEvent::AddTrackToYouTubePlaylist(playlist_ref, video_ref) => {
      add_track_to_playlist(app, playlist_ref, video_ref).await;
      true
    }
    IoEvent::RemoveTrackFromYouTubePlaylist(playlist_ref, video_ref) => {
      remove_track_from_playlist(app, playlist_ref, video_ref).await;
      true
    }
    // With mpv a YouTube track streams through the native queue, as Bandcamp and SoundCloud do.
    IoEvent::StartPlayback(None, Some(uris), offset)
      if crate::infra::audio::mpv_enabled() && uris.first().is_some_and(|u| is_youtube_uri(u)) =>
    {
      super::cross::play_direct_site(app, uris, offset.unwrap_or(0)).await;
      true
    }
    IoEvent::StartPlayback(Some(uri), _, _)
      if crate::infra::audio::mpv_enabled() && is_youtube_uri(uri) =>
    {
      super::cross::play_direct_site(app, std::slice::from_ref(uri), 0).await;
      true
    }
    // Start a queue of youtube videos: queue all and start at the offset.
    IoEvent::StartPlayback(None, Some(uris), offset)
      if uris.first().is_some_and(|u| is_youtube_uri(u)) =>
    {
      start_youtube_queue(app, uris, offset.unwrap_or(0)).await;
      true
    }
    // A single youtube video with no surrounding list: a one-track queue.
    IoEvent::StartPlayback(Some(uri), _, _) if is_youtube_uri(uri) => {
      start_youtube_queue(app, std::slice::from_ref(uri), 0).await;
      true
    }
    // Bandcamp and SoundCloud tracks play through the native queue, the same
    // decoded path as a queued item. Handled here so a direct start never
    // reaches the Spotify fallback.
    IoEvent::StartPlayback(Some(uri), _, _) if is_direct_only_site_uri(uri) => {
      super::cross::play_direct_site(app, std::slice::from_ref(uri), 0).await;
      true
    }
    IoEvent::StartPlayback(None, Some(uris), offset)
      if uris.first().is_some_and(|u| is_direct_only_site_uri(u)) =>
    {
      super::cross::play_direct_site(app, uris, offset.unwrap_or(0)).await;
      true
    }
    IoEvent::PlayCrossPlaylist(name, start, shuffle) => {
      super::cross::play_cross_playlist(app, name, *start, *shuffle).await;
      true
    }
    IoEvent::LoadHomeMixes(generation) => {
      super::mix::load_home_mixes(app, *generation).await;
      true
    }
    IoEvent::StartHomeMix { shuffle } => {
      super::mix::start_home_mix(app, *shuffle).await;
      true
    }
    IoEvent::RefillPlayQueue(request) => {
      super::mix::refill_play_queue(app, request).await;
      true
    }
    IoEvent::PreviewMix {
      title,
      origin,
      engine,
    } => {
      super::mix::preview_mix(app, title, origin, *engine).await;
      true
    }
    // The sample sleeps for its whole length, so it runs on its own task, off the pump.
    IoEvent::StartPlayerSample { id, uri } => {
      tokio::spawn(super::sample::run_player_sample(
        Arc::clone(app),
        *id,
        uri.clone(),
      ));
      true
    }
    IoEvent::FillCrossCopies {
      playlist,
      artist,
      title,
      duration_ms,
    } => {
      super::cross::fill_cross_copies(app, playlist, artist, title, *duration_ms).await;
      true
    }
    // Downloads take minutes, so each playlist's run has its own task, off the pump.
    IoEvent::DownloadOfflinePlaylist { playlist } => {
      tokio::spawn(crate::infra::offline::run_download(
        Arc::clone(app),
        playlist.clone(),
      ));
      true
    }
    // The platform call waits on the network, so it runs on its own task, off the pump.
    IoEvent::SetPlatformLike {
      uri,
      liked,
      album_wishlisted,
    } => {
      tokio::spawn(super::likes::run_platform_like(
        Arc::clone(app),
        uri.clone(),
        *liked,
        *album_wishlisted,
      ));
      true
    }
    // The lookup is a signed-out page read, so it runs on its own task, off the pump.
    IoEvent::ResolveTrackArt { uri, generation } => {
      tokio::spawn(super::track_art::run_resolve_track_art(
        Arc::clone(app),
        uri.clone(),
        *generation,
      ));
      true
    }
    // Bare "resume current" — ours only while YouTube owns the session.
    IoEvent::StartPlayback(None, None, None) => set_paused(app, false).await,
    // Any other start is a local/Subsonic/radio/Spotify play: relinquish the
    // device, then let the normal dispatch run.
    IoEvent::StartPlayback(..) => {
      teardown_youtube(app).await;
      false
    }
    #[cfg(feature = "streaming")]
    IoEvent::ReplayStartPlayback(request) => {
      // A dead replay (expired, or its request cancelled or superseded in
      // flight) must not stop the YouTube session; the network handler applies
      // the same rule.
      if app.lock().await.retire_expired_replay(request) {
        return true;
      }
      teardown_youtube(app).await;
      false
    }
    IoEvent::PausePlayback => set_paused(app, true).await,
    IoEvent::Seek(position_ms) => match player(app).await {
      Some(p) => {
        let _ = p.seek(Duration::from_millis(*position_ms as u64));
        true
      }
      None => false,
    },
    IoEvent::ChangeVolume(volume) => match player(app).await {
      Some(p) => {
        p.set_volume(*volume);
        let mut app = app.lock().await;
        app.runtime_state.volume_percent = *volume;
        app.schedule_state_save(crate::core::state::PersistedRuntimeState::volume_percent(
          *volume,
        ));
        true
      }
      None => false,
    },
    IoEvent::NextTrack => skip(app, Direction::Next).await,
    IoEvent::PreviousTrack | IoEvent::ForcePreviousTrack => skip(app, Direction::Prev).await,
    // Repeat-one auto-advance: replay the current video (dispatched by the runner
    // tick only while YouTube owns the session).
    IoEvent::ReplayCurrentTrack => replay_current(app).await,
    // Explicit repeat-mode set (e.g. a plugin's `set_repeat`): store it as the
    // decoded repeat mode while a queueable decoded source owns playback (the
    // method's ownership gate excludes a context suspended under the native
    // queue), so it never reaches the Spotify context.
    IoEvent::Repeat(state) => app.lock().await.set_decoded_repeat_from_state(*state),
    _ => false,
  }
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

/// Bandcamp and SoundCloud URIs, which play only through the native queue.
fn is_direct_only_site_uri(uri: &str) -> bool {
  matches!(Site::from_uri(uri), Some(Site::Bandcamp | Site::SoundCloud))
}

/// How long one source may take in the combined search. The source's own timeouts
/// are shorter in most cases; this one bounds the rest, so one slow source never
/// holds its box open for the others. YouTube Music answers three filtered searches
/// (songs, albums, playlists) one after another, so this bound covers all three.
const MULTI_SEARCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// How long a collection's track listing may take, the yt-dlp call and the page read each
/// bounded by their own timeouts inside it.
const COLLECTION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// One source's tracks and the albums and playlists it found for a query.
type SourceAnswer = (Vec<TrackInfo>, Vec<crate::core::app::SearchCollection>);

/// Search one source for the combined search. A source's track search failing fails the box;
/// a failed album or playlist search only leaves its rows out.
async fn search_one_site(
  app: &Arc<Mutex<App>>,
  site: crate::core::app::SearchSite,
  query: &str,
) -> Result<SourceAnswer> {
  use crate::core::app::SearchSite;
  match site {
    SearchSite::YouTubeMusic => {
      let source = build_source(app).await;
      let (tracks, collections) = tokio::join!(
        source.search_music_tracks(query),
        source.search_music_collections(query)
      );
      let tracks = tracks?;
      let collections = collections.unwrap_or_else(|error| {
        log::info!("YouTube Music collection search failed: {error:#}");
        Vec::new()
      });
      Ok((tracks, collections))
    }
    SearchSite::SoundCloud => {
      let source = build_source(app).await;
      let (hits, collections) = tokio::join!(
        source.search_soundcloud(query),
        source.soundcloud_set_collections(query)
      );
      let hits = hits?;
      let tracks = hits
        .iter()
        .filter_map(|hit| hit.track_info().ok())
        .collect::<Vec<TrackInfo>>();
      let collections = collections.unwrap_or_else(|error| {
        log::info!("SoundCloud set search failed: {error:#}");
        Vec::new()
      });
      Ok((tracks, collections))
    }
    SearchSite::Bandcamp => {
      let source = build_source(app).await;
      let (hits, collections) = tokio::join!(
        source.search_bandcamp(query),
        source.bandcamp_album_collections(query)
      );
      let hits = hits?;
      let tracks = hits
        .iter()
        .filter_map(|hit| hit.track_info().ok())
        .collect::<Vec<TrackInfo>>();
      let collections = collections.unwrap_or_else(|error| {
        log::info!("Bandcamp album search failed: {error:#}");
        Vec::new()
      });
      Ok((tracks, collections))
    }
  }
}

/// Run one source's part of the combined search and report its outcome under
/// `generation`. A failure or a timeout becomes that box's text, not an error
/// status, so the other boxes are unaffected.
async fn run_multi_source_search(
  app: &Arc<Mutex<App>>,
  site: crate::core::app::SearchSite,
  query: &str,
  generation: u64,
) {
  let outcome =
    match tokio::time::timeout(MULTI_SEARCH_TIMEOUT, search_one_site(app, site, query)).await {
      Ok(Ok(answer)) => Ok(answer),
      Ok(Err(error)) => {
        let guard = app.lock().await;
        Err(super::error_detail(&guard.strings().status.infra, &error))
      }
      Err(_) => Err(format!(
        "{} did not answer within {} seconds",
        site.title(),
        MULTI_SEARCH_TIMEOUT.as_secs()
      )),
    };
  app
    .lock()
    .await
    .set_multi_source_answer(generation, site, outcome);
}

/// List the tracks of an album or playlist the combined search found, and report them under
/// the request's generation. A failure or a timeout is reported as the request's failure.
async fn run_collection_tracks(
  app: &Arc<Mutex<App>>,
  collection: crate::core::app::SearchCollection,
  generation: u64,
) {
  let outcome = list_collection(app, &collection)
    .await
    .map(|listing| listing.tracks);
  app.lock().await.set_collection_tracks(generation, outcome);
}

/// The title and tracks of one collection, bounded by the listing timeout. A failure is the
/// reason the user sees.
async fn list_collection(
  app: &Arc<Mutex<App>>,
  collection: &crate::core::app::SearchCollection,
) -> Result<crate::core::app::CollectionListing, String> {
  let listing = async { build_source(app).await.collection_listing(collection).await };
  match tokio::time::timeout(COLLECTION_TIMEOUT, listing).await {
    Ok(Ok(listing)) => Ok(listing),
    Ok(Err(error)) => {
      let guard = app.lock().await;
      Err(super::error_detail(&guard.strings().status.infra, &error))
    }
    Err(_) => Err(format!(
      "listing did not answer within {} seconds",
      COLLECTION_TIMEOUT.as_secs()
    )),
  }
}

/// Lists the signed-in accounts' playlists for the import picker. An account that is not signed
/// in, or whose playlists cannot be read, is a note under the picker rather than a failure.
async fn run_import_picker(app: &Arc<Mutex<App>>, generation: u64) {
  let source = build_source(app).await;
  let mut rows = Vec::new();
  let mut notes = Vec::new();
  if source.youtube_signed_in() {
    match source.youtube_library_playlists().await {
      Ok(found) if found.is_empty() => {
        log::info!("import picker: the YouTube Music library answered no playlists");
        notes.push("YouTube Music: no playlists".to_string());
      }
      Ok(found) => {
        log::info!(
          "import picker: {} YouTube Music library playlists",
          found.len()
        );
        rows.extend(found);
      }
      Err(error) => {
        let reason = format!("{error:#}");
        log::info!("import picker: YouTube Music library failed: {reason}");
        notes.push(format!("YouTube Music: failed: {reason}"));
      }
    }
  } else {
    notes.push("sign in: webtoken login youtube".to_string());
  }
  if source.soundcloud_signed_in() {
    match source.soundcloud_own_playlists().await {
      Ok(found) if found.is_empty() => notes.push("SoundCloud: no playlists".to_string()),
      Ok(found) => rows.extend(found),
      Err(error) => {
        let reason = format!("{error:#}");
        log::info!("import picker: SoundCloud playlists failed: {reason}");
        notes.push(format!("SoundCloud: failed: {reason}"));
      }
    }
  } else {
    notes.push("sign in: webtoken login soundcloud".to_string());
  }
  app.lock().await.set_import_picker(generation, rows, notes);
}

/// Lists a playlist the user typed or picked, then hands the result to the Playlists view, which
/// creates the playlist.
async fn run_import(app: &Arc<Mutex<App>>, collection: crate::core::app::SearchCollection) {
  let outcome = list_collection(app, &collection).await;
  app.lock().await.finish_import(collection, outcome);
}

/// Search SoundCloud or Bandcamp and publish the tracks if this search is still
/// the current one. The source revision decides that, as for the other searches.
async fn run_site_search(app: &Arc<Mutex<App>>, source: Source, query: &str, source_rev: u64) {
  let hits = match source {
    Source::SoundCloud => build_source(app).await.search_soundcloud(query).await,
    Source::Bandcamp => build_source(app).await.search_bandcamp(query).await,
    _ => return,
  };
  let mut guard = app.lock().await;
  match hits {
    Ok(hits) => {
      let tracks: Vec<TrackInfo> = hits
        .iter()
        .filter_map(|hit| hit.track_info().ok())
        .collect();
      guard.show_source_search_tracks_if_current(source_rev, query, tracks);
    }
    Err(error) => {
      let name = source.label();
      let message = {
        let strings = guard.strings();
        strings
          .status
          .infra
          .site_search_failed(name, &super::error_detail(&strings.status.infra, &error))
      };
      guard.set_status_message(message, 6);
    }
  }
}

/// Build a [`YouTubeSource`] from the user config (`behavior.ytdlp_path`
/// override, else `yt-dlp` on `$PATH`). Unlike Subsonic there is nothing that
/// can be "unconfigured" — a missing binary surfaces as an actionable error
/// from the first search instead.
pub(crate) async fn build_source(app: &Arc<Mutex<App>>) -> YouTubeSource {
  let ytdlp_path = app.lock().await.user_config.behavior.ytdlp_path.clone();
  YouTubeSource::new(ytdlp_path)
}

/// Run the newest search on its own task, so a slow search never holds up
/// the pump. A search that is no longer the newest does not start.
async fn track_youtube_search<F>(
  app: &Arc<Mutex<App>>,
  generation: u64,
  source_rev: u64,
  search: F,
) -> Option<tokio::task::JoinHandle<()>>
where
  F: std::future::Future<Output = ()> + Send + 'static,
{
  let mut guard = app.lock().await;
  if !guard.is_newest_youtube_search(generation, source_rev) {
    return None;
  }
  let task = tokio::spawn(search);
  guard.replace_youtube_search(task.abort_handle());
  Some(task)
}

/// Run a YouTube search and populate `app.search_results`. Like the Subsonic
/// M2 search, only the songs block is populated — each row is a video; Enter
/// dispatches the `youtube:` URIs back through this module.
async fn run_youtube_search(app: &Arc<Mutex<App>>, query: &str, source_rev: u64, generation: u64) {
  if !app
    .lock()
    .await
    .is_newest_youtube_search(generation, source_rev)
  {
    return;
  }
  let source = build_source(app).await;
  run_youtube_search_with(app, source_rev, generation, query, source.search(query)).await;
}

async fn run_youtube_search_with<F>(
  app: &Arc<Mutex<App>>,
  source_rev: u64,
  generation: u64,
  query: &str,
  search: F,
) where
  F: std::future::Future<Output = Result<super::SearchResults>>,
{
  match search.await {
    Ok(results) => {
      let mut guard = app.lock().await;
      if guard.is_newest_youtube_search(generation, source_rev) {
        guard.show_source_search_tracks_if_current(source_rev, query, results.tracks);
      }
    }
    Err(e) => {
      let mut guard = app.lock().await;
      if guard.is_newest_youtube_search(generation, source_rev) {
        let message = {
          let strings = &guard.strings().status.infra;
          strings.youtube_search_failed(&super::error_detail(strings, &e))
        };
        guard.set_status_message(message, 6);
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Local playlists (youtube_playlists.yml)
// ---------------------------------------------------------------------------

/// Run a load→mutate→save transaction against the playlists file on the
/// blocking pool (never on the async executor, and never under the `App`
/// lock). Returns whatever the mutation returns.
async fn with_playlists_file<T, F>(mutate: F) -> Result<T>
where
  T: Send + 'static,
  F: FnOnce(&mut super::playlists::PlaylistsFile) -> Result<T> + Send + 'static,
{
  tokio::task::spawn_blocking(move || {
    let path = super::playlists::default_playlists_path()?;
    let mut file = super::playlists::load(&path)?;
    let out = mutate(&mut file)?;
    super::playlists::save(&path, &file)?;
    Ok(out)
  })
  .await
  .context("YouTube playlists task failed")?
}

/// Read-only load of the playlists file on the blocking pool.
async fn read_playlists_file() -> Result<super::playlists::PlaylistsFile> {
  tokio::task::spawn_blocking(|| {
    let path = super::playlists::default_playlists_path()?;
    super::playlists::load(&path)
  })
  .await
  .context("YouTube playlists task failed")?
}

/// Refresh the sidebar list in `App` from an already-loaded file.
async fn publish_playlists(app: &Arc<Mutex<App>>, file: &super::playlists::PlaylistsFile) {
  let infos: Vec<_> = file
    .playlists
    .iter()
    .map(super::playlists::playlist_to_info)
    .collect();
  *app.lock().await.youtube_playlists_mut() = infos;
}

/// Load `youtube_playlists.yml` into the sidebar.
async fn load_playlists(app: &Arc<Mutex<App>>) {
  match read_playlists_file().await {
    Ok(file) => publish_playlists(app, &file).await,
    Err(e) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_playlists_failed(&e.to_string()),
      )
      .await
    }
  }
}

/// Open a playlist's saved tracks in the shared track table.
async fn load_playlist_tracks(app: &Arc<Mutex<App>>, uri: &str, epoch: u64) {
  if !app.lock().await.is_current_source_track_table_load(epoch) {
    return;
  }
  let result = read_playlists_file().await.map(|file| {
    super::playlists::find_playlist(&file, uri).map(|playlist| {
      playlist
        .tracks
        .iter()
        .map(super::playlists::stored_to_track_info)
        .collect()
    })
  });
  let mut app = app.lock().await;
  if !app.is_current_source_track_table_load(epoch) {
    return;
  }
  let strings = app.strings();
  let message = match result {
    Ok(Some(rows)) => {
      app.set_source_track_table(
        uri,
        rows,
        crate::core::app::TrackTableContext::YouTubePlaylist,
      );
      app.youtube_open_playlist = Some(uri.to_string());
      return;
    }
    Ok(None) => strings.status.infra.youtube_playlist_missing.to_string(),
    Err(e) => strings
      .status
      .infra
      .youtube_playlists_failed(&e.to_string()),
  };
  app.set_error_status_message(message, 6);
}

/// Create a playlist and refresh the sidebar.
async fn create_playlist(app: &Arc<Mutex<App>>, name: &str) {
  let name_owned = name.to_string();
  let result = with_playlists_file(move |file| {
    super::playlists::create_playlist(file, &name_owned)?;
    Ok(file.clone())
  })
  .await;
  match result {
    Ok(file) => {
      publish_playlists(app, &file).await;
      let mut guard = app.lock().await;
      {
        let strings = guard.strings();
        guard.set_status_message(strings.status.infra.youtube_created(name.trim()), 4)
      };
    }
    Err(e) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_create_failed(&e.to_string()),
      )
      .await
    }
  }
}

/// Delete a playlist and refresh the sidebar.
async fn delete_playlist(app: &Arc<Mutex<App>>, uri: &str) {
  let uri_owned = uri.to_string();
  let result = with_playlists_file(move |file| {
    let deleted = super::playlists::delete_playlist(file, &uri_owned)?;
    Ok((deleted.name, file.clone()))
  })
  .await;
  match result {
    Ok((name, file)) => {
      publish_playlists(app, &file).await;
      let mut guard = app.lock().await;
      // The deleted playlist may be open in the track table; drop the marker so
      // the remove-track flow can't edit a ghost.
      if guard.youtube_open_playlist.as_deref() == Some(uri) {
        guard.youtube_open_playlist = None;
      }
      {
        let strings = guard.strings();
        guard.set_status_message(strings.status.infra.youtube_deleted(&name), 4)
      };
    }
    Err(e) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_delete_failed(&e.to_string()),
      )
      .await
    }
  }
}

/// Find a video's browse row by bare id or `youtube:` URI, in the search
/// results or the track table (whichever view the add originated from).
fn find_video_row(app: &App, video_ref: &str) -> Option<TrackInfo> {
  let uri = super::uri_for_video_id(video_ref);
  let matches = |t: &&TrackInfo| {
    t.id.as_deref() == Some(video_ref)
      || t.uri.as_deref() == Some(video_ref)
      || t.uri.as_deref() == Some(uri.as_str())
  };
  app
    .search_results()
    .tracks
    .as_ref()
    .and_then(|p| p.items.iter().find(matches))
    .or_else(|| app.track_table.tracks.iter().find(matches))
    .or_else(|| app.multi_search_rows().into_iter().find(|t| matches(t)))
    .cloned()
}

/// Add a video to a playlist, resolving its metadata from the browse views.
async fn add_track_to_playlist(app: &Arc<Mutex<App>>, playlist_ref: &str, video_ref: &str) {
  let row = {
    let guard = app.lock().await;
    find_video_row(&guard, video_ref)
  };
  let Some(row) = row else {
    set_error(
      app,
      crate::infra::app_strings(app)
        .await
        .status
        .infra
        .youtube_metadata_missing
        .to_string(),
    )
    .await;
    return;
  };
  let stored = match super::playlists::track_info_to_stored(&row) {
    Ok(s) => s,
    Err(e) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_add_failed(&e.to_string()),
      )
      .await;
      return;
    }
  };

  let playlist_owned = playlist_ref.to_string();
  let result = with_playlists_file(move |file| {
    let added = super::playlists::add_track(file, &playlist_owned, stored)?;
    let name = super::playlists::find_playlist(file, &playlist_owned)
      .map(|p| p.name.clone())
      .unwrap_or_default();
    Ok((added, name, file.clone()))
  })
  .await;

  match result {
    Ok((added, playlist_name, file)) => {
      publish_playlists(app, &file).await;
      let msg = if added {
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_added(&row.name, &playlist_name)
      } else {
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_already_added(&row.name, &playlist_name)
      };
      app.lock().await.set_status_message(msg, 4);
    }
    Err(e) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_add_failed(&e.to_string()),
      )
      .await
    }
  }
}

/// Remove a video from a playlist; refreshes the open track table when it
/// shows that playlist.
async fn remove_track_from_playlist(app: &Arc<Mutex<App>>, playlist_ref: &str, video_ref: &str) {
  // The remove dialog passes the bare video id; normalize from a URI too.
  let video_id = super::video_id_from_uri(video_ref)
    .map(str::to_owned)
    .unwrap_or_else(|_| video_ref.to_string());

  let playlist_owned = playlist_ref.to_string();
  let result = with_playlists_file(move |file| {
    let removed = super::playlists::remove_track(file, &playlist_owned, &video_id)?;
    let remaining: Vec<_> = super::playlists::find_playlist(file, &playlist_owned)
      .map(|p| {
        p.tracks
          .iter()
          .map(super::playlists::stored_to_track_info)
          .collect()
      })
      .unwrap_or_default();
    Ok((removed.title, remaining, file.clone()))
  })
  .await;

  match result {
    Ok((title, remaining, file)) => {
      publish_playlists(app, &file).await;
      let mut guard = app.lock().await;
      // Keep the open track table in sync with the file.
      if guard.youtube_open_playlist.as_deref() == Some(playlist_ref) {
        guard.track_table.tracks = remaining;
        guard.clamp_track_table_cursor();
      }
      {
        let strings = guard.strings();
        guard.set_status_message(strings.status.infra.youtube_removed(&title), 4)
      };
    }
    Err(e) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_remove_failed(&e.to_string()),
      )
      .await
    }
  }
}

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

/// The live YouTube player, if a YouTube session is active.
async fn player(app: &Arc<Mutex<App>>) -> Option<Arc<LocalPlayer>> {
  app
    .lock()
    .await
    .youtube_playback
    .as_ref()
    .map(|s| Arc::clone(&s.player))
}

/// Pause or resume the session, see [`YouTubePlaybackState::set_paused`].
async fn set_paused(app: &Arc<Mutex<App>>, paused: bool) -> bool {
  let mut guard = app.lock().await;
  let Some(s) = guard.youtube_playback.as_mut() else {
    return false;
  };
  s.set_paused(paused);
  true
}

/// Release the other backends so only YouTube holds the output device.
async fn release_other_backends(app: &Arc<Mutex<App>>) {
  // Take the sink from native Spotify so no rebuild resumes it under this
  // source.
  #[cfg(feature = "streaming")]
  app.lock().await.release_native_for_decoded();
  let players = app
    .lock()
    .await
    .take_decoded_sessions_except(Some(Source::YouTube));
  for player in players {
    player.stop_detached();
  }
}

/// Reuse the live YouTube player, or open a fresh output device for one. A
/// freshly opened player is **not** published to `App` here — the caller
/// publishes the session only on a successful first play.
async fn acquire_player(app: &Arc<Mutex<App>>) -> Option<Arc<LocalPlayer>> {
  if let Some(p) = player(app).await {
    return Some(p);
  }
  match tokio::task::spawn_blocking(LocalPlayer::new).await {
    Ok(Ok(p)) => Some(Arc::new(p)),
    Ok(Err(e)) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_audio_unavailable(&e.to_string()),
      )
      .await;
      None
    }
    Err(e) => {
      set_error(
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

/// Download a video's audio into a fresh tempfile, with the metadata yt-dlp
/// printed for it when it could be read. Must be awaited **without** holding
/// the `App` lock (this is the slowest download of any source).
async fn download_audio(
  source: &YouTubeSource,
  video_id: &str,
) -> Result<(NamedTempFile, Option<TrackInfo>)> {
  let tmp = NamedTempFile::with_suffix(".m4a").context("creating temp file for YouTube audio")?;
  let resolved = source.download_audio(video_id, tmp.path()).await?;
  Ok((tmp, resolved))
}

fn download_error_message(
  strings: &crate::core::i18n::status_infra::InfraStatusStrings,
  error: &anyhow::Error,
) -> String {
  strings.youtube_download_failed(&super::error_detail(strings, error))
}

/// Download the audio for `uri` into a tempfile, for the native queue engine's
/// off-pump fetch (playing is the queue's job — it re-checks that the queue
/// slot is still current before touching the shared player).
pub(crate) async fn download_for_queue(
  source: &YouTubeSource,
  uri: &str,
) -> Result<crate::infra::queue::QueuedAudio> {
  // Any yt-dlp site URI: `youtube:<id>`, `bandcamp:<id>` or `soundcloud:<id>`.
  let (site, target) = Site::target_from_uri(uri)?;
  // With mpv the track streams: only its stream URL is looked up, nothing is downloaded.
  if crate::infra::audio::mpv_enabled() {
    let url = source.stream_url(site, &target).await?;
    return Ok(crate::infra::queue::QueuedAudio::Stream(url));
  }
  let tmp = NamedTempFile::with_suffix(".m4a").context("creating temp file for queued audio")?;
  source
    .download_site_audio(site, &target, tmp.path())
    .await?;
  Ok(tmp.into())
}

/// Decode-failure hint: without ffmpeg on `$PATH`, yt-dlp leaves the download
/// as a fragmented DASH container some decoders reject.
async fn decode_hint(app: &Arc<Mutex<App>>, e: impl std::fmt::Display) -> String {
  crate::infra::app_strings(app)
    .await
    .status
    .infra
    .youtube_decode_failed(&e.to_string())
}

/// Begin playing a queue of YouTube videos, taking over the session and
/// starting at `start_idx` (clamped into range).
async fn start_youtube_queue(app: &Arc<Mutex<App>>, uris: &[String], start_idx: usize) {
  // Snapshot the track metadata under one short lock, from whichever browse
  // view the request came from.
  let mut tracks = {
    let guard = app.lock().await;
    let mut rows: Vec<TrackInfo> = guard
      .search_results()
      .tracks
      .as_ref()
      .map(|p| p.items.clone())
      .unwrap_or_default();
    rows.extend(guard.multi_search_rows().into_iter().cloned());
    let search = (!rows.is_empty()).then_some(rows.as_slice());
    snapshot_tracks(&guard.track_table.tracks, search, uris)
  };
  if tracks.is_empty() {
    set_error(
      app,
      crate::infra::app_strings(app)
        .await
        .status
        .infra
        .youtube_no_tracks
        .to_string(),
    )
    .await;
    return;
  }
  let index = start_idx.min(tracks.len() - 1);

  // A livestream (duration 0 in the search row) never finishes downloading —
  // the tempfile fetch would just spin until the timeout. Refuse up front. A
  // placeholder for an off-screen URI also reads 0, but only because its
  // duration is unknown: that one downloads (#716).
  if tracks[index].duration_ms == 0 && !is_placeholder(&tracks[index]) {
    set_error(
      app,
      crate::infra::app_strings(app)
        .await
        .status
        .infra
        .youtube_no_live
        .to_string(),
    )
    .await;
    return;
  }

  let video_id = match tracks[index].uri.as_deref().map(video_id_from_uri) {
    Some(Ok(id)) => id.to_string(),
    _ => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_uri_invalid
          .to_string(),
      )
      .await;
      return;
    }
  };

  let source = Arc::new(build_source(app).await);

  // Only one backend owns the device at a time.
  let cancelled = {
    let mut guard = app.lock().await;
    guard.claim_decoded_sink(Source::YouTube);
    // A track change of the previous session must not stage over this start.
    guard
      .youtube_playback
      .as_mut()
      .and_then(|s| s.cancel_fetch())
  };
  release_other_backends(app).await;

  let Some(player) = acquire_player(app).await else {
    return;
  };

  // yt-dlp can take a while; let the user know something is happening.
  {
    let mut guard = app.lock().await;
    {
      let strings = guard.strings();
      guard.set_status_message(strings.status.infra.fetching(&tracks[index].name), 30)
    };
  }

  // Download off the lock, then decode on the blocking pool.
  let (tmp, resolved) = match download_audio(&source, &video_id).await {
    Ok(t) => t,
    Err(e) => {
      set_error(
        app,
        download_error_message(&crate::infra::app_strings(app).await.status.infra, &e),
      )
      .await;
      if let Some(row) = cancelled {
        resume_after_failed_start(app, row).await;
      }
      return;
    }
  };
  let path = tmp.path().to_path_buf();
  let decode_player = Arc::clone(&player);
  let result = tokio::task::spawn_blocking(move || decode_player.play_file(&path)).await;

  match result {
    Ok(Ok(())) => {
      let volume = app.lock().await.runtime_state.volume_percent;
      player.set_volume(volume);

      // An off-screen URI (#716) takes the title the download printed.
      if let Some(track) = resolved {
        apply_resolved(&mut tracks, index, &uri_for_video_id(&video_id), track);
      }
      let display = tracks[index].name.clone();
      let mut guard = app.lock().await;
      // Publish the session exactly once, now that the source is decoding.
      let mut state = YouTubePlaybackState {
        player,
        source,
        tracks,
        index,
        advancing: false,
        tempfile: tmp,
        shuffle_backup: None,
        resume_at: None,
        fetch_id: next_fetch_id(),
        fetch: None,
        pending_index: None,
        staging: None,
        replay_waits: false,
      };
      // Honor the player-global decoded shuffle for the freshly-built queue.
      if guard.decoded_shuffle {
        state.set_shuffle(true);
      }
      guard.youtube_playback = Some(state);
      guard.set_status_message(format!("\u{266a} {display}"), 4);
      return;
    }
    Ok(Err(e)) => set_error(app, decode_hint(app, e).await).await,
    Err(e) => {
      set_error(
        app,
        crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_task_failed(&e.to_string()),
      )
      .await
    }
  }
  if let Some(row) = cancelled {
    resume_after_failed_start(app, row).await;
  }
}

/// A failed start keeps the previous session: start the track change it
/// cancelled again, with that change's restore point. Its stage can already
/// have cleared the sink.
async fn resume_after_failed_start(app: &Arc<Mutex<App>>, row: usize) {
  let resume = {
    let mut guard = app.lock().await;
    let Some(s) = guard.youtube_playback.as_mut() else {
      return;
    };
    s.resume_at.take()
  };
  play_index(app, row, resume).await;
}

/// Move the YouTube queue index in `direction` and play the new track. Returns
/// `true` if YouTube owns the session (so the event is consumed).
async fn skip(app: &Arc<Mutex<App>>, direction: Direction) -> bool {
  let target = {
    let mut guard = app.lock().await;
    // A press queued before a native queue suspend: the queue holds the sink.
    if guard.youtube_playback.is_some() && guard.queue_suspended.is_some() {
      return true;
    }
    // Repeat-all wraps at the ends; Off/Repeat-one clamp.
    let mode = guard.decoded_repeat;
    let Some(s) = guard.youtube_playback.as_mut() else {
      return false; // not ours
    };
    let forward = matches!(direction, Direction::Next);
    // A press during a download moves on from the row it downloads.
    let from = s.pending_index.unwrap_or(s.index);
    let target = advance_index(from, s.tracks.len(), mode, forward);
    match target {
      // Guard the window before `play_index` from a spurious auto-advance.
      Some(_) => s.advancing = true,
      // Queue boundary: clear a latch the tick set, so it does not wedge
      // auto-advance off. A change in flight keeps it until its own commit.
      None if s.file_is_current() => s.advancing = false,
      None => {}
    }
    target
  };

  if let Some(idx) = target {
    play_index(app, idx, None).await;
  }
  true
}

/// Replay the current YouTube video (repeat-one auto-advance) via
/// [`replay_file`]. Re-decodes the **already-downloaded tempfile** — no second
/// `yt-dlp` fetch — and on failure tears the session down (rather than leaving
/// an empty sink that would re-fire replay every tick). Returns `true` if
/// YouTube owns the session.
async fn replay_current(app: &Arc<Mutex<App>>) -> bool {
  let (player, path, resume) = {
    let mut guard = app.lock().await;
    // A replay queued before a native queue suspend: the queue holds the sink,
    // and its resume brings its own restore point.
    if guard.queue_suspended.is_some() {
      if let Some(s) = guard.youtube_playback.as_mut() {
        s.resume_at = None;
        s.replay_waits = false;
        return true;
      }
    }
    let Some(s) = guard.youtube_playback.as_mut() else {
      return false; // not ours
    };
    s.advancing = true;
    // A track change still downloads: its stage applies `resume_at`, or its
    // commit hands the restore point back to a replay. `tempfile` is the
    // previous track.
    if !s.file_is_current() {
      s.replay_waits = true;
      return true;
    }
    (
      Arc::clone(&s.player),
      s.tempfile.path().to_path_buf(),
      s.resume_at
        .take()
        .or(Some(crate::infra::queue::ResumePoint {
          position_ms: 0,
          paused: s.player.is_paused(),
        })),
    )
  };
  if replay_file(player, path, resume).await {
    if let Some(s) = app.lock().await.youtube_playback.as_mut() {
      s.advancing = false;
    }
  } else {
    teardown_youtube(app).await;
    set_error(
      app,
      crate::infra::app_strings(app)
        .await
        .status
        .infra
        .youtube_replay_failed
        .to_string(),
    )
    .await;
  }
  true
}

/// What the locked snapshot in [`play_index`] decided to do.
enum Plan {
  Play(String, String),
  BadUri,
  /// The target row is a livestream (duration 0) — its download never ends.
  Live,
}

/// Play the queued track at `target` in the published session. The download
/// runs off the pump and `index` moves to `target` when its file is staged, so
/// `index` and the player always describe the same track. A press during the
/// download moves on from `target`, and a newer change aborts this one. Used
/// by Next/Previous, the tick's auto-advance, and the native queue's resume,
/// which passes how the track starts as `resume`.
///
/// A download failure tears the session down (same rationale as Subsonic): on
/// a network outage or a broken extractor, walking the whole queue at tick
/// speed would spray error toasts, so one failure ends playback instead.
pub(crate) async fn play_index(app: &Arc<Mutex<App>>, target: usize, resume: Option<ResumePoint>) {
  let mut guard = app.lock().await;
  // A press queued before a native queue suspend: the queue holds the sink.
  if guard.queue_suspended.is_some() {
    return;
  }
  let Some(s) = guard.youtube_playback.as_mut() else {
    return; // session torn down between dispatch and here
  };
  let Some(track) = s.tracks.get(target) else {
    // A change in flight keeps the latch until its own commit.
    if s.file_is_current() {
      s.advancing = false;
    }
    return;
  };
  let plan = if track.duration_ms == 0 && !is_placeholder(track) {
    Plan::Live
  } else {
    match track.uri.as_deref().map(video_id_from_uri) {
      Some(Ok(id)) => Plan::Play(id.to_string(), track.name.clone()),
      _ => Plan::BadUri,
    }
  };
  let (video_id, name) = match plan {
    Plan::Play(id, name) => (id, name),
    Plan::BadUri => {
      drop(guard);
      end_with_error(app, |infra| infra.youtube_uri_invalid.to_string()).await;
      return;
    }
    Plan::Live => {
      // Same semantics as a download failure: end the session rather than
      // leave an empty sink + unmoved index, which would make auto-advance
      // re-dispatch onto the same livestream row every tick.
      drop(guard);
      end_with_error(app, |infra| infra.youtube_no_live.to_string()).await;
      return;
    }
  };

  // Cancel a superseded download. The previous file stays until the new one
  // is staged, because it still plays.
  if let Some(fetch) = s.fetch.take() {
    fetch.abort();
  }
  // A restore point left for the previous change, or the pause of a stage in
  // flight, carries only its pause. A change always has one: it says how the
  // new track starts.
  s.resume_at = Some(resume.unwrap_or_else(|| {
    s.resume_at
      .take()
      .or(s.staging)
      .map(|point| ResumePoint {
        position_ms: 0,
        ..point
      })
      .unwrap_or_default()
  }));
  s.pending_index = Some(target);
  s.advancing = true;
  s.fetch_id = next_fetch_id();
  let fetch_id = s.fetch_id;
  let source = Arc::clone(&s.source);
  let task_app = Arc::clone(app);
  let task = tokio::spawn(async move {
    let downloaded = download_audio(&source, &video_id).await;
    finish_fetch(&task_app, fetch_id, &video_id, downloaded).await;
  });
  s.fetch = Some(task.abort_handle());
  let message = guard.strings().status.infra.fetching(&name);
  guard.set_status_message(message, 30);
}

/// A downloaded track and the stage it holds on the player.
struct StagedTrack {
  fetch_id: u64,
  player: Arc<LocalPlayer>,
  stage: u64,
  row: usize,
  uri: String,
  tmp: NamedTempFile,
  resolved: Option<TrackInfo>,
}

/// Claim a finished download while the session still waits for it, then stage
/// it paused. From the claim on, a newer change no longer aborts this task: it
/// supersedes the stage through the player's stage generation, and a cancel
/// does the same. A stale download is dropped with its file.
async fn finish_fetch(
  app: &Arc<Mutex<App>>,
  fetch_id: u64,
  video_id: &str,
  downloaded: Result<(NamedTempFile, Option<TrackInfo>)>,
) {
  let (tmp, resolved) = match downloaded {
    Ok(downloaded) => downloaded,
    Err(e) => {
      let message = download_error_message(&crate::infra::app_strings(app).await.status.infra, &e);
      fail_fetch(app, fetch_id, message).await;
      return;
    }
  };
  let (player, resume, track) = {
    let mut guard = app.lock().await;
    if guard.queue_owns_playback() {
      return;
    }
    let Some(s) = guard
      .youtube_playback
      .as_mut()
      .filter(|s| s.fetch_id == fetch_id)
    else {
      return; // a newer change, a cancel or a teardown replaced this download
    };
    // How the track starts stays readable until the commit, and a press
    // during the stage changes it.
    let resume = s.resume_at.take().unwrap_or_default();
    s.staging = Some(resume);
    s.replay_waits = false;
    s.fetch = None;
    let track = StagedTrack {
      fetch_id,
      player: Arc::clone(&s.player),
      stage: s.player.begin_stage(),
      row: s.pending_index.unwrap_or(s.index),
      uri: uri_for_video_id(video_id),
      tmp,
      resolved,
    };
    (Arc::clone(&s.player), resume, track)
  };

  let (stage, path) = (track.stage, track.tmp.path().to_path_buf());
  let staged = tokio::task::spawn_blocking(move || {
    player.stage_file_at(stage, &path)?;
    if resume.position_ms > 0 && player.stage_is_current(stage) {
      let _ = player.seek(Duration::from_millis(resume.position_ms));
    }
    Ok::<(), anyhow::Error>(())
  })
  .await;
  match staged {
    Ok(Ok(())) => {
      commit_index(app, track, true).await;
    }
    Ok(Err(e)) => {
      if !commit_index(app, track, false).await {
        let message = decode_hint(app, e).await;
        fail_fetch(app, fetch_id, message).await;
      }
    }
    Err(e) => {
      if !commit_index(app, track, false).await {
        let message = crate::infra::app_strings(app)
          .await
          .status
          .infra
          .youtube_task_failed(&e.to_string());
        fail_fetch(app, fetch_id, message).await;
      }
    }
  }
}

/// A failed download: tear the session down only if it still waits for this
/// download, and report the error. Under the native queue the session stays
/// for the queue's resume, which downloads again.
async fn fail_fetch(app: &Arc<Mutex<App>>, fetch_id: u64, message: String) {
  let mut guard = app.lock().await;
  if guard
    .youtube_playback
    .as_ref()
    .is_none_or(|s| s.fetch_id != fetch_id)
  {
    return;
  }
  if guard.queue_owns_playback() {
    log::warn!("[youtube] {message}");
    return;
  }
  let mut session = guard.youtube_playback.take();
  // This task can be the fetch, and it ends here: the session drop must not abort it.
  if let Some(s) = session.as_mut() {
    s.fetch = None;
  }
  guard.set_error_status_message(message, 6);
  drop(guard);
  if let Some(s) = session {
    Arc::clone(&s.player).stop_detached_holding(s);
  }
}

/// The row that holds `uri`: `hint` while it still does (a shuffle moves rows).
fn row_of(tracks: &[TrackInfo], hint: usize, uri: &str) -> usize {
  if tracks.get(hint).and_then(|t| t.uri.as_deref()) == Some(uri) {
    return hint;
  }
  tracks
    .iter()
    .position(|t| t.uri.as_deref() == Some(uri))
    .unwrap_or(hint)
}

/// Commit a staged download: `index` moves to its row and `tempfile` to its
/// file, then the track plays unless it starts paused. The previous file is
/// dropped here, which is safe: the stage already cleared it from the sink.
/// A stage that a newer change superseded before its claim is committed while
/// the session waits for that change, because its track is the one in the
/// sink. `resolved` replaces the row only while that row is the URI's
/// placeholder (#716).
///
/// Returns `false` when nothing was committed: a stale or cancelled stage, or
/// one that failed with no device recovery to replay it.
async fn commit_index(app: &Arc<Mutex<App>>, track: StagedTrack, staged: bool) -> bool {
  let mut guard = app.lock().await;
  let Some(s) = guard.youtube_playback.as_mut() else {
    return false;
  };
  let current = s.fetch_id == track.fetch_id;
  // A device recovery during the stage reopened the sink and left a restore point.
  let recovered = current && s.resume_at.is_some();
  // No later stage, cancel or session took this player's sink.
  let in_sink = Arc::ptr_eq(&s.player, &track.player) && s.player.stage_is_current(track.stage);
  // The staging point is this stage's while it holds the sink or the session
  // waits for it: it ends here.
  let staging = if in_sink || current {
    s.staging.take()
  } else {
    None
  };
  let committed = current || (staged && in_sink && !s.file_is_current());
  if !committed || !(staged || recovered) {
    return false;
  }
  let row = if current {
    s.pending_index.unwrap_or(track.row)
  } else {
    row_of(&s.tracks, track.row, &track.uri)
  };
  s.index = row;
  s.tempfile = track.tmp;
  if let Some(resolved) = track.resolved {
    apply_resolved(&mut s.tracks, row, &track.uri, resolved);
  }
  let play = in_sink && !staging.is_some_and(|point| point.paused);
  if !current {
    // The newer change keeps the latch; this track plays until it stages.
    if play {
      s.player.resume();
    }
    return true;
  }
  s.pending_index = None;
  if recovered {
    // The recovery's replay restages this file on the new sink. A replay that
    // already ran found the change in flight and waits for this commit.
    if std::mem::take(&mut s.replay_waits) {
      guard.dispatch_decoded_followup(IoEvent::ReplayCurrentTrack);
    }
    return true;
  }
  if play {
    s.player.resume();
  }
  s.advancing = false;
  let display = s.tracks.get(row).map(|t| t.name.clone());
  if let Some(display) = display {
    guard.set_status_message(format!("\u{266a} {display}"), 4);
  }
  true
}

/// Tear the session down and report `message`, picked from the localized strings.
async fn end_with_error(
  app: &Arc<Mutex<App>>,
  message: impl FnOnce(&crate::core::i18n::status_infra::InfraStatusStrings) -> String,
) {
  teardown_youtube(app).await;
  let message = message(&crate::infra::app_strings(app).await.status.infra);
  set_error(app, message).await;
}

/// End the YouTube session, releasing the output device and cleaning up the
/// current tempfile.
pub async fn teardown_youtube(app: &Arc<Mutex<App>>) {
  // Take under the lock, stop off it: a sink clear waits for the audio thread.
  let session = app.lock().await.youtube_playback.take();
  if let Some(s) = session {
    // Dropping `s` drops the tempfile (cleanup) and, if it held the last
    // reference, the keepalive thread exits and the device is released.
    Arc::clone(&s.player).stop_detached_holding(s);
  }
}

async fn set_error(app: &Arc<Mutex<App>>, message: String) {
  app.lock().await.set_error_status_message(message, 6);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::pagination::Paged;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;
  use std::time::SystemTime;

  #[test]
  fn a_missing_audio_file_reports_the_download_failure_in_each_language() {
    for strings in [
      &crate::core::i18n::EN,
      &crate::core::i18n::ZH_HANS,
      &crate::core::i18n::ZH_HANT,
    ] {
      let strings = &strings.status.infra;
      let message = download_error_message(strings, &super::super::YtdlpError::NoAudioFile.into());
      assert_eq!(
        message,
        strings.youtube_download_failed(strings.youtube_no_audio_file)
      );
      assert!(message.contains("SPOTATUI_YTDLP_ARGS"));
      let other = anyhow::anyhow!("HTTP Error 403");
      assert_eq!(
        download_error_message(strings, &other),
        strings.youtube_download_failed("HTTP Error 403")
      );
    }
  }

  fn test_app() -> App {
    let (tx, _rx) = channel();
    App::new(tx, UserConfig::new(), Some(SystemTime::now()))
  }

  fn video(uri: &str, name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(uri.to_string()),
      name: name.to_string(),
      artists: vec!["Channel".to_string()],
      album: "YouTube".to_string(),
      duration_ms: 1000,
      id: None,
      album_id: None,
      artist_refs: vec![],
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    }
  }

  /// Search/transport events that are not YouTube's must fall through.
  #[tokio::test]
  async fn foreign_events_fall_through_without_a_session() {
    let app = Arc::new(Mutex::new(test_app()));
    // No YouTube session: transport events are not ours.
    assert!(!route_youtube_event(&app, &IoEvent::PausePlayback).await);
    assert!(!route_youtube_event(&app, &IoEvent::NextTrack).await);
    assert!(!route_youtube_event(&app, &IoEvent::Seek(1000)).await);
    assert!(!route_youtube_event(&app, &IoEvent::StartPlayback(None, None, None)).await);
    // A Spotify start falls through (and there is nothing to tear down).
    assert!(
      !route_youtube_event(
        &app,
        &IoEvent::StartPlayback(Some("spotify:track:x".to_string()), None, None)
      )
      .await
    );
    // Other sources' URIs are not ours either.
    assert!(
      !route_youtube_event(
        &app,
        &IoEvent::StartPlayback(Some("radio:https://x.example/s".to_string()), None, None)
      )
      .await
    );
  }

  /// A youtube: start with no matching browse row (an MCP or AI DJ
  /// `play_now`) is ours and goes on to the download instead of being refused
  /// as a livestream (#716). yt-dlp points at a path that does not exist, so
  /// the start fails right after: at the download, or earlier at the audio
  /// output where there is none.
  #[tokio::test]
  async fn an_off_screen_youtube_start_is_not_refused_as_a_livestream() {
    let mut app = test_app();
    app.user_config.behavior.ytdlp_path = Some("/nonexistent/spotatui-test/yt-dlp".to_string());
    let app = Arc::new(Mutex::new(app));
    assert!(
      route_youtube_event(
        &app,
        &IoEvent::StartPlayback(None, Some(vec!["youtube:abc123".to_string()]), Some(0))
      )
      .await
    );
    let guard = app.lock().await;
    assert!(guard.youtube_playback.is_none());
    let message = guard.status_message().unwrap_or_default().to_lowercase();
    assert!(
      !message.contains("live streams"),
      "an off-screen URI must not be refused as live, got {message:?}"
    );
    assert!(
      message.contains("yt-dlp") || message.contains("audio output"),
      "the start should reach the player and the download, got {message:?}"
    );
  }

  /// Livestream rows (duration 0) are refused up front with a clear message —
  /// their download never finishes, so starting one would hang "Fetching…"
  /// until the timeout.
  #[tokio::test]
  async fn livestream_rows_are_refused_without_session() {
    let app = Arc::new(Mutex::new(test_app()));
    {
      let mut guard = app.lock().await;
      let mut live = video("youtube:live12345", "24/7 Lofi Radio");
      live.duration_ms = 0;
      guard.set_search_results(crate::core::app::SearchResult {
        tracks: Some(Paged {
          items: vec![live],
          total: 1,
          ..Default::default()
        }),
        ..Default::default()
      });
    }
    assert!(
      route_youtube_event(
        &app,
        &IoEvent::StartPlayback(None, Some(vec!["youtube:live12345".to_string()]), Some(0))
      )
      .await,
      "livestream start is ours (consumed)"
    );
    let guard = app.lock().await;
    assert!(guard.youtube_playback.is_none(), "no session published");
    assert!(
      guard
        .status_message()
        .is_some_and(|m| m.contains("Live streams")),
      "user gets an actionable message, got {:?}",
      guard.status_message()
    );
  }

  /// Full local-playlist lifecycle through the dispatch, exactly as the
  /// runtime pump drives it: create → list → add (metadata resolved from a
  /// fake search view) → open → duplicate-add no-op → remove → delete. No
  /// network, no audio device — the default test path is already isolated.
  #[tokio::test]
  async fn playlist_lifecycle_through_dispatch() {
    let path = super::super::playlists::default_playlists_path().unwrap();

    let (tx, rx) = channel();
    let app = Arc::new(Mutex::new(App::new(tx, UserConfig::new(), None)));

    // Empty file → empty sidebar list.
    assert!(route_youtube_event(&app, &IoEvent::GetYouTubePlaylists).await);
    assert!(app.lock().await.youtube_playlists().is_empty());

    // Create a playlist; the sidebar refreshes.
    assert!(route_youtube_event(&app, &IoEvent::CreateYouTubePlaylist("Focus".to_string())).await);
    let playlist_uri = {
      let guard = app.lock().await;
      assert_eq!(guard.youtube_playlists().len(), 1);
      assert_eq!(guard.youtube_playlists()[0].name, "Focus");
      guard.youtube_playlists()[0].uri.clone()
    };

    // Fake a search view holding the video's metadata, then add it by id —
    // exactly what the picker dialog dispatches.
    {
      let mut guard = app.lock().await;
      // The search row's id field carries the bare video id.
      let mut row = video("youtube:vid1234", "Cool Song");
      row.id = Some("vid1234".to_string());
      guard.set_search_results(crate::core::app::SearchResult {
        tracks: Some(Paged {
          items: vec![row],
          total: 1,
          ..Default::default()
        }),
        ..Default::default()
      });
    }
    assert!(
      route_youtube_event(
        &app,
        &IoEvent::AddTrackToYouTubePlaylist(playlist_uri.clone(), "vid1234".to_string())
      )
      .await
    );
    assert_eq!(
      app.lock().await.youtube_playlists()[0].track_count,
      1,
      "sidebar count must refresh after an add"
    );

    // Adding the same video again is a friendly no-op.
    assert!(
      route_youtube_event(
        &app,
        &IoEvent::AddTrackToYouTubePlaylist(playlist_uri.clone(), "vid1234".to_string())
      )
      .await
    );
    assert_eq!(app.lock().await.youtube_playlists()[0].track_count, 1);

    // Open the playlist into the shared track table.
    app
      .lock()
      .await
      .open_source_playlist_tracks(playlist_uri.clone());
    let older_open = rx.try_recv().unwrap();
    app
      .lock()
      .await
      .open_source_playlist_tracks(playlist_uri.clone());
    assert!(route_youtube_event(&app, &older_open).await);
    assert!(app.lock().await.youtube_open_playlist.is_none());
    assert!(route_youtube_event(&app, &rx.try_recv().unwrap()).await);
    {
      let guard = app.lock().await;
      assert_eq!(guard.track_table.tracks.len(), 1);
      assert_eq!(guard.track_table.tracks[0].name, "Cool Song");
      assert_eq!(
        guard.track_table.tracks[0].uri.as_deref(),
        Some("youtube:vid1234")
      );
      assert_eq!(
        guard.youtube_open_playlist.as_deref(),
        Some(playlist_uri.as_str())
      );
    }

    // Remove the track; the open table refreshes in place.
    assert!(
      route_youtube_event(
        &app,
        &IoEvent::RemoveTrackFromYouTubePlaylist(playlist_uri.clone(), "vid1234".to_string())
      )
      .await
    );
    {
      let guard = app.lock().await;
      assert!(
        guard.track_table.tracks.is_empty(),
        "open table must refresh"
      );
      assert_eq!(guard.youtube_playlists()[0].track_count, 0);
    }

    // Delete the playlist; the sidebar refreshes and the open marker clears.
    assert!(route_youtube_event(&app, &IoEvent::DeleteYouTubePlaylist(playlist_uri)).await);
    {
      let guard = app.lock().await;
      assert!(guard.youtube_playlists().is_empty());
      assert!(guard.youtube_open_playlist.is_none());
    }

    // And the file on disk reflects all of it (empty playlists list).
    let on_disk = super::super::playlists::load(&path).unwrap();
    assert!(on_disk.playlists.is_empty());
  }

  /// End-to-end dispatch test: drive `route_youtube_event` exactly as the
  /// runtime pump does — search, play a result, advance the queue, and tear
  /// down on a foreign start. Ignored (needs yt-dlp, network, AND an audio
  /// output device); run:
  /// `cargo test --features youtube -- --ignored live_dispatch`
  #[tokio::test(flavor = "multi_thread")]
  #[ignore = "requires yt-dlp on PATH, network, AND an audio output device"]
  async fn live_dispatch_search_play_and_advance() {
    let app = Arc::new(Mutex::new(test_app()));
    let (generation, rev) = submit(&app).await;

    // Search populates the songs block.
    assert!(
      route_youtube_event(
        &app,
        &IoEvent::GetYouTubeSearchResults("daft punk get lucky".to_string(), rev, generation)
      )
      .await
    );
    tokio::time::timeout(Duration::from_secs(60), async {
      while app.lock().await.is_source_search_running() {
        tokio::time::sleep(Duration::from_millis(100)).await;
      }
    })
    .await
    .expect("the search finished");
    let uris: Vec<String> = app
      .lock()
      .await
      .search_results()
      .tracks
      .as_ref()
      .expect("search populated the songs block")
      .items
      .iter()
      .filter_map(|t| t.uri.clone())
      .collect();
    assert!(uris.len() >= 2, "need >=2 results to test advance");

    // Start the queue at index 0 — downloads + plays the first video.
    assert!(
      route_youtube_event(&app, &IoEvent::StartPlayback(None, Some(uris), Some(0))).await,
      "youtube StartPlayback must be consumed"
    );
    {
      let guard = app.lock().await;
      let s = guard.youtube_playback.as_ref().expect("session published");
      assert_eq!(s.index, 0);
      assert!(!s.player.is_paused(), "should be playing");
    }

    // Pause/resume are ours while the session lives.
    assert!(route_youtube_event(&app, &IoEvent::PausePlayback).await);
    assert!(app
      .lock()
      .await
      .youtube_playback
      .as_ref()
      .is_some_and(|s| s.player.is_paused()));
    assert!(route_youtube_event(&app, &IoEvent::StartPlayback(None, None, None)).await);

    // Advance: the download runs off the pump, and the index moves when the
    // new file is staged.
    assert!(route_youtube_event(&app, &IoEvent::NextTrack).await);
    tokio::time::timeout(Duration::from_secs(60), async {
      while app
        .lock()
        .await
        .youtube_playback
        .as_ref()
        .is_some_and(|s| s.advancing)
      {
        tokio::time::sleep(Duration::from_millis(100)).await;
      }
    })
    .await
    .expect("the next video was staged");
    assert!(app
      .lock()
      .await
      .youtube_playback
      .as_ref()
      .is_some_and(|s| s.file_is_current() && s.index == 1));

    // A foreign (Spotify) start tears the session down and falls through.
    assert!(
      !route_youtube_event(
        &app,
        &IoEvent::StartPlayback(Some("spotify:track:x".to_string()), None, None)
      )
      .await,
      "a non-youtube start must fall through to the network"
    );
    assert!(
      app.lock().await.youtube_playback.is_none(),
      "a foreign start must tear down the YouTube session (device handoff)"
    );
  }

  #[tokio::test]
  async fn missing_playlist_tracks_marks_status_as_error() {
    let (tx, rx) = channel();
    let app = Arc::new(Mutex::new(App::new(
      tx,
      UserConfig::new(),
      Some(SystemTime::now()),
    )));
    app
      .lock()
      .await
      .open_source_playlist_tracks("youtube:playlist:missing-test-1204".into());
    let event = rx
      .try_recv()
      .expect("opening a youtube playlist dispatches its load");

    assert!(route_youtube_event(&app, &event).await);

    let app = app.lock().await;
    assert!(app.track_table.tracks.is_empty());
    assert!(app.status_message().is_some());
    assert!(app.status_message_is_error());
  }

  #[tokio::test]
  async fn set_error_marks_status_as_error() {
    let app = Arc::new(Mutex::new(test_app()));
    set_error(&app, "YouTube playlist error".into()).await;
    let app = app.lock().await;
    assert_eq!(app.status_message(), Some("YouTube playlist error"));
    assert!(app.status_message_is_error());
  }

  #[tokio::test]
  async fn stale_youtube_search_is_dropped_after_source_switch() {
    let app = Arc::new(Mutex::new(test_app()));
    let dir = tempfile::tempdir().unwrap();
    {
      let mut guard = app.lock().await;
      guard.state_path = Some(dir.path().join("state.yml"));
      guard.set_active_source(crate::core::source::Source::YouTube);
    }

    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel::<()>();
    let (generation, rev) = submit(&app).await;
    let task_app = Arc::clone(&app);
    let task = track_youtube_search(&app, generation, rev, async move {
      run_youtube_search_with(&task_app, rev, generation, "Kygo Firestone", async move {
        let _ = ready_tx.send(());
        let _ = finish_rx.await;
        one_result()
      })
      .await;
    })
    .await
    .expect("the newest search starts");

    ready_rx.await.unwrap();
    app
      .lock()
      .await
      .set_active_source(crate::core::source::Source::Spotify);
    let _ = finish_tx.send(());
    // The switch aborts the search, so the task may end cancelled.
    let _ = task.await;

    let guard = app.lock().await;
    assert_eq!(guard.active_source, crate::core::source::Source::Spotify);
    assert!(guard.search_results().tracks.is_none());
    assert!(guard.search_results().query.is_none());
  }

  #[tokio::test]
  async fn queued_youtube_search_superseded_before_start_is_dropped() {
    let app = Arc::new(Mutex::new(test_app()));
    let dir = tempfile::tempdir().unwrap();
    let (_tx, _rx) = std::sync::mpsc::channel();
    let (generation, stale_rev) = {
      let mut guard = App::new(_tx, crate::core::user_config::UserConfig::new(), None);
      guard.state_path = Some(dir.path().join("state.yml"));
      guard.user_config.behavior.ytdlp_path =
        Some(dir.path().join("missing-yt-dlp").display().to_string());
      guard.set_active_source(Source::YouTube);
      let generation = guard.begin_youtube_search();
      let rev = guard.source_revision();
      guard.set_active_source(Source::Spotify);
      *app.lock().await = guard;
      (generation, rev)
    };

    let event = IoEvent::GetYouTubeSearchResults("Kygo".to_string(), stale_rev, generation);
    assert!(route_youtube_event(&app, &event).await);
    let guard = app.lock().await;
    assert_eq!(guard.active_source, Source::Spotify);
    assert!(
      !guard.is_source_search_running(),
      "a search queued before the source switch must not start"
    );
    assert!(guard.status_message().is_none());
    assert!(guard.search_results().tracks.is_none());
  }

  /// Submit a search the way `Action::SearchActiveSource` does.
  async fn submit(app: &Arc<Mutex<App>>) -> (u64, u64) {
    let mut guard = app.lock().await;
    let generation = guard.begin_youtube_search();
    (generation, guard.source_revision())
  }

  #[tokio::test]
  async fn a_queued_search_older_than_the_newest_submission_never_starts() {
    let app = Arc::new(Mutex::new(test_app()));
    let (older, rev) = submit(&app).await;
    let _newer = submit(&app).await;

    let event = IoEvent::GetYouTubeSearchResults("a".to_string(), rev, older);
    assert!(route_youtube_event(&app, &event).await);
    assert!(!app.lock().await.is_source_search_running());

    let (dropped_tx, mut dropped_rx) = tokio::sync::oneshot::channel();
    let signal = SignalOnDrop(Some(dropped_tx));
    let started = track_youtube_search(&app, older, rev, async move {
      let _signal = signal;
    })
    .await;
    assert!(started.is_none());
    assert!(
      dropped_rx.try_recv().is_ok(),
      "the stale search was dropped unrun"
    );
  }

  #[tokio::test]
  async fn a_spotify_search_supersedes_the_running_youtube_search() {
    let app = Arc::new(Mutex::new(test_app()));
    let (generation, rev) = submit(&app).await;

    app
      .lock()
      .await
      .apply(crate::core::action::Action::Search("b".into()));

    run_youtube_search_with(&app, rev, generation, "a", async { one_result() }).await;
    assert!(app.lock().await.search_results().tracks.is_none());
  }

  struct SignalOnDrop(Option<tokio::sync::oneshot::Sender<()>>);

  impl Drop for SignalOnDrop {
    fn drop(&mut self) {
      if let Some(tx) = self.0.take() {
        let _ = tx.send(());
      }
    }
  }

  #[tokio::test]
  async fn a_replaced_youtube_search_is_aborted() {
    let app = Arc::new(Mutex::new(test_app()));
    let (generation, rev) = submit(&app).await;
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    let signal = SignalOnDrop(Some(dropped_tx));
    track_youtube_search(&app, generation, rev, async move {
      let _signal = signal;
      std::future::pending::<()>().await;
    })
    .await
    .expect("the newest search starts");
    assert!(app.lock().await.is_source_search_running());

    track_youtube_search(&app, generation, rev, std::future::pending())
      .await
      .expect("the same search starts again");

    tokio::time::timeout(Duration::from_secs(5), dropped_rx)
      .await
      .expect("the older search was aborted")
      .unwrap();
    assert!(app.lock().await.is_source_search_running());
  }

  fn one_result() -> Result<super::super::SearchResults> {
    Ok(super::super::SearchResults {
      tracks: vec![video("youtube:vid1", "Firestone")],
      ..Default::default()
    })
  }

  #[tokio::test]
  async fn only_the_newest_youtube_search_publishes() {
    let app = Arc::new(Mutex::new(test_app()));
    let (older, rev) = submit(&app).await;
    let (newer, _) = submit(&app).await;

    run_youtube_search_with(&app, rev, older, "a", async { one_result() }).await;
    run_youtube_search_with(&app, rev, older, "a", async {
      Err(anyhow::anyhow!("boom"))
    })
    .await;
    {
      let guard = app.lock().await;
      assert!(guard.search_results().tracks.is_none());
      assert!(guard.status_message().is_none());
    }

    run_youtube_search_with(&app, rev, newer, "b", async { one_result() }).await;
    assert!(app.lock().await.search_results().tracks.is_some());
  }

  #[cfg(unix)]
  #[tokio::test]
  async fn a_youtube_search_does_not_hold_up_the_pump() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("yt-dlp");
    std::fs::write(&script, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let app = Arc::new(Mutex::new(test_app()));
    {
      let mut guard = app.lock().await;
      guard.state_path = Some(dir.path().join("state.yml"));
      guard.user_config.behavior.ytdlp_path = Some(script.display().to_string());
      guard.set_active_source(Source::YouTube);
    }
    let (generation, rev) = submit(&app).await;

    let event = IoEvent::GetYouTubeSearchResults("Kygo".to_string(), rev, generation);
    let handled = tokio::time::timeout(Duration::from_secs(5), route_youtube_event(&app, &event))
      .await
      .expect("the router returns while yt-dlp still runs");

    assert!(handled);
    assert!(app.lock().await.is_source_search_running());
    app.lock().await.set_active_source(Source::Spotify);
  }

  #[tokio::test]
  async fn submitting_a_youtube_search_aborts_the_running_one_at_once() {
    let app = Arc::new(Mutex::new(test_app()));
    let dir = tempfile::tempdir().unwrap();
    {
      let mut guard = app.lock().await;
      guard.state_path = Some(dir.path().join("state.yml"));
      guard.set_active_source(Source::YouTube);
    }
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    let signal = SignalOnDrop(Some(dropped_tx));
    let (generation, rev) = submit(&app).await;
    track_youtube_search(&app, generation, rev, async move {
      let _signal = signal;
      std::future::pending::<()>().await;
    })
    .await
    .expect("the newest search starts");

    app
      .lock()
      .await
      .apply(crate::core::action::Action::SearchActiveSource("b".into()));

    assert!(!app.lock().await.is_source_search_running());
    tokio::time::timeout(Duration::from_secs(5), dropped_rx)
      .await
      .expect("the older search was aborted before the pump saw the new one")
      .unwrap();
  }

  #[tokio::test]
  async fn a_source_switch_aborts_the_running_youtube_search() {
    let app = Arc::new(Mutex::new(test_app()));
    let dir = tempfile::tempdir().unwrap();
    {
      let mut guard = app.lock().await;
      guard.state_path = Some(dir.path().join("state.yml"));
      guard.set_active_source(Source::YouTube);
    }
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    let signal = SignalOnDrop(Some(dropped_tx));
    let (generation, rev) = submit(&app).await;
    track_youtube_search(&app, generation, rev, async move {
      let _signal = signal;
      std::future::pending::<()>().await;
    })
    .await
    .expect("the newest search starts");

    app.lock().await.set_active_source(Source::Spotify);

    assert!(!app.lock().await.is_source_search_running());
    tokio::time::timeout(Duration::from_secs(5), dropped_rx)
      .await
      .expect("the search was aborted")
      .unwrap();
  }

  #[tokio::test]
  async fn a_finished_youtube_search_stops_showing_as_running() {
    let app = Arc::new(Mutex::new(test_app()));
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel::<()>();
    let (generation, rev) = submit(&app).await;
    track_youtube_search(&app, generation, rev, async move {
      let _ = finish_rx.await;
    })
    .await
    .expect("the newest search starts");
    assert!(app.lock().await.is_source_search_running());

    finish_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
      while app.lock().await.is_source_search_running() {
        tokio::task::yield_now().await;
      }
    })
    .await
    .expect("the search stops showing as running once it ends");
  }
}
