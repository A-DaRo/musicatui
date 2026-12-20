//! Persistent "Not interested" suppression list for suggestions.
//!
//! First press suppresses a track; a second press within [`ARTIST_ESCALATE_SECS`]
//! widens the suppression to the artist.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::core::auth::write_private_file_atomic;

/// Window inside which a second `N` press widens a track block to the whole artist.
pub const ARTIST_ESCALATE_SECS: u64 = 5;

/// Outcome of pressing "Not interested" on a suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuppressOutcome {
  Track,
  Artist,
}

/// Persistent sets of suppressed tracks and artists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotInterested {
  #[serde(default)]
  pub tracks: BTreeSet<String>,
  #[serde(default)]
  pub artists: BTreeSet<String>,
}

fn norm(value: &str) -> String {
  value.trim().to_ascii_lowercase()
}

fn track_key(artist: &str, title: &str) -> String {
  format!("{} — {}", norm(artist), norm(title))
}

impl NotInterested {
  pub fn suppress_track(&mut self, artist: &str, title: &str) {
    self.tracks.insert(track_key(artist, title));
  }

  pub fn suppress_artist(&mut self, artist: &str) {
    let key = norm(artist);
    if !key.is_empty() {
      self.artists.insert(key);
    }
  }

  /// Applies a press: if the same track was suppressed within [`ARTIST_ESCALATE_SECS`],
  /// widens it to the artist.
  pub fn apply_press(
    &mut self,
    artist: &str,
    title: &str,
    elapsed_since_last: Option<Duration>,
    same_as_last: bool,
  ) -> SuppressOutcome {
    if same_as_last
      && elapsed_since_last.is_some_and(|d| d <= Duration::from_secs(ARTIST_ESCALATE_SECS))
    {
      self.suppress_artist(artist);
      SuppressOutcome::Artist
    } else {
      self.suppress_track(artist, title);
      SuppressOutcome::Track
    }
  }

  pub fn is_suppressed(&self, artist: &str, title: &str) -> bool {
    self.artists.contains(&norm(artist)) || self.tracks.contains(&track_key(artist, title))
  }

  pub fn remove_track(&mut self, artist: &str, title: &str) -> bool {
    self.tracks.remove(&track_key(artist, title))
  }

  pub fn remove_artist(&mut self, artist: &str) -> bool {
    self.artists.remove(&norm(artist))
  }

  pub fn load(path: &Path) -> Result<Self> {
    if !path.exists() {
      return Ok(Self::default());
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let list =
      serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    Ok(list)
  }

  pub fn save(&self, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
      std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec_pretty(self)?;
    write_private_file_atomic(path, &bytes)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn first_press_blocks_track_and_quick_second_press_widens_to_artist() {
    let mut list = NotInterested::default();
    assert_eq!(
      list.apply_press("Artist", "Song A", None, false),
      SuppressOutcome::Track
    );
    assert!(list.is_suppressed("Artist", "Song A"));
    assert!(!list.is_suppressed("Artist", "Song B"));

    assert_eq!(
      list.apply_press("Artist", "Song A", Some(Duration::from_secs(2)), true),
      SuppressOutcome::Artist
    );
    assert!(list.is_suppressed("Artist", "Song B"));
  }

  #[test]
  fn round_trips_and_removes_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("not_interested.json");
    let mut list = NotInterested::default();
    list.suppress_track("Artist", "One");
    list.suppress_artist("SkipMe");
    list.save(&path).unwrap();

    let mut loaded = NotInterested::load(&path).unwrap();
    assert!(loaded.is_suppressed("artist", "one"));
    assert!(loaded.is_suppressed("skipme", "anything"));
    assert!(loaded.remove_track("Artist", "One"));
    assert!(loaded.remove_artist("SkipMe"));
    assert!(!loaded.is_suppressed("Artist", "One"));
    assert!(!loaded.is_suppressed("SkipMe", "anything"));
  }
}
