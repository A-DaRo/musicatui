//! The hand-over between the play queue and the playback (whether the queue has a track to
//! play next, and the refill that keeps the recommenders' buffer ahead of it), the play queue
//! screen's own actions (mode, engine, reroll, drop, move and save), and the preview that shows
//! a mix's or playlist's opening before Enter commits it.

use super::*;
use crate::core::engine::{AlgoMode, Engine, Preview, PreviewKind, QueueItem, PREVIEW_RANGE};

impl App {
  /// Whether the play queue can hand the playback a track. Zero mode plays the user queue only;
  /// partial mode also plays the buffer; total mode (a mix) always has a track, since it refills
  /// itself.
  pub(crate) fn play_queue_has_next(&self) -> bool {
    let queue = &self.play_queue;
    if queue.repeat_track_replays() {
      return true;
    }
    match queue.mode() {
      AlgoMode::Zero => queue.user_len() > 0 || queue.list_repeats(),
      AlgoMode::Partial => queue.user_len() > 0 || queue.algo_len() > 0,
      AlgoMode::Total => true,
    }
  }

  /// Dispatches the play queue's refill when one is due. The answer comes back through
  /// [`IoEvent::RefillPlayQueue`]; the queue's generation guard drops it if the queue changed.
  pub(crate) fn request_play_queue_refill(&mut self) {
    if let Some(request) = self.play_queue.refill_request() {
      self.dispatch(IoEvent::RefillPlayQueue(request));
    }
    let seeds = self.play_queue.seed_requests();
    if !seeds.is_empty() {
      self.dispatch_without_spinner(IoEvent::FetchSeedSuggestions(seeds));
    }
  }

  /// The rows the play queue screen's cursor moves over: the user queue, then the algo buffer.
  pub(crate) fn play_queue_row_count(&self) -> usize {
    self.play_queue.user_len() + self.play_queue.algo_len()
  }

  /// The cursor, kept inside the rows that exist.
  pub(crate) fn play_queue_cursor(&self) -> usize {
    self
      .view
      .play_queue_cursor
      .min(self.play_queue_row_count().saturating_sub(1))
  }

  /// `a` on the play queue screen: the next mode the queue allows (Partial and Zero for a
  /// playlist or picks; a mix always runs in Total). Mode changes rebuild the suggestions.
  pub(crate) fn play_queue_cycle_mode(&mut self) {
    if !self.play_queue.mode_can_change() {
      self.set_status_message("A mix always runs in Total", 3);
      return;
    }
    let mode = self.play_queue.cycle_mode();
    self.set_status_message(format!("Mode: {}", mode.label()), 3);
    self.request_play_queue_refill();
  }

  /// `e` on the play queue screen: the next engine. Changes rebuild the buffer.
  pub(crate) fn play_queue_cycle_engine(&mut self) {
    let engine = self.play_queue.cycle_engine();
    self.set_status_message(format!("Engine: {}", engine.label()), 3);
    self.request_play_queue_refill();
  }

  /// `c` on the play queue screen: throws the algo buffer away and asks for a new one.
  pub(crate) fn play_queue_reroll(&mut self) {
    self.play_queue.reroll();
    self.set_status_message("Rerolled the continuation", 3);
    self.request_play_queue_refill();
  }

  /// `d` on row `index`: removes it. A user row leaves the user queue; an algo row leaves the
  /// buffer, and the buffer is topped up again.
  pub(crate) fn play_queue_drop(&mut self, index: usize) {
    let user_len = self.play_queue.user_len();
    let removed = if index < user_len {
      self.play_queue.remove_user(index)
    } else {
      self.play_queue.remove_algo(index - user_len)
    };
    if let Some(item) = removed {
      self.set_status_message(format!("Dropped {}", item.title), 3);
    }
    self.request_play_queue_refill();
    self.view.play_queue_cursor = self.play_queue_cursor();
  }

  /// `J` (down) or `K` (up) on user row `index`: moves it and the cursor follows it.
  pub(crate) fn play_queue_move(&mut self, index: usize, up: bool) {
    if index >= self.play_queue.user_len() {
      return;
    }
    if let Some(new_index) = self.play_queue.move_user(index, up) {
      self.view.play_queue_cursor = new_index;
    }
  }

  /// `P` on row `index`: the Save overlay for that track, with the copy it plays.
  pub(crate) fn open_save_overlay_for_play_queue_row(&mut self, index: usize) {
    let user_len = self.play_queue.user_len();
    let item = if index < user_len {
      self.play_queue.user_queue().nth(index).cloned()
    } else {
      self.play_queue.algo_buffer().nth(index - user_len).cloned()
    };
    let entry =
      item.and_then(|item| entry_for_copy(&item.artist, &item.title, item.duration_ms, &item.uri));
    match entry {
      Some(entry) => self.open_save_overlay(entry),
      None => self.set_status_message("Nothing to save on this row", 3),
    }
  }

  /// The preview on the play queue screen, when one is open.
  pub(crate) fn preview(&self) -> Option<&Preview> {
    self.preview.as_ref()
  }

  /// The preview's cursor, kept inside its tracks.
  pub(crate) fn preview_cursor(&self) -> usize {
    let len = self
      .preview
      .as_ref()
      .map_or(0, |preview| preview.items().len());
    self.view.play_queue_cursor.min(len.saturating_sub(1))
  }

  /// Shows a mix's opening. A preview with the same title is refreshed in place; otherwise a
  /// new one opens on the play queue screen. The play queue itself is not touched.
  pub(crate) fn install_preview(
    &mut self,
    title: &str,
    origin: &str,
    engine: Option<Engine>,
    items: Vec<QueueItem>,
  ) {
    let kind = PreviewKind::Mix { engine };
    match self.preview.as_mut() {
      Some(preview) if preview.title == title => {
        preview.kind = kind;
        preview.replace_items(items);
      }
      _ => {
        self.preview = Some(Preview::new(
          title.to_string(),
          origin.to_string(),
          kind,
          items,
        ));
        self.view.play_queue_cursor = 0;
      }
    }
    self.open_play_queue_screen();
  }

  /// Opens a playlist's first tracks as a preview. Returns nothing; a status says why when it
  /// cannot open.
  pub(crate) fn open_home_playlist_preview(&mut self, index: usize) {
    let Some(name) = self
      .cross_playlists()
      .get(index)
      .map(|list| list.name.clone())
    else {
      self.set_status_message("No playlist to preview yet", 3);
      return;
    };
    let (items, origin) = match self.cached_cross_file() {
      Ok(file) => match file.playlist(&name) {
        Some(list) => (
          playlist_queue_items(list),
          format!("Playlist · {} tracks", list.entries.len()),
        ),
        None => {
          self.set_status_message(format!("No playlist named \"{name}\""), 4);
          return;
        }
      },
      Err(error) => {
        self.set_status_message(format!("Cannot load playlists: {error:#}"), 4);
        return;
      }
    };
    let mut items = items;
    items.truncate(PREVIEW_RANGE.1);
    if items.is_empty() {
      self.set_status_message(format!("\"{name}\" has no playable tracks yet"), 4);
      return;
    }
    self.preview = Some(Preview::new(
      name.clone(),
      origin,
      PreviewKind::Playlist { name },
      items,
    ));
    self.view.play_queue_cursor = 0;
    self.open_play_queue_screen();
  }

  /// Asks for a mix row's opening (`v` on Home). A mix whose tracks are loaded shows its own
  /// opening at once; otherwise the preview opens when the loader's answer comes back.
  pub(crate) fn open_home_mix_preview(&mut self, row: &HomeMixRow) {
    let (title, origin, engine, tracks) = match row {
      HomeMixRow::Total { index, theme } => (
        theme.clone(),
        "Total Mix (1:1 YT ↔ SC)".to_string(),
        None,
        self.home_total_items(*index),
      ),
      HomeMixRow::Platform(mix) => {
        let engine = match mix.site {
          crate::core::cross_playlists::CandidateSite::YouTube => Engine::YouTubeOnly,
          crate::core::cross_playlists::CandidateSite::SoundCloud => Engine::SoundCloudOnly,
          crate::core::cross_playlists::CandidateSite::Bandcamp => return,
        };
        match mix.load {
          MixLoad::Ready => (
            mix.name.clone(),
            mix.subtitle.clone(),
            Some(engine),
            mix_queue_items(mix),
          ),
          MixLoad::Seeded => (
            mix.name.clone(),
            mix.subtitle.clone(),
            Some(engine),
            Vec::new(),
          ),
          _ => {
            let reason = row.blocked_reason().unwrap_or_default();
            self.set_status_message(reason, 4);
            return;
          }
        }
      }
      HomeMixRow::Placeholder(_) => return,
    };
    if !tracks.is_empty() {
      let items: Vec<QueueItem> = tracks.into_iter().take(PREVIEW_RANGE.1).collect();
      self.install_preview(&title, &origin, engine, items);
      return;
    }
    self.set_status_message("Building preview...", 3);
    self.dispatch(IoEvent::PreviewMix {
      title,
      origin,
      engine,
    });
  }

  /// `c` on a mix preview: fetches a new opening for the same mix.
  pub(crate) fn preview_refetch(&mut self) {
    let Some(preview) = self.preview.as_ref() else {
      return;
    };
    let PreviewKind::Mix { engine } = preview.kind else {
      return;
    };
    let (title, origin) = (preview.title.clone(), preview.origin.clone());
    self.dispatch(IoEvent::PreviewMix {
      title,
      origin,
      engine,
    });
  }

  /// `e` on a mix preview: the next engine for the mix, then a fresh opening from it.
  pub(crate) fn preview_cycle_engine(&mut self) {
    let Some(preview) = self.preview.as_ref() else {
      return;
    };
    let PreviewKind::Mix { engine } = preview.kind else {
      return;
    };
    let next = engine.unwrap_or(self.play_queue.engine()).next();
    self.set_status_message(format!("Mix engine: {}", next.label()), 3);
    if let Some(preview) = self.preview.as_mut() {
      preview.kind = PreviewKind::Mix { engine: Some(next) };
    }
    self.preview_refetch();
  }

  /// `d` on a preview row: drops that track from the preview only.
  pub(crate) fn preview_drop(&mut self, index: usize) {
    if let Some(preview) = self.preview.as_mut() {
      preview.drop_item(index);
    }
    self.view.play_queue_cursor = self.preview_cursor();
  }

  /// Esc on the preview: the preview goes; the play queue never changed.
  pub(crate) fn discard_preview(&mut self) {
    self.preview = None;
  }

  /// Enter on the preview: the preview becomes the live queue and the playback starts from its
  /// first track. This is the only point where playback changes.
  pub(crate) fn commit_preview(&mut self) {
    let Some(preview) = self.preview.take() else {
      return;
    };
    preview.commit(&mut self.play_queue);
    self.view.play_queue_cursor = 0;
    self.dispatch(IoEvent::StartHomeMix { shuffle: false });
  }

  /// `R` on the play queue screen: the next repeat mode (off, list, track).
  pub(crate) fn play_queue_cycle_repeat(&mut self) {
    let repeat = self.play_queue.cycle_repeat();
    self.set_status_message(format!("Repeat: {}", repeat.label()), 3);
  }

  /// Enter on row `index`: that track plays now. The user-queue tracks before it are dropped
  /// (for a suggestion, the whole user queue and the suggestions before it).
  pub(crate) fn play_queue_play_row(&mut self, index: usize) {
    if !self.play_queue.skip_to(index) {
      return;
    }
    self.view.play_queue_cursor = 0;
    self.request_play_queue_refill();
    self.dispatch(IoEvent::StartHomeMix { shuffle: false });
  }

  /// `+` on suggestion row `index`: it moves to the end of the user queue.
  pub(crate) fn play_queue_promote(&mut self, index: usize) {
    let user_len = self.play_queue.user_len();
    if index < user_len {
      return;
    }
    let Some(title) = self
      .play_queue
      .algo_buffer()
      .nth(index - user_len)
      .map(|item| item.title.clone())
    else {
      return;
    };
    if self.play_queue.promote_algo(index - user_len) {
      self.set_status_message(format!("Added {title} to your queue"), 3);
    }
    self.request_play_queue_refill();
    self.view.play_queue_cursor = self.play_queue_cursor();
  }

  /// `C` on the play queue screen: asks before the user queue is cleared.
  pub(crate) fn begin_clear_play_queue(&mut self) {
    if self.play_queue.user_len() == 0 {
      self.set_status_message("Your queue has no picks to clear", 3);
      return;
    }
    self.view.confirm = false;
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::ClearPlayQueueConfirm),
    );
  }

  /// `y` in the clear confirmation: the user queue is emptied; the playing track and the
  /// suggestions stay.
  pub(crate) fn clear_play_queue_picks(&mut self) {
    let count = self.play_queue.user_len();
    self.play_queue.clear_user();
    self.request_play_queue_refill();
    self.view.play_queue_cursor = self.play_queue_cursor();
    self.set_status_message(format!("Cleared {count} picks"), 3);
  }

  /// `S` on the play queue screen: asks for the name of the new playlist.
  pub(crate) fn begin_save_play_queue_name(&mut self) {
    if self.play_queue.user_len() == 0 {
      self.set_status_message("Your queue has no picks to save", 3);
      return;
    }
    self.view.input.clear();
    self.view.input_idx = 0;
    self.view.input_cursor_position = 0;
    self.view.input_context = InputContext::SaveQueueName;
    self.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
  }

  /// Leaves the name prompt of the save and returns to the play queue screen.
  pub(crate) fn close_save_play_queue_prompt(&mut self) {
    self.view.input_context = InputContext::GlobalSearch;
    self.set_current_route_state(Some(ActiveBlock::PlayQueue), Some(ActiveBlock::PlayQueue));
  }

  /// Enter in the name prompt: asks whether the suggestions are saved too.
  pub(crate) fn begin_save_play_queue_suggestions(&mut self, name: &str) {
    let name = name.trim();
    if name.is_empty() {
      self.set_status_message("Name the playlist first", 3);
      return;
    }
    self.view.dialog = Some(name.to_string());
    self.view.confirm = false;
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::SavePlayQueueConfirm),
    );
  }

  /// Creates playlist `name` from the user queue, and from the suggestions when
  /// `include_suggestions`. Tracks without a copy on YouTube Music or SoundCloud are skipped.
  pub(crate) fn save_play_queue_as(&mut self, name: &str, include_suggestions: bool) {
    let items: Vec<QueueItem> = self
      .play_queue
      .user_queue()
      .chain(
        include_suggestions
          .then(|| self.play_queue.algo_buffer())
          .into_iter()
          .flatten(),
      )
      .cloned()
      .collect();
    let entries: Vec<crate::core::cross_playlists::CrossEntry> = items
      .iter()
      .filter_map(|item| entry_for_copy(&item.artist, &item.title, item.duration_ms, &item.uri))
      .collect();
    if entries.is_empty() {
      self.set_status_message("Nothing to save: no track has a copy to save", 4);
      return;
    }
    let skipped = items.len() - entries.len();
    let path = match crate::core::cross_playlists::store::default_path() {
      Ok(path) => path,
      Err(error) => {
        self.set_error_status_message(format!("{error:#}"), 6);
        return;
      }
    };
    let outcome = crate::core::cross_playlists::store::update(&path, |file| {
      if file.playlist(name).is_some() {
        anyhow::bail!("a playlist named \"{name}\" already exists");
      }
      let list = file.playlist_or_create(name);
      list.entries.extend(entries.iter().cloned());
      Ok(entries.len())
    });
    match outcome {
      Ok(saved) => {
        self.reload_home_playlists();
        let note = if skipped > 0 {
          format!(", {skipped} without a copy left out")
        } else {
          String::new()
        };
        self.set_status_message(format!("Saved {saved} tracks to \"{name}\"{note}"), 4);
      }
      Err(error) => self.set_error_status_message(format!("{error:#}"), 6),
    }
  }

  /// Puts the play queue screen on top of the navigation stack, with its block focused.
  fn open_play_queue_screen(&mut self) {
    if self.get_current_route().id != RouteId::PlayQueue {
      self.push_navigation_stack(RouteId::PlayQueue, ActiveBlock::PlayQueue);
    }
    self.set_current_route_state(Some(ActiveBlock::PlayQueue), Some(ActiveBlock::PlayQueue));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::CandidateSite;
  use crate::core::engine::Origin;
  use crate::core::mix::MixCandidate;
  use crate::core::user_config::UserConfig;
  use std::sync::mpsc::channel;

  fn item(artist: &str, title: &str) -> QueueItem {
    QueueItem {
      site: CandidateSite::YouTube,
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

  #[test]
  fn zero_mode_has_a_next_track_only_while_the_user_queue_has_one() {
    let mut app = App::default();
    app.play_queue.set_mode(AlgoMode::Zero);
    assert!(!app.play_queue_has_next());
    app.play_queue.enqueue(item("a", "1"));
    assert!(app.play_queue_has_next());
  }

  #[test]
  fn a_track_played_earlier_is_not_recommended_again() {
    let (tx, _rx) = channel();
    let mut app = App::new(tx, UserConfig::new());
    app.play_queue_mut().enqueue(item("a", "1"));
    app.play_queue_mut().enqueue(item("b", "2"));
    app.play_queue_mut().advance(); // plays "1"
    app.play_queue_mut().advance(); // "1" goes into the recent plays; "2" plays
    let request = app
      .play_queue_mut()
      .refill_request()
      .expect("one pick (the playing track) left to seed from");
    let added = app.play_queue_mut().accept_refill(
      request.generation,
      vec![(
        CandidateSite::YouTube,
        "YTM Up Next".into(),
        vec![candidate("A", "1"), candidate("c", "3")],
      )],
    );
    assert_eq!(
      added, 1,
      "the recommendation of the played track is dropped"
    );
    let next = app
      .play_queue()
      .algo_buffer()
      .next()
      .expect("one buffered track");
    assert_eq!(next.title, "3");
  }

  /// An app with two picks and one suggestion, and the cross playlists file in a temp dir.
  fn app_with_picks_and_a_suggestion(dir: &tempfile::TempDir) -> App {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, UserConfig::new());
    crate::core::cross_playlists::store::set_test_path(dir.path().join("cross.yml"));
    app.play_queue_mut().set_mode(AlgoMode::Partial);
    app.play_queue_mut().enqueue(item("a", "1"));
    let request = app.play_queue_mut().refill_request().unwrap();
    app.play_queue_mut().accept_refill(
      request.generation,
      vec![(
        CandidateSite::YouTube,
        "YTM Up Next".into(),
        vec![candidate("c", "3")],
      )],
    );
    app.play_queue_mut().enqueue(item("b", "2"));
    app
  }

  #[test]
  fn playing_a_pick_from_the_queue_starts_the_queue_from_the_network_side() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, UserConfig::new());
    app.play_queue_mut().set_mode(AlgoMode::Zero);
    app.play_queue_mut().enqueue(item("a", "1"));
    app.play_queue_mut().enqueue(item("b", "2"));
    while rx.try_recv().is_ok() {}
    app.play_queue_play_row(1);
    assert!(matches!(rx.try_recv(), Ok(IoEvent::StartHomeMix { .. })));
    let titles: Vec<String> = app
      .play_queue()
      .user_queue()
      .map(|item| item.title.clone())
      .collect();
    assert_eq!(titles, vec!["2"]);
  }

  #[test]
  fn saving_the_queue_without_suggestions_writes_only_the_picks() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_picks_and_a_suggestion(&dir);
    app.save_play_queue_as("Mix", false);
    let file = crate::core::cross_playlists::store::load(&dir.path().join("cross.yml")).unwrap();
    assert_eq!(file.playlist("Mix").map(|list| list.entries.len()), Some(2));
    assert!(app
      .status_message()
      .unwrap_or_default()
      .contains("Saved 2 tracks"));
  }

  #[test]
  fn saving_the_queue_with_suggestions_writes_them_after_the_picks() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_picks_and_a_suggestion(&dir);
    app.save_play_queue_as("Mix", true);
    let file = crate::core::cross_playlists::store::load(&dir.path().join("cross.yml")).unwrap();
    let titles: Vec<String> = file
      .playlist("Mix")
      .unwrap()
      .entries
      .iter()
      .map(|entry| entry.title.clone())
      .collect();
    assert_eq!(titles, vec!["1", "2", "3"]);
  }

  #[test]
  fn saving_to_an_existing_playlist_name_says_so_and_keeps_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_picks_and_a_suggestion(&dir);
    app.save_play_queue_as("Mix", false);
    app.save_play_queue_as("Mix", false);
    let file = crate::core::cross_playlists::store::load(&dir.path().join("cross.yml")).unwrap();
    assert_eq!(file.playlist("Mix").map(|list| list.entries.len()), Some(2));
  }

  #[test]
  fn an_empty_save_name_does_not_open_the_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_picks_and_a_suggestion(&dir);
    app.begin_save_play_queue_suggestions("   ");
    assert_ne!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::SavePlayQueueConfirm)
    );
  }

  #[test]
  fn clearing_with_no_picks_says_so_and_opens_no_confirmation() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, UserConfig::new());
    app.begin_clear_play_queue();
    assert_ne!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::ClearPlayQueueConfirm)
    );
  }

  #[test]
  fn promoting_a_pick_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app_with_picks_and_a_suggestion(&dir);
    app.play_queue_promote(0);
    assert_eq!(app.play_queue().user_len(), 2);
    assert_eq!(app.play_queue().algo_len(), 1);
  }
}
