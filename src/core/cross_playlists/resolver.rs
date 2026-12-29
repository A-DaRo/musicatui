//! The play order of a cross-playlist entry. Pure: it reads the stored
//! candidates and answers in order, without touching the network or the disk.

use super::{Candidate, CandidateSite, CrossEntry};

/// One candidate to try, in the order it should be tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planned<'a> {
  pub site: CandidateSite,
  pub uri: &'a str,
}

/// The candidates of `entry` in the order to try them: the platform the user chose for the track,
/// when there is one, then Bandcamp, then SoundCloud, then
/// YouTube Music. Each platform holds at most one candidate, so a verified copy has no
/// unverified sibling to rank against.
///
/// A candidate whose `streamable` is `Some(false)` is never planned: a play that failed is
/// recorded there, so the queue moves on to the next platform.
pub fn play_order(entry: &CrossEntry) -> Vec<Planned<'_>> {
  let usable = |candidate: &Candidate| candidate.streamable != Some(false);
  let mut sites = [
    CandidateSite::Bandcamp,
    CandidateSite::SoundCloud,
    CandidateSite::YouTube,
  ];
  // A stable sort: the chosen platform moves to the front and the rest keep their order.
  sites.sort_by_key(|site| entry.candidates.preferred != Some(*site));
  sites
    .into_iter()
    .filter_map(|site| {
      entry
        .candidates
        .get(site)
        .filter(|candidate| usable(candidate))
        .map(|candidate| Planned {
          site,
          uri: candidate.uri.as_str(),
        })
    })
    .collect()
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
      evidence: None,
    }
  }

  fn entry(candidates: Candidates) -> CrossEntry {
    CrossEntry {
      artist: "A".into(),
      title: "B".into(),
      duration_ms: Some(200_000),
      added: "2026-12-13T12:00:00Z".into(),
      candidates,
      local_path: None,
    }
  }

  fn uris(order: &[Planned<'_>]) -> Vec<(CandidateSite, String)> {
    order
      .iter()
      .map(|planned| (planned.site, planned.uri.to_string()))
      .collect()
  }

  #[test]
  fn bandcamp_then_soundcloud_then_youtube_music() {
    let fixture = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      bandcamp: Some(candidate("bandcamp:bc", true, None)),
      youtube: Some(candidate("youtube:yt", false, None)),
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
    });
    assert_eq!(
      uris(&play_order(&fixture)),
      [
        (CandidateSite::Bandcamp, "bandcamp:bc".into()),
        (CandidateSite::SoundCloud, "soundcloud:sc".into()),
        (CandidateSite::YouTube, "youtube:yt".into()),
      ]
    );
  }

  #[test]
  fn an_unverified_bandcamp_copy_keeps_its_place_first() {
    let fixture = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      bandcamp: Some(candidate("bandcamp:bc", false, None)),
      youtube: Some(candidate("youtube:yt", false, None)),
      soundcloud: None,
    });
    let sites: Vec<_> = play_order(&fixture).iter().map(|p| p.site).collect();
    assert_eq!(sites, [CandidateSite::Bandcamp, CandidateSite::YouTube]);
  }

  #[test]
  fn the_chosen_platform_plays_first_and_the_others_stay_as_fallback() {
    let fixture = entry(Candidates {
      bandcamp: Some(candidate("bandcamp:bc", true, None)),
      youtube: Some(candidate("youtube:yt", false, None)),
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
      preferred: Some(CandidateSite::YouTube),
      ..Default::default()
    });
    let sites: Vec<_> = play_order(&fixture).iter().map(|p| p.site).collect();
    assert_eq!(
      sites,
      [
        CandidateSite::YouTube,
        CandidateSite::Bandcamp,
        CandidateSite::SoundCloud
      ]
    );
  }

  #[test]
  fn a_failed_bandcamp_copy_is_never_planned_even_when_verified() {
    let fixture = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      bandcamp: Some(candidate("bandcamp:bc", true, Some(false))),
      youtube: Some(candidate("youtube:yt", false, None)),
      soundcloud: None,
    });
    assert_eq!(
      uris(&play_order(&fixture)),
      [(CandidateSite::YouTube, "youtube:yt".into())]
    );
  }

  #[test]
  fn a_candidate_marked_not_streamable_is_skipped_on_every_platform() {
    let fixture = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      bandcamp: None,
      youtube: Some(candidate("youtube:yt", false, Some(false))),
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
    });
    assert_eq!(
      uris(&play_order(&fixture)),
      [(CandidateSite::SoundCloud, "soundcloud:sc".into())]
    );
  }

  #[test]
  fn an_entry_with_no_candidates_has_nothing_to_play() {
    assert!(play_order(&entry(Candidates::default())).is_empty());
  }

  #[test]
  fn a_streamable_bandcamp_copy_still_plays_before_the_others() {
    let fixture = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      bandcamp: Some(candidate("bandcamp:bc", false, Some(true))),
      youtube: None,
      soundcloud: Some(candidate("soundcloud:sc", false, None)),
    });
    assert_eq!(
      uris(&play_order(&fixture)),
      [
        (CandidateSite::Bandcamp, "bandcamp:bc".into()),
        (CandidateSite::SoundCloud, "soundcloud:sc".into()),
      ]
    );
  }
}
