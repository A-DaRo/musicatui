//! Cross-source playlists: one list of tracks, each with the copies of that
//! recording found on Bandcamp, YouTube and SoundCloud.
//!
//! The file is `cross_playlists.yml` in the config directory (override with
//! `SPOTATUI_CROSS_PLAYLISTS_PATH`). Each entry keeps its candidates as
//! playable URIs. [`resolver::play_order`] decides which candidate to try
//! first. [`store`] reads and writes the file atomically under a lock file.

pub mod resolver;
pub mod store;

use serde::{Deserialize, Serialize};

/// The only file version this build reads and writes.
pub const FILE_VERSION: u32 = 1;

/// Name of the playlist that `spotatui cross add` uses when none is given.
pub const DEFAULT_PLAYLIST: &str = "Inbox";

/// Two durations count as the same recording within this many milliseconds.
pub const DURATION_TOLERANCE_MS: u64 = 3_000;

/// The whole file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrossFile {
  pub version: u32,
  #[serde(default)]
  pub playlists: Vec<CrossPlaylist>,
}

impl Default for CrossFile {
  fn default() -> Self {
    CrossFile {
      version: FILE_VERSION,
      playlists: Vec::new(),
    }
  }
}

/// A named list of entries, in play order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrossPlaylist {
  pub name: String,
  #[serde(default)]
  pub entries: Vec<CrossEntry>,
}

/// One track and the copies of it found on each platform.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrossEntry {
  pub artist: String,
  pub title: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
  /// When the entry was added, RFC 3339 in UTC.
  pub added: String,
  #[serde(default)]
  pub candidates: Candidates,
}

/// The candidate copy of a track on each platform. A platform without a copy
/// has no field here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Candidates {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub bandcamp: Option<Candidate>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub youtube: Option<Candidate>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub soundcloud: Option<Candidate>,
}

/// One playable copy. `verified` means the user picked this copy, or its
/// metadata matched the entry exactly. `streamable: false` records a failed
/// Bandcamp play so the resolver moves on; `None` means not known to fail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
  pub uri: String,
  #[serde(default, skip_serializing_if = "is_false")]
  pub verified: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub streamable: Option<bool>,
}

fn is_false(value: &bool) -> bool {
  !*value
}

/// Which platform a candidate belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateSite {
  Bandcamp,
  YouTube,
  SoundCloud,
}

impl CandidateSite {
  /// The URI scheme every candidate of this platform must carry.
  pub fn scheme(self) -> &'static str {
    match self {
      CandidateSite::Bandcamp => "bandcamp:",
      CandidateSite::YouTube => "youtube:",
      CandidateSite::SoundCloud => "soundcloud:",
    }
  }
}

impl Candidates {
  pub fn get(&self, site: CandidateSite) -> Option<&Candidate> {
    match site {
      CandidateSite::Bandcamp => self.bandcamp.as_ref(),
      CandidateSite::YouTube => self.youtube.as_ref(),
      CandidateSite::SoundCloud => self.soundcloud.as_ref(),
    }
  }

  /// Put `candidate` in the slot of `site`, replacing any copy there.
  pub fn set(&mut self, site: CandidateSite, candidate: Candidate) {
    let slot = match site {
      CandidateSite::Bandcamp => &mut self.bandcamp,
      CandidateSite::YouTube => &mut self.youtube,
      CandidateSite::SoundCloud => &mut self.soundcloud,
    };
    *slot = Some(candidate);
  }
}

/// A playlist's name and entry count, for the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossPlaylistSummary {
  pub name: String,
  pub entries: usize,
}

impl CrossFile {
  /// The name and entry count of every playlist, in file order.
  pub fn summaries(&self) -> Vec<CrossPlaylistSummary> {
    self
      .playlists
      .iter()
      .map(|list| CrossPlaylistSummary {
        name: list.name.clone(),
        entries: list.entries.len(),
      })
      .collect()
  }

  /// Checks what a file on disk may hold: the version, and that every
  /// candidate's URI has its platform's scheme. A file that fails this is
  /// never overwritten.
  pub fn validate(&self) -> Result<(), String> {
    if self.version != FILE_VERSION {
      return Err(format!(
        "unsupported cross playlists version {} (this build reads {FILE_VERSION})",
        self.version
      ));
    }
    for playlist in &self.playlists {
      for entry in &playlist.entries {
        for site in [
          CandidateSite::Bandcamp,
          CandidateSite::YouTube,
          CandidateSite::SoundCloud,
        ] {
          if let Some(candidate) = entry.candidates.get(site) {
            if !candidate.uri.starts_with(site.scheme()) {
              return Err(format!(
                "candidate of \"{}\" under {:?} has the wrong scheme",
                entry.title, site
              ));
            }
          }
        }
      }
    }
    Ok(())
  }

  pub fn playlist(&self, name: &str) -> Option<&CrossPlaylist> {
    self.playlists.iter().find(|playlist| playlist.name == name)
  }

  /// The playlist called `name`, created at the end when it does not exist.
  pub fn playlist_or_create(&mut self, name: &str) -> &mut CrossPlaylist {
    let index = match self.playlists.iter().position(|p| p.name == name) {
      Some(index) => index,
      None => {
        self.playlists.push(CrossPlaylist {
          name: name.to_string(),
          entries: Vec::new(),
        });
        self.playlists.len() - 1
      }
    };
    &mut self.playlists[index]
  }
}

impl CrossPlaylist {
  /// The index of the entry for the same recording as `artist` and `title`
  /// (normalised, see [`normalise`]).
  pub fn find_same_track(&self, artist: &str, title: &str) -> Option<usize> {
    let (artist, title) = (normalise(artist), normalise(title));
    self
      .entries
      .iter()
      .position(|entry| normalise(&entry.artist) == artist && normalise(&entry.title) == title)
  }
}

/// The comparison form of a title or artist name: lowercase, without square
/// bracketed groups, without "(official ...)" and "(feat. ...)" groups, without
/// a trailing "feat." credit, with punctuation turned into spaces and runs of
/// spaces collapsed. Other parenthesised text is kept, so "(Live)" and "(Remix)"
/// stay part of the title and are not confused with the studio recording.
pub fn normalise(text: &str) -> String {
  let mut kept = String::with_capacity(text.len());
  let mut rest = text;
  while let Some(start) = rest.find(['(', '[']) {
    kept.push_str(&rest[..start]);
    let (close, is_paren) = if rest[start..].starts_with('(') {
      (')', true)
    } else {
      (']', false)
    };
    let after = &rest[start + 1..];
    match after.find(close) {
      Some(end) => {
        let inner = &after[..end];
        let lower = inner.trim_start().to_lowercase();
        let decoration = !is_paren
          || lower.contains("official")
          || lower.starts_with("feat")
          || lower.starts_with("ft.");
        if !decoration {
          kept.push(' ');
          kept.push_str(inner);
          kept.push(' ');
        }
        rest = &after[end + 1..];
      }
      None => {
        // An unclosed bracket is ordinary text.
        kept.push_str(&rest[start..]);
        rest = "";
      }
    }
  }
  kept.push_str(rest);
  let lower = kept.to_lowercase();
  let cut = [" feat", " ft.", " ft ", " featuring "]
    .iter()
    .filter_map(|marker| lower.find(marker))
    .min()
    .unwrap_or(lower.len());
  lower[..cut]
    .chars()
    .map(|c| if c.is_alphanumeric() { c } else { ' ' })
    .collect::<String>()
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
}

/// Whether a candidate is the same recording as the entry: the same normalised
/// artist and title, and durations within [`DURATION_TOLERANCE_MS`]. A missing
/// duration on either side is not a match, because it cannot be checked.
pub fn is_confident_match(
  entry_artist: &str,
  entry_title: &str,
  entry_duration_ms: Option<u64>,
  candidate_artist: &str,
  candidate_title: &str,
  candidate_duration_ms: Option<u64>,
) -> bool {
  let same_text = normalise(entry_artist) == normalise(candidate_artist)
    && normalise(entry_title) == normalise(candidate_title);
  let same_length = match (entry_duration_ms, candidate_duration_ms) {
    (Some(a), Some(b)) => a.abs_diff(b) <= DURATION_TOLERANCE_MS,
    _ => false,
  };
  same_text && same_length
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn normalise_drops_brackets_featured_credits_and_punctuation() {
    assert_eq!(normalise("Get Lucky (Official Video)"), "get lucky");
    assert_eq!(normalise("Get Lucky [Remastered 2013]"), "get lucky");
    assert_eq!(normalise("Get Lucky feat. Pharrell Williams"), "get lucky");
    assert_eq!(normalise("Get Lucky ft. Pharrell"), "get lucky");
    assert_eq!(normalise("Rock   n'  Roll!!"), "rock n roll");
    assert_eq!(normalise("  Mixed-Case__Title  "), "mixed case title");
    assert_eq!(normalise("Été"), "été");
    assert_eq!(normalise("Song (Live)"), "song live");
    assert_eq!(
      normalise("Song (Official Music Video) (Remix)"),
      "song remix"
    );
    assert_eq!(normalise("Song (unclosed"), "song unclosed");
  }

  #[test]
  fn a_title_that_only_differs_in_decoration_is_confident_within_three_seconds() {
    assert!(is_confident_match(
      "Daft Punk",
      "Get Lucky",
      Some(249_000),
      "Daft Punk",
      "Get Lucky (Official Video)",
      Some(252_000),
    ));
    // Exactly on the boundary still matches.
    assert!(is_confident_match(
      "A",
      "B",
      Some(10_000),
      "A",
      "B",
      Some(13_000)
    ));
  }

  #[test]
  fn a_different_artist_title_or_duration_is_not_confident() {
    assert!(!is_confident_match(
      "A",
      "B",
      Some(10_000),
      "Other",
      "B",
      Some(10_000)
    ));
    assert!(!is_confident_match(
      "A",
      "B",
      Some(10_000),
      "A",
      "Other",
      Some(10_000)
    ));
    assert!(!is_confident_match(
      "A",
      "B",
      Some(10_000),
      "A",
      "B",
      Some(13_001)
    ));
    // Remixes and live versions are different recordings.
    assert!(!is_confident_match(
      "A",
      "B",
      Some(10_000),
      "A",
      "B (Live at Wembley)",
      Some(10_000)
    ));
  }

  #[test]
  fn a_missing_duration_on_either_side_is_never_confident() {
    assert!(!is_confident_match("A", "B", None, "A", "B", Some(10_000)));
    assert!(!is_confident_match("A", "B", Some(10_000), "A", "B", None));
    assert!(!is_confident_match("A", "B", None, "A", "B", None));
  }

  #[test]
  fn setting_a_candidate_replaces_only_its_own_slot() {
    let mut candidates = Candidates::default();
    candidates.set(
      CandidateSite::YouTube,
      Candidate {
        uri: "youtube:a".into(),
        verified: false,
        streamable: None,
      },
    );
    candidates.set(
      CandidateSite::YouTube,
      Candidate {
        uri: "youtube:b".into(),
        verified: false,
        streamable: None,
      },
    );
    assert_eq!(
      candidates.get(CandidateSite::YouTube).unwrap().uri,
      "youtube:b"
    );
    assert!(candidates.get(CandidateSite::Bandcamp).is_none());
  }

  #[test]
  fn find_same_track_uses_the_normalised_identity() {
    let playlist = CrossPlaylist {
      name: "Inbox".into(),
      entries: vec![CrossEntry {
        artist: "Daft Punk".into(),
        title: "Get Lucky".into(),
        duration_ms: None,
        added: "2026-12-13T12:00:00Z".into(),
        candidates: Candidates::default(),
      }],
    };
    assert_eq!(
      playlist.find_same_track("daft punk", "GET LUCKY (Official Video)"),
      Some(0)
    );
    assert_eq!(playlist.find_same_track("Daft Punk", "Instant Crush"), None);
  }

  #[test]
  fn summaries_list_each_playlist_with_its_entry_count_in_file_order() {
    let mut file = CrossFile::default();
    file.playlist_or_create("Inbox").entries.push(CrossEntry {
      artist: "A".into(),
      title: "B".into(),
      duration_ms: None,
      added: "2026-12-13T12:00:00Z".into(),
      candidates: Candidates::default(),
    });
    file.playlist_or_create("Liked mix");
    let summaries = file.summaries();
    assert_eq!(
      summaries,
      [
        CrossPlaylistSummary {
          name: "Inbox".into(),
          entries: 1,
        },
        CrossPlaylistSummary {
          name: "Liked mix".into(),
          entries: 0,
        },
      ]
    );
  }

  #[test]
  fn validation_refuses_other_versions_and_foreign_schemes() {
    assert!(CrossFile::default().validate().is_ok());
    let newer = CrossFile {
      version: 2,
      playlists: vec![],
    };
    assert!(newer.validate().unwrap_err().contains("version 2"));

    let mut file = CrossFile::default();
    let playlist = file.playlist_or_create("Inbox");
    playlist.entries.push(CrossEntry {
      artist: "A".into(),
      title: "B".into(),
      duration_ms: None,
      added: "2026-12-13T12:00:00Z".into(),
      candidates: Candidates {
        bandcamp: Some(Candidate {
          uri: "youtube:abc".into(),
          verified: false,
          streamable: None,
        }),
        ..Candidates::default()
      },
    });
    assert!(file.validate().unwrap_err().contains("wrong scheme"));
  }
}
