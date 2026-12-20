//! Playback that outlives the terminal: the UI runs on a pseudo-terminal this process owns, and
//! the command a user types is a thin client that attaches to it.
//!
//! The **server** (`--serve`, started by the first client) leaves any session it was started in,
//! opens a pseudo-terminal, makes its slave side the controlling terminal and its stdin, stdout and
//! stderr, and then runs the ordinary terminal UI on it. A socket in the runtime folder takes
//! clients. The relay threads copy the pseudo-terminal's output to the attached client and the
//! client's keys to the pseudo-terminal, and turn the client's window size into the pseudo-terminal's.
//!
//! The **client** (a plain UI launch) connects to that socket, starting the server first when there
//! is none, puts the user's terminal in raw mode and copies bytes both ways until the server tells it
//! to detach or closes the connection. Closing the terminal window ends only the client: the
//! server sees the connection close, and keeps playing (or exits when nothing plays, see the runner).
//!
//! One client is attached at a time; a newer one takes the screen and the older one is told to
//! detach. Linux only: elsewhere the UI always runs in the foreground.

use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

/// The name of the transient user unit the server runs as, when systemd starts it.
pub(crate) const UNIT_NAME: &str = "musicatui";

/// How long the server waits for its first client before it starts the UI anyway. The UI asks the
/// terminal what it supports as it starts, so a client should be there to answer.
const FIRST_CLIENT_WAIT: Duration = Duration::from_secs(10);

/// How long a client waits for a server it started to open its socket.
const SERVER_START_WAIT: Duration = Duration::from_secs(10);

/// How often the client compares the terminal's size with the last size it sent.
const RESIZE_POLL: Duration = Duration::from_millis(200);

/// Set once this process runs as the server.
static SERVING: AtomicBool = AtomicBool::new(false);
/// A client is attached and sees the screen.
static ATTACHED: AtomicBool = AtomicBool::new(false);
/// Raised when a client attaches after the first: the UI redraws the whole screen once.
static REDRAW: AtomicBool = AtomicBool::new(false);
/// Counts attaches; the first one needs no terminal setup of its own (the UI sends it).
static ATTACHES: AtomicU64 = AtomicU64::new(0);

/// Whether the UI turned the terminal's keyboard flags on; a client that attaches later gets them too.
static KEYBOARD_ENHANCEMENT: AtomicBool = AtomicBool::new(false);

/// Records whether the UI turned the terminal's keyboard flags on.
pub(crate) fn set_keyboard_enhancement(enabled: bool) {
  KEYBOARD_ENHANCEMENT.store(enabled, Ordering::Relaxed);
}

/// Whether this process is the server of a detachable UI.
pub(crate) fn serving() -> bool {
  SERVING.load(Ordering::Relaxed)
}

/// Whether a client sees the screen. Always true outside server mode.
pub(crate) fn attached() -> bool {
  !serving() || ATTACHED.load(Ordering::Relaxed)
}

/// Whether the screen must be drawn again in full (a client attached). Clears the request.
pub(crate) fn take_redraw() -> bool {
  REDRAW.swap(false, Ordering::Relaxed)
}

/// Whether quitting should detach instead: the server keeps running while something plays or is
/// queued, and exits when nothing does.
pub(crate) fn detach_instead_of_quit(keeps_playing: bool) -> bool {
  serving() && keeps_playing
}

/// Tells the attached client to leave, so the UI keeps running with no screen.
pub(crate) fn detach_client() {
  if let Some(relay) = RELAY.get() {
    relay.detach_current();
  }
}

// ---------------------------------------------------------------------------
// The wire format: one byte of kind, four bytes of length (big endian), the payload.

const FRAME_DATA: u8 = 0;
const FRAME_RESIZE: u8 = 1;
const FRAME_DETACH: u8 = 2;
/// A frame bigger than this is a broken peer, not data.
const MAX_FRAME: usize = 1 << 20;

/// One message between client and server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Frame {
  /// Terminal bytes: keys from the client, screen output from the server.
  Data(Vec<u8>),
  /// The client's window size.
  Resize { cols: u16, rows: u16 },
  /// The server asks the client to leave.
  Detach,
}

impl Frame {
  pub(crate) fn encode(&self) -> Vec<u8> {
    let (kind, payload) = match self {
      Frame::Data(bytes) => (FRAME_DATA, bytes.clone()),
      Frame::Resize { cols, rows } => {
        let mut payload = cols.to_be_bytes().to_vec();
        payload.extend_from_slice(&rows.to_be_bytes());
        (FRAME_RESIZE, payload)
      }
      Frame::Detach => (FRAME_DETACH, Vec::new()),
    };
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&payload);
    out
  }

  /// Reads one frame. `Ok(None)` at a clean end of the stream.
  pub(crate) fn read_from(reader: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut head = [0u8; 5];
    match reader.read_exact(&mut head) {
      Ok(()) => {}
      Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
      Err(error) => return Err(error),
    }
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > MAX_FRAME {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "frame too large",
      ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    match head[0] {
      FRAME_DATA => Ok(Some(Frame::Data(payload))),
      FRAME_RESIZE if len == 4 => Ok(Some(Frame::Resize {
        cols: u16::from_be_bytes([payload[0], payload[1]]),
        rows: u16::from_be_bytes([payload[2], payload[3]]),
      })),
      FRAME_DETACH => Ok(Some(Frame::Detach)),
      _ => Err(io::Error::new(io::ErrorKind::InvalidData, "unknown frame")),
    }
  }
}

// ---------------------------------------------------------------------------
// Paths.

/// `$XDG_RUNTIME_DIR/musicatui/tui.sock`; the folder is created private to the user.
pub(crate) fn socket_path() -> Result<PathBuf> {
  let base = std::env::var_os("XDG_RUNTIME_DIR")
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
    .ok_or_else(|| anyhow!("XDG_RUNTIME_DIR is not set"))?;
  let dir = base.join("musicatui");
  std::fs::create_dir_all(&dir).context("creating the runtime folder")?;
  {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
  }
  Ok(dir.join("tui.sock"))
}

/// Whether a detachable UI can run here: Linux with a runtime folder, on a terminal.
pub(crate) fn available() -> bool {
  use std::io::IsTerminal;
  cfg!(target_os = "linux")
    && std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|value| !value.is_empty())
    && io::stdin().is_terminal()
    && io::stdout().is_terminal()
}

// ---------------------------------------------------------------------------
// Server.

/// The relay's shared state: the attached client, if any.
struct Relay {
  master: OwnedFd,
  /// The attached client and the number its attach was given.
  client: Mutex<Option<(u64, UnixStream)>>,
}

static RELAY: OnceLock<Arc<Relay>> = OnceLock::new();

impl Relay {
  /// Makes `stream` the attached client, telling the one before it to leave. A client after the
  /// first gets the terminal setup the UI sent at its start, and the UI redraws in full.
  /// Returns the number of this attach, which [`Self::forget`] takes.
  fn attach(&self, stream: UnixStream, setup: &[u8]) -> u64 {
    let number = ATTACHES.fetch_add(1, Ordering::Relaxed);
    let first = number == 0;
    let mut current = self.client.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, old)) = current.take() {
      let _ = (&old).write_all(&Frame::Detach.encode());
      let _ = old.shutdown(std::net::Shutdown::Both);
    }
    if !first {
      let _ = (&stream).write_all(&Frame::Data(setup.to_vec()).encode());
      REDRAW.store(true, Ordering::Relaxed);
    }
    *current = Some((number, stream));
    ATTACHED.store(true, Ordering::Relaxed);
    number
  }

  /// Forgets attach `number` if it is still the attached client.
  fn forget(&self, number: u64) {
    let mut current = self.client.lock().unwrap_or_else(|p| p.into_inner());
    let same = current.as_ref().is_some_and(|(n, _)| *n == number);
    if same {
      *current = None;
      ATTACHED.store(false, Ordering::Relaxed);
    }
  }

  fn detach_current(&self) {
    let mut current = self.client.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, old)) = current.take() {
      let _ = (&old).write_all(&Frame::Detach.encode());
      let _ = old.shutdown(std::net::Shutdown::Both);
    }
    ATTACHED.store(false, Ordering::Relaxed);
  }

  /// Sends screen output to the attached client; without one it is dropped, so the UI never blocks.
  fn send(&self, bytes: &[u8]) {
    let mut current = self.client.lock().unwrap_or_else(|p| p.into_inner());
    let failed = current.as_ref().is_some_and(|(_, client)| {
      (&*client)
        .write_all(&Frame::Data(bytes.to_vec()).encode())
        .is_err()
    });
    if failed {
      *current = None;
      ATTACHED.store(false, Ordering::Relaxed);
    }
  }

  fn resize(&self, cols: u16, rows: u16) {
    set_window_size(self.master.as_raw_fd(), cols, rows);
  }

  fn write_keys(&self, bytes: &[u8]) {
    let mut written = 0;
    while written < bytes.len() {
      // SAFETY: the master fd stays open for the relay's lifetime; the slice is valid.
      let n = unsafe {
        libc::write(
          self.master.as_raw_fd(),
          bytes[written..].as_ptr().cast(),
          bytes.len() - written,
        )
      };
      if n <= 0 {
        return;
      }
      written += n as usize;
    }
  }
}

/// The escape sequences that put a freshly attached terminal into the state the UI set up at its
/// start: the alternate screen, mouse reporting, a hidden cursor, and the keyboard flags when the
/// UI turned them on.
fn terminal_setup(keyboard_enhancement: bool) -> Vec<u8> {
  let mut setup =
    b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h\x1b[?25l".to_vec();
  if keyboard_enhancement {
    setup.extend_from_slice(b"\x1b[>13u");
  }
  setup
}

/// What a client writes as it leaves, so the user's terminal is usable again whatever the UI had
/// turned on: keyboard flags off, mouse reporting off, the cursor back, the normal screen.
const TERMINAL_TEARDOWN: &[u8] =
  b"\x1b[<u\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?25h\x1b[?1049l";

/// Becomes the server: leaves the session it was started in, opens the pseudo-terminal, waits for
/// the first client (up to [`FIRST_CLIENT_WAIT`]) and makes the pseudo-terminal this process's
/// terminal. Returns when the UI can start on it.
pub(crate) fn prepare_server() -> Result<()> {
  // SAFETY: setsid has no memory effects; it fails harmlessly when already a session leader.
  unsafe {
    libc::setsid();
  }
  let (master, slave_path) = open_pty()?;
  let path = socket_path()?;
  let listener = bind_socket(&path)?;

  // The first client answers the UI's questions to the terminal, so it is awaited.
  listener.set_nonblocking(true)?;
  let deadline = Instant::now() + FIRST_CLIENT_WAIT;
  let mut first = None;
  while Instant::now() < deadline {
    match listener.accept() {
      Ok((stream, _)) => {
        first = Some(stream);
        break;
      }
      Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
        std::thread::sleep(Duration::from_millis(20));
      }
      Err(error) => return Err(error).context("waiting for the first client"),
    }
  }
  listener.set_nonblocking(false)?;

  take_terminal(&slave_path)?;
  SERVING.store(true, Ordering::Relaxed);
  let relay = Arc::new(Relay {
    master,
    client: Mutex::new(None),
  });
  let _ = RELAY.set(Arc::clone(&relay));

  if let Some(stream) = first {
    stream.set_nonblocking(false)?;
    let reader = stream.try_clone()?;
    let number = relay.attach(stream, &[]);
    start_client_reader(&relay, number, reader);
  } else {
    log::warn!("[attach] no client attached at start; the UI starts without one");
  }

  spawn_named("attach-output", {
    let relay = Arc::clone(&relay);
    move || copy_output(&relay)
  })?;
  spawn_named("attach-accept", {
    let relay = Arc::clone(&relay);
    move || {
      for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let Ok(reader) = stream.try_clone() else {
          continue;
        };
        let keyboard = KEYBOARD_ENHANCEMENT.load(Ordering::Relaxed);
        let number = relay.attach(stream, &terminal_setup(keyboard));
        start_client_reader(&relay, number, reader);
      }
    }
  })?;
  log::info!("[attach] serving the UI on {}", path.display());
  Ok(())
}

fn spawn_named(name: &str, f: impl FnOnce() + Send + 'static) -> Result<()> {
  std::thread::Builder::new()
    .name(name.into())
    .spawn(f)
    .map(|_| ())
    .with_context(|| format!("starting the {name} thread"))
}

/// Reads one client's frames until it leaves: keys to the pseudo-terminal, sizes to its window.
fn start_client_reader(relay: &Arc<Relay>, number: u64, stream: UnixStream) {
  let relay = Arc::clone(relay);
  let _ = spawn_named("attach-client", move || {
    let mut reader = io::BufReader::new(&stream);
    loop {
      match Frame::read_from(&mut reader) {
        Ok(Some(Frame::Data(bytes))) => relay.write_keys(&bytes),
        Ok(Some(Frame::Resize { cols, rows })) => relay.resize(cols, rows),
        Ok(Some(Frame::Detach)) | Ok(None) | Err(_) => break,
      }
    }
    relay.forget(number);
  });
}

/// Copies the pseudo-terminal's output to the attached client until the UI closes it.
fn copy_output(relay: &Relay) {
  let mut buffer = [0u8; 16 * 1024];
  loop {
    // SAFETY: the master fd stays open for the relay's lifetime; the buffer is valid.
    let n = unsafe {
      libc::read(
        relay.master.as_raw_fd(),
        buffer.as_mut_ptr().cast(),
        buffer.len(),
      )
    };
    if n <= 0 {
      return;
    }
    relay.send(&buffer[..n as usize]);
  }
}

fn open_pty() -> Result<(OwnedFd, PathBuf)> {
  // SAFETY: plain libc calls on a fd this function owns; the name buffer is sized and NUL-checked.
  unsafe {
    let fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
    if fd < 0 {
      bail!("posix_openpt: {}", io::Error::last_os_error());
    }
    let master = OwnedFd::from_raw_fd(fd);
    if libc::grantpt(fd) != 0 || libc::unlockpt(fd) != 0 {
      bail!(
        "unlocking the pseudo-terminal: {}",
        io::Error::last_os_error()
      );
    }
    let mut name = [0 as libc::c_char; 128];
    if libc::ptsname_r(fd, name.as_mut_ptr(), name.len()) != 0 {
      bail!("ptsname_r: {}", io::Error::last_os_error());
    }
    let path = std::ffi::CStr::from_ptr(name.as_ptr())
      .to_string_lossy()
      .into_owned();
    Ok((master, PathBuf::from(path)))
  }
}

/// Opens the pseudo-terminal's slave as the controlling terminal and puts it on stdin, stdout and
/// stderr, so the UI and every terminal call in it work on the pseudo-terminal.
fn take_terminal(slave: &Path) -> Result<()> {
  let file = std::fs::OpenOptions::new()
    .read(true)
    .write(true)
    .open(slave)
    .with_context(|| format!("opening {}", slave.display()))?;
  let fd = file.as_raw_fd();
  // SAFETY: fd is a valid open tty; TIOCSCTTY and dup2 only change this process's fd table.
  unsafe {
    libc::ioctl(fd, libc::TIOCSCTTY, 0);
    for target in [0, 1, 2] {
      if libc::dup2(fd, target) < 0 {
        bail!("dup2: {}", io::Error::last_os_error());
      }
    }
  }
  Ok(())
}

fn set_window_size(fd: RawFd, cols: u16, rows: u16) {
  let size = libc::winsize {
    ws_row: rows,
    ws_col: cols,
    ws_xpixel: 0,
    ws_ypixel: 0,
  };
  // SAFETY: fd is the open master; the struct is valid for the call.
  unsafe {
    libc::ioctl(fd, libc::TIOCSWINSZ, &size);
  }
}

/// Binds the socket, replacing a file left by a server that is gone. A live server's socket is
/// replaced too: a server only starts when no client could reach one.
fn bind_socket(path: &Path) -> Result<UnixListener> {
  let _ = std::fs::remove_file(path);
  let listener = UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
  use std::os::unix::fs::PermissionsExt;
  let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
  Ok(listener)
}

// ---------------------------------------------------------------------------
// Client.

/// How the client starts a server when it finds none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Launcher {
  /// As a transient user unit, outside the terminal's own process scope.
  Systemd,
  /// As a plain process in a session of its own.
  Detached,
}

/// Environment variable names that carry a secret: they are not written into a systemd unit. The
/// server gets those sign-ins from the credential helper instead.
pub(crate) fn is_secret_name(name: &str) -> bool {
  let upper = name.to_ascii_uppercase();
  [
    "TOKEN", "SECRET", "PASSWORD", "PASSWD", "API_KEY", "PRIVATE",
  ]
  .iter()
  .any(|word| upper.contains(word))
}

/// The `systemd-run` arguments that start the server with `args`, passing every environment
/// variable except the secret ones.
pub(crate) fn systemd_run_args(
  exe: &Path,
  args: &[String],
  env: &[(String, String)],
) -> Vec<String> {
  let mut out = vec![
    "--user".to_string(),
    format!("--unit={UNIT_NAME}"),
    "--collect".to_string(),
    "--quiet".to_string(),
    "--same-dir".to_string(),
  ];
  for (name, value) in env {
    if !is_secret_name(name) && !value.contains('\n') {
      out.push(format!("--setenv={name}={value}"));
    }
  }
  out.push("--".to_string());
  out.push(exe.display().to_string());
  out.push("--serve".to_string());
  out.extend(args.iter().cloned());
  out
}

fn systemd_available() -> bool {
  std::process::Command::new("systemctl")
    .args(["--user", "is-system-running"])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .status()
    .is_ok_and(|status| status.code().is_some_and(|code| code <= 1))
}

fn start_server(args: &[String]) -> Result<Launcher> {
  let exe = std::env::current_exe().context("finding the program to start")?;
  if systemd_available() {
    let env: Vec<(String, String)> = std::env::vars().collect();
    let status = std::process::Command::new("systemd-run")
      .args(systemd_run_args(&exe, args, &env))
      .stdin(std::process::Stdio::null())
      .stdout(std::process::Stdio::null())
      .stderr(std::process::Stdio::null())
      .status()
      .context("running systemd-run")?;
    if status.success() {
      return Ok(Launcher::Systemd);
    }
    log::warn!("[attach] systemd-run failed ({status}); starting the server directly");
  }
  use std::os::unix::process::CommandExt;
  let mut command = std::process::Command::new(exe);
  command
    .arg("--serve")
    .args(args)
    .current_dir("/")
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
  // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
  unsafe {
    command.pre_exec(|| {
      libc::setsid();
      Ok(())
    });
  }
  command.spawn().context("starting the server")?;
  Ok(Launcher::Detached)
}

/// Stops a running server before a fresh start (`--replace`).
fn stop_server() {
  let _ = std::process::Command::new("systemctl")
    .args(["--user", "stop", &format!("{UNIT_NAME}.service")])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .status();
}

fn connect(path: &Path, wait: Duration) -> Option<UnixStream> {
  let deadline = Instant::now() + wait;
  loop {
    if let Ok(stream) = UnixStream::connect(path) {
      return Some(stream);
    }
    if Instant::now() >= deadline {
      return None;
    }
    std::thread::sleep(Duration::from_millis(50));
  }
}

/// The UI launch as a client: attaches to the running server (or starts one with `args`) and
/// relays the terminal until the server lets go. `replace` starts a fresh server.
pub(crate) fn run_client(args: &[String], replace: bool) -> Result<()> {
  let path = socket_path()?;
  if replace {
    stop_server();
  }
  let stream = match (!replace)
    .then(|| UnixStream::connect(&path).ok())
    .flatten()
  {
    Some(stream) => stream,
    None => {
      let launcher = start_server(args)?;
      log::info!("[attach] started the server ({launcher:?})");
      connect(&path, SERVER_START_WAIT).ok_or_else(|| {
        anyhow!(
          "the player did not start; see `journalctl --user -u {UNIT_NAME}` or run with --foreground"
        )
      })?
    }
  };
  relay_terminal(stream)
}

fn relay_terminal(stream: UnixStream) -> Result<()> {
  crossterm::terminal::enable_raw_mode().context("putting the terminal in raw mode")?;
  let result = relay_until_done(stream);
  let mut out = io::stdout();
  let _ = out.write_all(TERMINAL_TEARDOWN);
  let _ = out.flush();
  let _ = crossterm::terminal::disable_raw_mode();
  result
}

/// The terminal's size, or 80×24 when it cannot say (a terminal that reports no size at all).
fn terminal_size() -> (u16, u16) {
  match crossterm::terminal::size() {
    Ok((cols, rows)) if cols > 0 && rows > 0 => (cols, rows),
    _ => (80, 24),
  }
}

fn relay_until_done(stream: UnixStream) -> Result<()> {
  let sender = Arc::new(Mutex::new(stream.try_clone()?));
  let size = terminal_size();
  send_frame(
    &sender,
    &Frame::Resize {
      cols: size.0,
      rows: size.1,
    },
  )?;

  // Keys: stdin to the server.
  {
    let sender = Arc::clone(&sender);
    spawn_named("attach-keys", move || {
      let mut stdin = io::stdin();
      let mut buffer = [0u8; 4096];
      loop {
        match stdin.read(&mut buffer) {
          Ok(0) | Err(_) => break,
          Ok(n) => {
            if send_frame(&sender, &Frame::Data(buffer[..n].to_vec())).is_err() {
              break;
            }
          }
        }
      }
    })?;
  }
  // Window size: sent again whenever it changes.
  {
    let sender = Arc::clone(&sender);
    spawn_named("attach-size", move || {
      let mut last = size;
      loop {
        std::thread::sleep(RESIZE_POLL);
        let now = terminal_size();
        if now != last {
          last = now;
          if send_frame(
            &sender,
            &Frame::Resize {
              cols: now.0,
              rows: now.1,
            },
          )
          .is_err()
          {
            break;
          }
        }
      }
    })?;
  }

  // Screen: the server's output to stdout, until it detaches the client or goes away.
  let mut reader = io::BufReader::new(stream);
  let mut out = io::stdout();
  loop {
    match Frame::read_from(&mut reader) {
      Ok(Some(Frame::Data(bytes))) => {
        out.write_all(&bytes)?;
        out.flush()?;
      }
      Ok(Some(Frame::Detach)) | Ok(None) => return Ok(()),
      Ok(Some(Frame::Resize { .. })) => {}
      Err(error) => return Err(error).context("reading from the player"),
    }
  }
}

fn send_frame(sender: &Mutex<UnixStream>, frame: &Frame) -> io::Result<()> {
  let stream = sender.lock().unwrap_or_else(|p| p.into_inner());
  (&*stream).write_all(&frame.encode())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_frame_kind_survives_a_round_trip() {
    for frame in [
      Frame::Data(b"\x1b[Ahello".to_vec()),
      Frame::Data(Vec::new()),
      Frame::Resize {
        cols: 213,
        rows: 54,
      },
      Frame::Detach,
    ] {
      let bytes = frame.encode();
      let read = Frame::read_from(&mut bytes.as_slice()).unwrap();
      assert_eq!(read, Some(frame));
    }
  }

  #[test]
  fn a_clean_end_of_stream_reads_as_none_and_a_torn_frame_is_an_error() {
    assert_eq!(Frame::read_from(&mut [].as_slice()).unwrap(), None);
    let mut torn = Frame::Data(b"abcdef".to_vec()).encode();
    torn.truncate(7);
    assert!(Frame::read_from(&mut torn.as_slice()).is_err());
  }

  #[test]
  fn an_oversized_or_unknown_frame_is_refused() {
    let mut huge = vec![FRAME_DATA];
    huge.extend_from_slice(&((MAX_FRAME as u32) + 1).to_be_bytes());
    assert!(Frame::read_from(&mut huge.as_slice()).is_err());
    let unknown = [9u8, 0, 0, 0, 0];
    assert!(Frame::read_from(&mut unknown.as_slice()).is_err());
  }

  #[test]
  fn quitting_detaches_only_a_server_that_keeps_playing() {
    // Outside server mode a quit always quits.
    assert!(!detach_instead_of_quit(true));
    assert!(!detach_instead_of_quit(false));
  }

  #[test]
  fn secret_variables_stay_out_of_the_unit() {
    let env = vec![
      ("PATH".to_string(), "/bin".to_string()),
      (
        "MUSICATUI_SOUNDCLOUD_OAUTH_TOKEN".to_string(),
        "x".to_string(),
      ),
      ("MUSICATUI_DJ_API_KEY".to_string(), "x".to_string()),
      (
        "MUSICATUI_YTDLP_COOKIES_YOUTUBE".to_string(),
        "/run/c".to_string(),
      ),
      ("MULTI".to_string(), "a\nb".to_string()),
    ];
    let args = systemd_run_args(Path::new("/bin/musicatui"), &["--debug".into()], &env);
    assert!(args.contains(&"--setenv=PATH=/bin".to_string()));
    assert!(args.contains(&"--setenv=MUSICATUI_YTDLP_COOKIES_YOUTUBE=/run/c".to_string()));
    assert!(!args
      .iter()
      .any(|a| a.contains("OAUTH_TOKEN") || a.contains("API_KEY")));
    assert!(!args.iter().any(|a| a.starts_with("--setenv=MULTI")));
    let tail: Vec<&str> = args
      .iter()
      .skip_while(|a| *a != "--")
      .map(String::as_str)
      .collect();
    assert_eq!(tail, vec!["--", "/bin/musicatui", "--serve", "--debug"]);
    assert!(args.contains(&format!("--unit={UNIT_NAME}")));
  }

  #[test]
  fn a_server_sends_screen_output_only_to_the_attached_client() {
    let (server_side, mut client_side) = UnixStream::pair().unwrap();
    let (master, _) = match open_pty() {
      Ok(pty) => pty,
      // A sandbox without /dev/ptmx cannot run this test.
      Err(_) => return,
    };
    let relay = Relay {
      master,
      client: Mutex::new(None),
    };
    relay.send(b"dropped");
    let first = relay.attach(server_side, b"setup");
    relay.send(b"shown");
    let frame = Frame::read_from(&mut client_side).unwrap();
    // The first attach of the process gets no setup of its own; a later one does.
    assert!(matches!(frame, Some(Frame::Data(ref b)) if b == b"shown" || b == b"setup"));

    // A newer client takes over: the older one is told to leave, and its late goodbye does not
    // drop the newer one.
    let (newer_side, _newer_client) = UnixStream::pair().unwrap();
    let second = relay.attach(newer_side, b"setup");
    let mut told = None;
    while let Ok(Some(frame)) = Frame::read_from(&mut client_side) {
      told = Some(frame);
    }
    assert_eq!(told, Some(Frame::Detach));
    relay.forget(first);
    assert!(
      relay.client.lock().unwrap().is_some(),
      "the newer client stays"
    );
    relay.forget(second);
    assert!(relay.client.lock().unwrap().is_none());
  }
}
