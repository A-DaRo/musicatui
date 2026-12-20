//! Localized application messages.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct AppStatusStrings {
  pub audio_device_paused: &'static str,
  pub audio_device_moved: &'static str,
  pub audio_device_waiting: &'static str,

  pub track_cannot_add: &'static str,
  pub youtube_no_playlists: &'static str,
  pub no_editable_playlists: &'static str,
  pub no_current_track: &'static str,
  pub youtube_no_open_playlist: &'static str,
  pub youtube_playlist: &'static str,
  pub track_cannot_edit: &'static str,
  pub remove_requires_playlist: &'static str,
  pub settings_shortcut_fallback: &'static str,
  pub friend_code_loading: &'static str,
  pub clipboard_unavailable: &'static str,
  pub clipboard_copy_failed: &'static str,
  pub queue_no_uri: &'static str,
  pub radio_cannot_queue: &'static str,
  pub shuffle_on: &'static str,
  pub shuffle_off: &'static str,
  pub repeat_off: &'static str,
  pub repeat_all: &'static str,
  pub repeat_one: &'static str,
  pub shuffle_unsupported: &'static str,
  pub repeat_unsupported: &'static str,
  pub recap_disabled: &'static str,
  pub nothing_playing: &'static str,
  pub music_cannot_queue: &'static str,
  pub friend_code_copied: &'static str,
  pub link_copied: &'static str,
  pub state_save_failed: &'static str,
  pub shortcut_save_failed: &'static str,
  pub shortcut_saved: &'static str,
  pub clipboard_set_failed: &'static str,
  pub queued: &'static str,
  pub recap_browser_failed: &'static str,
  pub entry_not_playable: &'static str,
  pub source_selected: &'static str,
  pub announcement_save_failed: &'static str,
  pub link_open_failed: &'static str,
  pub capture_unavailable: &'static str,
  pub copy_needs_track: &'static str,
  pub shortcut_session_only: &'static str,
  pub search_source_unavailable: &'static str,
  pub paused: &'static str,
  pub paused_details: &'static str,
  pub pane_nothing_to_detach: &'static str,
  pub pane_hidden: &'static str,
  pub pane_no_room: &'static str,
}

pub const EN: AppStatusStrings = AppStatusStrings {
  audio_device_paused: "Audio device changed - playback paused here.",
  audio_device_moved: "Audio device changed - playback moved to it.",
  audio_device_waiting: "Audio output device lost - waiting for a new one.",

  track_cannot_add: "Track cannot be added to playlist",
  youtube_no_playlists: "No YouTube playlists yet — create one from the sidebar",
  no_editable_playlists: "No editable playlists available",
  no_current_track: "No track currently playing",
  youtube_no_open_playlist: "No YouTube playlist is open",
  youtube_playlist: "YouTube playlist",
  track_cannot_edit: "Track cannot be edited in playlist",
  remove_requires_playlist: "Remove only works in selected playlist views",
  settings_shortcut_fallback: "Ctrl+, not detected in this terminal; using Alt+, for this session",
  friend_code_loading: "Friend code not loaded yet",
  clipboard_unavailable: "Clipboard not available",
  clipboard_copy_failed: "Failed to copy to clipboard",
  queue_no_uri: "Cannot queue: track has no URI",
  radio_cannot_queue: "Radio stations can't be queued",
  shuffle_on: "Shuffle: On",
  shuffle_off: "Shuffle: Off",
  repeat_off: "Repeat: Off",
  repeat_all: "Repeat: All",
  repeat_one: "Repeat: One",
  shuffle_unsupported: "Shuffle does not apply to this source",
  repeat_unsupported: "Repeat does not apply to this source",
  recap_disabled: "Monthly recap prompt disabled (re-enable in Settings)",
  nothing_playing: "Nothing is playing",
  music_cannot_queue: "Apple Music tracks can't be queued",
  friend_code_copied: "Copied friend code: {code}",
  link_copied: "Copied link: {url}",
  state_save_failed: "Failed to save state: {error}",
  shortcut_save_failed: "Failed to save keybinding fallback: {error}",
  shortcut_saved: "Saved open settings shortcut as {key}",
  clipboard_set_failed: "Failed to set clipboard content: {error}",
  queued: "Queued: {name}",
  recap_browser_failed: "Recap saved at {path} (couldn't open browser)",
  entry_not_playable: "This entry can't be played directly",
  source_selected: "Source: {source}",
  announcement_save_failed: "Failed to persist dismissed announcement: {error}",
  link_open_failed: "Couldn't open {url} in the browser",
  capture_unavailable: "Visualizer can't capture system audio - see the log for details.",
  copy_needs_track: "Copy URL needs a track playing",
  shortcut_session_only: "Using Alt+, for this session only",
  search_source_unavailable: "Search isn't available for {source}",
  paused: "Paused",
  paused_details: "Paused: {details}",
  pane_nothing_to_detach:
    "Open lyrics, the visualizer, cover art, the queue or the mini player, then press {key} to detach it",
  pane_hidden: "The terminal is too small to show the panes. Press {key} to close one",
  pane_no_room: "There is no room for another pane in this terminal",
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANS: AppStatusStrings = AppStatusStrings {
  audio_device_paused: "音频设备已更换，播放已暂停。",
  audio_device_moved: "音频设备已更换，播放已切换至新设备。",
  audio_device_waiting: "音频输出设备已断开，正在等待新设备。",

  track_cannot_add: "无法将这首歌曲加入播放列表",
  youtube_no_playlists: "尚无 YouTube 播放列表，请从侧栏创建",
  no_editable_playlists: "没有可编辑的播放列表",
  no_current_track: "当前没有正在播放的歌曲",
  youtube_no_open_playlist: "尚未打开 YouTube 播放列表",
  youtube_playlist: "YouTube 播放列表",
  track_cannot_edit: "无法在播放列表中编辑这首歌曲",
  remove_requires_playlist: "只能在已选播放列表中移除歌曲",
  settings_shortcut_fallback: "此终端无法识别 Ctrl+,；本次使用 Alt+,",
  friend_code_loading: "好友代码尚未加载",
  clipboard_unavailable: "剪贴板不可用",
  clipboard_copy_failed: "复制到剪贴板失败",
  queue_no_uri: "无法加入队列：歌曲没有 URI",
  radio_cannot_queue: "电台无法加入队列",
  shuffle_on: "随机播放：开",
  shuffle_off: "随机播放：关",
  repeat_off: "循环播放：关",
  repeat_all: "循环播放：全部",
  repeat_one: "循环播放：单曲",
  shuffle_unsupported: "此音源不支持随机播放",
  repeat_unsupported: "此音源不支持循环播放",
  recap_disabled: "已关闭月度回顾提示（可在设置中重新开启）",
  nothing_playing: "当前没有播放内容",
  music_cannot_queue: "Apple Music 歌曲无法加入队列",
  friend_code_copied: "已复制好友代码：{code}",
  link_copied: "已复制链接：{url}",
  state_save_failed: "保存状态失败：{error}",
  shortcut_save_failed: "保存备用快捷键失败：{error}",
  shortcut_saved: "已将打开设置的快捷键保存为 {key}",
  clipboard_set_failed: "设置剪贴板内容失败：{error}",
  queued: "已加入队列：{name}",
  recap_browser_failed: "回顾已保存至 {path}（无法打开浏览器）",
  entry_not_playable: "此条目无法直接播放",
  source_selected: "音源：{source}",
  announcement_save_failed: "保存已关闭公告的状态失败：{error}",
  link_open_failed: "无法在浏览器中打开 {url}",
  capture_unavailable: "可视化器无法采集系统音频，详情请查看日志。",
  copy_needs_track: "复制 URL 需要正在播放歌曲",
  shortcut_session_only: "仅本次使用 Alt+,",
  search_source_unavailable: "{source} 不支持搜索",
  paused: "已暂停",
  paused_details: "已暂停：{details}",
  pane_nothing_to_detach: "先打开歌词、可视化、封面、队列或迷你播放器，再按 {key} 将其分离",
  pane_hidden: "终端太小，无法显示窗格。按 {key} 关闭一个",
  pane_no_room: "此终端没有空间再放一个窗格",
  ..EN
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANT: AppStatusStrings = AppStatusStrings {
  audio_device_paused: "音訊裝置已變更，播放已暫停。",
  audio_device_moved: "音訊裝置已變更，播放已切換至新裝置。",
  audio_device_waiting: "音訊輸出裝置已中斷連線，正在等待新裝置。",

  track_cannot_add: "無法將這首歌曲加入播放清單",
  youtube_no_playlists: "尚無 YouTube 播放清單，請從側邊欄建立",
  no_editable_playlists: "沒有可編輯的播放清單",
  no_current_track: "目前沒有正在播放的歌曲",
  youtube_no_open_playlist: "尚未開啟 YouTube 播放清單",
  youtube_playlist: "YouTube 播放清單",
  track_cannot_edit: "無法在播放清單中編輯這首歌曲",
  remove_requires_playlist: "只能在已選播放清單中移除歌曲",
  settings_shortcut_fallback: "此終端機無法辨識 Ctrl+,；本次使用 Alt+,",
  friend_code_loading: "好友代碼尚未載入",
  clipboard_unavailable: "剪貼簿無法使用",
  clipboard_copy_failed: "複製到剪貼簿失敗",
  queue_no_uri: "無法加入佇列：歌曲沒有 URI",
  radio_cannot_queue: "電台無法加入佇列",
  shuffle_on: "隨機播放：開",
  shuffle_off: "隨機播放：關",
  repeat_off: "循環播放：關",
  repeat_all: "循環播放：全部",
  repeat_one: "循環播放：單曲",
  shuffle_unsupported: "此來源不支援隨機播放",
  repeat_unsupported: "此來源不支援循環播放",
  recap_disabled: "已關閉每月回顧提示（可在設定中重新開啟）",
  nothing_playing: "目前沒有播放內容",
  music_cannot_queue: "Apple Music 歌曲無法加入佇列",
  friend_code_copied: "已複製好友代碼：{code}",
  link_copied: "已複製連結：{url}",
  state_save_failed: "儲存狀態失敗：{error}",
  shortcut_save_failed: "儲存備用快速鍵失敗：{error}",
  shortcut_saved: "已將開啟設定的快速鍵儲存為 {key}",
  clipboard_set_failed: "設定剪貼簿內容失敗：{error}",
  queued: "已加入佇列：{name}",
  recap_browser_failed: "回顧已儲存至 {path}（無法開啟瀏覽器）",
  entry_not_playable: "此項目無法直接播放",
  source_selected: "來源：{source}",
  announcement_save_failed: "儲存已關閉公告的狀態失敗：{error}",
  link_open_failed: "無法在瀏覽器中開啟 {url}",
  capture_unavailable: "視覺化工具無法擷取系統音訊，詳情請查看日誌。",
  copy_needs_track: "複製 URL 需要正在播放歌曲",
  shortcut_session_only: "僅本次使用 Alt+,",
  search_source_unavailable: "{source} 不支援搜尋",
  paused: "已暫停",
  paused_details: "已暫停：{details}",
  pane_nothing_to_detach: "先開啟歌詞、視覺化、封面、佇列或迷你播放器，再按 {key} 將其分離",
  pane_hidden: "終端機太小，無法顯示窗格。按 {key} 關閉一個",
  pane_no_room: "此終端機沒有空間再放一個窗格",
  ..EN
};

// Each helper's callers sit behind an optional source or frontend, so only the
// build with all of them (CI's all-sources leg) checks that none is dead.
#[allow(dead_code)]
impl AppStatusStrings {
  pub fn friend_code_copied(&self, code: &str) -> String {
    crate::core::i18n::format_template(self.friend_code_copied, &[("code", code)])
  }

  pub fn link_copied(&self, url: &str) -> String {
    crate::core::i18n::format_template(self.link_copied, &[("url", url)])
  }
  pub fn state_save_failed(&self, error: &str) -> String {
    crate::core::i18n::format_template(self.state_save_failed, &[("error", error)])
  }
  pub fn shortcut_save_failed(&self, error: &str) -> String {
    crate::core::i18n::format_template(self.shortcut_save_failed, &[("error", error)])
  }
  pub fn shortcut_saved(&self, key: &str) -> String {
    crate::core::i18n::format_template(self.shortcut_saved, &[("key", key)])
  }
  pub fn clipboard_set_failed(&self, error: &str) -> String {
    crate::core::i18n::format_template(self.clipboard_set_failed, &[("error", error)])
  }
  pub fn queued(&self, name: &str) -> String {
    crate::core::i18n::format_template(self.queued, &[("name", name)])
  }
  pub fn recap_browser_failed(&self, path: &str) -> String {
    crate::core::i18n::format_template(self.recap_browser_failed, &[("path", path)])
  }
  pub fn source_selected(&self, source: &str) -> String {
    crate::core::i18n::format_template(self.source_selected, &[("source", source)])
  }
  pub fn announcement_save_failed(&self, error: &str) -> String {
    crate::core::i18n::format_template(self.announcement_save_failed, &[("error", error)])
  }
  pub fn link_open_failed(&self, url: &str) -> String {
    crate::core::i18n::format_template(self.link_open_failed, &[("url", url)])
  }
  pub fn search_source_unavailable(&self, source: &str) -> String {
    crate::core::i18n::format_template(self.search_source_unavailable, &[("source", source)])
  }
  pub fn paused_details(&self, details: &str) -> String {
    crate::core::i18n::format_template(self.paused_details, &[("details", details)])
  }
  pub fn pane_nothing_to_detach(&self, key: &str) -> String {
    crate::core::i18n::format_template(self.pane_nothing_to_detach, &[("key", key)])
  }
  pub fn pane_hidden(&self, key: &str) -> String {
    crate::core::i18n::format_template(self.pane_hidden, &[("key", key)])
  }
}
