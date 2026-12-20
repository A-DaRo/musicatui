//! Short-lived upgrade shims for moving old on-disk shapes into current state.
//!
//! Keep each migration isolated here so it can be deleted cleanly once the
//! minimum supported upgrade path no longer includes the legacy release.

use crate::core::source::Source;
use crate::core::state::{PersistedRuntimeState, RuntimeState};
use anyhow::{anyhow, Context, Result};
use serde_yaml::{Mapping, Value};
use std::{fs, path::Path};

const LEGACY_STATE_FILE_RELATIVE_PATHS: [&str; 4] = [
  "last_session.yml",
  "history/listens.jsonl",
  "history/last_recap_at.txt",
  "history/last_synced_at.txt",
];

/// Move app-managed files that used to live under the XDG config directory into
/// the XDG state directory.
///
/// This intentionally never overwrites an existing state file: once the new
/// path has data, merging the old file is file-format-specific and unsafe for a
/// generic shim. Run once at startup and remove after the config-to-state
/// upgrade window closes.
pub(crate) fn apply_legacy_state_file_migrations() -> Result<()> {
  let Some(config_dir) = crate::core::paths::app_config_dir() else {
    return Ok(());
  };
  let state_dir = crate::core::paths::app_state_dir()
    .ok_or_else(|| anyhow!("cannot resolve the musicatui state directory"))?;
  crate::core::paths::ensure_private_dir(&state_dir)?;

  for relative_path in LEGACY_STATE_FILE_RELATIVE_PATHS {
    migrate_legacy_path_if_unclaimed(
      &config_dir.join(relative_path),
      &state_dir.join(relative_path),
    )?;
  }

  Ok(())
}

pub(crate) fn migrate_legacy_path_if_unclaimed(
  legacy_path: &Path,
  state_path: &Path,
) -> Result<bool> {
  if path_exists(state_path)? || !path_exists(legacy_path)? {
    return Ok(false);
  }

  if let Some(parent) = state_path.parent() {
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
  }

  match fs::rename(legacy_path, state_path) {
    Ok(()) => {
      log::info!(
        "migrated legacy app data from {} to {}",
        legacy_path.display(),
        state_path.display()
      );
      Ok(true)
    }
    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
    Err(rename_error) => {
      if !copy_legacy_path_if_unclaimed(legacy_path, state_path, &rename_error)? {
        return Ok(false);
      }
      remove_legacy_path_after_migration(legacy_path, state_path);
      log::info!(
        "migrated legacy app data from {} to {}",
        legacy_path.display(),
        state_path.display()
      );
      Ok(true)
    }
  }
}

fn copy_legacy_path_if_unclaimed(
  legacy_path: &Path,
  state_path: &Path,
  rename_error: &std::io::Error,
) -> Result<bool> {
  let metadata = match fs::symlink_metadata(legacy_path) {
    Ok(metadata) => metadata,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
    Err(error) => {
      return Err(error).with_context(|| format!("checking {}", legacy_path.display()));
    }
  };

  if metadata.is_dir() {
    return copy_legacy_dir_if_unclaimed(legacy_path, state_path, rename_error);
  }

  let mut source = match fs::File::open(legacy_path) {
    Ok(file) => file,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
    Err(error) => {
      return Err(error).with_context(|| format!("opening {}", legacy_path.display()));
    }
  };
  let mut target_options = fs::OpenOptions::new();
  target_options.write(true).create_new(true);
  #[cfg(unix)]
  {
    use std::os::unix::fs::OpenOptionsExt;
    target_options.mode(0o600);
  }
  let mut target = match target_options.open(state_path) {
    Ok(file) => file,
    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
    Err(error) => {
      return Err(error).with_context(|| {
        format!(
          "renaming {} to {} failed ({rename_error}); creating copy target also failed",
          legacy_path.display(),
          state_path.display()
        )
      });
    }
  };

  if let Err(error) = std::io::copy(&mut source, &mut target) {
    let _ = fs::remove_file(state_path);
    return Err(error).with_context(|| {
      format!(
        "renaming {} to {} failed ({rename_error}); copying fallback also failed",
        legacy_path.display(),
        state_path.display()
      )
    });
  }

  Ok(true)
}

fn copy_legacy_dir_if_unclaimed(
  legacy_path: &Path,
  state_path: &Path,
  rename_error: &std::io::Error,
) -> Result<bool> {
  match fs::create_dir(state_path) {
    Ok(()) => set_private_dir_permissions(state_path)?,
    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
    Err(error) => {
      return Err(error).with_context(|| {
        format!(
          "renaming {} to {} failed ({rename_error}); creating copy target also failed",
          legacy_path.display(),
          state_path.display()
        )
      });
    }
  }

  if let Err(error) = copy_dir_contents(legacy_path, state_path) {
    let _ = fs::remove_dir_all(state_path);
    return Err(error);
  }

  Ok(true)
}

fn create_private_dir(path: &Path) -> Result<()> {
  fs::create_dir(path).with_context(|| format!("creating {}", path.display()))?;
  set_private_dir_permissions(path)
}

fn set_private_dir_permissions(path: &Path) -> Result<()> {
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
      .with_context(|| format!("setting private permissions on {}", path.display()))?;
  }
  // Windows scopes %APPDATA% to the user already; nothing to tighten.
  #[cfg(not(unix))]
  let _ = path;

  Ok(())
}

fn copy_dir_contents(legacy_path: &Path, state_path: &Path) -> Result<()> {
  for entry in
    fs::read_dir(legacy_path).with_context(|| format!("reading {}", legacy_path.display()))?
  {
    let entry = entry?;
    let source = entry.path();
    let target = state_path.join(entry.file_name());
    let file_type = entry
      .file_type()
      .with_context(|| format!("checking {}", source.display()))?;

    if file_type.is_symlink() {
      continue;
    }

    if file_type.is_dir() {
      create_private_dir(&target)?;
      copy_dir_contents(&source, &target)?;
    } else {
      fs::copy(&source, &target).with_context(|| {
        format!(
          "copying legacy app data from {} to {}",
          source.display(),
          target.display()
        )
      })?;
    }
  }

  Ok(())
}

fn remove_legacy_path_after_migration(legacy_path: &Path, state_path: &Path) {
  let remove_result = match fs::symlink_metadata(legacy_path) {
    Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(legacy_path),
    Ok(_) => fs::remove_file(legacy_path),
    Err(error) => Err(error),
  };

  match remove_result {
    Ok(()) => {}
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
    Err(error) => log::warn!(
      "migrated {} to {}, but failed to remove the legacy file: {}",
      legacy_path.display(),
      state_path.display(),
      error
    ),
  }
}

/// Seed runtime-state fields that used to live under `behavior` in `config.yml`.
///
/// This reads the raw YAML rather than `BehaviorConfigString` because those
/// fields were removed from the typed config. Remove this after the
/// legacy upgrade path no longer needs to be supported.
pub(crate) fn apply_legacy_config_runtime_state_migration(
  path: &Path,
  runtime_state: &mut RuntimeState,
  persisted_state: &PersistedRuntimeState,
) -> Result<PersistedRuntimeState> {
  let Some(config) = read_config_value(path)? else {
    return Ok(PersistedRuntimeState::default());
  };
  let Some(behavior) = behavior_mapping(&config) else {
    return Ok(PersistedRuntimeState::default());
  };

  let mut patch = PersistedRuntimeState::default();
  if persisted_state.active_source.is_none() {
    if let Some(source) = behavior
      .get(yaml_key("active_source"))
      .and_then(source_from_value)
    {
      runtime_state.active_source = source;
      patch.active_source = Some(source);
    }
  }
  if persisted_state.shuffle_enabled.is_none() {
    if let Some(shuffle_enabled) = behavior
      .get(yaml_key("shuffle_enabled"))
      .and_then(Value::as_bool)
    {
      runtime_state.shuffle_enabled = shuffle_enabled;
      patch.shuffle_enabled = Some(shuffle_enabled);
    }
  }
  if persisted_state.seen_announcement_ids.is_none() {
    if let Some(ids) = behavior
      .get(yaml_key("seen_announcement_ids"))
      .and_then(string_sequence)
    {
      runtime_state.seen_announcement_ids = ids.clone();
      patch.seen_announcement_ids = Some(ids);
    }
  }
  if persisted_state.dismissed_announcements.is_none() {
    if let Some(ids) = behavior
      .get(yaml_key("dismissed_announcements"))
      .and_then(string_sequence)
    {
      runtime_state.dismissed_announcements = ids.clone();
      patch.dismissed_announcements = Some(ids);
    }
  }

  Ok(patch)
}

/// The folder name this player used before it was renamed.
const OLD_APP_DIR: &str = "spotatui";

/// Copies the config, state and cache folders kept under the player's old name to the new
/// name, each once: only when the old folder exists and the new one does not. The old folders
/// are left as they are. Runs before anything creates the new folders (the instance lock
/// lives in the state folder).
pub(crate) fn copy_renamed_app_dirs() {
  let dirs = [
    crate::core::paths::app_config_dir(),
    crate::core::paths::app_state_dir(),
    crate::core::paths::app_cache_dir(),
  ];
  for new_dir in dirs.into_iter().flatten() {
    let old_dir = new_dir.with_file_name(OLD_APP_DIR);
    match copy_dir_if_unclaimed(&old_dir, &new_dir) {
      Ok(true) => log::info!(
        "[rename] copied {} to {}",
        old_dir.display(),
        new_dir.display()
      ),
      Ok(false) => {}
      Err(error) => log::warn!("[rename] cannot copy {}: {error:#}", old_dir.display()),
    }
  }
}

/// Copies the folder `old` to `new` when `old` is a folder and nothing is at `new`. The copy
/// is built next to `new` and renamed into place, so an interrupted copy leaves no `new`
/// behind and is simply done again on the next launch.
fn copy_dir_if_unclaimed(old: &Path, new: &Path) -> Result<bool> {
  if path_exists(new)? || !old.is_dir() {
    return Ok(false);
  }
  let partial = new.with_file_name(format!(
    ".{}.copying",
    new.file_name().and_then(|n| n.to_str()).unwrap_or("dir")
  ));
  if path_exists(&partial)? {
    fs::remove_dir_all(&partial).with_context(|| format!("clearing {}", partial.display()))?;
  }
  copy_tree(old, &partial)?;
  fs::rename(&partial, new).with_context(|| format!("moving {} into place", new.display()))?;
  Ok(true)
}

/// Copies a folder tree: folders and files keep their permissions, links are recreated as
/// links, and anything else (a socket, a pipe) is skipped.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
  fs::create_dir(to).with_context(|| format!("creating {}", to.display()))?;
  fs::set_permissions(to, fs::metadata(from)?.permissions())?;
  for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
    let entry = entry?;
    let kind = entry.file_type()?;
    let target = to.join(entry.file_name());
    if kind.is_dir() {
      copy_tree(&entry.path(), &target)?;
    } else if kind.is_file() {
      fs::copy(entry.path(), &target)
        .with_context(|| format!("copying {}", entry.path().display()))?;
    } else if kind.is_symlink() {
      #[cfg(unix)]
      std::os::unix::fs::symlink(fs::read_link(entry.path())?, &target)?;
    }
  }
  Ok(())
}

fn path_exists(path: &Path) -> Result<bool> {
  match fs::symlink_metadata(path) {
    Ok(_) => Ok(true),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
    Err(error) => Err(error).with_context(|| format!("checking {}", path.display())),
  }
}

fn read_config_value(path: &Path) -> Result<Option<Value>> {
  let config_yml = match fs::read_to_string(path) {
    Ok(config_yml) => config_yml,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
    Err(e) => return Err(e.into()),
  };
  if config_yml.trim().is_empty() {
    return Ok(None);
  }

  Ok(Some(serde_yaml::from_str(&config_yml)?))
}

fn behavior_mapping(config: &Value) -> Option<&Mapping> {
  config
    .as_mapping()
    .and_then(|map| map.get(yaml_key("behavior")))
    .and_then(Value::as_mapping)
}

fn yaml_key(key: &str) -> Value {
  Value::String(key.to_string())
}

fn source_from_value(value: &Value) -> Option<Source> {
  let source = value.as_str()?.trim();
  if source.is_empty() {
    return None;
  }

  Some(Source::from_config_str(source))
}

fn string_sequence(value: &Value) -> Option<Vec<String>> {
  value.as_sequence().map(|items| {
    items
      .iter()
      .filter_map(Value::as_str)
      .map(|id| id.trim().to_string())
      .filter(|id| !id.is_empty())
      .collect()
  })
}

#[cfg(test)]
mod tests {
  #[test]
  fn an_old_app_folder_is_copied_once_and_left_in_place() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join(super::OLD_APP_DIR);
    let new = root.path().join("musicatui");
    std::fs::create_dir_all(old.join("plugins")).unwrap();
    std::fs::write(old.join("config.yml"), "behavior: {}\n").unwrap();
    std::fs::write(old.join("plugins/a.lua"), "-- a").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink("config.yml", old.join("link.yml")).unwrap();

    assert!(super::copy_dir_if_unclaimed(&old, &new).unwrap());
    assert_eq!(
      std::fs::read_to_string(new.join("config.yml")).unwrap(),
      "behavior: {}\n"
    );
    assert_eq!(
      std::fs::read_to_string(new.join("plugins/a.lua")).unwrap(),
      "-- a"
    );
    assert_eq!(
      std::fs::read_link(new.join("link.yml")).unwrap(),
      std::path::PathBuf::from("config.yml")
    );
    assert_eq!(
      std::fs::metadata(&new).unwrap().permissions().mode() & 0o777,
      0o700
    );
    assert!(old.join("config.yml").is_file(), "the old folder stays");
    assert!(!root.path().join(".musicatui.copying").exists());

    std::fs::write(new.join("config.yml"), "changed\n").unwrap();
    assert!(!super::copy_dir_if_unclaimed(&old, &new).unwrap());
    assert_eq!(
      std::fs::read_to_string(new.join("config.yml")).unwrap(),
      "changed\n"
    );
  }

  #[test]
  fn nothing_is_copied_without_an_old_folder() {
    let root = tempfile::tempdir().unwrap();
    let new = root.path().join("musicatui");
    assert!(!super::copy_dir_if_unclaimed(&root.path().join(super::OLD_APP_DIR), &new).unwrap());
    assert!(!new.exists());
  }

  #[test]
  fn a_half_finished_copy_is_done_again() {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join(super::OLD_APP_DIR);
    let new = root.path().join("musicatui");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("state.yml"), "a: 1\n").unwrap();
    std::fs::create_dir_all(root.path().join(".musicatui.copying")).unwrap();
    std::fs::write(root.path().join(".musicatui.copying/stray"), "").unwrap();

    assert!(super::copy_dir_if_unclaimed(&old, &new).unwrap());
    assert!(new.join("state.yml").is_file());
    assert!(!new.join("stray").exists());
  }

  use super::*;
  use crate::core::source::Source;

  #[test]
  fn legacy_file_rename_moves_file_when_state_path_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_path = dir
      .path()
      .join("config")
      .join("history")
      .join("listens.jsonl");
    let state_path = dir
      .path()
      .join("state")
      .join("history")
      .join("listens.jsonl");
    std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    std::fs::write(&legacy_path, "legacy listens").unwrap();

    assert!(migrate_legacy_path_if_unclaimed(&legacy_path, &state_path).unwrap());
    assert!(!legacy_path.exists());
    assert_eq!(
      std::fs::read_to_string(&state_path).unwrap(),
      "legacy listens"
    );
  }

  #[test]
  fn legacy_file_rename_ignores_missing_legacy_file() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_path = dir.path().join("config").join("last_session.yml");
    let state_path = dir.path().join("state").join("last_session.yml");

    assert!(!migrate_legacy_path_if_unclaimed(&legacy_path, &state_path).unwrap());
    assert!(!state_path.exists());
  }

  #[test]
  fn legacy_file_rename_does_not_overwrite_existing_state_file() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_path = dir
      .path()
      .join("config")
      .join("history")
      .join("last_synced_at.txt");
    let state_path = dir
      .path()
      .join("state")
      .join("history")
      .join("last_synced_at.txt");
    std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    std::fs::create_dir_all(state_path.parent().unwrap()).unwrap();
    std::fs::write(&legacy_path, "legacy cursor").unwrap();
    std::fs::write(&state_path, "offset:42").unwrap();

    assert!(!migrate_legacy_path_if_unclaimed(&legacy_path, &state_path).unwrap());
    assert_eq!(
      std::fs::read_to_string(&legacy_path).unwrap(),
      "legacy cursor"
    );
    assert_eq!(std::fs::read_to_string(&state_path).unwrap(), "offset:42");
  }

  #[test]
  fn legacy_path_migration_moves_directory_when_target_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_path = dir.path().join("config").join("streaming_cache");
    let state_path = dir.path().join("cache").join("streaming_cache");
    std::fs::create_dir_all(&legacy_path).unwrap();
    std::fs::write(legacy_path.join("credentials.json"), "legacy credentials").unwrap();
    std::fs::create_dir_all(legacy_path.join("audio")).unwrap();
    std::fs::write(legacy_path.join("audio").join("chunk"), "audio cache").unwrap();

    assert!(migrate_legacy_path_if_unclaimed(&legacy_path, &state_path).unwrap());

    assert!(!legacy_path.exists());
    assert_eq!(
      std::fs::read_to_string(state_path.join("credentials.json")).unwrap(),
      "legacy credentials"
    );
    assert_eq!(
      std::fs::read_to_string(state_path.join("audio").join("chunk")).unwrap(),
      "audio cache"
    );
  }

  #[cfg(unix)]
  #[test]
  fn legacy_directory_copy_skips_symlink_entries_before_recursing() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_path = dir.path().join("config").join("streaming_cache");
    let state_path = dir.path().join("state").join("streaming_cache");
    std::fs::create_dir_all(legacy_path.join("audio")).unwrap();
    std::fs::create_dir_all(state_path.parent().unwrap()).unwrap();
    std::fs::write(legacy_path.join("audio").join("chunk"), "audio cache").unwrap();
    std::os::unix::fs::symlink(&legacy_path, legacy_path.join("loop")).unwrap();
    let rename_error = std::io::Error::other("forcing copy fallback");

    assert!(copy_legacy_dir_if_unclaimed(&legacy_path, &state_path, &rename_error).unwrap());

    assert_eq!(
      std::fs::read_to_string(state_path.join("audio").join("chunk")).unwrap(),
      "audio cache"
    );
    assert!(!state_path.join("loop").exists());
  }

  #[cfg(unix)]
  #[test]
  fn legacy_directory_copy_sets_private_permissions_on_created_directories() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let legacy_path = dir.path().join("config").join("streaming_cache");
    let state_path = dir.path().join("state").join("streaming_cache");
    std::fs::create_dir_all(legacy_path.join("audio")).unwrap();
    std::fs::create_dir_all(state_path.parent().unwrap()).unwrap();
    std::fs::write(legacy_path.join("audio").join("chunk"), "audio cache").unwrap();
    let rename_error = std::io::Error::other("forcing copy fallback");

    assert!(copy_legacy_dir_if_unclaimed(&legacy_path, &state_path, &rename_error).unwrap());

    let top_level_mode = std::fs::metadata(&state_path).unwrap().permissions().mode() & 0o777;
    let subdirectory_mode = std::fs::metadata(state_path.join("audio"))
      .unwrap()
      .permissions()
      .mode()
      & 0o777;
    assert_eq!(top_level_mode, 0o700);
    assert_eq!(subdirectory_mode, 0o700);
  }

  #[test]
  fn legacy_runtime_state_fields_seed_missing_persisted_fields_from_raw_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yml");
    std::fs::write(
      &path,
      r#"
behavior:
  active_source: SoundCloud
  shuffle_enabled: true
  seen_announcement_ids:
    - " seen "
    - ""
  dismissed_announcements:
    - old
"#,
    )
    .unwrap();
    let persisted = PersistedRuntimeState {
      volume_percent: Some(42),
      ..Default::default()
    };
    let mut runtime = RuntimeState::default();
    runtime.apply_persisted(&persisted);

    let patch =
      apply_legacy_config_runtime_state_migration(&path, &mut runtime, &persisted).unwrap();

    assert_eq!(runtime.active_source, Source::SoundCloud);
    assert!(runtime.shuffle_enabled);
    assert_eq!(runtime.seen_announcement_ids, vec!["seen"]);
    assert_eq!(runtime.dismissed_announcements, vec!["old"]);
    assert_eq!(
      patch,
      PersistedRuntimeState {
        active_source: Some(Source::SoundCloud),
        shuffle_enabled: Some(true),
        seen_announcement_ids: Some(vec!["seen".to_string()]),
        dismissed_announcements: Some(vec!["old".to_string()]),
        ..Default::default()
      }
    );
  }

  #[test]
  fn legacy_runtime_state_naming_a_removed_source_reads_as_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yml");
    std::fs::write(
      &path,
      r#"
behavior:
  active_source: Local
"#,
    )
    .unwrap();
    let persisted = PersistedRuntimeState::default();
    let mut runtime = RuntimeState::default();

    let patch =
      apply_legacy_config_runtime_state_migration(&path, &mut runtime, &persisted).unwrap();

    assert_eq!(runtime.active_source, Source::default());
    assert_eq!(
      patch,
      PersistedRuntimeState {
        active_source: Some(Source::default()),
        ..Default::default()
      }
    );
  }

  #[test]
  fn legacy_runtime_state_fields_do_not_override_existing_persisted_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yml");
    std::fs::write(
      &path,
      r#"
behavior:
  active_source: SoundCloud
  shuffle_enabled: true
  seen_announcement_ids:
    - new
  dismissed_announcements:
    - new-dismissed
"#,
    )
    .unwrap();
    let persisted = PersistedRuntimeState {
      active_source: Some(Source::YouTube),
      shuffle_enabled: Some(false),
      seen_announcement_ids: Some(vec!["existing".to_string()]),
      dismissed_announcements: Some(vec!["existing-dismissed".to_string()]),
      ..Default::default()
    };
    let mut runtime = RuntimeState::default();
    runtime.apply_persisted(&persisted);

    let patch =
      apply_legacy_config_runtime_state_migration(&path, &mut runtime, &persisted).unwrap();

    assert_eq!(runtime.active_source, Source::YouTube);
    assert!(!runtime.shuffle_enabled);
    assert_eq!(runtime.seen_announcement_ids, vec!["existing"]);
    assert_eq!(runtime.dismissed_announcements, vec!["existing-dismissed"]);
    assert_eq!(patch, PersistedRuntimeState::default());
  }
}
