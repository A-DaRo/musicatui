//! Reading and writing `cross_playlists.yml`.
//!
//! A write goes to a temporary file in the same directory, is synced, and is
//! renamed over the old file, so a reader never sees half a file. Changes that
//! read the file first run under a lock file, created exclusively, so two
//! musicatui processes cannot lose each other's edits. A file that does not
//! parse is an error and is left as it is.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};

use super::CrossFile;

/// Environment variable that overrides the file location.
pub const PATH_ENV: &str = "MUSICATUI_CROSS_PLAYLISTS_PATH";
const FILE_NAME: &str = "cross_playlists.yml";
const LOCK_ATTEMPTS: u32 = 50;
const LOCK_WAIT: Duration = Duration::from_millis(100);

#[cfg(test)]
thread_local! {
  static TEST_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Points [`default_path`] at `path` on the calling test thread. Tests use this instead of
/// the environment variable, so each test owns its file.
#[cfg(test)]
pub fn set_test_path(path: PathBuf) {
  TEST_PATH.with(|cell| *cell.borrow_mut() = Some(path));
}

/// The file location: the override, else `cross_playlists.yml` in the config directory.
pub fn default_path() -> Result<PathBuf> {
  #[cfg(test)]
  if let Some(path) = TEST_PATH.with(|cell| cell.borrow().clone()) {
    return Ok(path);
  }
  if let Some(path) =
    crate::core::paths::path_override(PATH_ENV).and_then(|value| value.into_string().ok())
  {
    if !path.trim().is_empty() {
      return Ok(PathBuf::from(path));
    }
  }
  crate::core::user_config::default_app_config_dir()
    .map(|dir| dir.join(FILE_NAME))
    .ok_or_else(|| anyhow!("cannot resolve the musicatui config directory"))
}

/// Reads the file. A missing file is an empty one; anything else that does not
/// parse or validate is an error.
pub fn load(path: &Path) -> Result<CrossFile> {
  let text = match fs::read_to_string(path) {
    Ok(text) => text,
    Err(error) if error.kind() == ErrorKind::NotFound => return Ok(CrossFile::default()),
    Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
  };
  if text.trim().is_empty() {
    return Ok(CrossFile::default());
  }
  let file: CrossFile = serde_yaml::from_str(&text)
    .with_context(|| format!("parsing {} (the file was left unchanged)", path.display()))?;
  file
    .validate()
    .map_err(|error| anyhow!("{}: {error} (the file was left unchanged)", path.display()))?;
  Ok(file)
}

/// Writes the file atomically: a temporary file in the same directory, synced, then renamed.
pub fn save(path: &Path, file: &CrossFile) -> Result<()> {
  file.validate().map_err(|error| anyhow!("{error}"))?;
  let dir = path
    .parent()
    .filter(|dir| !dir.as_os_str().is_empty())
    .unwrap_or_else(|| Path::new("."));
  fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
  let text = serde_yaml::to_string(file)?;
  let temp = dir.join(format!(".{FILE_NAME}.{}.tmp", std::process::id()));
  let written = (|| -> Result<()> {
    let mut handle = File::create(&temp)?;
    handle.write_all(text.as_bytes())?;
    handle.sync_all()?;
    Ok(())
  })();
  if let Err(error) = written {
    let _ = fs::remove_file(&temp);
    return Err(error).with_context(|| format!("writing {}", temp.display()));
  }
  fs::rename(&temp, path).with_context(|| format!("replacing {}", path.display()))?;
  Ok(())
}

/// Holds the lock file of one file; the lock is released on drop.
struct Lock {
  path: PathBuf,
}

impl Lock {
  fn acquire(file: &Path) -> Result<Lock> {
    let path = PathBuf::from(format!("{}.lock", file.display()));
    if let Some(dir) = file.parent().filter(|dir| !dir.as_os_str().is_empty()) {
      fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    for attempt in 0..LOCK_ATTEMPTS {
      match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(_) => return Ok(Lock { path }),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
          if attempt + 1 < LOCK_ATTEMPTS {
            std::thread::sleep(LOCK_WAIT);
          }
        }
        Err(error) => return Err(error).with_context(|| format!("locking {}", path.display())),
      }
    }
    bail!(
      "{} is locked by another musicatui command; if none is running, delete the lock file",
      path.display()
    )
  }
}

impl Drop for Lock {
  fn drop(&mut self) {
    let _ = fs::remove_file(&self.path);
  }
}

/// Runs a read-modify-write of the file under its lock. The file is written
/// only when `change` succeeds.
pub fn update<T>(path: &Path, change: impl FnOnce(&mut CrossFile) -> Result<T>) -> Result<T> {
  let _lock = Lock::acquire(path)?;
  let mut file = load(path)?;
  let outcome = change(&mut file)?;
  save(path, &file)?;
  Ok(outcome)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{Candidate, CandidateSite, CrossEntry};

  fn entry(title: &str) -> CrossEntry {
    CrossEntry {
      artist: "Artist".into(),
      title: title.into(),
      duration_ms: Some(214_000),
      added: "2026-12-13T12:00:00Z".into(),
      candidates: Default::default(),
      local_path: None,
    }
  }

  #[test]
  fn a_missing_file_loads_as_an_empty_version_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = load(&dir.path().join("cross_playlists.yml")).unwrap();
    assert_eq!(file, CrossFile::default());
  }

  #[test]
  fn a_saved_file_loads_back_unchanged_and_carries_the_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    let playlist = file.playlist_or_create("Liked mix");
    let mut tracked = entry("Track");
    tracked.candidates.set(
      CandidateSite::Bandcamp,
      Candidate {
        uri: "bandcamp:Zm9v".into(),
        verified: true,
        streamable: Some(false),
        evidence: None,
      },
    );
    playlist.entries.push(tracked);
    save(&path, &file).unwrap();

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("version: 1"), "{text}");
    assert_eq!(load(&path).unwrap(), file);
    // No temporary file is left behind.
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
      .unwrap()
      .filter_map(|e| e.ok())
      .map(|e| e.file_name().to_string_lossy().into_owned())
      .filter(|name| name.ends_with(".tmp"))
      .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
  }

  #[test]
  fn a_file_that_does_not_parse_is_an_error_and_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    std::fs::write(&path, "playlists: [ this is not valid").unwrap();
    let error = load(&path).unwrap_err().to_string();
    assert!(error.contains("left unchanged"), "{error}");
    assert_eq!(
      std::fs::read_to_string(&path).unwrap(),
      "playlists: [ this is not valid"
    );
  }

  #[test]
  fn a_future_version_is_refused_rather_than_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    std::fs::write(&path, "version: 2\nplaylists: []\n").unwrap();
    assert!(load(&path).unwrap_err().to_string().contains("version 2"));
    assert!(update(&path, |_| Ok(())).is_err());
    assert_eq!(
      std::fs::read_to_string(&path).unwrap(),
      "version: 2\nplaylists: []\n"
    );
  }

  #[test]
  fn update_writes_only_when_the_change_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    update(&path, |file| {
      file
        .playlist_or_create("Inbox")
        .entries
        .push(entry("First"));
      Ok(())
    })
    .unwrap();
    let failed: Result<()> = update(&path, |file| {
      file
        .playlist_or_create("Inbox")
        .entries
        .push(entry("Second"));
      bail!("refused")
    });
    assert!(failed.is_err());
    let file = load(&path).unwrap();
    assert_eq!(file.playlist("Inbox").unwrap().entries.len(), 1);
    // The lock file is released after both calls.
    assert!(!dir.path().join("cross_playlists.yml.lock").exists());
  }

  #[test]
  fn a_held_lock_makes_a_second_writer_fail_instead_of_clobbering() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cross_playlists.yml");
    std::fs::write(dir.path().join("cross_playlists.yml.lock"), "").unwrap();
    let error = update(&path, |_| Ok(())).unwrap_err().to_string();
    assert!(
      error.contains("locked by another musicatui command"),
      "{error}"
    );
    assert!(!path.exists());
  }
}
