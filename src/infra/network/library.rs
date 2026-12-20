use super::mapping::{map_page, playlist_items_page};
use super::metadata::next_page_offset;
use super::requests::{
  is_forbidden_error, is_not_found_error, is_rate_limited_error, spotify_api_request_json_for,
  spotify_get_typed_for,
};
use super::{IoEvent, Network};
use crate::core::app::{
  ActiveBlock, App, PlaylistFolder, PlaylistFolderItem, PlaylistFolderNode, PlaylistFolderNodeType,
  RouteId,
};
use crate::core::pagination::Paged;
use crate::core::plugin_api::{PlayableInfo, PlaylistInfo, ShowInfo, TrackInfo};
use crate::core::sort::Sorter;
use anyhow::anyhow;
use reqwest::Method;
use rspotify::model::{
  idtypes::{AlbumId, PlaylistId, ShowId, TrackId, UserId},
  page::Page,
  playlist::{PlaylistItem, SimplifiedPlaylist},
  track::SavedTrack,
};
use rspotify::prelude::*;
use serde_json::json;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

// Spotify's `me/library` endpoints (contains, save, remove) accept at most 40
// uris per request; anything larger fails with a 400 "Too many uris".
const LIBRARY_CONTAINS_MAX_URIS: usize = 40;
/// Contains batches in flight at once; the answers keep the order of the uris.
const LIBRARY_CONTAINS_PARALLEL: usize = 4;

#[cfg(test)]
const EXTERNAL_PLAYLIST_UNAVAILABLE_STATUS: &str = concat!(
  "Spotify Development Mode blocks playlist contents owned by another user. ",
  "Only playlists you own or collaborate on are available."
);

/// How many external-playlist fallbacks are remembered per session. Bounds the
/// cache: each entry holds one classification plus (streaming builds) one
/// playlist's item URIs, so an unbounded map would grow with every pasted URI.
const EXTERNAL_PLAYLIST_FALLBACK_CAP: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlaylistAccess {
  Owned,
  External,
  Unknown,
}

/// Whether a 403 on the items endpoint may use the librespot fallback. Only a
/// confirmed-external playlist with a real 403 qualifies: an owned or
/// collaborative playlist that 403s is a diagnosable server error, and any
/// non-403 failure keeps its real error.
fn should_attempt_external_fallback(access: PlaylistAccess, forbidden: bool) -> bool {
  forbidden && access == PlaylistAccess::External
}

/// Owner id Spotify uses for its generated and editorial playlists.
const SPOTIFY_OWNER_ID: &str = "spotify";

/// Development Mode answers 404, not 403, for the items of a Spotify-owned
/// playlist (Release Radar, daylist, the Mixes). Treat the 404 as hidden, not
/// missing, only when the playlist is already known to be Spotify's, e.g. a
/// sidebar entry resolved from the rootlist. Any other 404 stays a real error.
fn is_hidden_spotify_owned_playlist(not_found: bool, owner_id: Option<&str>) -> bool {
  not_found && owner_id == Some(SPOTIFY_OWNER_ID)
}

/// Next raw-page offset for a converted playlist page, driven by continuation
/// metadata only. Compaction (`playlist_items_page`) and the librespot slice
/// can drop every item of a nonterminal page, so item count must never stop
/// pagination. The response offset must equal the requested one: a stale page
/// would otherwise repeat the same request forever. A zero limit, an overflow,
/// or a non-advancing offset terminates instead of looping.
fn playlist_page_next_offset(
  page: &Paged<(u32, PlayableInfo)>,
  requested_offset: u32,
) -> Option<u32> {
  if page.limit == 0 {
    return None;
  }
  page.next.as_ref()?;
  let next_offset = page.offset.checked_add(page.limit)?;
  (page.offset == requested_offset && next_offset > requested_offset).then_some(next_offset)
}

/// Session-scoped reuse for the external-playlist fallback path, shared by
/// foreground fetch, background prefetch, sort, and search through one
/// `Arc<Mutex<…>>` handle. Locks are held only for map lookups/inserts, never
/// across Spotify or librespot awaits.
pub(crate) type ExternalPlaylistFallbackCache = Arc<Mutex<ExternalPlaylistFallbackCacheInner>>;

pub(crate) fn external_playlist_fallback_cache() -> ExternalPlaylistFallbackCache {
  Arc::new(Mutex::new(ExternalPlaylistFallbackCacheInner::default()))
}

#[derive(Debug, Default)]
pub(crate) struct ExternalPlaylistFallbackCacheInner {
  /// Playlist ids confirmed `External` via metadata after a 403, so later
  /// pages skip the `GET playlists/{id}` classification request.
  external_ids: HashSet<String>,
  /// Insertion order for the bounded eviction in `retain_newest`.
  order: VecDeque<String>,
}

impl ExternalPlaylistFallbackCacheInner {
  fn is_external(&self, playlist_id: &str) -> bool {
    self.external_ids.contains(playlist_id)
  }

  fn mark_external(&mut self, playlist_id: &str) {
    if self.external_ids.insert(playlist_id.to_string()) {
      self.order.push_back(playlist_id.to_string());
    }
    self.retain_newest();
  }

  /// Drop the oldest ids once over capacity. Classification and contents for
  /// an id are evicted together; the next visit simply re-resolves them.
  fn retain_newest(&mut self) {
    while self.order.len() > EXTERNAL_PLAYLIST_FALLBACK_CAP {
      if let Some(oldest) = self.order.pop_front() {
        self.external_ids.remove(&oldest);
      } else {
        break;
      }
    }
  }
}

#[derive(Debug, serde::Deserialize)]
struct PlaylistAccessMetadata {
  owner: Option<PlaylistOwnerMetadata>,
}

#[derive(Debug, serde::Deserialize)]
struct PlaylistOwnerMetadata {
  id: String,
}

/// The Web API page is still the primary representation. The librespot page is
/// source-agnostic domain data because its internal metadata API does not
/// expose rspotify's `PlaylistItem` model.
enum PlaylistTracksPage {
  Api(Page<PlaylistItem>),
}

impl PlaylistTracksPage {
  fn into_domain(self) -> Paged<(u32, PlayableInfo)> {
    match self {
      Self::Api(page) => playlist_items_page(&page),
    }
  }
}

#[derive(Debug)]
enum PlaylistPageError {
  /// Spotify's Development Mode restriction applies to this external playlist
  /// and neither the Web API nor the optional native fallback can serve it.
  UnsupportedExternal,
  Request(anyhow::Error),
}

/// Classify a playlist's 403 by owner relationship only. Spotify's
/// `collaborative` flag says the playlist itself is collaborative; it does
/// NOT prove the current user is one of its collaborators, so it must not
/// decide the fallback. A followed collaborative playlist owned by someone
/// else is External.
fn playlist_access_from_owner(user_id: Option<&str>, owner_id: Option<&str>) -> PlaylistAccess {
  match (user_id, owner_id) {
    (Some(user_id), Some(owner_id)) if owner_id == user_id => PlaylistAccess::Owned,
    (Some(_), Some(_)) => PlaylistAccess::External,
    _ => PlaylistAccess::Unknown,
  }
}

fn known_playlist_info<'a>(app: &'a App, playlist_id: &str) -> Option<&'a PlaylistInfo> {
  app
    .all_playlists()
    .iter()
    .find(|playlist| playlist.id.as_deref() == Some(playlist_id))
    .or_else(|| {
      app
        .search_results()
        .playlists
        .as_ref()?
        .items
        .iter()
        .find(|playlist| playlist.id.as_deref() == Some(playlist_id))
    })
}

fn playlist_access(app: &App, playlist_id: &str) -> PlaylistAccess {
  let Some(playlist) = known_playlist_info(app, playlist_id) else {
    return PlaylistAccess::Unknown;
  };

  playlist_access_from_owner(
    app.user().as_ref().map(|user| user.id.as_str()),
    playlist.owner_id.as_deref(),
  )
}

fn log_playlist_access(app: &App, playlist_id: &str, access: PlaylistAccess) {
  if let Some(playlist) = known_playlist_info(app, playlist_id) {
    log::debug!(
      "playlist content access: id={} access={access:?} owner_id={:?} user_id={:?} collaborative={} public={:?}",
      playlist_id,
      playlist.owner_id,
      app.user().as_ref().map(|user| user.id.as_str()),
      playlist.collaborative,
      playlist.public,
    );
  } else {
    log::debug!(
      "playlist content access: id={} access={access:?} metadata=unknown",
      playlist_id,
    );
  }
}

async fn classify_playlist_after_forbidden(
  app: &Arc<Mutex<App>>,
  playlist_id: &PlaylistId<'_>,
  fallbacks: &ExternalPlaylistFallbackCache,
) -> PlaylistAccess {
  let known_access = {
    let app_guard = app.lock().await;
    let access = playlist_access(&app_guard, playlist_id.id());
    log_playlist_access(&app_guard, playlist_id.id(), access);
    access
  };
  if known_access != PlaylistAccess::Unknown {
    return known_access;
  }

  // A previous page already proved this id external: reuse that without
  // another metadata request.
  if fallbacks.lock().await.is_external(playlist_id.id()) {
    log::debug!(
      "playlist content access: id={} access=External metadata=cached",
      playlist_id.id(),
    );
    return PlaylistAccess::External;
  }

  // Search results and pasted playlist URIs are not necessarily in the user's
  // library. The metadata endpoint remains useful for relationship checks even
  // when the items endpoint is restricted, and the minimal shape avoids asking
  // rspotify to deserialize a response with no item page.
  let metadata = match spotify_get_typed_for::<PlaylistAccessMetadata>(
    &format!("playlists/{}", playlist_id.id()),
    &[],
  )
  .await
  {
    Ok(metadata) => metadata,
    Err(error) => {
      log::debug!(
        "playlist access metadata unavailable for {}: {}",
        playlist_id.id(),
        error
      );
      return PlaylistAccess::Unknown;
    }
  };

  let access = {
    let app_guard = app.lock().await;
    playlist_access_from_owner(
      app_guard.user().as_ref().map(|user| user.id.as_str()),
      metadata.owner.as_ref().map(|owner| owner.id.as_str()),
    )
  };
  log::debug!(
    "playlist content access from metadata: id={} access={access:?} owner_id={:?}",
    playlist_id.id(),
    metadata.owner.as_ref().map(|owner| owner.id.as_str()),
  );
  if access == PlaylistAccess::External {
    fallbacks.lock().await.mark_external(playlist_id.id());
  }
  access
}

/// Fetch playlist items through the Development Mode Web API first. A 403 is
/// special only when the playlist metadata proves another user owns it;
/// all other errors remain real errors.
async fn fetch_playlist_tracks_page(
  app: &Arc<Mutex<App>>,
  playlist_id: &PlaylistId<'_>,
  offset: u32,
  limit: u32,
  fallbacks: &ExternalPlaylistFallbackCache,
) -> Result<PlaylistTracksPage, PlaylistPageError> {
  // A cached external playlist skips the Web API round trip (which would
  // just 403 again) and slices the resolved contents directly. A failure
  // here — e.g. the streaming session went away — falls through to the
  // normal Web API attempt instead of failing the page. The lookup is bound
  // before the `if let` so no MutexGuard is held across the awaits below.

  let path = format!("playlists/{}/items", playlist_id.id());
  let query = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
  match spotify_get_typed_for::<Page<PlaylistItem>>(&path, &query).await {
    Ok(page) => Ok(PlaylistTracksPage::Api(page)),
    Err(error) => {
      let forbidden = is_forbidden_error(&error);
      let hidden_spotify_owned = !forbidden && {
        let app_guard = app.lock().await;
        is_hidden_spotify_owned_playlist(
          is_not_found_error(&error),
          known_playlist_info(&app_guard, playlist_id.id())
            .and_then(|playlist| playlist.owner_id.as_deref()),
        )
      };
      let access = if forbidden {
        classify_playlist_after_forbidden(app, playlist_id, fallbacks).await
      } else if hidden_spotify_owned {
        log::debug!(
          "playlist content access: id={} access=External reason=spotify-owned-404",
          playlist_id.id()
        );
        PlaylistAccess::External
      } else {
        PlaylistAccess::Unknown
      };

      if should_attempt_external_fallback(access, forbidden || hidden_spotify_owned) {
        return Err(PlaylistPageError::UnsupportedExternal);
      }

      Err(PlaylistPageError::Request(error))
    }
  }
}

/// How many items the next page of a whole-playlist read asks for, or `None`
/// once `max` items are collected. Without `max` every page is a full one.
fn playlist_read_page_size(collected: usize, max: Option<u32>, page_size: u32) -> Option<u32> {
  let Some(max) = max else {
    return Some(page_size);
  };
  let remaining = (max as usize).saturating_sub(collected);
  (remaining > 0).then(|| remaining.min(page_size as usize) as u32)
}

impl Network {
  /// Every playable item of a playlist in order, or only the first `max`.
  ///
  /// The CLI's read. `IoEvent::GetPlaylistItems` drops a page no track table
  /// shows, so this returns the items instead of writing them into `App`. It
  /// keeps the librespot fallback for playlists the Web API refuses, and an
  /// unavailable playlist is an error, never an empty list.
  pub(crate) async fn read_playlist_items(
    &self,
    playlist_id: &PlaylistId<'_>,
    max: Option<u32>,
  ) -> anyhow::Result<Vec<PlayableInfo>> {
    let page_size = self.large_search_limit.max(1);
    let mut items = Vec::new();
    let mut offset = 0;
    while let Some(limit) = playlist_read_page_size(items.len(), max, page_size) {
      let page = match self.read_playlist_page(playlist_id, offset, limit).await {
        Ok(page) => page.into_domain(),
        Err(PlaylistPageError::UnsupportedExternal) => {
          let strings = self.app.lock().await.strings();
          return Err(anyhow!(
            "{}",
            strings.status.infra.playlist_external_unavailable
          ));
        }
        Err(PlaylistPageError::Request(error)) => return Err(error),
      };
      let next = playlist_page_next_offset(&page, offset);
      items.extend(page.items.into_iter().map(|(_, item)| item));
      match next {
        Some(next) => offset = next,
        None => break,
      }
    }
    if let Some(max) = max {
      items.truncate(max as usize);
    }
    Ok(items)
  }

  /// One page of the read. A 403 is classified against the user's own id, which
  /// the CLI has not loaded, so a 403 without it loads the profile and asks
  /// again: only then can another user's playlist reach the librespot fallback.
  /// The profile costs a request only on that path, never on a normal read.
  async fn read_playlist_page(
    &self,
    playlist_id: &PlaylistId<'_>,
    offset: u32,
    limit: u32,
  ) -> Result<PlaylistTracksPage, PlaylistPageError> {
    let fetch = || {
      fetch_playlist_tracks_page(
        &self.app,
        playlist_id,
        offset,
        limit,
        &self.external_playlist_fallbacks,
      )
    };
    let result = fetch().await;
    let forbidden =
      matches!(&result, Err(PlaylistPageError::Request(error)) if is_forbidden_error(error));
    if !forbidden || self.app.lock().await.user().is_some() {
      return result;
    }
    self.ensure_user_loaded().await;
    if self.app.lock().await.user().is_none() {
      return result;
    }
    fetch().await
  }
}

fn uri_batches(uris: &[String]) -> impl Iterator<Item = &[String]> {
  uris.chunks(LIBRARY_CONTAINS_MAX_URIS)
}

async fn contains_batch(uris: String) -> anyhow::Result<Vec<bool>> {
  spotify_get_typed_for::<Vec<bool>>("me/library/contains", &[("uris", uris)]).await
}

fn populate_liked_song_ids_from_saved_tracks(
  liked_song_ids_set: &mut std::collections::HashSet<String>,
  page: &Page<SavedTrack>,
) {
  for item in &page.items {
    if let Some(track_id) = &item.track.id {
      liked_song_ids_set.insert(track_id.id().to_string());
    }
  }
}

fn playlist_track_search_terms(query: &str) -> Vec<String> {
  query
    .split_whitespace()
    .map(|term| term.to_lowercase())
    .filter(|term| !term.is_empty())
    .collect()
}

fn playlist_track_info_matches_terms(track: &TrackInfo, terms: &[String]) -> bool {
  let haystack =
    format!("{} {} {}", track.name, track.album, track.artists.join(" "),).to_lowercase();
  terms.iter().all(|term| haystack.contains(term))
}

#[cfg(test)]
fn domain_track_page(
  offset: u32,
  limit: u32,
  total: u32,
  has_next: bool,
  items: Vec<(u32, PlayableInfo)>,
) -> Paged<(u32, PlayableInfo)> {
  Paged {
    items,
    offset,
    limit,
    total,
    next: has_next.then(|| "https://example.com/playlists/test/items?next".to_string()),
    previous: None,
  }
}

pub async fn prefetch_saved_tracks_page_task(
  app: Arc<Mutex<App>>,
  limit: u32,
  mut offset: u32,
  generation: u64,
) {
  loop {
    let liked_state_epoch = {
      let mut app = app.lock().await;
      if app.saved_tracks_prefetch_generation != generation
        || app
          .library()
          .saved_tracks
          .page_index_for_offset(offset)
          .is_some()
        || !app.saved_tracks_prefetch_in_flight.insert(offset)
      {
        return;
      }
      app.liked_state_epoch
    };

    let query = vec![("limit", limit.to_string()), ("offset", offset.to_string())];
    let response = spotify_get_typed_for::<Page<SavedTrack>>("me/tracks", &query).await;
    let mut app_guard = app.lock().await;
    if app_guard.saved_tracks_prefetch_generation != generation {
      return;
    }
    app_guard.saved_tracks_prefetch_in_flight.remove(&offset);
    let Ok(page) = response else {
      return;
    };
    if app_guard.liked_state_epoch != liked_state_epoch {
      // A like/unlike landed while this read was outstanding. Fetch the same
      // window again before applying either its rows or its liked IDs.
      continue;
    }

    // An empty window still belongs in the cache so the table can join the
    // pages on either side of it.
    let next_offset = next_page_offset(&page, offset);
    populate_liked_song_ids_from_saved_tracks(app_guard.liked_song_ids_set_mut(), &page);
    let domain_page =
      crate::infra::network::mapping::map_page(&page, |st| TrackInfo::from(&st.track));
    app_guard
      .saved_tracks_mut()
      .upsert_page_by_offset(domain_page);
    app_guard.refresh_saved_tracks_table();
    let Some(candidate_next_offset) = next_offset else {
      return;
    };
    offset = candidate_next_offset;
  }
}

// Eight args is the spawned-task threading (client, state, paths, playlist,
// offsets, generation, shared fallback cache); cf. `finish_playlists_fetch`.
#[allow(clippy::too_many_arguments)]
pub async fn prefetch_playlist_tracks_page_task(
  app: Arc<Mutex<App>>,
  limit: u32,
  playlist_id: PlaylistId<'static>,
  mut offset: u32,
  generation: u64,
  fallbacks: ExternalPlaylistFallbackCache,
) {
  loop {
    let should_fetch = {
      let mut app = app.lock().await;
      app.playlist_tracks_prefetch_generation == generation
        && app.is_playlist_track_table_active_for(&playlist_id)
        && app
          .playlist_track_pages
          .page_index_for_offset(offset)
          .is_none()
        && app.playlist_tracks_prefetch_in_flight.insert(offset)
    };

    if !should_fetch {
      return;
    }

    let page = match fetch_playlist_tracks_page(&app, &playlist_id, offset, limit, &fallbacks).await
    {
      Ok(page) => page.into_domain(),
      Err(PlaylistPageError::UnsupportedExternal) => {
        let mut app_guard = app.lock().await;
        app_guard.playlist_tracks_prefetch_in_flight.remove(&offset);
        {
          let strings = app_guard.strings();
          app_guard.set_error_status_message(strings.status.infra.playlist_external_unavailable, 8)
        };
        return;
      }
      Err(PlaylistPageError::Request(_)) => {
        // Background prefetch stays silent like on main: the user may have
        // left the playlist, or the shared request path may be inside a
        // `Retry-After` window whose synthetic 429 must not open the
        // full-screen error route.
        let mut app_guard = app.lock().await;
        app_guard.playlist_tracks_prefetch_in_flight.remove(&offset);
        return;
      }
    };

    // Pagination runs on continuation metadata only: a compacted page may
    // hold zero domain items while `next` still promises more raw slots, so
    // the empty page is upserted and the next offset is still derived.
    let next_offset = playlist_page_next_offset(&page, offset);
    let mut app_guard = app.lock().await;
    app_guard.playlist_tracks_prefetch_in_flight.remove(&offset);
    if app_guard.playlist_tracks_prefetch_generation != generation
      || !app_guard.is_playlist_track_table_active_for(&playlist_id)
    {
      return;
    }

    app_guard.playlist_track_pages.upsert_page_by_offset(page);
    app_guard.set_playlist_tracks_to_table_continuous();
    let Some(candidate_next_offset) = next_offset else {
      return;
    };
    let should_prefetch_next = app_guard
      .playlist_track_pages
      .page_index_for_offset(candidate_next_offset)
      .is_none()
      && !app_guard
        .playlist_tracks_prefetch_in_flight
        .contains(&candidate_next_offset);
    drop(app_guard);

    if should_prefetch_next {
      offset = candidate_next_offset;
    } else {
      return;
    }
  }
}

pub trait LibraryNetwork {
  async fn get_current_user_playlists(&mut self);
  async fn get_playlist_tracks(&mut self, playlist_id: PlaylistId<'static>, playlist_offset: u32);
  async fn search_playlist_tracks(&mut self, playlist_id: PlaylistId<'static>, query: String);
  async fn get_current_user_saved_tracks(&mut self, offset: Option<u32>);
  async fn get_current_user_saved_albums(&mut self, offset: Option<u32>);
  async fn current_user_saved_albums_contains(&mut self, album_ids: Vec<AlbumId<'static>>);
  async fn current_user_saved_album_delete(&mut self, album_id: AlbumId<'static>);
  async fn current_user_saved_album_add(&mut self, album_id: AlbumId<'static>);
  async fn current_user_saved_shows_contains(&mut self, show_ids: Vec<ShowId<'static>>);
  async fn current_user_saved_shows_delete(&mut self, show_id: ShowId<'static>);
  async fn current_user_saved_shows_add(&mut self, show_id: ShowId<'static>);
  async fn get_current_user_saved_shows(&mut self, offset: Option<u32>);
  async fn user_follow_playlist(
    &mut self,
    playlist_owner_id: UserId<'static>,
    playlist_id: PlaylistId<'static>,
    is_public: Option<bool>,
  );
  async fn user_unfollow_playlist(
    &mut self,
    user_id: UserId<'static>,
    playlist_id: PlaylistId<'static>,
  );
  async fn add_track_to_playlist(
    &mut self,
    playlist_id: PlaylistId<'static>,
    track_id: TrackId<'static>,
  );
  async fn remove_track_from_playlist_at_position(
    &mut self,
    playlist_id: PlaylistId<'static>,
    track_id: TrackId<'static>,
    position: usize,
  );
  async fn toggle_save_track(&mut self, track_id: rspotify::model::idtypes::PlayableId<'static>);
  async fn current_user_saved_tracks_contains(&mut self, ids: Vec<TrackId<'static>>);
  async fn fetch_all_playlist_tracks_and_sort(&mut self, playlist_id: PlaylistId<'static>);
  async fn create_new_playlist(&mut self, name: String, track_ids: Vec<TrackId<'static>>);
}

// Private helper methods
impl Network {
  pub(crate) async fn library_contains_uris(&self, uris: &[String]) -> anyhow::Result<Vec<bool>> {
    if uris.is_empty() {
      return Ok(Vec::new());
    }

    let batches: Vec<String> = uri_batches(uris).map(|batch| batch.join(",")).collect();
    let mut all_results = Vec::with_capacity(uris.len());
    for group in batches.chunks(LIBRARY_CONTAINS_PARALLEL) {
      let answers =
        futures::future::try_join_all(group.iter().map(|batch| contains_batch(batch.clone())))
          .await?;
      all_results.extend(answers.into_iter().flatten());
    }

    Ok(all_results)
  }

  /// Resolve liked state for bare track ids inline and merge it: the CLI's
  /// synchronous path. The `IoEvent` handler defers to the detached worker
  /// instead (it must not block the TUI's serial pump), which the CLI cannot
  /// await for a result. Failures propagate so the CLI reports them instead
  /// of acting on stale membership.
  pub(crate) async fn resolve_liked_state_now(&mut self, ids: &[String]) -> anyhow::Result<()> {
    let uris: Vec<String> = ids.iter().map(|id| format!("spotify:track:{id}")).collect();
    let is_saved_vec = self.library_contains_uris(&uris).await?;
    let mut app = self.app.lock().await;
    for (i, id) in ids.iter().enumerate() {
      match is_saved_vec.get(i) {
        Some(true) => {
          app.liked_song_ids_set_mut().insert(id.clone());
        }
        Some(false) => {
          app.liked_song_ids_set_mut().remove(id);
        }
        None => {}
      }
    }
    Ok(())
  }

  pub(super) async fn library_save_uris(&self, uris: &[String]) -> anyhow::Result<()> {
    for batch in uri_batches(uris) {
      let query = vec![("uris", batch.join(","))];
      spotify_api_request_json_for(
        Method::PUT,
        "me/library",
        &query,
        Some(json!({ "uris": batch })),
      )
      .await?;
    }
    Ok(())
  }

  async fn playlist_add_uris(&self, playlist_id: &str, uris: &[String]) -> anyhow::Result<()> {
    for batch in uris.chunks(100) {
      spotify_api_request_json_for(
        Method::POST,
        &format!("playlists/{playlist_id}/items"),
        &[],
        Some(json!({ "uris": batch })),
      )
      .await?;
    }
    Ok(())
  }

  pub(super) async fn library_remove_uris(&self, uris: &[String]) -> anyhow::Result<()> {
    for batch in uri_batches(uris) {
      let query = vec![("uris", batch.join(","))];
      spotify_api_request_json_for(
        Method::DELETE,
        "me/library",
        &query,
        Some(json!({ "uris": batch })),
      )
      .await?;
    }
    Ok(())
  }

  pub fn spawn_saved_tracks_prefetch(&self, offset: u32, generation: u64) {
    let app = self.app.clone();
    let large_search_limit = self.large_search_limit;
    tokio::spawn(async move {
      prefetch_saved_tracks_page_task(app, large_search_limit, offset, generation).await;
    });
  }

  pub fn spawn_playlist_tracks_prefetch(
    &self,
    playlist_id: PlaylistId<'static>,
    offset: u32,
    generation: u64,
  ) {
    let app = self.app.clone();
    let large_search_limit = self.large_search_limit;
    let fallbacks = self.external_playlist_fallbacks.clone();
    tokio::spawn(async move {
      prefetch_playlist_tracks_page_task(
        app,
        large_search_limit,
        playlist_id,
        offset,
        generation,
        fallbacks,
      )
      .await;
    });
  }
}

/// Detached body of `fetch_all_playlist_tracks_and_sort`. On a page failure
/// the error routes through `App::handle_error` exactly as the inline version
/// did.
/// Single detached worker draining [`App::liked_lookup_pending`] in 40-uri
/// batches, merging each batch into `liked_song_ids_set` as it lands. Runs off
/// the IoEvent pump: a big playlist's liked-state sweep is 8-15 batches at
/// 1-2s each, which used to head-of-line-block playback controls (a
/// skip-to-queued-track waited ~20s behind it, #386). One worker at a time
/// (`liked_lookup_worker_running`), so rapid navigation coalesces into the
/// deduped pending set instead of parallel request floods.
async fn liked_lookup_worker_task(app: Arc<Mutex<App>>) {
  const BATCH: usize = 40;
  const MAX_CONSECUTIVE_FAILURES: u32 = 3;
  let mut consecutive_failures = 0u32;
  loop {
    let (batch, epoch) = {
      let mut guard = app.lock().await;
      if guard.liked_lookup_pending.is_empty() {
        guard.liked_lookup_worker_running = false;
        return;
      }
      let batch: Vec<String> = guard
        .liked_lookup_pending
        .iter()
        .take(BATCH)
        .cloned()
        .collect();
      for id in &batch {
        guard.liked_lookup_pending.remove(id);
      }
      (batch, guard.liked_state_epoch)
    };
    let uris: Vec<String> = batch
      .iter()
      .map(|id| format!("spotify:track:{id}"))
      .collect();
    let result =
      spotify_get_typed_for::<Vec<bool>>("me/library/contains", &[("uris", uris.join(","))]).await;
    let mut guard = app.lock().await;
    match result {
      Ok(is_saved_vec) => {
        consecutive_failures = 0;
        if guard.liked_state_epoch != epoch {
          // A local like/unlike landed while this read was in flight; the
          // response may predate it, so re-read instead of applying it.
          guard.liked_lookup_pending.extend(batch);
          continue;
        }
        for (i, id) in batch.into_iter().enumerate() {
          match is_saved_vec.get(i) {
            Some(true) => {
              guard.liked_song_ids_set_mut().insert(id);
            }
            Some(false) => {
              guard.liked_song_ids_set_mut().remove(&id);
            }
            None => {}
          }
        }
      }
      Err(_) if consecutive_failures + 1 < MAX_CONSECUTIVE_FAILURES => {
        // Transient failure: back off and retry from THIS worker, so ids
        // enqueued while the request was in flight (which saw the running
        // flag and did not spawn) are not stranded without a worker.
        guard.liked_lookup_pending.extend(batch);
        consecutive_failures += 1;
        drop(guard);
        tokio::time::sleep(std::time::Duration::from_secs(u64::from(
          2 * consecutive_failures,
        )))
        .await;
      }
      Err(e) => {
        // Persistently failing: stop rather than hammer the endpoint. The ids
        // stay pending and the next dispatch restarts the worker.
        guard.liked_lookup_pending.extend(batch);
        guard.liked_lookup_worker_running = false;
        {
          let strings = guard.strings();
          guard.set_status_message(strings.status.infra.liked_check_failed(&e.to_string()), 5)
        };
        return;
      }
    }
  }
}

/// Pages one playlist-track search reads at most: Spotify's playlist limit.
const PLAYLIST_SEARCH_MAX_PAGES: u32 = 200;
const PLAYLIST_SEARCH_PAGE_SIZE: u32 = 50;

struct PlaylistTrackSearch {
  app: Arc<Mutex<App>>,
  fallbacks: ExternalPlaylistFallbackCache,
  playlist_id: PlaylistId<'static>,
  query: String,
}

async fn search_playlist_tracks_task(search: PlaylistTrackSearch, terms: Vec<String>) {
  let PlaylistTrackSearch {
    app,
    fallbacks,
    playlist_id,
    query,
  } = search;
  let mut offset = 0u32;
  let mut matches: Vec<(TrackInfo, usize)> = Vec::new();
  let mut capped = false;

  for page_number in 0.. {
    if !app
      .lock()
      .await
      .playlist_track_search_is_current(&playlist_id, &query)
    {
      return;
    }
    if page_number == PLAYLIST_SEARCH_MAX_PAGES {
      capped = true;
      break;
    }

    let page = match fetch_playlist_tracks_page(
      &app,
      &playlist_id,
      offset,
      PLAYLIST_SEARCH_PAGE_SIZE,
      &fallbacks,
    )
    .await
    {
      Ok(page) => page.into_domain(),
      Err(error) => {
        let mut app = app.lock().await;
        if !app.fail_playlist_track_search(&playlist_id, &query) {
          return;
        }
        match error {
          PlaylistPageError::UnsupportedExternal => {
            let strings = app.strings();
            app.set_error_status_message(strings.status.infra.playlist_external_unavailable, 8);
          }
          // A rate limit is a wait, not a failure page: the pump shows it the
          // same way.
          PlaylistPageError::Request(error) if is_rate_limited_error(&error) => {
            let message = app
              .strings()
              .status
              .infra
              .network_rate_error(&error.to_string());
            app.set_error_status_message(message, 8);
          }
          PlaylistPageError::Request(error) => super::report_request_error(&mut app, error),
        }
        return;
      }
    };

    // See the sort walk: only `next` stops pagination, never the compacted
    // item count.
    let next_offset = playlist_page_next_offset(&page, offset);
    for (position, item) in page.items {
      if let PlayableInfo::Track(track) = item {
        if playlist_track_info_matches_terms(&track, &terms) {
          matches.push((track, position as usize));
        }
      }
    }

    let Some(next_offset) = next_offset else {
      break;
    };
    offset = next_offset;
  }

  let match_count = matches.len();
  let mut app = app.lock().await;
  if app.apply_playlist_track_search_results(&playlist_id, query.clone(), matches) {
    let scope = if capped {
      app
        .strings()
        .status
        .infra
        .playlist_search_scope(PLAYLIST_SEARCH_MAX_PAGES * PLAYLIST_SEARCH_PAGE_SIZE)
    } else {
      String::new()
    };
    let strings = app.strings();
    app.set_status_message(
      strings
        .status
        .infra
        .playlist_search_matches(match_count, &query, &scope),
      3,
    );
  }
}

async fn fetch_all_playlist_tracks_and_sort_task(
  app: Arc<Mutex<App>>,
  playlist_id: PlaylistId<'static>,
  fallbacks: ExternalPlaylistFallbackCache,
) {
  let playlist_id_string = playlist_id.id().to_string();
  let mut all_tracks: Vec<TrackInfo> = Vec::new();
  let mut offset = 0u32;
  let limit = 50u32;

  loop {
    {
      let mut app = app.lock().await;
      if !app.is_playlist_track_table_active_for(&playlist_id) {
        app
          .playlist_sort_fetch_in_flight
          .remove(&playlist_id_string);
        return;
      }
    }

    let page = match fetch_playlist_tracks_page(&app, &playlist_id, offset, limit, &fallbacks).await
    {
      Ok(page) => page.into_domain(),
      Err(PlaylistPageError::UnsupportedExternal) => {
        let mut app = app.lock().await;
        app
          .playlist_sort_fetch_in_flight
          .remove(&playlist_id_string);
        let strings = app.strings();
        app.set_error_status_message(strings.status.infra.playlist_external_unavailable, 8);
        return;
      }
      Err(PlaylistPageError::Request(error)) => {
        let mut app = app.lock().await;
        app
          .playlist_sort_fetch_in_flight
          .remove(&playlist_id_string);
        super::report_request_error(&mut app, error);
        return;
      }
    };

    // A compacted page may hold zero domain items while `next` still
    // promises more raw slots, so only the continuation metadata stops the
    // walk. The zero-limit guard lives in `playlist_page_next_offset`.
    let next_offset = playlist_page_next_offset(&page, offset);
    for (_, item) in page.items {
      if let PlayableInfo::Track(track) = item {
        all_tracks.push(track);
      }
    }

    let Some(next_offset) = next_offset else {
      break;
    };
    offset = next_offset;
  }

  // Apply sort if any
  let mut app = app.lock().await;
  app
    .playlist_sort_fetch_in_flight
    .remove(&playlist_id_string);
  Sorter::new(app.playlist_sort).sort_tracks(&mut all_tracks);
  let _ = app.apply_sorted_playlist_tracks_if_current(&playlist_id, all_tracks);
}

/// Background half of `get_current_user_playlists`: fetch the remaining pages
/// and the librespot rootlist folder structure, then publish the complete list
/// (unless a newer refresh superseded this one). A page failure here keeps the
/// already-published pages instead of error-routing the UI.
#[allow(clippy::too_many_arguments)]
async fn finish_playlists_fetch(
  app: Arc<Mutex<App>>,
  mut all_playlists: Vec<PlaylistInfo>,
  has_more: bool,
  limit: u32,
  generation: u64,
  original_selection: (Option<String>, usize, Option<usize>),
  page_one_selection: (Option<String>, usize, Option<usize>),
  previous_complete: (
    Vec<PlaylistInfo>,
    Option<Vec<PlaylistFolderNode>>,
    Vec<PlaylistFolderItem>,
  ),
) {
  let mut pagination_error = None;
  if has_more {
    let mut offset = limit;
    loop {
      {
        let app = app.lock().await;
        if app.playlist_refresh_generation != generation {
          return;
        }
      }
      let mut attempts = 0u8;
      let page = loop {
        match spotify_get_typed_for::<Page<SimplifiedPlaylist>>(
          "me/playlists",
          &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
        {
          Ok(page) => break Some(page),
          Err(e) if attempts < 2 => {
            attempts += 1;
            log::warn!("playlist page fetch failed at offset {offset}; retry {attempts}/2: {e}");
            tokio::time::sleep(Duration::from_millis(250 * u64::from(attempts))).await;
          }
          Err(e) => {
            pagination_error = Some(e.to_string());
            break None;
          }
        }
      };
      let Some(page) = page else { break };
      if page.items.is_empty() {
        break;
      }
      all_playlists.extend(page.items.iter().map(PlaylistInfo::from_simplified));
      if page.next.is_none() {
        break;
      }
      offset += limit;
    }
  }

  if let Some(error) = pagination_error {
    log::warn!("playlist refresh incomplete: {error}");
    let mut app = app.lock().await;
    if app.playlist_refresh_generation != generation {
      return;
    }
    let (previous_playlists, previous_nodes, previous_items) = previous_complete;
    if !previous_playlists.is_empty() {
      *app.all_playlists_mut() = previous_playlists;
      *app.playlist_folder_nodes_mut() = previous_nodes;
      *app.playlist_folder_items_mut() = previous_items;
      reconcile_playlist_selection(
        &mut app,
        original_selection.0.as_deref(),
        original_selection.1,
        original_selection.2,
      );
    }
    let strings = app.strings();
    app.set_status_message(strings.status.infra.playlist_refresh_partial, 8);
    return;
  }

  let (folder_nodes, rootlist_complete, rootlist_account): (
    Option<Vec<PlaylistFolderNode>>,
    bool,
    Option<String>,
  ) = (None, false, None);

  let mut app = app.lock().await;
  publish_playlists_refresh(
    &mut app,
    all_playlists,
    folder_nodes,
    rootlist_complete,
    rootlist_account.as_deref(),
    generation,
    original_selection,
    page_one_selection,
  );
}

#[allow(clippy::too_many_arguments)]
fn publish_playlists_refresh(
  app: &mut App,
  all_playlists: Vec<PlaylistInfo>,
  folder_nodes: Option<Vec<PlaylistFolderNode>>,
  rootlist_complete: bool,
  rootlist_account: Option<&str>,
  generation: u64,
  original_selection: (Option<String>, usize, Option<usize>),
  page_one_selection: (Option<String>, usize, Option<usize>),
) {
  let folder_items = if let Some(ref nodes) = folder_nodes {
    structurize_playlist_folders(nodes, &all_playlists)
  } else {
    build_flat_playlist_items(&all_playlists)
  };

  if app.playlist_refresh_generation != generation {
    return;
  }
  // Restore the original selection only if the user has not navigated since
  // page 1 was published. Otherwise their newer choice wins.
  let current_selection = (
    app.get_selected_playlist_id(),
    app.current_playlist_folder_id,
    app.view.selected_playlist_index,
  );
  let preferred = if current_selection == page_one_selection {
    original_selection
  } else {
    current_selection
  };

  *app.all_playlists_mut() = all_playlists;
  app
    .plugin_data_generations
    .bump(crate::core::app::PluginDataKind::Playlists);
  *app.playlist_folder_nodes_mut() = folder_nodes;
  *app.playlist_folder_items_mut() = folder_items;

  if rootlist_complete {
    if let Some(nodes) = app.playlist_folder_nodes().clone() {
      app.prune_playlist_pins(&nodes, rootlist_account);
    }
  }

  reconcile_playlist_selection(app, preferred.0.as_deref(), preferred.1, preferred.2);

  maybe_prompt_community_pin(app);
}

/// Offer the one-time community-pin hide prompt once the full playlist list is
/// known. A user who already follows the community playlist never sees it (no
/// pin to explain); if they later unfollow, the pin appears for the first time
/// and this can fire then — intended, not a bug.
fn maybe_prompt_community_pin(app: &mut App) {
  if !app.runtime_state.community_pin_prompt_shown
    && app.user_config.behavior.pin_community_playlist
    && !app.follows_community_playlist()
    && app.get_current_route().id != RouteId::CommunityPinPrompt
  {
    // Mark shown at push time, not only on dismiss, so paths that close the
    // prompt without going through its handler (the back key, mouse-interactive
    // layout dismissal) can never make it reappear.
    app.mark_community_pin_prompt_shown();
    app.push_navigation_stack(RouteId::CommunityPinPrompt, ActiveBlock::CommunityPinPrompt);
  }
}

impl LibraryNetwork for Network {
  async fn get_current_user_playlists(&mut self) {
    let original_selection = {
      let app = self.app.lock().await;
      (
        app.get_selected_playlist_id(),
        app.current_playlist_folder_id,
        app.view.selected_playlist_index,
      )
    };

    let limit = 50u32;

    // Page 1 first: publish it immediately so the sidebar is usable, then
    // fetch the remaining pages and the rootlist folder structure in a
    // background task instead of blocking the pump for the whole pagination
    // (each page pays the pacing floor; 500 playlists used to block startup
    // dispatches for seconds).
    //
    // Always use the compat path: parses raw JSON to serde_json::Value first,
    // which silently deduplicates keys (last-wins). This handles the known Spotify
    // API bug where "items" appears twice in the same JSON object.
    let first_page = match spotify_get_typed_for::<Page<SimplifiedPlaylist>>(
      "me/playlists",
      &[("limit", limit.to_string()), ("offset", "0".to_string())],
    )
    .await
    {
      Ok(page) => page,
      Err(e) => {
        let mut app = self.app.lock().await;
        app.pending_playlist_track_search = None;
        drop(app);
        self.handle_error(anyhow!(e)).await;
        return;
      }
    };

    // Convert to source-agnostic domain types at the network boundary.
    let first_items: Vec<PlaylistInfo> = first_page
      .items
      .iter()
      .map(PlaylistInfo::from_simplified)
      .collect();
    let has_more = first_page.next.is_some() && !first_page.items.is_empty();
    let mapped_first = map_page(&first_page, PlaylistInfo::from_simplified);

    let (generation, page_one_selection, previous_complete) = {
      let mut app = self.app.lock().await;
      let had_previous_complete = !app.all_playlists().is_empty();
      // Snapshot the existing complete list only when background pagination can
      // fail partway (`has_more`) and there is something worth restoring. A
      // single-page refresh or a first-ever load never uses this, so skip the
      // clone in the common case.
      let previous_complete = if has_more && had_previous_complete {
        (
          app.all_playlists().clone(),
          app.playlist_folder_nodes().clone(),
          app.playlist_folder_items().clone(),
        )
      } else {
        (Vec::new(), None, Vec::new())
      };
      app.playlist_refresh_generation = app.playlist_refresh_generation.wrapping_add(1);
      *app.playlists_mut() = Some(mapped_first);
      let selected_is_in_first_page = original_selection.0.as_ref().is_some_and(|selected| {
        first_items
          .iter()
          .any(|playlist| playlist.id.as_deref() == Some(selected.as_str()))
      });
      if !had_previous_complete || original_selection.0.is_none() || selected_is_in_first_page {
        *app.all_playlists_mut() = first_items.clone();
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::Playlists);
        *app.playlist_folder_items_mut() = build_flat_playlist_items(&first_items);
        reconcile_playlist_selection(
          &mut app,
          original_selection.0.as_deref(),
          original_selection.1,
          original_selection.2,
        );
      }
      let page_one_selection = (
        app.get_selected_playlist_id(),
        app.current_playlist_folder_id,
        app.view.selected_playlist_index,
      );
      (
        app.playlist_refresh_generation,
        page_one_selection,
        previous_complete,
      )
    };

    let app = Arc::clone(&self.app);
    tokio::spawn(async move {
      finish_playlists_fetch(
        app,
        first_items,
        has_more,
        limit,
        generation,
        original_selection,
        page_one_selection,
        previous_complete,
      )
      .await;
    });
  }

  async fn get_playlist_tracks(&mut self, playlist_id: PlaylistId<'static>, playlist_offset: u32) {
    // A fresh open re-downloads the fallback contents instead of showing the
    // first snapshot all session. The External classification is kept.

    let generation = {
      let app = self.app.lock().await;
      app.playlist_tracks_prefetch_generation
    };

    match fetch_playlist_tracks_page(
      &self.app,
      &playlist_id,
      playlist_offset,
      self.large_search_limit,
      &self.external_playlist_fallbacks,
    )
    .await
    {
      Ok(playlist_tracks) => {
        let mut app = self.app.lock().await;
        app
          .playlist_tracks_prefetch_in_flight
          .remove(&playlist_offset);
        if app.pending_playlist_open.as_deref() == Some(playlist_id.id()) {
          app.pending_playlist_open = None;
        }
        if app.playlist_tracks_prefetch_generation != generation
          || !app.is_playlist_track_table_active_for(&playlist_id)
        {
          return;
        }

        let playlist_tracks_index = app
          .playlist_track_pages
          .upsert_page_by_offset(playlist_tracks.into_domain());
        app.set_playlist_tracks_to_table_continuous();

        let next_offset = app.next_missing_playlist_tracks_offset(playlist_tracks_index);
        let generation = app.playlist_tracks_prefetch_generation;
        // Navigation happens in the handler when the user opens the playlist
        // (`App::open_playlist_tracks`), not here on response arrival.
        drop(app);

        if let Some(next_offset) = next_offset {
          self.spawn_playlist_tracks_prefetch(playlist_id, next_offset, generation);
        }
      }
      Err(PlaylistPageError::UnsupportedExternal) => {
        let mut app = self.app.lock().await;
        app
          .playlist_tracks_prefetch_in_flight
          .remove(&playlist_offset);
        if app.pending_playlist_open.as_deref() == Some(playlist_id.id()) {
          app.pending_playlist_open = None;
        }
        let strings = app.strings();
        app.set_error_status_message(strings.status.infra.playlist_external_unavailable, 8);
      }
      Err(PlaylistPageError::Request(error)) => {
        let mut app = self.app.lock().await;
        app
          .playlist_tracks_prefetch_in_flight
          .remove(&playlist_offset);
        if app.pending_playlist_open.as_deref() == Some(playlist_id.id()) {
          app.pending_playlist_open = None;
        }
        drop(app);
        self.handle_error(error).await;
      }
    }
  }

  async fn search_playlist_tracks(&mut self, playlist_id: PlaylistId<'static>, query: String) {
    let terms = playlist_track_search_terms(&query);
    if terms.is_empty() {
      let mut app = self.app.lock().await;
      app.clear_playlist_track_filter();
      return;
    }

    // The walk runs detached like the sort
    // walk; a newer query or another table supersedes it page by page.
    let search = PlaylistTrackSearch {
      app: Arc::clone(&self.app),
      fallbacks: self.external_playlist_fallbacks.clone(),
      playlist_id,
      query,
    };
    tokio::spawn(search_playlist_tracks_task(search, terms));
  }

  async fn get_current_user_saved_tracks(&mut self, offset: Option<u32>) {
    let requested_offset = offset.unwrap_or(0);
    let generation = {
      let app = self.app.lock().await;
      app.saved_tracks_prefetch_generation
    };

    let mut query = vec![("limit", self.large_search_limit.to_string())];
    if let Some(offset) = offset {
      query.push(("offset", offset.to_string()));
    }

    let response = spotify_get_typed_for::<Page<SavedTrack>>("me/tracks", &query).await;
    let mut app = self.app.lock().await;
    if app.saved_tracks_prefetch_generation != generation {
      return;
    }
    app
      .saved_tracks_prefetch_in_flight
      .remove(&requested_offset);

    match response {
      Ok(saved_tracks) => {
        populate_liked_song_ids_from_saved_tracks(app.liked_song_ids_set_mut(), &saved_tracks);
        let domain_page =
          crate::infra::network::mapping::map_page(&saved_tracks, |st| TrackInfo::from(&st.track));
        let saved_tracks_index = app.saved_tracks_mut().upsert_page_by_offset(domain_page);
        app.refresh_saved_tracks_table();
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::SavedTracks);

        let next_offset = app.next_missing_saved_tracks_offset(saved_tracks_index);
        let generation = app.saved_tracks_prefetch_generation;
        drop(app);

        if let Some(next_offset) = next_offset {
          self.spawn_saved_tracks_prefetch(next_offset, generation);
        }
      }
      Err(e) => self.handle_error_with_app(&mut app, e),
    }
  }

  async fn get_current_user_saved_albums(&mut self, offset: Option<u32>) {
    let mut query = vec![("limit", self.large_search_limit.to_string())];
    if let Some(offset) = offset {
      query.push(("offset", offset.to_string()));
    }

    match spotify_get_typed_for::<Page<rspotify::model::SavedAlbum>>("me/albums", &query).await {
      Ok(saved_albums) => {
        let first = offset.unwrap_or(0) == 0;
        let domain_page = map_page(&saved_albums, super::mapping::saved_album_info);
        let mut app = self.app.lock().await;
        app.store_saved_albums_page(domain_page, first);
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::SavedAlbums);
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  async fn current_user_saved_albums_contains(&mut self, album_ids: Vec<AlbumId<'static>>) {
    let uris: Vec<String> = album_ids
      .iter()
      .map(|id| format!("spotify:album:{}", id.id()))
      .collect();

    match self.library_contains_uris(&uris).await {
      Ok(is_saved_vec) => {
        let mut app = self.app.lock().await;
        for (i, id) in album_ids.iter().enumerate() {
          if let Some(is_saved) = is_saved_vec.get(i) {
            if *is_saved {
              app.saved_album_ids_set_mut().insert(id.id().to_string());
            } else if app.saved_album_ids_set().contains(id.id()) {
              app.saved_album_ids_set_mut().remove(id.id());
            }
          };
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  async fn current_user_saved_album_delete(&mut self, album_id: AlbumId<'static>) {
    let uris = vec![format!("spotify:album:{}", album_id.id())];
    match self.library_remove_uris(&uris).await {
      Ok(_) => {
        let mut app = self.app.lock().await;
        app.saved_album_ids_set_mut().remove(album_id.id());
        app.dispatch(IoEvent::GetCurrentUserSavedAlbums(None));
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn current_user_saved_album_add(&mut self, album_id: AlbumId<'static>) {
    let uris = vec![format!("spotify:album:{}", album_id.id())];
    match self.library_save_uris(&uris).await {
      Ok(_) => {
        let mut app = self.app.lock().await;
        app
          .saved_album_ids_set_mut()
          .insert(album_id.id().to_string());
        app.dispatch(IoEvent::GetCurrentUserSavedAlbums(None));
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn current_user_saved_shows_contains(&mut self, show_ids: Vec<ShowId<'static>>) {
    let uris: Vec<String> = show_ids
      .iter()
      .map(|id| format!("spotify:show:{}", id.id()))
      .collect();
    match self.library_contains_uris(&uris).await {
      Ok(is_saved_vec) => {
        let mut app = self.app.lock().await;
        for (i, id) in show_ids.iter().enumerate() {
          if let Some(is_saved) = is_saved_vec.get(i) {
            if *is_saved {
              app.saved_show_ids_set_mut().insert(id.id().to_string());
            } else if app.saved_show_ids_set().contains(id.id()) {
              app.saved_show_ids_set_mut().remove(id.id());
            }
          };
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  async fn current_user_saved_shows_delete(&mut self, show_id: ShowId<'static>) {
    let uris = vec![format!("spotify:show:{}", show_id.id())];
    match self.library_remove_uris(&uris).await {
      Ok(_) => {
        let mut app = self.app.lock().await;
        app.saved_show_ids_set_mut().remove(show_id.id());
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn current_user_saved_shows_add(&mut self, show_id: ShowId<'static>) {
    let uris = vec![format!("spotify:show:{}", show_id.id())];
    match self.library_save_uris(&uris).await {
      Ok(_) => {
        let mut app = self.app.lock().await;
        app
          .saved_show_ids_set_mut()
          .insert(show_id.id().to_string());
        // The saved-shows list gets the new show at its top.
        app.dispatch(IoEvent::GetCurrentUserSavedShows(None));
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn get_current_user_saved_shows(&mut self, offset: Option<u32>) {
    let mut query = vec![("limit", self.large_search_limit.to_string())];
    if let Some(offset) = offset {
      query.push(("offset", offset.to_string()));
    }

    match spotify_get_typed_for::<Page<rspotify::model::show::Show>>("me/shows", &query).await {
      Ok(saved_shows) => {
        let first = offset.unwrap_or(0) == 0;
        let domain_page = map_page(&saved_shows, |s| ShowInfo::from(&s.show));
        let mut app = self.app.lock().await;
        app.store_saved_shows_page(domain_page, first);
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::SavedShows);
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  async fn user_follow_playlist(
    &mut self,
    _playlist_owner_id: UserId<'static>,
    playlist_id: PlaylistId<'static>,
    _is_public: Option<bool>,
  ) {
    match self.library_save_uris(&[playlist_id.uri()]).await {
      Ok(_) => {
        // Optimistic update handled in handler or next refresh
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn user_unfollow_playlist(
    &mut self,
    _user_id: UserId<'static>,
    playlist_id: PlaylistId<'static>,
  ) {
    match self.library_remove_uris(&[playlist_id.uri()]).await {
      Ok(_) => {
        let mut app = self.app.lock().await;
        app.forget_playlist_pin(&playlist_id.uri());
        app.dispatch(IoEvent::GetPlaylists);
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn add_track_to_playlist(
    &mut self,
    playlist_id: PlaylistId<'static>,
    track_id: TrackId<'static>,
  ) {
    match self
      .playlist_add_uris(playlist_id.id(), &[track_id.uri()])
      .await
    {
      Ok(_) => {
        let status_message = {
          let mut app = self.app.lock().await;
          let playlist_name = app
            .all_playlists()
            .iter()
            .find(|playlist| playlist.id.as_deref() == Some(playlist_id.id()))
            .map(|playlist| playlist.name.clone());

          // The added track lands at the end of the playlist, past every page
          // the opened playlist already cached, so those pages are stale.
          // `is_complete` reads false here, making the next search or sort walk
          // Spotify again. This runs on any screen: an add from search results
          // or an agent leaves the cached pages behind too.
          app.mark_playlist_track_pages_stale(&playlist_id);

          if app.is_current_route_playlist_track_table_for(&playlist_id) {
            let playlist_offset = app.playlist_offset;
            // Refresh the page the user is looking at. It doesn't make the
            // rest of the cache current, which is why the mark above stays.
            app.dispatch(IoEvent::GetPlaylistItems(
              playlist_id.id().to_string(),
              playlist_offset,
            ));
          }

          playlist_name
            .map(|name| app.strings().status.infra.playlist_added_named(&name))
            .unwrap_or_else(|| app.strings().status.infra.playlist_added.to_string())
        };
        self.show_status_message(status_message, 3).await;
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn remove_track_from_playlist_at_position(
    &mut self,
    playlist_id: PlaylistId<'static>,
    track_id: TrackId<'static>,
    position: usize,
  ) {
    let body = json!({
        "items": [{
            "uri": format!("spotify:track:{}", track_id.id()),
            "positions": [position]
        }]
    });

    match spotify_api_request_json_for(
      Method::DELETE,
      &format!("playlists/{}/items", playlist_id.id()),
      &[],
      Some(body),
    )
    .await
    {
      Ok(_) => {
        {
          let mut app = self.app.lock().await;
          // The cached pages still hold the removed track. Mark them stale so
          // a search or sort walks Spotify again, and reload the open table:
          // every later row moved up one position.
          app.mark_playlist_track_pages_stale(&playlist_id);
          app.reload_playlist_tracks(playlist_id);
        }
        self
          .show_status_message(
            self
              .strings()
              .await
              .status
              .infra
              .playlist_removed
              .to_string(),
            3,
          )
          .await;
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  async fn toggle_save_track(&mut self, track_id: rspotify::model::idtypes::PlayableId<'static>) {
    let id_str = match &track_id {
      PlayableId::Track(id) => id.id(),
      PlayableId::Episode(id) => id.id(),
    };
    let uri = match &track_id {
      PlayableId::Track(id) => format!("spotify:track:{}", id.id()),
      PlayableId::Episode(id) => format!("spotify:episode:{}", id.id()),
    };

    let is_liked = {
      let app = self.app.lock().await;
      app.liked_song_ids_set().contains(id_str)
    };

    if is_liked {
      if let Err(e) = self.library_remove_uris(&[uri]).await {
        self.handle_error(anyhow!(e)).await;
      } else {
        let mut app = self.app.lock().await;
        app.liked_song_ids_set_mut().remove(id_str);
        app.liked_state_epoch = app.liked_state_epoch.wrapping_add(1);
      }
    } else if let Err(e) = self.library_save_uris(&[uri]).await {
      self.handle_error(anyhow!(e)).await;
    } else {
      let mut app = self.app.lock().await;
      app.liked_song_ids_set_mut().insert(id_str.to_string());
      app.liked_state_epoch = app.liked_state_epoch.wrapping_add(1);
    }
  }

  async fn current_user_saved_tracks_contains(&mut self, ids: Vec<TrackId<'static>>) {
    // Enqueue and let the single detached worker resolve: these lookups are
    // UI garnish and must never head-of-line-block playback events on the
    // serial pump (see `liked_lookup_worker_task`).
    let spawn = {
      let mut app = self.app.lock().await;
      for id in &ids {
        app.liked_lookup_pending.insert(id.id().to_string());
      }
      if app.liked_lookup_pending.is_empty() || app.liked_lookup_worker_running {
        false
      } else {
        app.liked_lookup_worker_running = true;
        true
      }
    };
    if !spawn {
      return;
    }
    let app = Arc::clone(&self.app);
    tokio::spawn(async move {
      liked_lookup_worker_task(app).await;
    });
  }

  async fn fetch_all_playlist_tracks_and_sort(&mut self, playlist_id: PlaylistId<'static>) {
    // The full pagination pays the pacing floor per page (a 3,000-track
    // playlist is 60 pages, 15s+), so it runs detached instead of
    // head-of-line-blocking playback controls and polling on the serial pump.
    // `apply_sorted_playlist_tracks_if_current` already guards a stale result.
    {
      let mut app = self.app.lock().await;
      if !app
        .playlist_sort_fetch_in_flight
        .insert(playlist_id.id().to_string())
      {
        return;
      }
    }
    let app = Arc::clone(&self.app);
    let fallbacks = self.external_playlist_fallbacks.clone();
    tokio::spawn(async move {
      fetch_all_playlist_tracks_and_sort_task(app, playlist_id, fallbacks).await;
    });
  }

  async fn create_new_playlist(&mut self, name: String, track_ids: Vec<TrackId<'static>>) {
    // Use raw API call to avoid rspotify deserializing FullPlaylist, which crashes when
    // Spotify returns a duplicate "items" key in the response (known API migration bug).
    let create_body = json!({
      "name": name,
      "public": false,
      "collaborative": false,
      "description": "Created with spotatui"
    });
    let playlist_value = match spotify_api_request_json_for(
      Method::POST,
      "me/playlists",
      &[],
      Some(create_body),
    )
    .await
    {
      Ok(v) => v,
      Err(e) => {
        self.handle_error(e).await;
        return;
      }
    };

    let playlist_id_str = match playlist_value.get("id").and_then(|v| v.as_str()) {
      Some(id) => id.to_string(),
      None => {
        self
          .show_status_message(
            self
              .strings()
              .await
              .status
              .infra
              .playlist_created_no_id
              .to_string(),
            4,
          )
          .await;
        return;
      }
    };

    let playlist_id = match PlaylistId::from_id(playlist_id_str) {
      Ok(id) => id.into_static(),
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
        return;
      }
    };

    if !track_ids.is_empty() {
      let uris: Vec<String> = track_ids.iter().map(|id| id.uri()).collect();
      if let Err(e) = self.playlist_add_uris(playlist_id.id(), &uris).await {
        self.handle_error(e).await;
        return;
      }
    }

    // Refresh playlists
    {
      let mut app = self.app.lock().await;
      app.dispatch(IoEvent::GetPlaylists);
    }

    let status = self.strings().await.status.infra.playlist_created(&name);
    self.show_status_message(status, 4).await;
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use chrono::{Duration as ChronoDuration, Utc};
  use rspotify::model::{artist::SimplifiedArtist, track::FullTrack};
  use std::collections::{HashMap, HashSet};

  #[test]
  fn publishing_a_refresh_keeps_followed_pins_missing_from_the_rootlist() {
    use crate::core::state::{self, PersistedRuntimeState};
    use crate::core::test_helpers::playlist_info;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    let playlist = playlist_info("followed", "Followed", "me", false);
    let uri = playlist.uri.clone();
    let mut app = App::default();
    app.state_path = Some(path.clone());
    app.user_config.behavior.pin_community_playlist = false;
    app.runtime_state.pinned_playlists = vec![uri.clone()];
    app.runtime_state.playlist_pin_accounts = [(uri.clone(), "account-a".into())].into();
    state::save(
      &path,
      &PersistedRuntimeState {
        pinned_playlists: Some(vec![uri.clone()]),
        playlist_pin_accounts: Some(app.runtime_state.playlist_pin_accounts.clone()),
        ..Default::default()
      },
    )
    .unwrap();
    let generation = app.playlist_refresh_generation;

    publish_playlists_refresh(
      &mut app,
      vec![playlist],
      Some(Vec::new()),
      true,
      Some("account-a"),
      generation,
      (None, 0, None),
      (None, 0, None),
    );

    assert!(app.is_playlist_pinned(&uri));
    let saved = state::load(&path).unwrap();
    assert_eq!(saved.pinned_playlists.unwrap(), [uri]);
    assert_eq!(
      saved.playlist_pin_accounts.unwrap(),
      app.runtime_state.playlist_pin_accounts
    );
  }

  #[test]
  fn publishing_a_refresh_prunes_only_a_complete_current_rootlist_for_the_pins_account() {
    use crate::core::state::{self, PersistedRuntimeState};
    for (complete, nodes_present, account, stale, pruned) in [
      (true, true, Some("account-a"), false, true),
      (false, true, Some("account-a"), false, false),
      (true, false, Some("account-a"), false, false),
      (true, true, Some("account-b"), false, false),
      (true, true, None, false, false),
      (true, true, Some("account-a"), true, false),
    ] {
      let dir = tempfile::tempdir().unwrap();
      let path = dir.path().join("state.yml");
      let uri = "spotify:playlist:missing".to_string();
      let mut app = App::default();
      app.state_path = Some(path.clone());
      app.user_config.behavior.pin_community_playlist = false;
      app.runtime_state.pinned_playlists = vec![uri.clone()];
      app.runtime_state.playlist_pin_accounts = [(uri.clone(), "account-a".into())].into();
      state::save(
        &path,
        &PersistedRuntimeState {
          pinned_playlists: Some(vec![uri.clone()]),
          playlist_pin_accounts: Some(app.runtime_state.playlist_pin_accounts.clone()),
          ..Default::default()
        },
      )
      .unwrap();
      let generation = app.playlist_refresh_generation + u64::from(stale);
      publish_playlists_refresh(
        &mut app,
        Vec::new(),
        nodes_present.then(Vec::new),
        complete,
        account,
        generation,
        (None, 0, None),
        (None, 0, None),
      );
      assert_eq!(
        !app.is_playlist_pinned(&uri),
        pruned,
        "complete={complete} nodes={nodes_present} stale={stale}"
      );
      assert_eq!(
        !state::load(&path)
          .unwrap()
          .pinned_playlists
          .unwrap()
          .contains(&uri),
        pruned
      );
    }
  }

  #[test]
  fn a_whole_playlist_read_asks_for_full_pages() {
    assert_eq!(playlist_read_page_size(0, None, 50), Some(50));
    assert_eq!(playlist_read_page_size(4000, None, 50), Some(50));
  }

  #[test]
  fn a_limited_playlist_read_asks_only_for_the_tracks_still_missing() {
    assert_eq!(playlist_read_page_size(0, Some(20), 50), Some(20));
    assert_eq!(playlist_read_page_size(50, Some(120), 50), Some(50));
    assert_eq!(playlist_read_page_size(100, Some(120), 50), Some(20));
  }

  #[test]
  fn a_limited_playlist_read_stops_once_the_limit_is_reached() {
    assert_eq!(playlist_read_page_size(20, Some(20), 50), None);
    assert_eq!(playlist_read_page_size(25, Some(20), 50), None);
  }

  /// A `playlists/{id}/items` page of tracks named after their ids.
  fn playlist_items_body(offset: u32, total: u32, ids: &[&str], has_next: bool) -> String {
    use crate::core::test_helpers::full_track;
    use rspotify::model::PlayableItem;
    let page = Page {
      href: "https://example.com/playlists/test/items".to_string(),
      items: ids
        .iter()
        .map(|id| PlaylistItem {
          item: Some(PlayableItem::Track(full_track(id, id))),
          ..Default::default()
        })
        .collect(),
      limit: ids.len() as u32,
      next: has_next.then(|| "https://example.com/playlists/test/items?next".to_string()),
      offset,
      previous: None,
      total,
    };
    serde_json::to_string(&page).unwrap()
  }

  /// Answers one request per body, in order, and hands back the request lines.
  async fn serve_playlist_pages(
    responses: Vec<(&'static str, String)>,
  ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    use crate::infra::network::metadata::tests::read_http_request;
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
      let mut seen = Vec::new();
      for (status, body) in responses {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = read_http_request(&mut stream).await;
        seen.push(request.lines().next().unwrap_or_default().to_string());
        let response = format!(
          "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
          body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
      }
      seen
    });
    (base_url, server)
  }

  fn read_items_network(
    base_url: String,
  ) -> (Network, crate::infra::network::requests::fake::FakeSpotify) {
    use crate::infra::network::metadata::tests::fake_spotify_login;
    let app = Arc::new(Mutex::new(App::default()));
    let (spotify, fake) = fake_spotify_login(base_url);
    (Network::new(Some(spotify), &app), fake)
  }

  fn item_names(items: &[PlayableInfo]) -> Vec<String> {
    items
      .iter()
      .map(|item| match item {
        PlayableInfo::Track(track) => track.name.clone(),
        PlayableInfo::Episode(episode) => episode.name.clone(),
      })
      .collect()
  }

  #[tokio::test]
  async fn a_playlist_read_walks_every_page_in_order() {
    let a = "0000000000000000000001";
    let b = "0000000000000000000002";
    let c = "0000000000000000000003";
    let (base_url, server) = serve_playlist_pages(vec![
      ("200 OK", playlist_items_body(0, 3, &[a, b], true)),
      ("200 OK", playlist_items_body(2, 3, &[c], false)),
    ])
    .await;
    let (mut network, _fake) = read_items_network(base_url);
    network.large_search_limit = 2;

    let items = tokio::time::timeout(
      Duration::from_secs(30),
      network.read_playlist_items(&search_playlist_id(), None),
    )
    .await
    .expect("the read must end")
    .unwrap();

    assert_eq!(item_names(&items), vec![a, b, c]);
    let seen = server.await.unwrap();
    assert!(seen[0].contains("offset=0"), "{seen:?}");
    assert!(seen[1].contains("offset=2"), "{seen:?}");
  }

  #[tokio::test]
  async fn a_limited_playlist_read_asks_for_only_the_tracks_it_prints() {
    let a = "0000000000000000000001";
    let (base_url, server) =
      serve_playlist_pages(vec![("200 OK", playlist_items_body(0, 300, &[a], true))]).await;
    let (network, _fake) = read_items_network(base_url);

    let items = tokio::time::timeout(
      Duration::from_secs(30),
      network.read_playlist_items(&search_playlist_id(), Some(1)),
    )
    .await
    .expect("the read must end")
    .unwrap();

    assert_eq!(item_names(&items), vec![a]);
    let seen = server.await.unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].contains("limit=1"), "{seen:?}");
  }

  #[tokio::test]
  async fn a_forbidden_playlist_read_loads_the_profile_to_classify_another_users_playlist() {
    use crate::infra::network::metadata::tests::read_http_request;
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let server_seen = Arc::clone(&seen);
    let server = tokio::spawn(async move {
      loop {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = read_http_request(&mut stream).await;
        let line = request.lines().next().unwrap_or_default().to_string();
        let (status, body) = if line.contains("/items") {
          (
            "403 Forbidden",
            r#"{"error":{"status":403,"message":"Forbidden"}}"#,
          )
        } else if line.contains("/me ") || line.contains("/me?") {
          ("200 OK", r#"{"id":"me","href":"","external_urls":{}}"#)
        } else {
          ("200 OK", r#"{"owner":{"id":"someone-else"}}"#)
        };
        server_seen.lock().await.push(line);
        let response = format!(
          "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
          body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
      }
    });
    let (network, _fake) = read_items_network(base_url);

    let result = tokio::time::timeout(
      Duration::from_secs(30),
      network.read_playlist_items(&search_playlist_id(), None),
    )
    .await
    .expect("the read must end");
    server.abort();

    // Classified as another user's playlist: the read ends on the fallback's
    // answer (no librespot session here), not on the raw 403.
    let error = result.unwrap_err().to_string();
    let expected = network
      .app
      .lock()
      .await
      .strings()
      .status
      .infra
      .playlist_external_unavailable;
    assert_eq!(error, expected);
    assert_eq!(
      network
        .app
        .lock()
        .await
        .user()
        .as_ref()
        .map(|u| u.id.as_str()),
      Some("me")
    );
    let seen = seen.lock().await;
    assert_eq!(
      seen.iter().filter(|line| line.contains("/me")).count(),
      1,
      "{seen:?}"
    );
  }

  #[tokio::test]
  async fn a_playlist_read_that_succeeds_never_loads_the_profile() {
    let a = "0000000000000000000001";
    let (base_url, server) =
      serve_playlist_pages(vec![("200 OK", playlist_items_body(0, 1, &[a], false))]).await;
    let (network, _fake) = read_items_network(base_url);

    network
      .read_playlist_items(&search_playlist_id(), None)
      .await
      .unwrap();

    assert_eq!(server.await.unwrap().len(), 1);
    assert!(network.app.lock().await.user().is_none());
  }

  #[tokio::test]
  async fn a_failed_playlist_read_is_an_error_not_an_empty_list() {
    let body = r#"{"error":{"status":500,"message":"boom"}}"#.to_string();
    let (base_url, server) = serve_playlist_pages(vec![("500 Internal Server Error", body)]).await;
    let (network, _fake) = read_items_network(base_url);

    let result = tokio::time::timeout(
      Duration::from_secs(30),
      network.read_playlist_items(&search_playlist_id(), None),
    )
    .await
    .expect("the read must end");

    assert!(result.is_err());
    server.await.unwrap();
  }

  async fn playlist_search_network(
    base_url: String,
    query: &str,
  ) -> (
    Network,
    Arc<Mutex<App>>,
    crate::infra::network::requests::fake::FakeSpotify,
  ) {
    use crate::core::app::TrackTableContext;
    use crate::infra::network::metadata::tests::fake_spotify_login;
    let mut app = App::default();
    app.reset_playlist_tracks_view(search_playlist_id(), TrackTableContext::MyPlaylists);
    app.pending_playlist_track_search = Some(query.to_string());
    let app = Arc::new(Mutex::new(app));
    let (spotify, _fake) = fake_spotify_login(base_url);
    let network = Network::new(Some(spotify), &app);
    (network, app, _fake)
  }

  fn search_playlist_id() -> PlaylistId<'static> {
    PlaylistId::from_id("37i9dQZF1DX4WYpdgoIcn6")
      .unwrap()
      .into_static()
  }

  #[tokio::test]
  async fn a_playlist_search_returns_before_its_first_page_lands() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
      let (_stream, _) = listener.accept().await.unwrap();
      tokio::time::sleep(Duration::from_secs(10)).await;
    });
    let (mut network, app, _fake) = playlist_search_network(base_url, "song").await;

    tokio::time::timeout(
      Duration::from_secs(1),
      network.search_playlist_tracks(search_playlist_id(), "song".to_string()),
    )
    .await
    .expect("the search must not hold the pump");

    assert_eq!(
      app.lock().await.pending_playlist_track_search.as_deref(),
      Some("song")
    );
    server.abort();
  }

  #[tokio::test]
  async fn a_failed_playlist_search_ends_its_pending_query_and_reports_the_error() {
    use crate::infra::network::metadata::tests::read_http_request;
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
      let (mut stream, _) = listener.accept().await.unwrap();
      let _ = read_http_request(&mut stream).await;
      let body = r#"{"error":{"status":500,"message":"boom"}}"#;
      let response = format!(
        "HTTP/1.1 500 Internal Server Error\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
      );
      stream.write_all(response.as_bytes()).await.unwrap();
    });
    let (mut network, app, _fake) = playlist_search_network(base_url, "song").await;

    network
      .search_playlist_tracks(search_playlist_id(), "song".to_string())
      .await;
    tokio::time::timeout(Duration::from_secs(5), async {
      while app.lock().await.pending_playlist_track_search.is_some() {
        tokio::time::sleep(Duration::from_millis(10)).await;
      }
    })
    .await
    .expect("the failed search must end");
    server.await.unwrap();

    let app = app.lock().await;
    assert_eq!(app.get_current_route().id, RouteId::Error);
    assert!(app.active_playlist_track_filter.is_none());
  }

  #[tokio::test]
  async fn a_completed_playlist_fetch_publishes_the_full_list_under_a_new_library_revision() {
    use crate::core::app::DisplayDomain;
    use crate::core::test_helpers::playlist_info;
    let mut app = App::default();
    app.user_config.behavior.pin_community_playlist = false;
    let generation = app.playlist_refresh_generation;
    let before = app.display_revisions().get(DisplayDomain::Library);
    let app = Arc::new(Mutex::new(app));

    finish_playlists_fetch(
      Arc::clone(&app),
      vec![playlist_info("00000000000000000000p1", "P1", "me", false)],
      false,
      50,
      generation,
      (None, 0, None),
      (None, 0, None),
      (Vec::new(), None, Vec::new()),
    )
    .await;

    let app = app.lock().await;
    assert!(app.display_revisions().get(DisplayDomain::Library) > before);
    assert_eq!(app.all_playlists()[0].name, "P1");
    assert_eq!(app.playlist_folder_items().len(), 1);
  }

  #[test]
  fn playlist_access_classifies_by_owner_only() {
    use crate::core::test_helpers::{playlist_info, user_info};

    let mut app = App::default();
    *app.user_mut() = Some(user_info("me"));
    let mut external = playlist_info("external", "External", "other", false);
    external.public = Some(true);
    *app.all_playlists_mut() = vec![
      playlist_info("owned", "Owned", "me", false),
      // Another user's collaborative playlist: the flag does not prove the
      // current user collaborates, so this stays External (regression: a
      // followed collaborative playlist hit the error page on 403).
      playlist_info("collab", "Collaborative", "other", true),
    ];
    app.set_search_results(crate::core::app::SearchResult {
      playlists: Some(Paged {
        items: vec![external],
        ..Default::default()
      }),
      ..Default::default()
    });

    assert_eq!(playlist_access(&app, "owned"), PlaylistAccess::Owned);
    assert_eq!(playlist_access(&app, "collab"), PlaylistAccess::External);
    assert_eq!(playlist_access(&app, "external"), PlaylistAccess::External);
    assert_eq!(playlist_access(&app, "missing"), PlaylistAccess::Unknown);
  }

  #[test]
  fn playlist_access_without_user_or_owner_is_unknown() {
    use crate::core::test_helpers::{playlist_info, user_info};

    // No current user: even an owned-looking playlist cannot be proven.
    let mut app = App::default();
    *app.all_playlists_mut() = vec![playlist_info("owned", "Owned", "me", false)];
    assert_eq!(playlist_access(&app, "owned"), PlaylistAccess::Unknown);

    // Current user but playlist without owner metadata.
    let mut app = App::default();
    *app.user_mut() = Some(user_info("me"));
    let mut ownerless = playlist_info("ownerless", "Ownerless", "me", false);
    ownerless.owner_id = None;
    *app.all_playlists_mut() = vec![ownerless];
    assert_eq!(playlist_access(&app, "ownerless"), PlaylistAccess::Unknown);
  }

  #[allow(deprecated)]
  fn full_track(id: &str) -> FullTrack {
    FullTrack {
      album: rspotify::model::album::SimplifiedAlbum {
        name: "Album".to_string(),
        ..Default::default()
      },
      artists: vec![SimplifiedArtist {
        name: "Artist".to_string(),
        ..Default::default()
      }],
      available_markets: Vec::new(),
      disc_number: 1,
      duration: ChronoDuration::milliseconds(180_000),
      explicit: false,
      external_ids: HashMap::new(),
      external_urls: HashMap::new(),
      href: None,
      id: Some(TrackId::from_id(id).unwrap().into_static()),
      is_local: false,
      is_playable: Some(true),
      linked_from: None,
      restrictions: None,
      name: format!("Track {id}"),
      popularity: 50,
      preview_url: None,
      track_number: 1,
      r#type: rspotify::model::Type::Track,
    }
  }

  fn saved_track(id: &str) -> SavedTrack {
    SavedTrack {
      added_at: Utc::now(),
      track: full_track(id),
    }
  }

  fn saved_tracks_page(offset: u32, limit: u32, has_next: bool) -> Page<SavedTrack> {
    let ids = match offset {
      0 => vec!["0000000000000000000001", "0000000000000000000002"],
      20 => vec!["0000000000000000000003", "0000000000000000000004"],
      40 => vec!["0000000000000000000005", "0000000000000000000006"],
      _ => vec!["0000000000000000000007", "0000000000000000000008"],
    };

    Page {
      href: "https://example.com/me/tracks".to_string(),
      items: ids.into_iter().map(saved_track).collect(),
      limit,
      next: has_next.then(|| "https://example.com/me/tracks?next".to_string()),
      offset,
      previous: None,
      total: 60,
    }
  }

  /// An API that answers one request with `page`, and its base URL.
  async fn serve_saved_tracks_page(
    page: Page<SavedTrack>,
  ) -> (String, tokio::task::JoinHandle<()>) {
    use crate::infra::network::metadata::tests::read_http_request;
    use tokio::io::AsyncWriteExt;
    let body = serde_json::to_string(&page).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
      let (mut stream, _) = listener.accept().await.unwrap();
      let _ = read_http_request(&mut stream).await;
      let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
      );
      stream.write_all(response.as_bytes()).await.unwrap();
    });
    (base_url, server)
  }

  /// Run one `GetCurrentSavedTracks(None)` against an API that answers with the first saved-tracks page.
  async fn land_first_saved_tracks_page(app: App) -> Arc<Mutex<App>> {
    use crate::infra::network::metadata::tests::fake_spotify_login;
    let (base_url, server) = serve_saved_tracks_page(saved_tracks_page(0, 20, false)).await;
    let app = Arc::new(Mutex::new(app));
    let (spotify, _fake) = fake_spotify_login(base_url);
    let mut network = Network::new(Some(spotify), &app);
    network
      .handle_network_event(IoEvent::GetCurrentSavedTracks(None))
      .await;
    server.await.unwrap();
    app
  }

  #[tokio::test]
  async fn a_liked_songs_page_fills_the_table_only_while_it_shows_liked_songs() {
    use crate::core::app::TrackTableContext;
    let mut app = App::default();
    app.reset_saved_tracks_view();
    let app = land_first_saved_tracks_page(app).await;
    assert_eq!(app.lock().await.track_table.tracks.len(), 2);

    // A playlist opened before the page landed keeps the table; the cache still fills.
    let mut app = App::default();
    app.reset_saved_tracks_view();
    app.reset_playlist_tracks_view(search_playlist_id(), TrackTableContext::MyPlaylists);
    let app = land_first_saved_tracks_page(app).await;
    let app = app.lock().await;
    assert_eq!(
      app.track_table.context,
      Some(TrackTableContext::MyPlaylists)
    );
    assert!(app.track_table.tracks.is_empty());
    assert_eq!(app.saved_tracks_prefix().0.len(), 2);
  }

  #[tokio::test]
  async fn a_prefetched_liked_songs_page_keeps_an_open_playlist_and_moves_the_index() {
    use crate::core::app::TrackTableContext;
    use crate::infra::network::metadata::tests::fake_spotify_login;
    let mut app = App::default();
    app.reset_saved_tracks_view();
    let first = crate::infra::network::mapping::map_page(&saved_tracks_page(0, 20, true), |st| {
      TrackInfo::from(&st.track)
    });
    app.saved_tracks_mut().upsert_page_by_offset(first);
    app.reset_playlist_tracks_view(search_playlist_id(), TrackTableContext::MyPlaylists);
    let generation = app.saved_tracks_prefetch_generation;
    let app = Arc::new(Mutex::new(app));
    let (base_url, server) = serve_saved_tracks_page(saved_tracks_page(20, 20, false)).await;
    let (_spotify, _fake) = fake_spotify_login(base_url);

    prefetch_saved_tracks_page_task(Arc::clone(&app), 20, 20, generation).await;
    server.await.unwrap();

    let app = app.lock().await;
    assert_eq!(
      app.track_table.context,
      Some(TrackTableContext::MyPlaylists)
    );
    assert!(app.track_table.tracks.is_empty());
    assert_eq!(app.saved_tracks_prefix().0.len(), 4);
    assert_eq!(app.library().saved_tracks.index, 1);
  }

  #[test]
  fn reconcile_restores_selection_against_folders_first_order() {
    use crate::core::app::{App, PlaylistFolder, PlaylistFolderItem};
    use crate::core::test_helpers::playlist_info;

    // Root order: P0, folderA, P1, folderB. Restore selection to P1.
    let mut app = App::default();
    // Keep this test about folder-first ordering; the community pin is covered
    // by its own tests.
    app.user_config.behavior.pin_community_playlist = false;
    *app.all_playlists_mut() = vec![
      playlist_info("00000000000000000000p0", "P0", "me", false),
      playlist_info("00000000000000000000p1", "P1", "me", false),
    ];
    *app.playlist_folder_items_mut() = vec![
      PlaylistFolderItem::Playlist {
        index: 0,
        current_id: 0,
      },
      PlaylistFolderItem::Folder(PlaylistFolder {
        generated_name: false,
        name: "A".to_string(),
        current_id: 0,
        target_id: 1,
      }),
      PlaylistFolderItem::Playlist {
        index: 1,
        current_id: 0,
      },
      PlaylistFolderItem::Folder(PlaylistFolder {
        generated_name: false,
        name: "B".to_string(),
        current_id: 0,
        target_id: 2,
      }),
    ];
    app.user_config.behavior.group_folders_first = true;

    reconcile_playlist_selection(&mut app, Some("00000000000000000000p1"), 0, None);

    // Sorted display view is [A, B, P0, P1]; P1 is display index 3, which maps
    // to sidebar row 4 (row 0 is the leading "+ Add Playlist" entry).
    let idx = app
      .view
      .selected_playlist_index
      .expect("selection restored");
    assert_eq!(idx, 4);
    assert!(matches!(
      app.get_playlist_display_item_at(idx - 1),
      Some(PlaylistFolderItem::Playlist { index: 1, .. })
    ));
  }

  #[tokio::test]
  async fn saved_tracks_prefetch_continues_past_an_empty_page_with_a_next_link() {
    use crate::infra::network::requests::fake::use_in_memory_spotify;

    let first = saved_tracks_page(0, 20, true);
    let mut empty = saved_tracks_page(20, 20, true);
    empty.items.clear();
    let final_page = saved_tracks_page(40, 20, false);
    let final_track_id = final_page
      .items
      .last()
      .unwrap()
      .track
      .id
      .as_ref()
      .unwrap()
      .id();
    let _spotify = use_in_memory_spotify(vec![
      (
        "me/tracks",
        Some("20"),
        serde_json::to_value(empty).unwrap(),
      ),
      (
        "me/tracks",
        Some("40"),
        serde_json::to_value(&final_page).unwrap(),
      ),
    ]);
    let mut app = App::default();
    app.reset_saved_tracks_view();
    app
      .saved_tracks_mut()
      .upsert_page_by_offset(map_page(&first, |saved| TrackInfo::from(&saved.track)));
    let generation = app.saved_tracks_prefetch_generation;
    let app = Arc::new(Mutex::new(app));

    prefetch_saved_tracks_page_task(Arc::clone(&app), 20, 20, generation).await;

    let app = app.lock().await;
    let pages = &app.library().saved_tracks;
    let empty_index = pages.page_index_for_offset(20).unwrap();
    assert!(pages
      .get_results(Some(empty_index))
      .unwrap()
      .items
      .is_empty());
    assert_eq!(
      app
        .track_table
        .tracks
        .last()
        .and_then(|track| track.id.as_deref()),
      Some(final_track_id),
      "the table should show tracks beyond the empty page"
    );
  }

  #[tokio::test]
  async fn an_old_saved_tracks_prefetch_keeps_the_reloaded_requests_marker() {
    use crate::infra::network::requests::fake::use_in_memory_spotify;

    let page = serde_json::to_value(saved_tracks_page(20, 20, false)).unwrap();
    // Null cannot deserialize as a saved-tracks page, exercising the error path too.
    for response in [page, serde_json::Value::Null] {
      let _spotify = use_in_memory_spotify(vec![("me/tracks", Some("20"), response)]);
      let mut app = App::default();
      app.reset_saved_tracks_view();
      let generation = app.saved_tracks_prefetch_generation;
      let app = Arc::new(Mutex::new(app));

      tokio::join!(biased;
        prefetch_saved_tracks_page_task(Arc::clone(&app), 20, 20, generation),
        async {
          let mut app = app.lock().await;
          assert!(app.saved_tracks_prefetch_in_flight.contains(&20));
          app.reset_saved_tracks_view();
          assert!(app.saved_tracks_prefetch_in_flight.insert(20));
        }
      );

      let app = app.lock().await;
      assert!(app
        .library()
        .saved_tracks
        .page_index_for_offset(20)
        .is_none());
      assert!(
        app.saved_tracks_prefetch_in_flight.contains(&20),
        "the obsolete response removed the newer request's marker"
      );
    }
  }

  #[tokio::test]
  async fn saved_tracks_prefetch_refetches_a_page_after_a_concurrent_unlike() {
    use crate::infra::network::requests::fake::use_in_memory_spotify;

    let stale = saved_tracks_page(20, 20, false);
    let mut fresh = stale.clone();
    let removed = fresh.items.remove(0).track.id.unwrap().id().to_string();
    let kept = fresh.items[0].track.id.as_ref().unwrap().id().to_string();
    let _spotify = use_in_memory_spotify(vec![
      (
        "me/tracks",
        Some("20"),
        serde_json::to_value(stale).unwrap(),
      ),
      (
        "me/tracks",
        Some("20"),
        serde_json::to_value(fresh).unwrap(),
      ),
    ]);
    let mut app = App::default();
    app.reset_saved_tracks_view();
    app.liked_song_ids_set_mut().insert(removed.clone());
    let generation = app.saved_tracks_prefetch_generation;
    let app = Arc::new(Mutex::new(app));

    tokio::join!(biased;
      prefetch_saved_tracks_page_task(Arc::clone(&app), 20, 20, generation),
      async {
        let mut app = app.lock().await;
        assert!(app.saved_tracks_prefetch_in_flight.contains(&20));
        // The state published by a successful unlike while the request was in flight.
        app.liked_song_ids_set_mut().remove(&removed);
        app.liked_state_epoch = app.liked_state_epoch.wrapping_add(1);
      }
    );

    let app = app.lock().await;
    assert!(!app.liked_song_ids_set().contains(&removed));
    assert!(app.liked_song_ids_set().contains(&kept));
    let page = app.library().saved_tracks.get_results(None).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id.as_deref(), Some(kept.as_str()));
    assert!(!app.saved_tracks_prefetch_in_flight.contains(&20));
  }

  #[tokio::test]
  async fn saved_tracks_foreground_failure_is_published_before_a_queued_reload() {
    use crate::infra::network::requests::fake::use_in_memory_spotify;

    let _spotify = use_in_memory_spotify(vec![("me/tracks", None, serde_json::Value::Null)]);
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = Network::new(None, &app);
    let mut fetch = std::pin::pin!(network.get_current_user_saved_tracks(None));
    // The in-memory response yields once, then the fetch waits for the App lock.
    assert!(futures::poll!(&mut fetch).is_pending());
    let blocked = app.lock().await;
    assert!(futures::poll!(&mut fetch).is_pending());
    let mut reload = std::pin::pin!(app.lock());
    assert!(futures::poll!(&mut reload).is_pending());
    drop(blocked);

    let finished = futures::poll!(&mut fetch).is_ready();
    let reported_before_reload = {
      let mut app = reload.await;
      let reported = !app.api_error().is_empty();
      app.reset_saved_tracks_view();
      app.clear_api_error();
      reported
    };
    if !finished {
      fetch.await;
    }
    assert!(
      app.lock().await.api_error().is_empty(),
      "an older error reached the new load"
    );
    assert!(
      reported_before_reload,
      "the active load must report its error under the same lock"
    );
  }

  #[test]
  fn next_saved_tracks_offset_uses_page_limit() {
    let page = saved_tracks_page(20, 20, true);
    assert_eq!(next_page_offset(&page, 20), Some(40));
  }

  #[test]
  fn next_saved_tracks_offset_returns_none_without_next_link() {
    let page = saved_tracks_page(20, 20, false);
    assert_eq!(next_page_offset(&page, 20), None);
  }

  #[test]
  fn next_saved_tracks_offset_requires_a_matching_page_and_forward_progress() {
    let mut page = saved_tracks_page(20, 20, true);
    assert_eq!(next_page_offset(&page, 40), None);
    page.limit = 0;
    assert_eq!(next_page_offset(&page, 20), None);
    page.limit = u32::MAX;
    assert_eq!(next_page_offset(&page, 20), None);
  }

  #[test]
  fn uri_batches_split_large_contains_requests() {
    let uris = (0..120)
      .map(|index| format!("spotify:track:{index:022}"))
      .collect::<Vec<_>>();
    let batches = uri_batches(&uris)
      .map(|batch| batch.len())
      .collect::<Vec<_>>();

    assert_eq!(batches, vec![40, 40, 40]);
  }

  #[tokio::test]
  async fn library_contains_sends_its_batches_together_and_keeps_the_uri_order() {
    use crate::infra::network::metadata::tests::{fake_spotify_login, read_http_request};
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
      // All three batches must be in flight before any is answered.
      let mut held = Vec::new();
      for _ in 0..3 {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = read_http_request(&mut stream).await;
        let request_line = request.lines().next().unwrap_or_default().to_string();
        let answers: Vec<bool> = request_line
          .split("spotify%3Atrack%3A")
          .skip(1)
          .map(|id| {
            let digits: String = id.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().unwrap() % 3 == 0
          })
          .collect();
        held.push((stream, serde_json::to_string(&answers).unwrap()));
      }
      for (mut stream, body) in held {
        let response = format!(
          "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
          body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
      }
    });
    let app = Arc::new(Mutex::new(App::default()));
    let (spotify, _fake) = fake_spotify_login(base_url);
    let network = Network::new(Some(spotify), &app);
    let uris = (0..100)
      .map(|index| format!("spotify:track:{index:022}"))
      .collect::<Vec<_>>();

    let answers = tokio::time::timeout(
      Duration::from_secs(10),
      network.library_contains_uris(&uris),
    )
    .await
    .expect("the batches must not wait for each other")
    .unwrap();

    server.await.unwrap();
    let expected: Vec<bool> = (0..100).map(|index| index % 3 == 0).collect();
    assert_eq!(answers, expected);
  }

  #[test]
  fn populate_liked_song_ids_from_saved_tracks_uses_raw_track_ids() {
    let page = saved_tracks_page(0, 20, false);
    let mut liked_song_ids_set = HashSet::new();

    populate_liked_song_ids_from_saved_tracks(&mut liked_song_ids_set, &page);

    assert!(liked_song_ids_set.contains("0000000000000000000001"));
    assert!(liked_song_ids_set.contains("0000000000000000000002"));
    assert!(!liked_song_ids_set.contains("spotify:track:0000000000000000000001"));
  }

  #[test]
  fn playlist_track_filter_matches_title_artist_album_case_insensitively() {
    let mut track = TrackInfo::from(&full_track("0000000000000000000001"));
    track.name = "Midnight City".to_string();
    track.artists = vec!["M83".to_string()];
    track.album = "Hurry Up".to_string();

    assert!(playlist_track_info_matches_terms(
      &track,
      &playlist_track_search_terms("midnight")
    ));
    assert!(playlist_track_info_matches_terms(
      &track,
      &playlist_track_search_terms("m83")
    ));
    assert!(playlist_track_info_matches_terms(
      &track,
      &playlist_track_search_terms("hurry")
    ));
    assert!(playlist_track_info_matches_terms(
      &track,
      &playlist_track_search_terms("MIDNIGHT m83")
    ));
  }

  #[test]
  fn playlist_track_filter_requires_every_query_term() {
    let mut track = TrackInfo::from(&full_track("0000000000000000000001"));
    track.name = "Midnight City".to_string();
    track.artists = vec!["M83".to_string()];
    track.album = "Hurry Up".to_string();

    assert!(playlist_track_info_matches_terms(
      &track,
      &playlist_track_search_terms("city hurry")
    ));
    assert!(!playlist_track_info_matches_terms(
      &track,
      &playlist_track_search_terms("city missing")
    ));
  }

  #[test]
  fn external_fallback_only_for_confirmed_external_403s() {
    use PlaylistAccess::{External, Owned, Unknown};

    // The one path that may use the librespot fallback.
    assert!(should_attempt_external_fallback(External, true));
    // An owned playlist that 403s is a diagnosable server error, never a
    // silent fallback.
    assert!(!should_attempt_external_fallback(Owned, true));
    assert!(!should_attempt_external_fallback(Unknown, true));
    // Non-403 failures keep their real error whatever the relationship.
    assert!(!should_attempt_external_fallback(External, false));
    assert!(!should_attempt_external_fallback(Owned, false));
    assert!(!should_attempt_external_fallback(Unknown, false));
  }

  #[test]
  fn only_a_404_on_a_known_spotify_owned_playlist_counts_as_hidden() {
    // Release Radar / daylist: the Web API hides them behind a 404.
    assert!(is_hidden_spotify_owned_playlist(true, Some("spotify")));
    // A 404 on anyone else's playlist, or an unknown one, is a real miss.
    assert!(!is_hidden_spotify_owned_playlist(true, Some("someone")));
    assert!(!is_hidden_spotify_owned_playlist(true, None));
    // Other failures on a Spotify-owned playlist keep their real error.
    assert!(!is_hidden_spotify_owned_playlist(false, Some("spotify")));
  }

  #[test]
  fn playlist_page_next_offset_ignores_compacted_item_count() {
    // A compacted page: zero domain items, but `next` promises more raw
    // slots. Pagination must still advance to the adjacent raw offset.
    let empty_nonterminal = domain_track_page(0, 50, 120, true, vec![]);
    assert_eq!(playlist_page_next_offset(&empty_nonterminal, 0), Some(50));

    let empty_terminal = domain_track_page(100, 50, 120, false, vec![]);
    assert_eq!(playlist_page_next_offset(&empty_terminal, 100), None);

    // A zero limit cannot advance: terminate instead of looping on one offset.
    let zero_limit = domain_track_page(0, 0, 120, true, vec![]);
    assert_eq!(playlist_page_next_offset(&zero_limit, 0), None);

    // A stale response offset must not repeat pagination: requesting 50 but
    // receiving offset 0 would otherwise request 50 again forever.
    let stale = domain_track_page(0, 50, 120, true, vec![]);
    assert_eq!(playlist_page_next_offset(&stale, 50), None);

    // An overflowing next offset terminates instead of wrapping around.
    let overflowing = domain_track_page(u32::MAX, 1, u32::MAX, true, vec![]);
    assert_eq!(playlist_page_next_offset(&overflowing, u32::MAX), None);
  }

  #[test]
  fn external_fallback_cache_remembers_confirmed_external_ids() {
    let mut cache = ExternalPlaylistFallbackCacheInner::default();
    assert!(!cache.is_external("external"));

    cache.mark_external("external");
    assert!(cache.is_external("external"));
    assert!(!cache.is_external("other"));
  }

  #[test]
  fn external_fallback_cache_stays_bounded() {
    let mut cache = ExternalPlaylistFallbackCacheInner::default();
    for index in 0..EXTERNAL_PLAYLIST_FALLBACK_CAP + 5 {
      cache.mark_external(&format!("playlist-{index}"));
    }

    assert!(cache.order.len() <= EXTERNAL_PLAYLIST_FALLBACK_CAP);
    assert!(cache.external_ids.len() <= EXTERNAL_PLAYLIST_FALLBACK_CAP);
    // The newest confirmation survives eviction.
    assert!(cache.is_external(&format!("playlist-{}", EXTERNAL_PLAYLIST_FALLBACK_CAP + 4)));
  }

  #[test]
  fn external_unavailable_status_names_development_mode() {
    assert!(EXTERNAL_PLAYLIST_UNAVAILABLE_STATUS.contains("Development Mode"));
  }
}

fn build_flat_playlist_items(playlists: &[PlaylistInfo]) -> Vec<PlaylistFolderItem> {
  playlists
    .iter()
    .enumerate()
    .map(|(index, _)| PlaylistFolderItem::Playlist {
      index,
      current_id: 0,
    })
    .collect()
}

fn reconcile_playlist_selection(
  app: &mut App,
  preferred_playlist_id: Option<&str>,
  preferred_folder_id: usize,
  preferred_selected_index: Option<usize>,
) {
  if app.playlist_folder_items().is_empty() {
    app.current_playlist_folder_id = 0;
    app.view.selected_playlist_index = None;
    return;
  }

  let folder_has_visible = |folder_id: usize, app: &App| {
    app.playlist_folder_items().iter().any(|item| match item {
      PlaylistFolderItem::Folder(folder) => folder.current_id == folder_id,
      PlaylistFolderItem::Playlist { current_id, .. } => *current_id == folder_id,
      PlaylistFolderItem::CommunityPin => false,
    })
  };

  app.current_playlist_folder_id = if folder_has_visible(preferred_folder_id, app) {
    preferred_folder_id
  } else {
    0
  };

  if let Some(playlist_id) = preferred_playlist_id {
    let visible_playlist_index = app
      .get_playlist_display_items()
      .into_iter()
      .enumerate()
      .find_map(|(display_idx, item)| match item {
        PlaylistFolderItem::Playlist { index, .. } => app
          .all_playlists()
          .get(*index)
          .filter(|playlist| playlist.id.as_deref() == Some(playlist_id))
          .map(|_| display_idx),
        PlaylistFolderItem::Folder(_) | PlaylistFolderItem::CommunityPin => None,
      });

    if let Some(display_idx) = visible_playlist_index {
      // Sidebar rows are offset by the leading "+ Add Playlist" row.
      app.view.selected_playlist_index = Some(display_idx + 1);
      return;
    }

    let mut target_folder: Option<usize> = None;
    for item in app.playlist_folder_items() {
      if let PlaylistFolderItem::Playlist { index, current_id } = item {
        if let Some(playlist) = app.all_playlists().get(*index) {
          if playlist.id.as_deref() == Some(playlist_id) {
            target_folder = Some(*current_id);
            break;
          }
        }
      }
    }

    if let Some(folder_id) = target_folder {
      app.current_playlist_folder_id = folder_id;
      let display_idx = app
        .get_playlist_display_items()
        .into_iter()
        .enumerate()
        .find_map(|(idx, item)| match item {
          PlaylistFolderItem::Playlist { index, .. } => app
            .all_playlists()
            .get(*index)
            .filter(|playlist| playlist.id.as_deref() == Some(playlist_id))
            .map(|_| idx),
          PlaylistFolderItem::Folder(_) | PlaylistFolderItem::CommunityPin => None,
        });
      if let Some(idx) = display_idx {
        // Sidebar rows are offset by the leading "+ Add Playlist" row.
        app.view.selected_playlist_index = Some(idx + 1);
        return;
      }
    }
  }

  // Sidebar rows run 0..=count: row 0 is "+ Add Playlist", items follow, so a
  // preferred row clamps to `count` (the last item), not `count - 1`.
  let visible_count = app.get_playlist_display_count();
  if visible_count == 0 {
    app.current_playlist_folder_id = 0;
    let root_count = app.get_playlist_display_count();
    app.view.selected_playlist_index = if root_count == 0 {
      None
    } else {
      Some(preferred_selected_index.unwrap_or(0).min(root_count))
    };
    return;
  }

  app.view.selected_playlist_index = Some(preferred_selected_index.unwrap_or(0).min(visible_count));
}

fn structurize_playlist_folders(
  nodes: &[PlaylistFolderNode],
  playlists: &[PlaylistInfo],
) -> Vec<PlaylistFolderItem> {
  use std::collections::{HashMap, HashSet};

  let playlist_map: HashMap<String, usize> = playlists
    .iter()
    .enumerate()
    .filter_map(|(idx, playlist)| playlist.id.clone().map(|id| (id, idx)))
    .collect();

  let mut items: Vec<PlaylistFolderItem> = Vec::new();
  let mut next_folder_id: usize = 1;
  let mut used_playlist_indices: HashSet<usize> = HashSet::new();

  fn walk(
    nodes: &[PlaylistFolderNode],
    current_folder_id: usize,
    items: &mut Vec<PlaylistFolderItem>,
    next_folder_id: &mut usize,
    playlist_map: &std::collections::HashMap<String, usize>,
    used_playlist_indices: &mut std::collections::HashSet<usize>,
  ) {
    for node in nodes {
      match node.node_type {
        PlaylistFolderNodeType::Folder => {
          let folder_id = *next_folder_id;
          *next_folder_id += 1;

          let name = node
            .name
            .as_deref()
            .unwrap_or(crate::core::i18n::EN.status.infra.unnamed_folder)
            .to_string();

          items.push(PlaylistFolderItem::Folder(PlaylistFolder {
            generated_name: node.name.is_none(),
            name: name.clone(),
            current_id: current_folder_id,
            target_id: folder_id,
          }));

          items.push(PlaylistFolderItem::Folder(PlaylistFolder {
            generated_name: node.name.is_none(),
            name: format!("\u{2190} {}", name),
            current_id: folder_id,
            target_id: current_folder_id,
          }));

          walk(
            &node.children,
            folder_id,
            items,
            next_folder_id,
            playlist_map,
            used_playlist_indices,
          );
        }
        PlaylistFolderNodeType::Playlist => {
          let playlist_id = node
            .uri
            .strip_prefix("spotify:playlist:")
            .unwrap_or(&node.uri);

          if let Some(&index) = playlist_map.get(playlist_id) {
            items.push(PlaylistFolderItem::Playlist {
              index,
              current_id: current_folder_id,
            });
            used_playlist_indices.insert(index);
          }
        }
      }
    }
  }

  walk(
    nodes,
    0,
    &mut items,
    &mut next_folder_id,
    &playlist_map,
    &mut used_playlist_indices,
  );

  for (index, _) in playlists.iter().enumerate() {
    if !used_playlist_indices.contains(&index) {
      items.push(PlaylistFolderItem::Playlist {
        index,
        current_id: 0,
      });
    }
  }

  items
}

#[cfg(test)]
mod folder_label_tests {
  use super::*;
  use crate::core::i18n::{EN, ZH_HANS, ZH_HANT};

  #[test]
  fn only_absent_folder_names_receive_the_localized_fallback() {
    let folder = |name: Option<&str>, children| PlaylistFolderNode {
      name: name.map(str::to_string),
      node_type: PlaylistFolderNodeType::Folder,
      uri: String::new(),
      children,
    };
    let nodes = vec![
      folder(None, vec![folder(None, Vec::new())]),
      folder(Some("Unnamed Folder"), Vec::new()),
      folder(Some(""), Vec::new()),
    ];
    let names = |items: &[PlaylistFolderItem], strings: &crate::core::i18n::Strings| {
      items
        .iter()
        .filter_map(|item| match item {
          PlaylistFolderItem::Folder(folder) => Some(folder.display_name(strings).into_owned()),
          _ => None,
        })
        .collect::<Vec<_>>()
    };

    let cached = structurize_playlist_folders(&nodes, &[]);
    for (strings, fallback) in [
      (&EN, "Unnamed Folder"),
      (&ZH_HANS, "未命名文件夹"),
      (&ZH_HANT, "未命名資料夾"),
    ] {
      assert_eq!(
        names(&cached, strings),
        vec![
          fallback.to_string(),
          format!("← {fallback}"),
          fallback.to_string(),
          format!("← {fallback}"),
          "Unnamed Folder".to_string(),
          "← Unnamed Folder".to_string(),
          String::new(),
          "← ".to_string(),
        ]
      );
    }
  }
}
