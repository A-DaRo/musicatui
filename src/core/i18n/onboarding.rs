//! First-run source selection, setup and login messages.

use crate::core::source::Source;

use super::format_template;

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct OnboardingStrings {
  pub choose_template: &'static str,
  pub note_youtube: &'static str,
  pub config_save_failed_template: &'static str,
  pub ok: &'static str,
  pub failed_template: &'static str,
  pub username: &'static str,
  pub password: &'static str,
  pub required: &'static str,
}

pub const EN: OnboardingStrings = OnboardingStrings {
  choose_template: "\nChoose (1-{max}): ",
  note_youtube: "free, needs the yt-dlp binary",
  config_save_failed_template: "Could not save {path}: {error}",
  ok: "OK",
  failed_template: "failed: {error}",
  username: "Username",
  password: "Password",
  required: "  (required)",
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANS: OnboardingStrings = OnboardingStrings {
  choose_template: "\n请选择（1-{max}）： ",
  note_youtube: "免费，需要 yt-dlp 程序",
  config_save_failed_template: "无法保存 {path}：{error}",
  ok: "完成",
  failed_template: "失败：{error}",
  username: "用户名",
  password: "密码",
  required: "  （必填）",
  ..EN
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANT: OnboardingStrings = OnboardingStrings {
  choose_template: "\n請選擇（1-{max}）： ",
  note_youtube: "免費，需要 yt-dlp 程式",
  config_save_failed_template: "無法儲存 {path}：{error}",
  ok: "完成",
  failed_template: "失敗：{error}",
  username: "使用者名稱",
  password: "密碼",
  required: "  （必填）",
  ..EN
};

// The serialized table is shared by all frontends; individual setup flows
// are compiled only when their source or the terminal frontend is enabled.
// Each helper's callers sit behind an optional source or frontend, so only the
// build with all of them (CI's all-sources leg) checks that none is dead.
#[allow(dead_code)]
impl OnboardingStrings {
  pub fn source_note(&self, source: Source) -> &'static str {
    match source {
      Source::YouTube => self.note_youtube,
      // Both run through yt-dlp, the same binary the YouTube note names.
      Source::Bandcamp | Source::SoundCloud => self.note_youtube,
    }
  }

  pub fn choose(&self, max: usize) -> String {
    format_template(self.choose_template, &[("max", &max.to_string())])
  }

  pub fn config_save_failed(&self, path: &str, error: &str) -> String {
    format_template(
      self.config_save_failed_template,
      &[("path", path), ("error", error)],
    )
  }

  pub fn failed(&self, error: &str) -> String {
    format_template(self.failed_template, &[("error", error)])
  }
}
