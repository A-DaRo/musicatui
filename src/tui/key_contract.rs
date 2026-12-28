//! Every key a view advertises, pressed through the same path a key takes at runtime
//! (`runner::dispatch_key`, then `handle_app`, the global bindings and the view's handler). The
//! handler tests of each view call the view's handler directly, so they cannot see a global
//! binding that takes the key first; these tests can. Each case asserts the effect the view's
//! hint line promises, not only that something happened.

use crate::core::app::{ActiveBlock, App, RouteId, SearchCollection, SearchSite, View};
use crate::core::cross_playlists::{store, CrossEntry, CrossFile};
use crate::core::plugin_api::TrackInfo;
use crate::core::user_config::UserConfig;
use crate::infra::network::IoEvent;
use crate::tui::event::Key;
use crate::tui::runner::dispatch_key;
use std::sync::mpsc::{channel, Receiver};

fn press(app: &mut App, key: Key) {
  dispatch_key(key, app);
}

fn track(site: &str, name: &str) -> TrackInfo {
  let uri = match site {
    "sc" => format!("soundcloud:track:{name}"),
    "bc" => format!("bandcamp:https://band.bandcamp.com/track/{name}"),
    _ => format!("youtube:{name}"),
  };
  TrackInfo {
    generated_name: None,
    uri: Some(uri),
    name: name.to_string(),
    artists: vec!["Artist".to_string()],
    album: String::new(),
    duration_ms: 180_000,
    id: Some(name.to_string()),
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

/// A config whose web pages open with `true`, so `o` never starts a browser.
fn config() -> UserConfig {
  let mut config = UserConfig::new();
  config.behavior.web_open = crate::core::user_config::WebOpen::Custom;
  config.behavior.web_open_command = "true".to_string();
  config.behavior.volume_follows_system = false;
  config
}

/// A playlist file with "Inbox" (One, Two) and "Late" (Three), private to this test's thread.
fn playlists_file(dir: &tempfile::TempDir) {
  let entry = |title: &str| CrossEntry {
    artist: "Artist".into(),
    title: title.into(),
    duration_ms: Some(200_000),
    added: "2026-12-14T10:00:00Z".into(),
    candidates: crate::core::cross_playlists::Candidates {
      youtube: Some(crate::core::cross_playlists::Candidate {
        uri: format!("youtube:{title}"),
        verified: true,
        streamable: None,
        evidence: None,
      }),
      ..Default::default()
    },
    local_path: None,
  };
  let path = dir.path().join("cross_playlists.yml");
  let mut file = CrossFile::default();
  file.playlist_or_create("Inbox").entries = vec![entry("One"), entry("Two")];
  file.playlist_or_create("Late").entries = vec![entry("Three")];
  store::save(&path, &file).unwrap();
  store::set_test_path(path);
}

/// The Search view with two YouTube results and one SoundCloud result, the YouTube box focused
/// on its first row. A playlist file is in place for the keys that write one.
fn search_app(dir: &tempfile::TempDir) -> (App, Receiver<IoEvent>) {
  playlists_file(dir);
  let (tx, rx) = channel();
  let mut app = App::new(tx, config());
  // The source a real profile uses; the test default (Local Files) has a catalog of its own and no
  // combined search.
  app.active_source = crate::core::source::Source::YouTube;
  app.refresh_home_playlists();
  app.start_multi_source_search("kygo".to_string());
  app.set_multi_source_results(
    1,
    SearchSite::YouTubeMusic,
    Ok(vec![track("yt", "first"), track("yt", "second")]),
  );
  app.set_multi_source_results(1, SearchSite::SoundCloud, Ok(vec![track("sc", "third")]));
  app.switch_view(View::Search);
  app.view.multi_search_focus = SearchSite::YouTubeMusic.index();
  app.view.multi_search_cursor[SearchSite::YouTubeMusic.index()] = Some(0);
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::SearchResultBlock
  );
  while rx.try_recv().is_ok() {}
  (app, rx)
}

fn bandcamp_album() -> SearchCollection {
  SearchCollection {
    site: SearchSite::Bandcamp,
    title: "Album".to_string(),
    artist: "Band".to_string(),
    track_count: Some(2),
    url: "https://band.bandcamp.com/album/album".to_string(),
  }
}

/// The Search view focused on a Bandcamp album row.
fn collection_row_app(dir: &tempfile::TempDir) -> (App, Receiver<IoEvent>) {
  let (mut app, rx) = search_app(dir);
  app.set_multi_source_answer(
    1,
    SearchSite::Bandcamp,
    Ok((vec![], vec![bandcamp_album()])),
  );
  app.view.multi_search_focus = SearchSite::Bandcamp.index();
  app.view.multi_search_cursor[SearchSite::Bandcamp.index()] = Some(0);
  (app, rx)
}

/// The Album/set detail open on two loaded tracks.
fn collection_detail_app(dir: &tempfile::TempDir) -> (App, Receiver<IoEvent>) {
  let (mut app, rx) = search_app(dir);
  app.open_search_collection(bandcamp_album());
  let generation = app.latest_collection_request();
  app.set_collection_tracks(generation, Ok(vec![track("bc", "one"), track("bc", "two")]));
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::SearchCollection
  );
  while rx.try_recv().is_ok() {}
  (app, rx)
}

fn status(app: &App) -> String {
  app.status_message().unwrap_or_default().to_string()
}

// ---- Search: a track row ---------------------------------------------------------------------

#[test]
fn search_enter_plays_the_track() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, rx) = search_app(&dir);
  press(&mut app, Key::Enter);
  assert_eq!(
    app
      .play_queue()
      .now_playing()
      .map(|item| item.title.as_str()),
    Some("first")
  );
  assert!(rx.try_recv().is_ok(), "Enter starts the playback");
}

#[test]
fn search_a_queues_the_track() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('a'));
  assert_eq!(app.play_queue().user_len(), 1, "status: {}", status(&app));
}

#[test]
fn search_i_previews_the_track_in_the_player() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('i'));
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Player);
  assert_eq!(app.player_preview().map(|t| t.name.as_str()), Some("first"));
}

#[test]
fn search_capital_i_adds_the_track_to_the_inbox() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('I'));
  let file = store::load(&dir.path().join("cross_playlists.yml")).unwrap();
  let inbox = file.playlists.iter().find(|p| p.name == "Inbox").unwrap();
  assert!(
    inbox.entries.iter().any(|entry| entry.title == "first"),
    "status: {}",
    status(&app)
  );
}

#[cfg(feature = "youtube")]
#[test]
fn search_v_asks_for_the_sample() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('v'));
  // Tests run without mpv, so the sample answers that it needs mpv: proof the sample key ran.
  assert_eq!(status(&app), app.strings().screens.player_sample_needs_mpv);
}

#[cfg(feature = "youtube")]
#[test]
fn search_o_opens_the_web_page() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('o'));
  assert_eq!(app.web_opens_pending(), 1, "status: {}", status(&app));
}

#[test]
fn search_w_opens_the_playlist_picker() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('w'));
  assert!(app.save_overlay().is_some(), "status: {}", status(&app));
}

#[test]
fn search_w_opens_the_playlist_picker_on_a_soundcloud_track() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  app.view.multi_search_focus = SearchSite::SoundCloud.index();
  app.view.multi_search_cursor[SearchSite::SoundCloud.index()] = Some(0);
  press(&mut app, Key::Char('w'));
  assert!(app.save_overlay().is_some(), "status: {}", status(&app));
}

#[test]
fn search_capital_p_opens_the_playlist_picker() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('P'));
  assert!(app.save_overlay().is_some(), "status: {}", status(&app));
}

#[test]
fn search_m_opens_the_link_overlay() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Char('m'));
  assert!(app.link_overlay().is_some(), "status: {}", status(&app));
}

#[test]
fn search_j_and_k_move_in_the_box() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  let youtube = SearchSite::YouTubeMusic.index();
  press(&mut app, Key::Char('j'));
  assert_eq!(app.view.multi_search_cursor[youtube], Some(1));
  press(&mut app, Key::Char('k'));
  assert_eq!(app.view.multi_search_cursor[youtube], Some(0));
}

#[test]
fn search_tab_l_and_h_move_between_boxes() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  let start = app.view.multi_search_focus;
  press(&mut app, Key::Tab);
  assert_ne!(app.view.multi_search_focus, start);
  press(&mut app, Key::Char('h'));
  assert_eq!(app.view.multi_search_focus, start);
  press(&mut app, Key::Char('l'));
  assert_ne!(app.view.multi_search_focus, start);
}

#[test]
fn search_esc_returns_home() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = search_app(&dir);
  press(&mut app, Key::Esc);
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Home);
}

// ---- Search: an album or set row -----------------------------------------------------------

#[test]
fn search_enter_on_an_album_opens_it() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = collection_row_app(&dir);
  press(&mut app, Key::Enter);
  assert_eq!(app.get_current_route().id, RouteId::SearchCollection);
}

#[test]
fn search_a_and_capital_a_on_an_album_load_it_for_the_queue() {
  for key in [Key::Char('a'), Key::Char('A')] {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _rx) = collection_row_app(&dir);
    press(&mut app, key);
    assert_eq!(
      status(&app),
      "Loading Album",
      "{key:?} loads the album for the queue"
    );
  }
}

// ---- The Album/set detail ------------------------------------------------------------------

#[test]
fn detail_enter_plays_the_track() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = collection_detail_app(&dir);
  press(&mut app, Key::Enter);
  assert!(
    app.play_queue().now_playing().is_some(),
    "status: {}",
    status(&app)
  );
}

#[test]
fn detail_a_queues_one_track_and_capital_a_queues_all() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = collection_detail_app(&dir);
  press(&mut app, Key::Char('a'));
  assert_eq!(app.play_queue().user_len(), 1, "status: {}", status(&app));
  press(&mut app, Key::Char('A'));
  assert_eq!(app.play_queue().user_len(), 3, "status: {}", status(&app));
}

#[test]
fn detail_w_and_capital_p_open_the_playlist_picker() {
  for key in [Key::Char('w'), Key::Char('P')] {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _rx) = collection_detail_app(&dir);
    press(&mut app, key);
    assert!(
      app.save_overlay().is_some(),
      "{key:?}: status {}",
      status(&app)
    );
  }
}

#[test]
fn detail_esc_returns_to_the_results() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = collection_detail_app(&dir);
  press(&mut app, Key::Esc);
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::SearchResultBlock
  );
}

// ---- Keys that work from every view --------------------------------------------------------

/// The app on each of the five views, with search results so Search shows its boxes.
fn on_each_view(dir: &tempfile::TempDir) -> Vec<(View, App)> {
  View::ALL
    .iter()
    .map(|view| {
      let (mut app, _rx) = search_app(dir);
      app.switch_view(*view);
      (*view, app)
    })
    .collect()
}

#[test]
fn capital_r_cycles_the_repeat_on_every_view() {
  let dir = tempfile::tempdir().unwrap();
  for (view, mut app) in on_each_view(&dir) {
    let before = app.play_queue().repeat();
    press(&mut app, Key::Char('R'));
    assert_ne!(
      app.play_queue().repeat(),
      before,
      "{view:?}: status {}",
      status(&app)
    );
  }
}

#[test]
fn capital_m_cycles_the_mode_on_every_view_but_playlists() {
  let dir = tempfile::tempdir().unwrap();
  for (view, mut app) in on_each_view(&dir) {
    if view == View::Playlists {
      continue;
    }
    let before = app.play_queue().mode();
    press(&mut app, Key::Char('M'));
    assert_ne!(
      app.play_queue().mode(),
      before,
      "{view:?}: status {}",
      status(&app)
    );
  }
}

#[test]
fn e_cycles_the_engine_on_every_view() {
  let dir = tempfile::tempdir().unwrap();
  for (view, mut app) in on_each_view(&dir) {
    let before = app.play_queue().engine();
    press(&mut app, Key::Char('e'));
    assert_ne!(
      app.play_queue().engine(),
      before,
      "{view:?}: status {}",
      status(&app)
    );
  }
}

#[test]
fn the_digits_switch_views_from_every_view() {
  let dir = tempfile::tempdir().unwrap();
  let blocks = [
    ('1', ActiveBlock::Home),
    ('2', ActiveBlock::SearchResultBlock),
    ('3', ActiveBlock::PlayQueue),
    ('4', ActiveBlock::Player),
    ('5', ActiveBlock::Playlists),
  ];
  for (view, mut app) in on_each_view(&dir) {
    for (digit, block) in blocks {
      press(&mut app, Key::Char(digit));
      assert_eq!(
        app.get_current_route().active_block,
        block,
        "{view:?} then {digit}"
      );
    }
  }
}

#[test]
fn slash_opens_the_search_field_from_every_view() {
  let dir = tempfile::tempdir().unwrap();
  for (view, mut app) in on_each_view(&dir) {
    press(&mut app, Key::Char('/'));
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Input,
      "{view:?}"
    );
  }
}

#[test]
fn ctrl_h_opens_the_keys_page_from_every_view() {
  let dir = tempfile::tempdir().unwrap();
  for (view, mut app) in on_each_view(&dir) {
    press(&mut app, Key::Ctrl('h'));
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::HelpMenu,
      "{view:?}"
    );
  }
}

// ---- `w` adds the track under the cursor to a playlist, on every view that shows one --------

/// The Queue view with two queued picks, the cursor on the first.
fn queue_app(dir: &tempfile::TempDir) -> (App, Receiver<IoEvent>) {
  let (mut app, rx) = search_app(dir);
  press(&mut app, Key::Char('a'));
  press(&mut app, Key::Char('j'));
  press(&mut app, Key::Char('a'));
  assert_eq!(app.play_queue().user_len(), 2, "status: {}", status(&app));
  press(&mut app, Key::Char('3'));
  assert_eq!(app.get_current_route().active_block, ActiveBlock::PlayQueue);
  (app, rx)
}

/// The detail of the "Inbox" playlist (One, Two), opened from the Playlists view.
fn detail_app(dir: &tempfile::TempDir) -> (App, Receiver<IoEvent>) {
  let (mut app, rx) = search_app(dir);
  press(&mut app, Key::Char('5'));
  app.view.home_cursor[crate::tui::ui::home::PLAYLISTS_PANE] = 0;
  press(&mut app, Key::Char('i'));
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::PlaylistDetail
  );
  (app, rx)
}

#[test]
fn w_opens_the_playlist_picker_on_every_view_with_a_track() {
  let dir = tempfile::tempdir().unwrap();
  let cases: Vec<(&str, App)> = vec![
    ("Home, recently played", {
      let (mut app, _rx) = search_app(&dir);
      app.set_home_listens(vec![crate::core::app::listen_for_tests(
        "Song",
        "Artist",
        Some("youtube:abc"),
      )]);
      press(&mut app, Key::Char('1'));
      app.view.home_card = crate::tui::ui::home::RECENT_CARD;
      app
    }),
    ("Queue", queue_app(&dir).0),
    ("Player, preview", {
      let (mut app, _rx) = search_app(&dir);
      press(&mut app, Key::Char('i'));
      app
    }),
    ("Playlist detail", detail_app(&dir).0),
    ("Album detail", collection_detail_app(&dir).0),
  ];
  for (name, mut app) in cases {
    press(&mut app, Key::Char('w'));
    assert!(
      app.save_overlay().is_some(),
      "{name}: status {}",
      status(&app)
    );
  }
}

// ---- Queue --------------------------------------------------------------------------------

#[test]
fn queue_keys_reach_the_queue() {
  let dir = tempfile::tempdir().unwrap();

  let (mut app, _rx) = queue_app(&dir);
  press(&mut app, Key::Char('J'));
  let titles: Vec<String> = app
    .play_queue()
    .user_queue()
    .map(|i| i.title.clone())
    .collect();
  assert_eq!(titles, ["second", "first"], "J moves the row down");
  press(&mut app, Key::Char('K'));
  let titles: Vec<String> = app
    .play_queue()
    .user_queue()
    .map(|i| i.title.clone())
    .collect();
  assert_eq!(titles, ["first", "second"], "K moves it back up");

  press(&mut app, Key::Char('d'));
  assert_eq!(app.play_queue().user_len(), 1, "d drops the row");

  let (mut app, rx) = queue_app(&dir);
  while rx.try_recv().is_ok() {}
  press(&mut app, Key::Enter);
  assert!(rx.try_recv().is_ok(), "Enter starts the row");

  let (mut app, _rx) = queue_app(&dir);
  press(&mut app, Key::Char('i'));
  assert!(app.player_preview().is_some(), "i previews the row");

  let (mut app, _rx) = queue_app(&dir);
  let mode = app.play_queue().mode();
  press(&mut app, Key::Char('a'));
  assert_ne!(app.play_queue().mode(), mode, "a cycles the mode");

  let (mut app, _rx) = queue_app(&dir);
  press(&mut app, Key::Char('C'));
  press(&mut app, Key::Char('y'));
  assert_eq!(
    app.play_queue().user_len(),
    0,
    "C then y clears: {}",
    status(&app)
  );
}

// ---- Player -------------------------------------------------------------------------------

#[cfg(feature = "youtube")]
#[test]
fn player_preview_keys_reach_the_preview() {
  let dir = tempfile::tempdir().unwrap();
  let preview = |dir: &tempfile::TempDir| {
    let (mut app, rx) = search_app(dir);
    press(&mut app, Key::Char('i'));
    assert!(app.player_preview().is_some());
    (app, rx)
  };

  let (mut app, _rx) = preview(&dir);
  press(&mut app, Key::Enter);
  assert!(
    app.play_queue().now_playing().is_some(),
    "Enter plays the preview"
  );

  let (mut app, _rx) = preview(&dir);
  press(&mut app, Key::Char('a'));
  assert_eq!(app.play_queue().user_len(), 1, "a queues: {}", status(&app));

  let (mut app, _rx) = preview(&dir);
  press(&mut app, Key::Char('o'));
  assert_eq!(
    app.web_opens_pending(),
    1,
    "o opens the page: {}",
    status(&app)
  );

  let (mut app, _rx) = preview(&dir);
  press(&mut app, Key::Char('v'));
  assert_eq!(
    status(&app),
    app.strings().screens.player_sample_needs_mpv,
    "v samples"
  );

  let (mut app, _rx) = preview(&dir);
  press(&mut app, Key::Char('f'));
  assert!(
    app.player_find().is_some(),
    "f opens the find chooser: {}",
    status(&app)
  );
}

/// The Player previewing "One", which has a YouTube and a SoundCloud copy in the Inbox.
#[cfg(feature = "youtube")]
fn copies_app(dir: &tempfile::TempDir) -> (App, Receiver<IoEvent>) {
  let (mut app, rx) = search_app(dir);
  let path = store::default_path().unwrap();
  store::update(&path, |file| {
    let entry = &mut file.playlist_or_create("Inbox").entries[0];
    entry.candidates.youtube.as_mut().unwrap().uri = "youtube:abcdefghijk".into();
    let page = "https://soundcloud.com/artist/wrong";
    entry.candidates.soundcloud = Some(crate::core::cross_playlists::Candidate {
      uri: crate::infra::youtube::site::Site::SoundCloud.page_uri(page)?,
      verified: false,
      streamable: None,
      evidence: None,
    });
    Ok(())
  })
  .unwrap();
  app.reload_home_playlists();
  app.refresh_cross_file_cache();
  let mut one = track("yt", "One");
  one.uri = Some("youtube:abcdefghijk".into());
  one.artists = vec!["Artist".into()];
  app.open_player_preview(one);
  while rx.try_recv().is_ok() {}
  (app, rx)
}

#[cfg(feature = "youtube")]
fn inbox_candidates() -> crate::core::cross_playlists::Candidates {
  let file = store::load(&store::default_path().unwrap()).unwrap();
  file.playlist("Inbox").unwrap().entries[0]
    .candidates
    .clone()
}

#[cfg(feature = "youtube")]
#[test]
fn player_tab_and_arrows_choose_a_copy_and_enter_plays_and_remembers_it() {
  use crate::core::cross_playlists::CandidateSite;
  let dir = tempfile::tempdir().unwrap();
  let (mut app, rx) = copies_app(&dir);
  let focus = |app: &App| app.player_copy_focus().map(|(site, _)| site);
  press(&mut app, Key::Tab);
  assert_eq!(
    focus(&app),
    Some(CandidateSite::YouTube),
    "on the current copy"
  );
  press(&mut app, Key::Right);
  assert_eq!(
    focus(&app),
    Some(CandidateSite::YouTube),
    "stops at the end"
  );
  press(&mut app, Key::Left);
  assert_eq!(focus(&app), Some(CandidateSite::SoundCloud));

  press(&mut app, Key::Char('o'));
  assert_eq!(app.web_opens_pending(), 1, "o opens: {}", status(&app));
  assert_eq!(inbox_candidates().preferred, None, "o keeps the choice");

  press(&mut app, Key::Enter);
  assert_eq!(
    inbox_candidates().preferred,
    Some(CandidateSite::SoundCloud)
  );
  let now = app.play_queue().now_playing().expect("it plays");
  assert_eq!(now.site, CandidateSite::SoundCloud);
  assert!(
    std::iter::from_fn(|| rx.try_recv().ok()).any(|event| matches!(
      event,
      IoEvent::StartPlayback(None, Some(uris), _) if uris[0].starts_with("soundcloud:")
    )),
    "{}",
    status(&app)
  );

  press(&mut app, Key::Esc);
  assert_eq!(focus(&app), None, "Esc leaves the row");
  assert!(app.player_preview().is_some(), "but not the view");
}

#[cfg(feature = "youtube")]
#[test]
fn player_x_unlinks_a_copy_only_after_y() {
  let dir = tempfile::tempdir().unwrap();
  let (mut app, _rx) = copies_app(&dir);
  press(&mut app, Key::Tab);
  press(&mut app, Key::Left);
  press(&mut app, Key::Char('x'));
  assert!(matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(_)
  ));
  press(&mut app, Key::Char('n'));
  assert!(inbox_candidates().soundcloud.is_some(), "n keeps it");
  assert_eq!(app.get_current_route().active_block, ActiveBlock::Player);

  press(&mut app, Key::Char('x'));
  press(&mut app, Key::Char('y'));
  let left = inbox_candidates();
  assert!(left.soundcloud.is_none(), "{}", status(&app));
  assert_eq!(left.rejected.len(), 1);
  assert_eq!(app.player_copies().len(), 1);

  press(&mut app, Key::Char('x'));
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::Player,
    "the only copy cannot go: {}",
    status(&app)
  );
}

// ---- Playlists and the playlist detail ----------------------------------------------------

#[test]
fn playlists_keys_reach_the_playlists_view() {
  let dir = tempfile::tempdir().unwrap();
  let playlists = |dir: &tempfile::TempDir| {
    let (mut app, rx) = search_app(dir);
    press(&mut app, Key::Char('5'));
    app.view.home_cursor[crate::tui::ui::home::PLAYLISTS_PANE] = 0;
    (app, rx)
  };

  let (mut app, _rx) = playlists(&dir);
  press(&mut app, Key::Enter);
  assert!(
    app.play_queue().now_playing().is_some() || !status(&app).is_empty(),
    "Enter plays"
  );

  for (key, block) in [
    (Key::Char('i'), ActiveBlock::PlaylistDetail),
    (Key::Char('l'), ActiveBlock::PlaylistDetail),
    (Key::Char('c'), ActiveBlock::Input),
    (Key::Char('E'), ActiveBlock::Input),
    (Key::Char('I'), ActiveBlock::Input),
  ] {
    let (mut app, _rx) = playlists(&dir);
    press(&mut app, key);
    assert_eq!(
      app.get_current_route().active_block,
      block,
      "{key:?}: {}",
      status(&app)
    );
  }

  let (mut app, _rx) = playlists(&dir);
  press(&mut app, Key::Char('D'));
  assert!(
    matches!(app.get_current_route().active_block, ActiveBlock::Dialog(_)),
    "D asks first: {}",
    status(&app)
  );
}

#[test]
fn detail_keys_reach_the_playlist_detail() {
  let dir = tempfile::tempdir().unwrap();
  let entries = |app: &App| -> Vec<String> {
    app
      .playlist_detail()
      .map(|detail| detail.entries.iter().map(|e| e.title.clone()).collect())
      .unwrap_or_default()
  };

  let (mut app, _rx) = detail_app(&dir);
  press(&mut app, Key::Char('J'));
  assert_eq!(
    entries(&app),
    ["Two", "One"],
    "J moves the entry down: {}",
    status(&app)
  );
  press(&mut app, Key::Char('K'));
  assert_eq!(entries(&app), ["One", "Two"], "K moves it back up");

  let (mut app, _rx) = detail_app(&dir);
  press(&mut app, Key::Char('a'));
  assert_eq!(app.play_queue().user_len(), 1, "a queues: {}", status(&app));

  let (mut app, _rx) = detail_app(&dir);
  press(&mut app, Key::Char('d'));
  assert!(
    matches!(app.get_current_route().active_block, ActiveBlock::Dialog(_)),
    "d asks first: {}",
    status(&app)
  );

  let (mut app, _rx) = detail_app(&dir);
  press(&mut app, Key::Char('D'));
  assert!(
    matches!(app.get_current_route().active_block, ActiveBlock::Dialog(_)),
    "D asks first: {}",
    status(&app)
  );

  let (mut app, _rx) = detail_app(&dir);
  press(&mut app, Key::Char('i'));
  assert!(
    app.player_preview().is_some(),
    "i previews: {}",
    status(&app)
  );

  let (mut app, _rx) = detail_app(&dir);
  press(&mut app, Key::Esc);
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::Playlists,
    "Esc goes back"
  );
}
