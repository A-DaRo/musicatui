use super::key::Key;
use crate::core::user_config::{normalize_tick_rate_milliseconds, DEFAULT_TICK_RATE_MILLISECONDS};
use crossterm::event::{
  self, Event as CrosstermEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind,
};
use std::io::IsTerminal;
use std::{
  sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc,
  },
  thread,
  time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy)]
/// Configuration for event handling.
pub struct EventConfig {
  /// The key that is used to exit the application.
  #[allow(dead_code)]
  pub exit_key: Key,
  /// The tick rate at which the application will sent an tick event.
  pub tick_rate: Duration,
}

impl Default for EventConfig {
  fn default() -> EventConfig {
    EventConfig {
      exit_key: Key::Ctrl('c'),
      tick_rate: Duration::from_millis(DEFAULT_TICK_RATE_MILLISECONDS),
    }
  }
}

/// An occurred event.
pub enum Event {
  /// An input event occurred.
  Input(Key),
  /// A mouse event occurred.
  Mouse(MouseEvent),
  /// A tick event occurred.
  Tick(Duration),
  /// The dev inspector asks for the next frame.
  Snapshot(crate::tui::dev_inspect::Snapshot),
  /// The terminal stopped answering reads: it was closed, or its input is gone. Quit in order.
  TerminalLost,
  /// A termination signal (SIGHUP, SIGTERM or SIGINT) arrived. Quit in order.
  Signal(&'static str),
}

/// How many terminal reads in a row may fail before the terminal counts as gone. One transient
/// failure is ignored; a run of them means nobody is reading the other end any more.
pub const TERMINAL_READ_FAILURE_LIMIT: u32 = 3;

/// Whether `consecutive_failures` failed terminal reads in a row mean the terminal is gone.
pub fn terminal_gone(consecutive_failures: u32) -> bool {
  consecutive_failures >= TERMINAL_READ_FAILURE_LIMIT
}

/// Whether the terminal was there at start and is gone now (its pty was hung up).
pub fn tty_lost(was_terminal: bool, is_terminal: bool) -> bool {
  was_terminal && !is_terminal
}

/// The termination signals that end the UI in order, as installed for one listener.
#[cfg(unix)]
pub struct ShutdownSignals {
  hangup: tokio::signal::unix::Signal,
  terminate: tokio::signal::unix::Signal,
  interrupt: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl ShutdownSignals {
  /// Installs the handlers now, so a signal that arrives from here on is never lost to the
  /// default action. Needs a tokio runtime.
  pub fn install() -> std::io::Result<Self> {
    use tokio::signal::unix::{signal, SignalKind};
    Ok(Self {
      hangup: signal(SignalKind::hangup())?,
      terminate: signal(SignalKind::terminate())?,
      interrupt: signal(SignalKind::interrupt())?,
    })
  }

  /// Waits for the first of the three; returns its name.
  pub async fn recv(&mut self) -> &'static str {
    tokio::select! {
      _ = self.hangup.recv() => "SIGHUP",
      _ = self.terminate.recv() => "SIGTERM",
      _ = self.interrupt.recv() => "SIGINT",
    }
  }
}

/// Whether the reader thread hands a mouse event to the UI loop. Every
/// forwarded event locks the `App` and redraws, so pointer motion (`Moved`)
/// and most button releases are dropped. A left drag is kept: it scrubs the
/// playbar progress line and moves a pane border, and the left release ends
/// the border drag.
fn forwards_mouse(kind: MouseEventKind) -> bool {
  matches!(
    kind,
    MouseEventKind::Down(_)
      | MouseEventKind::Drag(MouseButton::Left)
      | MouseEventKind::Up(MouseButton::Left)
      | MouseEventKind::ScrollUp
      | MouseEventKind::ScrollDown
  )
}

/// A small event handler that wrap crossterm input and tick event. Each event
/// type is handled in its own thread and returned to a common `Receiver`
pub struct Events {
  rx: mpsc::Receiver<Event>,
  /// The event `next` read past a run of ticks, returned by the next call.
  held: Option<Event>,
  tick_rate_milliseconds: Arc<AtomicU64>,
  // Need to be kept around to prevent disposing the sender side.
  _tx: mpsc::Sender<Event>,
}

impl Events {
  /// Constructs an new instance of `Events` with the default config.
  pub fn new(tick_rate: u64) -> Events {
    Events::with_config(EventConfig {
      tick_rate: Duration::from_millis(tick_rate),
      ..Default::default()
    })
  }

  /// Constructs an new instance of `Events` from given config.
  pub fn with_config(config: EventConfig) -> Events {
    let (tx, rx) = mpsc::channel();
    let tick_rate_milliseconds = Arc::new(AtomicU64::new(normalize_tick_rate_milliseconds(
      config.tick_rate.as_millis().try_into().unwrap_or(i64::MAX),
    )));

    // A hung-up pty never fails a read: crossterm reads zero bytes in a loop and never returns,
    // so the reader thread below cannot notice. A watcher checks whether stdin, a terminal at
    // start, is still one; after a hangup it no longer is.
    if std::io::stdin().is_terminal() {
      let watch_tx = tx.clone();
      thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(500));
        if tty_lost(true, std::io::stdin().is_terminal()) {
          log::warn!("[ui] the terminal was closed, quitting");
          let _ = watch_tx.send(Event::TerminalLost);
          break;
        }
      });
    }

    let event_tx = tx.clone();
    let event_tick_rate_milliseconds = tick_rate_milliseconds.clone();
    thread::spawn(move || {
      let mut last_tick = Instant::now();
      let mut failures: u32 = 0;
      loop {
        let tick_rate = Duration::from_millis(event_tick_rate_milliseconds.load(Ordering::Relaxed));

        // Poll only until the next tick is due, so input events don't push the
        // tick schedule back.
        let poll_timeout = tick_rate.saturating_sub(last_tick.elapsed());
        match event::poll(poll_timeout).and_then(|ready| {
          if ready {
            event::read().map(Some)
          } else {
            Ok(None)
          }
        }) {
          Ok(None) => failures = 0,
          Ok(Some(event)) => {
            failures = 0;
            match event {
              // Only process key press events, not release or repeat.
              // This fixes duplicate key events on Windows where both
              // Press and Release events are sent for each key press.
              CrosstermEvent::Key(key) if key.kind == KeyEventKind::Press => {
                let key = Key::from(key);
                // If send fails, the receiver has been dropped (app is closing)
                if event_tx.send(Event::Input(key)).is_err() {
                  break;
                }
              }
              CrosstermEvent::Mouse(mouse)
                if forwards_mouse(mouse.kind) && event_tx.send(Event::Mouse(mouse)).is_err() =>
              {
                break;
              }
              _ => {}
            }
          }
          // A failed read is usually transient (a signal, a resize race). A run of them means the
          // terminal is gone: tell the UI to quit in order instead of spinning on a dead pty.
          Err(error) => {
            failures += 1;
            if terminal_gone(failures) {
              log::warn!("[ui] terminal reads failed {failures} times in a row, quitting: {error}");
              let _ = event_tx.send(Event::TerminalLost);
              break;
            }
            thread::sleep(Duration::from_millis(50));
          }
        }

        // Only send a tick when one is actually due. Ticks used to be sent
        // unconditionally here, so every keypress enqueued an extra Tick right
        // after its Input, and the main loop drew two full frames per
        // keystroke. Input events keep their own immediate redraw; the tick
        // cadence stays fixed at tick_rate regardless of input.
        let elapsed = last_tick.elapsed();
        if elapsed >= tick_rate {
          last_tick = Instant::now();
          // If send fails, the receiver has been dropped (app is closing)
          if event_tx.send(Event::Tick(elapsed)).is_err() {
            break;
          }
        }
      }
    });

    Events {
      rx,
      held: None,
      tick_rate_milliseconds,
      _tx: tx,
    }
  }

  /// A sender into the channel the terminal reader feeds.
  pub fn sender(&self) -> mpsc::Sender<Event> {
    self._tx.clone()
  }

  pub fn set_tick_rate(&self, tick_rate: u64) {
    let tick_rate = normalize_tick_rate_milliseconds(tick_rate as i64);
    if self.tick_rate_milliseconds.load(Ordering::Relaxed) != tick_rate {
      self
        .tick_rate_milliseconds
        .store(tick_rate, Ordering::Relaxed);
    }
  }

  /// Attempts to read an event.
  /// This function will block the current thread.
  pub fn next(&mut self) -> Result<Event, mpsc::RecvError> {
    next_coalesced(&self.rx, &mut self.held)
  }
}

/// The next event, with the ticks queued behind a tick merged into it, so a
/// frame slower than the tick rate does not queue ticks in front of the keys.
fn next_coalesced(
  rx: &mpsc::Receiver<Event>,
  held: &mut Option<Event>,
) -> Result<Event, mpsc::RecvError> {
  let event = match held.take() {
    Some(event) => event,
    None => rx.recv()?,
  };
  let Event::Tick(mut elapsed) = event else {
    return Ok(event);
  };
  while let Ok(next) = rx.try_recv() {
    match next {
      Event::Tick(more) => elapsed += more,
      other => {
        *held = Some(other);
        break;
      }
    }
  }
  Ok(Event::Tick(elapsed))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn queued_ticks_merge_into_one_and_the_key_behind_them_keeps_its_place() {
    let (tx, rx) = mpsc::channel();
    let mut held = None;
    for event in [
      Event::Tick(Duration::from_millis(16)),
      Event::Tick(Duration::from_millis(17)),
      Event::Input(Key::Char('j')),
      Event::Tick(Duration::from_millis(16)),
    ] {
      tx.send(event).unwrap();
    }

    let mut next = || next_coalesced(&rx, &mut held).unwrap();

    assert!(matches!(next(), Event::Tick(elapsed) if elapsed == Duration::from_millis(33)));
    assert!(matches!(next(), Event::Input(Key::Char('j'))));
    assert!(matches!(next(), Event::Tick(elapsed) if elapsed == Duration::from_millis(16)));
  }

  #[test]
  fn left_drag_and_its_release_are_forwarded_to_the_mouse_handler() {
    assert!(forwards_mouse(MouseEventKind::Drag(MouseButton::Left)));
    assert!(forwards_mouse(MouseEventKind::Up(MouseButton::Left)));
    assert!(!forwards_mouse(MouseEventKind::Up(MouseButton::Right)));
  }

  #[test]
  fn pointer_moves_are_not_forwarded() {
    assert!(!forwards_mouse(MouseEventKind::Moved));
    assert!(forwards_mouse(MouseEventKind::Down(MouseButton::Left)));
    assert!(forwards_mouse(MouseEventKind::ScrollUp));
  }
}

#[cfg(all(test, unix))]
mod shutdown_tests {
  use super::*;

  #[test]
  fn a_failed_terminal_read_is_tolerated_until_the_limit() {
    assert!(!terminal_gone(1));
    assert!(!terminal_gone(TERMINAL_READ_FAILURE_LIMIT - 1));
    assert!(terminal_gone(TERMINAL_READ_FAILURE_LIMIT));
    assert!(terminal_gone(TERMINAL_READ_FAILURE_LIMIT + 5));
  }

  #[test]
  fn only_a_terminal_that_was_there_at_start_can_be_lost() {
    assert!(tty_lost(true, false));
    assert!(!tty_lost(true, true));
    assert!(!tty_lost(false, false));
  }

  #[test]
  fn a_terminate_signal_reaches_the_shutdown_listener() {
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    runtime.block_on(async {
      let mut signals = ShutdownSignals::install().unwrap();
      // SAFETY: raise only queues a signal to this process; the handler installed above catches it.
      unsafe {
        libc::raise(libc::SIGTERM);
      }
      let name = tokio::time::timeout(Duration::from_secs(5), signals.recv())
        .await
        .expect("the signal reaches the listener");
      assert_eq!(name, "SIGTERM");
    });
  }
}
