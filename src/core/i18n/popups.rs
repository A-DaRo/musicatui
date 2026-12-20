//! Popup and dialog copy. User names, titles, paths, codes and URLs are inserted literally.

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct PopupStrings {
  pub resume_template: &'static str,
  pub now_playing: &'static str,
  pub queue_empty_template: &'static str,
  pub queue_up_next: &'static str,
  pub queue_title_template: &'static str,
  pub api_response: &'static str,
  pub error_back: &'static str,
  pub error_title: &'static str,
  pub log_hint: &'static str,
  pub log_file: &'static str,
  pub delete_playlist_question: &'static str,
  pub question_mark: &'static str,
  pub confirm: &'static str,
  pub remove_track_question: &'static str,
  pub track_template: &'static str,
  pub playlist_template: &'static str,
  pub remove_track: &'static str,
  pub fallback_terminal: &'static str,
  pub fallback_question: &'static str,
  pub save_shortcut_template: &'static str,
  pub save_shortcut_fallback: &'static str,
  pub ok: &'static str,
  pub cancel: &'static str,
  pub add_track_title: &'static str,
  pub selected_track: &'static str,
  pub choose_playlist_template: &'static str,
  pub no_editable_playlists: &'static str,
  pub playlist_picker_controls_template: &'static str,
  pub playlist_picker_search_prompt: &'static str,
  pub playlist_picker_search_edit_hint: &'static str,
  pub playlist_picker_search_hint_template: &'static str,
  pub no_matching_playlists_template: &'static str,
  pub announcement_info: &'static str,
  pub announcement_warning: &'static str,
  pub announcement_critical: &'static str,
  pub announcement_more_template: &'static str,
  pub announcement_dismiss: &'static str,
  pub announcement_title: &'static str,
  pub recap_ready: &'static str,
  pub recap_listens_template: &'static str,
  pub recap_browser: &'static str,
  pub recap_controls: &'static str,
  pub recap_title: &'static str,
  pub recap_year_ready: &'static str,
  pub recap_year_listens_template: &'static str,
  pub recap_year_title: &'static str,
  pub exit_question: &'static str,
  pub exit_yes_no: &'static str,
  pub exit_controls: &'static str,
  pub exit_title: &'static str,
  pub generating: &'static str,
  pub plugin_close_hint: &'static str,
  pub fallback_session_only: &'static str,
}

pub const EN: PopupStrings = PopupStrings {
  resume_template: "Resumes: {station}",
  now_playing: "Now playing: ",
  queue_empty_template: "Queue is empty — press {key} on a track to add it",
  queue_up_next: "Up next from context:",
  queue_title_template: "Queue  ({key} remove · J/K move · Enter play · Esc back)",
  api_response: "Api response: ",
  error_back: "\nPress <Esc> to return",
  error_title: "Error",
  log_hint: "Rerun with --debug for more detail. Read it before posting publicly.",
  log_file: "Log file: ",
  delete_playlist_question: "Are you sure you want to delete the playlist: ",
  question_mark: "?",
  confirm: "Confirm",
  remove_track_question: "Remove this track from playlist?",
  track_template: "Track: {name}",
  playlist_template: "Playlist: {name}",
  remove_track: "Remove Track",
  fallback_terminal: "Ctrl+, is not reported by this terminal stack.",
  fallback_question: "Use fallback shortcut for Open Settings?",
  save_shortcut_template: "Save as: {key}",
  save_shortcut_fallback: "Save Shortcut Fallback",
  ok: "Ok",
  cancel: "Cancel",
  add_track_title: "Add Track To Playlist",
  selected_track: "Selected track",
  choose_playlist_template: "Choose a playlist for: {track}",
  no_editable_playlists: "No editable playlists available",
  playlist_picker_controls_template:
    "Enter add/open | q cancel | {down}/{up} or arrows move | H/L jump",
  playlist_picker_search_prompt: "Search: ",
  playlist_picker_search_edit_hint: "  Enter: apply  Esc: clear",
  playlist_picker_search_hint_template: "{key} search playlists",
  no_matching_playlists_template: "No playlists match \"{query}\"",
  announcement_info: "INFO",
  announcement_warning: "WARNING",
  announcement_critical: "CRITICAL",
  announcement_more_template: "More: {url}",
  announcement_dismiss: "[Press ENTER or ESC to dismiss]",
  announcement_title: " Announcement ",
  recap_ready: "Your monthly listening recap is ready! 🎉",
  recap_listens_template: "{count} listens made it into your 30-day recap.",
  recap_browser: "Open it in the browser to view and download your share card.",
  recap_controls: "[ENTER] Open   [ESC] Later   [d] Don't show this again",
  recap_title: " Monthly Recap ",
  recap_year_ready: "Your {year} listening recap is ready! 🎉",
  recap_year_listens_template: "{count} listens made it into your {year} recap.",
  recap_year_title: " {year} Recap ",
  exit_question: "Exit musicatui?",
  exit_yes_no: "Press Y for Yes or N for No",
  exit_controls: "[ENTER = Yes, ESC = No]",
  exit_title: " Confirm Exit ",
  generating: "Generating…",
  plugin_close_hint: "(Esc to close)",
  fallback_session_only: "Using Alt+, for this session only",
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANS: PopupStrings = PopupStrings {
  resume_template: "随后恢复：{station}",
  now_playing: "正在播放：",
  queue_empty_template: "队列为空 — 选中曲目后按 {key} 添加",
  queue_up_next: "所属列表的后续曲目：",
  queue_title_template: "队列（{key} 移除 · J/K 移动 · Enter 播放 · Esc 返回）",
  api_response: "API 响应：",
  error_back: "\n按 <Esc> 返回",
  error_title: "错误",
  log_hint: "使用 --debug 重新运行可查看详情。公开发布日志前请先检查内容。",
  log_file: "日志文件：",
  delete_playlist_question: "即将删除以下播放列表：",
  question_mark: "确定吗？",
  confirm: "确认",
  remove_track_question: "从播放列表中移除这首曲目吗？",
  track_template: "曲目：{name}",
  playlist_template: "播放列表：{name}",
  remove_track: "移除曲目",
  fallback_terminal: "当前终端无法传递 Ctrl+, 按键。",
  fallback_question: "使用备用快捷键打开设置吗？",
  save_shortcut_template: "保存为：{key}",
  save_shortcut_fallback: "保存备用快捷键",
  ok: "确定",
  cancel: "取消",
  add_track_title: "将曲目加入播放列表",
  selected_track: "所选曲目",
  choose_playlist_template: "为曲目选择播放列表：{track}",
  no_editable_playlists: "没有可编辑的播放列表",
  playlist_picker_controls_template:
    "Enter 添加/打开 | q 取消 | {down}/{up} 或方向键移动 | H/L 跳转",
  playlist_picker_search_prompt: "搜索：",
  playlist_picker_search_edit_hint: "  Enter：应用  Esc：清除",
  playlist_picker_search_hint_template: "{key} 搜索播放列表",
  no_matching_playlists_template: "没有匹配“{query}”的播放列表",
  announcement_info: "信息",
  announcement_warning: "警告",
  announcement_critical: "紧急",
  announcement_more_template: "详情：{url}",
  announcement_dismiss: "[按 ENTER 或 ESC 关闭]",
  announcement_title: " 公告 ",
  recap_ready: "你的月度听歌回顾已生成！🎉",
  recap_listens_template: "你的 30 天回顾收录了 {count} 次播放。",
  recap_browser: "在浏览器中打开，可查看并下载分享卡片。",
  recap_controls: "[ENTER] 打开   [ESC] 稍后   [d] 不再提示",
  recap_title: " 月度回顾 ",
  recap_year_ready: "你的 {year} 年度听歌回顾已生成！🎉",
  recap_year_listens_template: "你的 {year} 年回顾收录了 {count} 次播放。",
  recap_year_title: " {year} 年度回顾 ",
  exit_question: "退出 musicatui？",
  exit_yes_no: "按 Y 确认，按 N 取消",
  exit_controls: "[ENTER = 确认，ESC = 取消]",
  exit_title: " 确认退出 ",
  generating: "生成中…",
  plugin_close_hint: "（Esc 关闭）",
  fallback_session_only: "仅在本次会话中使用 Alt+,",
  ..EN
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANT: PopupStrings = PopupStrings {
  resume_template: "隨後恢復：{station}",
  now_playing: "正在播放：",
  queue_empty_template: "佇列為空 — 選取曲目後按 {key} 加入",
  queue_up_next: "所屬清單的後續曲目：",
  queue_title_template: "佇列（{key} 移除 · J/K 移動 · Enter 播放 · Esc 返回）",
  api_response: "API 回應：",
  error_back: "\n按 <Esc> 返回",
  error_title: "錯誤",
  log_hint: "使用 --debug 重新執行可查看詳情。公開發布日誌前請先檢查內容。",
  log_file: "日誌檔案：",
  delete_playlist_question: "即將刪除以下播放清單：",
  question_mark: "確定嗎？",
  confirm: "確認",
  remove_track_question: "從播放清單中移除這首曲目嗎？",
  track_template: "曲目：{name}",
  playlist_template: "播放清單：{name}",
  remove_track: "移除曲目",
  fallback_terminal: "目前終端機無法傳遞 Ctrl+, 按鍵。",
  fallback_question: "使用備用快速鍵開啟設定嗎？",
  save_shortcut_template: "儲存為：{key}",
  save_shortcut_fallback: "儲存備用快速鍵",
  ok: "確定",
  cancel: "取消",
  add_track_title: "將曲目加入播放清單",
  selected_track: "所選曲目",
  choose_playlist_template: "為曲目選擇播放清單：{track}",
  no_editable_playlists: "沒有可編輯的播放清單",
  playlist_picker_controls_template:
    "Enter 加入/開啟 | q 取消 | {down}/{up} 或方向鍵移動 | H/L 跳轉",
  playlist_picker_search_prompt: "搜尋：",
  playlist_picker_search_edit_hint: "  Enter：套用  Esc：清除",
  playlist_picker_search_hint_template: "{key} 搜尋播放清單",
  no_matching_playlists_template: "沒有符合「{query}」的播放清單",
  announcement_info: "資訊",
  announcement_warning: "警告",
  announcement_critical: "緊急",
  announcement_more_template: "詳情：{url}",
  announcement_dismiss: "[按 ENTER 或 ESC 關閉]",
  announcement_title: " 公告 ",
  recap_ready: "你的每月聆聽回顧已產生！🎉",
  recap_listens_template: "你的 30 天回顧收錄了 {count} 次播放。",
  recap_browser: "在瀏覽器中開啟，可查看並下載分享卡片。",
  recap_controls: "[ENTER] 開啟   [ESC] 稍後   [d] 不再提示",
  recap_title: " 每月回顧 ",
  recap_year_ready: "你的 {year} 年度聆聽回顧已產生！🎉",
  recap_year_listens_template: "你的 {year} 年回顧收錄了 {count} 次播放。",
  recap_year_title: " {year} 年度回顧 ",
  exit_question: "結束 musicatui？",
  exit_yes_no: "按 Y 確認，按 N 取消",
  exit_controls: "[ENTER = 確認，ESC = 取消]",
  exit_title: " 確認結束 ",
  generating: "產生中…",
  plugin_close_hint: "（Esc 關閉）",
  fallback_session_only: "僅在本次工作階段中使用 Alt+,",
  ..EN
};

#[cfg(any(feature = "tui", test))]
impl PopupStrings {
  pub fn recap_listens(&self, count: usize) -> String {
    super::format_template(
      self.recap_listens_template,
      &[("count", &count.to_string())],
    )
  }

  pub fn recap_year_ready(&self, year: i32) -> String {
    super::format_template(self.recap_year_ready, &[("year", &year.to_string())])
  }

  pub fn recap_year_listens(&self, year: i32, count: usize) -> String {
    super::format_template(
      self.recap_year_listens_template,
      &[("year", &year.to_string()), ("count", &count.to_string())],
    )
  }

  pub fn recap_year_title(&self, year: i32) -> String {
    super::format_template(self.recap_year_title, &[("year", &year.to_string())])
  }

  /// The title, the ready line and the listens line of the monthly or the year recap popup.
  pub fn recap_lines(&self, year: Option<i32>, listens: usize) -> (String, String, String) {
    match year {
      Some(year) => (
        self.recap_year_title(year),
        self.recap_year_ready(year),
        self.recap_year_listens(year, listens),
      ),
      None => (
        self.recap_title.to_string(),
        self.recap_ready.to_string(),
        self.recap_listens(listens),
      ),
    }
  }
}

#[cfg(any(feature = "tui", test))]
impl PopupStrings {
  #[cfg(test)]
  pub fn resume(&self, station: &str) -> String {
    super::format_template(self.resume_template, &[("station", station)])
  }

  pub fn queue_empty(&self, key: &str) -> String {
    super::format_template(self.queue_empty_template, &[("key", key)])
  }

  pub fn queue_title(&self, key: &str) -> String {
    super::format_template(self.queue_title_template, &[("key", key)])
  }

  pub fn track(&self, name: &str) -> String {
    super::format_template(self.track_template, &[("name", name)])
  }

  pub fn playlist(&self, name: &str) -> String {
    super::format_template(self.playlist_template, &[("name", name)])
  }

  pub fn save_shortcut(&self, key: &str) -> String {
    super::format_template(self.save_shortcut_template, &[("key", key)])
  }

  pub fn choose_playlist(&self, track: &str) -> String {
    super::format_template(self.choose_playlist_template, &[("track", track)])
  }

  pub fn playlist_picker_controls(&self, down: &str, up: &str) -> String {
    super::format_template(
      self.playlist_picker_controls_template,
      &[("down", down), ("up", up)],
    )
  }

  pub fn playlist_picker_search_hint(&self, key: &str) -> String {
    super::format_template(self.playlist_picker_search_hint_template, &[("key", key)])
  }

  pub fn no_matching_playlists(&self, query: &str) -> String {
    super::format_template(self.no_matching_playlists_template, &[("query", query)])
  }

  pub fn announcement_more(&self, url: &str) -> String {
    super::format_template(self.announcement_more_template, &[("url", url)])
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn popup_templates_keep_english() {
    assert_eq!(
      EN.queue_empty("a"),
      "Queue is empty — press a on a track to add it"
    );
    assert_eq!(
      EN.recap_listens(42),
      "42 listens made it into your 30-day recap."
    );
  }
}
