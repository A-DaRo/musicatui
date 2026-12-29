//! Cross-source playlists: one list of tracks, each with the copies of that
//! recording found on Bandcamp, YouTube and SoundCloud.
//!
//! The file is `cross_playlists.yml` in the config directory (override with
//! `MUSICATUI_CROSS_PLAYLISTS_PATH`). Each entry keeps its candidates as
//! playable URIs. [`resolver::play_order`] decides which candidate to try
//! first. [`store`] reads and writes the file atomically under a lock file.

pub mod library;
pub mod link;
pub mod matcher;
pub mod offline;
pub mod resolver;
pub mod store;

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

use crate::core::plugin_api::TrackInfo;

/// The track-table address of a cross playlist's entries: `cross:<name>`.
/// It is never a playable URI; the table's rows carry the copies themselves.
pub const TABLE_URI_PREFIX: &str = "cross:";

/// The only file version this build reads and writes.
pub const FILE_VERSION: u32 = 1;

/// Name of the playlist that `musicatui cross add` uses when none is given.
pub const DEFAULT_PLAYLIST: &str = "Inbox";

/// Name of the built-in playlist of liked tracks. It is created on the first like, is listed
/// first, and cannot be renamed or deleted.
pub const LIKED_PLAYLIST: &str = "Liked";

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
  /// Whether the playlist keeps downloaded copies of its entries in the offline folder. Files
  /// written before this field existed read as not offline.
  #[serde(default, skip_serializing_if = "is_false")]
  pub offline: bool,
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
  /// The downloaded copy, relative to the offline folder: `<playlist folder>/<file name>`.
  /// Absent until the entry is downloaded. See [`offline`].
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub local_path: Option<String>,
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
  /// A Liked entry whose Bandcamp copy was wishlisted as its album, because the track is sold only
  /// with it. Removing the like then removes the album from the wishlist too.
  #[serde(default, skip_serializing_if = "is_false")]
  pub bandcamp_album_wishlisted: bool,
  /// The platform the user chose for this track. Its copy plays before the others.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub preferred: Option<CandidateSite>,
  /// The copies the user unlinked. The automatic lookup never links them again.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub rejected: Vec<String>,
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
  /// How this copy was proven to match the entry (`user`, `link`, `isrc`, `musicbrainz`,
  /// `fingerprint`, `metadata`). Optional so older `cross_playlists.yml` files keep loading.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub evidence: Option<matcher::MatchEvidence>,
}

fn is_false(value: &bool) -> bool {
  !*value
}

/// Which platform a candidate belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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

  /// Put `candidate` in the slot of `site`, replacing any copy there. A copy that was unlinked
  /// before is no longer refused once it is set.
  pub fn set(&mut self, site: CandidateSite, candidate: Candidate) {
    self.rejected.retain(|uri| *uri != candidate.uri);
    let slot = match site {
      CandidateSite::Bandcamp => &mut self.bandcamp,
      CandidateSite::YouTube => &mut self.youtube,
      CandidateSite::SoundCloud => &mut self.soundcloud,
    };
    *slot = Some(candidate);
  }

  /// Empties the slot of `site` and returns the copy that was there.
  pub fn take(&mut self, site: CandidateSite) -> Option<Candidate> {
    match site {
      CandidateSite::Bandcamp => self.bandcamp.take(),
      CandidateSite::YouTube => self.youtube.take(),
      CandidateSite::SoundCloud => self.soundcloud.take(),
    }
  }
}

/// How many entries of a playlist have a copy on each platform.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CopyCounts {
  pub bandcamp: usize,
  pub soundcloud: usize,
  pub youtube: usize,
}

impl CopyCounts {
  /// The number of entries with a copy on `site`.
  pub fn get(&self, site: CandidateSite) -> usize {
    match site {
      CandidateSite::Bandcamp => self.bandcamp,
      CandidateSite::YouTube => self.youtube,
      CandidateSite::SoundCloud => self.soundcloud,
    }
  }
}

/// A playlist's name, entry count and copy coverage, for the Playlists view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossPlaylistSummary {
  pub name: String,
  pub entries: usize,
  pub copies: CopyCounts,
  /// Whether the playlist is kept offline.
  pub offline: bool,
  /// Bytes the playlist's downloaded copies take on disk. Filled in by the app, which knows
  /// the offline folder; zero when the playlist is not offline.
  pub offline_bytes: u64,
}

impl CrossFile {
  /// The name and entry count of every playlist: the Liked playlist first, then the rest in
  /// file order.
  pub fn summaries(&self) -> Vec<CrossPlaylistSummary> {
    let mut summaries: Vec<CrossPlaylistSummary> = self
      .playlists
      .iter()
      .map(|list| {
        let mut copies = CopyCounts::default();
        for entry in &list.entries {
          copies.bandcamp += usize::from(entry.candidates.bandcamp.is_some());
          copies.soundcloud += usize::from(entry.candidates.soundcloud.is_some());
          copies.youtube += usize::from(entry.candidates.youtube.is_some());
        }
        CrossPlaylistSummary {
          name: list.name.clone(),
          entries: list.entries.len(),
          copies,
          offline: list.offline,
          offline_bytes: 0,
        }
      })
      .collect();
    summaries.sort_by_key(|summary| summary.name != LIKED_PLAYLIST);
    summaries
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

  /// The playlist called `name`, or failing an exact match, the first one whose
  /// name equals it ignoring case. For a caller that types the name.
  #[cfg_attr(not(feature = "dj-core"), allow(dead_code))]
  pub fn playlist_matching(&self, name: &str) -> Option<&CrossPlaylist> {
    self.playlist(name).or_else(|| {
      let wanted = name.trim().to_lowercase();
      self
        .playlists
        .iter()
        .find(|playlist| playlist.name.to_lowercase() == wanted)
    })
  }

  /// The playlist called `name`, created at the end when it does not exist.
  pub fn playlist_or_create(&mut self, name: &str) -> &mut CrossPlaylist {
    let index = match self.playlists.iter().position(|p| p.name == name) {
      Some(index) => index,
      None => {
        self.playlists.push(CrossPlaylist {
          name: name.to_string(),
          offline: false,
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

/// The short name of the copy that would play: B, Y or S.
fn site_marker(site: CandidateSite) -> &'static str {
  match site {
    CandidateSite::Bandcamp => "B",
    CandidateSite::YouTube => "Y",
    CandidateSite::SoundCloud => "S",
  }
}

/// What the entry view shows beside an entry: the copy that would play, its
/// verified flag, and a Bandcamp copy that failed to stream (such a copy is
/// skipped, so it would not show otherwise).
pub fn copy_annotation(entry: &CrossEntry) -> String {
  let mut parts = Vec::new();
  match resolver::play_order(entry).first() {
    Some(planned) => {
      parts.push(site_marker(planned.site).to_string());
      if entry
        .candidates
        .get(planned.site)
        .is_some_and(|candidate| candidate.verified)
      {
        parts.push("verified".to_string());
      }
    }
    None => parts.push("no copy".to_string()),
  }
  if entry
    .candidates
    .bandcamp
    .as_ref()
    .is_some_and(|candidate| candidate.streamable == Some(false))
  {
    parts.push("Bandcamp not streamable".to_string());
  }
  parts.join(" · ")
}

/// The track-table row of an entry. Its URI is the copy that would play, when
/// there is one; `is_playable` says whether there is.
pub fn table_row(entry: &CrossEntry) -> TrackInfo {
  let uri = resolver::play_order(entry)
    .first()
    .map(|planned| planned.uri.to_string());
  TrackInfo {
    generated_name: None,
    is_playable: uri.is_some(),
    uri,
    name: entry.title.clone(),
    artists: if entry.artist.is_empty() {
      Vec::new()
    } else {
      vec![entry.artist.clone()]
    },
    album: copy_annotation(entry),
    duration_ms: entry.duration_ms.unwrap_or(0),
    id: None,
    album_id: None,
    artist_refs: vec![],
    is_local: false,
    track_number: 0,
    explicit: false,
    image_url: None,
    release_date: None,
  }
}

/// The rows of playlist `name`, in file order. `None` when there is no such playlist.
pub fn entry_rows(file: &CrossFile, name: &str) -> Option<Vec<TrackInfo>> {
  file
    .playlist(name)
    .map(|list| list.entries.iter().map(table_row).collect())
}

/// Whether `entry` carries one of `uris` as a copy on any platform.
pub(crate) fn entry_has_copy(entry: &CrossEntry, uris: &[&str]) -> bool {
  [
    CandidateSite::Bandcamp,
    CandidateSite::YouTube,
    CandidateSite::SoundCloud,
  ]
  .into_iter()
  .filter_map(|site| entry.candidates.get(site))
  .any(|candidate| uris.contains(&candidate.uri.as_str()))
}

/// Whether `entry` is the track `uris` and `artist` and `title` name: it carries one of `uris`
/// as a copy, or it is the same recording by normalised artist and title (see
/// [`crate::core::mix::identity_key`]). A title that normalises to nothing matches by copy only,
/// so two untitled entries are never taken for one track.
pub(crate) fn entry_is_track(entry: &CrossEntry, uris: &[&str], artist: &str, title: &str) -> bool {
  let by_identity = !normalise(title).is_empty();
  entry_has_copy(entry, uris)
    || (by_identity
      && crate::core::mix::identity_key(&entry.artist, &entry.title)
        == crate::core::mix::identity_key(artist, title))
}

/// The Playlists that hold a track, in file order, each named once. A Playlist holds the track
/// when one of its entries is the track (see [`entry_is_track`]).
pub fn playlists_holding(
  file: &CrossFile,
  uris: &[&str],
  artist: &str,
  title: &str,
) -> Vec<String> {
  file
    .playlists
    .iter()
    .filter(|list| {
      list
        .entries
        .iter()
        .any(|entry| entry_is_track(entry, uris, artist, title))
    })
    .map(|list| list.name.clone())
    .collect()
}

/// Likes or unlikes a track in the Liked playlist, in the file at `path`. A track already in
/// Liked (see [`entry_is_track`]) is removed; otherwise it is added, carrying `uri` as its copy
/// when that copy belongs to a known platform. Returns true when the track is now liked.
/// Whether the Liked entry whose Bandcamp copy is `uri` was wishlisted as its album.
pub fn liked_bandcamp_album_wishlisted(path: &Path, uri: &str) -> bool {
  store::load(path).is_ok_and(|file| {
    file
      .playlists
      .iter()
      .filter(|list| list.name == LIKED_PLAYLIST)
      .flat_map(|list| list.entries.iter())
      .any(|entry| {
        entry.candidates.bandcamp_album_wishlisted
          && entry
            .candidates
            .bandcamp
            .as_ref()
            .is_some_and(|c| c.uri == uri)
      })
  })
}

/// Records on the Liked entry whose Bandcamp copy is `uri` whether that copy was wishlisted as its
/// album. A file with no such entry is left as it is.
pub fn set_liked_bandcamp_album_wishlisted(path: &Path, uri: &str, wishlisted: bool) -> Result<()> {
  store::update(path, |file: &mut CrossFile| {
    for list in file
      .playlists
      .iter_mut()
      .filter(|list| list.name == LIKED_PLAYLIST)
    {
      for entry in list.entries.iter_mut() {
        if entry
          .candidates
          .bandcamp
          .as_ref()
          .is_some_and(|c| c.uri == uri)
        {
          entry.candidates.bandcamp_album_wishlisted = wishlisted;
        }
      }
    }
    Ok(())
  })
}

pub fn toggle_liked(
  path: &Path,
  artist: &str,
  title: &str,
  duration_ms: Option<u64>,
  uri: Option<&str>,
) -> Result<bool> {
  store::update(path, |file: &mut CrossFile| {
    let uris: Vec<&str> = uri.into_iter().collect();
    if let Some(list) = file
      .playlists
      .iter_mut()
      .find(|list| list.name == LIKED_PLAYLIST)
    {
      if let Some(index) = list
        .entries
        .iter()
        .position(|entry| entry_is_track(entry, &uris, artist, title))
      {
        list.entries.remove(index);
        return Ok(false);
      }
    }
    let mut entry = CrossEntry {
      artist: artist.to_string(),
      title: title.to_string(),
      duration_ms,
      added: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
      candidates: Default::default(),
      local_path: None,
    };
    if let Some(uri) = uri {
      if let Some(site) = candidate_site_for_uri(uri) {
        entry.candidates.set(
          site,
          Candidate {
            uri: uri.to_string(),
            verified: true,
            streamable: None,
            evidence: None,
          },
        );
      }
    }
    file.playlist_or_create(LIKED_PLAYLIST).entries.push(entry);
    Ok(true)
  })
}

/// The entry of the first Playlist, in file order, that carries `uri` as one of its copies.
pub fn entry_with_copy<'a>(file: &'a CrossFile, uri: &str) -> Option<&'a CrossEntry> {
  file
    .playlists
    .iter()
    .flat_map(|list| list.entries.iter())
    .find(|entry| entry_has_copy(entry, &[uri]))
}

/// Adds one copy of a track to playlist `playlist_name` in the file at `path`.
/// An entry for the same artist and title gets this copy on `site`; otherwise a
/// new entry is appended. Returns the line the CLI and the TUI report.
#[allow(clippy::too_many_arguments)]
pub fn add_entry(
  path: &Path,
  playlist_name: &str,
  site: CandidateSite,
  uri: &str,
  artist: &str,
  title: &str,
  duration_ms: Option<u64>,
  verified: bool,
) -> Result<String> {
  store::update(path, |file: &mut CrossFile| {
    let playlist: &mut CrossPlaylist = file.playlist_or_create(playlist_name);
    let candidate = Candidate {
      uri: uri.to_string(),
      verified,
      streamable: None,
      evidence: None,
    };
    let verb = match playlist.find_same_track(artist, title) {
      Some(index) => {
        let entry = &mut playlist.entries[index];
        entry.candidates.set(site, candidate);
        if entry.duration_ms.is_none() {
          entry.duration_ms = duration_ms;
        }
        "Updated"
      }
      None => {
        let mut entry = CrossEntry {
          artist: artist.to_string(),
          title: title.to_string(),
          duration_ms,
          added: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
          candidates: Default::default(),
          local_path: None,
        };
        entry.candidates.set(site, candidate);
        playlist.entries.push(entry);
        "Added"
      }
    };
    Ok(format!(
      "{verb} {artist} - {title} in \"{playlist_name}\" ({uri})"
    ))
  })
}

/// The candidate site a track URI belongs to (`youtube:`, `soundcloud:` or `bandcamp:`).
pub fn candidate_site_for_uri(uri: &str) -> Option<CandidateSite> {
  if uri.starts_with("youtube:") {
    Some(CandidateSite::YouTube)
  } else if uri.starts_with("soundcloud:") {
    Some(CandidateSite::SoundCloud)
  } else if uri.starts_with("bandcamp:") {
    Some(CandidateSite::Bandcamp)
  } else {
    None
  }
}

/// Deletes playlist `name` from the file at `path`, and returns how many entries it held.
pub fn delete_playlist(path: &Path, name: &str) -> Result<usize> {
  store::update(path, |file: &mut CrossFile| {
    if name == LIKED_PLAYLIST {
      bail!("\"{LIKED_PLAYLIST}\" is built in and cannot be deleted");
    }
    let index = file
      .playlists
      .iter()
      .position(|list| list.name == name)
      .ok_or_else(|| anyhow!("no cross playlist named \"{name}\""))?;
    Ok(file.playlists.remove(index).entries.len())
  })
}

/// Removes entry `index` (0-based) of playlist `name` from the file at `path`,
/// and returns the removed entry's title.
pub fn remove_entry_at(path: &Path, name: &str, index: usize) -> Result<String> {
  store::update(path, |file: &mut CrossFile| {
    let list = file
      .playlists
      .iter_mut()
      .find(|list| list.name == name)
      .ok_or_else(|| anyhow!("no cross playlist named \"{name}\""))?;
    if index >= list.entries.len() {
      bail!("\"{name}\" has no entry {}", index + 1);
    }
    Ok(list.entries.remove(index).title)
  })
}

/// Renames playlist `old` to `new` in the file at `path`, keeping its entries. An empty name, or
/// a name another playlist already has, is refused and the file is left as it is.
pub fn rename_playlist(path: &Path, old: &str, new: &str) -> Result<()> {
  let new = new.trim();
  store::update(path, |file: &mut CrossFile| {
    if old == LIKED_PLAYLIST {
      bail!("\"{LIKED_PLAYLIST}\" is built in and cannot be renamed");
    }
    if new.is_empty() {
      bail!("the playlist needs a name");
    }
    if new != old && file.playlist(new).is_some() {
      bail!("a playlist named \"{new}\" already exists");
    }
    let list = file
      .playlists
      .iter_mut()
      .find(|list| list.name == old)
      .ok_or_else(|| anyhow!("no cross playlist named \"{old}\""))?;
    list.name = new.to_string();
    Ok(())
  })
}

/// Moves entry `index` (0-based) of playlist `name` one place down (`down`) or up in the file at
/// `path`. An entry already at that end stays where it is. Returns its new index.
pub fn move_entry(path: &Path, name: &str, index: usize, down: bool) -> Result<usize> {
  store::update(path, |file: &mut CrossFile| {
    let list = file
      .playlists
      .iter_mut()
      .find(|list| list.name == name)
      .ok_or_else(|| anyhow!("no cross playlist named \"{name}\""))?;
    if index >= list.entries.len() {
      bail!("\"{name}\" has no entry {}", index + 1);
    }
    let target = if down {
      (index + 1).min(list.entries.len() - 1)
    } else {
      index.saturating_sub(1)
    };
    list.entries.swap(index, target);
    Ok(target)
  })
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
        evidence: None,
      },
    );
    candidates.set(
      CandidateSite::YouTube,
      Candidate {
        uri: "youtube:b".into(),
        verified: false,
        streamable: None,
        evidence: None,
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
        local_path: None,
      }],
      offline: false,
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
      local_path: None,
    });
    file.playlist_or_create("Liked mix");
    let summaries = file.summaries();
    assert_eq!(
      summaries,
      [
        CrossPlaylistSummary {
          name: "Inbox".into(),
          entries: 1,
          copies: CopyCounts::default(),
          offline: false,
          offline_bytes: 0,
        },
        CrossPlaylistSummary {
          name: "Liked mix".into(),
          entries: 0,
          copies: CopyCounts::default(),
          offline: false,
          offline_bytes: 0,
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
        preferred: None,
        rejected: Vec::new(),
        bandcamp_album_wishlisted: false,
        bandcamp: Some(Candidate {
          uri: "youtube:abc".into(),
          verified: false,
          streamable: None,
          evidence: None,
        }),
        ..Candidates::default()
      },
      local_path: None,
    });
    assert!(file.validate().unwrap_err().contains("wrong scheme"));
  }
}

#[cfg(test)]
mod offline_format_tests {
  use super::*;

  #[test]
  fn a_file_written_before_offline_playlists_loads_as_not_offline() {
    let text = "version: 1\nplaylists:\n- name: Inbox\n  entries:\n  - artist: A\n    title: B\n    added: '2026-12-14T10:00:00Z'\n";
    let file: CrossFile = serde_yaml::from_str(text).unwrap();
    let list = file.playlist("Inbox").unwrap();
    assert!(!list.offline);
    assert_eq!(list.entries[0].local_path, None);
  }

  #[test]
  fn offline_fields_are_omitted_when_unset_and_kept_when_set() {
    let mut file = CrossFile::default();
    file.playlist_or_create("Plain").entries.push(CrossEntry {
      artist: "A".into(),
      title: "B".into(),
      duration_ms: None,
      added: "2026-12-14T10:00:00Z".into(),
      candidates: Candidates::default(),
      local_path: None,
    });
    let plain = serde_yaml::to_string(&file).unwrap();
    assert!(!plain.contains("offline"), "{plain}");
    assert!(!plain.contains("local_path"), "{plain}");

    let list = file.playlist_or_create("Plain");
    list.offline = true;
    list.entries[0].local_path = Some("Plain/01 - A - B.m4a".into());
    let text = serde_yaml::to_string(&file).unwrap();
    let back: CrossFile = serde_yaml::from_str(&text).unwrap();
    assert_eq!(back, file);
    assert!(back.playlist("Plain").unwrap().offline);
    assert_eq!(
      back.playlist("Plain").unwrap().entries[0]
        .local_path
        .as_deref(),
      Some("Plain/01 - A - B.m4a")
    );
  }
}

#[cfg(test)]
mod table_tests {
  use super::*;

  fn entry(artist: &str, title: &str, candidates: Candidates) -> CrossEntry {
    CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: "2026-12-13T12:00:00Z".into(),
      candidates,
      local_path: None,
    }
  }

  pub(super) fn candidate(
    uri: &str,
    verified: bool,
    streamable: Option<bool>,
  ) -> Option<Candidate> {
    Some(Candidate {
      uri: uri.into(),
      verified,
      streamable,
      evidence: None,
    })
  }

  #[test]
  fn an_entry_row_names_the_copy_that_would_play_with_its_flags() {
    let verified_bandcamp = entry(
      "A",
      "One",
      Candidates {
        bandcamp: candidate("bandcamp:x", true, None),
        youtube: candidate("youtube:yyyyyyyyyyy", false, None),
        ..Candidates::default()
      },
    );
    let row = table_row(&verified_bandcamp);
    assert_eq!(row.uri.as_deref(), Some("bandcamp:x"));
    assert!(row.is_playable);
    assert_eq!(row.album, "B · verified");
    assert_eq!(row.name, "One");
    assert_eq!(row.artists, ["A"]);
    assert_eq!(row.duration_ms, 200_000);
  }

  #[test]
  fn a_failed_bandcamp_copy_is_shown_and_the_next_copy_plays() {
    let failed = entry(
      "A",
      "Two",
      Candidates {
        bandcamp: candidate("bandcamp:x", true, Some(false)),
        soundcloud: candidate("soundcloud:s", false, None),
        ..Candidates::default()
      },
    );
    assert_eq!(copy_annotation(&failed), "S · Bandcamp not streamable");
    assert_eq!(table_row(&failed).uri.as_deref(), Some("soundcloud:s"));
  }

  #[test]
  fn an_entry_without_a_playable_copy_has_no_uri() {
    let none = entry("A", "Three", Candidates::default());
    let row = table_row(&none);
    assert!(!row.is_playable);
    assert!(row.uri.is_none());
    assert_eq!(row.album, "no copy");
  }

  #[test]
  fn entry_rows_follow_file_order_and_miss_an_unknown_playlist() {
    let mut file = CrossFile::default();
    file.playlist_or_create("Inbox").entries.push(entry(
      "A",
      "One",
      Candidates {
        youtube: candidate("youtube:yyyyyyyyyyy", false, None),
        ..Candidates::default()
      },
    ));
    assert_eq!(entry_rows(&file, "Inbox").unwrap().len(), 1);
    assert!(entry_rows(&file, "Missing").is_none());
  }

  #[test]
  fn removing_an_entry_writes_the_file_without_it_and_checks_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    let list = file.playlist_or_create("Inbox");
    list.entries.push(entry("A", "One", Candidates::default()));
    list.entries.push(entry("B", "Two", Candidates::default()));
    store::save(&path, &file).unwrap();

    assert!(remove_entry_at(&path, "Inbox", 5).is_err());
    assert!(remove_entry_at(&path, "Missing", 0).is_err());
    assert_eq!(remove_entry_at(&path, "Inbox", 0).unwrap(), "One");
    let after = store::load(&path).unwrap();
    let titles: Vec<_> = after.playlists[0]
      .entries
      .iter()
      .map(|e| e.title.as_str())
      .collect();
    assert_eq!(titles, ["Two"]);
  }

  pub(super) fn titles_in(path: &Path, name: &str) -> Vec<String> {
    store::load(path)
      .unwrap()
      .playlist(name)
      .unwrap()
      .entries
      .iter()
      .map(|e| e.title.clone())
      .collect()
  }

  fn three_entry_file(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    let list = file.playlist_or_create("Inbox");
    for title in ["One", "Two", "Three"] {
      list.entries.push(entry("A", title, Candidates::default()));
    }
    file.playlist_or_create("Late");
    store::save(&path, &file).unwrap();
    path
  }

  #[test]
  fn renaming_keeps_the_entries_and_refuses_an_empty_or_taken_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = three_entry_file(&dir);

    assert!(rename_playlist(&path, "Inbox", "   ").is_err());
    assert!(rename_playlist(&path, "Inbox", "Late").is_err());
    assert!(rename_playlist(&path, "Missing", "Fresh").is_err());
    assert_eq!(store::load(&path).unwrap().playlists[0].name, "Inbox");

    rename_playlist(&path, "Inbox", "  Mixtape ").unwrap();
    let file = store::load(&path).unwrap();
    assert!(file.playlist("Inbox").is_none());
    assert_eq!(titles_in(&path, "Mixtape"), ["One", "Two", "Three"]);
  }

  #[test]
  fn renaming_to_the_same_name_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let path = three_entry_file(&dir);
    rename_playlist(&path, "Inbox", "Inbox").unwrap();
    assert_eq!(titles_in(&path, "Inbox").len(), 3);
  }

  #[test]
  fn moving_an_entry_swaps_it_with_its_neighbour_and_stops_at_the_ends() {
    let dir = tempfile::tempdir().unwrap();
    let path = three_entry_file(&dir);

    assert_eq!(move_entry(&path, "Inbox", 0, true).unwrap(), 1);
    assert_eq!(titles_in(&path, "Inbox"), ["Two", "One", "Three"]);

    assert_eq!(move_entry(&path, "Inbox", 1, false).unwrap(), 0);
    assert_eq!(titles_in(&path, "Inbox"), ["One", "Two", "Three"]);

    assert_eq!(move_entry(&path, "Inbox", 0, false).unwrap(), 0);
    assert_eq!(move_entry(&path, "Inbox", 2, true).unwrap(), 2);
    assert_eq!(titles_in(&path, "Inbox"), ["One", "Two", "Three"]);

    assert!(move_entry(&path, "Inbox", 9, true).is_err());
    assert!(move_entry(&path, "Missing", 0, true).is_err());
  }
}

#[cfg(test)]
mod holding_tests {
  use super::table_tests::{candidate, titles_in};
  use super::*;

  fn copy(uri: &str) -> Candidate {
    Candidate {
      uri: uri.to_string(),
      verified: true,
      streamable: None,
      evidence: None,
    }
  }

  fn entry(artist: &str, title: &str, candidates: Candidates) -> CrossEntry {
    CrossEntry {
      artist: artist.to_string(),
      title: title.to_string(),
      duration_ms: None,
      added: String::new(),
      candidates,
      local_path: None,
    }
  }

  fn file() -> CrossFile {
    let mut both = Candidates::default();
    both.set(CandidateSite::SoundCloud, copy("soundcloud:sc-1"));
    both.set(CandidateSite::YouTube, copy("youtube:yt-1"));
    let mut bandcamp_only = Candidates::default();
    bandcamp_only.set(CandidateSite::Bandcamp, copy("bandcamp:bc-9"));
    CrossFile {
      version: FILE_VERSION,
      playlists: vec![
        CrossPlaylist {
          name: "Late Focus".into(),
          entries: vec![entry("Lone", "Airglow Fires", both)],
          offline: false,
        },
        CrossPlaylist {
          name: "Liked".into(),
          entries: vec![
            entry("Other", "Thing", Candidates::default()),
            entry("Nina Kraviz", "Blue (Official Video)", bandcamp_only),
          ],
          offline: false,
        },
        CrossPlaylist {
          name: "Empty".into(),
          entries: Vec::new(),
          offline: false,
        },
      ],
    }
  }

  #[test]
  fn a_track_is_in_every_playlist_holding_one_of_its_copies() {
    assert_eq!(
      playlists_holding(&file(), &["soundcloud:sc-1"], "Lone", "Airglow Fires"),
      vec!["Late Focus".to_string()]
    );
  }

  #[test]
  fn a_playlist_matches_by_normalised_artist_and_title_without_a_shared_copy() {
    // Another URI; the same recording once the parenthesised note is dropped.
    assert_eq!(
      playlists_holding(&file(), &["youtube:unknown"], "nina kraviz", "Blue"),
      vec!["Liked".to_string()]
    );
  }

  #[test]
  fn a_track_in_no_playlist_matches_nothing() {
    assert!(playlists_holding(&file(), &["youtube:none"], "Nobody", "Nothing").is_empty());
  }

  #[test]
  fn an_untitled_track_matches_by_copy_only() {
    let mut file = file();
    file.playlists[1]
      .entries
      .push(entry("", "", Candidates::default()));
    assert!(playlists_holding(&file, &["youtube:none"], "", "").is_empty());
  }

  #[test]
  fn several_playlists_holding_the_track_are_all_named_in_file_order() {
    let mut file = file();
    file.playlists[1].entries[0] = entry("Lone", "Airglow Fires", Candidates::default());
    assert_eq!(
      playlists_holding(&file, &["youtube:yt-1"], "Lone", "Airglow Fires"),
      vec!["Late Focus".to_string(), "Liked".to_string()]
    );
  }

  #[test]
  fn the_entry_for_a_copy_uri_is_found_in_its_playlist() {
    let file = file();
    let found = entry_with_copy(&file, "youtube:yt-1").expect("the Late Focus entry");
    assert_eq!(found.title, "Airglow Fires");
    assert!(entry_with_copy(&file, "youtube:missing").is_none());
  }

  #[test]
  fn the_first_like_creates_liked_and_a_second_like_of_the_same_track_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let uri = Some("youtube:abcdefghijk");

    assert!(toggle_liked(&path, "Artist", "Song", Some(200_000), uri).unwrap());
    assert_eq!(titles_in(&path, LIKED_PLAYLIST), ["Song"]);
    assert!(!toggle_liked(&path, "Artist", "Song", Some(200_000), uri).unwrap());
    assert!(titles_in(&path, LIKED_PLAYLIST).is_empty());
  }

  #[test]
  fn a_like_matches_an_entry_by_any_copy_url_or_by_normalised_artist_and_title() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    file.playlist_or_create(LIKED_PLAYLIST).entries.push(entry(
      "Artist",
      "Song (Official Video)",
      Candidates {
        youtube: candidate("youtube:abcdefghijk", false, None),
        ..Candidates::default()
      },
    ));
    store::save(&path, &file).unwrap();

    // Same copy URL, different artist text: removed by the copy.
    assert!(!toggle_liked(
      &path,
      "Other",
      "Unrelated",
      None,
      Some("youtube:abcdefghijk")
    )
    .unwrap());
    assert!(titles_in(&path, LIKED_PLAYLIST).is_empty());

    // Different copy, same recording by normalised artist and title: removed by the identity.
    toggle_liked(&path, "Artist", "Song", None, Some("bandcamp:x")).unwrap();
    assert!(!toggle_liked(
      &path,
      "ARTIST!",
      "song [feat. X]",
      None,
      Some("youtube:other")
    )
    .unwrap());
    assert!(titles_in(&path, LIKED_PLAYLIST).is_empty());
  }

  #[test]
  fn a_like_without_a_known_platform_copy_stores_the_track_without_a_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    toggle_liked(&path, "A", "Local", None, Some("file:///music/a.flac")).unwrap();
    let file = store::load(&path).unwrap();
    let liked = file.playlist(LIKED_PLAYLIST).unwrap();
    assert_eq!(liked.entries.len(), 1);
    assert_eq!(liked.entries[0].candidates, Candidates::default());
  }

  #[test]
  fn liked_cannot_be_renamed_or_deleted_and_the_file_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    toggle_liked(&path, "A", "Song", None, None).unwrap();

    assert!(rename_playlist(&path, LIKED_PLAYLIST, "Favourites").is_err());
    assert!(delete_playlist(&path, LIKED_PLAYLIST).is_err());
    assert_eq!(titles_in(&path, LIKED_PLAYLIST), ["Song"]);
  }

  #[test]
  fn liked_is_listed_first_and_the_other_playlists_keep_their_file_order() {
    let mut file = CrossFile::default();
    file.playlist_or_create("Late");
    file.playlist_or_create("Early");
    file.playlist_or_create(LIKED_PLAYLIST);
    let names: Vec<String> = file.summaries().into_iter().map(|s| s.name).collect();
    assert_eq!(names, [LIKED_PLAYLIST, "Late", "Early"]);
  }
}
