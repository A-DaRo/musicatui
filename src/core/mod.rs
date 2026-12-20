// The `cfg_attr(not(feature = "tui"), allow(dead_code))` modules below are
// the core surface whose only callers today live in `tui/`, so a headless
// build counts much of them as dead. Allowed per module rather than per item:
// every tui-enabled CI leg still lints them in full (anything dead in *all*
// builds still warns there), and the shared action layer is what reclaims
// this surface for other frontends as the GUI substrate migration proceeds.
// `action` is allowed dead without `scripting` or without `tui`: until the
// handler conversion sub-PRs land, the scripting engine, the DJ tools and the
// TUI are its producers, so a leg missing either counts the un-adopted surface
// as dead. The `default` and `all-sources` legs still lint it in full.
#[cfg_attr(not(all(feature = "scripting", feature = "tui")), allow(dead_code))]
pub mod action;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod app;
#[cfg(feature = "art-decode")]
pub mod art;
pub mod auth;
pub mod banner;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod changelog;
#[cfg(feature = "art-decode")]
pub mod cover_theme;
// The file format and resolver are shared; their helpers are only used with the youtube feature.
#[cfg_attr(not(feature = "youtube"), allow(dead_code))]
pub mod cross_playlists;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod driver;
// Headless builds still serialize the full table, including terminal-only formatters.
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod engine;
pub mod first_run;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod format;
pub mod geometry;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod i18n;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod input;
pub mod limits;
pub mod migrations;
pub mod mix;
#[cfg_attr(not(test), allow(dead_code))]
pub mod not_interested;
pub mod now_status;
pub mod onboarding;
pub mod pagination;
#[cfg_attr(not(test), allow(dead_code))]
pub mod palette;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod pane;
pub mod paths;
pub mod pending_match;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod persisted_playback;
pub mod plugin_api;
pub mod queue;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod requirement;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
#[cfg_attr(not(test), allow(dead_code))]
pub mod sleep_timer;
pub mod source;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod state;
#[cfg_attr(not(test), allow(dead_code))]
pub mod synced_lyrics;
#[cfg(test)]
pub mod test_helpers;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod theme;
#[cfg_attr(not(feature = "tui"), allow(dead_code))]
pub mod user_config;
pub mod web_open;
