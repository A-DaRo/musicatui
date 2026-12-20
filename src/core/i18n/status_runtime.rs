//! Startup and routing messages, shared by both frontends.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct RuntimeStatusStrings {
  pub local_file_missing: &'static str,
  pub mcp_listening: &'static str,
  pub mcp_start_failed: &'static str,
  pub feature_missing: &'static str,
}

pub const EN: RuntimeStatusStrings = RuntimeStatusStrings {
  local_file_missing: "Cannot find local file: {path}",
  mcp_listening: "MCP server listening on 127.0.0.1:{port}",
  mcp_start_failed: "MCP server failed to start: {error}",
  feature_missing:
    "This musicatui was built without the `{feature}` feature, so nothing can play that.",
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANS: RuntimeStatusStrings = RuntimeStatusStrings {
  local_file_missing: "找不到本地文件：{path}",
  mcp_listening: "MCP 服务器正在监听 127.0.0.1:{port}",
  mcp_start_failed: "MCP 服务器启动失败：{error}",
  feature_missing: "此 musicatui 未编译 `{feature}` 功能，无法播放此内容。",
  ..EN
};

// Keep ..EN so new English fields compile before their translations are added.
#[allow(clippy::needless_update)]
pub const ZH_HANT: RuntimeStatusStrings = RuntimeStatusStrings {
  local_file_missing: "找不到本機檔案：{path}",
  mcp_listening: "MCP 伺服器正在監聽 127.0.0.1:{port}",
  mcp_start_failed: "MCP 伺服器啟動失敗：{error}",
  feature_missing: "此 musicatui 未編譯 `{feature}` 功能，無法播放此內容。",
  ..EN
};

// The full table is shipped on every feature leg; some producers are optional.
// Each helper's callers sit behind an optional source or frontend, so only the
// build with all of them (CI's all-sources leg) checks that none is dead.
#[allow(dead_code)]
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
  pub fn feature_missing(&self, feature: &str) -> String {
    super::format_template(self.feature_missing, &[("feature", feature)])
  }
}
