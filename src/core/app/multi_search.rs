//! The three-source search: one query run against YouTube Music, SoundCloud and
//! Bandcamp at once, each source's tracks kept in its own box.
//!
//! Every source has its own search task and reports back with the generation of
//! the query it answers. A report for an older query, or one that arrives after a
//! newer query was submitted, is dropped. Each source fills only its own slot, so
//! the reports may arrive in any order.

use super::*;

/// One of the three sources the combined search covers, in box order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchSite {
  YouTubeMusic,
  SoundCloud,
  Bandcamp,
}

impl SearchSite {
  /// Every source, in the order its box is drawn.
  pub const ALL: [SearchSite; 3] = [
    SearchSite::YouTubeMusic,
    SearchSite::SoundCloud,
    SearchSite::Bandcamp,
  ];

  /// The box's position in [`SearchSite::ALL`].
  pub fn index(self) -> usize {
    match self {
      SearchSite::YouTubeMusic => 0,
      SearchSite::SoundCloud => 1,
      SearchSite::Bandcamp => 2,
    }
  }

  /// The source's name as its box title shows it.
  pub fn title(self) -> &'static str {
    match self {
      SearchSite::YouTubeMusic => "YouTube Music",
      SearchSite::SoundCloud => "SoundCloud",
      SearchSite::Bandcamp => "Bandcamp",
    }
  }
}

/// What one source's search has produced so far.
#[derive(Debug)]
pub enum SiteResults {
  /// The search is still running.
  Loading,
  /// The tracks the search found; empty when it found none.
  Ready(Vec<TrackInfo>),
  /// The search failed or timed out; the text says why, for the box.
  Unavailable(String),
}

/// The query being answered and each source's result for it.
#[derive(Debug)]
pub struct MultiSourceSearch {
  #[cfg_attr(not(test), allow(dead_code))]
  query: String,
  generation: u64,
  results: [SiteResults; 3],
}

impl MultiSourceSearch {
  /// A search for `query` with every source still loading.
  pub fn new(query: String, generation: u64) -> Self {
    MultiSourceSearch {
      query,
      generation,
      results: [
        SiteResults::Loading,
        SiteResults::Loading,
        SiteResults::Loading,
      ],
    }
  }

  #[cfg_attr(not(test), allow(dead_code))]
  pub fn query(&self) -> &str {
    &self.query
  }

  /// The submission number this search answers.
  pub fn generation(&self) -> u64 {
    self.generation
  }

  pub fn results(&self, site: SearchSite) -> &SiteResults {
    &self.results[site.index()]
  }

  /// Store one source's outcome. Only that source's slot changes.
  pub fn set(&mut self, site: SearchSite, outcome: Result<Vec<TrackInfo>, String>) {
    self.results[site.index()] = match outcome {
      Ok(tracks) => SiteResults::Ready(tracks),
      Err(reason) => SiteResults::Unavailable(reason),
    };
  }
}

impl App {
  /// Whether a combined search was submitted, so the Search view has results to focus.
  pub(crate) fn multi_search_has_results(&self) -> bool {
    self.multi_search.is_some()
  }

  /// The search on screen, when a combined search was submitted.
  pub(crate) fn multi_search(&self) -> Option<&MultiSourceSearch> {
    self.multi_search.as_ref()
  }

  /// Submit `query` to all three sources, one search task each. Replaces the
  /// search on screen and resets its focus and cursors.
  pub(crate) fn start_multi_source_search(&mut self, query: String) {
    self.multi_search_generation += 1;
    let generation = self.multi_search_generation;
    self.multi_search = Some(MultiSourceSearch::new(query.clone(), generation));
    self.view.multi_search_focus = 0;
    self.view.multi_search_cursor = [None; 3];
    self.display_revisions.bump(DisplayDomain::Search);
    for site in SearchSite::ALL {
      self.dispatch_without_spinner(IoEvent::GetMultiSourceSearch(
        site,
        query.clone(),
        generation,
      ));
    }
  }

  /// Store one source's outcome when `generation` still names the search on
  /// screen. Returns whether it was stored.
  pub(crate) fn set_multi_source_results(
    &mut self,
    generation: u64,
    site: SearchSite,
    outcome: Result<Vec<TrackInfo>, String>,
  ) -> bool {
    let Some(search) = self.multi_search.as_mut() else {
      return false;
    };
    if search.generation() != generation {
      return false;
    }
    search.set(site, outcome);
    // The first track of a box that just filled is under the cursor.
    let index = site.index();
    if self.view.multi_search_cursor[index].is_none() && !self.multi_search_items(site).is_empty() {
      self.view.multi_search_cursor[index] = Some(0);
    }
    // A submitted search puts focus on the first box with results: when the box in focus is
    // still empty, focus moves to the first box that has tracks.
    let focused = SearchSite::ALL[self.view.multi_search_focus.min(SearchSite::ALL.len() - 1)];
    if self.multi_search_items(focused).is_empty() {
      if let Some(first) = SearchSite::ALL
        .into_iter()
        .find(|candidate| !self.multi_search_items(*candidate).is_empty())
      {
        self.view.multi_search_focus = first.index();
      }
    }
    self.display_revisions.bump(DisplayDomain::Search);
    true
  }

  /// Drop the combined search, for a search that goes elsewhere.
  pub(crate) fn clear_multi_source_search(&mut self) {
    if self.multi_search.take().is_some() {
      self.display_revisions.bump(DisplayDomain::Search);
    }
  }

  /// The tracks a source's box lists; empty while it loads or after it failed.
  pub(crate) fn multi_search_items(&self, site: SearchSite) -> &[TrackInfo] {
    match self
      .multi_search
      .as_ref()
      .map(|search| search.results(site))
    {
      Some(SiteResults::Ready(tracks)) => tracks,
      _ => &[],
    }
  }

  /// The play queue. Built from the engine defaults; the behaviour settings for these do not exist yet.
  #[cfg_attr(not(test), allow(dead_code))]
  pub(crate) fn play_queue(&self) -> &crate::core::engine::PlayQueue {
    &self.play_queue
  }

  #[cfg_attr(not(test), allow(dead_code))]
  pub(crate) fn play_queue_mut(&mut self) -> &mut crate::core::engine::PlayQueue {
    &mut self.play_queue
  }

  /// Whether the play queue's current item is the track the player is on.
  pub(crate) fn play_queue_owns_playback(&self) -> bool {
    let Some(item) = self.play_queue.now_playing() else {
      return false;
    };
    crate::infra::media_metadata::tracking_playback_snapshot(self)
      .and_then(|snapshot| snapshot.item_uri)
      .is_some_and(|uri| uri == item.uri)
  }

  /// The queue item for a combined-search track; `None` when its URI names no source.
  fn queue_item_for_track(track: &TrackInfo) -> Option<crate::core::engine::QueueItem> {
    let uri = track.uri.clone()?;
    let site = crate::core::cross_playlists::candidate_site_for_uri(&uri)?;
    Some(crate::core::engine::QueueItem {
      site,
      uri,
      artist: track.artists.join(", "),
      title: track.name.clone(),
      duration_ms: (track.duration_ms > 0).then_some(track.duration_ms),
      origin: crate::core::engine::Origin::Pick,
    })
  }

  /// Enter on a combined-search track: it plays next, through the play queue.
  pub(crate) fn play_multi_search_track(&mut self, track: &TrackInfo) {
    let Some(item) = Self::queue_item_for_track(track) else {
      self.set_status_message(self.strings().status.app.track_cannot_add.to_string(), 4);
      return;
    };
    self.play_queue.play_next(item);
    let next = self.play_queue.advance().map(|item| item.uri.clone());
    self.request_play_queue_refill();
    if let Some(uri) = next {
      self.apply(crate::core::action::Action::PlayUris {
        uris: vec![uri],
        offset: None,
      });
    }
  }

  /// `m` on a combined-search track: it marks the track; a mark in another column pairs
  /// the two; marking the marked track again, or a paired track, takes the mark or pair away.
  pub(crate) fn mark_multi_search_track(&mut self, site: SearchSite, track: &TrackInfo) {
    let Some(uri) = track.uri.clone() else {
      return;
    };
    if let Some(index) = self
      .multi_search_pairs
      .iter()
      .position(|(left, right)| *left == uri || *right == uri)
    {
      self.multi_search_pairs.remove(index);
      self.set_status_message("Pair removed", 3);
      return;
    }
    match self.multi_search_pending_mark.take() {
      Some((_, pending)) if pending == uri => {
        self.set_status_message("Mark removed", 3);
      }
      Some((pending_site, pending)) if pending_site != site => {
        self.multi_search_pairs.push((pending, uri));
        self.set_status_message("Paired across columns", 3);
      }
      _ => {
        self.multi_search_pending_mark = Some((site, uri));
        self.set_status_message(format!("Marked {}", track.name), 3);
      }
    }
  }

  /// Whether a track is marked or paired, for the row marker.
  pub(crate) fn multi_search_is_marked(&self, uri: &str) -> bool {
    self
      .multi_search_pending_mark
      .as_ref()
      .is_some_and(|(_, pending)| pending == uri)
      || self
        .multi_search_pairs
        .iter()
        .any(|(left, right)| left == uri || right == uri)
  }

  #[cfg_attr(not(test), allow(dead_code))]
  pub(crate) fn multi_search_pair_count(&self) -> usize {
    self.multi_search_pairs.len()
  }

  /// `a` on a combined-search track: it joins the end of the user queue.
  pub(crate) fn enqueue_multi_search_track(&mut self, track: &TrackInfo) {
    let Some(item) = Self::queue_item_for_track(track) else {
      self.set_status_message(self.strings().status.app.track_cannot_add.to_string(), 4);
      return;
    };
    let title = item.title.clone();
    self.play_queue.enqueue(item);
    self.set_status_message(format!("Queued {title}"), 3);
  }

  /// Adds a combined-search track to the default cross playlist (Inbox), through
  /// the same write the `spotatui cross add` command makes.
  pub(crate) fn add_multi_search_track_to_inbox(&mut self, track: &TrackInfo) {
    let uri = track.uri.clone().unwrap_or_default();
    let artist = track.artists.join(", ");
    let (Some(site), false, false) = (
      crate::core::cross_playlists::candidate_site_for_uri(&uri),
      artist.trim().is_empty(),
      track.name.trim().is_empty(),
    ) else {
      self.set_status_message(self.strings().status.app.track_cannot_add.to_string(), 4);
      return;
    };
    let duration = (track.duration_ms > 0).then_some(track.duration_ms);
    let outcome = crate::core::cross_playlists::store::default_path().and_then(|path| {
      crate::core::cross_playlists::add_entry(
        &path,
        crate::core::cross_playlists::DEFAULT_PLAYLIST,
        site,
        &uri,
        &artist,
        &track.name,
        duration,
        false,
      )
    });
    match outcome {
      Ok(message) => self.set_status_message(message, 4),
      Err(error) => self.set_error_status_message(error.to_string(), 6),
    }
  }

  /// The rows of every box that has results, for resolving a row by its id.
  pub(crate) fn multi_search_rows(&self) -> Vec<&TrackInfo> {
    SearchSite::ALL
      .iter()
      .flat_map(|site| self.multi_search_items(*site))
      .collect()
  }

  /// The title, artist and length the app already knows for a track URI: from the play queue
  /// (now playing, the user queue, the suggestions) or the search on screen.
  pub(crate) fn known_track_metadata(&self, uri: &str) -> Option<(String, String, Option<u64>)> {
    let queued = self
      .play_queue
      .now_playing()
      .into_iter()
      .chain(self.play_queue.user_queue())
      .chain(self.play_queue.algo_buffer())
      .find(|item| item.uri == uri)
      .map(|item| (item.title.clone(), item.artist.clone(), item.duration_ms));
    queued.or_else(|| {
      self
        .multi_search_rows()
        .into_iter()
        .find(|track| track.uri.as_deref() == Some(uri))
        .map(|track| {
          (
            track.name.clone(),
            track.artists.first().cloned().unwrap_or_default(),
            (track.duration_ms > 0).then_some(track.duration_ms),
          )
        })
    })
  }
}

/// The box after `focus`, wrapping from the last box to the first.
pub fn next_focus(focus: usize) -> usize {
  (focus + 1) % SearchSite::ALL.len()
}

/// The box one step from `focus` in the given direction, stopping at the ends.
pub fn step_focus(focus: usize, forward: bool) -> usize {
  let last = SearchSite::ALL.len() - 1;
  if forward {
    (focus + 1).min(last)
  } else {
    focus.saturating_sub(1)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn track(name: &str) -> TrackInfo {
    TrackInfo {
      generated_name: None,
      uri: Some(format!("youtube:{name}")),
      name: name.to_string(),
      artists: vec!["artist".to_string()],
      album: String::new(),
      duration_ms: 1000,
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

  #[test]
  fn a_new_search_has_every_source_loading() {
    let search = MultiSourceSearch::new("kygo".to_string(), 1);
    for site in SearchSite::ALL {
      assert!(matches!(search.results(site), SiteResults::Loading));
    }
    assert_eq!(search.query(), "kygo");
    assert_eq!(search.generation(), 1);
  }

  #[test]
  fn results_merge_into_their_own_boxes_in_any_arrival_order() {
    let mut search = MultiSourceSearch::new("kygo".to_string(), 1);
    search.set(SearchSite::Bandcamp, Ok(vec![track("b1")]));
    search.set(SearchSite::YouTubeMusic, Ok(vec![track("y1"), track("y2")]));
    search.set(SearchSite::SoundCloud, Ok(vec![]));

    let SiteResults::Ready(yt) = search.results(SearchSite::YouTubeMusic) else {
      panic!("YouTube Music should be ready");
    };
    assert_eq!(yt.len(), 2);
    let SiteResults::Ready(bc) = search.results(SearchSite::Bandcamp) else {
      panic!("Bandcamp should be ready");
    };
    assert_eq!(bc[0].name, "b1");
    assert!(matches!(
      search.results(SearchSite::SoundCloud),
      SiteResults::Ready(tracks) if tracks.is_empty()
    ));
  }

  #[test]
  fn a_failed_source_is_unavailable_and_leaves_the_others_alone() {
    let mut search = MultiSourceSearch::new("kygo".to_string(), 1);
    search.set(
      SearchSite::SoundCloud,
      Err("yt-dlp is not installed".to_string()),
    );
    search.set(SearchSite::YouTubeMusic, Ok(vec![track("y1")]));

    assert!(matches!(
      search.results(SearchSite::SoundCloud),
      SiteResults::Unavailable(reason) if reason == "yt-dlp is not installed"
    ));
    assert!(matches!(
      search.results(SearchSite::YouTubeMusic),
      SiteResults::Ready(tracks) if tracks.len() == 1
    ));
    assert!(matches!(
      search.results(SearchSite::Bandcamp),
      SiteResults::Loading
    ));
  }

  #[test]
  fn a_report_for_an_older_search_is_dropped() {
    let mut app = App::default();
    app.start_multi_source_search("first".to_string());
    app.start_multi_source_search("second".to_string());

    assert!(!app.set_multi_source_results(1, SearchSite::SoundCloud, Ok(vec![track("stale")])));
    assert!(app.set_multi_source_results(2, SearchSite::SoundCloud, Ok(vec![track("fresh")])));

    let search = app.multi_search().expect("the second search is on screen");
    assert_eq!(search.query(), "second");
    assert_eq!(
      app.multi_search_items(SearchSite::SoundCloud)[0].name,
      "fresh"
    );
    assert!(app.multi_search_items(SearchSite::Bandcamp).is_empty());
  }

  #[test]
  fn a_new_search_resets_focus_and_cursors() {
    let mut app = App::default();
    app.start_multi_source_search("first".to_string());
    app.set_multi_source_results(1, SearchSite::YouTubeMusic, Ok(vec![track("one")]));
    app.view.multi_search_focus = 2;

    app.start_multi_source_search("second".to_string());

    assert_eq!(app.view.multi_search_focus, 0);
    assert_eq!(app.view.multi_search_cursor, [None; 3]);
    assert!(matches!(
      app
        .multi_search()
        .map(|search| search.results(SearchSite::YouTubeMusic)),
      Some(SiteResults::Loading)
    ));
  }

  #[test]
  fn tab_focus_wraps_from_the_last_box_to_the_first() {
    assert_eq!(next_focus(0), 1);
    assert_eq!(next_focus(1), 2);
    assert_eq!(next_focus(2), 0);
  }

  #[test]
  fn arrow_focus_stops_at_the_outer_boxes() {
    assert_eq!(step_focus(0, false), 0);
    assert_eq!(step_focus(2, true), 2);
    assert_eq!(step_focus(1, true), 2);
    assert_eq!(step_focus(1, false), 0);
  }

  #[test]
  fn box_indices_follow_the_draw_order() {
    for (position, site) in SearchSite::ALL.iter().enumerate() {
      assert_eq!(site.index(), position);
    }
  }
}
