//! Every typed template helper is exercised with distinct literal sentinel arguments.
use super::*;
use std::collections::BTreeSet;

#[test]
fn every_typed_message_fills_its_placeholders_and_preserves_all_arguments() {
  let mut covered = BTreeSet::new();
  for strings in [&EN, &ZH_HANS, &ZH_HANT] {
    macro_rules! check {
      ($name:literal, $message:expr, [$($sentinel:literal),*]) => {{
        covered.insert($name.to_string());
        let message = $message;
        assert!(!message.contains('{') && !message.contains('}'), "{}: {}", $name, message);
        $(assert!(message.contains($sentinel), "{} lost {}: {}", $name, $sentinel, message);)*
      }};
    }
    check!(
      "help.arrow_key",
      strings.help.arrow_key("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "help.key_alternative",
      strings
        .help
        .key_alternative("SENTINEL_FIRST_中", "SENTINEL_SECOND_中"),
      ["SENTINEL_FIRST_中", "SENTINEL_SECOND_中"]
    );
    check!(
      "recap.listened_at",
      strings.recap.listened_at("SENTINEL_TIME_中"),
      ["SENTINEL_TIME_中"]
    );
    check!(
      "screens.folder_tracks",
      strings.screens.folder_tracks("SENTINEL_NAME_中", 1),
      ["SENTINEL_NAME_中", "1"]
    );
    check!(
      "screens.stats_totals",
      strings.screens.stats_totals(1, "SENTINEL_DURATION_中"),
      ["1", "SENTINEL_DURATION_中"]
    );
    check!(
      "status_infra.history_plays",
      strings
        .status
        .infra
        .history_plays(1, "SENTINEL_DURATION_中"),
      ["1", "SENTINEL_DURATION_中"]
    );
    check!(
      "status_infra.history_track_hits",
      strings
        .status
        .infra
        .history_track_hits(1, "SENTINEL_DURATION_中"),
      ["1", "SENTINEL_DURATION_中"]
    );
    check!(
      "help.no_matches",
      strings.help.no_matches("SENTINEL_FILTER_中"),
      ["SENTINEL_FILTER_中"]
    );
    check!(
      "help.matches",
      strings.help.matches("SENTINEL_FILTER_中"),
      ["SENTINEL_FILTER_中"]
    );
    check!(
      "help.filter_count_hint",
      strings.help.filter_count_hint(9101),
      ["9101"]
    );
    check!(
      "help.not_for_source",
      strings.help.not_for_source("SENTINEL_SOURCE_中"),
      ["SENTINEL_SOURCE_中"]
    );
    check!(
      "help.unavailable_description",
      strings
        .help
        .unavailable_description("SENTINEL_DESCRIPTION_中", "SENTINEL_HINT_中"),
      ["SENTINEL_DESCRIPTION_中", "SENTINEL_HINT_中"]
    );
    check!(
      "onboarding.choose",
      strings.onboarding.choose(9101),
      ["9101"]
    );
    check!(
      "onboarding.config_save_failed",
      strings
        .onboarding
        .config_save_failed("SENTINEL_PATH_中", "SENTINEL_ERROR_中"),
      ["SENTINEL_PATH_中", "SENTINEL_ERROR_中"]
    );
    check!(
      "onboarding.failed",
      strings.onboarding.failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "popups.resume",
      strings.popups.resume("SENTINEL_STATION_中"),
      ["SENTINEL_STATION_中"]
    );
    check!(
      "popups.queue_empty",
      strings.popups.queue_empty("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "popups.queue_title",
      strings.popups.queue_title("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "popups.track",
      strings.popups.track("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "popups.playlist",
      strings.popups.playlist("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "popups.save_shortcut",
      strings.popups.save_shortcut("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "popups.choose_playlist",
      strings.popups.choose_playlist("SENTINEL_TRACK_中"),
      ["SENTINEL_TRACK_中"]
    );
    check!(
      "popups.playlist_picker_controls",
      strings
        .popups
        .playlist_picker_controls("SENTINEL_DOWN_中", "SENTINEL_UP_中"),
      ["SENTINEL_DOWN_中", "SENTINEL_UP_中"]
    );
    check!(
      "popups.playlist_picker_search_hint",
      strings
        .popups
        .playlist_picker_search_hint("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "popups.no_matching_playlists",
      strings.popups.no_matching_playlists("SENTINEL_QUERY_中"),
      ["SENTINEL_QUERY_中"]
    );
    check!(
      "popups.announcement_more",
      strings.popups.announcement_more("SENTINEL_URL_中"),
      ["SENTINEL_URL_中"]
    );
    check!(
      "popups.recap_listens",
      strings.popups.recap_listens(9101),
      ["9101"]
    );
    check!(
      "popups.recap_year_ready",
      strings.popups.recap_year_ready(9103),
      ["9103"]
    );
    check!(
      "popups.recap_year_listens",
      strings.popups.recap_year_listens(9104, 9105),
      ["9104", "9105"]
    );
    check!(
      "popups.recap_year_title",
      strings.popups.recap_year_title(9106),
      ["9106"]
    );
    check!(
      "screens.folder_tracks",
      strings.screens.folder_tracks("SENTINEL_NAME_中", 9102),
      ["SENTINEL_NAME_中", "9102"]
    );
    check!(
      "screens.songs_searching",
      strings.screens.songs_searching("SENTINEL_QUERY_中"),
      ["SENTINEL_QUERY_中"]
    );
    check!(
      "screens.lyrics_offset",
      strings.screens.lyrics_offset("SENTINEL_SECONDS_中"),
      ["SENTINEL_SECONDS_中"]
    );
    check!(
      "screens.lyrics_notes",
      strings.screens.lyrics_notes("SENTINEL_NOTES_中"),
      ["SENTINEL_NOTES_中"]
    );
    check!(
      "screens.friends_all",
      strings.screens.friends_all(9101),
      ["9101"]
    );
    check!(
      "screens.friends_online",
      strings.screens.friends_online(9101),
      ["9101"]
    );
    check!(
      "screens.day_streak",
      strings.screens.day_streak(9101),
      ["9101"]
    );
    check!(
      "screens.streak_best_today",
      strings
        .screens
        .streak_best_today(9101, "SENTINEL_DURATION_中"),
      ["9101", "SENTINEL_DURATION_中"]
    );
    check!(
      "screens.stats_totals",
      strings.screens.stats_totals(9101, "SENTINEL_DURATION_中"),
      ["9101", "SENTINEL_DURATION_中"]
    );
    check!(
      "screens.listening_streak",
      strings.screens.listening_streak(9101),
      ["9101"]
    );
    check!(
      "screens.listened_today",
      strings.screens.listened_today("SENTINEL_DURATION_中"),
      ["SENTINEL_DURATION_中"]
    );
    check!(
      "screens.visualization_title",
      strings.screens.visualization_title("SENTINEL_STYLE_中"),
      ["SENTINEL_STYLE_中"]
    );
    check!(
      "screens.chart_title",
      strings
        .screens
        .chart_title("SENTINEL_CHART_中", "SENTINEL_FPS_中", "SENTINEL_KEY_中"),
      ["SENTINEL_CHART_中", "SENTINEL_FPS_中", "SENTINEL_KEY_中"]
    );
    check!(
      "screens.peak",
      strings.screens.peak("SENTINEL_PERCENT_中"),
      ["SENTINEL_PERCENT_中"]
    );
    check!(
      "screens.plugin_screen_empty",
      strings.screens.plugin_screen_empty("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "screens.loading_track",
      strings.screens.loading_track("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "screens.shuffle_segment",
      strings.screens.shuffle_segment("SENTINEL_MODE_中"),
      ["SENTINEL_MODE_中"]
    );
    check!(
      "screens.repeat_segment",
      strings.screens.repeat_segment("SENTINEL_MODE_中"),
      ["SENTINEL_MODE_中"]
    );
    check!(
      "screens.party_listeners",
      strings.screens.party_listeners(9101),
      ["9101"]
    );
    check!(
      "screens.party_following",
      strings.screens.party_following("SENTINEL_HOST_中"),
      ["SENTINEL_HOST_中"]
    );
    check!(
      "screens.status_title",
      strings.screens.status_title("SENTINEL_MESSAGE_中"),
      ["SENTINEL_MESSAGE_中"]
    );
    check!(
      "screens.live_elapsed",
      strings.screens.live_elapsed("SENTINEL_ELAPSED_中"),
      ["SENTINEL_ELAPSED_中"]
    );
    check!(
      "screens.device_navigation",
      strings
        .screens
        .device_navigation("SENTINEL_UP_中", "SENTINEL_DOWN_中"),
      ["SENTINEL_UP_中", "SENTINEL_DOWN_中"]
    );
    check!(
      "screens.reopen_devices",
      strings.screens.reopen_devices("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "settings.effective_key",
      strings
        .settings
        .effective_key("SENTINEL_CONFIGURED_中", "SENTINEL_EFFECTIVE_中"),
      ["SENTINEL_CONFIGURED_中", "SENTINEL_EFFECTIVE_中"]
    );
    check!(
      "settings.filtered_count",
      strings.settings.filtered_count(9101, 9102),
      ["9101", "9102"]
    );
    check!(
      "settings.item_count",
      strings.settings.item_count(9101),
      ["9101"]
    );
    check!(
      "settings.category_title",
      strings
        .settings
        .category_title("SENTINEL_CATEGORY_中", "SENTINEL_COUNT_中"),
      ["SENTINEL_CATEGORY_中", "SENTINEL_COUNT_中"]
    );
    check!(
      "settings.no_matches",
      strings.settings.no_matches("SENTINEL_CATEGORY_中"),
      ["SENTINEL_CATEGORY_中"]
    );
    check!(
      "settings.terminal_input",
      strings
        .settings
        .terminal_input("SENTINEL_ENHANCEMENT_中", "SENTINEL_CTRL_COMMA_中"),
      ["SENTINEL_ENHANCEMENT_中", "SENTINEL_CTRL_COMMA_中"]
    );
    check!(
      "settings.navigation_controls",
      strings.settings.navigation_controls(
        "SENTINEL_SEARCH_中",
        "SENTINEL_SAVE_中",
        "SENTINEL_BACK_中"
      ),
      ["SENTINEL_SEARCH_中", "SENTINEL_SAVE_中", "SENTINEL_BACK_中"]
    );
    check!(
      "settings.filter_edit",
      strings.settings.filter_edit("SENTINEL_QUERY_中"),
      ["SENTINEL_QUERY_中"]
    );
    check!(
      "settings.filter_applied",
      strings.settings.filter_applied("SENTINEL_QUERY_中"),
      ["SENTINEL_QUERY_中"]
    );
    check!(
      "settings.save_failed",
      strings.settings.save_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "settings.icon_width",
      strings.settings.icon_width("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "settings.invalid_color",
      strings.settings.invalid_color("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "settings.color_unknown",
      strings.settings.color_unknown("SENTINEL_VALUE_中"),
      ["SENTINEL_VALUE_中"]
    );
    check!(
      "settings.reserved_key",
      strings.settings.reserved_key("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "settings.key_conflict",
      strings
        .settings
        .key_conflict("SENTINEL_KEY_中", "SENTINEL_ACTION_中"),
      ["SENTINEL_KEY_中", "SENTINEL_ACTION_中"]
    );
    check!(
      "status_app.friend_code_copied",
      strings.status.app.friend_code_copied("SENTINEL_CODE_中"),
      ["SENTINEL_CODE_中"]
    );
    check!(
      "status_app.link_copied",
      strings.status.app.link_copied("SENTINEL_URL_中"),
      ["SENTINEL_URL_中"]
    );
    check!(
      "status_app.state_save_failed",
      strings.status.app.state_save_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_app.shortcut_save_failed",
      strings.status.app.shortcut_save_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_app.shortcut_saved",
      strings.status.app.shortcut_saved("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "status_app.clipboard_set_failed",
      strings.status.app.clipboard_set_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_app.queued",
      strings.status.app.queued("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "status_app.recap_browser_failed",
      strings.status.app.recap_browser_failed("SENTINEL_PATH_中"),
      ["SENTINEL_PATH_中"]
    );
    check!(
      "status_app.source_selected",
      strings.status.app.source_selected("SENTINEL_SOURCE_中"),
      ["SENTINEL_SOURCE_中"]
    );
    check!(
      "status_app.announcement_save_failed",
      strings
        .status
        .app
        .announcement_save_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_app.link_open_failed",
      strings.status.app.link_open_failed("SENTINEL_URL_中"),
      ["SENTINEL_URL_中"]
    );
    check!(
      "status_app.search_source_unavailable",
      strings
        .status
        .app
        .search_source_unavailable("SENTINEL_SOURCE_中"),
      ["SENTINEL_SOURCE_中"]
    );
    check!(
      "status_app.paused_details",
      strings.status.app.paused_details("SENTINEL_DETAILS_中"),
      ["SENTINEL_DETAILS_中"]
    );
    check!(
      "status_app.pane_nothing_to_detach",
      strings.status.app.pane_nothing_to_detach("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "status_app.pane_hidden",
      strings.status.app.pane_hidden("SENTINEL_KEY_中"),
      ["SENTINEL_KEY_中"]
    );
    check!(
      "status_infra.audio_init_failed",
      strings.status.infra.audio_init_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_audio_unavailable",
      strings
        .status
        .infra
        .youtube_audio_unavailable("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_search_failed",
      strings
        .status
        .infra
        .youtube_search_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_playlists_failed",
      strings
        .status
        .infra
        .youtube_playlists_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_delete_failed",
      strings
        .status
        .infra
        .youtube_delete_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_add_failed",
      strings.status.infra.youtube_add_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_remove_failed",
      strings
        .status
        .infra
        .youtube_remove_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_download_failed",
      strings
        .status
        .infra
        .youtube_download_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_config_ignored",
      strings
        .status
        .infra
        .youtube_config_ignored("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_task_failed",
      strings
        .status
        .infra
        .youtube_task_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.youtube_deleted",
      strings.status.infra.youtube_deleted("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "status_infra.youtube_removed",
      strings.status.infra.youtube_removed("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "status_infra.fetching",
      strings.status.infra.fetching("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "status_infra.youtube_added",
      strings
        .status
        .infra
        .youtube_added("SENTINEL_NAME_中", "SENTINEL_PLAYLIST_中"),
      ["SENTINEL_NAME_中", "SENTINEL_PLAYLIST_中"]
    );
    check!(
      "status_infra.youtube_already_added",
      strings
        .status
        .infra
        .youtube_already_added("SENTINEL_NAME_中", "SENTINEL_PLAYLIST_中"),
      ["SENTINEL_NAME_中", "SENTINEL_PLAYLIST_中"]
    );
    check!(
      "status_infra.youtube_decode_failed",
      strings
        .status
        .infra
        .youtube_decode_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.source_playback_unavailable",
      strings
        .status
        .infra
        .source_playback_unavailable("SENTINEL_SOURCE_中"),
      ["SENTINEL_SOURCE_中"]
    );
    check!(
      "status_infra.site_search_failed",
      strings
        .status
        .infra
        .site_search_failed("SENTINEL_SOURCE_中", "SENTINEL_ERROR_中"),
      ["SENTINEL_SOURCE_中", "SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.queue_play_failed",
      strings
        .status
        .infra
        .queue_play_failed("SENTINEL_NAME_中", "SENTINEL_ERROR_中"),
      ["SENTINEL_NAME_中", "SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.queue_playing",
      strings.status.infra.queue_playing("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "status_infra.queue_audio_unavailable",
      strings
        .status
        .infra
        .queue_audio_unavailable("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.recap_created",
      strings.status.infra.recap_created("SENTINEL_PATH_中", 9102),
      ["SENTINEL_PATH_中", "9102"]
    );
    check!(
      "status_infra.history_failed",
      strings.status.infra.history_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.recap_failed",
      strings.status.infra.recap_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.friend_added_code",
      strings.status.infra.friend_added_code("SENTINEL_CODE_中"),
      ["SENTINEL_CODE_中"]
    );
    check!(
      "status_infra.friend_add_failed",
      strings.status.infra.friend_add_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.friend_unfollow_failed",
      strings
        .status
        .infra
        .friend_unfollow_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_infra.dj_queued",
      strings.status.infra.dj_queued(9101),
      ["9101"]
    );
    check!(
      "status_infra.dj_not_found",
      strings.status.infra.dj_not_found(9101),
      ["9101"]
    );
    check!(
      "status_infra.dj_duplicate",
      strings.status.infra.dj_duplicate(9101),
      ["9101"]
    );
    check!(
      "status_infra.dj_status",
      strings.status.infra.dj_status("SENTINEL_SUMMARY_中"),
      ["SENTINEL_SUMMARY_中"]
    );
    check!(
      "status_infra.history_plays",
      strings
        .status
        .infra
        .history_plays(9101, "SENTINEL_DURATION_中"),
      ["9101", "SENTINEL_DURATION_中"]
    );
    check!(
      "status_infra.history_track_hits",
      strings
        .status
        .infra
        .history_track_hits(9101, "SENTINEL_DURATION_中"),
      ["9101", "SENTINEL_DURATION_中"]
    );
    check!(
      "status_infra.history_minutes",
      strings.status.infra.history_minutes(9101),
      ["9101"]
    );
    check!(
      "status_infra.history_hours_minutes",
      strings.status.infra.history_hours_minutes(9101, 9102),
      ["9101", "9102"]
    );
    check!(
      "status_infra.mcp_status",
      strings.status.infra.mcp_status("SENTINEL_MESSAGE_中"),
      ["SENTINEL_MESSAGE_中"]
    );
    check!(
      "status_infra.monthly_recap_ready",
      strings
        .status
        .infra
        .monthly_recap_ready("SENTINEL_PATH_中", 9102),
      ["SENTINEL_PATH_中", "9102"]
    );
    check!(
      "status_infra.year_recap_ready",
      strings
        .status
        .infra
        .year_recap_ready(9107, "SENTINEL_PATH_中", 9108),
      ["9107", "SENTINEL_PATH_中", "9108"]
    );
    check!(
      "status_runtime.local_file_missing",
      strings
        .status
        .runtime
        .local_file_missing("SENTINEL_PATH_中"),
      ["SENTINEL_PATH_中"]
    );
    check!(
      "status_runtime.mcp_listening",
      strings.status.runtime.mcp_listening(9101),
      ["9101"]
    );
    check!(
      "status_runtime.mcp_start_failed",
      strings.status.runtime.mcp_start_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "status_runtime.feature_missing",
      strings
        .status
        .runtime
        .feature_missing("SENTINEL_FEATURE_中"),
      ["SENTINEL_FEATURE_中"]
    );
    check!(
      "tools.brief_now",
      strings.status.tools.brief_now("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "tools.brief_vibe",
      strings.status.tools.brief_vibe("SENTINEL_NAME_中"),
      ["SENTINEL_NAME_中"]
    );
    check!(
      "tools.queue_not_found",
      strings.status.tools.queue_not_found("SENTINEL_NAMES_中"),
      ["SENTINEL_NAMES_中"]
    );
    check!(
      "tools.queue_duplicate",
      strings.status.tools.queue_duplicate("SENTINEL_NAMES_中"),
      ["SENTINEL_NAMES_中"]
    );
    check!(
      "tools.none_found",
      strings.status.tools.none_found("SENTINEL_NAMES_中"),
      ["SENTINEL_NAMES_中"]
    );
    check!(
      "tools.none_duplicate",
      strings.status.tools.none_duplicate("SENTINEL_NAMES_中"),
      ["SENTINEL_NAMES_中"]
    );
    check!(
      "tools.vibe_set",
      strings
        .status
        .tools
        .vibe_set("SENTINEL_VIBE_中", "SENTINEL_EFFECT_中"),
      ["SENTINEL_VIBE_中", "SENTINEL_EFFECT_中"]
    );
    check!(
      "tools.search_failed",
      strings.status.tools.search_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "tools.queue_streaming_unavailable",
      strings
        .status
        .tools
        .queue_streaming_unavailable("SENTINEL_NAMES_中"),
      ["SENTINEL_NAMES_中"]
    );
    check!(
      "tools.queue_refused",
      strings.status.tools.queue_refused("SENTINEL_NAMES_中"),
      ["SENTINEL_NAMES_中"]
    );
    check!(
      "tools.no_tracks",
      strings.status.tools.no_tracks("SENTINEL_QUERY_中"),
      ["SENTINEL_QUERY_中"]
    );
    check!("tools.queued", strings.status.tools.queued(9101), ["9101"]);
    check!(
      "tools.nothing_playing",
      strings.status.tools.nothing_playing(9101),
      ["9101"]
    );
    check!(
      "tools.now_playing",
      strings
        .status
        .tools
        .now_playing("SENTINEL_STATE_中", "SENTINEL_LABEL_中", 9103),
      ["SENTINEL_STATE_中", "SENTINEL_LABEL_中", "9103"]
    );
    check!(
      "tools.sent",
      strings.status.tools.sent("SENTINEL_URI_中"),
      ["SENTINEL_URI_中"]
    );
    check!(
      "tools.missing_feature",
      strings
        .status
        .tools
        .missing_feature("SENTINEL_FEATURE_中", "SENTINEL_URI_中"),
      ["SENTINEL_FEATURE_中", "SENTINEL_URI_中"]
    );
    check!(
      "tools.history_failed",
      strings.status.tools.history_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "tools.history_task_failed",
      strings
        .status
        .tools
        .history_task_failed("SENTINEL_ERROR_中"),
      ["SENTINEL_ERROR_中"]
    );
    check!(
      "tools.history_sparse",
      strings
        .status
        .tools
        .history_sparse(9101, "SENTINEL_PERIOD_中"),
      ["9101", "SENTINEL_PERIOD_中"]
    );
    check!(
      "tools.history_summary",
      strings
        .status
        .tools
        .history_summary("SENTINEL_PERIOD_中", 9102),
      ["SENTINEL_PERIOD_中", "9102"]
    );
    check!(
      "tools.nothing_queued",
      strings.status.tools.nothing_queued("SENTINEL_DETAIL_中"),
      ["SENTINEL_DETAIL_中"]
    );
  }
  // Source inventory makes a newly added helper fail until it gets a typed call
  // above; catalogue placeholder parity alone cannot catch a wrong argument key.
  let mut declared = BTreeSet::new();
  for (group, source) in [
    ("help", include_str!("help.rs")),
    ("onboarding", include_str!("onboarding.rs")),
    ("popups", include_str!("popups.rs")),
    ("recap", include_str!("recap.rs")),
    ("screens", include_str!("screens.rs")),
    ("settings", include_str!("settings.rs")),
    ("sidebar", include_str!("sidebar.rs")),
    ("status_app", include_str!("status_app.rs")),
    ("status_infra", include_str!("status_infra.rs")),
    ("status_runtime", include_str!("status_runtime.rs")),
    ("tools", include_str!("tools.rs")),
  ] {
    for function in source.split("pub fn ").skip(1) {
      let body = function.split("\n  }").next().unwrap();
      if body.contains("format_template(") {
        let name = function.split('(').next().unwrap();
        declared.insert(format!("{group}.{name}"));
      }
    }
  }
  assert_eq!(
    covered, declared,
    "add a sentinel call for each typed template helper"
  );
}

#[test]
fn singular_counts_keep_the_english_wording_and_zero_and_many_stay_plural() {
  for (count, play, track, hit) in [
    (0, "plays", "tracks", "track hits"),
    (1, "play", "track", "track hit"),
    (2, "plays", "tracks", "track hits"),
  ] {
    assert_eq!(
      EN.screens.folder_tracks("Folder", count),
      format!("Folder ({count} {track})")
    );
    assert_eq!(
      EN.screens.stats_totals(count as u64, "2m"),
      format!("  {count} {play} · 2m listened")
    );
    assert_eq!(
      EN.status.infra.history_plays(count as u64, "2m"),
      format!("{count} {play} · 2m")
    );
    assert_eq!(
      EN.status.infra.history_track_hits(count as u64, "2m"),
      format!("{count} {hit} · 2m")
    );
  }
}
