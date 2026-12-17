//! The link overlay and the pairing of `m` on a combined-search result. `m` on a result opens
//! the overlay: the copy goes to the track waiting in the Player, the track playing now, or a
//! library track, as `spotatui cross match` sets it. The "Pair" row marks the result instead, and
//! `m` on a result of another site then saves both as one track. Every write goes through the
//! core link functions, which the command line also uses.

use super::*;
use crate::core::cross_playlists::link::{self as link, Linked, PairSide, PlayingTrack};
use crate::core::cross_playlists::{
  candidate_site_for_uri, entry_with_copy, library, store, CandidateSite,
};
use crate::core::pending_match as pending;
use chrono::Utc;

/// What choosing a row of the overlay does.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkAction {
  /// The track the Player is waiting to match.
  Waiting,
  /// The track that plays now.
  Playing(PlayingTrack),
  /// Marks the result, so `m` on a result of another site pairs them.
  Pair,
  /// A library track, by its key.
  Library(String),
}

/// One row of the overlay: its text and what choosing it does.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkRow {
  pub label: String,
  pub action: LinkAction,
}

/// The open overlay: the result being linked, the rows it offers, the typed filter and the
/// highlighted row.
#[derive(Clone, Debug)]
pub struct LinkOverlay {
  pub result: TrackInfo,
  pub rows: Vec<LinkRow>,
  pub filter: String,
  pub cursor: usize,
}

impl LinkOverlay {
  /// The site the result's copy is on, from its URI.
  pub fn site(&self) -> Option<CandidateSite> {
    self.result.uri.as_deref().and_then(candidate_site_for_uri)
  }
}

/// The side of a pair a result makes: its artist, title, length and copy.
fn pair_side(track: &TrackInfo) -> Option<PairSide> {
  let uri = track.uri.clone()?;
  Some(PairSide {
    artist: track.artists.join(", "),
    title: track.name.clone(),
    duration_ms: (track.duration_ms > 0).then_some(track.duration_ms),
    site: candidate_site_for_uri(&uri)?,
    uri,
  })
}

/// The label of a library track's row: `artist — title · BC,YT · playlists`.
fn library_label(track: &library::LibraryTrack) -> String {
  let sites: Vec<&str> = track.sites.iter().map(|s| library::site_code(*s)).collect();
  format!(
    "{} — {} · {} · {}",
    track.artist,
    track.title,
    sites.join(","),
    track.playlists.join(", ")
  )
}

/// Writes one link to the cross file (and the pending file for the Player's match).
fn write_link(action: LinkAction, site: CandidateSite, uri: &str) -> anyhow::Result<Linked> {
  let path = store::default_path()?;
  match action {
    LinkAction::Waiting => {
      let pending_path = pending::path().ok_or_else(|| anyhow::anyhow!("no state folder"))?;
      link::link_waiting_copy(&path, &pending_path, Utc::now(), site, uri)
    }
    LinkAction::Playing(playing) => link::link_playing_copy(&path, &playing, site, uri),
    LinkAction::Library(key) => link::link_library_copy(&path, &key, site, uri),
    LinkAction::Pair => Err(anyhow::anyhow!("pairing is not a copy link")),
  }
}

impl App {
  pub(crate) fn link_overlay(&self) -> Option<&LinkOverlay> {
    self.link_overlay.as_ref()
  }

  /// The mark a result of the combined search carries as its row marker: `◆` when it is the
  /// marked result, `⇄` when its copy is a library track's copy, else a space.
  pub(crate) fn multi_search_row_marker(&self, uri: &str) -> char {
    if self
      .multi_search_pending_mark
      .as_ref()
      .and_then(|track| track.uri.as_deref())
      == Some(uri)
    {
      '◆'
    } else if self.copy_in_library(uri) {
      '⇄'
    } else {
      ' '
    }
  }

  /// The overlay's rows for its filter: the rows whose text contains it (ignoring case).
  pub(crate) fn link_overlay_rows(&self) -> Vec<LinkRow> {
    let Some(overlay) = self.link_overlay.as_ref() else {
      return Vec::new();
    };
    let wanted = overlay.filter.trim().to_lowercase();
    overlay
      .rows
      .iter()
      .filter(|row| wanted.is_empty() || row.label.to_lowercase().contains(&wanted))
      .cloned()
      .collect()
  }

  /// Whether the overlay's filter is empty, so `j` and `k` move the highlight instead of typing.
  pub(crate) fn link_overlay_filter_is_empty(&self) -> bool {
    self
      .link_overlay
      .as_ref()
      .is_none_or(|overlay| overlay.filter.is_empty())
  }

  pub(crate) fn close_link_overlay(&mut self) {
    self.link_overlay = None;
  }

  /// Types into the overlay's filter; the highlight goes back to the first row.
  pub(crate) fn link_overlay_type(&mut self, c: char) {
    if let Some(overlay) = self.link_overlay.as_mut() {
      overlay.filter.push(c);
      overlay.cursor = 0;
    }
  }

  pub(crate) fn link_overlay_backspace(&mut self) {
    if let Some(overlay) = self.link_overlay.as_mut() {
      overlay.filter.pop();
      overlay.cursor = 0;
    }
  }

  /// Moves the highlight by `delta` rows of the rows the overlay shows.
  pub(crate) fn link_overlay_move(&mut self, delta: isize) {
    let len = self.link_overlay_rows().len();
    if let Some(overlay) = self.link_overlay.as_mut() {
      if len == 0 {
        return;
      }
      let next = overlay.cursor as isize + delta;
      overlay.cursor = next.clamp(0, len as isize - 1) as usize;
    }
  }

  /// `m` on a combined-search result. A marked result of another site pairs with it; the marked
  /// result again takes the mark away; anything else opens the link overlay on it.
  pub(crate) fn multi_search_mark(&mut self, track: &TrackInfo) {
    let Some(uri) = track.uri.clone() else {
      return;
    };
    let Some(site) = candidate_site_for_uri(&uri) else {
      self.set_status_message("This result has no copy to link", 3);
      return;
    };
    match self.multi_search_pending_mark.clone() {
      Some(marked) if marked.uri.as_deref() == Some(uri.as_str()) => {
        self.multi_search_pending_mark = None;
        self.set_status_message("Mark removed", 3);
      }
      Some(marked) if marked.uri.as_deref().and_then(candidate_site_for_uri) != Some(site) => {
        self.multi_search_pending_mark = None;
        self.pair_results(&marked, track);
      }
      _ => self.open_link_overlay(track),
    }
  }

  /// Opens the overlay on `track`, with the rows that exist now: the Player's waiting match, the
  /// playing track, the pair row, and every library track.
  fn open_link_overlay(&mut self, track: &TrackInfo) {
    let mut rows = Vec::new();
    if let Some(waiting) = pending::path().and_then(|path| pending::load(&path).ok().flatten()) {
      if pending::is_fresh(&waiting, Utc::now()) {
        rows.push(LinkRow {
          label: format!(
            "⏳ Waiting in the Player: {} — {}",
            waiting.artist, waiting.title
          ),
          action: LinkAction::Waiting,
        });
      }
    }
    if let Some(playing) = self.queue_now_track() {
      let playing = PlayingTrack {
        artist: playing.artists.join(", "),
        title: playing.name.clone(),
        duration_ms: (playing.duration_ms > 0).then_some(playing.duration_ms),
        copy_uri: playing.uri.clone(),
      };
      rows.push(LinkRow {
        label: format!("▶ Playing now: {} — {}", playing.artist, playing.title),
        action: LinkAction::Playing(playing),
      });
    }
    rows.push(LinkRow {
      label: "⇄ Pair with another result (press m on it)".to_string(),
      action: LinkAction::Pair,
    });
    if let Ok(file) = store::default_path().and_then(|path| store::load(&path)) {
      for library_track in library::library_tracks(&file) {
        rows.push(LinkRow {
          label: library_label(&library_track),
          action: LinkAction::Library(library_track.key.clone()),
        });
      }
    }
    self.link_overlay = Some(LinkOverlay {
      result: track.clone(),
      rows,
      filter: String::new(),
      cursor: 0,
    });
  }

  /// Enter in the overlay: the highlighted row links the result, or marks it for pairing. The
  /// overlay closes either way; the status names what happened or why it failed.
  pub(crate) fn confirm_link_overlay(&mut self) {
    let rows = self.link_overlay_rows();
    let Some(overlay) = self.link_overlay.take() else {
      return;
    };
    let Some(row) = rows.get(overlay.cursor).cloned() else {
      self.link_overlay = Some(overlay);
      return;
    };
    let Some(site) = overlay.site() else {
      return;
    };
    let uri = overlay.result.uri.clone().unwrap_or_default();
    if row.action == LinkAction::Pair {
      let name = overlay.result.name.clone();
      self.multi_search_pending_mark = Some(overlay.result);
      self.set_status_message(
        format!("Marked {name} — press m on a result of another site"),
        4,
      );
      return;
    }
    match write_link(row.action, site, &uri) {
      Ok(linked) => {
        self.after_cross_write();
        let note = if linked.added_to_inbox {
          " (added to Inbox first)"
        } else {
          ""
        };
        self.set_status_message(
          format!(
            "Linked {} copy to {} — {}{note}",
            crate::core::pending_match::site_name(linked.site),
            linked.artist,
            linked.title
          ),
          4,
        );
      }
      Err(error) => {
        self.set_error_status_message(format!("Cannot link: {error:#}"), 5);
      }
    }
  }

  /// Joins two results of different sites as one track, and reports it.
  fn pair_results(&mut self, first: &TrackInfo, second: &TrackInfo) {
    let (Some(a), Some(b)) = (pair_side(first), pair_side(second)) else {
      self.set_error_status_message("Cannot pair: a result has no copy", 4);
      return;
    };
    let result = store::default_path().and_then(|path| link::pair_copies(&path, &a, &b));
    match result {
      Ok(paired) => {
        self.after_cross_write();
        let note = if paired.joined_existing {
          " (joined its library track)"
        } else {
          " (added to Inbox)"
        };
        self.set_status_message(
          format!(
            "Paired {} and {} copies: {} — {}{note}",
            crate::core::pending_match::site_name(a.site),
            crate::core::pending_match::site_name(b.site),
            paired.artist,
            paired.title
          ),
          4,
        );
      }
      Err(error) => self.set_error_status_message(format!("Cannot pair: {error:#}"), 5),
    }
  }

  /// Re-reads the cross file after a write, so the Player's Copies row and the Search marks show
  /// the new copy at once rather than on the next file-change check.
  fn after_cross_write(&mut self) {
    self.cross_file_stamp = None;
    self.refresh_cross_file_cache();
    self.refresh_home_playlists();
  }

  /// Whether a library track already holds `uri` as one of its copies.
  pub(crate) fn copy_in_library(&self, uri: &str) -> bool {
    entry_with_copy(self.cross_file(), uri).is_some()
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{CandidateSite as Site, CrossEntry, CrossFile, CrossPlaylist};
  use crate::core::pending_match::PendingMatch;
  use chrono::Utc;

  fn result(name: &str, uri: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(uri.to_string()),
      name: name.to_string(),
      artists: vec![".Vril".to_string()],
      album: String::new(),
      duration_ms: 185_000,
      id: None,
      album_id: None,
      artist_refs: vec![],
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    }
  }

  /// An app whose cross file and pending match live in `dir`.
  fn app_in(dir: &tempfile::TempDir) -> App {
    store::set_test_path(dir.path().join("cross_playlists.yml"));
    crate::core::pending_match::set_test_path(dir.path().join("pending_match.json"));
    App::default()
  }

  fn write_cross(lists: Vec<(&str, Vec<CrossEntry>)>) {
    let file = CrossFile {
      playlists: lists
        .into_iter()
        .map(|(name, entries)| CrossPlaylist {
          name: name.into(),
          offline: false,
          entries,
        })
        .collect(),
      ..Default::default()
    };
    store::save(&store::default_path().unwrap(), &file).unwrap();
  }

  fn song(artist: &str, title: &str, copy: Option<(Site, &str)>) -> CrossEntry {
    let mut entry = CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(185_000),
      added: String::new(),
      candidates: Default::default(),
      local_path: None,
    };
    if let Some((site, uri)) = copy {
      entry.candidates.set(
        site,
        crate::core::cross_playlists::Candidate {
          uri: uri.into(),
          verified: true,
          streamable: None,
        },
      );
    }
    entry
  }

  fn cross_copy(list: &str, index: usize, site: Site) -> Option<String> {
    let file = store::load(&store::default_path().unwrap()).unwrap();
    file
      .playlist(list)?
      .entries
      .get(index)?
      .candidates
      .get(site)
      .map(|c| c.uri.clone())
  }

  fn row_index(app: &App, prefix: &str) -> usize {
    app
      .link_overlay_rows()
      .iter()
      .position(|row| row.label.starts_with(prefix))
      .unwrap_or_else(|| panic!("no row starting with {prefix}"))
  }

  /// Opens the overlay on `track`, moves to the row starting with `prefix` and chooses it.
  fn link_from_overlay(app: &mut App, track: &TrackInfo, prefix: &str) {
    app.multi_search_mark(track);
    let index = row_index(app, prefix);
    app.link_overlay.as_mut().unwrap().cursor = index;
    app.confirm_link_overlay();
  }

  #[test]
  fn m_opens_the_overlay_with_a_pair_row_and_the_library_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![(
      "Late",
      vec![song(
        "Lone",
        "Airglow",
        Some((Site::SoundCloud, "soundcloud:lone/airglow")),
      )],
    )]);
    app.multi_search_mark(&result("Miami Mall Incident", "youtube:abc123def45"));
    let labels: Vec<String> = app
      .link_overlay_rows()
      .iter()
      .map(|row| row.label.clone())
      .collect();
    assert!(labels
      .iter()
      .any(|l| l.starts_with("⇄ Pair with another result")));
    assert!(labels.iter().any(|l| l == "Lone — Airglow · SC · Late"));
  }

  #[test]
  fn choosing_a_library_track_writes_the_copy_into_its_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![
      ("Late", vec![song("Lone", "Airglow", None)]),
      ("Liked", vec![song("Lone", "Airglow", None)]),
    ]);
    let track = result("Airglow", "youtube:abc123def45");
    link_from_overlay(&mut app, &track, "Lone — Airglow");
    assert!(app.link_overlay().is_none());
    assert_eq!(
      cross_copy("Late", 0, Site::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert_eq!(
      cross_copy("Liked", 0, Site::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert!(app.copy_in_library("youtube:abc123def45"));
  }

  #[test]
  fn choosing_the_waiting_track_sets_its_copy_and_clears_the_waiting_match() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![(
      "Late",
      vec![song(
        "Lone",
        "Airglow",
        Some((Site::SoundCloud, "soundcloud:lone/airglow")),
      )],
    )]);
    let pending_path = crate::core::pending_match::path().unwrap();
    crate::core::pending_match::save(
      &pending_path,
      &PendingMatch {
        artist: "Lone".into(),
        title: "Airglow".into(),
        duration_ms: None,
        uri: Some("soundcloud:lone/airglow".into()),
        site: "youtube".into(),
        created_at: Utc::now(),
      },
    )
    .unwrap();
    let track = result("Airglow", "youtube:abc123def45");
    link_from_overlay(&mut app, &track, "⏳ Waiting");
    assert_eq!(
      cross_copy("Late", 0, Site::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert!(crate::core::pending_match::load(&pending_path)
      .unwrap()
      .is_none());
    assert!(app
      .status_message()
      .unwrap_or_default()
      .contains("Linked YouTube Music copy to Lone — Airglow"));
  }

  #[test]
  fn a_waiting_match_for_another_site_is_refused_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![("Late", vec![song("Lone", "Airglow", None)])]);
    let pending_path = crate::core::pending_match::path().unwrap();
    crate::core::pending_match::save(
      &pending_path,
      &PendingMatch {
        artist: "Lone".into(),
        title: "Airglow".into(),
        duration_ms: None,
        uri: None,
        site: "soundcloud".into(),
        created_at: Utc::now(),
      },
    )
    .unwrap();
    let track = result("Airglow", "youtube:abc123def45");
    link_from_overlay(&mut app, &track, "⏳ Waiting");
    assert_eq!(cross_copy("Late", 0, Site::YouTube), None);
    assert!(crate::core::pending_match::load(&pending_path)
      .unwrap()
      .is_some());
  }

  #[cfg(feature = "streaming")]
  #[test]
  fn choosing_the_playing_track_sets_its_copy_and_keeps_an_unlisted_one_in_the_inbox() {
    use crate::infra::queue::QueueNowPlaying;
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![("Late", vec![])]);
    let mut playing = result("Airglow", "soundcloud:lone/airglow");
    playing.artists = vec!["Lone".to_string()];
    app.queue_now = Some(QueueNowPlaying::Spotify { track: playing });
    let track = result("Airglow", "youtube:abc123def45");
    link_from_overlay(&mut app, &track, "▶ Playing now");
    assert_eq!(
      cross_copy("Inbox", 0, Site::SoundCloud).as_deref(),
      Some("soundcloud:lone/airglow")
    );
    assert_eq!(
      cross_copy("Inbox", 0, Site::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
  }

  #[test]
  fn pairing_two_unlisted_results_makes_one_inbox_entry_with_both_copies() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![]);
    link_from_overlay(
      &mut app,
      &result("Airglow", "soundcloud:lone/airglow"),
      "⇄ Pair",
    );
    app.multi_search_mark(&result("Airglow", "youtube:abc123def45"));
    assert_eq!(
      cross_copy("Inbox", 0, Site::SoundCloud).as_deref(),
      Some("soundcloud:lone/airglow")
    );
    assert_eq!(
      cross_copy("Inbox", 0, Site::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert!(app.multi_search_pending_mark.is_none());
  }

  #[test]
  fn pairing_with_a_library_track_makes_the_other_result_its_copy() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![(
      "Late",
      vec![song(
        "Lone",
        "Airglow",
        Some((Site::SoundCloud, "soundcloud:lone/airglow")),
      )],
    )]);
    link_from_overlay(
      &mut app,
      &result("Airglow", "soundcloud:lone/airglow"),
      "⇄ Pair",
    );
    app.multi_search_mark(&result("Airglow", "youtube:abc123def45"));
    assert_eq!(
      cross_copy("Late", 0, Site::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert!(store::load(&store::default_path().unwrap())
      .unwrap()
      .playlist("Inbox")
      .is_none());
  }

  #[test]
  fn marking_the_marked_result_again_unmarks_it_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![]);
    let track = result("Airglow", "soundcloud:lone/airglow");
    link_from_overlay(&mut app, &track, "⇄ Pair");
    assert_eq!(app.multi_search_row_marker("soundcloud:lone/airglow"), '◆');
    app.multi_search_mark(&track);
    assert_ne!(app.multi_search_row_marker("soundcloud:lone/airglow"), '◆');
    assert!(store::load(&store::default_path().unwrap())
      .unwrap()
      .playlist("Inbox")
      .is_none());
  }

  #[test]
  fn choosing_the_pair_row_marks_the_result_for_the_next_m() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![]);
    let track = result("Airglow", "soundcloud:lone/airglow");
    link_from_overlay(&mut app, &track, "⇄ Pair");
    assert_eq!(app.multi_search_row_marker("soundcloud:lone/airglow"), '◆');
    assert!(app.link_overlay().is_none());
  }

  #[test]
  fn the_overlay_filter_narrows_the_rows_and_the_cursor_stays_in_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_in(&dir);
    write_cross(vec![(
      "Late",
      vec![
        song("Lone", "Airglow", None),
        song("Kygo", "Firestone", None),
      ],
    )]);
    app.multi_search_mark(&result("Airglow", "youtube:abc123def45"));
    for c in "fire".chars() {
      app.link_overlay_type(c);
    }
    assert_eq!(app.link_overlay_rows().len(), 1);
    app.link_overlay_move(5);
    assert_eq!(app.link_overlay().unwrap().cursor, 0);
    app.close_link_overlay();
    assert!(app.link_overlay().is_none());
  }
}
