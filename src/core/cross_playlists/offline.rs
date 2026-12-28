//! Offline copies of cross playlists: the folder layout, the file names, and the choice of
//! which entry to download next. Downloads themselves run in `infra::offline`.
//!
//! A playlist that is offline keeps one file per entry in
//! `<offline folder>/<playlist folder>/`. The entry records the file as `local_path`, relative
//! to the offline folder, so a moved folder only loses the copies, never the playlist. Every
//! path read from the file is checked before it is used: it must be two plain components, the
//! first being this playlist's folder. Anything else (an absolute path, a `..`, a symlink) is
//! ignored for playback and never deleted.

use std::path::{Component, Path, PathBuf};

use anyhow::Result;

use super::{CrossEntry, CrossPlaylist};

/// The offline folder when `behavior.offline_dir` is left at its default.
pub const DEFAULT_OFFLINE_DIR: &str = "~/Music/musicatui";

/// The default offline folder under the player's old name.
const OLD_DEFAULT_OFFLINE_DIR: &str = "~/Music/spotatui";

/// Moves the old default offline folder to the new default, when the setting is left at its
/// default, the old folder exists and nothing is at the new path. The entries store paths
/// relative to the folder, so they keep pointing at their files. Returns whether it moved.
pub fn move_renamed_default_dir(offline_dir: &str, home: Option<&Path>) -> bool {
  if offline_dir.trim() != DEFAULT_OFFLINE_DIR {
    return false;
  }
  let old = expand_dir(OLD_DEFAULT_OFFLINE_DIR, home);
  let new = expand_dir(DEFAULT_OFFLINE_DIR, home);
  if !old.is_dir() || std::fs::symlink_metadata(&new).is_ok() {
    return false;
  }
  match std::fs::rename(&old, &new) {
    Ok(()) => {
      log::info!("[rename] moved {} to {}", old.display(), new.display());
      true
    }
    Err(error) => {
      log::warn!("[rename] cannot move {}: {error}", old.display());
      false
    }
  }
}

/// Longest a single file or folder name may be, in characters, before it is cut.
const MAX_NAME_CHARS: usize = 120;

/// Identity of an entry across writes: the file may be reordered or edited while a download runs.
pub type EntryKey = (String, String, String);

/// The identity of `entry` (its add time, artist and title).
pub fn entry_key(entry: &CrossEntry) -> EntryKey {
  (
    entry.added.clone(),
    entry.artist.clone(),
    entry.title.clone(),
  )
}

/// `behavior.offline_dir` as a path: a leading `~` (alone or before `/`) is the home directory.
pub fn expand_dir(raw: &str, home: Option<&Path>) -> PathBuf {
  let raw = raw.trim();
  if raw == "~" {
    return home
      .map(Path::to_path_buf)
      .unwrap_or_else(|| PathBuf::from(raw));
  }
  if let Some(rest) = raw.strip_prefix("~/") {
    return match home {
      Some(home) => home.join(rest),
      None => PathBuf::from(raw),
    };
  }
  PathBuf::from(raw)
}

/// Makes `text` safe as one path component on every platform: separators and characters
/// Windows forbids become `_`, control characters go, and `%` becomes a full-width percent sign
/// so yt-dlp's output template reads it literally. Leading and trailing dots and spaces are
/// dropped, and the result is capped at [`MAX_NAME_CHARS`].
pub fn sanitise(text: &str) -> String {
  let mapped: String = text
    .chars()
    .filter(|c| !c.is_control())
    .map(|c| match c {
      '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
      '%' => '\u{ff05}',
      other => other,
    })
    .collect();
  let trimmed = mapped.trim().trim_matches('.').trim();
  trimmed
    .chars()
    .take(MAX_NAME_CHARS)
    .collect::<String>()
    .trim()
    .to_string()
}

/// The folder a playlist's copies live in: its sanitised name, or `Playlist` when that is empty.
pub fn folder_name(playlist: &str) -> String {
  let name = sanitise(playlist);
  if name.is_empty() {
    "Playlist".to_string()
  } else {
    name
  }
}

/// The file name stem of entry `position` (1-based): `NN - artist - title`, with the two-digit
/// position keeping the playlist's order in a file listing. The extension comes from yt-dlp.
pub fn file_stem(position: usize, artist: &str, title: &str) -> String {
  let artist = sanitise(artist);
  let artist = if artist.is_empty() {
    "Unknown artist".to_string()
  } else {
    artist
  };
  let title = sanitise(title);
  let title = if title.is_empty() {
    "Untitled".to_string()
  } else {
    title
  };
  format!("{position:02} - {artist} - {title}")
}

/// Whether `rel` is a relative path made of two plain components: the playlist folder and the
/// file. No root, no `..`, no `.`, no empty part.
pub fn is_safe_relative(rel: &str) -> bool {
  let path = Path::new(rel);
  let parts: Vec<Component> = path.components().collect();
  parts.len() == 2
    && parts
      .iter()
      .all(|part| matches!(part, Component::Normal(_)))
}

/// The relative path to store for `file`, which must sit directly inside `offline_dir`'s
/// `playlist` folder. `None` when it does not.
pub fn relative_path(offline_dir: &Path, playlist: &str, file: &Path) -> Option<String> {
  let rel = file.strip_prefix(offline_dir).ok()?;
  let rel = rel.to_str()?.replace('\\', "/");
  let folder = folder_name(playlist);
  let mut parts = rel.split('/');
  let (Some(first), Some(_), None) = (parts.next(), parts.next(), parts.next()) else {
    return None;
  };
  (first == folder && is_safe_relative(&rel)).then_some(rel)
}

/// Where the copy recorded on `entry` lives, when it is a usable file in `playlist`'s folder.
/// A path that fails [`is_safe_relative`], names another folder, or is a symlink or not a
/// regular file with content gives `None`: playback then streams the track as before.
pub fn local_copy(offline_dir: &Path, playlist: &str, entry: &CrossEntry) -> Option<PathBuf> {
  let rel = entry.local_path.as_deref()?;
  if !is_safe_relative(rel) || !rel.starts_with(&format!("{}/", folder_name(playlist))) {
    return None;
  }
  let path = offline_dir.join(rel);
  let meta = std::fs::symlink_metadata(&path).ok()?;
  (meta.file_type().is_file() && meta.len() > 0).then_some(path)
}

/// Deletes the downloaded file of one entry of `playlist` and clears its path, so the entry is
/// downloaded again. Returns whether there was a file. One that cannot be deleted stays on disk,
/// but is no longer played.
pub fn forget_copy(offline_dir: &Path, playlist: &str, entry: &mut CrossEntry) -> bool {
  let file = local_copy(offline_dir, playlist, entry);
  entry.local_path = None;
  let Some(file) = file else {
    return false;
  };
  let folder_is_plain = std::fs::symlink_metadata(offline_dir.join(folder_name(playlist)))
    .is_ok_and(|meta| meta.file_type().is_dir());
  if folder_is_plain {
    if let Err(error) = std::fs::remove_file(&file) {
      log::warn!("offline: could not remove {}: {error}", file.display());
    }
  }
  true
}

/// The index of the first entry of `list` with no usable copy and not in `attempted`.
pub fn next_to_download(
  list: &CrossPlaylist,
  offline_dir: &Path,
  attempted: &[EntryKey],
) -> Option<usize> {
  list.entries.iter().position(|entry| {
    local_copy(offline_dir, &list.name, entry).is_none() && !attempted.contains(&entry_key(entry))
  })
}

/// The bytes the playlist's usable copies take on disk.
pub fn playlist_bytes(offline_dir: &Path, list: &CrossPlaylist) -> u64 {
  list
    .entries
    .iter()
    .filter_map(|entry| local_copy(offline_dir, &list.name, entry))
    .filter_map(|path| std::fs::metadata(path).ok())
    .map(|meta| meta.len())
    .sum()
}

/// Deletes the copies `list` records, all inside its own folder under `offline_dir`, and clears
/// their `local_path`s. A copy whose path is unsafe is left alone and its entry keeps the path.
/// Removes the folder when nothing is left in it. Returns how many files were removed; the
/// first failure is reported after the rest are tried.
pub fn remove_copies(offline_dir: &Path, list: &mut CrossPlaylist) -> Result<usize> {
  let folder = folder_name(&list.name);
  let folder_path = offline_dir.join(&folder);
  let folder_is_plain = std::fs::symlink_metadata(&folder_path)
    .map(|meta| meta.file_type().is_dir())
    .unwrap_or(false);
  let mut removed = 0;
  let mut first_error: Option<anyhow::Error> = None;
  for entry in list.entries.iter_mut() {
    let Some(rel) = entry.local_path.clone() else {
      continue;
    };
    if !is_safe_relative(&rel) || !rel.starts_with(&format!("{folder}/")) {
      continue;
    }
    let path = offline_dir.join(&rel);
    match std::fs::symlink_metadata(&path) {
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
        entry.local_path = None;
      }
      Err(error) => {
        first_error.get_or_insert_with(|| anyhow::Error::from(error).context(rel.clone()));
      }
      Ok(meta) if meta.file_type().is_file() && folder_is_plain => {
        match std::fs::remove_file(&path) {
          Ok(()) => {
            removed += 1;
            entry.local_path = None;
          }
          Err(error) => {
            first_error.get_or_insert_with(|| anyhow::Error::from(error).context(rel.clone()));
          }
        }
      }
      Ok(_) => {
        // A symlink or a directory where a copy should be: not ours to delete.
      }
    }
  }
  if folder_is_plain {
    // Only an empty folder goes; anything else in it stays.
    let _ = std::fs::remove_dir(&folder_path);
  }
  match first_error {
    Some(error) => Err(error.context("could not remove an offline copy")),
    None => Ok(removed),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_old_default_offline_folder_moves_to_the_new_default() {
    let home = tempfile::tempdir().unwrap();
    let old = home.path().join("Music/spotatui");
    std::fs::create_dir_all(old.join("Inbox")).unwrap();
    std::fs::write(old.join("Inbox/a.opus"), "x").unwrap();
    assert!(move_renamed_default_dir(
      DEFAULT_OFFLINE_DIR,
      Some(home.path())
    ));
    assert!(home.path().join("Music/musicatui/Inbox/a.opus").is_file());
    assert!(!old.exists());
  }

  #[test]
  fn a_custom_offline_folder_or_an_existing_new_one_is_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let old = home.path().join("Music/spotatui");
    std::fs::create_dir_all(&old).unwrap();
    assert!(!move_renamed_default_dir(
      "~/Music/spotatui",
      Some(home.path())
    ));
    std::fs::create_dir_all(home.path().join("Music/musicatui")).unwrap();
    assert!(!move_renamed_default_dir(
      DEFAULT_OFFLINE_DIR,
      Some(home.path())
    ));
    assert!(old.is_dir());
  }

  fn entry(artist: &str, title: &str, local_path: Option<&str>) -> CrossEntry {
    CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: None,
      added: format!("2026-12-17T10:00:0{}Z", title.len() % 10),
      candidates: Default::default(),
      local_path: local_path.map(str::to_string),
    }
  }

  fn playlist(name: &str, entries: Vec<CrossEntry>) -> CrossPlaylist {
    CrossPlaylist {
      name: name.into(),
      offline: true,
      entries,
    }
  }

  #[test]
  fn tilde_expands_to_the_home_directory_only_at_the_start() {
    let home = Path::new("/home/someone");
    assert_eq!(
      expand_dir("~/Music/musicatui", Some(home)),
      PathBuf::from("/home/someone/Music/musicatui")
    );
    assert_eq!(expand_dir("~", Some(home)), PathBuf::from("/home/someone"));
    assert_eq!(
      expand_dir("/srv/music/~x", Some(home)),
      PathBuf::from("/srv/music/~x")
    );
    assert_eq!(
      expand_dir("~/Music", None),
      PathBuf::from("~/Music"),
      "without a home directory the path is kept as written"
    );
  }

  #[test]
  fn names_lose_path_separators_and_forbidden_characters() {
    assert_eq!(sanitise("AC/DC: Live?"), "AC_DC_ Live_");
    assert_eq!(sanitise("..  hidden..  "), "hidden");
    assert_eq!(sanitise("100% \u{7}Pure"), "100\u{ff05} Pure");
    assert_eq!(sanitise("   "), "");
  }

  #[test]
  fn a_playlist_folder_is_never_empty_and_never_a_parent_reference() {
    assert_eq!(folder_name("Road / Trip"), "Road _ Trip");
    assert_eq!(folder_name("..."), "Playlist");
    assert_eq!(folder_name(""), "Playlist");
    assert!(!folder_name("../../etc").contains('/'));
  }

  #[test]
  fn file_names_number_the_entry_and_keep_artist_and_title() {
    assert_eq!(
      file_stem(3, "Artist: One", "Song/Two"),
      "03 - Artist_ One - Song_Two"
    );
    assert_eq!(file_stem(12, "", ""), "12 - Unknown artist - Untitled");
    assert_eq!(file_stem(120, "A", "B"), "120 - A - B");
  }

  #[test]
  fn only_two_plain_components_are_safe_relative_paths() {
    assert!(is_safe_relative("Mix/01 - a - b.m4a"));
    assert!(!is_safe_relative("/etc/passwd"));
    assert!(!is_safe_relative("Mix/../../x.m4a"));
    assert!(!is_safe_relative("Mix/sub/x.m4a"));
    assert!(!is_safe_relative("x.m4a"));
    assert!(!is_safe_relative("./Mix/x.m4a"));
  }

  #[test]
  fn a_recorded_copy_must_sit_in_the_playlists_own_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mix = dir.path().join("Mix");
    std::fs::create_dir_all(&mix).unwrap();
    std::fs::write(mix.join("01 - a - b.m4a"), b"audio").unwrap();
    std::fs::create_dir_all(dir.path().join("Other")).unwrap();
    std::fs::write(dir.path().join("Other/x.m4a"), b"audio").unwrap();

    let ok = entry("a", "b", Some("Mix/01 - a - b.m4a"));
    assert_eq!(
      local_copy(dir.path(), "Mix", &ok),
      Some(dir.path().join("Mix/01 - a - b.m4a"))
    );
    let other_playlist = entry("a", "b", Some("Other/x.m4a"));
    assert_eq!(local_copy(dir.path(), "Mix", &other_playlist), None);
    let escaping = entry("a", "b", Some("Mix/../Other/x.m4a"));
    assert_eq!(local_copy(dir.path(), "Mix", &escaping), None);
    let missing = entry("a", "b", Some("Mix/gone.m4a"));
    assert_eq!(local_copy(dir.path(), "Mix", &missing), None);
  }

  #[cfg(unix)]
  #[test]
  fn a_symlink_standing_for_a_copy_is_not_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let real = outside.path().join("secret.m4a");
    std::fs::write(&real, b"audio").unwrap();
    let mix = dir.path().join("Mix");
    std::fs::create_dir_all(&mix).unwrap();
    std::os::unix::fs::symlink(&real, mix.join("link.m4a")).unwrap();
    let linked = entry("a", "b", Some("Mix/link.m4a"));
    assert_eq!(local_copy(dir.path(), "Mix", &linked), None);
  }

  #[test]
  fn the_next_download_is_the_first_entry_without_a_copy_that_was_not_tried() {
    let dir = tempfile::tempdir().unwrap();
    let mix = dir.path().join("Mix");
    std::fs::create_dir_all(&mix).unwrap();
    std::fs::write(mix.join("a.m4a"), b"audio").unwrap();
    let have = entry("A", "x", Some("Mix/a.m4a"));
    let failed = entry("B", "y", None);
    let todo = entry("C", "z", None);
    let list = playlist("Mix", vec![have, failed.clone(), todo]);
    assert_eq!(next_to_download(&list, dir.path(), &[]), Some(1));
    assert_eq!(
      next_to_download(&list, dir.path(), &[entry_key(&failed)]),
      Some(2)
    );
    assert_eq!(
      next_to_download(
        &list,
        dir.path(),
        &[entry_key(&failed), entry_key(&list.entries[2])]
      ),
      None
    );
  }

  #[test]
  fn removing_copies_deletes_only_this_playlists_files() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let mix = dir.path().join("Mix");
    let other = dir.path().join("Other");
    std::fs::create_dir_all(&mix).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(mix.join("01 - a - b.m4a"), b"audio").unwrap();
    std::fs::write(other.join("keep.m4a"), b"audio").unwrap();
    let stray = outside.path().join("stray.m4a");
    std::fs::write(&stray, b"audio").unwrap();

    let mut list = playlist(
      "Mix",
      vec![
        entry("a", "b", Some("Mix/01 - a - b.m4a")),
        entry("c", "d", Some("Other/keep.m4a")),
        entry("e", "f", Some("../stray.m4a")),
      ],
    );
    let removed = remove_copies(dir.path(), &mut list).unwrap();
    assert_eq!(removed, 1);
    assert!(!mix.join("01 - a - b.m4a").exists());
    assert!(other.join("keep.m4a").exists());
    assert!(stray.exists());
    assert_eq!(list.entries[0].local_path, None);
    assert_eq!(
      list.entries[1].local_path.as_deref(),
      Some("Other/keep.m4a")
    );
    assert!(!mix.exists(), "the empty folder goes");
  }

  #[cfg(unix)]
  #[test]
  fn removing_copies_never_follows_a_symlinked_folder_out_of_the_offline_folder() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("01 - a - b.m4a");
    std::fs::write(&target, b"audio").unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("Mix")).unwrap();
    let mut list = playlist("Mix", vec![entry("a", "b", Some("Mix/01 - a - b.m4a"))]);
    assert_eq!(remove_copies(dir.path(), &mut list).unwrap(), 0);
    assert!(target.exists());
  }
}
