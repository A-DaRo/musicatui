mod clap;
mod cli_app;
#[cfg(feature = "youtube")]
mod cross;
mod handle;
mod history;
#[cfg(feature = "mcp-server")]
mod mcp;
#[cfg(feature = "scripting")]
mod plugin;
#[cfg(feature = "mcp-server")]
mod status;
mod sync;
#[cfg(feature = "self-update")]
mod update;
mod util;

pub use self::clap::{list_subcommand, play_subcommand, playback_subcommand, search_subcommand};
#[cfg(feature = "youtube")]
pub use self::cross::{cross_subcommand, handle_cross_matches};
pub use self::history::{handle_history_matches, history_subcommand};
#[cfg(feature = "mcp-server")]
pub use self::mcp::mcp_subcommand;
#[cfg(feature = "scripting")]
pub use self::plugin::{handle_plugin_command, plugin_subcommand};
#[cfg(feature = "mcp-server")]
pub use self::status::{run_status, status_subcommand};
pub use self::sync::{sync_args, sync_subcommand};
use cli_app::CliApp;
pub use handle::handle_matches;
#[cfg(feature = "self-update")]
pub use update::{check_for_update, install_update_silent, UpdateOutcome};
