#![cfg(test)]

#[cfg(feature = "tui")]
use crate::core::app::App;
use crate::core::plugin_api::{PlaylistInfo, TrackInfo};

/// Run one test in a child with a temporary HOME and XDG directories. Returns
/// true in the child; the parent verifies its result and returns false.
pub fn in_isolated_process(test_name: &str, config_home: &str) -> bool {
  const CHILD: &str = "MUSICATUI_ISOLATED_TEST";
  if std::env::var(CHILD).as_deref() == Ok(test_name) {
    return true;
  }
  let dir = tempfile::tempdir().unwrap();
  let home = dir.path().join("home");
  let temp = dir.path().join("tmp");
  std::fs::create_dir(&home).unwrap();
  std::fs::create_dir(&temp).unwrap();
  // Do not mutate the environment of the shared, multithreaded test process.
  let output = std::process::Command::new(std::env::current_exe().unwrap())
    .args(["--exact", test_name, "--nocapture"])
    .env(CHILD, test_name)
    .env("HOME", home)
    .env("TMPDIR", temp)
    .env("XDG_CONFIG_HOME", dir.path().join(config_home))
    .env("XDG_STATE_HOME", dir.path().join("state"))
    .env("XDG_CACHE_HOME", dir.path().join("cache"))
    .env("XDG_DATA_HOME", dir.path().join("data"))
    .env(
      "MUSICATUI_LAST_SESSION_PATH",
      dir.path().join("last_session.yml"),
    )
    .env("MUSICATUI_SKIP_UPDATE", "1")
    .output()
    .unwrap();
  let stdout = String::from_utf8_lossy(&output.stdout);
  assert!(
    output.status.success() && stdout.contains("1 passed; 0 failed"),
    "{stdout}\n{}",
    String::from_utf8_lossy(&output.stderr)
  );
  false
}

/// A playlist with the given owner, addressed as a YouTube playlist.
pub fn playlist_info(id: &str, name: &str, owner_id: &str, collaborative: bool) -> PlaylistInfo {
  PlaylistInfo {
    generated_name: None,
    uri: format!("youtube:playlist:{id}"),
    name: name.to_string(),
    owner: owner_id.to_string(),
    track_count: 5,
    id: Some(id.to_string()),
    owner_id: Some(owner_id.to_string()),
    collaborative,
    public: Some(false),
    image_url: None,
  }
}

/// A three-minute track by "Test Artist" on "Test Album", addressed as a YouTube track.
pub fn track_info(id: &str, name: &str) -> TrackInfo {
  TrackInfo {
    uri: Some(format!("youtube:track:{id}")),
    name: name.to_string(),
    artists: vec!["Test Artist".to_string()],
    album: "Test Album".to_string(),
    duration_ms: 180_000,
    id: Some(id.to_string()),
    album_id: None,
    artist_refs: Vec::new(),
    is_playable: true,
    is_local: false,
    track_number: 1,
    explicit: false,
    image_url: None,
    release_date: None,
    generated_name: None,
  }
}

#[cfg(feature = "tui")]
pub fn app_with_sidebar(position: &str) -> App {
  let mut app = App::default();
  app.user_config.behavior.sidebar_position = position.to_string();
  app
}

#[cfg(feature = "tui")]
pub fn app_with_playbar(position: &str) -> App {
  let mut app = App::default();
  app.user_config.behavior.playbar_position = position.to_string();
  app
}

/// Scripted [`Onboarding`] double: hands out canned prompt answers in order
/// (each with the trailing newline `read_line` would produce) and records
/// everything shown.
pub struct ScriptedOnboarding {
  answers: std::sync::Mutex<std::collections::VecDeque<String>>,
  pub shown: std::sync::Mutex<Vec<String>>,
  /// Prompts read through `prompt_masked`, in order.
  #[allow(dead_code)]
  pub masked_prompts: std::sync::Mutex<Vec<String>>,
}

impl ScriptedOnboarding {
  pub fn with_answers(answers: &[&str]) -> Self {
    Self {
      answers: std::sync::Mutex::new(answers.iter().map(|answer| format!("{answer}\n")).collect()),
      shown: std::sync::Mutex::new(Vec::new()),
      masked_prompts: std::sync::Mutex::new(Vec::new()),
    }
  }

  pub fn saw(&self, text: &str) -> bool {
    self.shown.lock().unwrap().iter().any(|shown| shown == text)
  }
}

impl crate::core::onboarding::Onboarding for ScriptedOnboarding {
  fn info(&self, text: &str) {
    self.shown.lock().unwrap().push(text.to_string());
  }

  fn prompt_masked(&self, prompt: &str) -> anyhow::Result<String> {
    self.masked_prompts.lock().unwrap().push(prompt.to_string());
    self.prompt_line(prompt)
  }

  fn prompt_line(&self, prompt: &str) -> anyhow::Result<String> {
    self.shown.lock().unwrap().push(prompt.to_string());
    self
      .answers
      .lock()
      .unwrap()
      .pop_front()
      .ok_or_else(|| anyhow::anyhow!("script ran out of answers for prompt {prompt:?}"))
  }
}
