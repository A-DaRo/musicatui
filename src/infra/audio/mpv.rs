//! Playback through an mpv process, driven over its JSON IPC socket.
//!
//! [`Mpv`] plays a file or a stream URL. mpv does the network reading, buffering, decoding and
//! output, so a stream starts while it is still being read and every position can be sought.
//! [`LocalPlayer`](super::LocalPlayer) hands its transport calls to an `Mpv` when mpv is on
//! `PATH` (see [`enabled`]); without mpv it keeps its own decoder.
//!
//! One mpv process serves one player. It runs idle with no video, no terminal and no user
//! configuration, listens on a socket in `$XDG_RUNTIME_DIR/musicatui/`, and is ended when the
//! player is dropped or when musicatui exits (the parent-death signal).
//!
//! The transport calls do not wait for mpv: a command is written to the socket and the state
//! (pause, position, idle, the last load error) is kept up to date by a reader thread from
//! mpv's property-change and end-file events.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

/// The environment variable that turns mpv off (`MUSICATUI_AUDIO_BACKEND=builtin`).
const BACKEND_ENV: &str = "MUSICATUI_AUDIO_BACKEND";

/// How long a fresh mpv may take to open its socket.
const SOCKET_WAIT: Duration = Duration::from_secs(5);

/// Whether playback goes through mpv: mpv is on `PATH` and the built-in decoder was not asked
/// for. Read once.
pub fn enabled() -> bool {
  static ENABLED: OnceLock<bool> = OnceLock::new();
  *ENABLED.get_or_init(|| {
    if std::env::var(BACKEND_ENV).is_ok_and(|value| value == "builtin") {
      return false;
    }
    if cfg!(test) {
      return false;
    }
    find_mpv().is_some()
  })
}

fn find_mpv() -> Option<PathBuf> {
  let path = std::env::var_os("PATH")?;
  std::env::split_paths(&path)
    .map(|dir| dir.join("mpv"))
    .find(|candidate| candidate.is_file())
}

/// A job for the spawner thread.
type SpawnJob = Box<dyn FnOnce() + Send>;

/// The one thread that forks mpv processes. `PR_SET_PDEATHSIG` fires when the *thread* that
/// forked the child exits, not when the process does, so forking from a tokio worker or a
/// blocking-pool thread would kill mpv the moment that thread is recycled. This thread never
/// exits (it only ends with the process), so a child it forks lives exactly as long as musicatui.
fn spawner() -> &'static Mutex<std::sync::mpsc::Sender<SpawnJob>> {
  static SPAWNER: OnceLock<Mutex<std::sync::mpsc::Sender<SpawnJob>>> = OnceLock::new();
  SPAWNER.get_or_init(|| {
    let (tx, rx) = std::sync::mpsc::channel::<SpawnJob>();
    std::thread::Builder::new()
      .name("mpv-spawner".into())
      .spawn(move || {
        for job in rx {
          job();
        }
      })
      .expect("starting the mpv spawner thread");
    Mutex::new(tx)
  })
}

/// Runs `job` on the spawner thread and waits for its result.
fn run_on_spawner<R: Send + 'static>(job: impl FnOnce() -> R + Send + 'static) -> Result<R> {
  let (done, result) = std::sync::mpsc::sync_channel(1);
  spawner()
    .lock()
    .unwrap()
    .send(Box::new(move || {
      let _ = done.send(job());
    }))
    .map_err(|_| anyhow::anyhow!("the mpv spawner stopped"))?;
  result.recv().context("the mpv spawner stopped")
}

/// One process-table entry: its pid and its argument vector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcessEntry {
  pub pid: u32,
  pub argv: Vec<String>,
}

/// The `--input-ipc-server` prefix every socket of this app starts with. The socket name carries
/// the musicatui pid that created it: `mpv-<pid>-<n>.sock`.
fn socket_marker_prefix(socket_dir: &Path) -> String {
  format!("--input-ipc-server={}/mpv-", socket_dir.display())
}

/// The musicatui pid a process's socket marker names, when it carries one of this app's markers.
fn owner_of(argv: &[String], socket_dir: &Path) -> Option<u32> {
  let prefix = socket_marker_prefix(socket_dir);
  argv.iter().find_map(|arg| {
    let rest = arg.strip_prefix(&prefix)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u32>().ok()
  })
}

/// The pids of mpv processes a crashed musicatui left behind: processes carrying this app's
/// socket marker whose owning musicatui is gone. Processes without the marker are never
/// returned, and neither are processes of a live owner (including this one).
pub(crate) fn stale_mpv_pids(
  processes: &[ProcessEntry],
  socket_dir: &Path,
  self_pid: u32,
  owner_alive: impl Fn(u32) -> bool,
) -> Vec<u32> {
  processes
    .iter()
    .filter(|process| {
      owner_of(&process.argv, socket_dir)
        .is_some_and(|owner| owner != self_pid && !owner_alive(owner))
    })
    .map(|process| process.pid)
    .collect()
}

/// Reads the process table from `/proc` (Linux; empty elsewhere).
#[cfg(target_os = "linux")]
fn read_process_table() -> Vec<ProcessEntry> {
  let Ok(entries) = std::fs::read_dir("/proc") else {
    return Vec::new();
  };
  entries
    .flatten()
    .filter_map(|entry| {
      let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
      let raw = std::fs::read(entry.path().join("cmdline")).ok()?;
      let argv = raw
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect();
      Some(ProcessEntry { pid, argv })
    })
    .collect()
}

/// Ends the mpv processes that a crashed earlier musicatui left running, so they do not keep
/// playing with no app to control them. Call once at startup, under the single-instance lock.
pub fn reap_stale_players() {
  #[cfg(target_os = "linux")]
  {
    let Ok(dir) = socket_dir() else {
      return;
    };
    let processes = read_process_table();
    let stale = stale_mpv_pids(&processes, &dir, std::process::id(), |pid| {
      Path::new("/proc").join(pid.to_string()).exists()
    });
    for pid in stale {
      log::warn!("[audio] ending mpv {pid} left by an earlier musicatui");
      // SAFETY: kill only sends a signal to a pid whose socket marker names a dead owner.
      unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGTERM);
      }
    }
  }
}

/// What the reader thread knows about mpv's playback.
#[derive(Debug)]
struct State {
  paused: bool,
  /// mpv has no file loaded.
  idle: bool,
  /// A load was sent and has neither started nor failed yet.
  loading: bool,
  /// The last reported position, and when it was reported.
  time_pos: Duration,
  time_pos_at: Instant,
  duration: Option<Duration>,
  /// Why the last load failed, until it is read.
  load_error: Option<String>,
}

impl Default for State {
  fn default() -> Self {
    State {
      paused: true,
      idle: true,
      loading: false,
      time_pos: Duration::ZERO,
      time_pos_at: Instant::now(),
      duration: None,
      load_error: None,
    }
  }
}

/// One mpv process and its IPC connection.
pub struct Mpv {
  child: Mutex<Child>,
  socket_path: PathBuf,
  writer: Mutex<UnixStream>,
  state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for Mpv {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Mpv")
      .field("socket_path", &self.socket_path)
      .finish_non_exhaustive()
  }
}

impl Mpv {
  /// Starts an idle mpv and connects to it.
  pub fn spawn() -> Result<Self> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = socket_dir()?;
    let socket_path = dir.join(format!(
      "mpv-{}-{}.sock",
      std::process::id(),
      NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&socket_path);

    let mpv = find_mpv().context("mpv is not on PATH")?;
    let mut command = crate::core::paths::helper_std_command(&mpv);
    command
      .args([
        "--no-config",
        "--idle=yes",
        "--no-video",
        "--no-terminal",
        "--audio-display=no",
        "--gapless-audio=weak",
        "--cache=yes",
        "--demuxer-max-bytes=64MiB",
        "--volume-max=100",
        "--keep-open=no",
        "--ytdl=no",
        "--audio-client-name=musicatui",
      ])
      .arg(format!("--input-ipc-server={}", socket_path.display()))
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    {
      use std::os::unix::process::CommandExt;
      // SAFETY: prctl with PR_SET_PDEATHSIG only sets a flag on the child; it allocates nothing
      // and is async-signal-safe.
      unsafe {
        command.pre_exec(|| {
          libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
          Ok(())
        });
      }
    }
    let mut child = run_on_spawner(move || command.spawn())?.context("starting mpv")?;

    let started = Instant::now();
    let stream = loop {
      match UnixStream::connect(&socket_path) {
        Ok(stream) => break stream,
        Err(_) if started.elapsed() < SOCKET_WAIT => {
          if let Ok(Some(status)) = child.try_wait() {
            bail!("mpv exited at start ({status})");
          }
          std::thread::sleep(Duration::from_millis(20));
        }
        Err(error) => {
          let _ = child.kill();
          return Err(error).context("connecting to mpv");
        }
      }
    };

    let state = Arc::new(Mutex::new(State::default()));
    let reader = stream.try_clone().context("cloning the mpv socket")?;
    let reader_state = Arc::clone(&state);
    std::thread::Builder::new()
      .name("mpv-events".into())
      .spawn(move || read_events(reader, &reader_state))
      .context("starting the mpv event reader")?;

    let mpv = Mpv {
      child: Mutex::new(child),
      socket_path,
      writer: Mutex::new(stream),
      state,
    };
    for (id, name) in [
      (1, "pause"),
      (2, "time-pos"),
      (3, "idle-active"),
      (4, "duration"),
    ] {
      mpv.command(json!(["observe_property", id, name]))?;
    }
    Ok(mpv)
  }

  fn command(&self, args: Value) -> Result<()> {
    let mut line = serde_json::to_vec(&json!({ "command": args }))?;
    line.push(b'\n');
    self
      .writer
      .lock()
      .unwrap()
      .write_all(&line)
      .context("writing to mpv")
  }

  /// Loads a file path or URL in place of what is loaded now, paused. `play` starts it.
  pub fn load(&self, location: &Path) -> Result<()> {
    let target = location
      .to_str()
      .context("the audio location is not UTF-8")?
      .to_string();
    {
      let mut state = self.state.lock().unwrap();
      state.loading = true;
      state.load_error = None;
      state.time_pos = Duration::ZERO;
      state.time_pos_at = Instant::now();
      state.duration = None;
    }
    self.set_paused(true)?;
    self.command(json!(["loadfile", target, "replace"]))
  }

  /// Starts or resumes playback.
  pub fn play(&self) {
    let _ = self.set_paused(false);
  }

  /// Pauses playback.
  pub fn pause(&self) {
    let _ = self.set_paused(true);
  }

  fn set_paused(&self, paused: bool) -> Result<()> {
    {
      let mut state = self.state.lock().unwrap();
      // Re-anchor the position so it neither jumps nor drifts across the change.
      let now = position_of(&state);
      state.time_pos = now;
      state.time_pos_at = Instant::now();
      state.paused = paused;
    }
    self.command(json!(["set_property", "pause", paused]))
  }

  /// Whether playback is paused (or nothing plays).
  pub fn is_paused(&self) -> bool {
    self.state.lock().unwrap().paused
  }

  /// Unloads the current file.
  pub fn stop(&self) {
    {
      let mut state = self.state.lock().unwrap();
      state.loading = false;
      state.idle = true;
    }
    let _ = self.command(json!(["stop"]));
  }

  /// Sets the volume, 0 to 100.
  pub fn set_volume(&self, percent: u8) {
    let _ = self.command(json!(["set_property", "volume", percent.min(100)]));
  }

  /// The playback position, moved on by the time since mpv last reported it while playing.
  pub fn position(&self) -> Duration {
    position_of(&self.state.lock().unwrap())
  }

  /// The length of the loaded file, once mpv knows it.
  pub fn duration(&self) -> Option<Duration> {
    self.state.lock().unwrap().duration
  }

  /// Nothing is loaded or loading: the last track ended, failed or was stopped.
  pub fn is_finished(&self) -> bool {
    let state = self.state.lock().unwrap();
    !state.loading && state.idle
  }

  /// A load is under way and has not started playing yet.
  #[allow(dead_code)]
  pub fn is_loading(&self) -> bool {
    self.state.lock().unwrap().loading
  }

  /// Why the last load failed; reading it clears it.
  pub fn take_load_error(&self) -> Option<String> {
    self.state.lock().unwrap().load_error.take()
  }

  /// Seeks to an absolute position.
  pub fn seek(&self, pos: Duration) -> Result<()> {
    {
      let mut state = self.state.lock().unwrap();
      state.time_pos = pos;
      state.time_pos_at = Instant::now();
    }
    self.command(json!(["seek", pos.as_secs_f64(), "absolute"]))
  }
}

impl Drop for Mpv {
  fn drop(&mut self) {
    let _ = self.command(json!(["quit"]));
    if let Ok(mut child) = self.child.lock() {
      let deadline = Instant::now() + Duration::from_millis(500);
      while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
          break;
        }
        std::thread::sleep(Duration::from_millis(10));
      }
      let _ = child.kill();
      let _ = child.wait();
    }
    let _ = std::fs::remove_file(&self.socket_path);
  }
}

fn position_of(state: &State) -> Duration {
  if state.paused || state.loading || state.idle {
    state.time_pos
  } else {
    let since = state.time_pos_at.elapsed();
    let moved = state.time_pos + since;
    match state.duration {
      Some(duration) => moved.min(duration),
      None => moved,
    }
  }
}

/// `$XDG_RUNTIME_DIR/musicatui`, created private to the user.
fn socket_dir() -> Result<PathBuf> {
  let base = std::env::var_os("XDG_RUNTIME_DIR")
    .map(PathBuf::from)
    .unwrap_or_else(std::env::temp_dir);
  let dir = base.join("musicatui");
  std::fs::create_dir_all(&dir).context("creating the mpv socket folder")?;
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
  }
  Ok(dir)
}

/// The reader thread: applies mpv's events to the state until the socket closes.
fn read_events(stream: UnixStream, state: &Mutex<State>) {
  let reader = BufReader::new(stream);
  for line in reader.lines() {
    let Ok(line) = line else { break };
    let Ok(event) = serde_json::from_str::<Value>(&line) else {
      continue;
    };
    apply_event(&mut state.lock().unwrap(), &event);
  }
  let mut state = state.lock().unwrap();
  state.loading = false;
  state.idle = true;
  if state.load_error.is_none() {
    state.load_error = Some("the audio player (mpv) stopped".to_string());
  }
}

fn apply_event(state: &mut State, event: &Value) {
  match event.get("event").and_then(Value::as_str) {
    Some("property-change") => {
      let data = event.get("data");
      match event.get("name").and_then(Value::as_str) {
        Some("pause") => {
          if let Some(paused) = data.and_then(Value::as_bool) {
            let now = position_of(state);
            state.time_pos = now;
            state.time_pos_at = Instant::now();
            state.paused = paused;
          }
        }
        Some("time-pos") => {
          if let Some(secs) = data.and_then(Value::as_f64) {
            state.time_pos = Duration::from_secs_f64(secs.max(0.0));
            state.time_pos_at = Instant::now();
          }
        }
        Some("idle-active") => {
          if let Some(idle) = data.and_then(Value::as_bool) {
            state.idle = idle;
          }
        }
        Some("duration") => {
          state.duration = data
            .and_then(Value::as_f64)
            .map(|secs| Duration::from_secs_f64(secs.max(0.0)));
        }
        _ => {}
      }
    }
    Some("file-loaded") => {
      state.loading = false;
      state.idle = false;
    }
    Some("end-file") => match event.get("reason").and_then(Value::as_str) {
      // A replaced file ends with "stop" before the new one starts: the load goes on.
      Some("stop") | Some("redirect") => {}
      Some("error") => {
        state.loading = false;
        state.idle = true;
        let reason = event
          .get("file_error")
          .and_then(Value::as_str)
          .unwrap_or("the stream could not be played");
        state.load_error = Some(reason.to_string());
      }
      _ => {
        state.loading = false;
      }
    },
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn event(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
  }

  #[test]
  fn a_load_is_finished_only_after_it_failed_or_ended() {
    let mut state = State {
      loading: true,
      ..State::default()
    };
    // The previous file's "stop" does not end the new load.
    apply_event(
      &mut state,
      &event(r#"{"event":"end-file","reason":"stop"}"#),
    );
    assert!(state.loading);
    apply_event(&mut state, &event(r#"{"event":"file-loaded"}"#));
    assert!(!state.loading && !state.idle);
    apply_event(&mut state, &event(r#"{"event":"end-file","reason":"eof"}"#));
    apply_event(
      &mut state,
      &event(r#"{"event":"property-change","id":3,"name":"idle-active","data":true}"#),
    );
    assert!(!state.loading && state.idle);
  }

  #[test]
  fn a_failed_load_keeps_its_reason() {
    let mut state = State {
      loading: true,
      ..State::default()
    };
    apply_event(
      &mut state,
      &event(r#"{"event":"end-file","reason":"error","file_error":"loading failed"}"#),
    );
    assert!(!state.loading && state.idle);
    assert_eq!(state.load_error.as_deref(), Some("loading failed"));
  }

  #[test]
  fn the_position_moves_on_only_while_playing() {
    let mut state = State {
      paused: false,
      idle: false,
      ..State::default()
    };
    apply_event(
      &mut state,
      &event(r#"{"event":"property-change","id":2,"name":"time-pos","data":12.5}"#),
    );
    assert!(position_of(&state) >= Duration::from_millis(12_500));
    state.paused = true;
    assert_eq!(position_of(&state), Duration::from_millis(12_500));
  }
}

#[cfg(test)]
mod process_tests {
  use super::*;

  fn mpv(pid: u32, socket: &str) -> ProcessEntry {
    ProcessEntry {
      pid,
      argv: vec![
        "mpv".into(),
        "--no-config".into(),
        format!("--input-ipc-server={socket}"),
      ],
    }
  }

  #[test]
  fn only_mpv_carrying_a_dead_owners_socket_marker_is_stale() {
    let dir = Path::new("/run/user/1000/musicatui");
    let processes = vec![
      mpv(100, "/run/user/1000/musicatui/mpv-41-0.sock"), // dead owner
      mpv(101, "/run/user/1000/musicatui/mpv-42-0.sock"), // live owner
      mpv(102, "/run/user/1000/musicatui/mpv-43-1.sock"), // this process
      ProcessEntry {
        pid: 103,
        argv: vec![
          "mpv".into(),
          "--input-ipc-server=/tmp/other/mpv-41-0.sock".into(),
        ],
      },
      ProcessEntry {
        pid: 104,
        argv: vec!["mpv".into(), "--no-video".into()],
      },
      ProcessEntry {
        pid: 105,
        argv: vec![
          "bash".into(),
          "/run/user/1000/musicatui/mpv-41-0.sock".into(),
        ],
      },
    ];
    let stale = stale_mpv_pids(&processes, dir, 43, |pid| pid == 42);
    assert_eq!(stale, vec![100]);
  }

  #[test]
  fn a_marker_without_a_pid_is_not_ours() {
    let dir = Path::new("/run/x");
    let processes = vec![mpv(7, "/run/x/mpv-notapid.sock")];
    assert!(stale_mpv_pids(&processes, dir, 1, |_| false).is_empty());
  }

  #[test]
  fn the_spawner_thread_forks_and_returns_the_result() {
    let spawned = run_on_spawner(|| std::thread::current().name().map(str::to_string)).unwrap();
    assert_eq!(spawned.as_deref(), Some("mpv-spawner"));
  }
}

#[cfg(test)]
mod live_tests {
  use super::*;

  /// A one-second silent WAV file.
  fn silent_wav(path: &Path) {
    let rate: u32 = 8_000;
    let samples = rate;
    let data_len = samples * 2;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    bytes.resize(bytes.len() + data_len as usize, 0);
    std::fs::write(path, bytes).unwrap();
  }

  fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
      assert!(Instant::now() < deadline, "timed out waiting for {what}");
      std::thread::sleep(Duration::from_millis(20));
    }
  }

  /// Needs mpv on PATH and an audio output; run with `--ignored`.
  #[test]
  #[ignore]
  fn mpv_plays_a_file_to_the_end_and_reports_a_missing_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("silence.wav");
    silent_wav(&file);
    let mpv = Mpv::spawn().unwrap();
    mpv.set_volume(0);
    mpv.load(&file).unwrap();
    assert!(!mpv.is_finished(), "a load in flight is not finished");
    mpv.play();
    wait_until("the position to move", || {
      mpv.position() > Duration::from_millis(200)
    });
    wait_until("the end of the file", || mpv.is_finished());
    assert!(mpv.take_load_error().is_none());

    mpv.load(&dir.path().join("missing.wav")).unwrap();
    wait_until("the failed load", || mpv.is_finished());
    assert!(mpv.take_load_error().is_some());
  }
}
