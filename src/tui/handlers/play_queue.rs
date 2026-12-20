use super::common_key_events;
use crate::core::action::Action;
use crate::core::app::App;
use crate::tui::event::Key;

/// The keys the play queue screen takes before the global bindings: its letters (`a`, `c`,
/// `d`, `e`, `J`, `K`, `P`, `C`, `S`, `R`) are local to it, `+` promotes a suggestion (and
/// otherwise raises the volume), and Enter plays the row.
pub fn captures_key_before_globals(key: Key) -> bool {
  matches!(
    key,
    Key::Char(
      'a' | 'm' | 'c' | 'x' | 'd' | 'e' | 'J' | 'K' | 'P' | 'w' | 'C' | 'S' | 's' | 'R' | 'N' | '+',
    ) | Key::Enter
  )
}

pub fn handler(key: Key, app: &mut App) {
  if app.preview().is_some() {
    preview_handler(key, app);
    return;
  }
  let rows = app.play_queue_row_count();
  let cursor = app.play_queue_cursor();
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if rows > 0 {
        app.view.play_queue_cursor = (cursor + 1).min(rows - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.play_queue_cursor = cursor.saturating_sub(1);
    }
    Key::Enter if rows > 0 => app.play_queue_play_row(cursor),
    Key::Char('+') => {
      if cursor >= app.play_queue().user_len() && rows > 0 {
        app.play_queue_promote(cursor);
      } else {
        app.apply(Action::VolumeUp);
      }
    }
    Key::Char('C') => app.begin_clear_play_queue(),
    Key::Char('S') => app.begin_save_play_queue_name(),
    Key::Char('R') => app.play_queue_cycle_repeat(),
    Key::Char('s') => app.shuffle(),
    Key::Char('a' | 'm') => app.play_queue_cycle_mode(),
    Key::Char('e') => app.play_queue_cycle_engine(),
    Key::Char('c' | 'x') => app.play_queue_reroll(),
    Key::Char('N') if cursor >= app.play_queue().user_len() && rows > 0 => {
      let user_len = app.play_queue().user_len();
      let item = app
        .play_queue()
        .algo_buffer()
        .nth(cursor - user_len)
        .cloned();
      if let Some(item) = item {
        let now = std::time::Instant::now();
        let (elapsed, same) = match app.last_not_interested.as_ref() {
          Some((a, t, at)) => (
            Some(now.saturating_duration_since(*at)),
            a == &item.artist && t == &item.title,
          ),
          None => (None, false),
        };
        let outcome = app
          .not_interested
          .apply_press(&item.artist, &item.title, elapsed, same);
        app.last_not_interested = Some((item.artist.clone(), item.title.clone(), now));
        if let Some(dir) = crate::core::paths::app_state_dir() {
          let _ = app.not_interested.save(&dir.join("not_interested.json"));
        }
        app.play_queue_drop(cursor);
        let msg = match outcome {
          crate::core::not_interested::SuppressOutcome::Track => {
            format!(
              "Not interested: {} (press N again to block artist)",
              item.title
            )
          }
          crate::core::not_interested::SuppressOutcome::Artist => {
            format!("Blocked artist from suggestions: {}", item.artist)
          }
        };
        app.set_status_message(msg, 5);
      }
    }
    Key::Char('d') if rows > 0 => app.play_queue_drop(cursor),
    Key::Char('J') => app.play_queue_move(cursor, false),
    Key::Char('K') => app.play_queue_move(cursor, true),
    Key::Char('P' | 'w') if rows > 0 => app.open_save_overlay_for_play_queue_row(cursor),
    Key::Char('i') if rows > 0 => {
      let user_len = app.play_queue().user_len();
      let item = if cursor < user_len {
        app.play_queue().user_queue().nth(cursor).cloned()
      } else {
        app
          .play_queue()
          .algo_buffer()
          .nth(cursor - user_len)
          .cloned()
      };
      if let Some(item) = item {
        app.open_player_preview(crate::core::app::track_for_queue_item(&item));
      }
    }
    _ => {}
  }
}

/// The keys of a preview on the play queue screen. The play queue is not touched until Enter.
fn preview_handler(key: Key, app: &mut App) {
  let rows = app.preview().map_or(0, |preview| preview.items().len());
  let cursor = app.preview_cursor();
  match key {
    k if common_key_events::down_event(k, &app.user_config.keys) => {
      if rows > 0 {
        app.view.play_queue_cursor = (cursor + 1).min(rows - 1);
      }
    }
    k if common_key_events::up_event(k, &app.user_config.keys) => {
      app.view.play_queue_cursor = cursor.saturating_sub(1);
    }
    Key::Enter => app.commit_preview(),
    Key::Char('c') => app.preview_refetch(),
    Key::Char('e') => app.preview_cycle_engine(),
    Key::Char('d') if rows > 0 => app.preview_drop(cursor),
    Key::Char('+') => {
      app.apply(Action::VolumeUp);
    }
    _ => {}
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::app::ActiveBlock;
  use crate::core::cross_playlists::CandidateSite;
  use crate::core::engine::{AlgoMode, Origin, QueueItem};
  use crate::core::mix::MixCandidate;
  use crate::core::user_config::UserConfig;
  use crate::tui::handlers::handle_escape;
  use std::sync::mpsc::channel;

  fn item(site: CandidateSite, artist: &str, title: &str) -> QueueItem {
    QueueItem {
      site,
      uri: format!("youtube:{title}"),
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      origin: Origin::Pick,
    }
  }

  fn candidate(artist: &str, title: &str) -> MixCandidate {
    MixCandidate {
      uri: format!("youtube:{title}"),
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
    }
  }

  /// Fills `app`'s play queue with a partial-mode queue: one user pick (`1`) and a buffer of
  /// three recommendations (`2`, `3` from YouTube Music, `4` from SoundCloud).
  fn set_up_algo_rows(app: &mut App) {
    app
      .play_queue_mut()
      .enqueue(item(CandidateSite::YouTube, "a", "1"));
    let request = app
      .play_queue_mut()
      .refill_request()
      .expect("one pick left, so the buffer is due");
    app.play_queue_mut().accept_refill(
      request.generation,
      vec![
        (
          CandidateSite::YouTube,
          "YTM Up Next".into(),
          vec![candidate("b", "2"), candidate("c", "3")],
        ),
        (
          CandidateSite::SoundCloud,
          "SC Related".into(),
          vec![candidate("d", "4")],
        ),
      ],
    );
  }

  /// What the screen would play: the mode, the track playing, and both parts of the queue.
  fn queue_titles(app: &App) -> Vec<String> {
    let queue = app.play_queue();
    let mut titles = vec![queue.mode().label().to_string()];
    titles.extend(queue.now_playing().map(|item| item.title.clone()));
    titles.extend(queue.user_queue().map(|item| item.title.clone()));
    titles.extend(queue.algo_buffer().map(|item| item.title.clone()));
    titles
  }

  #[test]
  fn the_screen_keys_are_captured_before_the_globals() {
    assert!(captures_key_before_globals(Key::Char('d')));
    assert!(captures_key_before_globals(Key::Enter));
    assert!(!captures_key_before_globals(Key::Char('j')));
  }

  #[test]
  fn d_on_an_algo_row_drops_it_and_asks_for_a_refill() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    set_up_algo_rows(&mut app);
    app.view.play_queue_cursor = 1; // row 0 is the user pick, row 1 the first recommendation
    handler(Key::Char('d'), &mut app);
    assert_eq!(app.play_queue().algo_len(), 2);
    assert!(app.play_queue().refill_pending(), "the buffer is topped up");
  }

  #[test]
  fn esc_in_a_preview_leaves_the_play_queue_unchanged() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    set_up_algo_rows(&mut app);
    let before = queue_titles(&app);
    app.install_preview(
      "Deep Focus",
      "YTM Focus Mix",
      None,
      vec![
        item(CandidateSite::YouTube, "x", "8"),
        item(CandidateSite::SoundCloud, "y", "9"),
      ],
    );
    handler(Key::Char('d'), &mut app);
    handle_escape(&mut app);
    assert!(app.preview().is_none());
    assert!(app.get_current_route().active_block != ActiveBlock::PlayQueue);
    assert_eq!(queue_titles(&app), before);
  }

  #[test]
  fn enter_in_a_preview_commits_it_and_starts_the_queue() {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    set_up_algo_rows(&mut app);
    while rx.try_recv().is_ok() {}
    let before = queue_titles(&app);
    app.install_preview(
      "Deep Focus",
      "YTM Focus Mix",
      None,
      vec![
        item(CandidateSite::YouTube, "x", "8"),
        item(CandidateSite::SoundCloud, "y", "9"),
      ],
    );
    assert_eq!(
      queue_titles(&app),
      before,
      "the preview does not touch the queue"
    );
    handler(Key::Enter, &mut app);
    assert!(app.preview().is_none());
    assert_eq!(app.play_queue().mode(), AlgoMode::Total);
    assert_eq!(
      app
        .play_queue()
        .user_queue()
        .next()
        .map(|item| item.title.as_str()),
      Some("8")
    );
    assert!(rx.try_recv().is_ok(), "Enter starts the playback");
  }

  /// Three picks (`1`, `2`, `3`) and one suggestion (`4`), with the cursor on the first pick.
  /// The suggestion is fetched after the first pick, while the buffer is due.
  fn app_with_three_picks_and_a_suggestion() -> (
    App,
    std::sync::mpsc::Receiver<crate::infra::network::IoEvent>,
  ) {
    let (tx, rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.play_queue_mut().set_mode(AlgoMode::Partial);
    app
      .play_queue_mut()
      .enqueue(item(CandidateSite::YouTube, "a", "1"));
    let request = app.play_queue_mut().refill_request().unwrap();
    app.play_queue_mut().accept_refill(
      request.generation,
      vec![(
        CandidateSite::YouTube,
        "YTM Up Next".into(),
        vec![candidate("d", "4")],
      )],
    );
    app
      .play_queue_mut()
      .enqueue(item(CandidateSite::YouTube, "a", "2"));
    app
      .play_queue_mut()
      .enqueue(item(CandidateSite::YouTube, "a", "3"));
    while rx.try_recv().is_ok() {}
    (app, rx)
  }

  #[test]
  fn enter_on_a_pick_plays_it_now_and_drops_the_picks_before_it() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    app.view.play_queue_cursor = 1;
    handler(Key::Enter, &mut app);
    let titles: Vec<String> = app
      .play_queue()
      .user_queue()
      .map(|item| item.title.clone())
      .collect();
    assert_eq!(titles, vec!["2", "3"]);
  }

  #[test]
  fn enter_on_a_suggestion_plays_it_and_drops_all_the_picks() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    app.view.play_queue_cursor = 3;
    handler(Key::Enter, &mut app);
    assert_eq!(app.play_queue().user_len(), 0);
    assert_eq!(
      app.play_queue().algo_len(),
      1,
      "the suggestion leaves the buffer when playback takes it"
    );
  }

  #[test]
  fn plus_on_a_suggestion_promotes_it_to_the_end_of_the_user_queue() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    app.view.play_queue_cursor = 3;
    handler(Key::Char('+'), &mut app);
    assert_eq!(app.play_queue().user_len(), 4);
    assert_eq!(
      app
        .play_queue()
        .user_queue()
        .last()
        .map(|i| i.title.as_str()),
      Some("4")
    );
    assert_eq!(app.play_queue().algo_len(), 0);
  }

  #[test]
  fn plus_on_a_pick_leaves_the_queue_alone() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    handler(Key::Char('+'), &mut app);
    assert_eq!(app.play_queue().user_len(), 3);
  }

  #[test]
  fn capital_c_confirms_before_clearing_the_picks() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    handler(Key::Char('C'), &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(crate::core::app::DialogContext::ClearPlayQueueConfirm)
    );
    crate::tui::handlers::dialog::handler(Key::Char('n'), &mut app);
    assert_eq!(app.play_queue().user_len(), 3, "n keeps the picks");
    handler(Key::Char('C'), &mut app);
    crate::tui::handlers::dialog::handler(Key::Char('y'), &mut app);
    assert_eq!(app.play_queue().user_len(), 0, "y clears them");
    assert_eq!(app.play_queue().algo_len(), 1, "the suggestions stay");
  }

  #[test]
  fn capital_r_cycles_the_repeat_state_of_the_queue() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    handler(Key::Char('R'), &mut app);
    assert_eq!(
      app.play_queue().repeat(),
      crate::core::engine::PlayRepeat::List
    );
    handler(Key::Char('R'), &mut app);
    assert_eq!(
      app.play_queue().repeat(),
      crate::core::engine::PlayRepeat::Track
    );
    handler(Key::Char('R'), &mut app);
    assert_eq!(
      app.play_queue().repeat(),
      crate::core::engine::PlayRepeat::Off
    );
  }

  #[test]
  fn capital_s_asks_for_a_name_and_then_whether_to_keep_the_suggestions() {
    let dir = tempfile::tempdir().unwrap();
    crate::core::cross_playlists::store::set_test_path(dir.path().join("cross.yml"));
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    handler(Key::Char('S'), &mut app);
    assert_eq!(
      app.view.input_context,
      crate::core::app::InputContext::SaveQueueName
    );
    for c in "Road".chars() {
      app.view.input.push(c);
    }
    crate::tui::handlers::input::handler(Key::Enter, &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(crate::core::app::DialogContext::SavePlayQueueConfirm)
    );
    crate::tui::handlers::dialog::handler(Key::Char('n'), &mut app);
    let file = crate::core::cross_playlists::store::load(&dir.path().join("cross.yml")).unwrap();
    assert_eq!(
      file.playlist("Road").map(|list| list.entries.len()),
      Some(3)
    );
  }

  #[test]
  fn capital_m_and_e_change_the_queue_from_any_screen_that_does_not_use_them() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    app.switch_view(crate::core::app::View::Player);
    let mode = app.play_queue().mode();
    crate::tui::handlers::handle_app(Key::Char('M'), &mut app);
    assert_ne!(app.play_queue().mode(), mode, "M cycles the mode");
    let engine = app.play_queue().engine();
    crate::tui::handlers::handle_app(Key::Char('e'), &mut app);
    assert_ne!(app.play_queue().engine(), engine, "e cycles the engine");
  }

  #[test]
  fn escape_in_the_save_name_prompt_saves_nothing() {
    let (mut app, _rx) = app_with_three_picks_and_a_suggestion();
    handler(Key::Char('S'), &mut app);
    crate::tui::handlers::input::handler(Key::Esc, &mut app);
    assert_eq!(app.get_current_route().active_block, ActiveBlock::PlayQueue);
  }
}
