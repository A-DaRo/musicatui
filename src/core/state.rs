//! Persisted runtime state and app-managed mutable data.
//!
//! This is the machine-owned counterpart to `config.yml`. It holds values that
//! change as the app runs, or data the app manages directly, so ordinary config
//! edits do not churn every time volume, source, pane sizes, announcements, or
//! layout changes.

use crate::core::{
  limits::MAX_PLAYBAR_ROWS,
  pane::{Pane, PaneNode},
  source::Source,
};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "state.yml";
/// A scheduled save should retry because another writer holds the state lock.
#[derive(Debug)]
pub(crate) struct StateLockBusy;

impl std::fmt::Display for StateLockBusy {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str("runtime state is being saved by another writer")
  }
}

impl std::error::Error for StateLockBusy {}

/// Live runtime/app-managed state.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeState {
  pub first_run_complete: bool,
  pub volume_percent: u8,
  pub shuffle_enabled: bool,
  pub active_source: Source,
  pub seen_announcement_ids: Vec<String>,
  pub dismissed_announcements: Vec<String>,
  pub sidebar_width_percent: u8,
  pub playbar_height_rows: u16,
  pub library_height_percent: u8,
  pub pane_layout: PaneNode,
}

impl Default for RuntimeState {
  fn default() -> Self {
    Self {
      first_run_complete: false,
      volume_percent: 100,
      shuffle_enabled: false,
      active_source: Source::default(),
      seen_announcement_ids: Vec::new(),
      dismissed_announcements: Vec::new(),
      sidebar_width_percent: 20,
      playbar_height_rows: 6,
      library_height_percent: 30,
      pane_layout: PaneNode::default(),
    }
  }
}

impl RuntimeState {
  pub fn apply_persisted(&mut self, state: &PersistedRuntimeState) {
    if let Some(complete) = state.first_run_complete {
      self.first_run_complete = complete;
    } else if state.active_source.is_some() {
      self.first_run_complete = true;
    }
    if let Some(volume_percent) = state.volume_percent {
      self.volume_percent = volume_percent.min(100);
    }
    if let Some(shuffle_enabled) = state.shuffle_enabled {
      self.shuffle_enabled = shuffle_enabled;
    }
    if let Some(active_source) = state.active_source {
      self.active_source = active_source;
    }
    if let Some(seen_announcement_ids) = &state.seen_announcement_ids {
      self.seen_announcement_ids = sanitized_ids(seen_announcement_ids);
    }
    if let Some(dismissed_announcements) = &state.dismissed_announcements {
      self.dismissed_announcements = sanitized_ids(dismissed_announcements);
    }
    if let Some(sidebar_width_percent) = state.sidebar_width_percent {
      self.sidebar_width_percent = sidebar_width_percent.min(100);
    }
    if let Some(playbar_height_rows) = state.playbar_height_rows {
      self.playbar_height_rows = playbar_height_rows.min(MAX_PLAYBAR_ROWS);
    }
    if let Some(library_height_percent) = state.library_height_percent {
      self.library_height_percent = library_height_percent.min(100);
    }
    if let Some(mut pane_layout) = state.pane_layout.as_ref().and_then(PaneNode::sanitized) {
      pane_layout.close(Pane::NowPlaying);
      self.pane_layout = pane_layout;
    }
  }

  #[cfg(test)]
  pub fn to_persisted(&self) -> PersistedRuntimeState {
    PersistedRuntimeState {
      first_run_complete: Some(self.first_run_complete),
      volume_percent: Some(self.volume_percent.min(100)),
      shuffle_enabled: Some(self.shuffle_enabled),
      active_source: Some(self.active_source),
      seen_announcement_ids: Some(sanitized_ids(&self.seen_announcement_ids)),
      dismissed_announcements: Some(sanitized_ids(&self.dismissed_announcements)),
      sidebar_width_percent: Some(self.sidebar_width_percent.min(100)),
      playbar_height_rows: Some(self.playbar_height_rows.min(MAX_PLAYBAR_ROWS)),
      library_height_percent: Some(self.library_height_percent.min(100)),
      pane_layout: self.pane_layout.sanitized(),
    }
  }

  pub fn mark_announcement_seen(&mut self, announcement_id: impl Into<String>) {
    let id = announcement_id.into();
    if id.is_empty() {
      return;
    }

    if !self.seen_announcement_ids.iter().any(|seen| seen == &id) {
      self.seen_announcement_ids.push(id);
    }
  }
}

/// Optional state fields exactly as stored in `state.yml`.
///
/// Fields are optional so sparse or older `state.yml` files can overlay only the
/// values they contain onto runtime defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedRuntimeState {
  /// Missing in older releases; a saved source then counts as completed setup.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub first_run_complete: Option<bool>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub volume_percent: Option<u8>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub shuffle_enabled: Option<bool>,
  #[serde(
    skip_serializing_if = "Option::is_none",
    serialize_with = "source_config::serialize_option",
    deserialize_with = "source_config::deserialize_option"
  )]
  pub active_source: Option<Source>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub seen_announcement_ids: Option<Vec<String>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub dismissed_announcements: Option<Vec<String>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub sidebar_width_percent: Option<u8>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub playbar_height_rows: Option<u16>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub library_height_percent: Option<u8>,
  /// A layout this build cannot read (for example a pane from a newer release) loads as `None`.
  #[serde(
    skip_serializing_if = "Option::is_none",
    deserialize_with = "deserialize_pane_layout"
  )]
  pub pane_layout: Option<PaneNode>,
}

impl PersistedRuntimeState {
  pub fn volume_percent(volume_percent: u8) -> Self {
    Self {
      volume_percent: Some(volume_percent.min(100)),
      ..Default::default()
    }
  }

  pub fn active_source(active_source: Source) -> Self {
    Self {
      active_source: Some(active_source),
      ..Default::default()
    }
  }

  pub fn announcements(
    seen_announcement_ids: &[String],
    dismissed_announcements: &[String],
  ) -> Self {
    Self {
      seen_announcement_ids: Some(sanitized_ids(seen_announcement_ids)),
      dismissed_announcements: Some(sanitized_ids(dismissed_announcements)),
      ..Default::default()
    }
  }

  pub fn sidebar_width_percent(sidebar_width_percent: u8) -> Self {
    Self {
      sidebar_width_percent: Some(sidebar_width_percent.min(100)),
      ..Default::default()
    }
  }

  pub fn playbar_height_rows(playbar_height_rows: u16) -> Self {
    Self {
      playbar_height_rows: Some(playbar_height_rows.min(MAX_PLAYBAR_ROWS)),
      ..Default::default()
    }
  }

  pub fn library_height_percent(library_height_percent: u8) -> Self {
    Self {
      library_height_percent: Some(library_height_percent.min(100)),
      ..Default::default()
    }
  }

  pub fn pane_layout(pane_layout: &PaneNode) -> Self {
    Self {
      pane_layout: pane_layout.sanitized(),
      ..Default::default()
    }
  }

  pub fn merge_patch(&mut self, patch: &Self) {
    merge_state_patch(self, patch);
  }

  pub fn is_empty(&self) -> bool {
    self.first_run_complete.is_none()
      && self.volume_percent.is_none()
      && self.shuffle_enabled.is_none()
      && self.active_source.is_none()
      && self.seen_announcement_ids.is_none()
      && self.dismissed_announcements.is_none()
      && self.sidebar_width_percent.is_none()
      && self.playbar_height_rows.is_none()
      && self.library_height_percent.is_none()
      && self.pane_layout.is_none()
  }
}

/// Location of the app runtime-state file: `<state dir>/state.yml`.
pub fn default_state_path() -> Result<PathBuf> {
  crate::core::paths::app_state_dir()
    .map(|dir| dir.join(FILE_NAME))
    .ok_or_else(|| anyhow!("cannot resolve the musicatui state directory"))
}

/// Outcome of reading `state.yml` off disk, before deciding how to react to a
/// bad file. Loading (startup) surfaces a malformed file as an error, while
/// saving heals it; both share this classification so the read logic lives in
/// one place.
enum StateRead {
  /// The file is absent or blank; treat as empty state.
  Empty,
  /// The typed state and the original bytes for preserving an unreadable layout.
  Parsed(Box<PersistedRuntimeState>, Vec<u8>),
  /// The file was readable but its contents did not parse.
  Malformed(anyhow::Error),
  /// The file could not be read (permissions, other I/O error).
  Unreadable(anyhow::Error),
}

fn read_state(path: &Path) -> StateRead {
  // Read raw bytes so non-UTF-8 contents count as a corrupt file we can heal on
  // save, not an I/O error to propagate. `read_to_string` would fold invalid
  // UTF-8 (e.g. a write truncated mid-multibyte-character) into `ErrorKind`,
  // leaving it wedged forever.
  let bytes = match std::fs::read(path) {
    Ok(bytes) => bytes,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return StateRead::Empty,
    Err(error) => {
      return StateRead::Unreadable(
        anyhow::Error::new(error).context(format!("reading {}", path.display())),
      )
    }
  };

  let contents = match std::str::from_utf8(&bytes) {
    Ok(contents) => contents,
    Err(error) => {
      return StateRead::Malformed(
        anyhow::Error::new(error)
          .context(format!("malformed runtime state file: {}", path.display())),
      )
    }
  };

  if contents.trim().is_empty() {
    return StateRead::Empty;
  }

  match serde_yaml::from_str::<PersistedRuntimeState>(contents) {
    Ok(state) => StateRead::Parsed(Box::new(sanitized_persisted_state(&state)), bytes),
    Err(error) => StateRead::Malformed(
      anyhow::Error::new(error)
        .context(format!("malformed runtime state file: {}", path.display())),
    ),
  }
}

/// Load state. A missing file means empty state; malformed state is returned as
/// an error so callers can log and continue with config/default values.
pub fn load(path: &Path) -> Result<PersistedRuntimeState> {
  match read_state(path) {
    StateRead::Empty => Ok(PersistedRuntimeState::default()),
    StateRead::Parsed(state, _) => Ok(*state),
    StateRead::Malformed(error) | StateRead::Unreadable(error) => Err(error),
  }
}

/// Load existing state for a read-modify-write save, healing a corrupt file.
///
/// `save` re-reads `state.yml` before merging, so a malformed file would
/// otherwise wedge every future save forever and surface a UI error on each
/// runtime change (volume nudge, layout tweak). Mirror the `config.yml`
/// fallback: move the unreadable file aside to `state.yml.bak` (best effort),
/// warn, and continue from empty state. A genuine read failure is still
/// propagated so a transient error never discards good data by overwriting it
/// with defaults.
fn load_for_save(path: &Path) -> Result<(PersistedRuntimeState, Vec<u8>)> {
  match read_state(path) {
    StateRead::Empty => Ok(Default::default()),
    StateRead::Parsed(state, contents) => Ok((*state, contents)),
    StateRead::Malformed(error) => {
      let backup = path.with_extension("yml.bak");
      match std::fs::rename(path, &backup) {
        Ok(()) => log::warn!(
          "[state] {error:#}; backed up to {} and starting from defaults",
          backup.display()
        ),
        Err(rename_error) => log::warn!(
          "[state] {error:#}; could not back up to {} ({rename_error}); overwriting with defaults",
          backup.display()
        ),
      }
      Ok(Default::default())
    }
    StateRead::Unreadable(error) => Err(error),
  }
}

/// Save a state patch atomically and privately.
///
/// Runtime saves are intentionally read-modify-write: most save call sites only
/// own one field, so blindly writing a whole in-memory snapshot would clobber
/// updates made by another running instance.
pub fn save(path: &Path, state: &PersistedRuntimeState) -> Result<()> {
  save_with_lock(path, state, true)
}

pub(crate) fn save_with_lock(
  path: &Path,
  state: &PersistedRuntimeState,
  wait_for_lock: bool,
) -> Result<()> {
  update_state(path, wait_for_lock, |merged| {
    merge_state_patch(merged, state);
    Ok(())
  })
}

/// Create the initial state without replacing state another launch saved first.
pub(crate) fn save_initial(path: &Path, state: &PersistedRuntimeState) -> Result<()> {
  with_state_lock(path, true, |target| {
    write_state(
      target,
      state,
      &[],
      crate::core::auth::write_private_file_if_absent,
    )
  })
}

fn update_state(
  path: &Path,
  wait_for_lock: bool,
  update: impl FnOnce(&mut PersistedRuntimeState) -> Result<()>,
) -> Result<()> {
  with_state_lock(path, wait_for_lock, |target| {
    let (mut state, contents) = load_for_save(target)?;
    update(&mut state)?;
    write_state(
      target,
      &state,
      &contents,
      crate::core::auth::write_private_file_atomic,
    )
  })
}

fn with_state_lock(
  path: &Path,
  wait_for_lock: bool,
  write: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
  let target = crate::core::auth::resolve_file_target(path)?;
  if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
    crate::core::paths::ensure_private_dir(dir)
      .with_context(|| format!("preparing to write {}", path.display()))?;
  }

  // The lock stays on a separate file across renames of the state file. Use
  // the resolved target so writers through symlinks take the same lock.
  let mut lock_path = target.as_os_str().to_os_string();
  lock_path.push(".lock");
  let mut options = std::fs::File::options();
  options.write(true).create(true).truncate(false);
  #[cfg(unix)]
  {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
  }
  let lock = options
    .open(lock_path)
    .with_context(|| format!("opening state lock for {}", target.display()))?;
  let acquired = if wait_for_lock {
    lock.lock()
  } else {
    match lock.try_lock() {
      Ok(()) => Ok(()),
      Err(std::fs::TryLockError::WouldBlock) => return Err(StateLockBusy.into()),
      Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
  };
  acquired.with_context(|| format!("locking {}", target.display()))?;

  write(&target)
}

fn write_state(
  path: &Path,
  state: &PersistedRuntimeState,
  contents: &[u8],
  write: impl FnOnce(&Path, &[u8]) -> Result<()>,
) -> Result<()> {
  let state = sanitized_persisted_state(state);
  let saved_layout = if state.pane_layout.is_none() && !contents.is_empty() {
    // A newer layout can be unusable in this build. Keep its YAML until a
    // layout patch supplies a replacement.
    #[derive(Deserialize)]
    struct SavedPaneLayout {
      pane_layout: Option<serde_yaml::Value>,
    }
    serde_yaml::from_slice::<SavedPaneLayout>(contents)
      .with_context(|| format!("reading the saved pane layout from {}", path.display()))?
      .pane_layout
  } else {
    None
  };
  let yaml = if let Some(layout) = saved_layout {
    let mut values = serde_yaml::to_value(&state).context("serializing runtime state")?;
    values["pane_layout"] = layout;
    serde_yaml::to_string(&values)
  } else {
    serde_yaml::to_string(&state)
  }
  .context("serializing runtime state")?;
  write(path, yaml.as_bytes()).with_context(|| format!("writing {}", path.display()))
}

fn sanitized_persisted_state(state: &PersistedRuntimeState) -> PersistedRuntimeState {
  PersistedRuntimeState {
    first_run_complete: state.first_run_complete,
    volume_percent: state.volume_percent.map(|volume| volume.min(100)),
    shuffle_enabled: state.shuffle_enabled,
    active_source: state.active_source,
    seen_announcement_ids: state.seen_announcement_ids.as_deref().map(sanitized_ids),
    dismissed_announcements: state.dismissed_announcements.as_deref().map(sanitized_ids),
    sidebar_width_percent: state.sidebar_width_percent.map(|width| width.min(100)),
    playbar_height_rows: state
      .playbar_height_rows
      .map(|rows| rows.min(MAX_PLAYBAR_ROWS)),
    library_height_percent: state.library_height_percent.map(|height| height.min(100)),
    pane_layout: state.pane_layout.as_ref().and_then(PaneNode::sanitized),
  }
}

fn merge_state_patch(merged: &mut PersistedRuntimeState, patch: &PersistedRuntimeState) {
  if let Some(complete) = patch.first_run_complete {
    // A stale initial save must not undo a picker another instance completed.
    merged.first_run_complete = Some(merged.first_run_complete.unwrap_or(false) || complete);
  }
  if let Some(volume_percent) = patch.volume_percent {
    merged.volume_percent = Some(volume_percent.min(100));
  }
  if let Some(shuffle_enabled) = patch.shuffle_enabled {
    merged.shuffle_enabled = Some(shuffle_enabled);
  }
  if let Some(active_source) = patch.active_source {
    merged.active_source = Some(active_source);
  }
  if let Some(seen_announcement_ids) = &patch.seen_announcement_ids {
    merged.seen_announcement_ids = Some(merged_ids(
      merged.seen_announcement_ids.as_deref().unwrap_or(&[]),
      seen_announcement_ids,
    ));
  }
  if let Some(dismissed_announcements) = &patch.dismissed_announcements {
    merged.dismissed_announcements = Some(merged_ids(
      merged.dismissed_announcements.as_deref().unwrap_or(&[]),
      dismissed_announcements,
    ));
  }
  if let Some(sidebar_width_percent) = patch.sidebar_width_percent {
    merged.sidebar_width_percent = Some(sidebar_width_percent.min(100));
  }
  if let Some(playbar_height_rows) = patch.playbar_height_rows {
    merged.playbar_height_rows = Some(playbar_height_rows.min(MAX_PLAYBAR_ROWS));
  }
  if let Some(library_height_percent) = patch.library_height_percent {
    merged.library_height_percent = Some(library_height_percent.min(100));
  }
  if let Some(pane_layout) = patch.pane_layout.as_ref().and_then(PaneNode::sanitized) {
    merged.pane_layout = Some(pane_layout);
  }
}

fn deserialize_pane_layout<'de, D>(deserializer: D) -> Result<Option<PaneNode>, D::Error>
where
  D: serde::Deserializer<'de>,
{
  deserialize_lenient(deserializer, "pane_layout", |layout: PaneNode| {
    layout.sanitized()
  })
}

/// Reads an optional field that falls back to None when it does not parse.
fn deserialize_lenient<'de, D, T>(
  deserializer: D,
  field: &str,
  sanitize: impl FnOnce(T) -> Option<T>,
) -> Result<Option<T>, D::Error>
where
  D: serde::Deserializer<'de>,
  T: serde::de::DeserializeOwned,
{
  let value = Option::<serde_yaml::Value>::deserialize(deserializer)?;
  Ok(
    value.and_then(|value| match serde_yaml::from_value::<T>(value) {
      Ok(parsed) => sanitize(parsed),
      Err(e) => {
        log::warn!("[state] ignoring an unreadable {field}: {e}");
        None
      }
    }),
  )
}

fn sanitized_ids(ids: &[String]) -> Vec<String> {
  ids
    .iter()
    .map(|id| id.trim().to_string())
    .filter(|id| !id.is_empty())
    .collect()
}

fn merged_ids(existing: &[String], incoming: &[String]) -> Vec<String> {
  let mut seen = std::collections::HashSet::new();
  existing
    .iter()
    .chain(incoming.iter())
    .filter_map(|id| {
      let id = id.trim();
      if id.is_empty() || !seen.insert(id.to_string()) {
        return None;
      }
      Some(id.to_string())
    })
    .collect()
}

mod source_config {
  use super::Source;
  use serde::{Deserialize, Deserializer, Serializer};

  pub(super) fn serialize_option<S>(
    source: &Option<Source>,
    serializer: S,
  ) -> Result<S::Ok, S::Error>
  where
    S: Serializer,
  {
    match source {
      Some(source) => serializer.serialize_some(source.to_config_str()),
      None => serializer.serialize_none(),
    }
  }

  pub(super) fn deserialize_option<'de, D>(deserializer: D) -> Result<Option<Source>, D::Error>
  where
    D: Deserializer<'de>,
  {
    Option::<String>::deserialize(deserializer)
      .map(|source| source.map(|source| Source::from_config_str(&source)))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::pane::{Pane, SplitAxis};

  #[test]
  fn first_run_completion_survives_sparse_state_saves() {
    for complete in [false, true] {
      let dir = tempfile::tempdir().unwrap();
      let path = dir.path().join("state.yml");
      let initial = PersistedRuntimeState {
        first_run_complete: Some(complete),
        active_source: Some(Source::YouTube),
        ..Default::default()
      };
      assert!(!initial.is_empty());
      save(&path, &initial).unwrap();
      save(&path, &PersistedRuntimeState::volume_percent(42)).unwrap();
      save(
        &path,
        &PersistedRuntimeState::active_source(Source::YouTube),
      )
      .unwrap();

      let saved = load(&path).unwrap();
      assert_eq!(saved.first_run_complete, Some(complete));
      assert_eq!(saved.volume_percent, Some(42));
      let mut runtime = RuntimeState::default();
      runtime.apply_persisted(&saved);
      runtime.apply_persisted(&PersistedRuntimeState::volume_percent(50));
      assert_eq!(runtime.first_run_complete, complete);
      assert_eq!(runtime.to_persisted().first_run_complete, Some(complete));
    }
  }

  #[test]
  fn a_stale_initial_save_cannot_undo_completed_setup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    let initial = RuntimeState::default().to_persisted();
    save(
      &path,
      &PersistedRuntimeState {
        first_run_complete: Some(true),
        ..PersistedRuntimeState::active_source(Source::YouTube)
      },
    )
    .unwrap();
    save_initial(&path, &initial).unwrap();
    let saved = load(&path).unwrap();
    assert_eq!(saved.first_run_complete, Some(true));
    assert_eq!(saved.active_source, Some(Source::YouTube));
  }

  fn lyrics_beside_main() -> PaneNode {
    let mut layout = PaneNode::default();
    layout.detach(Pane::Main, Pane::Lyrics, SplitAxis::Horizontal);
    layout
  }

  #[test]
  fn the_pane_layout_saves_as_a_sparse_patch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    save(&path, &PersistedRuntimeState::volume_percent(42)).unwrap();

    save(
      &path,
      &PersistedRuntimeState::pane_layout(&lyrics_beside_main()),
    )
    .unwrap();

    let loaded = load(&path).unwrap();
    assert_eq!(loaded.volume_percent, Some(42));
    let mut runtime = RuntimeState::default();
    runtime.apply_persisted(&loaded);
    assert_eq!(runtime.pane_layout, lyrics_beside_main());
  }

  #[test]
  fn an_unreadable_pane_layout_loads_as_none_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    std::fs::write(
      &path,
      "volume_percent: 42\npane_layout:\n  axis: vertical\n  percent: 50\n  first: main\n  second: hologram\n",
    )
    .unwrap();

    let loaded = load(&path).unwrap();

    assert_eq!(loaded.volume_percent, Some(42));
    assert_eq!(loaded.pane_layout, None);
  }

  #[test]
  fn an_unrelated_patch_preserves_an_unrecognized_pane_layout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    let yaml = "volume_percent: 20\npane_layout:\n  axis: vertical\n  percent: 50\n  first: main\n  second: future_pane\n";
    std::fs::write(&path, yaml).unwrap();
    let previous: serde_yaml::Value = serde_yaml::from_str(yaml).unwrap();
    assert!(load(&path).unwrap().pane_layout.is_none());

    save(&path, &PersistedRuntimeState::volume_percent(30)).unwrap();

    let current: serde_yaml::Value =
      serde_yaml::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(current["volume_percent"].as_u64(), Some(30));
    assert_eq!(current["pane_layout"], previous["pane_layout"]);

    let layout = lyrics_beside_main();
    save(&path, &PersistedRuntimeState::pane_layout(&layout)).unwrap();
    assert_eq!(load(&path).unwrap().pane_layout, Some(layout));
  }

  #[test]
  fn a_now_playing_leaf_in_the_tui_layout_is_dropped_on_load() {
    let mut layout = lyrics_beside_main();
    layout.detach(Pane::Lyrics, Pane::NowPlaying, SplitAxis::Vertical);
    let persisted = PersistedRuntimeState::pane_layout(&layout);

    let mut runtime = RuntimeState::default();
    runtime.apply_persisted(&persisted);

    assert_eq!(runtime.pane_layout, lyrics_beside_main());
  }

  #[test]
  fn missing_file_loads_as_empty_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");

    assert_eq!(load(&path).unwrap(), PersistedRuntimeState::default());
  }

  #[test]
  fn state_naming_a_removed_source_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    std::fs::write(
      &path,
      "volume_percent: 55\nactive_source: Radio\nradio_stations: [{name: Alpha, url: 'https://example.test/alpha'}]\nqobuz_bundle_cache: {bundle_version: a, app_id: b, app_secret: c, oauth_key: d}\n",
    )
    .unwrap();
    let loaded = load(&path).unwrap();
    assert_eq!(loaded.volume_percent, Some(55));
    assert_eq!(loaded.active_source, Some(Source::default()));
  }

  #[test]
  fn an_old_state_file_with_spotify_and_pin_keys_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    std::fs::write(
      &path,
      "volume_percent: 30\nactive_source: Spotify\nplaylist_sidebar_order: recently_played\npinned_playlists: ['spotify:playlist:abc']\nplaylist_pin_accounts: {'spotify:playlist:abc': acct}\npitch_view_chosen: false\ncommunity_pin_prompt_shown: true\nspotify_device_id: dev\n",
    )
    .unwrap();

    let loaded = load(&path).unwrap();
    assert_eq!(loaded.volume_percent, Some(30));
    assert_eq!(loaded.active_source, Some(Source::YouTube));
  }

  #[test]
  fn state_round_trips_all_runtime_attributes() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("musicatui").join("state.yml");
    let state = PersistedRuntimeState {
      first_run_complete: Some(true),
      volume_percent: Some(42),
      shuffle_enabled: Some(true),
      active_source: Some(Source::YouTube),
      seen_announcement_ids: Some(vec!["a".to_string(), "b".to_string()]),
      dismissed_announcements: Some(vec!["old".to_string()]),
      sidebar_width_percent: Some(25),
      playbar_height_rows: Some(7),
      library_height_percent: Some(35),
      pane_layout: Some(lyrics_beside_main()),
    };

    save(&path, &state).unwrap();

    let yaml = std::fs::read_to_string(&path).unwrap();
    assert!(yaml.contains("active_source: YouTube"));
    assert_eq!(load(&path).unwrap(), state);

    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      let dir_mode = std::fs::metadata(path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
      let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
      assert_eq!(dir_mode, 0o700);
      assert_eq!(file_mode, 0o600);
    }
  }

  #[test]
  fn an_old_state_file_with_key_tiers_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    std::fs::write(
      &path,
      "volume_percent: 30\nclient_key_tiers:\n  abc: restricted2026\n",
    )
    .unwrap();

    assert_eq!(load(&path).unwrap().volume_percent, Some(30));
  }

  #[test]
  fn state_load_and_save_caps_playbar_height_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    std::fs::write(
      &path,
      format!("playbar_height_rows: {}\n", MAX_PLAYBAR_ROWS + 10),
    )
    .unwrap();

    assert_eq!(
      load(&path).unwrap().playbar_height_rows,
      Some(MAX_PLAYBAR_ROWS)
    );

    save(
      &path,
      &PersistedRuntimeState {
        volume_percent: Some(40),
        ..Default::default()
      },
    )
    .unwrap();

    assert_eq!(
      load(&path).unwrap().playbar_height_rows,
      Some(MAX_PLAYBAR_ROWS)
    );
  }

  #[test]
  fn state_save_merges_sparse_patches_without_clobbering_unmentioned_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");

    let existing = PersistedRuntimeState {
      volume_percent: Some(20),
      active_source: Some(Source::YouTube),
      seen_announcement_ids: Some(vec!["first".to_string()]),
      ..Default::default()
    };
    save(&path, &existing).unwrap();

    let patch = PersistedRuntimeState {
      shuffle_enabled: Some(true),
      seen_announcement_ids: Some(vec!["second".to_string()]),
      ..Default::default()
    };
    save(&path, &patch).unwrap();

    assert_eq!(
      load(&path).unwrap(),
      PersistedRuntimeState {
        volume_percent: Some(20),
        shuffle_enabled: Some(true),
        active_source: Some(Source::YouTube),
        seen_announcement_ids: Some(vec!["first".to_string(), "second".to_string()]),
        ..Default::default()
      }
    );
  }

  #[test]
  fn concurrent_saves_preserve_both_disjoint_patches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    // A larger state file increases the chance that the two saves overlap.
    save(
      &path,
      &PersistedRuntimeState {
        seen_announcement_ids: Some((0..16_384).map(|n| format!("notice-{n}")).collect()),
        ..Default::default()
      },
    )
    .unwrap();
    let start = std::sync::Barrier::new(2);

    std::thread::scope(|scope| {
      let volume = scope.spawn(|| {
        start.wait();
        save(&path, &PersistedRuntimeState::volume_percent(42))
      });
      let shuffle = scope.spawn(|| {
        start.wait();
        save(
          &path,
          &PersistedRuntimeState {
            shuffle_enabled: Some(true),
            ..Default::default()
          },
        )
      });
      volume.join().unwrap().unwrap();
      shuffle.join().unwrap().unwrap();
    });

    let saved = load(&path).unwrap();
    assert_eq!(saved.volume_percent, Some(42));
    assert_eq!(saved.shuffle_enabled, Some(true));
  }

  #[test]
  fn save_heals_a_malformed_state_file_and_keeps_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    let garbage = "this: is: not: valid: yaml: [\n";
    std::fs::write(&path, garbage).unwrap();

    // A malformed file makes `load` fail, but `save` must still succeed.
    assert!(load(&path).is_err());
    save(&path, &PersistedRuntimeState::volume_percent(42)).unwrap();

    // The corrupt bytes are preserved next to the healed file, untouched.
    let backup = path.with_extension("yml.bak");
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), garbage);

    // The rewritten file parses and reflects the patch, starting from defaults.
    assert_eq!(
      load(&path).unwrap(),
      PersistedRuntimeState {
        volume_percent: Some(42),
        ..Default::default()
      }
    );
  }

  #[test]
  fn save_heals_a_non_utf8_state_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");
    // A write truncated mid-multibyte-character leaves invalid UTF-8 on disk.
    let garbage = b"volume_percent: 5\xff\xfe";
    std::fs::write(&path, garbage).unwrap();

    assert!(load(&path).is_err());
    save(&path, &PersistedRuntimeState::volume_percent(42)).unwrap();

    let backup = path.with_extension("yml.bak");
    assert_eq!(std::fs::read(&backup).unwrap(), garbage);
    assert_eq!(
      load(&path).unwrap(),
      PersistedRuntimeState {
        volume_percent: Some(42),
        ..Default::default()
      }
    );
  }

  #[test]
  fn save_leaves_no_temporary_files_behind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.yml");

    save(&path, &PersistedRuntimeState::volume_percent(30)).unwrap();

    let has_temp = std::fs::read_dir(dir.path())
      .unwrap()
      .filter_map(Result::ok)
      .any(|entry| entry.file_name().to_string_lossy().contains(".tmp"));
    assert!(!has_temp, "atomic save left a temporary file behind");
  }

  #[test]
  fn persisted_runtime_state_builds_sparse_patches() {
    let mut patch = PersistedRuntimeState::volume_percent(120);
    patch.merge_patch(&PersistedRuntimeState::active_source(Source::SoundCloud));
    patch.merge_patch(&PersistedRuntimeState::playbar_height_rows(
      MAX_PLAYBAR_ROWS + 10,
    ));

    assert_eq!(
      patch,
      PersistedRuntimeState {
        volume_percent: Some(100),
        active_source: Some(Source::SoundCloud),
        playbar_height_rows: Some(MAX_PLAYBAR_ROWS),
        ..Default::default()
      }
    );
  }

  #[test]
  fn runtime_state_applies_and_sanitizes_persisted_values() {
    let state = PersistedRuntimeState {
      volume_percent: Some(150),
      active_source: Some(Source::SoundCloud),
      seen_announcement_ids: Some(vec![" seen ".to_string(), " ".to_string()]),
      sidebar_width_percent: Some(120),
      playbar_height_rows: Some(MAX_PLAYBAR_ROWS + 10),
      library_height_percent: Some(101),
      ..Default::default()
    };

    let mut runtime = RuntimeState::default();
    runtime.apply_persisted(&state);

    assert_eq!(runtime.volume_percent, 100);
    assert_eq!(runtime.active_source, Source::SoundCloud);
    assert_eq!(runtime.seen_announcement_ids, vec!["seen"]);
    assert_eq!(runtime.sidebar_width_percent, 100);
    assert_eq!(runtime.playbar_height_rows, MAX_PLAYBAR_ROWS);
    assert_eq!(runtime.library_height_percent, 100);
  }
}
