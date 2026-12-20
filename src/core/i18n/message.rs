//! An error's presentation text stays separate from its English diagnostic.
#![cfg_attr(not(feature = "dj-core"), allow(dead_code))]
use super::Language;
#[cfg(any(test, feature = "dj-core"))]
use super::{Strings, EN, ZH_HANS, ZH_HANT};

#[derive(Debug, Clone)]
pub(crate) struct LocalizedMessage {
  english: String,
  simplified: String,
  traditional: String,
}

impl LocalizedMessage {
  #[cfg(any(test, feature = "dj-core"))]
  pub(crate) fn new(render: impl Fn(&Strings) -> String) -> Self {
    Self {
      english: render(&EN),
      simplified: render(&ZH_HANS),
      traditional: render(&ZH_HANT),
    }
  }

  pub(crate) fn text(&self, language: Language) -> &str {
    match language {
      Language::ZhHans => &self.simplified,
      Language::ZhHant => &self.traditional,
      Language::Auto | Language::En => &self.english,
    }
  }
}

impl std::fmt::Display for LocalizedMessage {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.english)
  }
}

impl std::error::Error for LocalizedMessage {}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_message_keeps_its_english_diagnostic_and_a_separate_presentation() {
    let message = LocalizedMessage::new(|s| s.status.tools.catalogue_unavailable.to_string());

    assert_eq!(message.to_string(), EN.status.tools.catalogue_unavailable);
    assert_eq!(
      message.text(Language::En),
      EN.status.tools.catalogue_unavailable
    );
    assert_eq!(
      message.text(Language::ZhHans),
      ZH_HANS.status.tools.catalogue_unavailable
    );
    assert_eq!(
      message.text(Language::ZhHant),
      ZH_HANT.status.tools.catalogue_unavailable
    );
  }
}
