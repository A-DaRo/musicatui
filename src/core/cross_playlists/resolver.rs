//! The play order of a cross-playlist entry. Pure: it reads the stored
//! candidates and answers in order, without touching the network or the disk.

use super::{Candidate, CandidateSite, CrossEntry};

/// One candidate to try, in the order it should be tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planned<'a> {
  pub site: CandidateSite,
  pub uri: &'a str,
}

/// The candidates of `entry` in the order to try them:
///
/// 1. Bandcamp, when the copy is verified and has not failed to stream.
/// 2. YouTube, then SoundCloud.
/// 3. Bandcamp again as a last resort, when its copy is unverified.
///
/// A candidate whose `streamable` is `Some(false)` is never planned: a
/// Bandcamp play that failed is recorded there, so the queue moves on.
pub fn play_order(entry: &CrossEntry) -> Vec<Planned<'_>> {
  let usable = |candidate: &Candidate| candidate.streamable != Some(false);
  let plan = |site: CandidateSite| {
    entry
      .candidates
      .get(site)
      .filter(|candidate| usable(candidate))
      .map(|candidate| Planned {
        site,
        uri: candidate.uri.as_str(),
      })
  };

  let verified_bandcamp = entry
    .candidates
    .bandcamp
    .as_ref()
    .is_some_and(|c| c.verified && usable(c));

  let mut order = Vec::new();
  if verified_bandcamp {
    order.extend(plan(CandidateSite::Bandcamp));
  }
  order.extend(plan(CandidateSite::YouTube));
  order.extend(plan(CandidateSite::SoundCloud));
  if !verified_bandcamp {
    order.extend(plan(CandidateSite::Bandcamp));
  }
  order
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::Candidates;

  fn candidate(uri: &str, verified: bool, streamable: Option<bool>) -> Candidate {
    Candidate {
      uri: uri.to_string(),
      verified,
      streamable,
    }
  }

  fn entry(candidates: Candidates) -> CrossEntry {
    CrossEntry {
      artist: "A".into(),
      title: "B".into(),
      duration_ms: Some(200_000),
      added: "2026-12-13T12:00:00Z".into(),
      candidates,
    }
  }

  fn uris(order: &[Planned<'_>]) -> Vec<(CandidateSite, String)> {
    order
      .iter()
      .map(|planned| (planned.site, planned.uri.to_string()))
      .collect()
  }

  #[test]
  fn a_verified_bandcamp_copy_plays_first() {
    let fixture = entry(Candidates {
      bandcamp: Some(candidate("bandcamp:bc", true, None)),
      youtube: Some(candidate("youtube:yt", false, None)),
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
    });
    let order = play_order(&fixture);
    assert_eq!(
      uris(&order),
      [
        (CandidateSite::Bandcamp, "bandcamp:bc".into()),
        (CandidateSite::YouTube, "youtube:yt".into()),
        (CandidateSite::SoundCloud, "soundcloud:sc".into()),
      ]
    );
  }

  #[test]
  fn an_unverified_bandcamp_copy_is_the_last_resort() {
    let fixture = entry(Candidates {
      bandcamp: Some(candidate("bandcamp:bc", false, None)),
      youtube: Some(candidate("youtube:yt", false, None)),
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
    });
    let order = play_order(&fixture);
    let sites: Vec<_> = order.iter().map(|p| p.site).collect();
    assert_eq!(
      sites,
      [
        CandidateSite::YouTube,
        CandidateSite::SoundCloud,
        CandidateSite::Bandcamp
      ]
    );
  }

  #[test]
  fn a_failed_bandcamp_copy_is_never_planned_even_when_verified() {
    let fixture = entry(Candidates {
      bandcamp: Some(candidate("bandcamp:bc", true, Some(false))),
      youtube: Some(candidate("youtube:yt", false, None)),
      soundcloud: None,
    });
    let order = play_order(&fixture);
    assert_eq!(
      uris(&order),
      [(CandidateSite::YouTube, "youtube:yt".into())]
    );
  }

  #[test]
  fn a_candidate_marked_not_streamable_is_skipped_on_every_platform() {
    let fixture = entry(Candidates {
      bandcamp: None,
      youtube: Some(candidate("youtube:yt", false, Some(false))),
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
    });
    let order = play_order(&fixture);
    assert_eq!(
      uris(&order),
      [(CandidateSite::SoundCloud, "soundcloud:sc".into())]
    );
  }

  #[test]
  fn an_entry_with_no_candidates_has_nothing_to_play() {
    assert!(play_order(&entry(Candidates::default())).is_empty());
  }

  #[test]
  fn an_unverified_bandcamp_copy_that_is_still_streamable_stays_last() {
    let fixture = entry(Candidates {
      bandcamp: Some(candidate("bandcamp:bc", false, Some(true))),
      youtube: None,
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
    });
    let order = play_order(&fixture);
    assert_eq!(
      uris(&order),
      [
        (CandidateSite::SoundCloud, "soundcloud:sc".into()),
        (CandidateSite::Bandcamp, "bandcamp:bc".into()),
      ]
    );
  }
}
