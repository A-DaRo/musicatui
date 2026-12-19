//! Startup and routing messages, shared by both frontends.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct RuntimeStatusStrings {
  pub local_file_missing: &'static str,
  pub mcp_listening: &'static str,
  pub mcp_start_failed: &'static str,
  pub native_start_failed: &'static str,
  pub native_start_failed_unbound: &'static str,
  pub premium_required: &'static str,
  pub native_offline: &'static str,
  pub native_timed_out: &'static str,
  pub saved_device_unavailable: &'static str,
  pub apple_music_needs_macos: &'static str,
  pub feature_missing: &'static str,
  pub spotify_login_failed: &'static str,
  pub forgetting_spotify_login: &'static str,
}

pub const EN: RuntimeStatusStrings = RuntimeStatusStrings {
  local_file_missing: "Cannot find local file: {path}",
  mcp_listening: "MCP server listening on 127.0.0.1:{port}",
  mcp_start_failed: "MCP server failed to start: {error}",
  native_start_failed: "Native streaming didn't start; using Spotify Connect for now. Press {key} to reconnect native playback.",
  native_start_failed_unbound: "Native streaming didn't start; using Spotify Connect for now. Bind a reconnect key in Settings (keybindings.reconnect_native_streaming) to reconnect native playback.",
  premium_required: "Spotify Premium is required for playback",
  native_offline: "Could not connect to Spotify: native streaming disabled",
  native_timed_out: "Connecting to Spotify timed out (slow network or DNS?): native streaming disabled",
  saved_device_unavailable: "Saved device unavailable; using {device}",
  apple_music_needs_macos: "Apple Music playback needs macOS",
  feature_missing: "This spotatui was built without the `{feature}` feature, so nothing can play that.",
  spotify_login_failed: "Spotify login failed: {error}. Press `d` and pick Spotify to try again.",
  forgetting_spotify_login: "\nForgetting the saved Spotify login...",
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANS: RuntimeStatusStrings = RuntimeStatusStrings {
  local_file_missing: "找不到本地文件：{path}",
  mcp_listening: "MCP 服务器正在监听 127.0.0.1:{port}",
  mcp_start_failed: "MCP 服务器启动失败：{error}",
  native_start_failed: "内置播放器未能启动，暂时使用 Spotify Connect。按 {key} 重新连接内置播放。",
  native_start_failed_unbound: "内置播放器未能启动，暂时使用 Spotify Connect。在设置中绑定重连快捷键（keybindings.reconnect_native_streaming）以重新连接内置播放。",
  premium_required: "播放需要 Spotify Premium",
  native_offline: "无法连接 Spotify：已停用内置播放",
  native_timed_out: "连接 Spotify 超时（网络或 DNS 较慢？）：已停用内置播放",
  saved_device_unavailable: "保存的设备不可用，正在使用 {device}",
  apple_music_needs_macos: "Apple Music 播放需要 macOS",
  feature_missing: "此 spotatui 未编译 `{feature}` 功能，无法播放此内容。",
  spotify_login_failed: "Spotify 登录失败：{error}。按 `d` 并选择 Spotify 重试。",
  forgetting_spotify_login: "\n正在清除保存的 Spotify 登录信息…",
  ..EN
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANT: RuntimeStatusStrings = RuntimeStatusStrings {
  local_file_missing: "找不到本機檔案：{path}",
  mcp_listening: "MCP 伺服器正在監聽 127.0.0.1:{port}",
  mcp_start_failed: "MCP 伺服器啟動失敗：{error}",
  native_start_failed: "內建串流未能啟動，暫時使用 Spotify Connect。按 {key} 重新連線內建串流。",
  native_start_failed_unbound: "內建串流未能啟動，暫時使用 Spotify Connect。在設定中綁定重新連線快捷鍵（keybindings.reconnect_native_streaming）以重新連線內建串流。",
  premium_required: "播放需要 Spotify Premium",
  native_offline: "無法連線至 Spotify：已停用內建串流",
  native_timed_out: "連線至 Spotify 逾時（網路或 DNS 較慢？）：已停用內建串流",
  saved_device_unavailable: "儲存的裝置無法使用，正在使用 {device}",
  apple_music_needs_macos: "Apple Music 播放需要 macOS",
  feature_missing: "此 spotatui 未編譯 `{feature}` 功能，無法播放此內容。",
  spotify_login_failed: "Spotify 登入失敗：{error}。按 `d` 並選擇 Spotify 重試。",
  forgetting_spotify_login: "\n正在清除儲存的 Spotify 登入資訊…",
  ..EN
};

// The full table is shipped on every feature leg; some producers are optional.
// Each helper's callers sit behind an optional source or frontend, so only the
// build with all of them (CI's all-sources leg) checks that none is dead.
#[cfg_attr(
  not(all(
    feature = "tui",
    feature = "streaming",
    feature = "discord-rpc",
    feature = "scripting",
    feature = "mcp-server",
    feature = "ai-dj",
    feature = "local-files",
    feature = "subsonic",
    feature = "internet-radio",
    feature = "youtube",
    feature = "qobuz"
  )),
  allow(dead_code)
)]
impl RuntimeStatusStrings {
  pub fn local_file_missing(&self, path: &str) -> String {
    super::format_template(self.local_file_missing, &[("path", path)])
  }
  pub fn mcp_listening(&self, port: u16) -> String {
    super::format_template(self.mcp_listening, &[("port", &port.to_string())])
  }
  pub fn mcp_start_failed(&self, error: &str) -> String {
    super::format_template(self.mcp_start_failed, &[("error", error)])
  }
  pub fn saved_device_unavailable(&self, device: &str) -> String {
    super::format_template(self.saved_device_unavailable, &[("device", device)])
  }
  pub fn feature_missing(&self, feature: &str) -> String {
    super::format_template(self.feature_missing, &[("feature", feature)])
  }
  pub fn spotify_login_failed(&self, error: &str) -> String {
    super::format_template(self.spotify_login_failed, &[("error", error)])
  }
  pub fn native_start_failed(&self, key: &str) -> String {
    super::format_template(self.native_start_failed, &[("key", key)])
  }
}
