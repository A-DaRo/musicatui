//! The Save overlay: `P` on a track puts it in a Playlist. The overlay lists the Playlists
//! with their counts, filters them as the name is typed, and offers to create one. Enter writes
//! the entry at once; the copies on the other platforms are then looked up in the background.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use super::*;
use crate::core::cross_playlists::{
  store, Candidate, CandidateSite, CrossEntry, CrossFile, CrossPlaylist, CrossPlaylistSummary,
};

/// The sites an entry can carry a copy on, in the order the overlay checks them.
const SITES: [CandidateSite; 3] = [
  CandidateSite::Bandcamp,
  CandidateSite::YouTube,
  CandidateSite::SoundCloud,
];

/// One row of the overlay's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveChoice {
  /// An existing Playlist, with its entry count.
  Existing { name: String, entries: usize },
  /// "Create new playlist" with the typed name.
  Create(String),
}

impl SaveChoice {
  /// The Playlist the choice writes to.
  pub fn name(&self) -> &str {
    match self {
      SaveChoice::Existing { name, .. } | SaveChoice::Create(name) => name,
    }
  }
}

/// The rows for `filter`: the Playlists whose name contains it (ignoring case), then a create
/// row when the filter is not empty and names no Playlist exactly.
pub fn save_choices(playlists: &[CrossPlaylistSummary], filter: &str) -> Vec<SaveChoice> {
  let wanted = filter.trim().to_lowercase();
  let mut choices: Vec<SaveChoice> = playlists
    .iter()
    .filter(|list| wanted.is_empty() || list.name.to_lowercase().contains(&wanted))
    .map(|list| SaveChoice::Existing {
      name: list.name.clone(),
      entries: list.entries,
    })
    .collect();
  let exact = playlists
    .iter()
    .any(|list| list.name.to_lowercase() == wanted);
  if !wanted.is_empty() && !exact {
    choices.push(SaveChoice::Create(filter.trim().to_string()));
  }
  choices
}

/// Adds `entry` to `list`: its copies are set on the entry already there for the same
/// recording, or it is appended with `added` as its date.
pub fn merge_entry(list: &mut CrossPlaylist, entry: &CrossEntry, added: &str) {
  let index = match list.find_same_track(&entry.artist, &entry.title) {
    Some(index) => index,
    None => {
      list.entries.push(CrossEntry {
        artist: entry.artist.clone(),
        title: entry.title.clone(),
        duration_ms: entry.duration_ms,
        added: added.to_string(),
        candidates: Default::default(),
        local_path: None,
      });
      list.entries.len() - 1
    }
  };
  let target = &mut list.entries[index];
  if target.duration_ms.is_none() {
    target.duration_ms = entry.duration_ms;
  }
  for site in SITES {
    if let Some(candidate) = entry.candidates.get(site) {
      target.candidates.set(site, candidate.clone());
    }
  }
}

/// Whether an entry lacks a copy on at least one platform, so a copy lookup can find one.
pub fn lacks_a_copy(entry: &CrossEntry) -> bool {
  SITES
    .iter()
    .any(|site| entry.candidates.get(*site).is_none())
}

/// The copy of a track that is playing or was picked: a verified candidate on its platform.
pub fn entry_for_copy(
  artist: &str,
  title: &str,
  duration_ms: Option<u64>,
  uri: &str,
) -> Option<CrossEntry> {
  let site = crate::core::cross_playlists::candidate_site_for_uri(uri)?;
  let mut candidates = crate::core::cross_playlists::Candidates::default();
  candidates.set(
    site,
    Candidate {
      uri: uri.to_string(),
      verified: true,
      streamable: None,
      evidence: None,
    },
  );
  Some(CrossEntry {
    artist: artist.to_string(),
    title: title.to_string(),
    duration_ms,
    added: String::new(),
    candidates,
    local_path: None,
  })
}

/// The open overlay: the entry being saved, the typed filter and the highlighted row.
#[derive(Clone, Debug)]
pub struct SaveOverlay {
  pub entry: CrossEntry,
  pub filter: String,
  pub cursor: usize,
}

/// Current stage of a background cross-link job, shown in the bottom row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CrossLookupStage {
  #[default]
  Queued,
  ReadingMetadata,
  CheckingMusicBrainz,
  SearchingSite(CandidateSite),
  Fingerprinting(CandidateSite),
  Saving,
}

impl CrossLookupStage {
  pub fn label(&self) -> &'static str {
    match self {
      CrossLookupStage::Queued => "queued",
      CrossLookupStage::ReadingMetadata => "reading metadata & links",
      CrossLookupStage::CheckingMusicBrainz => "checking MusicBrainz",
      CrossLookupStage::SearchingSite(CandidateSite::Bandcamp) => "searching Bandcamp",
      CrossLookupStage::SearchingSite(CandidateSite::YouTube) => "searching YouTube",
      CrossLookupStage::SearchingSite(CandidateSite::SoundCloud) => "searching SoundCloud",
      CrossLookupStage::Fingerprinting(CandidateSite::Bandcamp) => "fingerprinting Bandcamp",
      CrossLookupStage::Fingerprinting(CandidateSite::YouTube) => "fingerprinting YouTube",
      CrossLookupStage::Fingerprinting(CandidateSite::SoundCloud) => "fingerprinting SoundCloud",
      CrossLookupStage::Saving => "saving links",
    }
  }
}

/// A background lookup of the copies of one entry in one playlist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyLookup {
  pub playlist: String,
  pub artist: String,
  pub title: String,
  pub stage: CrossLookupStage,
  pub done_steps: u8,
  pub total_steps: u8,
}

impl CopyLookup {
  pub fn new(playlist: String, artist: String, title: String) -> Self {
    Self {
      playlist,
      artist,
      title,
      stage: CrossLookupStage::Queued,
      done_steps: 0,
      total_steps: 0,
    }
  }
}

impl App {
  pub(crate) fn save_overlay(&self) -> Option<&SaveOverlay> {
    self.save_overlay.as_ref()
  }

  /// The rows the overlay shows for its current filter.
  pub(crate) fn save_overlay_choices(&self) -> Vec<SaveChoice> {
    match &self.save_overlay {
      Some(overlay) => save_choices(self.cross_playlists(), &overlay.filter),
      None => Vec::new(),
    }
  }

  /// Opens the overlay on `entry`.
  pub(crate) fn open_save_overlay(&mut self, entry: CrossEntry) {
    self.save_overlay = Some(SaveOverlay {
      entry,
      filter: String::new(),
      cursor: 0,
    });
  }

  /// `P` on the startup screen: the track playing now, when the native queue plays one.
  pub(crate) fn open_save_overlay_for_now_playing(&mut self) {
    match self.now_playing_copy_entry() {
      Some(entry) => self.open_save_overlay(entry),
      None => self.set_status_message("Nothing to save: no track is playing", 3),
    }
  }

  /// `P` on Playlist Detail: the entry at `index`, with every copy it has.
  pub(crate) fn open_save_overlay_from_detail(&mut self, index: usize) {
    let Some(entry) = self
      .playlist_detail()
      .and_then(|detail| detail.entries.get(index).cloned())
    else {
      return;
    };
    self.open_save_overlay(entry);
  }

  /// `P` on a combined-search track: the track with its copy on the source it came from.
  pub(crate) fn open_save_overlay_for_track(&mut self, track: &TrackInfo) {
    let entry = track.uri.as_deref().and_then(|uri| {
      entry_for_copy(
        &track.artists.join(", "),
        &track.name,
        (track.duration_ms > 0).then_some(track.duration_ms),
        uri,
      )
    });
    match entry {
      Some(entry) => self.open_save_overlay(entry),
      None => self.set_status_message("Nothing to save: this track has no source copy", 3),
    }
  }

  pub(crate) fn close_save_overlay(&mut self) {
    self.save_overlay = None;
  }

  /// Types into the overlay's filter; the cursor goes back to the first row.
  pub(crate) fn save_overlay_type(&mut self, c: char) {
    if let Some(overlay) = self.save_overlay.as_mut() {
      overlay.filter.push(c);
      overlay.cursor = 0;
    }
  }

  pub(crate) fn save_overlay_backspace(&mut self) {
    if let Some(overlay) = self.save_overlay.as_mut() {
      overlay.filter.pop();
      overlay.cursor = 0;
    }
  }

  /// Moves the highlight by `delta` rows, within the rows the overlay shows.
  pub(crate) fn save_overlay_move(&mut self, delta: isize) {
    let len = self.save_overlay_choices().len();
    if let Some(overlay) = self.save_overlay.as_mut() {
      if len == 0 {
        return;
      }
      let next = overlay.cursor as isize + delta;
      overlay.cursor = next.clamp(0, len as isize - 1) as usize;
    }
  }

  /// Enter in the overlay: writes the entry to the highlighted Playlist (creating it when that
  /// is the create row), then starts the lookup of the copies the entry lacks. A failed write
  /// keeps the overlay open.
  pub(crate) fn confirm_save_overlay(&mut self) {
    let choices = self.save_overlay_choices();
    let Some(overlay) = self.save_overlay.as_ref() else {
      return;
    };
    let Some(choice) = choices.get(overlay.cursor).cloned() else {
      return;
    };
    let entry = overlay.entry.clone();
    let name = choice.name().to_string();
    if let Err(error) = self.save_entry_to_playlist(&name, &entry) {
      self.set_error_status_message(format!("Cannot save: {error:#}"), 6);
      return;
    }
    self.save_overlay = None;
    self.set_status_message(
      format!("Saved {} - {} to \"{name}\"", entry.artist, entry.title),
      4,
    );
    self.reload_home_playlists();
    if self.user_config.behavior.auto_cross_link {
      self.start_copy_lookups(&name, &entry);
    }
    self.offline_entry_added(&name);
  }

  /// Writes `entry` into playlist `name` in the cross playlists file, creating the playlist when
  /// it is missing. The Save overlay and the Playlist Detail keys share this write.
  pub(crate) fn save_entry_to_playlist(
    &self,
    name: &str,
    entry: &CrossEntry,
  ) -> anyhow::Result<()> {
    let path = store::default_path()?;
    let added = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    store::update(&path, |file: &mut CrossFile| {
      merge_entry(file.playlist_or_create(name), entry, &added);
      Ok(())
    })
  }

  /// Starts the background lookup of the copies `entry` lacks in playlist `playlist`, unless one
  /// is already running for it. Returns whether a lookup was started.
  pub(crate) fn start_copy_lookups(&mut self, playlist: &str, entry: &CrossEntry) -> bool {
    if !lacks_a_copy(entry) || self.copy_lookup_pending(playlist, &entry.artist, &entry.title) {
      return false;
    }
    let lookup = CopyLookup::new(
      playlist.to_string(),
      entry.artist.clone(),
      entry.title.clone(),
    );
    self.copy_lookups.push(lookup.clone());
    self.dispatch(IoEvent::FillCrossCopies {
      playlist: lookup.playlist,
      artist: lookup.artist,
      title: lookup.title,
      duration_ms: entry.duration_ms,
    });
    true
  }

  /// Whether any copy lookup is running in playlist `playlist`.
  pub(crate) fn copy_lookups_running_in(&self, playlist: &str) -> bool {
    self
      .copy_lookups
      .iter()
      .any(|lookup| lookup.playlist == playlist)
  }

  /// The track playing now as an entry with its copy, when the native queue plays one that has
  /// a cross-playlist copy.
  pub(crate) fn now_playing_copy_entry(&self) -> Option<CrossEntry> {
    self.queue_now_track().and_then(|track| {
      let uri = track.uri.as_deref()?;
      entry_for_copy(
        &track.artists.join(", "),
        &track.name,
        (track.duration_ms > 0).then_some(track.duration_ms),
        uri,
      )
    })
  }

  /// Updates the active stage of a running copy lookup so the bottom row stays responsive.
  pub(crate) fn set_copy_lookup_stage(
    &mut self,
    playlist: &str,
    artist: &str,
    title: &str,
    stage: CrossLookupStage,
    done_steps: u8,
    total_steps: u8,
  ) {
    if let Some(lookup) = self
      .copy_lookups
      .iter_mut()
      .find(|l| l.playlist == playlist && l.artist == artist && l.title == title)
    {
      lookup.stage = stage;
      lookup.done_steps = done_steps;
      lookup.total_steps = total_steps;
      self.note_display_changes();
    }
  }

  /// Formats the active cross-link job(s) for the bottom row, or `None` when idle.
  pub(crate) fn cross_link_progress_line(&self) -> Option<String> {
    let first = self.copy_lookups.first()?;
    let step = if first.total_steps > 0 {
      format!(" ({}/{})", first.done_steps, first.total_steps)
    } else {
      String::new()
    };
    if self.copy_lookups.len() == 1 {
      Some(format!(
        "⟳ Cross-linking \"{}\": {}{step}",
        first.title,
        first.stage.label()
      ))
    } else {
      Some(format!(
        "⟳ Cross-linking {} tracks — \"{}\": {}{step}",
        self.copy_lookups.len(),
        first.title,
        first.stage.label()
      ))
    }
  }

  /// Whether the copies of this entry are being looked up.
  pub(crate) fn copy_lookup_pending(&self, playlist: &str, artist: &str, title: &str) -> bool {
    self
      .copy_lookups
      .iter()
      .any(|lookup| lookup.playlist == playlist && lookup.artist == artist && lookup.title == title)
  }

  /// The lookup of one entry has ended (found or not): its mark goes, and an open detail
  /// screen for that playlist reloads what the file now holds.
  pub(crate) fn finish_copy_lookup(&mut self, playlist: &str, artist: &str, title: &str) {
    self.copy_lookups.retain(|lookup| {
      !(lookup.playlist == playlist && lookup.artist == artist && lookup.title == title)
    });
    let open_here = self
      .playlist_detail()
      .is_some_and(|detail| detail.name == playlist);
    if open_here {
      self.reload_playlist_detail_keeping_cursor(playlist);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn summary(name: &str, entries: usize) -> CrossPlaylistSummary {
    CrossPlaylistSummary {
      name: name.into(),
      entries,
      copies: Default::default(),
      offline: false,
      offline_bytes: 0,
    }
  }

  #[test]
  fn an_empty_filter_lists_every_playlist_and_no_create_row() {
    let choices = save_choices(&[summary("Inbox", 2), summary("Late", 0)], "");
    assert_eq!(choices.len(), 2);
    assert!(matches!(choices[0], SaveChoice::Existing { .. }));
  }

  #[test]
  fn a_filter_narrows_the_list_and_offers_a_new_name_when_none_matches_exactly() {
    let choices = save_choices(&[summary("Inbox", 2), summary("Late", 0)], "lat");
    assert_eq!(choices[0].name(), "Late");
    assert_eq!(choices[1], SaveChoice::Create("lat".into()));
  }

  #[test]
  fn an_exact_name_match_is_not_offered_as_a_new_playlist() {
    let choices = save_choices(&[summary("Inbox", 2)], "inbox");
    assert_eq!(choices.len(), 1);
    assert!(matches!(choices[0], SaveChoice::Existing { .. }));
  }

  #[test]
  fn merging_an_entry_adds_it_once_and_keeps_the_copies_it_had() {
    let mut list = CrossPlaylist {
      name: "Inbox".into(),
      entries: vec![],
      offline: false,
    };
    let mut first = entry_for_copy("A", "One", Some(200_000), "youtube:yyyyyyyyyyy").unwrap();
    merge_entry(&mut list, &first, "2026-12-14T10:00:00Z");
    first.candidates = Default::default();
    first.candidates.set(
      CandidateSite::SoundCloud,
      Candidate {
        uri: "soundcloud:x".into(),
        verified: false,
        streamable: None,
        evidence: None,
      },
    );
    merge_entry(&mut list, &first, "2026-12-14T11:00:00Z");
    assert_eq!(list.entries.len(), 1);
    let kept = &list.entries[0];
    assert_eq!(kept.added, "2026-12-14T10:00:00Z");
    assert!(kept.candidates.youtube.is_some());
    assert!(kept.candidates.soundcloud.is_some());
  }

  #[test]
  fn the_overlay_cursor_stays_within_the_rows() {
    let mut app = App::default();
    app.open_save_overlay(entry_for_copy("A", "One", None, "youtube:yyyyyyyyyyy").unwrap());
    app.save_overlay_move(5);
    assert_eq!(app.save_overlay().unwrap().cursor, 0);
    app.save_overlay_type('n');
    app.save_overlay_type('e');
    app.save_overlay_move(9);
    assert_eq!(app.save_overlay().unwrap().cursor, 0);
    app.close_save_overlay();
    assert!(app.save_overlay().is_none());
  }
}
