//! Offline playlists: downloading each entry's copy into the offline folder, and finding a
//! downloaded copy when the entry is played.
//!
//! A run works through one playlist, one entry at a time: the entry's copies are tried in play
//! order (Bandcamp, SoundCloud, then YouTube), and the first that downloads is kept. A run reads
//! the file again before it ends, so an entry added while it ran is downloaded too. Only one run
//! per playlist is active at once.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::sync::Mutex;

use crate::core::app::App;
use crate::core::cross_playlists::offline::{self as copies, EntryKey};
use crate::core::cross_playlists::{resolver, store, CrossEntry, CrossFile};
use crate::infra::youtube::dispatch::build_source;
use crate::infra::youtube::site::Site;
use crate::infra::youtube::YouTubeSource;

/// Fetches one copy of a track into a folder. The file it returns is inside `dir`.
pub trait CopyDownloader: Sync {
  fn fetch(
    &self,
    uri: &str,
    dir: &Path,
    stem: &str,
  ) -> impl Future<Output = Result<PathBuf>> + Send;
}

/// The yt-dlp downloader that every site's copies go through.
pub struct YtDlpCopies(pub YouTubeSource);

impl CopyDownloader for YtDlpCopies {
  async fn fetch(&self, uri: &str, dir: &Path, stem: &str) -> Result<PathBuf> {
    let (site, target) = Site::target_from_uri(uri)?;
    self.0.download_offline_copy(site, &target, dir, stem).await
  }
}

/// Downloads one entry: its copies in play order, each tried until one succeeds. On failure
/// returns the reason of every copy that was tried, in order.
pub async fn fetch_entry<D: CopyDownloader>(
  downloader: &D,
  entry: &CrossEntry,
  dir: &Path,
  stem: &str,
) -> std::result::Result<PathBuf, Vec<String>> {
  let order: Vec<String> = resolver::play_order(entry)
    .into_iter()
    .map(|planned| planned.uri.to_string())
    .collect();
  if order.is_empty() {
    return Err(vec!["the entry has no copy to download".to_string()]);
  }
  let mut reasons = Vec::new();
  for uri in order {
    match downloader.fetch(&uri, dir, stem).await {
      Ok(path) => return Ok(path),
      Err(error) => reasons.push(format!("{uri}: {error:#}")),
    }
  }
  Err(reasons)
}

/// Pending work of one playlist: the entries with a copy on disk, and those already tried.
fn progress_of(
  list: &crate::core::cross_playlists::CrossPlaylist,
  dir: &Path,
  tried: &[EntryKey],
) -> (usize, usize) {
  let done = list
    .entries
    .iter()
    .filter(|entry| {
      copies::local_copy(dir, &list.name, entry).is_some()
        || tried.contains(&copies::entry_key(entry))
    })
    .count();
  (done, list.entries.len())
}

/// Whether the file on disk has an entry in playlist `name` that still needs a download.
fn file_has_work(dir: &Path, name: &str, tried: &[EntryKey]) -> bool {
  store::default_path()
    .and_then(|path| store::load(&path))
    .ok()
    .and_then(|file| {
      file
        .playlist(name)
        .and_then(|list| copies::next_to_download(list, dir, tried))
    })
    .is_some()
}

/// Records the copy `rel` as the `local_path` of the entry with identity `key` in playlist `name`.
async fn record_local_path(name: String, key: EntryKey, rel: String) -> Result<()> {
  tokio::task::spawn_blocking(move || -> Result<()> {
    let path = store::default_path()?;
    store::update(&path, |file: &mut CrossFile| {
      if let Some(entry) = file
        .playlists
        .iter_mut()
        .find(|list| list.name == name)
        .and_then(|list| {
          list
            .entries
            .iter_mut()
            .find(|e| copies::entry_key(e) == key)
        })
      {
        entry.local_path = Some(rel);
      }
      Ok(())
    })
  })
  .await
  .context("the offline write task failed")?
}

/// Reads the cross playlists file on the blocking pool.
async fn load_file() -> Result<CrossFile> {
  tokio::task::spawn_blocking(|| store::load(&store::default_path()?))
    .await
    .map_err(anyhow::Error::from)?
}

/// Downloads every entry of offline playlist `playlist` that has no copy yet, then ends. Runs on
/// its own task; a second run for the same playlist while one is active does nothing.
pub async fn run_download(app: Arc<Mutex<App>>, playlist: String) {
  let source = build_source(&app).await;
  let downloader = YtDlpCopies(source);
  {
    let mut guard = app.lock().await;
    if !guard.begin_offline_job(&playlist, 0, 0) {
      return;
    }
  }
  let dir = app.lock().await.offline_dir();
  let mut tried: Vec<EntryKey> = Vec::new();
  let mut failed = 0usize;
  let mut last_reason = String::new();
  loop {
    let file = match load_file().await {
      Ok(file) => file,
      Err(error) => {
        let mut guard = app.lock().await;
        guard.set_status_message(
          format!("Offline copies of \"{playlist}\" stopped: {error:#}"),
          6,
        );
        guard.finish_offline_job(&playlist, failed);
        return;
      }
    };
    let Some(list) = file.playlist(&playlist).cloned() else {
      break;
    };
    if !list.offline {
      break;
    }
    let (done, total) = progress_of(&list, &dir, &tried);
    app
      .lock()
      .await
      .set_offline_job_progress(&playlist, done, total, failed);
    let Some(index) = copies::next_to_download(&list, &dir, &tried) else {
      // Last look under the lock: an entry added while this read ran gets its turn.
      let guard = app.lock().await;
      if file_has_work(&dir, &playlist, &tried) {
        drop(guard);
        continue;
      }
      drop(guard);
      break;
    };
    let entry = list.entries[index].clone();
    let key = copies::entry_key(&entry);
    tried.push(key.clone());
    let stem = copies::file_stem(index + 1, &entry.artist, &entry.title);
    let target_dir = dir.join(copies::folder_name(&playlist));
    let result = match tokio::fs::create_dir_all(&target_dir).await {
      Ok(()) => fetch_entry(&downloader, &entry, &target_dir, &stem).await,
      Err(error) => Err(vec![format!("cannot create the folder: {error}")]),
    };
    match result {
      Ok(path) => match copies::relative_path(&dir, &playlist, &path) {
        Some(rel) => {
          if let Err(error) = record_local_path(playlist.clone(), key, rel).await {
            failed += 1;
            last_reason = format!("{error:#}");
            log::warn!("offline: could not record {}: {error:#}", entry.title);
          }
        }
        None => {
          failed += 1;
          last_reason = "the download landed outside the playlist folder".to_string();
          log::warn!("offline: {}: {last_reason}", entry.title);
        }
      },
      Err(reasons) => {
        failed += 1;
        last_reason = reasons.last().cloned().unwrap_or_default();
        log::info!("offline: {} failed: {}", entry.title, reasons.join(" | "));
        app.lock().await.set_status_message(
          format!("Offline copy of \"{}\" failed: {last_reason}", entry.title),
          6,
        );
      }
    }
    let (done, total) = {
      let file = load_file().await.unwrap_or_default();
      match file.playlist(&playlist) {
        Some(list) => progress_of(list, &dir, &tried),
        None => (0, 0),
      }
    };
    app
      .lock()
      .await
      .set_offline_job_progress(&playlist, done, total, failed);
  }
  let mut guard = app.lock().await;
  let (ok, total) = match load_file().await {
    Ok(file) => file
      .playlist(&playlist)
      .map(|list| progress_of(list, &dir, &[]))
      .unwrap_or((0, 0)),
    Err(_) => (0, 0),
  };
  guard.finish_offline_job(&playlist, failed);
  let summary = if failed == 0 {
    format!("Offline copies of \"{playlist}\": {ok}/{total} saved")
  } else {
    format!("Offline copies of \"{playlist}\": {ok}/{total} saved, {failed} failed ({last_reason})")
  };
  guard.set_status_message(summary, 6);
}

/// The downloaded copy of the track `uri` names, from any playlist whose entry carries that copy
/// and has a usable file. Playback plays it in place of streaming.
pub async fn local_copy_for_uri(app: &Arc<Mutex<App>>, uri: &str) -> Option<PathBuf> {
  let dir = app.lock().await.offline_dir();
  let uri = uri.to_string();
  tokio::task::spawn_blocking(move || {
    let file = store::load(&store::default_path().ok()?).ok()?;
    file.playlists.iter().find_map(|list| {
      list
        .entries
        .iter()
        .filter(|entry| carries(entry, &uri))
        .find_map(|entry| copies::local_copy(&dir, &list.name, entry))
    })
  })
  .await
  .ok()
  .flatten()
}

/// Whether `entry` has `uri` as one of its copies.
fn carries(entry: &CrossEntry, uri: &str) -> bool {
  [
    &entry.candidates.bandcamp,
    &entry.candidates.youtube,
    &entry.candidates.soundcloud,
  ]
  .into_iter()
  .flatten()
  .any(|candidate| candidate.uri == uri)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{Candidate, Candidates};
  use crate::infra::youtube::{offline_download_args, EmbedLevel};
  use std::sync::Mutex as StdMutex;

  /// A downloader that writes a file for every URI it does not refuse, and records the URIs it
  /// was asked for, in order.
  struct FakeCopies {
    refused: Vec<String>,
    asked: StdMutex<Vec<String>>,
  }

  impl FakeCopies {
    fn refusing(refused: &[&str]) -> Self {
      FakeCopies {
        refused: refused.iter().map(|uri| uri.to_string()).collect(),
        asked: StdMutex::new(Vec::new()),
      }
    }
  }

  impl CopyDownloader for FakeCopies {
    async fn fetch(&self, uri: &str, dir: &Path, stem: &str) -> Result<PathBuf> {
      self.asked.lock().unwrap().push(uri.to_string());
      if self.refused.iter().any(|refused| refused == uri) {
        anyhow::bail!("refused {uri}");
      }
      let path = dir.join(format!("{stem}.m4a"));
      std::fs::write(&path, b"audio")?;
      Ok(path)
    }
  }

  fn entry(candidates: Candidates) -> CrossEntry {
    CrossEntry {
      artist: "Artist".into(),
      title: "Song".into(),
      duration_ms: None,
      added: "2026-12-17T10:00:00Z".into(),
      candidates,
      local_path: None,
    }
  }

  fn copy(uri: &str) -> Option<Candidate> {
    Some(Candidate {
      uri: uri.into(),
      verified: false,
      streamable: None,
      evidence: None,
    })
  }

  #[tokio::test]
  async fn copies_are_tried_bandcamp_then_soundcloud_then_youtube_and_the_first_that_works_wins() {
    let dir = tempfile::tempdir().unwrap();
    let all = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      bandcamp: copy("bandcamp:bc"),
      soundcloud: copy("soundcloud:sc"),
      youtube: copy("youtube:yt"),
    });
    let downloader = FakeCopies::refusing(&["bandcamp:bc"]);
    let path = fetch_entry(&downloader, &all, dir.path(), "01 - Artist - Song")
      .await
      .unwrap();
    assert_eq!(
      *downloader.asked.lock().unwrap(),
      ["bandcamp:bc", "soundcloud:sc"],
      "the YouTube copy is not tried once SoundCloud works"
    );
    assert!(path.ends_with("01 - Artist - Song.m4a"));
  }

  #[tokio::test]
  async fn a_failing_copy_falls_through_to_the_next_and_all_failures_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let all = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      bandcamp: copy("bandcamp:bc"),
      soundcloud: None,
      youtube: copy("youtube:yt"),
    });
    let downloader = FakeCopies::refusing(&["bandcamp:bc"]);
    fetch_entry(&downloader, &all, dir.path(), "x")
      .await
      .unwrap();

    let downloader = FakeCopies::refusing(&["bandcamp:bc", "youtube:yt"]);
    let reasons = fetch_entry(&downloader, &all, dir.path(), "x")
      .await
      .unwrap_err();
    assert_eq!(reasons.len(), 2);
    assert!(reasons[0].starts_with("bandcamp:bc"));
    assert!(reasons[1].starts_with("youtube:yt"));
  }

  #[tokio::test]
  async fn an_entry_without_any_copy_is_reported_without_a_download() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = FakeCopies::refusing(&[]);
    let reasons = fetch_entry(&downloader, &entry(Candidates::default()), dir.path(), "x")
      .await
      .unwrap_err();
    assert_eq!(reasons, ["the entry has no copy to download"]);
    assert!(downloader.asked.lock().unwrap().is_empty());
  }

  #[test]
  fn the_download_takes_the_site_format_and_never_re_encodes() {
    let args = offline_download_args("/o/a/01 - x.%(ext)s", "https://e/x", EmbedLevel::Full);
    assert!(args.windows(2).any(|pair| pair == ["-f", "bestaudio"]));
    assert!(!args.contains(&"-x"));
    assert!(!args.contains(&"--audio-format"));
    assert!(args.contains(&"--embed-metadata"));
    assert!(args.contains(&"--embed-thumbnail"));

    let metadata_only = offline_download_args("t", "u", EmbedLevel::MetadataOnly);
    assert!(metadata_only.contains(&"--embed-metadata"));
    assert!(!metadata_only.contains(&"--embed-thumbnail"));

    let plain = offline_download_args("t", "u", EmbedLevel::None);
    assert!(!plain.iter().any(|arg| arg.starts_with("--embed")));
  }

  #[test]
  fn a_playback_copy_is_found_only_through_its_own_entry_and_file() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Mix");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("01 - Artist - Song.m4a"), b"audio").unwrap();
    let mut with_copy = entry(Candidates {
      preferred: None,
      rejected: Vec::new(),
      bandcamp_album_wishlisted: false,
      youtube: copy("youtube:yt"),
      ..Candidates::default()
    });
    with_copy.local_path = Some("Mix/01 - Artist - Song.m4a".into());
    assert!(carries(&with_copy, "youtube:yt"));
    assert!(!carries(&with_copy, "youtube:other"));
    assert_eq!(
      copies::local_copy(dir.path(), "Mix", &with_copy),
      Some(folder.join("01 - Artist - Song.m4a"))
    );
  }
}
