//! Offline playlists on the App side: the `O` toggle, the confirmation before turning a playlist
//! offline again, the progress of the downloads, and the sizes the Playlists view shows.
//! The downloads themselves run in `infra::offline`.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use super::*;
use crate::core::cross_playlists::offline as copies;
use crate::core::cross_playlists::{store, CrossFile, CrossPlaylistSummary};

/// One playlist's offline download: running with its progress, or finished with the number of
/// entries that failed. A record stays after the run, so the Playlists view can say what failed,
/// until the playlist goes offline again or is downloaded again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfflineJob {
  pub playlist: String,
  /// Entries with a copy on disk, or already tried in this run.
  pub done: usize,
  pub total: usize,
  /// Entries this run could not download.
  pub failed: usize,
  pub running: bool,
}

impl App {
  /// The offline folder, with a leading `~` expanded.
  pub(crate) fn offline_dir(&self) -> PathBuf {
    copies::expand_dir(
      &self.user_config.behavior.offline_dir,
      dirs::home_dir().as_deref(),
    )
  }

  /// The cross playlists with the size of their offline copies filled in.
  pub(crate) fn offline_summaries(&self, file: &CrossFile) -> Vec<CrossPlaylistSummary> {
    let dir = self.offline_dir();
    let mut summaries = file.summaries();
    for summary in summaries.iter_mut() {
      if let Some(list) = file.playlist(&summary.name).filter(|list| list.offline) {
        summary.offline_bytes = copies::playlist_bytes(&dir, list);
      }
    }
    summaries
  }

  /// The offline record of playlist `name`, when it has one.
  pub(crate) fn offline_job(&self, name: &str) -> Option<&OfflineJob> {
    self.offline_jobs.iter().find(|job| job.playlist == name)
  }

  /// Whether a download runs for playlist `name`.
  pub(crate) fn offline_job_running(&self, name: &str) -> bool {
    self.offline_job(name).is_some_and(|job| job.running)
  }

  /// Starts the record of a download of `name`. False, and nothing changes, when one already runs.
  pub(crate) fn begin_offline_job(&mut self, name: &str, done: usize, total: usize) -> bool {
    if self.offline_job_running(name) {
      return false;
    }
    self.offline_jobs.retain(|job| job.playlist != name);
    self.offline_jobs.push(OfflineJob {
      playlist: name.to_string(),
      done,
      total,
      failed: 0,
      running: true,
    });
    true
  }

  /// Moves a running download's progress on.
  pub(crate) fn set_offline_job_progress(
    &mut self,
    name: &str,
    done: usize,
    total: usize,
    failed: usize,
  ) {
    if let Some(job) = self
      .offline_jobs
      .iter_mut()
      .find(|job| job.playlist == name && job.running)
    {
      job.done = done;
      job.total = total;
      job.failed = failed;
    }
  }

  /// Ends a download: the record keeps its failure count for the Playlists view.
  pub(crate) fn finish_offline_job(&mut self, name: &str, failed: usize) {
    if let Some(job) = self
      .offline_jobs
      .iter_mut()
      .find(|job| job.playlist == name)
    {
      job.running = false;
      job.failed = failed;
    }
    self.refresh_home_playlists();
  }

  /// `O` on the Playlists view. An offline playlist asks first, since turning it off deletes
  /// its copies; any other one goes offline and starts downloading.
  pub(crate) fn toggle_offline_playlist(&mut self, name: &str) {
    let Some(offline) = self
      .cross_playlists()
      .iter()
      .find(|list| list.name == name)
      .map(|list| list.offline)
    else {
      return;
    };
    if offline {
      if self.offline_job_running(name) {
        self.set_status_message(format!("\"{name}\" is still downloading"), 4);
        return;
      }
      self.view.dialog = Some(name.to_string());
      self.view.confirm = false;
      self.push_navigation_stack(
        RouteId::Dialog,
        ActiveBlock::Dialog(DialogContext::OfflineOffConfirm),
      );
      return;
    }
    if self.write_offline_flag(name, true) {
      self.set_status_message(format!("Keeping \"{name}\" offline"), 3);
      self.dispatch(IoEvent::DownloadOfflinePlaylist {
        playlist: name.to_string(),
      });
    }
  }

  /// Hook for an entry just written to playlist `name`: an offline playlist downloads it.
  pub(crate) fn offline_entry_added(&mut self, name: &str) {
    let offline = self
      .cross_playlists()
      .iter()
      .any(|list| list.name == name && list.offline);
    if offline {
      self.dispatch(IoEvent::DownloadOfflinePlaylist {
        playlist: name.to_string(),
      });
    }
  }

  /// Confirmed `y` on the turn-off prompt: deletes the copies of playlist `name` and clears their
  /// paths. A copy that cannot be removed keeps its path and the playlist stays offline.
  pub(crate) fn turn_off_offline_playlist(&mut self, name: &str) {
    self.pop_navigation_stack();
    self.clear_dialog_state();
    if self.offline_job_running(name) {
      self.set_status_message(format!("\"{name}\" is still downloading"), 4);
      return;
    }
    let dir = self.offline_dir();
    let outcome = super::playlist_pages::cross_playlists_path().and_then(|path| {
      store::update(&path, |file: &mut CrossFile| {
        let list = file
          .playlists
          .iter_mut()
          .find(|list| list.name == name)
          .ok_or_else(|| anyhow::anyhow!("no cross playlist named \"{name}\""))?;
        let removed = copies::remove_copies(&dir, list);
        if removed.is_ok() {
          list.offline = false;
        }
        Ok(removed)
      })
    });
    self.refresh_home_playlists();
    match outcome {
      Ok(Ok(removed)) => {
        self.offline_jobs.retain(|job| job.playlist != name);
        self.set_status_message(
          format!("\"{name}\" is no longer offline; removed {removed} copies"),
          4,
        );
      }
      Ok(Err(error)) | Err(error) => {
        self.set_error_status_message(
          format!("Cannot remove offline copies of \"{name}\": {error:#}"),
          6,
        );
      }
    }
  }

  /// Sets the offline flag of playlist `name` in the file. False when that failed.
  fn write_offline_flag(&mut self, name: &str, offline: bool) -> bool {
    let outcome = super::playlist_pages::cross_playlists_path().and_then(|path| {
      store::update(&path, |file: &mut CrossFile| {
        let list = file
          .playlists
          .iter_mut()
          .find(|list| list.name == name)
          .ok_or_else(|| anyhow::anyhow!("no cross playlist named \"{name}\""))?;
        list.offline = offline;
        Ok(())
      })
    });
    match outcome {
      Ok(()) => {
        self.refresh_home_playlists();
        true
      }
      Err(error) => {
        self.set_error_status_message(format!("Cannot change \"{name}\": {error:#}"), 6);
        false
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::{DialogContext, View};
  use crate::core::cross_playlists::{store, CrossEntry};

  /// Writes a cross playlists file with the given playlists into `dir`, and points the store at it.
  fn file_with(dir: &tempfile::TempDir, playlists: Vec<(&str, Vec<CrossEntry>)>) -> PathBuf {
    let path = dir.path().join("cross_playlists.yml");
    let mut file = CrossFile::default();
    for (name, entries) in playlists {
      file.playlist_or_create(name).entries = entries;
    }
    store::save(&path, &file).unwrap();
    store::set_test_path(path.clone());
    path
  }

  fn entry(title: &str, local_path: Option<&str>) -> CrossEntry {
    CrossEntry {
      artist: "Artist".into(),
      title: title.into(),
      duration_ms: None,
      added: format!("2026-12-17T10:00:0{}Z", title.len() % 10),
      candidates: Default::default(),
      local_path: local_path.map(str::to_string),
    }
  }

  /// An app whose offline folder is `dir`, with playlist "Mix" holding the given entries.
  fn app_with_mix(dir: &tempfile::TempDir, offline: bool, entries: Vec<CrossEntry>) -> App {
    let path = file_with(dir, vec![("Mix", entries)]);
    let mut file = store::load(&path).unwrap();
    file.playlist_or_create("Mix").offline = offline;
    store::save(&path, &file).unwrap();
    let mut app = App::default();
    app.user_config.behavior.offline_dir = dir.path().join("offline").display().to_string();
    app.refresh_home_playlists();
    app.switch_view(View::Playlists);
    app
  }

  #[test]
  fn turning_a_playlist_offline_flags_it_and_starts_the_download() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_mix(&dir, false, vec![entry("One", None)]);
    app.toggle_offline_playlist("Mix");
    let file = store::load(&store::default_path().unwrap()).unwrap();
    assert!(file.playlist("Mix").unwrap().offline);
    assert!(app.cross_playlists()[0].offline);
  }

  #[test]
  fn turning_an_offline_playlist_off_asks_first_and_keeps_it_offline_on_no() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_mix(&dir, true, vec![entry("One", None)]);
    app.toggle_offline_playlist("Mix");
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::OfflineOffConfirm)
    );
    app.clear_dialog_state();
    app.pop_navigation_stack();
    let file = store::load(&store::default_path().unwrap()).unwrap();
    assert!(file.playlist("Mix").unwrap().offline);
  }

  #[test]
  fn turning_off_deletes_only_the_playlists_copies_and_clears_their_paths() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("offline").join("Mix");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("01 - Artist - One.m4a"), b"audio").unwrap();
    let mut app = app_with_mix(
      &dir,
      true,
      vec![entry("One", Some("Mix/01 - Artist - One.m4a"))],
    );
    app.view.dialog = Some("Mix".into());
    app.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::OfflineOffConfirm),
    );
    app.turn_off_offline_playlist("Mix");

    assert!(!folder.join("01 - Artist - One.m4a").exists());
    assert!(!folder.exists(), "the empty playlist folder goes");
    let file = store::load(&store::default_path().unwrap()).unwrap();
    let list = file.playlist("Mix").unwrap();
    assert!(!list.offline);
    assert_eq!(list.entries[0].local_path, None);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::Playlists);
  }

  #[test]
  fn a_running_download_blocks_turning_the_playlist_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_mix(&dir, true, vec![entry("One", None)]);
    assert!(app.begin_offline_job("Mix", 0, 1));
    app.toggle_offline_playlist("Mix");
    assert_eq!(app.get_current_route().id, RouteId::Playlists);
    assert!(app
      .status_message()
      .is_some_and(|message| message.contains("still downloading")));
  }

  #[test]
  fn a_second_download_of_the_same_playlist_does_not_start() {
    let mut app = App::default();
    assert!(app.begin_offline_job("Mix", 0, 3));
    assert!(!app.begin_offline_job("Mix", 0, 3));
    app.finish_offline_job("Mix", 1);
    assert!(app.begin_offline_job("Mix", 0, 3));
  }

  #[test]
  fn a_finished_job_keeps_its_failure_count_for_the_view() {
    let mut app = App::default();
    app.begin_offline_job("Mix", 0, 2);
    app.set_offline_job_progress("Mix", 2, 2, 1);
    app.finish_offline_job("Mix", 1);
    let job = app.offline_job("Mix").unwrap();
    assert!(!job.running);
    assert_eq!(job.failed, 1);
  }
}
