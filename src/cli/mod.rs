#[cfg(feature = "youtube")]
mod cross;
mod history;
#[cfg(feature = "mcp-server")]
mod mcp;
#[cfg(feature = "scripting")]
mod plugin;
#[cfg(feature = "mcp-server")]
mod status;

#[cfg(feature = "youtube")]
pub use self::cross::{cross_subcommand, handle_open_url_matches, open_url_subcommand, run_cross};
pub use self::history::{handle_history_matches, history_subcommand};
#[cfg(feature = "mcp-server")]
pub use self::mcp::mcp_subcommand;
#[cfg(feature = "scripting")]
pub use self::plugin::{handle_plugin_command, plugin_subcommand};
#[cfg(feature = "mcp-server")]
pub use self::status::{run_status, status_subcommand};
