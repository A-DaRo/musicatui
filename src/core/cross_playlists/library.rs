//! The library's distinct tracks: the cross playlists' entries grouped by the track they are. The
//! desktop picker lists them, and a copy picked from that list is set on every entry of its track.
//!
//! A track's identity is the one the cross playlists use for "the same track": the normalised
//! artist and title (see [`crate::core::mix::identity_key`]). A title that normalises to nothing
//! falls back to the first copy's URI, so such entries are not all merged into one.

use std::collections::HashMap;

use chrono::Utc;

use super::{candidate_site_for_uri, normalise, Candidate, CandidateSite, CrossEntry, CrossFile};
use crate::core::mix::identity_key;

/// One distinct track of the library, as the picker lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryTrack {
  /// Stable across reloads: a hash of the identity, as 16 hex digits.
  pub key: String,
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
  /// The sites with a copy, in Bandcamp, YouTube, SoundCloud order.
  pub sites: Vec<CandidateSite>,
  /// The playlists holding the track, in file order.
  pub playlists: Vec<String>,
}

/// The identity of a track from its artist, its title and the URIs of its copies.
pub fn identity(artist: &str, title: &str, copy_uris: &[&str]) -> String {
  if normalise(title).is_empty() {
    let first = copy_uris.first().copied().unwrap_or("");
    format!("uri\u{1f}{first}")
  } else {
    identity_key(artist, title)
  }
}

/// The stable key a picker passes back for a track: FNV-1a of its identity, in hex.
pub fn key_of(identity: &str) -> String {
  let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
  for byte in identity.bytes() {
    hash ^= u64::from(byte);
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
  }
  format!("{hash:016x}")
}

fn entry_copies(entry: &CrossEntry) -> Vec<(CandidateSite, &str)> {
  [
    CandidateSite::Bandcamp,
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
  ]
  .into_iter()
  .filter_map(|site| entry.candidates.get(site).map(|c| (site, c.uri.as_str())))
  .collect()
}

/// The identity of one entry.
pub fn entry_identity(entry: &CrossEntry) -> String {
  let uris: Vec<&str> = entry_copies(entry)
    .into_iter()
    .map(|(_, uri)| uri)
    .collect();
  identity(&entry.artist, &entry.title, &uris)
}

/// Every distinct track of `file`, each with its identity, in the order its first entry appears.
pub fn library_groups(file: &CrossFile) -> Vec<(String, LibraryTrack)> {
  let mut groups: Vec<(String, LibraryTrack)> = Vec::new();
  let mut index: HashMap<String, usize> = HashMap::new();
  for list in &file.playlists {
    for entry in &list.entries {
      let id = entry_identity(entry);
      let slot = *index.entry(id.clone()).or_insert_with(|| {
        groups.push((
          id.clone(),
          LibraryTrack {
            key: key_of(&id),
            artist: entry.artist.clone(),
            title: entry.title.clone(),
            duration_ms: None,
            sites: Vec::new(),
            playlists: Vec::new(),
          },
        ));
        groups.len() - 1
      });
      let track = &mut groups[slot].1;
      if track.duration_ms.is_none() {
        track.duration_ms = entry.duration_ms;
      }
      for (site, _) in entry_copies(entry) {
        if !track.sites.contains(&site) {
          track.sites.push(site);
        }
      }
      if !track.playlists.contains(&list.name) {
        track.playlists.push(list.name.clone());
      }
    }
  }
  for (_, track) in &mut groups {
    track.sites.sort_by_key(|site| {
      [
        CandidateSite::Bandcamp,
        CandidateSite::YouTube,
        CandidateSite::SoundCloud,
      ]
      .iter()
      .position(|s| s == site)
    });
  }
  groups
}

/// The distinct tracks of `file`, in the order [`library_groups`] gives.
pub fn library_tracks(file: &CrossFile) -> Vec<LibraryTrack> {
  library_groups(file)
    .into_iter()
    .map(|(_, track)| track)
    .collect()
}

/// The track of `file` whose key is `key`, with its identity.
pub fn find_by_key(file: &CrossFile, key: &str) -> Option<(String, LibraryTrack)> {
  library_groups(file)
    .into_iter()
    .find(|(_, track)| track.key == key)
}

/// Makes `uri` the verified copy on `site` of every entry with identity `identity`, in every
/// playlist. Returns how many entries took it.
pub fn set_copy(file: &mut CrossFile, identity: &str, site: CandidateSite, uri: &str) -> usize {
  let mut count = 0;
  for list in file.playlists.iter_mut() {
    for entry in list.entries.iter_mut() {
      if entry_identity(entry) == identity {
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

/// Whether any entry of `file` has identity `identity`.
pub fn holds(file: &CrossFile, identity: &str) -> bool {
  file.playlists.iter().any(|list| {
    list
      .entries
      .iter()
      .any(|entry| entry_identity(entry) == identity)
  })
}

/// Adds a new entry for a track to `playlist`, with the copy it plays on its own site.
pub fn push_entry(
  file: &mut CrossFile,
  playlist: &str,
  artist: &str,
  title: &str,
  duration_ms: Option<u64>,
  copy_uri: &str,
) -> Option<()> {
  let site = candidate_site_for_uri(copy_uri)?;
  let mut entry = CrossEntry {
    artist: artist.to_string(),
    title: title.to_string(),
    duration_ms,
    added: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    candidates: Default::default(),
    local_path: None,
  };
  entry.candidates.set(
    site,
    Candidate {
      uri: copy_uri.to_string(),
      verified: true,
      streamable: None,
      evidence: None,
    },
  );
  file.playlist_or_create(playlist).entries.push(entry);
  Some(())
}

/// The track's line for the picker: key, artist, title, duration as `m:ss` (or empty), the sites
/// with a copy as `BC,YT,SC`, and the playlists joined by `, `. Tabs, newlines and backslashes in
/// the names are escaped, so a line always has six fields.
pub fn tsv_row(track: &LibraryTrack) -> String {
  let duration = track.duration_ms.map(format_duration).unwrap_or_default();
  let sites: Vec<&str> = track.sites.iter().map(|site| site_code(*site)).collect();
  [
    track.key.clone(),
    tsv_escape(&track.artist),
    tsv_escape(&track.title),
    duration,
    sites.join(","),
    tsv_escape(&track.playlists.join(", ")),
  ]
  .join("\t")
}

/// The two-letter code of a site in the picker's sites column.
pub fn site_code(site: CandidateSite) -> &'static str {
  match site {
    CandidateSite::Bandcamp => "BC",
    CandidateSite::YouTube => "YT",
    CandidateSite::SoundCloud => "SC",
  }
}

/// Milliseconds as `m:ss`.
pub fn format_duration(ms: u64) -> String {
  let seconds = ms / 1000;
  format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Escapes a TSV field: backslash, tab, newline and carriage return become `\\`, `\t`, `\n`, `\r`.
pub fn tsv_escape(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  for ch in text.chars() {
    match ch {
      '\\' => out.push_str("\\\\"),
      '\t' => out.push_str("\\t"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      other => out.push(other),
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{Candidates, CrossPlaylist};

  fn entry(artist: &str, title: &str, copy: Option<(CandidateSite, &str)>) -> CrossEntry {
    let mut candidates = Candidates::default();
    if let Some((site, uri)) = copy {
      candidates.set(
        site,
        Candidate {
          uri: uri.to_string(),
          verified: false,
          streamable: None,
          evidence: None,
        },
      );
    }
    CrossEntry {
      artist: artist.to_string(),
      title: title.to_string(),
      duration_ms: Some(151_000),
      added: "2026-01-01T00:00:00Z".to_string(),
      candidates,
      local_path: None,
    }
  }

  fn file() -> CrossFile {
    CrossFile {
      version: 1,
      playlists: vec![
        CrossPlaylist {
          name: "Inbox".into(),
          offline: false,
          entries: vec![
            entry(
              "Lone",
              "Airglow",
              Some((CandidateSite::YouTube, "youtube:a1")),
            ),
            entry(
              "Boards",
              "Olson",
              Some((CandidateSite::Bandcamp, "bandcamp:b/olson")),
            ),
          ],
        },
        CrossPlaylist {
          name: "Night".into(),
          offline: false,
          entries: vec![entry(
            "lone",
            "Airglow (Official Video)",
            Some((CandidateSite::SoundCloud, "soundcloud:l/a")),
          )],
        },
      ],
    }
  }

  #[test]
  fn the_same_track_in_two_playlists_is_one_row_with_both_names_and_all_copies() {
    let tracks = library_tracks(&file());
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].title, "Airglow");
    assert_eq!(
      tracks[0].sites,
      vec![CandidateSite::YouTube, CandidateSite::SoundCloud]
    );
    assert_eq!(
      tracks[0].playlists,
      vec!["Inbox".to_string(), "Night".to_string()]
    );
    assert_eq!(tracks[1].sites, vec![CandidateSite::Bandcamp]);
  }

  #[test]
  fn a_key_is_the_same_after_the_file_is_saved_and_loaded_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross.yml");
    crate::core::cross_playlists::store::save(&path, &file()).unwrap();
    let reloaded = crate::core::cross_playlists::store::load(&path).unwrap();
    let before: Vec<String> = library_tracks(&file()).into_iter().map(|t| t.key).collect();
    let after: Vec<String> = library_tracks(&reloaded)
      .into_iter()
      .map(|t| t.key)
      .collect();
    assert_eq!(before, after);
    assert!(before.iter().all(|key| key.len() == 16));
  }

  #[test]
  fn a_key_finds_its_track_and_an_unknown_key_finds_nothing() {
    let file = file();
    let key = library_tracks(&file)[1].key.clone();
    assert_eq!(find_by_key(&file, &key).unwrap().1.title, "Olson");
    assert!(find_by_key(&file, "0000000000000000").is_none());
  }

  #[test]
  fn a_row_has_six_fields_even_when_names_hold_tabs_and_newlines() {
    let track = LibraryTrack {
      key: "k".into(),
      artist: "A\tB".into(),
      title: "line one\nline\ttwo\\".into(),
      duration_ms: Some(65_004),
      sites: vec![CandidateSite::Bandcamp, CandidateSite::YouTube],
      playlists: vec!["x\ty".into(), "z".into()],
    };
    let row = tsv_row(&track);
    let fields: Vec<&str> = row.split('\t').collect();
    assert_eq!(fields.len(), 6, "{row}");
    assert_eq!(fields[1], "A\\tB");
    assert_eq!(fields[2], "line one\\nline\\ttwo\\\\");
    assert_eq!(fields[3], "1:05");
    assert_eq!(fields[4], "BC,YT");
    assert_eq!(fields[5], "x\\ty, z");
  }

  #[test]
  fn a_track_without_duration_or_copy_leaves_those_columns_empty() {
    let track = LibraryTrack {
      key: "k".into(),
      artist: "A".into(),
      title: "T".into(),
      duration_ms: None,
      sites: Vec::new(),
      playlists: vec!["Inbox".into()],
    };
    assert_eq!(tsv_row(&track), "k\tA\tT\t\t\tInbox");
  }

  #[test]
  fn set_copy_puts_the_copy_on_every_entry_of_the_track() {
    let mut file = file();
    let (identity, _) = find_by_key(&file, &library_tracks(&file)[0].key).unwrap();
    assert_eq!(
      set_copy(
        &mut file,
        &identity,
        CandidateSite::Bandcamp,
        "bandcamp:n/x"
      ),
      2
    );
    let track = find_by_key(&file, &library_tracks(&file)[0].key).unwrap().1;
    assert!(track.sites.contains(&CandidateSite::Bandcamp));
  }
}
