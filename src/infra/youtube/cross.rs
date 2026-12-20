//! Playing cross-playlist entries (`cross_playlists.yml`) through the native
//! queue.
//!
//! An entry has copies of one recording on several sites. [`resolver::play_order`]
//! says which copy to try first. When the copy that should play is missing,
//! the copy is looked up when the entry is queued: a YouTube Music search,
//! then a SoundCloud search when that finds nothing. Only a confident match
//! (same normalised artist and title, durations within three seconds) is
//! kept, and it is written back to the file, so the next play needs no search.
//!
//! A Bandcamp copy that cannot be streamed is marked `streamable: false` in
//! the file, and the same entry continues with its next copy, so the queue
//! does not skip the track.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use tokio::sync::Mutex;

use super::dispatch::build_source;
#[cfg(test)]
use super::music::MusicTrack;
use super::site::Site;
#[cfg(test)]
use super::site_client::first_confident_match;
use super::site_client::{SiteClient, SiteHandle};
#[cfg(test)]
use super::site_search::SiteHit;
#[cfg(test)]
use super::uri_for_video_id;
use crate::core::app::{entry_queue_item, App};
#[cfg(test)]
use crate::core::cross_playlists::is_confident_match;
use crate::core::cross_playlists::matcher::MatchEvidence;
use crate::core::cross_playlists::resolver;
use crate::core::cross_playlists::store;
use crate::core::cross_playlists::{
  candidate_site_for_uri, Candidate, CandidateSite, CrossEntry, CrossFile,
};
use crate::core::engine::QueueItem;
use crate::core::plugin_api::TrackInfo;

/// A queue item for `uri`, with the metadata the queue and history show.
pub(crate) fn queue_track(
  uri: &str,
  name: &str,
  artist: &str,
  duration_ms: Option<u64>,
) -> TrackInfo {
  TrackInfo {
    generated_name: None,
    uri: Some(uri.to_string()),
    name: name.to_string(),
    artists: if artist.is_empty() {
      Vec::new()
    } else {
      vec![artist.to_string()]
    },
    album: String::new(),
    duration_ms: duration_ms.unwrap_or(0),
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

/// The queue item of an entry playing through `uri`.
fn entry_track(entry: &CrossEntry, uri: &str) -> TrackInfo {
  queue_track(uri, &entry.title, &entry.artist, entry.duration_ms)
}

/// The first YouTube Music hit that is the same recording as the given
/// artist, title and duration (see [`is_confident_match`]).
#[cfg(test)]
pub(crate) fn confident_youtube_hit<'a>(
  artist: &str,
  title: &str,
  duration_ms: Option<u64>,
  hits: &'a [MusicTrack],
) -> Option<&'a MusicTrack> {
  hits.iter().find(|hit| {
    let hit_artist = hit.artists.first().map(String::as_str).unwrap_or_default();
    is_confident_match(
      artist,
      title,
      duration_ms,
      hit_artist,
      &hit.title,
      hit.duration_ms,
    )
  })
}

/// Whether a YouTube Music hit list has a confident match for `entry`.
/// Returns the `youtube:` URI of the first such hit.
#[cfg(test)]
pub(crate) fn youtube_match(entry: &CrossEntry, hits: &[MusicTrack]) -> Option<String> {
  confident_youtube_hit(&entry.artist, &entry.title, entry.duration_ms, hits)
    .map(|hit| uri_for_video_id(&hit.video_id))
}

/// Whether a SoundCloud search has a confident match for `entry`. Returns the
/// `soundcloud:` URI of the first such hit.
#[cfg(test)]
pub(crate) fn soundcloud_match(entry: &CrossEntry, hits: &[SiteHit]) -> Option<String> {
  confident_soundcloud_hit(&entry.artist, &entry.title, entry.duration_ms, hits)
    .and_then(|hit| Site::SoundCloud.page_uri(&hit.page_url).ok())
}

/// The first SoundCloud hit that is the same recording as the given artist,
/// title and duration (see [`is_confident_match`]).
#[cfg(test)]
pub(crate) fn confident_soundcloud_hit<'a>(
  artist: &str,
  title: &str,
  duration_ms: Option<u64>,
  hits: &'a [SiteHit],
) -> Option<&'a SiteHit> {
  hits
    .iter()
    .filter(|hit| hit.site == Site::SoundCloud)
    .find(|hit| {
      is_confident_match(
        artist,
        title,
        duration_ms,
        &hit.artist,
        &hit.title,
        (hit.duration_ms > 0).then_some(hit.duration_ms),
      )
    })
}

/// The name of a track from its Bandcamp or SoundCloud page address, for a
/// direct start where the page's metadata is not known: the last path segment
/// with dashes as spaces.
pub(crate) fn title_from_page_uri(uri: &str) -> String {
  Site::target_from_uri(uri)
    .ok()
    .and_then(|(_, page)| {
      url::Url::parse(&page)
        .ok()?
        .path_segments()?
        .next_back()
        .map(|slug| slug.replace(['-', '_'], " "))
    })
    .filter(|title| !title.trim().is_empty())
    .unwrap_or_else(|| uri.to_string())
}

fn cross_path() -> Result<PathBuf> {
  store::default_path()
}

/// Finds the copies an entry lacks, when its preferred copy is missing. A
/// verified Bandcamp copy that is still streamable is preferred and needs no
/// lookup. Otherwise a missing YouTube copy is searched for on YouTube Music,
/// and a missing SoundCloud copy is searched for only when YouTube has none.
/// The found copies are set on `entry` and returned for the write-back.
pub(crate) async fn complete_entry(
  app: &Arc<Mutex<App>>,
  entry: &mut CrossEntry,
) -> Vec<(CandidateSite, Candidate)> {
  complete_entry_reporting(app, entry).await.0
}

/// [`complete_entry`], also reporting why the lookup found nothing: when every search it ran
/// failed, the first failure's text. A search that answered with no match is not a failure.
pub(crate) async fn complete_entry_reporting(
  app: &Arc<Mutex<App>>,
  entry: &mut CrossEntry,
) -> (Vec<(CandidateSite, Candidate)>, Option<String>) {
  let (found, failure, _mbid) = complete_entry_with_progress(app, entry, None).await;
  (found, failure)
}

/// Runs the four-stage cross-link pipeline for `entry`, updating live stage progress on `App`
/// when `playlist` is `Some`. Returns `(found_copies, first_failure_if_all_failed, recording_mbid)`.
pub(crate) async fn complete_entry_with_progress(
  app: &Arc<Mutex<App>>,
  entry: &mut CrossEntry,
  playlist: Option<&str>,
) -> (
  Vec<(CandidateSite, Candidate)>,
  Option<String>,
  Option<String>,
) {
  use super::matcher_live;
  use crate::core::app::CrossLookupStage;

  let cancel = tokio_util::sync::CancellationToken::new();
  let mut found: Vec<(CandidateSite, Candidate)> = Vec::new();
  let mut recording_mbid: Option<String> = None;

  let bandcamp_preferred = entry
    .candidates
    .bandcamp
    .as_ref()
    .is_some_and(|c| c.verified && c.streamable != Some(false));
  if bandcamp_preferred && playlist.is_none() {
    return (found, None, None);
  }

  let missing_count = [
    CandidateSite::Bandcamp,
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
  ]
  .into_iter()
  .filter(|site| entry.candidates.get(*site).is_none())
  .count();
  if missing_count == 0 {
    return (found, None, None);
  }

  // Total visible steps: Stage 1 metadata + Stage 2 MusicBrainz + missing site searches.
  let total_steps = (2 + missing_count).min(u8::MAX as usize) as u8;
  let mut step = 0u8;
  let report_stage = |step: u8, stage: CrossLookupStage| {
    let app = Arc::clone(app);
    let pl = playlist.map(ToString::to_string);
    let artist = entry.artist.clone();
    let title = entry.title.clone();
    async move {
      if let Some(pl) = pl {
        app
          .lock()
          .await
          .set_copy_lookup_stage(&pl, &artist, &title, stage, step, total_steps);
      }
    }
  };

  // Remember the first existing copy to use as the Stage 1/2/4 reference.
  let ref_copy: Option<(CandidateSite, String)> = [
    CandidateSite::Bandcamp,
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
  ]
  .into_iter()
  .find_map(|site| entry.candidates.get(site).map(|c| (site, c.uri.clone())));

  // Stage 1: Source links and ISRC from an existing copy's public page.
  let mut discovered_isrc: Option<String> = None;
  let mut ref_page_url: Option<String> = None;
  step = step.saturating_add(1);
  if let Some((ref_site, ref_uri)) = ref_copy.as_ref() {
    report_stage(step, CrossLookupStage::ReadingMetadata).await;
    if let Ok((_kind, target)) = Site::target_from_uri(ref_uri) {
      let site_kind = super::site_client::to_site_kind(*ref_site);
      if let Ok(page_url) = site_kind.watch_url(&target) {
        let proofs = matcher_live::fetch_source_proofs(&page_url, &cancel).await;
        discovered_isrc = proofs.isrc;
        ref_page_url = Some(page_url);
        for link in proofs.external_links {
          if let Some((site, uri)) = matcher_live::uri_for_external_link(&link) {
            insert_proven(
              &entry.candidates,
              &mut found,
              site,
              uri,
              MatchEvidence::Link,
            );
          }
        }
      }
    }
  }

  // Stage 2: MusicBrainz URL / ISRC relations (1 req/s shared rate limiter).
  let still_missing = [
    CandidateSite::Bandcamp,
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
  ]
  .into_iter()
  .any(|site| entry.candidates.get(site).is_none() && !found.iter().any(|(s, _)| *s == site));
  step = step.saturating_add(1);
  if still_missing && (ref_page_url.is_some() || discovered_isrc.is_some()) {
    report_stage(step, CrossLookupStage::CheckingMusicBrainz).await;
    let mb_base = matcher_live::musicbrainz_base_with(
      std::env::var(matcher_live::MUSICBRAINZ_BASE_URL_ENV)
        .ok()
        .as_deref(),
    );
    let mb = matcher_live::lookup_musicbrainz(
      &mb_base,
      ref_page_url.as_deref(),
      discovered_isrc.as_deref(),
      &cancel,
    )
    .await;
    recording_mbid = mb.recording_mbid;
    for link in mb.external_links {
      if let Some((site, uri)) = matcher_live::uri_for_external_link(&link) {
        insert_proven(
          &entry.candidates,
          &mut found,
          site,
          uri,
          MatchEvidence::MusicBrainz,
        );
      }
    }
  }

  // Stage 3 & Stage 4: Search missing sites with guardrails, plus optional fingerprint proof.
  let query = lookup_query(&entry.artist, &entry.title);
  let mut attempts = 0usize;
  let mut failures: Vec<String> = Vec::new();
  for site in [
    CandidateSite::Bandcamp,
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
  ] {
    let already = entry.candidates.get(site).is_some() || found.iter().any(|(s, _)| *s == site);
    if already {
      continue;
    }
    step = step.saturating_add(1);
    attempts += 1;
    report_stage(step, CrossLookupStage::SearchingSite(site)).await;
    let source = build_source(app).await;
    let client = SiteHandle::new(&source, site);
    match client.search(&query, 8).await {
      Ok(hits) => {
        if let Some((cand, needs_fp)) =
          matcher_live::select_guardrail_candidate(&entry.title, entry.duration_ms, &hits)
        {
          if needs_fp {
            if let Some((ref_site, ref_uri)) = ref_copy.as_ref() {
              if let Ok((_k, ref_target)) = Site::target_from_uri(ref_uri) {
                report_stage(step, CrossLookupStage::Fingerprinting(site)).await;
                let ref_client = SiteHandle::new(&source, *ref_site);
                let is_video = site == CandidateSite::YouTube && !cand.art_track;
                if let Some(ev) = matcher_live::confirm_by_fingerprint(
                  &ref_client,
                  &ref_target,
                  entry.duration_ms,
                  &client,
                  &cand.target,
                  cand.duration_ms,
                  is_video,
                )
                .await
                {
                  insert_proven(&entry.candidates, &mut found, site, cand.uri.clone(), ev);
                }
              }
            }
          } else {
            insert_proven(
              &entry.candidates,
              &mut found,
              site,
              cand.uri.clone(),
              MatchEvidence::Metadata,
            );
          }
        }
      }
      Err(error) => failures.push(format!("{error:#}")),
    }
  }

  for (site, candidate) in &found {
    entry.candidates.set(*site, candidate.clone());
  }
  let failure = if attempts > 0 && failures.len() == attempts {
    failures.into_iter().next()
  } else {
    None
  };
  (found, failure, recording_mbid)
}

/// Searches one site through [`SiteClient`] and records the first confident match.
#[cfg(test)]
#[allow(dead_code)]
async fn lookup_copy<S: SiteClient>(
  client: &S,
  entry: &CrossEntry,
  query: &str,
  verified: bool,
  found: &mut Vec<(CandidateSite, Candidate)>,
  failures: &mut Vec<String>,
) {
  match client.search(query, 0).await {
    Ok(hits) => {
      if let Some(matched) =
        first_confident_match(&entry.artist, &entry.title, entry.duration_ms, &hits)
      {
        found.push((
          client.id(),
          Candidate {
            uri: matched.uri.clone(),
            verified,
            streamable: None,
            evidence: Some(MatchEvidence::Metadata),
          },
        ));
      }
    }
    Err(error) => failures.push(format!("{error:#}")),
  }
}

/// Copies found for one entry, keyed by the site they belong to.
type FoundCopies = Vec<(CandidateSite, Candidate)>;
/// One entry's identity (artist, title) with the copies found for it.
type FoundEntry = (String, String, FoundCopies);

fn insert_proven(
  candidates: &crate::core::cross_playlists::Candidates,
  found: &mut Vec<(CandidateSite, Candidate)>,
  site: CandidateSite,
  uri: String,
  evidence: MatchEvidence,
) {
  if candidates.get(site).is_none() && !found.iter().any(|(s, _)| *s == site) {
    let verified = matches!(
      evidence,
      MatchEvidence::Link
        | MatchEvidence::Isrc
        | MatchEvidence::MusicBrainz
        | MatchEvidence::Fingerprint
    );
    found.push((
      site,
      Candidate {
        uri,
        verified,
        streamable: None,
        evidence: Some(evidence),
      },
    ));
  }
}

#[cfg(test)]
fn unverified(uri: String) -> Candidate {
  Candidate {
    uri,
    verified: false,
    streamable: None,
    evidence: None,
  }
}

/// Writes looked-up copies back to the file, each under its entry's identity.
/// A failed write only costs the next play a repeated search, so it is logged.
async fn write_back(playlist: String, found: Vec<FoundEntry>) {
  if found.iter().all(|(_, _, copies)| copies.is_empty()) {
    return;
  }
  let result = tokio::task::spawn_blocking(move || -> Result<()> {
    let path = cross_path()?;
    store::update(&path, |file: &mut CrossFile| {
      let Some(list) = file.playlists.iter_mut().find(|p| p.name == playlist) else {
        return Ok(());
      };
      for (artist, title, copies) in found {
        let Some(index) = list.find_same_track(&artist, &title) else {
          continue;
        };
        for (site, candidate) in copies {
          list.entries[index].candidates.set(site, candidate);
        }
      }
      Ok(())
    })
  })
  .await;
  match result {
    Ok(Ok(())) => {}
    Ok(Err(error)) => log::info!("cross playlists: write-back skipped: {error:#}"),
    Err(error) => log::info!("cross playlists: write-back task failed: {error}"),
  }
}

/// Loads the file on the blocking pool.
async fn load_file() -> Result<CrossFile> {
  tokio::task::spawn_blocking(|| store::load(&cross_path()?))
    .await
    .map_err(anyhow::Error::from)?
}

/// Re-reads the file and publishes the playlist summaries to the sidebar. A
/// file that cannot be read leaves the sidebar empty and says why.
pub(crate) async fn load_summaries(app: &Arc<Mutex<App>>) {
  let dir = app.lock().await.offline_dir();
  let summaries = match load_file().await {
    Ok(file) => tokio::task::spawn_blocking(move || {
      let mut summaries = file.summaries();
      for summary in summaries.iter_mut() {
        if let Some(list) = file.playlist(&summary.name).filter(|list| list.offline) {
          summary.offline_bytes = crate::core::cross_playlists::offline::playlist_bytes(&dir, list);
        }
      }
      summaries
    })
    .await
    .unwrap_or_default(),
    Err(error) => {
      set_status(app, format!("Cannot load cross playlists: {error:#}")).await;
      Vec::new()
    }
  };
  app.lock().await.set_cross_playlists(summaries);
}

/// How many entries without a playable copy are looked up at the same time when a playlist starts.
const ENTRY_LOOKUPS_AT_ONCE: usize = 6;

/// Play cross-playlist `name` from entry `start` (0-based): every entry from there on is
/// resolved to its first playable copy (looking up the copies of entries that have none), and
/// the play queue starts them, so its mode decides what plays between them. With `shuffle`,
/// the entries are dealt in a random order instead of file order.
pub(crate) async fn play_cross_playlist(
  app: &Arc<Mutex<App>>,
  name: &str,
  start: usize,
  shuffle: bool,
) {
  let file = match load_file().await {
    Ok(file) => file,
    Err(error) => return set_status(app, format!("Cannot load cross playlists: {error:#}")).await,
  };
  let Some(playlist) = file.playlist(name).cloned() else {
    return set_status(app, format!("No cross playlist named \"{name}\"")).await;
  };
  let mut tracks = Vec::new();
  let mut without_copy = 0usize;
  let mut found_all = Vec::new();
  let mut completed = Vec::new();
  // Only entries with no playable copy are looked up, several at a time, so a playlist starts
  // without a search per entry. The order of the entries is kept.
  let looked_up: Vec<(CrossEntry, Vec<(CandidateSite, Candidate)>)> = {
    use futures::StreamExt;
    futures::stream::iter(playlist.entries.iter().skip(start).cloned())
      .map(|mut entry| async move {
        let found = if resolver::play_order(&entry).is_empty() {
          complete_entry(app, &mut entry).await
        } else {
          Vec::new()
        };
        (entry, found)
      })
      .buffered(ENTRY_LOOKUPS_AT_ONCE)
      .collect()
      .await
  };
  for (entry, found) in looked_up {
    if !found.is_empty() {
      found_all.push((entry.artist.clone(), entry.title.clone(), found));
    }
    match resolver::play_order(&entry).first() {
      Some(planned) => tracks.push(entry_track(&entry, planned.uri)),
      None => without_copy += 1,
    }
    completed.push(entry);
  }
  write_back(name.to_string(), found_all).await;
  let items: Vec<QueueItem> = completed
    .iter()
    .filter_map(|entry| entry_queue_item(name, entry))
    .collect();
  if items.is_empty() {
    return set_status(
      app,
      format!("Cross playlist \"{name}\" has no playable entries from here on"),
    )
    .await;
  }
  let count = items.len();
  let entry_uris: Vec<String> = tracks
    .iter()
    .filter_map(|track| track.uri.clone())
    .collect();
  {
    // The play queue plays the playlist one track at a time, so its mode decides what comes
    // between the tracks: suggestions in partial mode, nothing in zero mode.
    let mut guard = app.lock().await;
    if shuffle {
      guard.play_queue_mut().start_shuffled_playlist(items);
    } else {
      guard.play_queue_mut().start_playlist(items);
    }
    guard.set_cross_playlist(Some((name.to_string(), entry_uris)));
  }
  super::mix::start_home_mix(app, false).await;
  set_status(
    app,
    format!("Playing \"{name}\": {count} tracks, {without_copy} without a copy"),
  )
  .await;
}

/// Looks up the copies that an entry saved through the Save overlay lacks, and writes the ones
/// found to playlist `playlist`. The lookup is then marked finished in the App.
pub(crate) async fn fill_cross_copies(
  app: Arc<Mutex<App>>,
  playlist: String,
  artist: String,
  title: String,
  duration_ms: Option<u64>,
) {
  let file = load_file().await.unwrap_or_default();
  let known = file.playlist(&playlist).and_then(|list| {
    list
      .find_same_track(&artist, &title)
      .map(|index| list.entries[index].clone())
  });
  let mut entry = known.unwrap_or_else(|| CrossEntry {
    artist: artist.clone(),
    title: title.clone(),
    duration_ms,
    added: String::new(),
    candidates: Default::default(),
    local_path: None,
  });
  let (found, failure, recording_mbid) =
    complete_entry_with_progress(&app, &mut entry, Some(&playlist)).await;
  let count = found.len();
  let status = cross_lookup_status(&entry, &found, failure.as_deref());
  {
    let mut guard = app.lock().await;
    if let Some(mbid) = recording_mbid {
      guard
        .listenbrainz
        .known_mbids
        .insert(crate::core::app::lb_track_key(&artist, &title), mbid);
    }
    guard.set_copy_lookup_stage(
      &playlist,
      &artist,
      &title,
      crate::core::app::CrossLookupStage::Saving,
      0,
      0,
    );
  }
  write_back(
    playlist.clone(),
    vec![(artist.clone(), title.clone(), found)],
  )
  .await;
  let mut guard = app.lock().await;
  guard.finish_copy_lookup(&playlist, &artist, &title);
  if guard.note_player_rematch_lookup(&playlist, &artist, &title, count, failure) {
    return;
  }
  drop(guard);
  set_status(&app, status).await;
}

/// Formats a per-platform cross-link status message naming linked copies and offering `f` when
/// a platform remains unmatched.
fn cross_lookup_status(
  entry: &CrossEntry,
  found: &[(CandidateSite, Candidate)],
  failure: Option<&str>,
) -> String {
  let site_name = |site: CandidateSite| match site {
    CandidateSite::Bandcamp => "Bandcamp",
    CandidateSite::YouTube => "YouTube",
    CandidateSite::SoundCloud => "SoundCloud",
  };
  let mut parts: Vec<String> = found
    .iter()
    .map(|(site, cand)| {
      let ev = cand
        .evidence
        .map(MatchEvidence::label)
        .unwrap_or("metadata");
      format!("{} ({ev})", site_name(*site))
    })
    .collect();
  let missing: Vec<&str> = [
    CandidateSite::Bandcamp,
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
  ]
  .into_iter()
  .filter(|site| entry.candidates.get(*site).is_none())
  .map(site_name)
  .collect();
  if !parts.is_empty() {
    parts.sort();
    let linked = parts.join(", ");
    if missing.is_empty() {
      format!("{}: linked {linked}", entry.title)
    } else {
      format!(
        "{}: linked {linked}; missing {} (press f to match)",
        entry.title,
        missing.join(", ")
      )
    }
  } else if let Some(reason) = failure {
    format!("{}: cross-link lookup failed ({reason})", entry.title)
  } else if !missing.is_empty() {
    format!(
      "{}: no match on {} (press f to match)",
      entry.title,
      missing.join(", ")
    )
  } else {
    format!("{}: all copies linked", entry.title)
  }
}

/// Play direct Bandcamp or SoundCloud URIs (a start that names them, not a
/// cross-playlist entry) through the native queue, from `offset`.
pub(crate) async fn play_direct_site(app: &Arc<Mutex<App>>, uris: &[String], offset: usize) {
  let mut guard = app.lock().await;
  guard.clear_native_queue();
  guard.set_cross_playlist(None);
  for uri in uris {
    // The play queue and the search rows know the title, artist and length; the page URI
    // only gives a title guess.
    let known = guard.known_track_metadata(uri);
    let track = match known {
      Some((title, artist, duration_ms)) => queue_track(uri, &title, &artist, duration_ms),
      None => queue_track(uri, &title_from_page_uri(uri), "", None),
    };
    guard.add_track_to_native_queue(track);
  }
  if let Some(uri) = uris.get(offset) {
    guard.play_queue_item(uri, offset);
  }
}

/// The next copy for a Bandcamp track that cannot be streamed. The failed copy
/// is marked `streamable: false` in the file, the entry's remaining copies are
/// searched for when none is left, and the track is returned with the next
/// copy's URI. `None` when the URI is not in the file or no other copy exists.
pub(crate) async fn bandcamp_fallback(
  app: &Arc<Mutex<App>>,
  failed_uri: &str,
  track: &TrackInfo,
) -> Option<TrackInfo> {
  let failed = failed_uri.to_string();
  let marked = tokio::task::spawn_blocking(move || -> Result<Option<(String, CrossEntry)>> {
    let path = cross_path()?;
    store::update(&path, |file: &mut CrossFile| {
      Ok(mark_copy_not_streamable(file, &failed))
    })
  })
  .await
  .ok()?
  .ok()??;
  let (playlist, mut entry) = marked;
  let found = complete_entry(app, &mut entry).await;
  let next = resolver::play_order(&entry).first()?.uri.to_string();
  if !found.is_empty() {
    write_back(
      playlist,
      vec![(entry.artist.clone(), entry.title.clone(), found)],
    )
    .await;
  }
  Some(TrackInfo {
    uri: Some(next),
    ..track.clone()
  })
}

/// The copy to try once when a YouTube or SoundCloud stream fails for a reason that may pass
/// (see `is_transient_stream_failure` in the queue dispatch). Copies are tried in the resolver's
/// order, Bandcamp, SoundCloud, YouTube, skipping the failed site. Nothing is marked: the copy
/// is tried again on the next play. `None` when the URI is not in the file or no other copy
/// exists.
pub(crate) async fn stream_fallback_copy(failed_uri: &str, track: &TrackInfo) -> Option<TrackInfo> {
  let failed = failed_uri.to_string();
  let entry = tokio::task::spawn_blocking(move || -> Result<Option<CrossEntry>> {
    let file = store::load(&cross_path()?)?;
    Ok(
      file
        .playlists
        .iter()
        .flat_map(|list| list.entries.iter())
        .find(|entry| {
          [
            CandidateSite::Bandcamp,
            CandidateSite::SoundCloud,
            CandidateSite::YouTube,
          ]
          .into_iter()
          .any(|site| entry.candidates.get(site).is_some_and(|c| c.uri == failed))
        })
        .cloned(),
    )
  })
  .await
  .ok()?
  .ok()??;
  let failed_site = candidate_site_for_uri(failed_uri)?;
  let (_, next_uri) = fallback_copy(&entry, failed_site)?;
  Some(TrackInfo {
    uri: Some(next_uri),
    ..track.clone()
  })
}

/// The copy to try after `failed_site` failed for an entry: the first copy in the resolver's
/// order (Bandcamp, SoundCloud, YouTube) that is not on that site. `None` when no other copy
/// exists.
pub(crate) fn fallback_copy(
  entry: &CrossEntry,
  failed_site: CandidateSite,
) -> Option<(CandidateSite, String)> {
  resolver::play_order(entry)
    .into_iter()
    .find(|planned| planned.site != failed_site)
    .map(|planned| (planned.site, planned.uri.to_string()))
}

/// The search text the copy lookup sends for a track: the artist and the title, with the spaces
/// trimmed and collapsed. An empty artist leaves the title alone.
pub(crate) fn lookup_query(artist: &str, title: &str) -> String {
  format!("{artist} {title}")
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
}

/// Marks the Bandcamp copy with URI `failed` as not streamable. Returns the
/// playlist name and the entry, as it now stands, or `None` when no entry has
/// that copy.
fn mark_copy_not_streamable(file: &mut CrossFile, failed: &str) -> Option<(String, CrossEntry)> {
  for list in file.playlists.iter_mut() {
    let Some(entry) = list.entries.iter_mut().find(|entry| {
      entry
        .candidates
        .bandcamp
        .as_ref()
        .is_some_and(|c| c.uri == failed)
    }) else {
      continue;
    };
    if let Some(copy) = entry.candidates.bandcamp.as_mut() {
      copy.streamable = Some(false);
    }
    return Some((list.name.clone(), entry.clone()));
  }
  None
}

async fn set_status(app: &Arc<Mutex<App>>, message: String) {
  app.lock().await.set_status_message(message, 6);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::Candidates;
  use crate::infra::youtube::music::MusicTrack;

  fn copy(uri: &str) -> Candidate {
    Candidate {
      uri: uri.into(),
      verified: false,
      streamable: None,
      evidence: None,
    }
  }

  #[test]
  fn a_failed_stream_falls_back_to_the_next_copy_in_bandcamp_soundcloud_youtube_order() {
    let mut all = entry();
    all
      .candidates
      .set(CandidateSite::YouTube, copy("youtube:yt"));
    all
      .candidates
      .set(CandidateSite::SoundCloud, copy("soundcloud:sc"));
    all
      .candidates
      .set(CandidateSite::Bandcamp, copy("bandcamp:bc"));
    assert_eq!(
      fallback_copy(&all, CandidateSite::YouTube),
      Some((CandidateSite::Bandcamp, "bandcamp:bc".to_string()))
    );
    assert_eq!(
      fallback_copy(&all, CandidateSite::SoundCloud),
      Some((CandidateSite::Bandcamp, "bandcamp:bc".to_string()))
    );
    assert_eq!(
      fallback_copy(&all, CandidateSite::Bandcamp),
      Some((CandidateSite::SoundCloud, "soundcloud:sc".to_string()))
    );
  }

  #[test]
  fn a_failed_stream_with_no_other_copy_has_no_fallback() {
    let mut only = entry();
    only
      .candidates
      .set(CandidateSite::YouTube, copy("youtube:yt"));
    assert_eq!(fallback_copy(&only, CandidateSite::YouTube), None);
    let mut youtube_and_sc = entry();
    youtube_and_sc
      .candidates
      .set(CandidateSite::YouTube, copy("youtube:yt"));
    youtube_and_sc
      .candidates
      .set(CandidateSite::SoundCloud, copy("soundcloud:sc"));
    assert_eq!(
      fallback_copy(&youtube_and_sc, CandidateSite::YouTube),
      Some((CandidateSite::SoundCloud, "soundcloud:sc".to_string()))
    );
  }

  #[test]
  fn the_bridge_lookup_is_the_artist_and_title_with_spaces_collapsed() {
    assert_eq!(
      lookup_query("Nina  Simone", " Feeling  Good "),
      "Nina Simone Feeling Good"
    );
    assert_eq!(lookup_query("", "Blue"), "Blue");
  }

  fn entry() -> CrossEntry {
    CrossEntry {
      artist: "Daft Punk".into(),
      title: "Get Lucky".into(),
      duration_ms: Some(249_000),
      added: "2026-12-13T12:00:00Z".into(),
      candidates: Candidates::default(),
      local_path: None,
    }
  }

  fn music(id: &str, artist: &str, title: &str, duration_ms: u64) -> MusicTrack {
    MusicTrack {
      video_id: id.into(),
      title: title.into(),
      artists: vec![artist.into()],
      album: None,
      duration_ms: Some(duration_ms),
      cover_url: None,
    }
  }

  #[test]
  fn a_youtube_hit_is_kept_only_when_it_is_a_confident_match() {
    let hits = [
      music("wrong1", "Someone Else", "Get Lucky", 249_000),
      music("wrong2", "Daft Punk", "Get Lucky", 300_000),
      music("good01", "Daft Punk", "Get Lucky (Official Video)", 251_000),
    ];
    assert_eq!(
      youtube_match(&entry(), &hits).as_deref(),
      Some("youtube:good01")
    );
    assert_eq!(youtube_match(&entry(), &hits[..2]), None);
  }

  #[test]
  fn a_hit_without_a_duration_is_never_confident() {
    let hits = [music("abc", "Daft Punk", "Get Lucky", 0)];
    assert_eq!(youtube_match(&entry(), &hits), None);
  }

  #[test]
  fn a_soundcloud_hit_maps_to_its_site_uri_and_other_sites_are_ignored() {
    let hit = SiteHit {
      site: Site::SoundCloud,
      page_url: "https://soundcloud.com/daft/get-lucky".into(),
      title: "Get Lucky".into(),
      artist: "Daft Punk".into(),
      album: String::new(),
      duration_ms: 250_000,
      id: None,
      image_url: None,
    };
    let other = SiteHit {
      site: Site::Bandcamp,
      page_url: "https://daftpunk.bandcamp.com/track/get-lucky".into(),
      ..hit.clone()
    };
    let uri = soundcloud_match(&entry(), &[other.clone(), hit.clone()]).unwrap();
    assert!(uri.starts_with("soundcloud:"), "{uri}");
    assert_eq!(soundcloud_match(&entry(), &[other]), None);
  }

  #[test]
  fn a_direct_page_uri_names_the_track_from_its_slug() {
    let uri = Site::Bandcamp
      .page_uri("https://artist.bandcamp.com/track/song-name")
      .unwrap();
    assert_eq!(title_from_page_uri(&uri), "song name");
  }

  #[test]
  fn marking_a_failed_copy_keeps_the_entrys_other_copies() {
    let mut file = CrossFile::default();
    let mut tracked = entry();
    tracked.candidates.bandcamp = Some(Candidate {
      uri: "bandcamp:bc".into(),
      verified: true,
      streamable: None,
      evidence: None,
    });
    tracked.candidates.youtube = Some(unverified("youtube:yt".into()));
    file.playlist_or_create("Inbox").entries.push(tracked);
    let (playlist, marked) = mark_copy_not_streamable(&mut file, "bandcamp:bc").unwrap();
    assert_eq!(playlist, "Inbox");
    assert_eq!(marked.candidates.bandcamp.unwrap().streamable, Some(false));
    assert_eq!(
      file.playlist("Inbox").unwrap().entries[0]
        .candidates
        .youtube
        .as_ref()
        .unwrap()
        .uri,
      "youtube:yt"
    );
    assert!(mark_copy_not_streamable(&mut file, "bandcamp:other").is_none());
  }

  #[test]
  fn a_looked_up_copy_is_stored_unverified_and_streamable_unknown() {
    let copy = unverified("youtube:abc".into());
    assert!(!copy.verified);
    assert_eq!(copy.streamable, None);
  }
}
