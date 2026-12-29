//! The background lookup of the copies an entry lacks.
//!
//! Every candidate passes the same checks, whether it came from a page link, MusicBrainz or a
//! search: its names, its length, then its audio against the copy the entry already has. Nothing
//! is linked when the audio cannot be compared.
//!
//! The lookup is slow on purpose, to stay light on the platforms: one lookup runs at a time, each
//! site gets one search and at most [`CHECKS_PER_SITE`] closer looks, requests to one site are
//! spaced by [`SitePacer`], and a site that refuses a request is left alone for a while.

use std::future::Future;
use std::num::NonZeroU32;
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};

use super::matcher_live::{
  same_audio, uri_for_external_link, AudioSlice, MusicBrainzResult, SourceProofs,
};
use super::site::Site;
use super::site_client::{to_site_kind, SiteCandidate, SiteTrackMeta};
use crate::core::app::CrossLookupStage;
use crate::core::cross_playlists::matcher::{
  length_gate, names_compatible, LengthGate, MatchEvidence,
};
use crate::core::cross_playlists::{Candidate, CandidateSite, CrossEntry};

/// How many candidates of one site get their metadata or audio read.
const CHECKS_PER_SITE: usize = 2;

/// The time between two lookup requests to the same site.
const REQUEST_GAP: Duration = Duration::from_secs(2);

/// How long a site that refused a request is left alone.
const REFUSED_PAUSE: Duration = Duration::from_secs(15 * 60);

const SITES: [CandidateSite; 3] = [
  CandidateSite::Bandcamp,
  CandidateSite::YouTube,
  CandidateSite::SoundCloud,
];

fn site_index(site: CandidateSite) -> usize {
  match site {
    CandidateSite::Bandcamp => 0,
    CandidateSite::YouTube => 1,
    CandidateSite::SoundCloud => 2,
  }
}

/// Whether an error says the site refuses requests: HTTP 429 or 403.
fn is_refusal(error: &anyhow::Error) -> bool {
  let text = format!("{error:#}").to_ascii_lowercase();
  ["429", "too many requests", "403", "forbidden"]
    .iter()
    .any(|needle| text.contains(needle))
}

/// Spaces the lookup requests to each site, and leaves a site that refused one alone. Playback
/// does not go through it.
pub struct SitePacer {
  limiters: [DefaultDirectRateLimiter; 3],
  paused_until: StdMutex<[Option<Instant>; 3]>,
}

impl SitePacer {
  pub fn new(gap: Duration) -> Self {
    let limiter = || {
      let quota = Quota::with_period(gap)
        .unwrap_or_else(|| Quota::per_second(NonZeroU32::MIN))
        .allow_burst(NonZeroU32::MIN);
      RateLimiter::direct(quota)
    };
    SitePacer {
      limiters: [limiter(), limiter(), limiter()],
      paused_until: StdMutex::new([None; 3]),
    }
  }

  /// The pacer all lookups of this process share.
  pub fn shared() -> &'static SitePacer {
    static SHARED: OnceLock<SitePacer> = OnceLock::new();
    SHARED.get_or_init(|| SitePacer::new(REQUEST_GAP))
  }

  pub fn is_paused(&self, site: CandidateSite) -> bool {
    self
      .paused_until
      .lock()
      .map(|paused| paused[site_index(site)].is_some_and(|until| Instant::now() < until))
      .unwrap_or(false)
  }

  /// Runs one request to `site` in its turn. `None` while the site is left alone.
  async fn request<T>(
    &self,
    site: CandidateSite,
    call: impl Future<Output = Result<T>>,
  ) -> Option<Result<T>> {
    if self.is_paused(site) {
      return None;
    }
    self.limiters[site_index(site)].until_ready().await;
    let result = call.await;
    if result.as_ref().is_err_and(is_refusal) {
      if let Ok(mut paused) = self.paused_until.lock() {
        paused[site_index(site)] = Some(Instant::now() + REFUSED_PAUSE);
      }
    }
    Some(result)
  }
}

/// What a lookup reads from outside. The live one is in `cross.rs`; tests use a stand-in.
pub trait LookupSites: Sync {
  fn search(
    &self,
    site: CandidateSite,
    query: &str,
  ) -> impl Future<Output = Result<Vec<SiteCandidate>>> + Send;
  fn metadata(
    &self,
    site: CandidateSite,
    target: &str,
  ) -> impl Future<Output = Result<SiteTrackMeta>> + Send;
  /// The two compared passages of a copy, placed by the reference's length and widened by
  /// `margin_secs` on both sides.
  fn audio(
    &self,
    site: CandidateSite,
    target: &str,
    ref_duration_ms: u64,
    margin_secs: f64,
  ) -> impl Future<Output = Result<Vec<AudioSlice>>> + Send;
  fn page_proofs(&self, page_url: &str) -> impl Future<Output = Result<SourceProofs>> + Send;
  fn musicbrainz(
    &self,
    page_url: Option<&str>,
    isrc: Option<&str>,
  ) -> impl Future<Output = MusicBrainzResult> + Send;
  fn report(&self, step: u8, total: u8, stage: CrossLookupStage)
    -> impl Future<Output = ()> + Send;
}

/// What a lookup ended with.
#[derive(Debug, Default)]
pub struct LookupOutcome {
  pub found: Vec<(CandidateSite, Candidate)>,
  /// Why nothing could be looked up, when every search failed or there was no audio to compare.
  pub failure: Option<String>,
  pub recording_mbid: Option<String>,
  /// Sites that were skipped because they refuse requests for now.
  pub paused: Vec<CandidateSite>,
}

/// The copy the others are compared with: one the user picked when there is one, else the first
/// that can be streamed.
fn reference_copy(entry: &CrossEntry) -> Option<(CandidateSite, String)> {
  let copies = || {
    SITES
      .into_iter()
      .filter_map(|site| entry.candidates.get(site).map(|c| (site, c)))
      .filter(|(_, c)| c.streamable != Some(false) && !c.uri.is_empty())
  };
  let picked = |c: &Candidate| c.verified && matches!(c.evidence, None | Some(MatchEvidence::User));
  let (site, copy) = copies()
    .find(|(_, c)| picked(c))
    .or_else(|| copies().next())?;
  let (_, target) = Site::target_from_uri(&copy.uri).ok()?;
  Some((site, target))
}

/// A candidate on its way through the checks.
struct Lead {
  uri: String,
  target: String,
  /// The names and length, when the search already gave them.
  known: Option<SiteCandidate>,
  evidence: MatchEvidence,
}

/// The first page link and MusicBrainz link for `site`, MusicBrainz first.
fn linked_lead(
  site: CandidateSite,
  mb_links: &[String],
  page_links: &[String],
  rejected: &[String],
) -> Option<Lead> {
  let first = |links: &[String], evidence: MatchEvidence| {
    links
      .iter()
      .filter_map(|link| uri_for_external_link(link))
      .find(|(found, uri)| *found == site && !rejected.contains(uri))
      .and_then(|(_, uri)| {
        let (_, target) = Site::target_from_uri(&uri).ok()?;
        Some(Lead {
          uri,
          target,
          known: None,
          evidence,
        })
      })
  };
  first(mb_links, MatchEvidence::MusicBrainz).or_else(|| first(page_links, MatchEvidence::Link))
}

/// Looks up the copies `entry` lacks. The entry itself is not changed.
pub async fn run_lookup<S: LookupSites>(
  sites: &S,
  pacer: &SitePacer,
  entry: &CrossEntry,
) -> LookupOutcome {
  let mut outcome = LookupOutcome::default();
  let missing: Vec<CandidateSite> = SITES
    .into_iter()
    .filter(|site| entry.candidates.get(*site).is_none())
    .collect();
  if missing.is_empty() {
    return outcome;
  }
  let Some((ref_site, ref_target)) = reference_copy(entry) else {
    outcome.failure = Some("no playable copy to compare the audio with".into());
    return outcome;
  };
  let total = 2 + missing.len() as u8;

  // The reference's page: its links to other platforms and its ISRC.
  sites
    .report(1, total, CrossLookupStage::ReadingMetadata)
    .await;
  let page_url = to_site_kind(ref_site).watch_url(&ref_target).ok();
  let proofs = match page_url.as_deref() {
    Some(url) => pacer
      .request(ref_site, sites.page_proofs(url))
      .await
      .and_then(Result::ok)
      .unwrap_or_default(),
    None => SourceProofs::default(),
  };
  let mut ref_duration_ms = entry.duration_ms.filter(|ms| *ms > 0);
  if ref_duration_ms.is_none() {
    ref_duration_ms = pacer
      .request(ref_site, sites.metadata(ref_site, &ref_target))
      .await
      .and_then(Result::ok)
      .and_then(|meta| meta.duration_ms);
  }
  let Some(ref_ms) = ref_duration_ms else {
    outcome.failure = Some("the track's length is not known".into());
    return outcome;
  };

  sites
    .report(2, total, CrossLookupStage::CheckingMusicBrainz)
    .await;
  let mb = sites
    .musicbrainz(page_url.as_deref(), proofs.isrc.as_deref())
    .await;
  outcome.recording_mbid = mb.recording_mbid;

  let query = super::cross::lookup_query(&entry.artist, &entry.title);
  let rejected = &entry.candidates.rejected;
  let mut ref_audio: Option<Vec<AudioSlice>> = None;
  let mut searches = 0usize;
  let mut failures: Vec<String> = Vec::new();

  'sites: for (index, &site) in missing.iter().enumerate() {
    let step = 3 + index as u8;
    if pacer.is_paused(site) {
      outcome.paused.push(site);
      continue;
    }
    let mut checks = 0usize;
    let mut leads: Vec<Lead> =
      linked_lead(site, &mb.external_links, &proofs.external_links, rejected)
        .into_iter()
        .collect();
    let mut searched = false;
    while checks < CHECKS_PER_SITE {
      if leads.is_empty() {
        if searched {
          break;
        }
        searched = true;
        searches += 1;
        sites
          .report(step, total, CrossLookupStage::SearchingSite(site))
          .await;
        match pacer.request(site, sites.search(site, &query)).await {
          Some(Ok(hits)) => leads = search_leads(entry, ref_ms, hits),
          Some(Err(error)) => failures.push(format!("{error:#}")),
          None => {}
        }
        continue;
      }
      let lead = leads.remove(0);
      checks += 1;
      let Some(candidate) = checked_candidate(sites, pacer, site, entry, ref_ms, &lead).await
      else {
        continue;
      };

      sites
        .report(step, total, CrossLookupStage::Fingerprinting(site))
        .await;
      if ref_audio.is_none() {
        let read = pacer
          .request(ref_site, sites.audio(ref_site, &ref_target, ref_ms, 0.0))
          .await;
        match read {
          Some(Ok(slices)) => ref_audio = Some(slices),
          Some(Err(error)) => {
            log::info!("cross-link: reference audio not readable: {error:#}");
            outcome.failure = Some("the track's audio could not be read".into());
            break 'sites;
          }
          None => {
            outcome.failure = Some("the track's audio could not be read".into());
            break 'sites;
          }
        }
      }
      let margin = margin_secs(&candidate);
      let read = pacer
        .request(site, sites.audio(site, &lead.target, ref_ms, margin))
        .await;
      let same = match (&ref_audio, read) {
        (Some(reference), Some(Ok(slices))) => {
          let same = same_audio(reference, &slices, margin);
          log::info!(
            "cross-link: {} / {} on {site:?}: {same:?}",
            entry.title,
            candidate.title
          );
          same.accepted
        }
        (_, Some(Err(error))) => {
          log::info!("cross-link: candidate audio not readable: {error:#}");
          false
        }
        _ => false,
      };
      if same {
        outcome.found.push((
          site,
          Candidate {
            uri: lead.uri,
            verified: true,
            streamable: None,
            evidence: Some(lead.evidence),
          },
        ));
        break;
      }
    }
    if pacer.is_paused(site) && !outcome.found.iter().any(|(s, _)| *s == site) {
      outcome.paused.push(site);
    }
  }
  if outcome.failure.is_none() && searches > 0 && failures.len() == searches {
    outcome.failure = failures.into_iter().next();
  }
  outcome
}

/// Whether the candidate is a YouTube upload that may carry an intro or outro.
fn is_regular_video(candidate: &SiteCandidate) -> bool {
  candidate.site == CandidateSite::YouTube && !candidate.art_track
}

fn margin_secs(candidate: &SiteCandidate) -> f64 {
  if is_regular_video(candidate) {
    45.0
  } else {
    5.0
  }
}

/// The search hits worth a closer look, by the names and the length the search gave.
fn search_leads(entry: &CrossEntry, ref_ms: u64, hits: Vec<SiteCandidate>) -> Vec<Lead> {
  let mut hits: Vec<SiteCandidate> = hits
    .into_iter()
    .filter(|hit| !entry.candidates.rejected.contains(&hit.uri))
    .filter(|hit| names_compatible(&entry.artist, &entry.title, &hit.artist, &hit.title))
    .filter(|hit| {
      length_gate(Some(ref_ms), hit.duration_ms, is_regular_video(hit)) != LengthGate::Outside
    })
    .collect();
  hits.sort_by_key(|hit| !hit.art_track);
  hits
    .into_iter()
    .map(|hit| Lead {
      uri: hit.uri.clone(),
      target: hit.target.clone(),
      known: Some(hit),
      evidence: MatchEvidence::Fingerprint,
    })
    .collect()
}

/// The lead with its names and length known and passed. Metadata is read only when the search
/// did not give the length, or when the lead is a bare link.
async fn checked_candidate<S: LookupSites>(
  sites: &S,
  pacer: &SitePacer,
  site: CandidateSite,
  entry: &CrossEntry,
  ref_ms: u64,
  lead: &Lead,
) -> Option<SiteCandidate> {
  let candidate = match lead.known.clone() {
    Some(known) if known.duration_ms.is_some() => known,
    known => {
      let meta = pacer
        .request(site, sites.metadata(site, &lead.target))
        .await?
        .ok()?;
      SiteCandidate {
        site,
        uri: lead.uri.clone(),
        target: lead.target.clone(),
        page_url: String::new(),
        title: meta.title,
        artist: meta.artist,
        duration_ms: meta.duration_ms,
        id: meta.id,
        art_track: known.is_some_and(|hit| hit.art_track),
      }
    }
  };
  let names = names_compatible(
    &entry.artist,
    &entry.title,
    &candidate.artist,
    &candidate.title,
  );
  let length = length_gate(
    Some(ref_ms),
    candidate.duration_ms,
    is_regular_video(&candidate),
  );
  (names && length == LengthGate::Within).then_some(candidate)
}

#[cfg(test)]
mod tests {
  use super::*;
  use anyhow::anyhow;

  /// Stand-in sites: canned search hits, and audio told apart by its seed.
  #[derive(Default)]
  struct Fake {
    hits: Vec<SiteCandidate>,
    links: Vec<String>,
    /// Targets whose audio is the reference's; any other target sounds different.
    same_audio: Vec<&'static str>,
    refuse_search: bool,
    calls: StdMutex<Vec<String>>,
  }

  impl Fake {
    fn note(&self, call: String) {
      self.calls.lock().unwrap().push(call);
    }
    fn count(&self, prefix: &str) -> usize {
      let calls = self.calls.lock().unwrap();
      calls.iter().filter(|c| c.starts_with(prefix)).count()
    }
  }

  fn slices(seed: u32) -> Vec<AudioSlice> {
    [30.0, 90.0]
      .into_iter()
      .enumerate()
      .map(|(n, start_secs)| AudioSlice {
        items: (0..150u32)
          .map(|i| {
            let mixed = (i + 1000 * n as u32 + seed).wrapping_mul(0x9E37_79B9);
            (mixed ^ (mixed >> 15)).wrapping_mul(0x85EB_CA6B)
          })
          .collect(),
        start_secs,
        item_secs: 0.12,
      })
      .collect()
  }

  impl LookupSites for Fake {
    async fn search(&self, site: CandidateSite, _query: &str) -> Result<Vec<SiteCandidate>> {
      self.note(format!("search {site:?}"));
      if self.refuse_search {
        return Err(anyhow!("HTTP Error 429: Too Many Requests"));
      }
      let hits = self.hits.iter().filter(|hit| hit.site == site);
      Ok(hits.cloned().collect())
    }
    async fn metadata(&self, site: CandidateSite, target: &str) -> Result<SiteTrackMeta> {
      self.note(format!("metadata {site:?} {target}"));
      Ok(SiteTrackMeta {
        title: "Gun".into(),
        artist: "Gil Scott-Heron".into(),
        duration_ms: Some(259_000),
        ..Default::default()
      })
    }
    async fn audio(
      &self,
      site: CandidateSite,
      target: &str,
      _ref_duration_ms: u64,
      _margin_secs: f64,
    ) -> Result<Vec<AudioSlice>> {
      self.note(format!("audio {site:?} {target}"));
      let same = target == "abcdefghijk" || self.same_audio.contains(&target);
      Ok(slices(if same { 0 } else { 77_777 }))
    }
    async fn page_proofs(&self, _page_url: &str) -> Result<SourceProofs> {
      Ok(SourceProofs {
        isrc: None,
        external_links: self.links.clone(),
      })
    }
    async fn musicbrainz(&self, _: Option<&str>, _: Option<&str>) -> MusicBrainzResult {
      MusicBrainzResult::default()
    }
    async fn report(&self, _: u8, _: u8, _: CrossLookupStage) {}
  }

  fn entry() -> CrossEntry {
    let mut entry = CrossEntry {
      artist: "Gil Scott-Heron".into(),
      title: "Gun".into(),
      duration_ms: Some(259_000),
      added: String::new(),
      candidates: Default::default(),
      local_path: None,
    };
    entry.candidates.set(
      CandidateSite::YouTube,
      Candidate {
        uri: "youtube:abcdefghijk".into(),
        verified: true,
        streamable: None,
        evidence: None,
      },
    );
    entry
  }

  fn hit(page: &'static str, title: &str, duration_ms: Option<u64>) -> SiteCandidate {
    SiteCandidate {
      site: CandidateSite::SoundCloud,
      uri: Site::SoundCloud.page_uri(page).unwrap(),
      target: page.into(),
      page_url: page.into(),
      title: title.into(),
      artist: "Gil Scott-Heron".into(),
      duration_ms,
      id: None,
      art_track: false,
    }
  }

  fn pacer() -> SitePacer {
    SitePacer::new(Duration::from_millis(1))
  }

  const RIGHT: &str = "https://soundcloud.com/gil/gun";

  #[tokio::test]
  async fn a_hit_with_the_same_audio_is_linked_and_a_different_song_is_not_even_fetched() {
    let fake = Fake {
      hits: vec![
        hit("https://soundcloud.com/x/dust", "Angel Dust", Some(259_000)),
        hit(RIGHT, "Gun", Some(259_500)),
      ],
      same_audio: vec![RIGHT],
      ..Default::default()
    };
    let outcome = run_lookup(&fake, &pacer(), &entry()).await;
    assert_eq!(outcome.found.len(), 1);
    assert_eq!(
      outcome.found[0].1.uri,
      Site::SoundCloud.page_uri(RIGHT).unwrap()
    );
    assert_eq!(
      outcome.found[0].1.evidence,
      Some(MatchEvidence::Fingerprint)
    );
    assert_eq!(fake.count("audio SoundCloud"), 1);
  }

  #[tokio::test]
  async fn different_audio_links_nothing_and_only_two_candidates_are_checked() {
    let fake = Fake {
      hits: vec![
        hit("https://soundcloud.com/a/gun", "Gun", None),
        hit("https://soundcloud.com/b/gun", "Gun", None),
        hit("https://soundcloud.com/c/gun", "Gun", None),
      ],
      ..Default::default()
    };
    let outcome = run_lookup(&fake, &pacer(), &entry()).await;
    assert!(outcome.found.is_empty(), "{outcome:?}");
    assert_eq!(fake.count("search SoundCloud"), 1);
    assert_eq!(fake.count("metadata SoundCloud"), 2);
    assert_eq!(fake.count("audio SoundCloud"), 2);
    assert_eq!(fake.count("audio YouTube"), 1, "the reference is read once");
  }

  #[tokio::test]
  async fn a_page_link_needs_the_same_audio_too() {
    let mut fake = Fake {
      links: vec![RIGHT.into()],
      ..Default::default()
    };
    assert!(run_lookup(&fake, &pacer(), &entry()).await.found.is_empty());
    fake.same_audio = vec![RIGHT];
    let outcome = run_lookup(&fake, &pacer(), &entry()).await;
    assert_eq!(outcome.found[0].1.evidence, Some(MatchEvidence::Link));
  }

  #[tokio::test]
  async fn an_unlinked_copy_is_not_found_again() {
    let fake = Fake {
      hits: vec![hit(RIGHT, "Gun", Some(259_000))],
      links: vec![RIGHT.into()],
      same_audio: vec![RIGHT],
      ..Default::default()
    };
    let mut entry = entry();
    entry.candidates.rejected = vec![Site::SoundCloud.page_uri(RIGHT).unwrap()];
    assert!(run_lookup(&fake, &pacer(), &entry).await.found.is_empty());
  }

  #[tokio::test]
  async fn a_site_that_refuses_is_left_alone_by_the_next_lookup() {
    let fake = Fake {
      refuse_search: true,
      ..Default::default()
    };
    let pacer = pacer();
    let first = run_lookup(&fake, &pacer, &entry()).await;
    assert!(first.failure.is_some());
    assert_eq!(
      first.paused,
      [CandidateSite::Bandcamp, CandidateSite::SoundCloud]
    );
    let second = run_lookup(&fake, &pacer, &entry()).await;
    assert_eq!(second.paused, first.paused);
    assert_eq!(fake.count("search"), 2, "no retry while a site is paused");
  }

  #[test]
  fn the_copy_the_user_picked_is_the_reference() {
    let mut entry = entry();
    entry.candidates.set(
      CandidateSite::Bandcamp,
      Candidate {
        uri: Site::Bandcamp
          .page_uri("https://a-cee.bandcamp.com/track/gun")
          .unwrap(),
        verified: false,
        streamable: None,
        evidence: Some(MatchEvidence::Metadata),
      },
    );
    let (site, target) = reference_copy(&entry).unwrap();
    assert_eq!(
      (site, target.as_str()),
      (CandidateSite::YouTube, "abcdefghijk")
    );
  }
}
