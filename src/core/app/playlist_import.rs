//! Importing a playlist: `I` on the Playlists view opens a prompt that takes a playlist address,
//! or a pick from the playlists of the signed-in accounts. The tracks are listed in the
//! background, then copied into a new cross playlist. The copies on the other platforms are
//! looked up afterwards by the same re-scan the `x` key runs.

use super::*;
use crate::core::cross_playlists::{store, CrossEntry, CrossFile, CrossPlaylist};

/// The title and tracks one album, playlist or set lists. The title is empty when its page
/// gives none.
#[derive(Clone, Debug, PartialEq)]
pub struct CollectionListing {
  pub title: String,
  pub tracks: Vec<TrackInfo>,
}

/// The playlists the import picker offers, and the notes about accounts it could not read.
#[derive(Default)]
pub struct ImportPicker {
  /// Counts the requests, so a late answer for an older request is dropped.
  pub generation: u64,
  pub loading: bool,
  pub rows: Vec<SearchCollection>,
  pub notes: Vec<String>,
  /// Why the last Enter did not import: shown under the address line, cleared by typing.
  pub error: Option<String>,
}

/// Classifies the address typed into the import prompt. The result is the collection to list,
/// with an empty title: the listing gives the title.
pub(crate) fn classify_import_url(text: &str) -> Result<SearchCollection, String> {
  let typed = text.trim();
  let reject = || format!("not a playlist URL I can import: {typed}");
  let parsed = url::Url::parse(typed).map_err(|_| reject())?;
  if !matches!(parsed.scheme(), "http" | "https") {
    return Err(reject());
  }
  let host = parsed
    .host_str()
    .unwrap_or_default()
    .trim_start_matches("www.")
    .to_ascii_lowercase();
  let segments: Vec<String> = parsed
    .path_segments()
    .map(|segments| {
      segments
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect()
    })
    .unwrap_or_default();
  let collection = |site, url: String| SearchCollection {
    site,
    title: String::new(),
    artist: String::new(),
    track_count: None,
    url,
  };
  if host == "music.youtube.com" || host == "youtube.com" {
    if segments.as_slice() == ["playlist"] {
      let list = parsed
        .query_pairs()
        .find(|(key, _)| key == "list")
        .map(|(_, value)| value.into_owned())
        .filter(|id| is_plain_id(id))
        .ok_or_else(reject)?;
      return Ok(collection(
        SearchSite::YouTubeMusic,
        format!("https://music.youtube.com/playlist?list={list}"),
      ));
    }
    if host == "music.youtube.com" {
      if let [browse, id] = segments.as_slice() {
        if browse == "browse" && id.starts_with("MPREb_") && is_plain_id(id) {
          return Ok(collection(
            SearchSite::YouTubeMusic,
            format!("https://music.youtube.com/browse/{id}"),
          ));
        }
      }
    }
    return Err(reject());
  }
  if host == "soundcloud.com" || host == "m.soundcloud.com" {
    return match segments.as_slice() {
      [user, sets, name] if sets == "sets" && !user.is_empty() && !name.is_empty() => {
        Ok(collection(
          SearchSite::SoundCloud,
          format!("https://soundcloud.com/{user}/sets/{name}"),
        ))
      }
      [user, likes] if likes == "likes" => Ok(collection(
        SearchSite::SoundCloud,
        format!("https://soundcloud.com/{user}/likes"),
      )),
      _ => Err(reject()),
    };
  }
  if host == "bandcamp.com" {
    return Err(format!(
      "Bandcamp collection pages cannot be imported yet, paste an album address: {typed}"
    ));
  }
  if let Some(artist) = host.strip_suffix(".bandcamp.com") {
    if !artist.is_empty() {
      if let [album, name] = segments.as_slice() {
        if album == "album" && !name.is_empty() {
          return Ok(collection(
            SearchSite::Bandcamp,
            format!("https://{artist}.bandcamp.com/album/{name}"),
          ));
        }
      }
    }
  }
  Err(reject())
}

/// Whether an id is letters, digits, `-` and `_` only, so it is safe in a URL.
fn is_plain_id(id: &str) -> bool {
  !id.is_empty()
    && id
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The name an imported playlist takes: `wanted` when no playlist has it, else the first of
/// `wanted (2)`, `wanted (3)` and so on that is free. The comparison ignores case.
pub(crate) fn unique_playlist_name(taken: &[&str], wanted: &str) -> String {
  let wanted = wanted.trim();
  let free = |name: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(name));
  if free(wanted) {
    return wanted.to_string();
  }
  (2..)
    .map(|n| format!("{wanted} ({n})"))
    .find(|name| free(name))
    .unwrap_or_else(|| wanted.to_string())
}

/// The entries of an imported playlist: one per track, each carrying its own copy on the platform
/// the track came from. A track without a playable address is left out.
pub(crate) fn import_entries(tracks: &[TrackInfo], added: &str) -> Vec<CrossEntry> {
  tracks
    .iter()
    .filter_map(|track| {
      let uri = track.uri.as_deref()?;
      let artist = track.artists.join(", ");
      let duration = (track.duration_ms > 0).then_some(track.duration_ms);
      let mut entry = entry_for_copy(&artist, &track.name, duration, uri)?;
      entry.added = added.to_string();
      Some(entry)
    })
    .collect()
}

impl App {
  /// Opens the import prompt on the Playlists view, and loads the picker's playlists.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn begin_import_prompt(&mut self) {
    self.view.import_on_list = false;
    self.view.import_cursor = 0;
    self.import_picker.generation += 1;
    self.import_picker.loading = true;
    self.import_picker.rows.clear();
    self.import_picker.notes.clear();
    self.import_picker.error = None;
    #[cfg(feature = "youtube")]
    self.dispatch_without_spinner(IoEvent::GetImportPicker(self.import_picker.generation));
    #[cfg(not(feature = "youtube"))]
    {
      self.import_picker.loading = false;
      self
        .import_picker
        .notes
        .push("Importing playlists needs the YouTube sources".to_string());
    }
  }

  /// Stores the picker's playlists when they answer the current request.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn set_import_picker(
    &mut self,
    generation: u64,
    rows: Vec<SearchCollection>,
    notes: Vec<String>,
  ) {
    if generation != self.import_picker.generation {
      return;
    }
    self.import_picker.loading = false;
    self.import_picker.rows = rows;
    self.import_picker.notes = notes;
    self.view.import_cursor = 0;
  }

  /// The playlists the picker offers.
  pub(crate) fn import_picker(&self) -> &ImportPicker {
    &self.import_picker
  }

  /// Tab in the import prompt: moves focus between the address line and the picker list.
  pub(crate) fn toggle_import_focus(&mut self) {
    self.view.import_on_list = !self.view.import_on_list;
  }

  /// Up or Down in the picker list: moves its cursor, bounded by the list. `down` false moves up.
  pub(crate) fn move_import_cursor(&mut self, down: bool) {
    let last = self.import_picker.rows.len().saturating_sub(1);
    self.view.import_cursor = if down {
      (self.view.import_cursor + 1).min(last)
    } else {
      self.view.import_cursor.saturating_sub(1)
    };
  }

  /// Enter in the import prompt: the picked playlist when the list has focus, else the address
  /// typed. Returns whether the prompt closes. A refused address or an empty pick keeps it open,
  /// with the reason under the address line, so the reason stays visible.
  pub(crate) fn submit_import(&mut self, typed: &str, from_list: bool) -> bool {
    let collection = if from_list {
      match self
        .import_picker
        .rows
        .get(self.view.import_cursor)
        .cloned()
      {
        Some(collection) => collection,
        None => {
          self.set_import_error("Pick a playlist first".to_string());
          return false;
        }
      }
    } else {
      if typed.trim().is_empty() {
        self.set_import_error("Paste a playlist address, or Tab to your playlists".to_string());
        return false;
      }
      match classify_import_url(typed) {
        Ok(collection) => collection,
        Err(reason) => {
          self.set_import_error(reason);
          return false;
        }
      }
    };
    self.import_picker.error = None;
    self.start_import(collection);
    true
  }

  /// Shows why the import prompt did not import, under its address line.
  pub(crate) fn set_import_error(&mut self, reason: String) {
    self.import_picker.error = Some(reason);
  }

  /// Drops the import prompt's error line (typing clears it).
  pub(crate) fn clear_import_error(&mut self) {
    self.import_picker.error = None;
  }

  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  fn start_import(&mut self, collection: SearchCollection) {
    let name = if collection.title.trim().is_empty() {
      "playlist".to_string()
    } else {
      collection.title.clone()
    };
    self.set_status_message(format!("Importing {name}…"), 4);
    #[cfg(feature = "youtube")]
    self.dispatch_without_spinner(IoEvent::ImportPlaylist(collection));
    #[cfg(not(feature = "youtube"))]
    {
      let _ = collection;
      self.set_status_message("Importing playlists needs the YouTube sources", 4);
    }
  }

  /// Creates the playlist from a listing, then looks up the copies on the other platforms.
  /// `collection` names the source; its title is the fallback when the listing gives none.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn finish_import(
    &mut self,
    collection: SearchCollection,
    outcome: Result<CollectionListing, String>,
  ) {
    let listing = match outcome {
      Ok(listing) => listing,
      Err(reason) => {
        self.set_error_status_message(format!("Import failed: {reason}"), 6);
        return;
      }
    };
    if listing.tracks.is_empty() {
      self.set_error_status_message("Import failed: the playlist has no tracks", 6);
      return;
    }
    let title = [listing.title.trim(), collection.title.trim()]
      .into_iter()
      .find(|title| !title.is_empty())
      .unwrap_or("Imported playlist")
      .to_string();
    let added = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let entries = import_entries(&listing.tracks, &added);
    let count = entries.len();
    let path = match store::default_path() {
      Ok(path) => path,
      Err(error) => {
        self.set_error_status_message(format!("Import failed: {error:#}"), 6);
        return;
      }
    };
    let created = store::update(&path, |file: &mut CrossFile| {
      let taken: Vec<&str> = file
        .playlists
        .iter()
        .map(|list| list.name.as_str())
        .collect();
      let name = unique_playlist_name(&taken, &title);
      file.playlists.push(CrossPlaylist {
        name: name.clone(),
        entries: entries.clone(),
        offline: false,
      });
      Ok(name)
    });
    let name = match created {
      Ok(name) => name,
      Err(error) => {
        self.set_error_status_message(format!("Import failed: {error:#}"), 6);
        return;
      }
    };
    self.refresh_home_playlists();
    let Some(index) = self
      .cross_playlists()
      .iter()
      .position(|list| list.name == name)
    else {
      return;
    };
    self.view.home_cursor[0] = index;
    self.rescan_home_playlist(index);
    self.set_status_message(format!("Imported {count} tracks into {name}"), 4);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn accepted(text: &str) -> (SearchSite, String) {
    let collection = classify_import_url(text).unwrap_or_else(|e| panic!("{e}"));
    (collection.site, collection.url)
  }

  fn rejected(text: &str) -> String {
    classify_import_url(text).unwrap_err()
  }

  #[test]
  fn youtube_music_and_youtube_playlists_are_listed_from_their_list_id() {
    assert_eq!(
      accepted("https://music.youtube.com/playlist?list=OLAK5uy_abc-DEF&si=x"),
      (
        SearchSite::YouTubeMusic,
        "https://music.youtube.com/playlist?list=OLAK5uy_abc-DEF".to_string()
      )
    );
    assert_eq!(
      accepted("https://www.youtube.com/playlist?list=PLxyz123"),
      (
        SearchSite::YouTubeMusic,
        "https://music.youtube.com/playlist?list=PLxyz123".to_string()
      )
    );
  }

  #[test]
  fn a_youtube_music_album_page_is_kept_for_its_playlist_to_be_found() {
    assert_eq!(
      accepted("https://music.youtube.com/browse/MPREb_2rvgg7D44DD"),
      (
        SearchSite::YouTubeMusic,
        "https://music.youtube.com/browse/MPREb_2rvgg7D44DD".to_string()
      )
    );
  }

  #[test]
  fn soundcloud_sets_and_likes_are_accepted_and_the_rest_is_not() {
    assert_eq!(
      accepted("https://soundcloud.com/someone/sets/lofi-set?si=1"),
      (
        SearchSite::SoundCloud,
        "https://soundcloud.com/someone/sets/lofi-set".to_string()
      )
    );
    assert_eq!(
      accepted("https://soundcloud.com/someone/likes"),
      (
        SearchSite::SoundCloud,
        "https://soundcloud.com/someone/likes".to_string()
      )
    );
    assert!(rejected("https://soundcloud.com/someone").starts_with("not a playlist URL"));
  }

  #[test]
  fn a_bandcamp_album_is_accepted_and_a_collection_page_says_why_not() {
    assert_eq!(
      accepted("https://band.bandcamp.com/album/an-album"),
      (
        SearchSite::Bandcamp,
        "https://band.bandcamp.com/album/an-album".to_string()
      )
    );
    assert!(rejected("https://bandcamp.com/somefan").contains("cannot be imported yet"));
    assert!(rejected("https://band.bandcamp.com/track/one").starts_with("not a playlist URL"));
  }

  #[test]
  fn other_addresses_and_text_are_named_back_as_not_importable() {
    let reason = rejected("https://example.com/list");
    assert_eq!(
      reason,
      "not a playlist URL I can import: https://example.com/list"
    );
    assert!(rejected("just some words").starts_with("not a playlist URL I can import"));
    assert!(rejected("ftp://music.youtube.com/playlist?list=PL1").starts_with("not a playlist"));
    assert!(rejected("https://music.youtube.com/playlist?list=a%26evil").starts_with("not a"));
  }

  #[test]
  fn a_taken_name_gets_the_first_free_number() {
    assert_eq!(unique_playlist_name(&[], "Mix"), "Mix");
    assert_eq!(unique_playlist_name(&["Mix"], "Mix"), "Mix (2)");
    assert_eq!(unique_playlist_name(&["mix", "Mix (2)"], "Mix"), "Mix (3)");
    assert_eq!(unique_playlist_name(&["Other"], "Mix"), "Mix");
  }

  fn listed_track(title: &str, uri: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      name: title.into(),
      artists: vec!["Artist".into()],
      album: "SoundCloud".into(),
      duration_ms: 61_000,
      uri: Some(uri.into()),
      is_playable: true,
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

  #[test]
  fn a_listing_becomes_a_new_playlist_under_a_free_name_with_a_status_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    file.playlist_or_create("Road Trip");
    store::save(&path, &file).unwrap();
    store::set_test_path(path.clone());
    let mut app = App::default();
    let collection = SearchCollection {
      site: SearchSite::SoundCloud,
      title: "Road Trip".into(),
      artist: String::new(),
      track_count: None,
      url: "https://soundcloud.com/someone/sets/road-trip".into(),
    };
    let listing = CollectionListing {
      title: String::new(),
      tracks: vec![
        listed_track("One", "soundcloud:someone:one"),
        listed_track("Two", "soundcloud:someone:two"),
      ],
    };
    app.finish_import(collection, Ok(listing));

    let saved = store::load(&path).unwrap();
    let imported = saved.playlist("Road Trip (2)").expect("a new playlist");
    assert_eq!(imported.entries.len(), 2);
    assert!(app
      .status_message()
      .is_some_and(|message| message == "Imported 2 tracks into Road Trip (2)"));
  }

  #[test]
  fn a_failed_listing_creates_nothing_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    store::save(&path, &CrossFile::default()).unwrap();
    store::set_test_path(path.clone());
    let mut app = App::default();
    let collection = SearchCollection {
      site: SearchSite::Bandcamp,
      title: "Album".into(),
      artist: String::new(),
      track_count: None,
      url: "https://band.bandcamp.com/album/x".into(),
    };
    app.finish_import(collection, Err("listing did not answer".into()));
    assert!(store::load(&path).unwrap().playlists.is_empty());
    assert!(app
      .status_message()
      .is_some_and(|message| message == "Import failed: listing did not answer"));
  }

  #[test]
  fn each_track_becomes_an_entry_with_its_copy_on_the_source_platform() {
    let track = TrackInfo {
      generated_name: None,
      name: "Song".into(),
      artists: vec!["Artist".into(), "Guest".into()],
      album: "SoundCloud".into(),
      duration_ms: 61_000,
      uri: Some("soundcloud:someone:song".into()),
      is_playable: true,
      id: None,
      album_id: None,
      artist_refs: vec![],
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    };
    let mut silent = track.clone();
    silent.uri = None;
    let entries = import_entries(&[track, silent], "2026-12-17T10:00:00Z");
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.artist, "Artist, Guest");
    assert_eq!(entry.title, "Song");
    assert_eq!(entry.duration_ms, Some(61_000));
    assert_eq!(entry.added, "2026-12-17T10:00:00Z");
    let copy = entry
      .candidates
      .get(crate::core::cross_playlists::CandidateSite::SoundCloud)
      .expect("the copy is on the source platform");
    assert_eq!(copy.uri, "soundcloud:someone:song");
    assert!(entry
      .candidates
      .get(crate::core::cross_playlists::CandidateSite::YouTube)
      .is_none());
  }
}
