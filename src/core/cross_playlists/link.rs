//! Linking a platform copy to a track of the library: the one set of writes behind
//! `musicatui cross match` and the Search overlay's link keys. Each function takes plain data and
//! the file paths, so the command line and the terminal frontend write the same entries.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};

use super::{entry_with_copy, library, store, CandidateSite, CrossFile, DEFAULT_PLAYLIST};
use crate::core::pending_match::{self as pending};

/// The track that plays now, as it is linked: its metadata and the copy it plays, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayingTrack {
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
  /// The copy the player plays, with its URI prefix naming the site.
  pub copy_uri: Option<String>,
}

/// One linked copy: the track it went to and whether it was first added to the Inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
  pub artist: String,
  pub title: String,
  pub site: CandidateSite,
  pub added_to_inbox: bool,
}

/// One result of a search, as a side of a pair: its track and its copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairSide {
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
  pub site: CandidateSite,
  pub uri: String,
}

/// The result of a pair: the track both copies now belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
  pub artist: String,
  pub title: String,
  /// Whether one of the copies was already in the library, so the other joined its track.
  pub joined_existing: bool,
}

/// Sets `uri` on `site` as the verified copy of the library track with `key`, on every entry of
/// that track, in the file at `path`.
pub fn link_library_copy(path: &Path, key: &str, site: CandidateSite, uri: &str) -> Result<Linked> {
  let track = store::update(path, |file: &mut CrossFile| {
    let Some((identity, track)) = library::find_by_key(file, key) else {
      bail!("no library track with key {key}");
    };
    library::set_copy(file, &identity, site, uri);
    Ok(track)
  })?;
  Ok(Linked {
    artist: track.artist,
    title: track.title,
    site,
    added_to_inbox: false,
  })
}

/// Sets `uri` on `site` as the copy of the playing track. A track in no cross playlist is first
/// added to the Inbox with the copy it plays.
pub fn link_playing_copy(
  path: &Path,
  playing: &PlayingTrack,
  site: CandidateSite,
  uri: &str,
) -> Result<Linked> {
  let copies: Vec<&str> = playing.copy_uri.as_deref().into_iter().collect();
  let identity = library::identity(&playing.artist, &playing.title, &copies);
  let added = store::update(path, |file: &mut CrossFile| {
    let known = library::holds(file, &identity);
    if !known {
      let copy = playing
        .copy_uri
        .as_deref()
        .ok_or_else(|| anyhow!("the playing track has no platform copy to keep in the Inbox"))?;
      library::push_entry(
        file,
        DEFAULT_PLAYLIST,
        &playing.artist,
        &playing.title,
        playing.duration_ms,
        copy,
      )
      .ok_or_else(|| anyhow!("the playing track has no platform copy to keep in the Inbox"))?;
    }
    library::set_copy(file, &identity, site, uri);
    Ok(!known)
  })?;
  Ok(Linked {
    artist: playing.artist.clone(),
    title: playing.title.clone(),
    site,
    added_to_inbox: added,
  })
}

/// Sets `uri` on `site` as the verified copy of the waiting track, in every cross playlist that
/// holds it, then clears the waiting match. A waiting match that expired is cleared and refused.
pub fn link_waiting_copy(
  cross_path: &Path,
  pending_path: &Path,
  now: DateTime<Utc>,
  site: CandidateSite,
  uri: &str,
) -> Result<Linked> {
  let Some(waiting) = pending::load(pending_path)? else {
    bail!("no track is waiting for a match: press f in the Player first");
  };
  if !pending::is_fresh(&waiting, now) {
    pending::clear(pending_path)?;
    bail!("the waiting track expired: press f in the Player again");
  }
  let expected = pending::site_from_id(&waiting.site)
    .ok_or_else(|| anyhow!("the waiting match names an unknown site"))?;
  if expected != site {
    bail!(
      "the waiting track expects a {} link",
      pending::site_name(expected)
    );
  }
  // The copy is as its site names it, which often differs from the waiting track's title
  // ("Olson (Remastered)"): the user picked it, so the metadata is not compared.
  let count = store::update(cross_path, |file: &mut CrossFile| {
    Ok(pending::apply(file, &waiting, site, uri))
  })?;
  if count == 0 {
    // A track found from the queue or a mix is in no playlist yet: it joins the Inbox with the
    // copy it played from and the copy just picked, as a match on the playing track does.
    let track = PlayingTrack {
      artist: waiting.artist.clone(),
      title: waiting.title.clone(),
      duration_ms: waiting.duration_ms,
      copy_uri: waiting.uri.clone(),
    };
    let linked = link_playing_copy(cross_path, &track, site, uri).map_err(|_| {
      anyhow!(
        "no cross playlist holds {} — {}, and it has no copy to keep in the Inbox",
        waiting.artist,
        waiting.title
      )
    })?;
    pending::clear(pending_path)?;
    return Ok(linked);
  }
  pending::clear(pending_path)?;
  Ok(Linked {
    artist: waiting.artist,
    title: waiting.title,
    site,
    added_to_inbox: false,
  })
}

/// Joins two results of different sites as one track. When either copy is already in the library
/// the other becomes its copy there; otherwise a new Inbox entry holds both, with the first
/// result's artist, title and duration.
pub fn pair_copies(path: &Path, first: &PairSide, second: &PairSide) -> Result<Paired> {
  store::update(path, |file: &mut CrossFile| {
    let first_known = entry_with_copy(file, &first.uri).map(library::entry_identity);
    let second_known = entry_with_copy(file, &second.uri).map(library::entry_identity);
    let joined_existing = first_known.is_some() || second_known.is_some();
    match (first_known, second_known) {
      (Some(identity), _) => {
        library::set_copy(file, &identity, second.site, &second.uri);
      }
      (None, Some(identity)) => {
        library::set_copy(file, &identity, first.site, &first.uri);
      }
      (None, None) => {
        library::push_entry(
          file,
          DEFAULT_PLAYLIST,
          &first.artist,
          &first.title,
          first.duration_ms,
          &first.uri,
        )
        .ok_or_else(|| anyhow!("the result has no platform copy to keep in the Inbox"))?;
        let identity = library::identity(&first.artist, &first.title, &[first.uri.as_str()]);
        library::set_copy(file, &identity, second.site, &second.uri);
      }
    }
    Ok(Paired {
      artist: first.artist.clone(),
      title: first.title.clone(),
      joined_existing,
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{candidate_site_for_uri, CrossEntry, CrossPlaylist};

  fn entry_with(artist: &str, title: &str, uri: Option<&str>) -> CrossEntry {
    let mut entry = CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: String::new(),
      candidates: Default::default(),
      local_path: None,
    };
    if let Some(uri) = uri {
      let site = candidate_site_for_uri(uri).unwrap();
      entry.candidates.set(
        site,
        crate::core::cross_playlists::Candidate {
          uri: uri.into(),
          verified: true,
          streamable: None,
          evidence: None,
        },
      );
    }
    entry
  }

  fn write(path: &Path, lists: Vec<(&str, Vec<CrossEntry>)>) {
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
    store::save(path, &file).unwrap();
  }

  fn copy_on(path: &Path, list: &str, index: usize, site: CandidateSite) -> Option<String> {
    let file = store::load(path).unwrap();
    file
      .playlist(list)?
      .entries
      .get(index)?
      .candidates
      .get(site)
      .map(|c| c.uri.clone())
  }

  fn side(artist: &str, title: &str, site: CandidateSite, uri: &str) -> PairSide {
    PairSide {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(180_000),
      site,
      uri: uri.into(),
    }
  }

  #[test]
  fn a_library_track_takes_the_copy_on_every_entry_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross.yml");
    write(
      &path,
      vec![
        (
          "Late",
          vec![entry_with(
            "Lone",
            "Airglow",
            Some("soundcloud:lone/airglow"),
          )],
        ),
        ("Liked", vec![entry_with("Lone", "Airglow", None)]),
      ],
    );
    let key = {
      let file = store::load(&path).unwrap();
      library::library_tracks(&file)[0].key.clone()
    };
    let linked =
      link_library_copy(&path, &key, CandidateSite::YouTube, "youtube:abc123def45").unwrap();
    assert_eq!(linked.title, "Airglow");
    assert_eq!(
      copy_on(&path, "Late", 0, CandidateSite::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert_eq!(
      copy_on(&path, "Liked", 0, CandidateSite::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
  }

  #[test]
  fn a_playing_track_in_no_playlist_goes_to_the_inbox_with_its_copy_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross.yml");
    write(&path, vec![("Late", vec![])]);
    let playing = PlayingTrack {
      artist: "Lone".into(),
      title: "Airglow".into(),
      duration_ms: Some(151_000),
      copy_uri: Some("soundcloud:lone/airglow".into()),
    };
    let linked = link_playing_copy(
      &path,
      &playing,
      CandidateSite::YouTube,
      "youtube:abc123def45",
    )
    .unwrap();
    assert!(linked.added_to_inbox);
    assert_eq!(
      copy_on(&path, "Inbox", 0, CandidateSite::SoundCloud).as_deref(),
      Some("soundcloud:lone/airglow")
    );
    assert_eq!(
      copy_on(&path, "Inbox", 0, CandidateSite::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
  }

  #[test]
  fn a_waiting_copy_is_set_and_the_waiting_match_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let cross = dir.path().join("cross.yml");
    let waiting = dir.path().join("pending_match.json");
    write(
      &cross,
      vec![(
        "Late",
        vec![entry_with(
          "Lone",
          "Airglow",
          Some("soundcloud:lone/airglow"),
        )],
      )],
    );
    let now = Utc::now();
    pending::save(
      &waiting,
      &pending::PendingMatch {
        artist: "Lone".into(),
        title: "Airglow".into(),
        duration_ms: None,
        uri: Some("soundcloud:lone/airglow".into()),
        site: "youtube".into(),
        created_at: now,
      },
    )
    .unwrap();
    link_waiting_copy(
      &cross,
      &waiting,
      now,
      CandidateSite::YouTube,
      "youtube:abc123def45",
    )
    .unwrap();
    assert_eq!(
      copy_on(&cross, "Late", 0, CandidateSite::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert!(pending::load(&waiting).unwrap().is_none());
  }

  #[test]
  fn a_waiting_track_in_no_playlist_joins_the_inbox_with_both_copies() {
    let dir = tempfile::tempdir().unwrap();
    let cross = dir.path().join("cross.yml");
    let waiting = dir.path().join("pending_match.json");
    write(&cross, vec![]);
    let now = Utc::now();
    pending::save(
      &waiting,
      &pending::PendingMatch {
        artist: "Mixmag".into(),
        title: "Premiere".into(),
        duration_ms: Some(300_000),
        uri: Some("soundcloud:mixmag/premiere".into()),
        site: "youtube".into(),
        created_at: now,
      },
    )
    .unwrap();
    let linked = link_waiting_copy(
      &cross,
      &waiting,
      now,
      CandidateSite::YouTube,
      "youtube:abc123def45",
    )
    .unwrap();
    assert!(linked.added_to_inbox);
    assert_eq!(
      copy_on(&cross, "Inbox", 0, CandidateSite::SoundCloud).as_deref(),
      Some("soundcloud:mixmag/premiere")
    );
    assert_eq!(
      copy_on(&cross, "Inbox", 0, CandidateSite::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert!(pending::load(&waiting).unwrap().is_none());
  }

  #[test]
  fn pairing_two_new_results_makes_one_inbox_entry_with_both_copies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross.yml");
    write(&path, vec![]);
    let first = side(
      "Lone",
      "Airglow",
      CandidateSite::SoundCloud,
      "soundcloud:lone/airglow",
    );
    let second = side(
      "Lone",
      "Airglow",
      CandidateSite::YouTube,
      "youtube:abc123def45",
    );
    let paired = pair_copies(&path, &first, &second).unwrap();
    assert!(!paired.joined_existing);
    assert_eq!(
      copy_on(&path, "Inbox", 0, CandidateSite::SoundCloud).as_deref(),
      Some("soundcloud:lone/airglow")
    );
    assert_eq!(
      copy_on(&path, "Inbox", 0, CandidateSite::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert_eq!(
      store::load(&path)
        .unwrap()
        .playlist("Inbox")
        .unwrap()
        .entries
        .len(),
      1
    );
  }

  #[test]
  fn pairing_with_a_library_copy_gives_the_other_result_as_its_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross.yml");
    write(
      &path,
      vec![(
        "Late",
        vec![entry_with(
          "Lone",
          "Airglow",
          Some("soundcloud:lone/airglow"),
        )],
      )],
    );
    let first = side(
      "Lone",
      "Airglow",
      CandidateSite::SoundCloud,
      "soundcloud:lone/airglow",
    );
    let second = side(
      "Lone",
      "Airglow",
      CandidateSite::YouTube,
      "youtube:abc123def45",
    );
    let paired = pair_copies(&path, &first, &second).unwrap();
    assert!(paired.joined_existing);
    assert_eq!(
      copy_on(&path, "Late", 0, CandidateSite::YouTube).as_deref(),
      Some("youtube:abc123def45")
    );
    assert!(store::load(&path).unwrap().playlist("Inbox").is_none());
  }

  #[test]
  fn pairing_with_a_library_copy_on_the_second_result_gives_the_first_as_its_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross.yml");
    write(
      &path,
      vec![(
        "Late",
        vec![entry_with("Lone", "Airglow", Some("youtube:abc123def45"))],
      )],
    );
    let first = side(
      "Lone",
      "Airglow",
      CandidateSite::SoundCloud,
      "soundcloud:lone/airglow",
    );
    let second = side(
      "Lone",
      "Airglow",
      CandidateSite::YouTube,
      "youtube:abc123def45",
    );
    pair_copies(&path, &first, &second).unwrap();
    assert_eq!(
      copy_on(&path, "Late", 0, CandidateSite::SoundCloud).as_deref(),
      Some("soundcloud:lone/airglow")
    );
  }
}
