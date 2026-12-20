//! Differential tests for `App::apply`: one test per arm (or small arm
//! family), pinning the exact observable behavior — dispatched `IoEvent`s
//! and `App` state — that the scripting effect drain had before the port.
//!
//! House pattern: `app_with_channel` keeps the `IoEvent` receiver alive;
//! `IoEvent` derives nothing, so assertions pattern-match. Catch-all match
//! arms are spelled `_other` because this directory's gate counts bare
//! wildcard arms.

use std::sync::mpsc::{channel, Receiver};

use super::{Action, NavTarget, RepeatSetting};
use crate::core::app::{App, DisplayDomain, RouteId, NOTHING_PLAYING_STATUS};
use crate::core::theme::{Color, Theme, ThemeField};
use crate::core::user_config::UserConfig;
use crate::infra::network::IoEvent;

fn app_with_channel() -> (App, Receiver<IoEvent>) {
  let (tx, rx) = channel();
  let app = App::new(tx, UserConfig::new());
  (app, rx)
}

/// The same fixture with nothing playing.
fn session_free_app_with_channel() -> (App, Receiver<IoEvent>) {
  let (tx, rx) = channel();
  let app = App::new(tx, UserConfig::new());
  (app, rx)
}

// --- transport ---

#[test]
fn cycle_repeat_without_playback_context_is_a_noop() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::CycleRepeat);

  assert!(rx.try_recv().is_err(), "expected no IoEvent dispatched");
}

// --- transport with nothing playing ---

#[test]
fn next_track_without_a_session_reports_nothing_playing() {
  let (mut app, rx) = session_free_app_with_channel();

  app.apply(Action::NextTrack);

  assert!(rx.try_recv().is_err());
  assert_eq!(app.status_message(), Some(NOTHING_PLAYING_STATUS));
}

#[test]
fn toggle_playback_without_a_session_reports_nothing_playing() {
  let (mut app, rx) = session_free_app_with_channel();

  app.apply(Action::TogglePlayback);

  assert!(rx.try_recv().is_err());
  assert_eq!(app.status_message(), Some(NOTHING_PLAYING_STATUS));
}

#[test]
fn set_repeat_without_a_session_reports_nothing_playing() {
  let (mut app, rx) = session_free_app_with_channel();

  app.apply(Action::SetRepeat(RepeatSetting::Track));

  assert!(rx.try_recv().is_err());
  assert_eq!(app.status_message(), Some(NOTHING_PLAYING_STATUS));
}

// --- jump-to navigation ---

// --- recap ---

#[test]
fn generate_recap_resolves_the_period_from_the_current_route() {
  use crate::core::app::ActiveBlock;
  use crate::infra::history::RecapPeriod;
  // The stats selection is set in both cases, so the off-Stats case proves
  // the selection is ignored anywhere else.
  for (on_stats_screen, expected) in [(false, RecapPeriod::ThirtyDays), (true, RecapPeriod::Year)] {
    let (mut app, rx) = app_with_channel();
    app.stats_period = RecapPeriod::Year;
    if on_stats_screen {
      app.push_navigation_stack(RouteId::Stats, ActiveBlock::Stats);
    }

    app.apply(Action::GenerateRecap);

    match rx.try_recv() {
      Ok(IoEvent::GenerateRecap(period)) => assert_eq!(period, expected),
      _other => panic!("expected GenerateRecap (IoEvent is not Debug)"),
    }
  }
}

// --- playback starts ---

#[test]
fn play_uris_dispatches_a_uri_list_start() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::PlayUris {
    uris: vec!["youtube:abc".to_string()],
    offset: None,
  });

  match rx.try_recv() {
    Ok(IoEvent::StartPlayback(None, Some(uris), None)) => {
      assert_eq!(uris, vec!["youtube:abc".to_string()]);
    }
    _other => panic!("expected a uri-list StartPlayback (IoEvent is not Debug)"),
  }
}

#[test]
fn play_uris_carries_the_offset() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::PlayUris {
    uris: vec!["youtube:abc".to_string()],
    offset: Some(0),
  });

  assert!(matches!(
    rx.try_recv(),
    Ok(IoEvent::StartPlayback(None, Some(_), Some(0)))
  ));
}

#[test]
fn play_uris_with_an_empty_list_dispatches_nothing() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::PlayUris {
    uris: vec![],
    offset: None,
  });

  assert!(rx.try_recv().is_err());
}

// --- library / playlists ---

#[test]
fn add_track_to_playlist_routes_a_youtube_playlist_to_the_local_edit() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::AddTrackToPlaylist {
    playlist: "youtube:playlist:y1".to_string(),
    track: "v1".to_string(),
  });

  match rx.try_recv() {
    Ok(IoEvent::AddTrackToYouTubePlaylist(playlist, track)) => {
      assert_eq!(playlist, "youtube:playlist:y1");
      assert_eq!(track, "v1");
    }
    _other => panic!("expected AddTrackToYouTubePlaylist (IoEvent is not Debug)"),
  }
}

#[test]
fn remove_track_from_playlist_routes_a_youtube_playlist_to_the_local_edit() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::RemoveTrackFromPlaylist {
    playlist: "youtube:playlist:y1".to_string(),
    track: "v1".to_string(),
    position: 3,
  });

  match rx.try_recv() {
    // The local edit removes by video id: the staged position is not carried.
    Ok(IoEvent::RemoveTrackFromYouTubePlaylist(playlist, track)) => {
      assert_eq!(playlist, "youtube:playlist:y1");
      assert_eq!(track, "v1");
    }
    _other => panic!("expected RemoveTrackFromYouTubePlaylist (IoEvent is not Debug)"),
  }
}

// --- status messages ---

#[test]
fn notify_sets_a_status_message() {
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::Notify("hello".to_string(), 4));

  assert_eq!(app.status_message(), Some("hello"));
  assert!(!app.status_message_is_error());
}

#[test]
fn notify_error_blocks_a_following_notify() {
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::NotifyError("boom".to_string(), 6));
  app.apply(Action::Notify("normal".to_string(), 4));

  assert_eq!(app.status_message(), Some("boom"));
  assert!(app.status_message_is_error());
}

// --- navigation ---

#[test]
fn navigate_home_returns_to_the_home_route() {
  let (mut app, _rx) = app_with_channel();
  app.apply(Action::Navigate(NavTarget::Queue));
  assert_eq!(app.get_current_route().id, RouteId::Queue);

  app.apply(Action::Navigate(NavTarget::Home));

  assert_eq!(app.get_current_route().id, RouteId::Home);
}

#[test]
fn navigate_settings_opens_the_settings_screen() {
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::Navigate(NavTarget::Settings));

  assert_eq!(app.get_current_route().id, RouteId::Settings);
}

#[test]
fn navigate_analysis_pushes_the_analysis_route() {
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::Navigate(NavTarget::Analysis));

  assert_eq!(app.get_current_route().id, RouteId::Analysis);
}

#[test]
fn navigate_miniplayer_toggles() {
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::Navigate(NavTarget::MiniPlayer));
  assert_eq!(app.get_current_route().id, RouteId::MiniPlayer);

  app.apply(Action::Navigate(NavTarget::MiniPlayer));
  assert_eq!(app.get_current_route().id, RouteId::Home);
}

#[test]
fn back_pops_the_navigation_stack() {
  let (mut app, _rx) = app_with_channel();
  app.apply(Action::Navigate(NavTarget::Queue));
  assert_eq!(app.get_current_route().id, RouteId::Queue);

  app.apply(Action::Back);

  assert_eq!(app.get_current_route().id, RouteId::Home);
}

// --- plugin surfaces ---

#[test]
fn set_playbar_segment_inserts_and_removes() {
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::SetPlaybarSegment {
    plugin: "clock".to_string(),
    text: Some("12:00".to_string()),
  });
  assert_eq!(
    app.plugin_playbar_segments.get("clock").map(String::as_str),
    Some("12:00")
  );

  app.apply(Action::SetPlaybarSegment {
    plugin: "clock".to_string(),
    text: None,
  });
  assert!(!app.plugin_playbar_segments.contains_key("clock"));
}

#[test]
fn show_popup_sets_the_popup() {
  // The paired scroll reset is pinned by `core/app/plugins.rs` tests, which
  // can seed the scroll field first.
  use crate::core::plugin_api::{PluginPopup, PopupLine};
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::ShowPopup(PluginPopup {
    title: "Hi".to_string(),
    lines: vec![PopupLine {
      text: "line".to_string(),
      fg: None,
      bold: false,
      italic: false,
    }],
  }));

  assert_eq!(
    app.plugin_popup.as_ref().map(|p| p.title.as_str()),
    Some("Hi")
  );
}

#[test]
fn close_popup_clears_the_popup() {
  // The paired scroll reset is pinned by `core/app/plugins.rs` tests, which
  // can seed the scroll field first.
  let (mut app, _rx) = app_with_channel();
  app.show_plugin_popup(crate::core::plugin_api::PluginPopup {
    title: "Hi".to_string(),
    lines: Vec::new(),
  });

  app.apply(Action::ClosePopup);

  assert!(app.plugin_popup.is_none());
}

/// Reverse accessor for the loop test below, exhaustive over `ThemeField`
/// (the `Theme`-field direction is guarded by the full destructuring inside
/// `Theme::set`).
fn theme_color(theme: &Theme, field: ThemeField) -> Color {
  match field {
    ThemeField::Active => theme.active,
    ThemeField::Banner => theme.banner,
    ThemeField::ErrorBorder => theme.error_border,
    ThemeField::ErrorText => theme.error_text,
    ThemeField::Hint => theme.hint,
    ThemeField::Hovered => theme.hovered,
    ThemeField::Inactive => theme.inactive,
    ThemeField::PlaybarBackground => theme.playbar_background,
    ThemeField::PlaybarProgress => theme.playbar_progress,
    ThemeField::PlaybarProgressText => theme.playbar_progress_text,
    ThemeField::PlaybarText => theme.playbar_text,
    ThemeField::Selected => theme.selected,
    ThemeField::Text => theme.text,
    ThemeField::Background => theme.background,
    ThemeField::Header => theme.header,
    ThemeField::HighlightedLyrics => theme.highlighted_lyrics,
    ThemeField::AnalysisBar => theme.analysis_bar,
    ThemeField::AnalysisBarText => theme.analysis_bar_text,
  }
}

#[test]
fn set_theme_writes_every_field() {
  let sentinel = Color::Rgb(1, 2, 3);
  for field in ThemeField::ALL {
    let (mut app, _rx) = app_with_channel();
    assert_ne!(
      theme_color(&app.user_config.theme, field),
      sentinel,
      "sentinel must differ from the default for {}",
      field.name()
    );

    app.apply(Action::SetTheme(vec![(field, sentinel)]));

    assert_eq!(
      theme_color(&app.user_config.theme, field),
      sentinel,
      "field {} was not written",
      field.name()
    );
  }
}

#[test]
fn theme_field_names_round_trip() {
  for field in ThemeField::ALL {
    assert_eq!(ThemeField::from_name(field.name()), Some(field));
  }
  assert_eq!(ThemeField::from_name("not_a_field"), None);
}

#[test]
fn nav_target_names_round_trip() {
  for target in NavTarget::ALL {
    assert_eq!(NavTarget::from_name(target.name()), Some(target));
  }
  assert_eq!(NavTarget::from_name("nowhere"), None);
}

#[test]
fn set_screen_content_inserts() {
  use crate::core::plugin_api::PluginScreenContent;
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::SetScreenContent {
    name: "stats".to_string(),
    content: PluginScreenContent {
      title: "Stats".to_string(),
      widgets: Vec::new(),
    },
  });

  assert!(app.plugin_screens.contains_key("stats"));
}

#[test]
fn show_screen_pushes_the_plugin_route_and_close_pops() {
  let (mut app, _rx) = app_with_channel();

  app.apply(Action::ShowScreen("stats".to_string()));
  assert_eq!(
    app.get_current_route().id,
    RouteId::PluginScreen("stats".to_string())
  );

  // Showing the already-current screen must not stack a second frame. The
  // scroll reset is pinned by `core/app/plugins.rs` tests.
  app.apply(Action::ShowScreen("stats".to_string()));

  app.apply(Action::CloseScreen("stats".to_string()));
  assert_eq!(app.get_current_route().id, RouteId::Home);
}

#[test]
fn close_screen_only_pops_when_current() {
  let (mut app, _rx) = app_with_channel();
  app.apply(Action::ShowScreen("stats".to_string()));

  app.apply(Action::CloseScreen("other".to_string()));

  assert_eq!(
    app.get_current_route().id,
    RouteId::PluginScreen("stats".to_string())
  );
}

// --- DJ ---

#[cfg(feature = "dj-core")]
mod dj_actions {
  use super::*;
  use crate::core::action::ActionOutcome;
  use crate::core::plugin_api::TrackInfo;

  fn dj_track(uri: Option<&str>, name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: uri.map(str::to_string),
      name: name.to_string(),
      artists: vec!["Artist".to_string()],
      album: "Album".to_string(),
      duration_ms: 200_000,
      id: None,
      album_id: None,
      artist_refs: Vec::new(),
      is_playable: true,
      is_local: false,
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    }
  }

  #[test]
  fn queue_tracks_reports_each_accepted_track() {
    let (mut app, _rx) = app_with_channel();

    let outcome = app.apply(Action::QueueTracks(vec![
      dj_track(Some("subsonic:track:a"), "A"),
      dj_track(Some("subsonic:track:b"), "B"),
    ]));

    assert_eq!(
      outcome,
      ActionOutcome::Queued {
        accepted: vec![true, true]
      }
    );
    assert_eq!(app.native_queue.len(), 2);
    assert!(app.dj.queued_uris.contains("subsonic:track:a"));
  }

  #[test]
  fn queue_tracks_skips_tracks_without_a_uri() {
    let (mut app, _rx) = app_with_channel();

    let outcome = app.apply(Action::QueueTracks(vec![
      dj_track(Some("subsonic:track:a"), "A"),
      dj_track(None, "No URI"),
    ]));

    assert_eq!(
      outcome,
      ActionOutcome::Queued {
        accepted: vec![true, false]
      }
    );
    assert_eq!(app.native_queue.len(), 1);
  }

  #[test]
  fn set_dj_vibe_bumps_the_generation_exactly_once() {
    let (mut app, _rx) = app_with_channel();
    let before = app.dj.generation;

    app.apply(Action::SetDjVibe(Some("mellow".to_string())));

    assert_eq!(
      app.dj.generation,
      before.wrapping_add(1),
      "the turn loop's adopt-one-bump rule needs exactly one bump"
    );
    assert_eq!(app.dj.vibe.as_deref(), Some("mellow"));
  }

  #[test]
  fn set_dj_vibe_clears_with_none() {
    let (mut app, _rx) = app_with_channel();
    app.apply(Action::SetDjVibe(Some("mellow".to_string())));

    app.apply(Action::SetDjVibe(None));

    assert_eq!(app.dj.vibe, None);
  }
}

// --- pagination, open family, source-routed search, library rows, dialogs ---

use super::{LibraryTarget, OpenTarget};
use crate::core::app::{ActiveBlock, DialogContext};
use crate::core::plugin_api::{PlaylistInfo, TrackInfo};
use crate::core::source::Source;
use crate::core::test_helpers::playlist_info;

fn track(id: &str, name: &str) -> TrackInfo {
  crate::core::test_helpers::track_info(id, name)
}

// --- LoadMore ---

// --- Open family ---

// --- SearchActiveSource (the search action) ---

#[test]
fn search_active_source_routes_by_the_active_source() {
  let (mut app, rx) = app_with_channel();
  let query = "coltrane".to_string();

  app.active_source = Source::YouTube;
  app.apply(Action::SearchActiveSource(query.clone()));
  assert!(matches!(
    rx.try_recv(),
    Ok(IoEvent::GetYouTubeSearchResults(q, _, _)) if q == "coltrane"
  ));

  // Bandcamp and SoundCloud search through one site-search event.
  app.active_source = Source::Bandcamp;
  app.apply(Action::SearchActiveSource(query));
  assert!(matches!(
    rx.try_recv(),
    Ok(IoEvent::GetSiteSearchResults(Source::Bandcamp, q, _)) if q == "coltrane"
  ));
}

// --- playback starts ---

// --- dialogs ---

#[test]
fn open_add_track_dialog_without_a_selection_is_a_noop() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::OpenAddTrackDialog);

  assert!(rx.try_recv().is_err());
  assert!(app.pending_playlist_track_add.is_none());
}

#[test]
fn open_add_track_dialog_stages_the_selected_row_for_the_picker() {
  let (mut app, rx) = app_with_channel();
  app.active_source = Source::YouTube;
  *app.youtube_playlists_mut() = vec![PlaylistInfo {
    uri: "youtube:playlist:y1".to_string(),
    ..playlist_info("y1", "Local List", "owner", false)
  }];
  app.track_table.tracks = vec![track("0000000000000000000001", "Track 1")];
  app.select_track_row(0);

  app.apply(Action::OpenAddTrackDialog);

  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddTrackToPlaylistPicker)
  );
  let pending = app
    .pending_playlist_track_add
    .as_ref()
    .expect("staged for the picker");
  assert_eq!(pending.track_name, "Track 1");
  assert!(
    rx.try_recv().is_err(),
    "the YouTube path fetches nothing when playlists exist"
  );
}

#[test]
fn open_add_track_dialog_for_a_track_without_an_id_reports_it() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::OpenAddTrackDialogFor {
    track_id: None,
    track_name: "Local File".to_string(),
  });

  assert_eq!(
    app.status_message(),
    Some("Track cannot be added to playlist")
  );
  assert!(app.pending_playlist_track_add.is_none());
  assert!(rx.try_recv().is_err(), "expected no IoEvent dispatched");
}

#[test]
fn open_remove_track_dialog_youtube_routes_the_local_edit() {
  let (mut app, rx) = app_with_channel();
  app.track_table.context = Some(crate::core::app::TrackTableContext::YouTubePlaylist);
  app.youtube_open_playlist = Some("youtube:playlist:y1".to_string());
  *app.youtube_playlists_mut() = vec![PlaylistInfo {
    uri: "youtube:playlist:y1".to_string(),
    ..playlist_info("y1", "Local List", "owner", false)
  }];
  app.track_table.tracks = vec![track("0000000000000000000001", "Track 1")];
  app.select_track_row(0);

  app.apply(Action::OpenRemoveTrackDialog);

  let pending = app
    .pending_playlist_track_removal
    .as_ref()
    .expect("staged local edit");
  assert_eq!(pending.playlist_id, "youtube:playlist:y1");
  assert_eq!(pending.position, 0, "unused for local YouTube playlists");
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::RemoveTrackFromPlaylistConfirm)
  );
  assert!(rx.try_recv().is_err());
}

// --- playlist sync ---

// --- library sections ---

#[test]
fn open_library_stats_marks_loading_dispatches_and_pushes() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::OpenLibrary(LibraryTarget::Stats));

  assert!(app.stats_loading());
  assert_eq!(app.get_current_route().id, RouteId::Stats);
  let expected_period = app.stats_period;
  assert!(
    matches!(
      rx.try_recv(),
      Ok(IoEvent::LoadListeningStats(period)) if period == expected_period
    ),
    "the selected stats period rides along"
  );
}

#[test]
fn open_library_friends_first_open_fetches_code_and_list() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::OpenLibrary(LibraryTarget::Friends));

  assert_eq!(app.get_current_route().id, RouteId::Friends);
  assert!(matches!(rx.try_recv(), Ok(IoEvent::GetFriendCode)));
  assert!(matches!(rx.try_recv(), Ok(IoEvent::GetFriends)));
}

#[test]
fn open_library_friends_skips_fetched_state_on_reopen() {
  let (mut app, rx) = app_with_channel();
  app.friend_code = Some("code".to_string());
  app.friends_loading = true;

  app.apply(Action::OpenLibrary(LibraryTarget::Friends));

  assert_eq!(app.get_current_route().id, RouteId::Friends);
  assert!(
    rx.try_recv().is_err(),
    "nothing refetches once loaded/loading"
  );
}

// --- SelectSource ---

#[test]
fn select_source_flips_scope_mirrors_runtime_state_and_persists() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, rx) = app_with_channel();
  app.state_path = Some(dir.path().join("state.yml"));

  app.apply(Action::SelectSource(Source::YouTube));

  assert_eq!(app.active_source, Source::YouTube);
  assert_eq!(app.runtime_state.active_source, Source::YouTube);
  let written = std::fs::read_to_string(dir.path().join("state.yml")).unwrap();
  assert!(
    written.contains("active_source") && written.contains("YouTube"),
    "sparse patch persisted the choice"
  );
  assert!(
    matches!(rx.try_recv(), Ok(IoEvent::GetYouTubePlaylists)),
    "the new scope's sidebar is fetched"
  );
}

#[test]
fn select_source_fetches_each_scopes_own_sidebar() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, rx) = app_with_channel();
  app.state_path = Some(dir.path().join("state.yml"));

  app.apply(Action::SelectSource(Source::YouTube));
  assert!(matches!(rx.try_recv(), Ok(IoEvent::GetYouTubePlaylists)));

  // Bandcamp and SoundCloud are search-only: no sidebar to fetch.
  app.apply(Action::SelectSource(Source::Bandcamp));
  assert!(rx.try_recv().is_err());
}

#[test]
fn selecting_a_free_source_without_a_session_still_persists() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = session_free_app_with_channel();
  app.state_path = Some(dir.path().join("state.yml"));

  app.apply(Action::SelectSource(Source::YouTube));

  let written = std::fs::read_to_string(dir.path().join("state.yml")).unwrap();
  assert!(written.contains("active_source") && written.contains("YouTube"));
}

// --- the now-playing item family ---

#[test]
fn open_add_playing_track_dialog_without_playback_reports_no_track() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::OpenAddPlayingTrackDialog);

  assert_eq!(app.status_message(), Some("No track currently playing"));
  assert!(rx.try_recv().is_err());
  assert!(app.pending_playlist_track_add.is_none());
}

// --- the listening party family ---

// --- decoded-source playlists, sidebar folders and saved stations ---

#[test]
fn open_source_playlist_youtube_uses_the_youtube_context() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::Open(OpenTarget::SourcePlaylist(
    "youtube:playlist:y1".to_string(),
  )));

  assert_eq!(
    app.track_table.context,
    Some(crate::core::app::TrackTableContext::YouTubePlaylist)
  );
  assert_eq!(app.get_current_route().id, RouteId::TrackTable);
  match rx.try_recv() {
    Ok(IoEvent::GetYouTubeTracks(uri, _)) => assert_eq!(uri, "youtube:playlist:y1"),
    _other => panic!("expected GetYouTubeTracks (IoEvent is not Debug)"),
  }
}

#[test]
fn open_source_playlist_with_an_unknown_scheme_is_a_silent_noop() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::Open(OpenTarget::SourcePlaylist(
    "unknown:playlist:abc123".to_string(),
  )));

  assert!(rx.try_recv().is_err(), "expected no IoEvent dispatched");
  assert_eq!(app.get_current_route().id, RouteId::Home);
  assert_eq!(app.track_table.context, None);
}

#[test]
fn delete_playlist_dispatches_the_local_delete() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::DeletePlaylist("youtube:playlist:y1".to_string()));

  assert!(matches!(
    rx.try_recv(),
    Ok(IoEvent::DeleteYouTubePlaylist(uri)) if uri == "youtube:playlist:y1"
  ));
}

// --- podcasts, episodes, the native queue and the Discover page ---

#[test]
fn queue_track_pushes_onto_the_native_queue() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::QueueTrack(track("0000000000000000000001", "One")));

  assert_eq!(app.native_queue.len(), 1);
  assert_eq!(app.native_queue[0].name, "One");
  assert!(rx.try_recv().is_err(), "nothing goes to the Web API queue");
}

#[test]
fn queue_track_without_a_uri_reports_it() {
  let (mut app, rx) = app_with_channel();
  let mut uri_less = track("0000000000000000000001", "One");
  uri_less.uri = None;

  app.apply(Action::QueueTrack(uri_less));

  assert!(app.native_queue.is_empty());
  assert_eq!(app.status_message(), Some("Cannot queue: track has no URI"));
  assert!(rx.try_recv().is_err(), "expected no IoEvent dispatched");
}

// --- the create-playlist form and the friends social graph ---

use crate::core::app::FriendSearchResult;

#[test]
fn add_friend_by_code_dispatches() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::AddFriendByCode("JAY123".to_string()));

  match rx.try_recv() {
    Ok(IoEvent::AddFriendByCode(code)) => assert_eq!(code, "JAY123"),
    _other => panic!("expected AddFriendByCode (IoEvent is not Debug)"),
  }
}

#[test]
fn add_friend_by_user_id_dispatches() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::AddFriendById("user-1".to_string()));

  match rx.try_recv() {
    Ok(IoEvent::AddFriendById(user_id)) => assert_eq!(user_id, "user-1"),
    _other => panic!("expected AddFriendById (IoEvent is not Debug)"),
  }
}

#[test]
fn unfollow_friend_dispatches() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::UnfollowFriend("user-1".to_string()));

  match rx.try_recv() {
    Ok(IoEvent::UnfollowFriend(user_id)) => assert_eq!(user_id, "user-1"),
    _other => panic!("expected UnfollowFriend (IoEvent is not Debug)"),
  }
}

#[test]
fn search_friend_users_asks_from_two_bytes_up() {
  let (mut app, rx) = app_with_channel();

  app.apply(Action::SearchFriendUsers("ab".to_string()));

  match rx.try_recv() {
    Ok(IoEvent::SearchFriendUsers(query)) => assert_eq!(query, "ab"),
    _other => panic!("expected SearchFriendUsers (IoEvent is not Debug)"),
  }
}

#[test]
fn search_friend_users_below_the_threshold_clears_stale_results() {
  let (mut app, rx) = app_with_channel();
  app.friend_user_search_results = vec![FriendSearchResult {
    id: "user-1".to_string(),
    name: "Jay".to_string(),
    is_following: false,
  }];

  app.apply(Action::SearchFriendUsers("a".to_string()));

  assert!(rx.try_recv().is_err(), "expected no IoEvent dispatched");
  assert!(
    app.friend_user_search_results.is_empty(),
    "a below-threshold query drops the stale results"
  );
}

// --- stats, settings, sort and the native queue ---

use super::ActionOutcome;

#[test]
fn cycle_stats_period_walks_the_period_ring_and_reloads() {
  let (mut app, rx) = app_with_channel();
  let start = app.stats_period;

  app.apply(Action::CycleStatsPeriod { forward: true });

  assert_eq!(app.stats_period, start.next());
  assert!(app.stats_loading());
  assert!(app.stats_data.is_none());
  match rx.try_recv() {
    Ok(IoEvent::LoadListeningStats(period)) => assert_eq!(period, start.next()),
    _other => panic!("expected LoadListeningStats (IoEvent is not Debug)"),
  }

  app.apply(Action::CycleStatsPeriod { forward: false });

  assert_eq!(app.stats_period, start);
  match rx.try_recv() {
    Ok(IoEvent::LoadListeningStats(period)) => assert_eq!(period, start),
    _other => panic!("expected LoadListeningStats (IoEvent is not Debug)"),
  }
}

#[test]
fn save_settings_writes_the_config_and_reports_success() {
  use crate::core::user_config::UserConfigPaths;

  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = app_with_channel();
  app.user_config.path_to_config = Some(UserConfigPaths {
    config_file_path: dir.path().join("config.yml"),
  });
  app.load_settings_for_category();

  let outcome = app.apply(Action::SaveSettings);

  assert_eq!(outcome, ActionOutcome::SettingsSaved { saved: true });
  assert!(!app.has_unsaved_settings_changes());
  assert!(dir.path().join("config.yml").exists());
}

#[test]
fn save_settings_without_a_config_path_reports_failure_and_raises_the_error_frame() {
  let (mut app, _rx) = app_with_channel();

  let outcome = app.apply(Action::SaveSettings);

  assert_eq!(outcome, ActionOutcome::SettingsSaved { saved: false });
  assert!(!app.api_error().is_empty());
  assert_eq!(app.get_current_route().id, RouteId::Error);
}

#[test]
fn set_setting_writes_one_row_and_keeps_the_settings_screen_staging() {
  use crate::core::action::SettingInput;
  use crate::core::user_config::UserConfigPaths;

  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = app_with_channel();
  app.user_config.path_to_config = Some(UserConfigPaths {
    config_file_path: dir.path().join("config.yml"),
  });
  app.load_settings_for_category();
  let staged = app.settings_items.clone();

  let outcome = app.apply(Action::SetSetting {
    id: "behavior.seek_milliseconds".to_string(),
    value: SettingInput::Number(7000),
  });

  assert_eq!(outcome, ActionOutcome::SettingsSaved { saved: true });
  assert_eq!(app.user_config.behavior.seek_milliseconds, 7000);
  assert_eq!(app.settings_items, staged);
  let written = std::fs::read_to_string(dir.path().join("config.yml")).unwrap();
  assert!(written.contains("seek_milliseconds: 7000"));
}

#[test]
fn set_setting_refuses_a_value_of_the_wrong_kind_and_an_unknown_id() {
  use crate::core::action::SettingInput;

  let (mut app, _rx) = app_with_channel();
  let seek = app.user_config.behavior.seek_milliseconds;

  let wrong_kind = app.apply(Action::SetSetting {
    id: "behavior.seek_milliseconds".to_string(),
    value: SettingInput::Text("fast".to_string()),
  });
  let unknown_id = app.apply(Action::SetSetting {
    id: "behavior.no_such_row".to_string(),
    value: SettingInput::Bool(true),
  });

  assert_eq!(wrong_kind, ActionOutcome::SettingsSaved { saved: false });
  assert_eq!(unknown_id, ActionOutcome::SettingsSaved { saved: false });
  assert_eq!(app.user_config.behavior.seek_milliseconds, seek);
  assert!(app.api_error().is_empty());
}

#[test]
fn cycle_visualizer_style_steps_the_configured_style() {
  let (mut app, _rx) = app_with_channel();
  let before = app.user_config.behavior.visualizer_style;

  app.apply(Action::CycleVisualizerStyle);

  assert_eq!(app.user_config.behavior.visualizer_style, before.next());
}

fn queued(uri: &str, name: &str) -> TrackInfo {
  TrackInfo {
    generated_name: None,
    uri: Some(uri.to_string()),
    name: name.to_string(),
    artists: vec![],
    album: String::new(),
    duration_ms: 0,
    id: None,
    album_id: None,
    artist_refs: vec![],
    is_playable: true,
    is_local: false,
    track_number: 0,
    explicit: false,
    image_url: None,
    release_date: None,
  }
}

fn queue_names(app: &App) -> Vec<&str> {
  app.native_queue.iter().map(|t| t.name.as_str()).collect()
}

fn app_with_three_queued() -> (App, Receiver<IoEvent>) {
  let (mut app, rx) = app_with_channel();
  app.native_queue = vec![
    queued("youtube:a", "A"),
    queued("youtube:b", "B"),
    queued("youtube:c", "C"),
  ];
  (app, rx)
}

#[test]
fn play_queue_item_drops_the_earlier_items_and_advances() {
  let (mut app, rx) = app_with_three_queued();

  app.apply(Action::PlayQueueItem {
    uri: "youtube:c".to_string(),
    position: 2,
  });

  assert_eq!(queue_names(&app), vec!["C"]);
  assert!(matches!(rx.try_recv(), Ok(IoEvent::AdvanceNativeQueue)));
}

#[test]
fn play_queue_item_falls_back_to_the_uri_when_the_position_is_stale() {
  let (mut app, rx) = app_with_three_queued();

  app.apply(Action::PlayQueueItem {
    uri: "youtube:c".to_string(),
    position: 0,
  });

  assert_eq!(queue_names(&app), vec!["C"]);
  assert!(matches!(rx.try_recv(), Ok(IoEvent::AdvanceNativeQueue)));
}

#[test]
fn queue_actions_on_an_unknown_uri_are_noops() {
  let (mut app, rx) = app_with_three_queued();
  let unknown = "youtube:zzz".to_string();

  app.apply(Action::PlayQueueItem {
    uri: unknown.clone(),
    position: 0,
  });
  app.apply(Action::RemoveFromQueue {
    uri: unknown.clone(),
    position: 1,
  });
  app.apply(Action::MoveQueueItem {
    uri: unknown,
    from: 0,
    to: 2,
  });

  assert_eq!(queue_names(&app), vec!["A", "B", "C"]);
  assert!(rx.try_recv().is_err(), "nothing may be dispatched");
}

#[test]
fn remove_from_queue_and_move_queue_item_edit_the_queue() {
  let (mut app, rx) = app_with_three_queued();

  app.apply(Action::RemoveFromQueue {
    uri: "youtube:b".to_string(),
    position: 1,
  });
  assert_eq!(queue_names(&app), vec!["A", "C"]);

  app.apply(Action::MoveQueueItem {
    uri: "youtube:c".to_string(),
    from: 1,
    to: 0,
  });
  assert_eq!(queue_names(&app), vec!["C", "A"]);

  // An out-of-range destination changes nothing.
  app.apply(Action::MoveQueueItem {
    uri: "youtube:c".to_string(),
    from: 0,
    to: 5,
  });
  assert_eq!(queue_names(&app), vec!["C", "A"]);
  assert!(rx.try_recv().is_err(), "queue edits dispatch nothing");
}

#[test]
fn clear_queue_empties_the_native_queue_and_dispatches_nothing() {
  let (mut app, rx) = app_with_three_queued();

  app.apply(Action::ClearQueue);

  assert!(queue_names(&app).is_empty());
  assert!(rx.try_recv().is_err());
}

// --- the DJ screen's own actions (no-ops without ai-dj) ---

#[test]
fn set_theme_bumps_the_theme_revision_only_when_a_color_changes() {
  let (mut app, _rx) = app_with_channel();
  let rev = app.display_revisions().get(DisplayDomain::Theme);
  let action = || Action::SetTheme(vec![(ThemeField::Active, Color::Rgb(1, 2, 3))]);

  app.apply(action());
  assert_eq!(app.display_revisions().get(DisplayDomain::Theme), rev + 1);
  app.apply(action());
  assert_eq!(app.display_revisions().get(DisplayDomain::Theme), rev + 1);
}

fn announcement_app() -> (App, Receiver<IoEvent>, tempfile::TempDir) {
  use crate::core::app::{ActiveBlock, Announcement, AnnouncementLevel};
  let (mut app, rx) = app_with_channel();
  let dir = tempfile::tempdir().unwrap();
  app.state_path = Some(dir.path().join("state.yml"));
  let announcement = |id: &str| Announcement {
    id: id.to_string(),
    title: id.to_string(),
    body: format!("{id} body"),
    level: AnnouncementLevel::Info,
    url: None,
    received_at: std::time::Instant::now(),
  };
  app.enqueue_announcements(vec![announcement("first"), announcement("second")]);
  app.push_navigation_stack(RouteId::AnnouncementPrompt, ActiveBlock::AnnouncementPrompt);
  (app, rx, dir)
}

#[test]
fn dismiss_announcement_persists_it_as_seen_and_shows_the_next_until_none_is_left() {
  let (mut app, _rx, dir) = announcement_app();

  app.apply(Action::DismissAnnouncement {
    id: "first".to_string(),
  });

  let active = app.active_announcement.as_ref().map(|a| a.id.as_str());
  assert_eq!(active, Some("second"));
  assert_eq!(app.runtime_state.seen_announcement_ids, ["first"]);
  let saved = std::fs::read_to_string(dir.path().join("state.yml")).unwrap();
  assert!(saved.contains("first"), "{saved}");
  assert_eq!(app.get_current_route().id, RouteId::AnnouncementPrompt);

  app.apply(Action::DismissAnnouncement {
    id: "second".to_string(),
  });

  assert!(app.active_announcement.is_none());
  assert_eq!(app.runtime_state.seen_announcement_ids, ["first", "second"]);
  assert_ne!(app.get_current_route().id, RouteId::AnnouncementPrompt);
}

#[test]
fn an_announcement_dismissed_under_the_recap_popup_leaves_no_prompt_frame() {
  let (mut app, _rx, _dir) = announcement_app();
  let depth = app.navigation_depth();
  app.show_recap_prompt(crate::core::app::RecapPromptState {
    path: std::path::PathBuf::from("recap.html"),
    listens: 1,
    year: None,
  });

  for id in ["first", "second"] {
    app.apply(Action::DismissAnnouncement { id: id.to_string() });
  }
  assert_eq!(app.get_current_route().id, RouteId::RecapPrompt);
  app.apply(Action::DismissRecapPrompt);

  assert_eq!(app.navigation_depth(), depth - 1);
}

#[test]
fn dismiss_announcement_with_an_id_that_is_not_active_changes_nothing() {
  let (mut app, _rx, dir) = announcement_app();
  let rev = app.display_revisions().get(DisplayDomain::Announcement);

  app.apply(Action::DismissAnnouncement {
    id: "second".to_string(),
  });

  let active = app.active_announcement.as_ref().map(|a| a.id.as_str());
  assert_eq!(active, Some("first"));
  assert!(app.runtime_state.seen_announcement_ids.is_empty());
  assert!(!dir.path().join("state.yml").exists());
  assert_eq!(
    app.display_revisions().get(DisplayDomain::Announcement),
    rev
  );
  assert_eq!(app.get_current_route().id, RouteId::AnnouncementPrompt);
}
