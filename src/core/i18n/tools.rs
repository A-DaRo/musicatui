//! Visible DJ tool summaries; protocol and model-facing tool text stays unchanged.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct ToolStrings {
  pub skipped: &'static str,
  pub vibe_set: &'static str,
  pub vibe_cleared: &'static str,
  pub vibe_unavailable: &'static str,
  pub search_failed: &'static str,
  pub no_tracks: &'static str,
  pub queued: &'static str,
  pub queue_empty: &'static str,
  pub nothing_playing: &'static str,
  pub now_playing: &'static str,
  pub playing: &'static str,
  pub paused: &'static str,
  pub sent: &'static str,
  pub missing_feature: &'static str,
  pub history_failed: &'static str,
  pub history_task_failed: &'static str,
  pub history_sparse: &'static str,
  pub history_summary: &'static str,
  pub catalogue_unavailable: &'static str,
  pub queue_streaming_unavailable: &'static str,
  pub queue_refused: &'static str,
  pub nothing_queued: &'static str,
  pub shutting_down: &'static str,
  pub dropped: &'static str,
  pub timed_out: &'static str,
  pub brief_artists: &'static str,
  pub brief_tracks: &'static str,
  pub brief_albums: &'static str,
  pub brief_recent: &'static str,
  pub brief_now: &'static str,
  pub brief_vibe: &'static str,
  pub period_week: &'static str,
  pub period_month: &'static str,
  pub period_this_month: &'static str,
  pub period_year: &'static str,
  pub period_all: &'static str,
  pub queue_not_found: &'static str,
  pub queue_duplicate: &'static str,
  pub none_found: &'static str,
  pub none_duplicate: &'static str,
  pub none_new: &'static str,
}
pub const EN: ToolStrings = ToolStrings {
  brief_artists: "Top artists",
  brief_tracks: "Top tracks",
  brief_albums: "Top albums",
  brief_recent: "Recently played (do not repeat these)",
  brief_now: "\nCurrently playing: {name}\n",
  brief_vibe: "\nThe listener asked for: {name}\n",
  period_week: "the last 7 days",
  period_month: "the last 30 days",
  period_this_month: "this month",
  period_year: "this year",
  period_all: "all time",
  queue_not_found: "\n\nNot found (skipped): {names}",
  queue_duplicate: "\nAlready queued, playing, or recently played (skipped): {names}",
  none_found: "Could not find: {names}",
  none_duplicate: "Already queued, playing, or recently played: {names}",
  none_new: "Every track was already queued or playing.",
  skipped: "Skipped to the next track",
  vibe_set: "DJ vibe set to: {vibe}. {effect}",
  vibe_cleared: "DJ vibe cleared",
  vibe_unavailable: "This build has no built-in auto-queue DJ, so nothing will act on it automatically. It is stored and returned by get_listening_history, so you can follow it yourself when you queue.",
  search_failed: "Search failed: {error}",
  no_tracks: "No tracks found for \"{query}\"",
  queued: "Queued {count} track(s):",
  queue_empty: "The queue is empty",
  nothing_playing: "Nothing is playing ({count} track(s) queued)",
  now_playing: "{state}: {label} ({count} track(s) queued)",
  playing: "playing",
  paused: "paused",
  sent: "Asked the player to start {uri}. Playback has not been confirmed; use get_now_playing to check.",
  missing_feature: "Nothing is playing that: this musicatui was built without the `{feature}` feature, so it has no source that can play {uri}. Playback was left alone.",
  history_failed: "Could not read listening history: {error}",
  history_task_failed: "Listening history task failed: {error}",
  history_sparse: "Very little listening history so far ({count} qualifying plays in {period}). Ask the user what they feel like instead of inferring it.",
  history_summary: "Listening history ({period}, {count} qualifying plays):",
  catalogue_unavailable: "This musicatui build has no YouTube support, so the catalogue is unavailable.",
  queue_streaming_unavailable: "This build cannot play these tracks: {names}",
  queue_refused: "Could not add to the playback queue: {names}",
  nothing_queued: "Nothing was queued.\n{detail}",
  shutting_down: "musicatui is shutting down; the request was not run",
  dropped: "musicatui dropped the request before answering",
  timed_out: "musicatui did not answer in time; it may be busy. Try again in a moment.",
};
// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANS: ToolStrings = ToolStrings {
  brief_artists: "最常听艺人",
  brief_tracks: "最常听歌曲",
  brief_albums: "最常听专辑",
  brief_recent: "最近播放（不要重复）",
  brief_now: "\n正在播放：{name}\n",
  brief_vibe: "\n听众想听：{name}\n",
  period_week: "最近 7 天",
  period_month: "最近 30 天",
  period_this_month: "本月",
  period_year: "今年",
  period_all: "全部时间",
  queue_not_found: "\n\n未找到（已跳过）：{names}",
  queue_duplicate: "\n已在队列中、正在播放或最近播放过（已跳过）：{names}",
  none_found: "未找到：{names}",
  none_duplicate: "已在队列中、正在播放或最近播放过：{names}",
  none_new: "所有歌曲都已在队列中或正在播放。",
  skipped: "已跳至下一首",
  vibe_set: "DJ 氛围已设为：{vibe}。{effect}",
  vibe_cleared: "已清除 DJ 氛围",
  vibe_unavailable: "此版本没有内置自动补充队列 DJ，不会自动应用此氛围。氛围已保存，可由 get_listening_history 读取后用于加入歌曲。",
  search_failed: "搜索失败：{error}",
  no_tracks: "未找到与“{query}”相关的歌曲",
  queued: "已加入 {count} 首歌曲：",
  queue_empty: "队列为空",
  nothing_playing: "没有正在播放的内容（队列中有 {count} 首歌曲）",
  now_playing: "{state}：{label}（队列中有 {count} 首歌曲）",
  playing: "正在播放",
  paused: "已暂停",
  sent: "已请求播放器开始播放 {uri}。尚未确认播放已开始；请用 get_now_playing 检查。",
  missing_feature: "无法播放：此 musicatui 未编译 `{feature}` 功能，没有可播放 {uri} 的音源。当前播放未更改。",
  history_failed: "无法读取收听历史：{error}",
  history_task_failed: "收听历史任务失败：{error}",
  history_sparse: "收听历史较少（{period}有 {count} 次有效播放）。请先询问用户想听什么。",
  history_summary: "收听历史（{period}，{count} 次有效播放）：",
  catalogue_unavailable: "此 musicatui 版本不含 YouTube 支持，无法访问曲库。",
  queue_streaming_unavailable: "此版本无法播放这些歌曲：{names}",
  queue_refused: "无法加入播放队列：{names}",
  nothing_queued: "未加入任何歌曲。\n{detail}",
  shutting_down: "musicatui 正在关闭，未执行此请求",
  dropped: "musicatui 在回应前取消了请求",
  timed_out: "musicatui 未及时回应，可能正在忙碌。请稍后重试。",
  ..EN
};
// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANT: ToolStrings = ToolStrings {
  brief_artists: "最常聽藝人",
  brief_tracks: "最常聽歌曲",
  brief_albums: "最常聽專輯",
  brief_recent: "最近播放（不要重複）",
  brief_now: "\n正在播放：{name}\n",
  brief_vibe: "\n聽眾想聽：{name}\n",
  period_week: "最近 7 天",
  period_month: "最近 30 天",
  period_this_month: "本月",
  period_year: "今年",
  period_all: "全部時間",
  queue_not_found: "\n\n未找到（已略過）：{names}",
  queue_duplicate: "\n已在佇列中、正在播放或最近播放過（已略過）：{names}",
  none_found: "未找到：{names}",
  none_duplicate: "已在佇列中、正在播放或最近播放過：{names}",
  none_new: "所有歌曲都已在佇列中或正在播放。",
  skipped: "已跳至下一首",
  vibe_set: "DJ 氛圍已設為：{vibe}。{effect}",
  vibe_cleared: "已清除 DJ 氛圍",
  vibe_unavailable: "此版本沒有內建自動補充佇列 DJ，不會自動套用此氛圍。氛圍已儲存，可由 get_listening_history 讀取後用於加入歌曲。",
  search_failed: "搜尋失敗：{error}",
  no_tracks: "未找到與「{query}」相關的歌曲",
  queued: "已加入 {count} 首歌曲：",
  queue_empty: "佇列為空",
  nothing_playing: "沒有正在播放的內容（佇列中有 {count} 首歌曲）",
  now_playing: "{state}：{label}（佇列中有 {count} 首歌曲）",
  playing: "正在播放",
  paused: "已暫停",
  sent: "已請求播放器開始播放 {uri}。尚未確認播放已開始；請用 get_now_playing 檢查。",
  missing_feature: "無法播放：此 musicatui 未編譯 `{feature}` 功能，沒有可播放 {uri} 的來源。目前播放未變更。",
  history_failed: "無法讀取聆聽紀錄：{error}",
  history_task_failed: "聆聽紀錄工作失敗：{error}",
  history_sparse: "聆聽紀錄較少（{period}有 {count} 次有效播放）。請先詢問使用者想聽什麼。",
  history_summary: "聆聽紀錄（{period}，{count} 次有效播放）：",
  catalogue_unavailable: "此 musicatui 版本不含 YouTube 支援，無法存取曲庫。",
  queue_streaming_unavailable: "此版本無法播放這些歌曲：{names}",
  queue_refused: "無法加入播放佇列：{names}",
  nothing_queued: "未加入任何歌曲。\n{detail}",
  shutting_down: "musicatui 正在關閉，未執行此請求",
  dropped: "musicatui 在回應前取消了請求",
  timed_out: "musicatui 未及時回應，可能正在忙碌。請稍後重試。",
  ..EN
};
#[cfg(any(feature = "dj-core", test))]
impl ToolStrings {
  pub fn brief_now(&self, name: &str) -> String {
    super::format_template(self.brief_now, &[("name", name)])
  }

  pub fn brief_vibe(&self, name: &str) -> String {
    super::format_template(self.brief_vibe, &[("name", name)])
  }

  pub fn queue_not_found(&self, names: &str) -> String {
    super::format_template(self.queue_not_found, &[("names", names)])
  }

  pub fn queue_duplicate(&self, names: &str) -> String {
    super::format_template(self.queue_duplicate, &[("names", names)])
  }

  pub fn none_found(&self, names: &str) -> String {
    super::format_template(self.none_found, &[("names", names)])
  }

  pub fn none_duplicate(&self, names: &str) -> String {
    super::format_template(self.none_duplicate, &[("names", names)])
  }

  pub fn vibe_set(&self, vibe: &str, effect: &str) -> String {
    super::format_template(self.vibe_set, &[("vibe", vibe), ("effect", effect)])
  }
  pub fn search_failed(&self, error: &str) -> String {
    super::format_template(self.search_failed, &[("error", error)])
  }
  pub fn queue_streaming_unavailable(&self, names: &str) -> String {
    super::format_template(self.queue_streaming_unavailable, &[("names", names)])
  }
  pub fn queue_refused(&self, names: &str) -> String {
    super::format_template(self.queue_refused, &[("names", names)])
  }
  pub fn no_tracks(&self, query: &str) -> String {
    super::format_template(self.no_tracks, &[("query", query)])
  }
  pub fn queued(&self, count: usize) -> String {
    super::format_template(self.queued, &[("count", &count.to_string())])
  }
  pub fn nothing_playing(&self, count: usize) -> String {
    super::format_template(self.nothing_playing, &[("count", &count.to_string())])
  }
  pub fn now_playing(&self, state: &str, label: &str, count: usize) -> String {
    super::format_template(
      self.now_playing,
      &[
        ("state", state),
        ("label", label),
        ("count", &count.to_string()),
      ],
    )
  }
  pub fn sent(&self, uri: &str) -> String {
    super::format_template(self.sent, &[("uri", uri)])
  }
  pub fn missing_feature(&self, feature: &str, uri: &str) -> String {
    super::format_template(self.missing_feature, &[("feature", feature), ("uri", uri)])
  }
  pub fn history_failed(&self, error: &str) -> String {
    super::format_template(self.history_failed, &[("error", error)])
  }
  pub fn history_task_failed(&self, error: &str) -> String {
    super::format_template(self.history_task_failed, &[("error", error)])
  }
  pub fn history_sparse(&self, count: usize, period: &str) -> String {
    super::format_template(
      self.history_sparse,
      &[("count", &count.to_string()), ("period", period)],
    )
  }
  pub fn history_summary(&self, period: &str, count: usize) -> String {
    super::format_template(
      self.history_summary,
      &[("period", period), ("count", &count.to_string())],
    )
  }
  pub fn nothing_queued(&self, detail: &str) -> String {
    super::format_template(self.nothing_queued, &[("detail", detail)])
  }
}
