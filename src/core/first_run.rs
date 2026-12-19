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

/// Run the interactive first-run source picker; the caller checks
/// [`is_first_run`] first. `true` when the user picked Spotify, so boot logs
/// in now.
pub async fn run_first_run_picker(
  user_config: &mut UserConfig,
  runtime_state: &mut RuntimeState,
  state_path: Option<&Path>,
  onboarding: &dyn Onboarding,
) -> Result<bool> {
  let options = compiled_in_sources();
  let Some(&first) = options.first() else {
    complete_first_run(user_config, runtime_state, state_path, onboarding)?;
    return Ok(false);
  };
  let selections = if options.len() == 1 {
    options
  } else {
    // Cancelled (esc / ctrl-c) or nothing checked: the first source, Spotify when compiled in.
    onboarding
      .pick_sources(&options)?
      .unwrap_or_else(|| vec![first])
  };

  apply_selections(
    selections,
    user_config,
    runtime_state,
    state_path,
    onboarding,
  )
  .await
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

/// Act on the sources the user chose. `active_source` is set to the first checked
/// source in display order; every checked free source has its config collected.
async fn apply_selections(
  selections: Vec<Source>,
  user_config: &mut UserConfig,
  runtime_state: &mut RuntimeState,
  state_path: Option<&Path>,
  onboarding: &dyn Onboarding,
) -> Result<bool> {
  let spotify_selected = selections.contains(&Source::Spotify);
  let active = selections[0];

  runtime_state.active_source = active;

  // Collect credentials / check prerequisites for each chosen free source.
  for source in &selections {
    if *source != Source::Spotify {
      configure_source(*source, user_config, onboarding).await?;
    }
  }
  complete_first_run(user_config, runtime_state, state_path, onboarding)?;

  if spotify_selected {
    if selections.len() > 1 {
      onboarding.info(onboarding.strings().onboarding.setting_up_sources);
    }
    return Ok(true);
  }

  let strings = onboarding.strings();
  onboarding.info(
    &strings
      .onboarding
      .starting_source(strings.sidebar.source_label(active)),
  );

  Ok(false)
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
/// Spotify comes first when `spotify-session` is compiled in.
pub(crate) fn compiled_in_sources() -> Vec<Source> {
  [
    (cfg!(feature = "spotify-session"), Source::Spotify),
    (cfg!(feature = "youtube"), Source::YouTube),
  ]
  .into_iter()
  .filter_map(|(compiled, source)| compiled.then_some(source))
  .collect()
}

// `user_config` and `onboarding` are only read by credential/config-collecting
// sources; a build with none of them (slim, or Qobuz alone) leaves them unused.
#[cfg_attr(not(feature = "youtube"), allow(unused_variables))]
async fn configure_source(
  source: Source,
  user_config: &mut UserConfig,
  onboarding: &dyn Onboarding,
) -> Result<()> {
  match source {
    #[cfg(feature = "youtube")]
    Source::YouTube => configure_youtube(user_config, onboarding),
    _ => {}
  }
  Ok(())
}

#[cfg(feature = "youtube")]
fn configure_youtube(user_config: &UserConfig, onboarding: &dyn Onboarding) {
  let strings = &onboarding.strings().onboarding;
  let ytdlp = user_config
    .behavior
    .ytdlp_path
    .clone()
    .unwrap_or_else(|| "yt-dlp".to_string());

  onboarding.progress(strings.checking_ytdlp);
  let mut command = crate::core::paths::helper_std_command(&ytdlp);
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    command.creation_flags(crate::infra::youtube::CREATE_NO_WINDOW);
  }
  match command.arg("--version").output() {
    Ok(output) if output.status.success() => {
      let version = String::from_utf8_lossy(&output.stdout);
      onboarding.info(&strings.ytdlp_found(version.trim()));
    }
    _ => {
      onboarding.info(strings.ytdlp_not_found);
      onboarding.info(strings.ytdlp_required);
      onboarding.info(strings.ytdlp_install);
      onboarding.info(&strings.ytdlp_custom_path(&config_file_path_display(user_config)));
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::test_helpers::ScriptedOnboarding;

  #[test]
  fn the_first_run_picker_offers_the_same_sources_as_the_d_picker() {
    let compiled = compiled_in_sources();
    assert_eq!(
      compiled.contains(&Source::YouTube),
      Source::picker_sources().contains(&Source::YouTube)
    );
  }

  #[test]
  fn spotify_is_offered_only_with_the_spotify_session() {
    assert_eq!(
      compiled_in_sources().contains(&Source::Spotify),
      cfg!(feature = "spotify-session")
    );
  }

  #[cfg(not(any(feature = "spotify-session", feature = "audio-decode")))]
  #[tokio::test]
  async fn a_build_with_no_source_ends_the_first_run_without_a_login() {
    let dir = tempfile::tempdir().unwrap();
    let state_path = dir.path().join("state.yml");
    let mut user_config = user_config_in(dir.path());
    let mut runtime_state = RuntimeState::default();
    let onboarding = ScriptedOnboarding::with_answers(&[]);

    let log_in = run_first_run_picker(
      &mut user_config,
      &mut runtime_state,
      Some(&state_path),
      &onboarding,
    )
    .await
    .unwrap();

    assert!(!log_in);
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

  /// A user config that saves into `dir`, never into the real config directory.
  fn user_config_in(dir: &Path) -> UserConfig {
    let mut user_config = UserConfig::new();
    user_config
      .path_to_config
      .replace(crate::core::user_config::UserConfigPaths {
        config_file_path: dir.join("config.yml"),
      });
    user_config
  }

  #[tokio::test]
  async fn picking_spotify_asks_boot_to_log_in_and_ends_the_first_run() {
    let dir = tempfile::tempdir().unwrap();
    let state_path = dir.path().join("state.yml");
    let mut user_config = user_config_in(dir.path());
    let mut runtime_state = RuntimeState::default();
    let onboarding = ScriptedOnboarding::with_answers(&[]);

    let log_in = apply_selections(
      vec![Source::Spotify],
      &mut user_config,
      &mut runtime_state,
      Some(&state_path),
      &onboarding,
    )
    .await
    .unwrap();

    assert!(log_in);
    assert_eq!(runtime_state.active_source, Source::Spotify);
    assert!(runtime_state.first_run_complete);
    assert_eq!(
      crate::core::state::load(&state_path)
        .unwrap()
        .first_run_complete,
      Some(true)
    );
    assert!(!is_first_run(&state_path, None));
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

    fn progress(&self, text: &str) {
      self.scripted.progress(text);
    }

    fn prompt_line(&self, prompt: &str) -> Result<String> {
      self.scripted.prompt_line(prompt)
    }

    fn prompt_masked(&self, prompt: &str) -> Result<String> {
      self.scripted.prompt_masked(prompt)
    }

    fn pick_sources(&self, options: &[Source]) -> Result<Option<Vec<Source>>> {
      self.scripted.pick_sources(options)
    }
  }

  fn config_at(path: std::path::PathBuf) -> UserConfig {
    let mut config = UserConfig::new();
    config.path_to_config = Some(crate::core::user_config::UserConfigPaths {
      config_file_path: path,
    });
    config
  }

  #[tokio::test]
  async fn localized_source_setup_preserves_the_source_identity() {
    for (language, expected) in [
      (Language::En, "\nStarting spotatui with YouTube as your source. Press `d` anytime to switch or to log in to Spotify.\n"),
      (Language::ZhHans, "\n正在以 YouTube 为音源启动 spotatui。随时按 `d` 切换音源或登录 Spotify。\n"),
      (Language::ZhHant, "\n正在以 YouTube 為來源啟動 spotatui。隨時按 `d` 切換來源或登入 Spotify。\n"),
    ] {
      let dir = tempfile::tempdir().unwrap();
      let state_path = dir.path().join("state.yml");
      let mut config = config_at(dir.path().join("config.yml"));
      let mut state = RuntimeState::default();
      let onboarding = LocalizedOnboarding::new(language, &[]);

      // YouTube never needs credentials or external work.
      assert!(!apply_selections(
        vec![Source::YouTube],
        &mut config,
        &mut state,
        Some(&state_path),
        &onboarding,
      ).await.unwrap());

      assert_eq!(state.active_source, Source::YouTube);
      assert!(state_path.exists());
      assert!(onboarding.scripted.saw(expected));
    }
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
    assert_eq!(
      boot_source_fallback(Source::Spotify, &[Source::YouTube]),
      Some(Source::YouTube)
    );
  }

  #[test]
  fn a_build_with_no_sources_falls_back_to_the_default_source() {
    assert_eq!(
      boot_source_fallback(Source::Spotify, &[]),
      Some(Source::default())
    );
  }
}
