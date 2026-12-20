//! A single [`SiteClient`] trait over YouTube Music, SoundCloud and Bandcamp.
//!
//! Search, track metadata, stream URL resolution and page link handling go
//! through this interface so the matcher, rematch and cross-feed share one
//! code path without matching on site variants at every call site.

use std::future::Future;

use anyhow::{bail, Result};

use super::music::MusicTrack;
use super::site::Site;
use super::site_search::SiteHit;
use super::{uri_for_video_id, YouTubeSource};
use crate::core::cross_playlists::{is_confident_match, CandidateSite};

/// A track candidate returned by [`SiteClient::search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteCandidate {
  pub site: CandidateSite,
  pub uri: String,
  /// Video id on YouTube, canonical HTTPS track page URL on SoundCloud and Bandcamp.
  pub target: String,
  pub page_url: String,
  pub title: String,
  pub artist: String,
  pub duration_ms: Option<u64>,
  pub id: Option<String>,
  /// Whether the candidate is a YouTube Music Art Track rather than an arbitrary upload.
  pub art_track: bool,
}

impl SiteCandidate {
  pub fn from_music_track(track: &MusicTrack) -> Self {
    let artist = track
      .artists
      .first()
      .map(String::as_str)
      .unwrap_or_default()
      .to_string();
    let page_url = format!("https://www.youtube.com/watch?v={}", track.video_id);
    Self {
      site: CandidateSite::YouTube,
      uri: uri_for_video_id(&track.video_id),
      target: track.video_id.clone(),
      page_url,
      title: track.title.clone(),
      artist,
      duration_ms: track.duration_ms,
      id: Some(track.video_id.clone()),
      art_track: true,
    }
  }

  pub fn from_site_hit(site: CandidateSite, hit: &SiteHit) -> Option<Self> {
    let kind = to_site_kind(site);
    let uri = kind.page_uri(&hit.page_url).ok()?;
    Some(Self {
      site,
      uri,
      target: hit.page_url.clone(),
      page_url: hit.page_url.clone(),
      title: hit.title.clone(),
      artist: hit.artist.clone(),
      duration_ms: (hit.duration_ms > 0).then_some(hit.duration_ms),
      id: hit.id.clone(),
      art_track: false,
    })
  }

  pub fn is_confident_match_for(
    &self,
    artist: &str,
    title: &str,
    duration_ms: Option<u64>,
  ) -> bool {
    is_confident_match(
      artist,
      title,
      duration_ms,
      &self.artist,
      &self.title,
      self.duration_ms,
    )
  }
}

/// Returns the first candidate in `hits` that confidently matches the given track metadata.
pub fn first_confident_match<'a>(
  artist: &str,
  title: &str,
  duration_ms: Option<u64>,
  hits: &'a [SiteCandidate],
) -> Option<&'a SiteCandidate> {
  hits
    .iter()
    .find(|hit| hit.is_confident_match_for(artist, title, duration_ms))
}

/// Metadata resolved for one track on a site, ready for cross-link matching.
#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteTrackMeta {
  pub title: String,
  pub artist: String,
  pub duration_ms: Option<u64>,
  pub id: Option<String>,
  pub isrc: Option<String>,
  pub external_links: Vec<String>,
  pub art_track: bool,
}

/// Unified interface over YouTube Music, SoundCloud and Bandcamp.
#[allow(dead_code)]
pub trait SiteClient: Send + Sync {
  fn id(&self) -> CandidateSite;
  fn page_url(&self, target: &str) -> Result<String>;
  fn page_uri(&self, target: &str) -> Result<String>;
  fn target_from_uri(&self, uri: &str) -> Result<String>;
  fn search(
    &self,
    query: &str,
    limit: usize,
  ) -> impl Future<Output = Result<Vec<SiteCandidate>>> + Send;
  fn track_metadata(&self, target: &str) -> impl Future<Output = Result<SiteTrackMeta>> + Send;
  fn stream_url(&self, target: &str) -> impl Future<Output = Result<String>> + Send;
}

pub fn to_site_kind(site: CandidateSite) -> Site {
  match site {
    CandidateSite::YouTube => Site::YouTube,
    CandidateSite::SoundCloud => Site::SoundCloud,
    CandidateSite::Bandcamp => Site::Bandcamp,
  }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn from_site_kind(kind: Site) -> CandidateSite {
  match kind {
    Site::YouTube => CandidateSite::YouTube,
    Site::SoundCloud => CandidateSite::SoundCloud,
    Site::Bandcamp => CandidateSite::Bandcamp,
  }
}

/// Concrete handle dispatching [`SiteClient`] over the three sites without boxing.
#[derive(Clone, Copy)]
pub struct SiteHandle<'a> {
  source: &'a YouTubeSource,
  site: CandidateSite,
}

impl<'a> SiteHandle<'a> {
  pub fn new(source: &'a YouTubeSource, site: CandidateSite) -> Self {
    Self { source, site }
  }

  #[allow(dead_code)]
  pub fn from_uri(source: &'a YouTubeSource, uri: &str) -> Result<(Self, String)> {
    let (kind, target) = Site::target_from_uri(uri)?;
    Ok((Self::new(source, from_site_kind(kind)), target))
  }
}

impl SiteClient for SiteHandle<'_> {
  fn id(&self) -> CandidateSite {
    self.site
  }

  fn page_url(&self, target: &str) -> Result<String> {
    to_site_kind(self.site).watch_url(target)
  }

  fn page_uri(&self, target: &str) -> Result<String> {
    match self.site {
      CandidateSite::YouTube => {
        if !super::is_valid_video_id(target) {
          bail!("Invalid YouTube video id: {target:?}");
        }
        Ok(uri_for_video_id(target))
      }
      CandidateSite::SoundCloud | CandidateSite::Bandcamp => {
        to_site_kind(self.site).page_uri(target)
      }
    }
  }

  fn target_from_uri(&self, uri: &str) -> Result<String> {
    let (kind, target) = Site::target_from_uri(uri)?;
    if from_site_kind(kind) != self.site {
      bail!("URI {uri:?} does not belong to {:?}", self.site);
    }
    Ok(target)
  }

  async fn search(&self, query: &str, limit: usize) -> Result<Vec<SiteCandidate>> {
    let mut candidates = match self.site {
      CandidateSite::YouTube => self
        .source
        .music
        .search_songs(query)
        .await?
        .iter()
        .map(SiteCandidate::from_music_track)
        .collect::<Vec<_>>(),
      CandidateSite::SoundCloud => self
        .source
        .search_soundcloud(query)
        .await?
        .iter()
        .filter(|hit| hit.site == Site::SoundCloud)
        .filter_map(|hit| SiteCandidate::from_site_hit(CandidateSite::SoundCloud, hit))
        .collect::<Vec<_>>(),
      CandidateSite::Bandcamp => self
        .source
        .search_bandcamp(query)
        .await?
        .iter()
        .filter(|hit| hit.site == Site::Bandcamp)
        .filter_map(|hit| SiteCandidate::from_site_hit(CandidateSite::Bandcamp, hit))
        .collect::<Vec<_>>(),
    };
    if limit > 0 {
      candidates.truncate(limit);
    }
    Ok(candidates)
  }

  async fn track_metadata(&self, target: &str) -> Result<SiteTrackMeta> {
    let meta = self
      .source
      .track_metadata(to_site_kind(self.site), target)
      .await?;
    Ok(SiteTrackMeta {
      title: meta.title,
      artist: meta.artist,
      duration_ms: meta.duration_ms.filter(|&ms| ms > 0),
      id: meta.id,
      isrc: None,
      external_links: Vec::new(),
      art_track: false,
    })
  }

  async fn stream_url(&self, target: &str) -> Result<String> {
    self
      .source
      .stream_url(to_site_kind(self.site), target)
      .await
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn candidate(site: CandidateSite, artist: &str, title: &str, duration_ms: u64) -> SiteCandidate {
    SiteCandidate {
      site,
      uri: format!("test:{title}"),
      target: title.to_string(),
      page_url: format!("https://example.com/{title}"),
      title: title.to_string(),
      artist: artist.to_string(),
      duration_ms: Some(duration_ms),
      id: Some("1".to_string()),
      art_track: site == CandidateSite::YouTube,
    }
  }

  #[test]
  fn first_confident_match_picks_the_same_recording_regardless_of_site() {
    let hits = vec![
      candidate(CandidateSite::YouTube, "Other", "Song", 180_000),
      candidate(CandidateSite::SoundCloud, "Artist", "Song", 181_000),
      candidate(CandidateSite::Bandcamp, "Artist", "Song", 180_500),
    ];
    let matched = first_confident_match("Artist", "Song", Some(180_000), &hits).unwrap();
    assert_eq!(matched.site, CandidateSite::SoundCloud);
  }

  #[test]
  fn first_confident_match_rejects_mismatched_duration() {
    let hits = vec![candidate(CandidateSite::YouTube, "Artist", "Song", 210_000)];
    assert!(first_confident_match("Artist", "Song", Some(180_000), &hits).is_none());
  }

  #[test]
  fn site_kind_conversions_round_trip_every_site() {
    for site in [
      CandidateSite::YouTube,
      CandidateSite::SoundCloud,
      CandidateSite::Bandcamp,
    ] {
      assert_eq!(from_site_kind(to_site_kind(site)), site);
    }
  }
}
