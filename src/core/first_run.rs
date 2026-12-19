//! First-run source picker.
//!
//! First launch asks which sources to set up. Picking Spotify makes boot log
//! in right after the picker; picking only free sources starts the app with
//! the first one, and Spotify can still be added later with the in-app login.
//!
//! Only sources whose Cargo feature is compiled in are offered. A build with one
//! source shows no picker, and a build with none (the slim build) asks nothing.
//!
//! This module is the selection *logic*; all presentation goes through the
//! [`Onboarding`] trait (the terminal picker itself lives in `tui/first_run.rs`).

use crate::core::onboarding::Onboarding;
use crate::core::source::Source;
use crate::core::state::{PersistedRuntimeState, RuntimeState};
use crate::core::user_config::UserConfig;
use anyhow::Result;
use std::path::Path;

fn config_file_path_display(user_config: &UserConfig) -> String {
  user_config
    .path_to_config
    .as_ref()
    .map(|paths| paths.config_file_path.clone())
    .or_else(|| crate::core::paths::app_config_dir().map(|dir| dir.join("config.yml")))
    .map(|path| path.display().to_string())
    .unwrap_or_else(|| "config.yml".to_string())
}

/// A config that cannot be written (a read-only dotfiles link) does not abort
/// the picker; `false` when the save failed.
fn save_config_or_warn(user_config: &UserConfig, onboarding: &dyn Onboarding) -> bool {
  match user_config.save_config() {
    Ok(()) => true,
    Err(e) => {
      let path = config_file_path_display(user_config);
      log::warn!("could not save {path}: {e}");
      onboarding.info(
        &onboarding
          .strings()
          .onboarding
          .config_save_failed(&path, &e.to_string()),
      );
      false
    }
  }
}

/// Explicit completion wins. Only an absent marker uses the upgrade rule: a
/// state file, its recovery backup or an old `client.yml` means setup is done.
/// A state file written before the picker carries an explicit `false` instead.
pub(crate) fn is_first_run(state_path: &Path, legacy_client_path: Option<&Path>) -> bool {
  let Ok(state) = crate::core::state::load(state_path) else {
    return false;
  };
  !state.first_run_complete.unwrap_or_else(|| {
    state_path.exists()
      || state_path.with_extension("yml.bak").exists()
      || legacy_client_path.is_some_and(Path::exists)
  })
}

pub(crate) fn complete_first_run(
  user_config: &UserConfig,
  runtime_state: &mut RuntimeState,
  state_path: Option<&Path>,
  onboarding: &dyn Onboarding,
) -> Result<()> {
  // Save the active source and completion together, after source setup finishes.
  save_config_or_warn(user_config, onboarding);
  if let Some(state_path) = state_path {
    crate::core::state::save(
      state_path,
      &PersistedRuntimeState {
        first_run_complete: Some(true),
        ..PersistedRuntimeState::active_source(runtime_state.active_source)
      },
    )?;
  }
  runtime_state.first_run_complete = true;
  Ok(())
}

/// The source a UI launch starts on, given the one the saved state or config names.
///
/// A source this build does not compile in (Spotify without `spotify-session`, Local
/// without `local-files`, and so on) cannot play, so the launch starts on the first
/// compiled-in source instead. Returns the replacement only when one is needed.
pub(crate) fn boot_source_fallback(saved: Source, compiled: &[Source]) -> Option<Source> {
  if compiled.contains(&saved) {
    return None;
  }
  Some(compiled.first().copied().unwrap_or_default())
}

/// The sources whose Cargo feature is compiled into this build, in display order.
pub(crate) fn compiled_in_sources() -> Vec<Source> {
  [(cfg!(feature = "youtube"), Source::YouTube)]
    .into_iter()
    .filter_map(|(compiled, source)| compiled.then_some(source))
    .collect()
}

// `user_config` and `onboarding` are only read by credential/config-collecting

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::test_helpers::ScriptedOnboarding;

  #[test]
  fn the_first_run_picker_offers_the_same_sources_as_the_d_picker() {
    let compiled = compiled_in_sources();
    assert_eq!(
      compiled.contains(&Source::YouTube),
      cfg!(feature = "youtube")
    );
    assert!(Source::picker_sources().contains(&Source::YouTube));
  }

  #[test]
  fn completing_the_first_run_marks_it_done_and_saves_the_active_source() {
    let dir = tempfile::tempdir().unwrap();
    let state_path = dir.path().join("state.yml");
    let mut user_config = UserConfig::new();
    user_config
      .path_to_config
      .replace(crate::core::user_config::UserConfigPaths {
        config_file_path: dir.path().join("config.yml"),
      });
    let mut runtime_state = RuntimeState::default();
    let onboarding = ScriptedOnboarding::with_answers(&[]);

    complete_first_run(
      &user_config,
      &mut runtime_state,
      Some(&state_path),
      &onboarding,
    )
    .unwrap();

    assert!(runtime_state.first_run_complete);
    assert!(!is_first_run(&state_path, None));
  }

  #[test]
  fn saving_initial_runtime_state_keeps_the_first_run_pending() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.yml");

    crate::core::state::save(&state, &RuntimeState::default().to_persisted()).unwrap();

    assert!(is_first_run(&state, None));
  }

  #[test]
  fn an_incomplete_first_run_marker_takes_precedence_over_a_saved_source() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.yml");
    let client = dir.path().join("client.yml");
    std::fs::write(&client, "client_id: old\n").unwrap();
    std::fs::write(state.with_extension("yml.bak"), "old state\n").unwrap();
    std::fs::write(
      &state,
      "active_source: Spotify\nfirst_run_complete: false\n",
    )
    .unwrap();

    assert!(is_first_run(&state, Some(&client)));
  }

  #[test]
  fn a_legacy_state_file_without_a_marker_or_source_keeps_setup_complete() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.yml");
    for contents in ["", "volume_percent: 42\n"] {
      std::fs::write(&state, contents).unwrap();
      assert!(!is_first_run(&state, None));
    }
    std::fs::write(&state, "first_run_complete: true\n").unwrap();
    assert!(!is_first_run(&state, None));
  }

  #[test]
  fn a_recovered_state_file_keeps_setup_complete() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.yml");
    let corrupt = "volume_percent: 300\n";
    std::fs::write(&state, corrupt).unwrap();

    assert!(!is_first_run(&state, None));
    crate::core::state::save(&state, &PersistedRuntimeState::volume_percent(42)).unwrap();

    assert_eq!(
      std::fs::read_to_string(state.with_extension("yml.bak")).unwrap(),
      corrupt
    );
    assert_eq!(
      crate::core::state::load(&state).unwrap(),
      PersistedRuntimeState::volume_percent(42)
    );
    assert!(!is_first_run(&state, None));
  }

  #[test]
  fn a_state_backup_keeps_setup_complete_when_the_replacement_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.yml");
    std::fs::write(state.with_extension("yml.bak"), "volume_percent: 300\n").unwrap();

    assert!(!state.exists());
    assert!(!is_first_run(&state, None));
  }

  #[test]
  fn legacy_installs_with_a_client_or_saved_source_keep_their_completed_setup() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state.yml");
    let client = dir.path().join("client.yml");

    assert!(is_first_run(&state, Some(&client)));
    assert!(is_first_run(&state, None));
    std::fs::write(&client, "client_id: x\n").unwrap();
    assert!(!is_first_run(&state, Some(&client)));
    std::fs::write(&state, "active_source: Spotify\n").unwrap();
    assert!(!is_first_run(&state, None));
  }

  #[test]
  fn a_failed_config_save_warns_and_continues() {
    let dir = tempfile::tempdir().unwrap();
    // A missing parent fails the write on every platform, root included.
    let config_path = dir.path().join("no-such-directory").join("config.yml");
    let mut user_config = UserConfig::new();
    user_config
      .path_to_config
      .replace(crate::core::user_config::UserConfigPaths {
        config_file_path: config_path.clone(),
      });
    let onboarding = ScriptedOnboarding::with_answers(&[]);

    assert!(!save_config_or_warn(&user_config, &onboarding));

    assert!(!config_path.exists());
    let shown = onboarding.shown.lock().unwrap();
    assert!(shown
      .iter()
      .any(|line| line.starts_with(&format!("Could not save {}: ", config_path.display()))));
  }
}

#[cfg(test)]
mod localization_tests {
  use super::*;
  use crate::core::i18n::{Language, Strings};
  use crate::core::test_helpers::ScriptedOnboarding;

  struct LocalizedOnboarding {
    scripted: ScriptedOnboarding,
    strings: &'static Strings,
  }

  impl LocalizedOnboarding {
    fn new(language: Language, answers: &[&str]) -> Self {
      Self {
        scripted: ScriptedOnboarding::with_answers(answers),
        strings: language.strings(),
      }
    }
  }

  impl Onboarding for LocalizedOnboarding {
    fn strings(&self) -> &'static Strings {
      self.strings
    }

    fn info(&self, text: &str) {
      self.scripted.info(text);
    }

    fn prompt_line(&self, prompt: &str) -> Result<String> {
      self.scripted.prompt_line(prompt)
    }

    fn prompt_masked(&self, prompt: &str) -> Result<String> {
      self.scripted.prompt_masked(prompt)
    }
  }

  fn config_at(path: std::path::PathBuf) -> UserConfig {
    let mut config = UserConfig::new();
    config.path_to_config = Some(crate::core::user_config::UserConfigPaths {
      config_file_path: path,
    });
    config
  }

  #[test]
  fn localized_save_warning_keeps_the_path_and_raw_error() {
    for (language, prefix) in [
      (Language::ZhHans, "无法保存"),
      (Language::ZhHant, "無法儲存"),
    ] {
      let dir = tempfile::tempdir().unwrap();
      let path = dir.path().join("missing-{error}").join("config.yml");
      let config = config_at(path.clone());
      let error = config.save_config().unwrap_err().to_string();
      let onboarding = LocalizedOnboarding::new(language, &[]);

      assert!(!save_config_or_warn(&config, &onboarding));
      assert!(onboarding
        .scripted
        .saw(&format!("{prefix} {}：{error}", path.display())));
      assert!(!path.exists());
    }
  }
}

#[cfg(test)]
mod boot_source_tests {
  use super::*;

  #[test]
  fn a_saved_source_this_build_compiles_in_is_kept() {
    assert_eq!(
      boot_source_fallback(Source::YouTube, &[Source::YouTube]),
      None
    );
  }

  #[test]
  fn a_saved_source_missing_from_this_build_falls_back_to_the_first_compiled_source() {
    assert_eq!(
      boot_source_fallback(Source::Bandcamp, &[Source::YouTube]),
      Some(Source::YouTube)
    );
  }

  #[test]
  fn a_build_with_no_sources_falls_back_to_the_default_source() {
    assert_eq!(
      boot_source_fallback(Source::Bandcamp, &[]),
      Some(Source::default())
    );
  }
}
