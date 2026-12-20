//! Console implementation of the first-launch surface.
//!
//! Reproduces the pre-trait stdout byte for byte: `info` is a `println!`,
//! `prompt_line` shows the prompt verbatim and reads one raw line.

use crate::core::i18n::{Language, Strings, EN};
use crate::core::onboarding::Onboarding;
use anyhow::Result;
use std::io::{stdin, stdout, Write};
use std::sync::Mutex;

pub struct ConsoleOnboarding {
  strings: Mutex<&'static Strings>,
}

impl Default for ConsoleOnboarding {
  fn default() -> Self {
    Self {
      strings: Mutex::new(&EN),
    }
  }
}

impl Onboarding for ConsoleOnboarding {
  fn strings(&self) -> &'static Strings {
    *self
      .strings
      .lock()
      .unwrap_or_else(|error| error.into_inner())
  }

  fn set_language(&self, language: Language) {
    *self
      .strings
      .lock()
      .unwrap_or_else(|error| error.into_inner()) = language.strings();
  }

  fn info(&self, text: &str) {
    println!("{text}");
  }

  fn prompt_line(&self, prompt: &str) -> Result<String> {
    print!("{prompt}");
    let _ = stdout().flush();
    let mut input = String::new();
    stdin().read_line(&mut input)?;
    Ok(input)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn console_language_changes_only_its_own_strings() {
    let localized = ConsoleOnboarding::default();
    let other = ConsoleOnboarding::default();
    assert!(std::ptr::eq(localized.strings(), &EN));

    for language in [Language::ZhHans, Language::ZhHant, Language::En] {
      localized.set_language(language);
      assert!(std::ptr::eq(localized.strings(), language.strings()));
      assert!(std::ptr::eq(other.strings(), &EN));
    }
  }
}
