//! User-visible infrastructure status messages. Raw diagnostics remain untranslated.

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct InfraStatusStrings {
  pub history_track_hit: &'static str,
  pub history_play: &'static str,
  pub audio_init_failed: &'static str,
  pub youtube_audio_unavailable: &'static str,
  pub youtube_playlist_missing: &'static str,
  pub youtube_metadata_missing: &'static str,
  pub youtube_no_tracks: &'static str,
  pub youtube_no_live: &'static str,
  pub youtube_uri_invalid: &'static str,
  pub youtube_replay_failed: &'static str,
  pub youtube_search_failed: &'static str,
  pub youtube_playlists_failed: &'static str,
  pub youtube_delete_failed: &'static str,
  pub youtube_add_failed: &'static str,
  pub youtube_remove_failed: &'static str,
  pub youtube_download_failed: &'static str,
  pub youtube_config_ignored: &'static str,
  pub youtube_invalid_ytdlp_args: &'static str,
  pub youtube_no_audio_file: &'static str,
  pub bandcamp_not_streamable: &'static str,
  pub site_search_failed: &'static str,
  pub youtube_task_failed: &'static str,
  pub youtube_deleted: &'static str,
  pub youtube_removed: &'static str,
  pub fetching: &'static str,
  pub youtube_added: &'static str,
  pub youtube_already_added: &'static str,
  pub youtube_decode_failed: &'static str,
  pub queue_repeat_unsupported: &'static str,
  pub queue_no_uri: &'static str,
  pub queue_finished: &'static str,
  pub audio_disconnected: &'static str,
  pub source_playback_unavailable: &'static str,
  pub queue_play_failed: &'static str,
  pub queue_playing: &'static str,
  pub queue_audio_unavailable: &'static str,
  pub recap_created: &'static str,
  pub history_failed: &'static str,
  pub recap_failed: &'static str,
  pub friend_added: &'static str,
  pub friend_unfollowed: &'static str,
  pub friend_added_code: &'static str,
  pub friend_add_failed: &'static str,
  pub friend_unfollow_failed: &'static str,
  pub dj_queued: &'static str,
  pub dj_not_found: &'static str,
  pub dj_duplicate: &'static str,
  pub dj_status: &'static str,
  pub history_plays: &'static str,
  pub history_track_hits: &'static str,
  pub history_minutes: &'static str,
  pub history_hours_minutes: &'static str,
  pub history_week: &'static str,
  pub history_month: &'static str,
  pub history_all: &'static str,
  pub history_this_month: &'static str,
  pub history_this_year: &'static str,
  pub mcp_status: &'static str,
  pub monthly_recap_ready: &'static str,
  pub year_recap_ready: &'static str,
  pub local_root_folder: &'static str,
  pub local_unknown_track: &'static str,
}

// Each helper's callers sit behind an optional source or frontend, so only the
// build with all of them (CI's all-sources leg) checks that none is dead.
#[allow(dead_code)]
impl InfraStatusStrings {
  pub fn audio_init_failed(&self, error: &str) -> String {
    super::format_template(self.audio_init_failed, &[("error", error)])
  }
  pub fn youtube_audio_unavailable(&self, error: &str) -> String {
    super::format_template(self.youtube_audio_unavailable, &[("error", error)])
  }
  pub fn youtube_search_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_search_failed, &[("error", error)])
  }
  pub fn youtube_playlists_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_playlists_failed, &[("error", error)])
  }
  pub fn youtube_delete_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_delete_failed, &[("error", error)])
  }
  pub fn youtube_add_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_add_failed, &[("error", error)])
  }
  pub fn youtube_remove_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_remove_failed, &[("error", error)])
  }
  pub fn youtube_download_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_download_failed, &[("error", error)])
  }
  pub fn youtube_config_ignored(&self, error: &str) -> String {
    super::format_template(self.youtube_config_ignored, &[("error", error)])
  }
  pub fn youtube_task_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_task_failed, &[("error", error)])
  }
  pub fn youtube_deleted(&self, name: &str) -> String {
    super::format_template(self.youtube_deleted, &[("name", name)])
  }
  pub fn youtube_removed(&self, name: &str) -> String {
    super::format_template(self.youtube_removed, &[("name", name)])
  }
  pub fn fetching(&self, name: &str) -> String {
    super::format_template(self.fetching, &[("name", name)])
  }
  pub fn youtube_added(&self, name: &str, playlist: &str) -> String {
    super::format_template(
      self.youtube_added,
      &[("name", name), ("playlist", playlist)],
    )
  }
  pub fn youtube_already_added(&self, name: &str, playlist: &str) -> String {
    super::format_template(
      self.youtube_already_added,
      &[("name", name), ("playlist", playlist)],
    )
  }
  pub fn youtube_decode_failed(&self, error: &str) -> String {
    super::format_template(self.youtube_decode_failed, &[("error", error)])
  }
  pub fn site_search_failed(&self, source: &str, error: &str) -> String {
    super::format_template(
      self.site_search_failed,
      &[("source", source), ("error", error)],
    )
  }
  pub fn source_playback_unavailable(&self, source: &str) -> String {
    super::format_template(self.source_playback_unavailable, &[("source", source)])
  }
  pub fn queue_play_failed(&self, name: &str, error: &str) -> String {
    super::format_template(self.queue_play_failed, &[("name", name), ("error", error)])
  }
  pub fn queue_playing(&self, name: &str) -> String {
    super::format_template(self.queue_playing, &[("name", name)])
  }
  pub fn queue_audio_unavailable(&self, error: &str) -> String {
    super::format_template(self.queue_audio_unavailable, &[("error", error)])
  }
  pub fn recap_created(&self, path: &str, count: usize) -> String {
    super::format_template(
      self.recap_created,
      &[("path", path), ("count", &count.to_string())],
    )
  }
  pub fn history_failed(&self, error: &str) -> String {
    super::format_template(self.history_failed, &[("error", error)])
  }
  pub fn recap_failed(&self, error: &str) -> String {
    super::format_template(self.recap_failed, &[("error", error)])
  }
  pub fn friend_added_code(&self, code: &str) -> String {
    super::format_template(self.friend_added_code, &[("code", code)])
  }
  pub fn friend_add_failed(&self, error: &str) -> String {
    super::format_template(self.friend_add_failed, &[("error", error)])
  }
  pub fn friend_unfollow_failed(&self, error: &str) -> String {
    super::format_template(self.friend_unfollow_failed, &[("error", error)])
  }
  pub fn dj_queued(&self, count: usize) -> String {
    super::format_template(self.dj_queued, &[("count", &count.to_string())])
  }
  pub fn dj_not_found(&self, count: usize) -> String {
    super::format_template(self.dj_not_found, &[("count", &count.to_string())])
  }
  pub fn dj_duplicate(&self, count: usize) -> String {
    super::format_template(self.dj_duplicate, &[("count", &count.to_string())])
  }
  pub fn dj_status(&self, summary: &str) -> String {
    super::format_template(self.dj_status, &[("summary", summary)])
  }
  pub fn history_plays(&self, count: u64, duration: &str) -> String {
    super::format_template(
      if count == 1 {
        self.history_play
      } else {
        self.history_plays
      },
      &[("count", &count.to_string()), ("duration", duration)],
    )
  }
  pub fn history_track_hits(&self, count: u64, duration: &str) -> String {
    super::format_template(
      if count == 1 {
        self.history_track_hit
      } else {
        self.history_track_hits
      },
      &[("count", &count.to_string()), ("duration", duration)],
    )
  }
  pub fn history_minutes(&self, minutes: u64) -> String {
    super::format_template(self.history_minutes, &[("minutes", &minutes.to_string())])
  }
  pub fn history_hours_minutes(&self, hours: u64, minutes: u64) -> String {
    super::format_template(
      self.history_hours_minutes,
      &[
        ("hours", &hours.to_string()),
        ("minutes", &minutes.to_string()),
      ],
    )
  }
  pub fn mcp_status(&self, message: &str) -> String {
    super::format_template(self.mcp_status, &[("message", message)])
  }
  pub fn monthly_recap_ready(&self, path: &str, count: usize) -> String {
    super::format_template(
      self.monthly_recap_ready,
      &[("path", path), ("count", &count.to_string())],
    )
  }
  pub fn year_recap_ready(&self, year: i32, path: &str, count: usize) -> String {
    super::format_template(
      self.year_recap_ready,
      &[
        ("year", &year.to_string()),
        ("path", path),
        ("count", &count.to_string()),
      ],
    )
  }
}

pub const EN: InfraStatusStrings = InfraStatusStrings {
  history_track_hit: "{count} track hit · {duration}",
  history_play: "{count} play · {duration}",
  audio_init_failed: "Audio output init failed: {error}",
  youtube_audio_unavailable: "No audio output for YouTube playback: {error}",
  youtube_playlist_missing: "That YouTube playlist no longer exists",
  youtube_metadata_missing: "Cannot resolve that video's metadata",
  youtube_no_tracks: "No YouTube videos to play",
  youtube_no_live: "Live streams aren't supported on the YouTube source yet",
  youtube_uri_invalid: "Invalid YouTube URI",
  youtube_replay_failed: "Cannot replay YouTube track",
  youtube_search_failed: "YouTube search failed: {error}",
  youtube_playlists_failed: "Cannot load YouTube playlists: {error}",
  youtube_delete_failed: "Cannot delete YouTube playlist: {error}",
  youtube_add_failed: "Cannot add video to playlist: {error}",
  youtube_remove_failed: "Cannot remove video from playlist: {error}",
  youtube_download_failed: "Cannot download YouTube audio: {error}",
  youtube_config_ignored: "yt-dlp config files are ignored. Pass required options in MUSICATUI_YTDLP_ARGS. {error}",
  youtube_invalid_ytdlp_args: "Set MUSICATUI_YTDLP_ARGS to a JSON array of yt-dlp option names and values.",
  youtube_no_audio_file: "yt-dlp exited successfully, but the audio file is missing or empty. Check MUSICATUI_YTDLP_ARGS and any wrapper options.",
  bandcamp_not_streamable: "This Bandcamp track has no streamable audio, so musicatui can try another source.",
  site_search_failed: "{source} search failed: {error}",
  youtube_task_failed: "YouTube playback task failed: {error}",
  youtube_deleted: "Deleted YouTube playlist \"{name}\"",
  youtube_removed: "Removed \"{name}\" from playlist",
  fetching: "Fetching {name}…",
  youtube_added: "Added \"{name}\" to {playlist}",
  youtube_already_added: "\"{name}\" is already in {playlist}",
  youtube_decode_failed: "Cannot play YouTube audio: {error} (installing ffmpeg fixes most container issues)",
  queue_repeat_unsupported: "Repeat does not apply to this source",
  queue_no_uri: "Skipped a queued track with no URI",
  queue_finished: "Queue finished",
  audio_disconnected: "Audio output device disconnected.",
  source_playback_unavailable: "{source} playback isn't available in this build",
  queue_play_failed: "Cannot play {name}: {error}",
  queue_playing: "♪ {name} (queue)",
  queue_audio_unavailable: "No audio output for queue playback: {error}",
  recap_created: "Listening recap generated at {path} ({count} listens)",
  history_failed: "Failed to load listening history: {error}",
  recap_failed: "Failed to generate recap: {error}",
  friend_added: "Added friend",
  friend_unfollowed: "Unfollowed",
  friend_added_code: "Added friend (code: {code})",
  friend_add_failed: "Could not add friend: {error}",
  friend_unfollow_failed: "Failed to unfollow: {error}",
  dj_queued: "queued {count}",
  dj_not_found: "{count} not found",
  dj_duplicate: "{count} already queued",
  dj_status: "DJ: {summary}",
  history_plays: "{count} plays · {duration}",
  history_track_hits: "{count} track hits · {duration}",
  history_minutes: "{minutes}m",
  history_hours_minutes: "{hours}h {minutes}m",
  history_week: "Last 7 Days",
  history_month: "Last 30 Days",
  history_all: "All Time",
  history_this_month: "This Month",
  history_this_year: "This Year",
  mcp_status: "MCP: {message}",
  monthly_recap_ready: "Monthly listening recap ready at {path} ({count} listens)",
  year_recap_ready: "Your {year} listening recap is ready at {path} ({count} listens)",
  local_root_folder: "(root)",
  local_unknown_track: "Unknown Track",
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANS: InfraStatusStrings = InfraStatusStrings {
  history_track_hit: "曲目播放 {count} 次 · {duration}",
  history_play: "{count} 次播放 · {duration}",
  audio_init_failed: "音频输出初始化失败：{error}",
  youtube_audio_unavailable: "YouTube 播放无音频输出：{error}",
  youtube_playlist_missing: "该 YouTube 播放列表已不存在",
  youtube_metadata_missing: "无法获取该视频的元数据",
  youtube_no_tracks: "没有可播放的 YouTube 视频",
  youtube_no_live: "YouTube 音源暂不支持直播",
  youtube_uri_invalid: "YouTube URI 无效",
  youtube_replay_failed: "无法重新播放 YouTube 曲目",
  youtube_search_failed: "YouTube 搜索失败：{error}",
  youtube_playlists_failed: "无法加载 YouTube 播放列表：{error}",
  youtube_delete_failed: "无法删除 YouTube 播放列表：{error}",
  youtube_add_failed: "无法将视频添加到播放列表：{error}",
  youtube_remove_failed: "无法从播放列表移除视频：{error}",
  youtube_download_failed: "无法下载 YouTube 音频：{error}",
  youtube_config_ignored:
    "已忽略 yt-dlp 配置文件。请通过 MUSICATUI_YTDLP_ARGS 传递所需选项。{error}",
  youtube_invalid_ytdlp_args:
    "请将 MUSICATUI_YTDLP_ARGS 设为 JSON 字符串数组，填入 yt-dlp 的选项名和值。",
  youtube_no_audio_file:
    "yt-dlp 已成功退出，但音频文件缺失或为空。请检查 MUSICATUI_YTDLP_ARGS 和包装脚本的选项。",
  youtube_task_failed: "YouTube 播放任务失败：{error}",
  youtube_deleted: "已删除 YouTube 播放列表“{name}”",
  youtube_removed: "已从播放列表移除“{name}”",
  fetching: "正在获取 {name}…",
  youtube_added: "已将“{name}”添加到 {playlist}",
  youtube_already_added: "“{name}”已在 {playlist} 中",
  youtube_decode_failed: "无法播放 YouTube 音频：{error}（安装 ffmpeg 可解决大多数容器格式问题）",
  queue_repeat_unsupported: "此音源不支持循环播放",
  queue_no_uri: "已跳过队列中缺少 URI 的曲目",
  queue_finished: "队列播放完毕",
  audio_disconnected: "音频输出设备已断开。",
  source_playback_unavailable: "此版本不支持 {source} 播放",
  queue_play_failed: "无法播放 {name}：{error}",
  queue_playing: "♪ {name}（队列）",
  queue_audio_unavailable: "队列播放无音频输出：{error}",
  recap_created: "收听回顾已生成于 {path}（{count} 次收听）",
  history_failed: "无法加载收听历史：{error}",
  recap_failed: "生成收听回顾失败：{error}",
  friend_added: "已添加好友",
  friend_unfollowed: "已取消关注",
  friend_added_code: "已添加好友（代码：{code}）",
  friend_add_failed: "无法添加好友：{error}",
  friend_unfollow_failed: "取消关注失败：{error}",
  dj_queued: "已加入队列 {count} 首",
  dj_not_found: "未找到 {count} 首",
  dj_duplicate: "已在队列中 {count} 首",
  dj_status: "DJ：{summary}",
  history_plays: "{count} 次播放 · {duration}",
  history_track_hits: "曲目播放 {count} 次 · {duration}",
  history_minutes: "{minutes} 分钟",
  history_hours_minutes: "{hours} 小时 {minutes} 分钟",
  history_week: "最近 7 天",
  history_month: "最近 30 天",
  history_all: "全部时间",
  history_this_month: "本月",
  history_this_year: "今年",
  mcp_status: "MCP：{message}",
  monthly_recap_ready: "月度收听回顾已生成于 {path}（{count} 次收听）",
  year_recap_ready: "{year} 年度收听回顾已生成于 {path}（{count} 次收听）",
  local_root_folder: "（根目录）",
  local_unknown_track: "未知曲目",
  ..EN
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANT: InfraStatusStrings = InfraStatusStrings {
  history_track_hit: "曲目播放 {count} 次 · {duration}",
  history_play: "{count} 次播放 · {duration}",
  audio_init_failed: "音訊輸出初始化失敗：{error}",
  youtube_audio_unavailable: "YouTube 播放無音訊輸出：{error}",
  youtube_playlist_missing: "該 YouTube 播放清單已不存在",
  youtube_metadata_missing: "無法取得該影片的中繼資料",
  youtube_no_tracks: "沒有可播放的 YouTube 影片",
  youtube_no_live: "YouTube 來源暫不支援直播",
  youtube_uri_invalid: "YouTube URI 無效",
  youtube_replay_failed: "無法重新播放 YouTube 曲目",
  youtube_search_failed: "YouTube 搜尋失敗：{error}",
  youtube_playlists_failed: "無法載入 YouTube 播放清單：{error}",
  youtube_delete_failed: "無法刪除 YouTube 播放清單：{error}",
  youtube_add_failed: "無法將影片加入播放清單：{error}",
  youtube_remove_failed: "無法從播放清單移除影片：{error}",
  youtube_download_failed: "無法下載 YouTube 音訊：{error}",
  youtube_config_ignored: "已忽略 yt-dlp 設定檔。請透過 MUSICATUI_YTDLP_ARGS 傳遞所需選項。{error}",
  youtube_invalid_ytdlp_args:
    "請將 MUSICATUI_YTDLP_ARGS 設為 JSON 字串陣列，填入 yt-dlp 的選項名稱和值。",
  youtube_no_audio_file:
    "yt-dlp 已成功結束，但音訊檔案遺失或為空。請檢查 MUSICATUI_YTDLP_ARGS 和包裝指令稿的選項。",
  youtube_task_failed: "YouTube 播放工作失敗：{error}",
  youtube_deleted: "已刪除 YouTube 播放清單「{name}」",
  youtube_removed: "已從播放清單移除「{name}」",
  fetching: "正在取得 {name}…",
  youtube_added: "已將「{name}」加入 {playlist}",
  youtube_already_added: "「{name}」已在 {playlist} 中",
  youtube_decode_failed: "無法播放 YouTube 音訊：{error}（安裝 ffmpeg 可解決大多數容器格式問題）",
  queue_repeat_unsupported: "此來源不支援循環播放",
  queue_no_uri: "已略過佇列中缺少 URI 的曲目",
  queue_finished: "佇列播放完畢",
  audio_disconnected: "音訊輸出裝置已中斷連線。",
  source_playback_unavailable: "此版本不支援 {source} 播放",
  queue_play_failed: "無法播放 {name}：{error}",
  queue_playing: "♪ {name}（佇列）",
  queue_audio_unavailable: "佇列播放無音訊輸出：{error}",
  recap_created: "聆聽回顧已產生於 {path}（{count} 次聆聽）",
  history_failed: "無法載入聆聽紀錄：{error}",
  recap_failed: "產生聆聽回顧失敗：{error}",
  friend_added: "已新增好友",
  friend_unfollowed: "已取消追蹤",
  friend_added_code: "已新增好友（代碼：{code}）",
  friend_add_failed: "無法新增好友：{error}",
  friend_unfollow_failed: "取消追蹤失敗：{error}",
  dj_queued: "已加入佇列 {count} 首",
  dj_not_found: "找不到 {count} 首",
  dj_duplicate: "已在佇列中 {count} 首",
  dj_status: "DJ：{summary}",
  history_plays: "{count} 次播放 · {duration}",
  history_track_hits: "曲目播放 {count} 次 · {duration}",
  history_minutes: "{minutes} 分鐘",
  history_hours_minutes: "{hours} 小時 {minutes} 分鐘",
  history_week: "最近 7 天",
  history_month: "最近 30 天",
  history_all: "全部時間",
  history_this_month: "本月",
  history_this_year: "今年",
  mcp_status: "MCP：{message}",
  monthly_recap_ready: "每月聆聽回顧已產生於 {path}（{count} 次聆聽）",
  year_recap_ready: "{year} 年度聆聽回顧已產生於 {path}（{count} 次聆聽）",
  local_root_folder: "（根目錄）",
  local_unknown_track: "未知曲目",
  ..EN
};
