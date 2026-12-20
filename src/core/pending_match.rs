//! A track waiting for its copy to be picked in a web app.
//!
//! The Player's find key opens a site's search for the track and records a [`PendingMatch`] in
//! the state dir. The user picks the track's page there, and `musicatui cross match <url>` then
//! sets that page as the verified copy of the track in every cross playlist that holds it. A
//! pending match is valid for [`PENDING_MINUTES`] and is cleared once it is used.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::core::auth::write_private_file_atomic;
use crate::core::cross_playlists::{entry_is_track, Candidate, CandidateSite, CrossFile};

/// How long a pending match waits for the copy to be picked.
pub const PENDING_MINUTES: i64 = 30;

/// The track the Player's find key sent to a web app, and the site the user picks it on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingMatch {
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
  /// The copy the track played when the find key was pressed, when it had one.
  pub uri: Option<String>,
  /// The site the copy is picked on: `youtube`, `soundcloud` or `bandcamp`.
  pub site: String,
  pub created_at: DateTime<Utc>,
}

/// The id a site goes by in the opener's arguments and in the pending file.
pub fn site_id(site: CandidateSite) -> &'static str {
  match site {
    CandidateSite::YouTube => "youtube",
    CandidateSite::SoundCloud => "soundcloud",
    CandidateSite::Bandcamp => "bandcamp",
  }
}

/// The site's name as the user knows it.
pub fn site_name(site: CandidateSite) -> &'static str {
  match site {
    CandidateSite::YouTube => "YouTube Music",
    CandidateSite::SoundCloud => "SoundCloud",
    CandidateSite::Bandcamp => "Bandcamp",
  }
}

/// The site a pending file names, when it names a known one.
pub fn site_from_id(id: &str) -> Option<CandidateSite> {
  match id {
    "youtube" => Some(CandidateSite::YouTube),
    "soundcloud" => Some(CandidateSite::SoundCloud),
    "bandcamp" => Some(CandidateSite::Bandcamp),
    _ => None,
  }
}

/// The search page of `site` for `artist` and `title`, as the find key opens it.
pub fn search_url(site: CandidateSite, artist: &str, title: &str) -> String {
  let query: String =
    url::form_urlencoded::byte_serialize(format!("{artist} {title}").as_bytes()).collect();
  match site {
    CandidateSite::YouTube => format!("https://music.youtube.com/search?q={query}"),
    CandidateSite::SoundCloud => format!("https://soundcloud.com/search/sounds?q={query}"),
    CandidateSite::Bandcamp => format!("https://bandcamp.com/search?q={query}&item_type=t"),
  }
}

/// Reads the pending match at `path`; `None` when no track waits.
pub fn load(path: &Path) -> Result<Option<PendingMatch>> {
  let text = match std::fs::read_to_string(path) {
    Ok(text) => text,
    Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
    Err(error) => return Err(error.into()),
  };
  let pending =
    serde_json::from_str(&text).with_context(|| format!("cannot read {}", path.display()))?;
  Ok(Some(pending))
}

/// Writes `pending` to `path`, replacing any earlier one.
pub fn save(path: &Path, pending: &PendingMatch) -> Result<()> {
  if let Some(dir) = path.parent() {
    std::fs::create_dir_all(dir)?;
  }
  let bytes = serde_json::to_vec_pretty(pending)?;
  write_private_file_atomic(path, &bytes)
}

/// Removes the pending match at `path`, if there is one.
pub fn clear(path: &Path) -> Result<()> {
  match std::fs::remove_file(path) {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
    Err(error) => Err(error.into()),
  }
}

/// Whether `pending` is still inside its [`PENDING_MINUTES`] window at `now`.
pub fn is_fresh(pending: &PendingMatch, now: DateTime<Utc>) -> bool {
  now.signed_duration_since(pending.created_at) < Duration::minutes(PENDING_MINUTES)
    && pending.created_at <= now + Duration::minutes(1)
}

/// Makes `uri` the verified copy on `site` of every entry that is `pending`'s track, in every
/// playlist of `file`. Returns how many entries took it.
pub fn apply(
  file: &mut CrossFile,
  pending: &PendingMatch,
  site: CandidateSite,
  uri: &str,
) -> usize {
  let uris: Vec<&str> = pending.uri.iter().map(String::as_str).collect();
  let mut count = 0;
  for list in file.playlists.iter_mut() {
    for entry in list.entries.iter_mut() {
      if entry_is_track(entry, &uris, &pending.artist, &pending.title) {
        entry.candidates.set(
          site,
          Candidate {
            uri: uri.to_string(),
            verified: true,
            streamable: None,
            evidence: None,
          },
        );
        count += 1;
      }
    }
  }
  count
}

#[cfg(test)]
thread_local! {
  static TEST_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Points [`path`] at `path` on the calling test thread, so a test owns its pending file.
#[cfg(test)]
pub fn set_test_path(path: PathBuf) {
  TEST_PATH.with(|cell| *cell.borrow_mut() = Some(path));
}

/// The pending file's path: the test override, else the state dir's file.
pub fn path() -> Option<PathBuf> {
  #[cfg(test)]
  if let Some(path) = TEST_PATH.with(|cell| cell.borrow().clone()) {
    return Some(path);
  }
  crate::core::paths::pending_match_path()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{CrossEntry, CrossPlaylist};
  use chrono::TimeZone;

  fn pending(created_at: DateTime<Utc>) -> PendingMatch {
    PendingMatch {
      artist: "Lone".into(),
      title: "Airglow".into(),
      duration_ms: Some(151_000),
      uri: Some("soundcloud:lone/airglow".into()),
      site: "youtube".into(),
      created_at,
    }
  }

  fn entry(artist: &str, title: &str, copy: Option<&str>) -> CrossEntry {
    let mut entry = CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(151_000),
      added: String::new(),
      candidates: Default::default(),
      local_path: None,
    };
    if let Some(uri) = copy {
      entry.candidates.set(
        CandidateSite::SoundCloud,
        Candidate {
          uri: uri.into(),
          verified: false,
          streamable: None,
          evidence: None,
        },
      );
    }
    entry
  }

  #[test]
  fn a_pending_match_expires_thirty_minutes_after_it_was_made() {
    let made = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    let p = pending(made);
    assert!(is_fresh(&p, made));
    assert!(is_fresh(&p, made + Duration::minutes(29)));
    assert!(!is_fresh(&p, made + Duration::minutes(30)));
    assert!(!is_fresh(&p, made + Duration::hours(3)));
  }

  #[test]
  fn a_pending_match_made_in_the_future_is_not_fresh() {
    let made = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
    assert!(!is_fresh(&pending(made + Duration::hours(1)), made));
  }

  #[test]
  fn the_pending_file_round_trips_and_clears() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pending_match.json");
    assert_eq!(load(&path).unwrap(), None);
    let p = pending(Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap());
    save(&path, &p).unwrap();
    assert_eq!(load(&path).unwrap(), Some(p));
    clear(&path).unwrap();
    assert_eq!(load(&path).unwrap(), None);
    clear(&path).unwrap();
  }

  #[test]
  fn apply_sets_the_verified_copy_on_every_entry_of_the_track_only() {
    let mut file = CrossFile {
      playlists: vec![
        CrossPlaylist {
          name: "Late".into(),
          offline: false,
          entries: vec![
            entry("Lone", "Airglow", Some("soundcloud:lone/airglow")),
            entry("Lone", "Other", None),
          ],
        },
        CrossPlaylist {
          name: "Liked".into(),
          offline: false,
          entries: vec![entry("Lone", "Airglow", None)],
        },
      ],
      ..Default::default()
    };
    let count = apply(
      &mut file,
      &pending(Utc::now()),
      CandidateSite::YouTube,
      "youtube:abc123def45",
    );
    assert_eq!(count, 2);
    let late = &file.playlists[0].entries[0];
    let copy = late.candidates.get(CandidateSite::YouTube).unwrap();
    assert_eq!(copy.uri, "youtube:abc123def45");
    assert!(copy.verified);
    assert!(file.playlists[0].entries[1]
      .candidates
      .get(CandidateSite::YouTube)
      .is_none());
    assert!(file.playlists[1].entries[0]
      .candidates
      .get(CandidateSite::YouTube)
      .is_some());
  }

  #[test]
  fn search_urls_match_each_site_and_encode_the_query() {
    assert_eq!(
      search_url(CandidateSite::YouTube, "Lone", "Air glow"),
      "https://music.youtube.com/search?q=Lone+Air+glow"
    );
    assert_eq!(
      search_url(CandidateSite::SoundCloud, "A&B", "x"),
      "https://soundcloud.com/search/sounds?q=A%26B+x"
    );
    assert_eq!(
      search_url(CandidateSite::Bandcamp, "Lone", "Airglow"),
      "https://bandcamp.com/search?q=Lone+Airglow&item_type=t"
    );
  }

  #[test]
  fn site_ids_round_trip() {
    for site in [
      CandidateSite::YouTube,
      CandidateSite::SoundCloud,
      CandidateSite::Bandcamp,
    ] {
      assert_eq!(site_from_id(site_id(site)), Some(site));
    }
    assert_eq!(site_from_id("unknown"), None);
  }
}
