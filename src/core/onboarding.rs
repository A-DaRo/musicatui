//! The first-launch interaction surface.
//!
//! Core and infra never talk to the console: every interactive first-run flow
//! (the source picker, the Spotify pairing code, source credential prompts)
//! goes through this trait so the
//! frontend decides how to present it. The terminal frontend's
//! `ConsoleOnboarding` (`tui/onboarding.rs`) reproduces the historical stdout
//! byte for byte; a windowed frontend can implement the same surface with
//! dialogs instead.
//!
//! The retry loops, validation, and persistence stay with the callers - this
//! trait is only the presentation boundary.

use crate::core::i18n::{Language, Strings, EN};
use anyhow::Result;

pub trait Onboarding: Send + Sync {
  /// UI text for this frontend's resolved language. Scripted and headless
  /// callers keep the historical English surface unless they opt in.
  fn strings(&self) -> &'static Strings {
    &EN
  }

  /// Select the resolved language after configuration has been loaded.
  /// Frontends with their own language state may keep that selection instead.
  fn set_language(&self, _language: Language) {}

  /// Show one informational message, terminated like a line (a `println!` on
  /// the console). Multi-line text is passed whole.
  fn info(&self, text: &str);

  /// Show `prompt` verbatim (nothing appended) and read one line of input,
  /// returned exactly as read - trailing newline included, as
  /// [`std::io::BufRead::read_line`] produces it. Callers trim where they
  /// mean to.
  fn prompt_line(&self, prompt: &str) -> Result<String>;

  /// [`Self::prompt_line`] for a value the frontend must not echo.
  #[allow(dead_code)]
  fn prompt_masked(&self, prompt: &str) -> Result<String> {
    self.prompt_line(prompt)
  }
}
