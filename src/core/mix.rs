//! Autoplay mixes: the pure parts. A mix is built from several sources, each
//! giving a ranked list of tracks. The lists are de-duplicated against recent
//! history and interleaved by the configured weights. The fetching lives in
//! `infra::youtube::mix`.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::cross_playlists::normalise;

/// How many tracks one mix adds to the native queue.
pub const MIX_SIZE: usize = 10;

/// How many of the most recent plays a new mix must not repeat.
pub const HISTORY_WINDOW: usize = 200;

/// The sources a mix draws from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MixSource {
  YouTube,
  SoundCloud,
  /// Bandcamp recommendations (see `infra::youtube::mix`).
  Bandcamp,
}

/// Integer weights for the interleave, one per source. A weight of zero leaves
/// that source out of the mix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MixWeights {
  pub youtube: u32,
  pub soundcloud: u32,
  pub bandcamp: u32,
}

impl Default for MixWeights {
  fn default() -> Self {
    MixWeights {
      youtube: 3,
      soundcloud: 2,
      bandcamp: 1,
    }
  }
}

impl MixWeights {
  pub fn weight(&self, source: MixSource) -> u32 {
    match source {
      MixSource::YouTube => self.youtube,
      MixSource::SoundCloud => self.soundcloud,
      MixSource::Bandcamp => self.bandcamp,
    }
  }
}

/// One track a source suggested. `uri` is the copy on that source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixCandidate {
  pub uri: String,
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
}

/// The identity used to tell that two suggestions are the same recording:
/// normalised artist and title, as the cross playlists compare them.
pub fn identity_key(artist: &str, title: &str) -> String {
  format!("{}\u{1f}{}", normalise(artist), normalise(title))
}

/// Drops candidates whose identity is in `seen`, and repeats within the list
/// too. The first occurrence is kept, so the source's own order survives.
pub fn dedupe(candidates: Vec<MixCandidate>, seen: &HashSet<String>) -> Vec<MixCandidate> {
  let mut keys = seen.clone();
  candidates
    .into_iter()
    .filter(|candidate| keys.insert(identity_key(&candidate.artist, &candidate.title)))
    .collect()
}

/// Interleaves the source lists: in each round, every source contributes up to
/// its weight of tracks, in the order the lists are given. Stops at `limit`,
/// or when every list is used up.
pub fn interleave(
  lists: Vec<(MixSource, Vec<MixCandidate>)>,
  weights: &MixWeights,
  limit: usize,
) -> Vec<MixCandidate> {
  let mut queues: Vec<(MixSource, std::collections::VecDeque<MixCandidate>)> = lists
    .into_iter()
    .map(|(source, list)| (source, list.into()))
    .collect();
  let mut out = Vec::new();
  loop {
    let mut progressed = false;
    for (source, queue) in queues.iter_mut() {
      for _ in 0..weights.weight(*source) {
        if out.len() >= limit {
          return out;
        }
        match queue.pop_front() {
          Some(candidate) => {
            out.push(candidate);
            progressed = true;
          }
          None => break,
        }
      }
    }
    if !progressed {
      return out;
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn cand(artist: &str, title: &str) -> MixCandidate {
    MixCandidate {
      uri: format!("youtube:{artist}-{title}"),
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
    }
  }

  #[test]
  fn default_weights_are_three_two_one() {
    let weights = MixWeights::default();
    assert_eq!(
      (weights.youtube, weights.soundcloud, weights.bandcamp),
      (3, 2, 1)
    );
  }

  #[test]
  fn a_partial_weights_block_keeps_the_default_for_each_missing_source() {
    let weights: MixWeights = serde_yaml::from_str("youtube: 5").unwrap();
    assert_eq!(weights.youtube, 5);
    assert_eq!(weights.soundcloud, 2);
    assert_eq!(weights.bandcamp, 1);
  }

  #[test]
  fn dedupe_drops_history_repeats_and_in_list_repeats_by_normalised_identity() {
    let seen: HashSet<String> = [identity_key("Daft Punk", "Get Lucky")].into();
    let kept = dedupe(
      vec![
        cand("daft punk", "GET LUCKY (Official Video)"),
        cand("Daft Punk", "Instant Crush"),
        cand("Daft Punk", "Instant Crush"),
        cand("Other", "Get Lucky"),
      ],
      &seen,
    );
    let titles: Vec<_> = kept.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Instant Crush", "Get Lucky"]);
    assert_eq!(kept[1].artist, "Other");
  }

  #[test]
  fn interleave_follows_the_weights_round_by_round() {
    let yt: Vec<_> = (0..10).map(|i| cand("y", &format!("y{i}"))).collect();
    let sc: Vec<_> = (0..10).map(|i| cand("s", &format!("s{i}"))).collect();
    let bc: Vec<_> = (0..10).map(|i| cand("b", &format!("b{i}"))).collect();
    let mixed = interleave(
      vec![
        (MixSource::YouTube, yt),
        (MixSource::SoundCloud, sc),
        (MixSource::Bandcamp, bc),
      ],
      &MixWeights::default(),
      10,
    );
    let titles: Vec<_> = mixed.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
      titles,
      ["y0", "y1", "y2", "s0", "s1", "b0", "y3", "y4", "y5", "s2"]
    );
  }

  #[test]
  fn a_short_source_hands_its_turns_to_the_others_and_a_zero_weight_is_left_out() {
    let yt = vec![cand("y", "only")];
    let sc: Vec<_> = (0..4).map(|i| cand("s", &format!("s{i}"))).collect();
    let weights = MixWeights {
      youtube: 3,
      soundcloud: 0,
      bandcamp: 0,
    };
    let mixed = interleave(
      vec![(MixSource::YouTube, yt), (MixSource::SoundCloud, sc)],
      &weights,
      10,
    );
    assert_eq!(mixed.len(), 1);
    let weights = MixWeights {
      youtube: 1,
      soundcloud: 2,
      bandcamp: 0,
    };
    let mixed = interleave(
      vec![
        (MixSource::YouTube, vec![cand("y", "only")]),
        (
          MixSource::SoundCloud,
          (0..4).map(|i| cand("s", &format!("s{i}"))).collect(),
        ),
      ],
      &weights,
      10,
    );
    let titles: Vec<_> = mixed.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["only", "s0", "s1", "s2", "s3"]);
  }

  #[test]
  fn interleave_stops_at_the_limit() {
    let yt: Vec<_> = (0..20).map(|i| cand("y", &format!("y{i}"))).collect();
    let mixed = interleave(
      vec![(MixSource::YouTube, yt)],
      &MixWeights::default(),
      MIX_SIZE,
    );
    assert_eq!(mixed.len(), MIX_SIZE);
  }
}
