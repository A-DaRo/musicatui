//! A client of the detachable UI's socket that reads the screen as text and presses keys. Tests
//! and the MCP screen tools use it to drive the real app. It speaks the same frames as the
//! terminal client and feeds the screen bytes to a terminal emulator, so what it reads is what a
//! user would see.
//!
//! Only `std`, `anyhow` and `vt100` are used, and the frame format comes from the sibling `frame`
//! module, so the integration tests include this file directly.

// The integration tests include this file and use the parts the MCP tools do not.
#![allow(dead_code)]

use std::io::Write;
use std::num::NonZeroU16;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

use super::frame::Frame;

/// The window size a driver asks for unless told otherwise.
pub const DEFAULT_SIZE: (u16, u16) = (100, 30);

/// The pause after a lone Esc before the next key, so a terminal reader does not join them.
const ESC_GAP: Duration = Duration::from_millis(30);

struct Shared {
  inner: Mutex<Inner>,
  changed: Condvar,
}

struct Inner {
  parser: vt100::Parser,
  /// The server told this client to leave (another client took the screen).
  detached: bool,
  /// How many screen frames have arrived.
  frames: u64,
  /// The connection ended.
  closed: bool,
}

impl Shared {
  fn lock(&self) -> MutexGuard<'_, Inner> {
    self.inner.lock().unwrap_or_else(|p| p.into_inner())
  }
}

/// One connection to the UI's socket, with the screen kept up to date on a reader thread.
pub struct Driver {
  writer: Mutex<UnixStream>,
  shared: Arc<Shared>,
}

fn nonzero(value: u16) -> NonZeroU16 {
  NonZeroU16::new(value.max(1)).unwrap_or(NonZeroU16::MIN)
}

impl Driver {
  /// Connects to `socket`, sends the window size `(cols, rows)` and starts reading the screen.
  pub fn connect(socket: &Path, size: (u16, u16)) -> Result<Driver> {
    let stream =
      UnixStream::connect(socket).with_context(|| format!("connecting to {}", socket.display()))?;
    let reader = stream.try_clone().context("cloning the socket")?;
    let (cols, rows) = size;
    let shared = Arc::new(Shared {
      inner: Mutex::new(Inner {
        parser: vt100::Parser::new(nonzero(rows), nonzero(cols), 0),
        detached: false,
        frames: 0,
        closed: false,
      }),
      changed: Condvar::new(),
    });
    let driver = Driver {
      writer: Mutex::new(stream),
      shared: Arc::clone(&shared),
    };
    driver.send(&Frame::Resize { cols, rows })?;
    std::thread::Builder::new()
      .name("drive-reader".into())
      .spawn(move || read_screen(reader, &shared))
      .context("starting the reader thread")?;
    Ok(driver)
  }

  fn send(&self, frame: &Frame) -> Result<()> {
    let mut writer = self.writer.lock().unwrap_or_else(|p| p.into_inner());
    writer
      .write_all(&frame.encode())
      .map_err(|error| anyhow!("the UI socket is closed: {error}"))
  }

  /// Sends keys written in the syntax of [`encode_keys`]. A lone Esc is sent on its own, so the
  /// app reads it as Esc and not as the Alt modifier of the key after it.
  pub fn press(&self, keys: &str) -> Result<()> {
    for (index, chunk) in encode_keys(keys)?.into_iter().enumerate() {
      if index > 0 {
        std::thread::sleep(ESC_GAP);
      }
      self.send(&Frame::Data(chunk))?;
    }
    Ok(())
  }

  /// Changes the window size.
  pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
    self
      .shared
      .lock()
      .parser
      .set_size(nonzero(rows), nonzero(cols));
    self.send(&Frame::Resize { cols, rows })
  }

  /// The visible screen as text: one line per row, trailing spaces trimmed.
  pub fn screen(&self) -> String {
    screen_text(&self.shared.lock().parser)
  }

  /// Waits until `text` is on the screen. The error carries the screen when time runs out.
  pub fn wait_for(&self, text: &str, timeout: Duration) -> Result<()> {
    self
      .wait_until(|screen| screen.contains(text), timeout)
      .map(|_| ())
      .map_err(|screen| anyhow!("timed out waiting for {text:?}; the screen shows:\n{screen}"))
  }

  /// Waits until `text` is no longer on the screen.
  pub fn wait_for_gone(&self, text: &str, timeout: Duration) -> Result<()> {
    self
      .wait_until(|screen| !screen.contains(text), timeout)
      .map(|_| ())
      .map_err(|screen| {
        anyhow!("timed out waiting for {text:?} to go; the screen shows:\n{screen}")
      })
  }

  /// Waits until `done` accepts the screen text. `Ok` carries the matching screen; `Err` the last
  /// screen seen when the timeout ran out or the connection ended.
  pub fn wait_until(
    &self,
    done: impl Fn(&str) -> bool,
    timeout: Duration,
  ) -> std::result::Result<String, String> {
    let deadline = Instant::now() + timeout;
    let mut inner = self.shared.lock();
    loop {
      let screen = screen_text(&inner.parser);
      if done(&screen) {
        return Ok(screen);
      }
      let now = Instant::now();
      if now >= deadline || inner.closed || inner.detached {
        return Err(screen);
      }
      inner = self
        .shared
        .changed
        .wait_timeout(inner, deadline - now)
        .unwrap_or_else(|p| p.into_inner())
        .0;
    }
  }

  /// Waits until no screen output has arrived for `quiet`, or `max` has passed, and returns the
  /// screen. This is how a caller reads the result of a key without knowing what to wait for.
  pub fn settle(&self, quiet: Duration, max: Duration) -> String {
    let deadline = Instant::now() + max;
    let mut inner = self.shared.lock();
    loop {
      let seen = inner.frames;
      let now = Instant::now();
      if now >= deadline || inner.closed || inner.detached {
        break;
      }
      let wait = quiet.min(deadline - now);
      inner = self
        .shared
        .changed
        .wait_timeout(inner, wait)
        .unwrap_or_else(|p| p.into_inner())
        .0;
      if inner.frames == seen {
        break;
      }
    }
    screen_text(&inner.parser)
  }

  /// Whether the server told this client to leave.
  pub fn detached(&self) -> bool {
    self.shared.lock().detached
  }

  /// Whether the connection has ended (the server exited, or this client left).
  pub fn closed(&self) -> bool {
    self.shared.lock().closed
  }

  /// Waits until the server has told this client to leave or the connection ended.
  pub fn wait_for_detach(&self, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut inner = self.shared.lock();
    while !inner.detached && !inner.closed {
      let now = Instant::now();
      if now >= deadline {
        return false;
      }
      inner = self
        .shared
        .changed
        .wait_timeout(inner, deadline - now)
        .unwrap_or_else(|p| p.into_inner())
        .0;
    }
    true
  }

  /// Leaves the UI running and closes this connection.
  pub fn detach(self) {
    let _ = self.send(&Frame::Detach);
    let writer = self.writer.lock().unwrap_or_else(|p| p.into_inner());
    let _ = writer.shutdown(std::net::Shutdown::Both);
  }
}

fn screen_text(parser: &vt100::Parser) -> String {
  let screen = parser.screen();
  let (_, cols) = screen.size();
  screen
    .rows(0, cols.get())
    .map(|row| row.trim_end().to_string())
    .collect::<Vec<_>>()
    .join("\n")
}

fn read_screen(stream: UnixStream, shared: &Shared) {
  let mut reader = std::io::BufReader::new(&stream);
  loop {
    match Frame::read_from(&mut reader) {
      Ok(Some(Frame::Data(bytes))) => {
        // The UI asks the terminal where the cursor is and what it supports as it starts; a
        // missing answer makes it wait, so the usual questions are answered here.
        for reply in terminal_replies(&bytes) {
          let _ = (&stream).write_all(&Frame::Data(reply.to_vec()).encode());
        }
        let mut inner = shared.lock();
        inner.parser.process(&bytes);
        inner.frames += 1;
      }
      Ok(Some(Frame::Detach)) => {
        shared.lock().detached = true;
      }
      Ok(Some(Frame::Resize { .. })) => {}
      Ok(None) | Err(_) => break,
    }
    shared.changed.notify_all();
  }
  shared.lock().closed = true;
  shared.changed.notify_all();
}

/// Answers to the queries a terminal UI sends at start: the cursor position and the device
/// attributes.
fn terminal_replies(bytes: &[u8]) -> Vec<&'static [u8]> {
  let mut replies = Vec::new();
  let has = |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
  if has(b"\x1b[6n") {
    replies.push(&b"\x1b[1;1R"[..]);
  }
  if has(b"\x1b[c") {
    replies.push(&b"\x1b[?62;c"[..]);
  }
  replies
}

/// Turns the key syntax into the bytes a terminal sends, in chunks that end after each `<Esc>`. Plain characters stand for themselves;
/// `<Enter>`, `<Esc>`, `<Tab>`, `<Space>`, `<Up>`, `<Down>`, `<Left>`, `<Right>`, `<BS>` and
/// `<C-x>` (control plus a letter) name the rest, and `<lt>` is a literal `<`.
pub fn encode_keys(keys: &str) -> Result<Vec<Vec<u8>>> {
  let mut chunks = Vec::new();
  let mut out = Vec::new();
  let mut rest = keys;
  while let Some(c) = rest.chars().next() {
    if c != '<' {
      let mut buf = [0u8; 4];
      out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
      rest = &rest[c.len_utf8()..];
      continue;
    }
    let Some(end) = rest.find('>') else {
      bail!("unclosed `<` in keys {keys:?}; write `<lt>` for a literal `<`");
    };
    let name = &rest[1..end];
    match name.to_ascii_lowercase().as_str() {
      "enter" | "cr" | "return" => out.push(b'\r'),
      "esc" | "escape" => {
        out.push(0x1b);
        chunks.push(std::mem::take(&mut out));
      }
      "tab" => out.push(b'\t'),
      "space" => out.push(b' '),
      "bs" | "backspace" => out.push(0x7f),
      "up" => out.extend_from_slice(b"\x1b[A"),
      "down" => out.extend_from_slice(b"\x1b[B"),
      "right" => out.extend_from_slice(b"\x1b[C"),
      "left" => out.extend_from_slice(b"\x1b[D"),
      "lt" => out.push(b'<'),
      lower => match lower.strip_prefix("c-").map(str::as_bytes) {
        Some([letter]) if letter.is_ascii_alphabetic() => out.push(letter & 0x1f),
        _ => bail!("unknown key <{name}> in {keys:?}"),
      },
    }
    rest = &rest[end + 1..];
  }
  if !out.is_empty() {
    chunks.push(out);
  }
  Ok(chunks)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn plain_characters_and_named_keys_encode_as_terminal_bytes() {
    let flat = |keys: &str| encode_keys(keys).unwrap().concat();
    assert_eq!(flat("ab"), b"ab");
    assert_eq!(flat("/rock<Enter>"), b"/rock\r");
    assert_eq!(flat("<Esc><Tab><Space>"), b"\x1b\t ");
    assert_eq!(flat("<Up><Down><Right><Left>"), b"\x1b[A\x1b[B\x1b[C\x1b[D");
    assert_eq!(flat("<C-c><C-X>"), [3, 24]);
    assert_eq!(flat("<lt>"), b"<");
    assert_eq!(flat("é"), "é".as_bytes());
    assert_eq!(
      encode_keys("<Esc>x<Esc>").unwrap(),
      vec![b"\x1b".to_vec(), b"x\x1b".to_vec()]
    );
  }

  #[test]
  fn an_unknown_or_unclosed_key_is_an_error() {
    assert!(encode_keys("<Bogus>").is_err());
    assert!(encode_keys("<C-1>").is_err());
    assert!(encode_keys("a<Enter").is_err());
  }

  #[test]
  fn the_screen_is_the_visible_grid_with_trailing_spaces_trimmed() {
    let mut parser = vt100::Parser::new(nonzero(3), nonzero(10), 0);
    parser.process(b"hi   \r\n\x1b[2;3Hyo");
    assert_eq!(screen_text(&parser), "hi\n  yo\n");
  }

  /// A stand-in server: sends `first`, then waits for one key frame, sends `second`, and tells the
  /// client to leave. Returns the socket path and the thread that reports what the client sent.
  fn fake_server(
    first: &'static [u8],
    second: &'static [u8],
  ) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::thread::JoinHandle<Vec<Frame>>,
  ) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tui.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let handle = std::thread::spawn(move || {
      let (mut stream, _) = listener.accept().unwrap();
      let mut got = vec![Frame::read_from(&mut stream).unwrap().unwrap()];
      stream
        .write_all(&Frame::Data(first.to_vec()).encode())
        .unwrap();
      got.push(Frame::read_from(&mut stream).unwrap().unwrap());
      stream
        .write_all(&Frame::Data(second.to_vec()).encode())
        .unwrap();
      stream.write_all(&Frame::Detach.encode()).unwrap();
      got
    });
    (dir, path, handle)
  }

  #[test]
  fn a_driver_sends_its_size_and_keys_and_reads_the_screen_the_server_draws() {
    let (_dir, path, server) = fake_server(b"\x1b[2Jhello", b"\x1b[2J\x1b[1;1Hworld");
    let driver = Driver::connect(&path, (40, 10)).unwrap();
    driver.wait_for("hello", Duration::from_secs(5)).unwrap();
    driver.press("a<Enter>").unwrap();
    driver.wait_for("world", Duration::from_secs(5)).unwrap();
    assert!(driver.wait_for_detach(Duration::from_secs(5)));
    let error = driver
      .wait_for("never", Duration::from_millis(50))
      .unwrap_err();
    assert!(
      error.to_string().contains("world"),
      "the error shows the screen: {error}"
    );
    let got = server.join().unwrap();
    assert_eq!(got[0], Frame::Resize { cols: 40, rows: 10 });
    assert_eq!(got[1], Frame::Data(b"a\r".to_vec()));
  }

  #[test]
  fn settle_returns_once_the_output_goes_quiet() {
    let (_dir, path, server) = fake_server(b"ready", b"x");
    let driver = Driver::connect(&path, (40, 10)).unwrap();
    let screen = driver.settle(Duration::from_millis(100), Duration::from_secs(5));
    assert_eq!(screen.lines().next(), Some("ready"));
    driver.press("k").unwrap();
    server.join().unwrap();
  }

  #[test]
  fn the_start_up_queries_get_answers() {
    assert_eq!(terminal_replies(b"x\x1b[6ny"), vec![&b"\x1b[1;1R"[..]]);
    assert!(terminal_replies(b"plain").is_empty());
  }
}
