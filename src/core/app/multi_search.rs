//! The three-source search: one query run against YouTube Music, SoundCloud and
//! Bandcamp at once, each source's tracks kept in its own box.
//!
//! Every source has its own search task and reports back with the generation of
//! the query it answers. A report for an older query, or one that arrives after a
//! newer query was submitted, is dropped. Each source fills only its own slot, so
//! the reports may arrive in any order.

use super::*;

/// How many of the Bandcamp box's first rows have their track page read for a length.
pub(crate) const BANDCAMP_DURATION_LOOKUP_LIMIT: usize = 30;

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

/// An album or playlist a source's search found. Its row opens into the tracks it lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchCollection {
  /// The source whose search found it; its tracks are listed by that source.
  pub site: SearchSite,
  pub title: String,
  pub artist: String,
  /// The track count the search answer gave; `None` when the answer gave none.
  pub track_count: Option<usize>,
  /// The page the tracks are listed from. The source validates it before listing.
  pub url: String,
}

/// One row of a source's box: a track, or an album or playlist.
#[derive(Clone, Debug)]
pub enum MultiSearchRow {
  Track(TrackInfo),
  Collection(SearchCollection),
}

/// The query being answered and each source's result for it.
#[derive(Debug)]
pub struct MultiSourceSearch {
  #[cfg_attr(not(test), allow(dead_code))]
  query: String,
  generation: u64,
  results: [SiteResults; 3],
  /// The albums and playlists each source found, listed after its tracks.
  collections: [Vec<SearchCollection>; 3],
  /// Bandcamp track pages whose length is still being read, by page URL. A row whose page
  /// is in this set shows a pending length; one that is not and has no length shows none.
  duration_pending: std::collections::HashSet<String>,
}

/// The track page URL a Bandcamp row's URI names, or `None` for any other site's row.
fn bandcamp_page_of(uri: Option<&str>) -> Option<String> {
  let (site, page) = crate::infra::youtube::site::Site::target_from_uri(uri?).ok()?;
  (site == crate::infra::youtube::site::Site::Bandcamp).then_some(page)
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
      collections: Default::default(),
      duration_pending: Default::default(),
    }
  }

  /// Whether the length of the row with this URI is still being read.
  pub fn duration_pending(&self, uri: Option<&str>) -> bool {
    bandcamp_page_of(uri).is_some_and(|page| self.duration_pending.contains(&page))
  }

  /// Record the outcome of one Bandcamp page's length read: the row for that page takes the
  /// length when there is one, and the page stops being pending either way.
  pub fn set_bandcamp_duration(&mut self, page_url: &str, duration_ms: Option<u64>) {
    self.duration_pending.remove(page_url);
    let Some(duration_ms) = duration_ms else {
      return;
    };
    if let SiteResults::Ready(tracks) = &mut self.results[SearchSite::Bandcamp.index()] {
      for track in tracks.iter_mut() {
        if bandcamp_page_of(track.uri.as_deref()).as_deref() == Some(page_url) {
          track.duration_ms = duration_ms;
        }
      }
    }
  }

  /// The albums and playlists a source found; empty while it loads or after it failed.
  pub fn collections(&self, site: SearchSite) -> &[SearchCollection] {
    &self.collections[site.index()]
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
  #[cfg_attr(not(test), allow(dead_code))]
  pub fn set(&mut self, site: SearchSite, outcome: Result<Vec<TrackInfo>, String>) {
    self.set_answer(site, outcome.map(|tracks| (tracks, Vec::new())));
  }

  /// Store one source's tracks and the albums and playlists it found. A failure leaves
  /// no albums or playlists in that source's box.
  pub fn set_answer(
    &mut self,
    site: SearchSite,
    outcome: Result<(Vec<TrackInfo>, Vec<SearchCollection>), String>,
  ) {
    let index = site.index();
    match outcome {
      Ok((tracks, collections)) => {
        self.results[index] = SiteResults::Ready(tracks);
        self.collections[index] = collections;
      }
      Err(reason) => {
        self.results[index] = SiteResults::Unavailable(reason);
        self.collections[index] = Vec::new();
      }
    }
  }
}

/// Whether a collection's tracks are being loaded for the detail screen or to queue them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionPurpose {
  /// The Album/set detail screen is showing the tracks.
  Show,
  /// `a` or `A` on the collection's row: the tracks join the queue when they arrive.
  QueueAll,
}

/// What a collection's track list is at the moment.
#[derive(Clone, Debug, PartialEq)]
pub enum CollectionTracks {
  Loading,
  Ready(Vec<TrackInfo>),
  Failed(String),
}

/// A track-list request for one collection, answered under its generation.
#[derive(Clone, Debug)]
pub struct CollectionLoad {
  pub generation: u64,
  pub collection: SearchCollection,
  pub purpose: CollectionPurpose,
  pub tracks: CollectionTracks,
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
  #[cfg_attr(not(test), allow(dead_code))]
  pub(crate) fn set_multi_source_results(
    &mut self,
    generation: u64,
    site: SearchSite,
    outcome: Result<Vec<TrackInfo>, String>,
  ) -> bool {
    self.set_multi_source_answer(generation, site, outcome.map(|tracks| (tracks, Vec::new())))
  }

  /// Store one source's tracks and its albums and playlists when `generation` still names
  /// the search on screen. Returns whether it was stored.
  pub(crate) fn set_multi_source_answer(
    &mut self,
    generation: u64,
    site: SearchSite,
    outcome: Result<(Vec<TrackInfo>, Vec<SearchCollection>), String>,
  ) -> bool {
    let Some(search) = self.multi_search.as_mut() else {
      return false;
    };
    if search.generation() != generation {
      return false;
    }
    search.set_answer(site, outcome);
    // The first row of a box that just filled is under the cursor.
    let index = site.index();
    if self.view.multi_search_cursor[index].is_none() && self.multi_search_row_count(site) > 0 {
      self.view.multi_search_cursor[index] = Some(0);
    }
    // A submitted search puts focus on the first box with results: when the box in focus is
    // still empty, focus moves to the first box that has rows.
    let focused = SearchSite::ALL[self.view.multi_search_focus.min(SearchSite::ALL.len() - 1)];
    if self.multi_search_row_count(focused) == 0 {
      if let Some(first) = SearchSite::ALL
        .into_iter()
        .find(|candidate| self.multi_search_row_count(*candidate) > 0)
      {
        self.view.multi_search_focus = first.index();
      }
    }
    self.display_revisions.bump(DisplayDomain::Search);
    true
  }

  /// Start reading the lengths of the Bandcamp tracks on screen: the first
  /// [`BANDCAMP_DURATION_LOOKUP_LIMIT`] rows of the Bandcamp box that have no length, one
  /// request for the batch. Call it right after the box's answer was stored.
  pub(crate) fn request_bandcamp_durations(&mut self) {
    let Some(search) = self.multi_search.as_mut() else {
      return;
    };
    let mut pages: Vec<String> = Vec::new();
    if let SiteResults::Ready(tracks) = search.results(SearchSite::Bandcamp) {
      for track in tracks.iter().take(BANDCAMP_DURATION_LOOKUP_LIMIT) {
        if track.duration_ms != 0 {
          continue;
        }
        if let Some(page) = bandcamp_page_of(track.uri.as_deref()) {
          if !pages.contains(&page) {
            pages.push(page);
          }
        }
      }
    }
    if pages.is_empty() {
      return;
    }
    let generation = search.generation();
    search.duration_pending.extend(pages.iter().cloned());
    self.display_revisions.bump(DisplayDomain::Search);
    self.dispatch_without_spinner(IoEvent::GetBandcampDurations(generation, pages));
  }

  /// Whether `generation` still names the search on screen.
  pub(crate) fn multi_search_is_current(&self, generation: u64) -> bool {
    self
      .multi_search
      .as_ref()
      .is_some_and(|search| search.generation() == generation)
  }

  /// Store one Bandcamp page's length when `generation` still names the search on screen.
  /// `None` means the read failed: the row stays without a length. Returns whether it was stored.
  pub(crate) fn set_multi_source_duration(
    &mut self,
    generation: u64,
    page_url: &str,
    duration_ms: Option<u64>,
  ) -> bool {
    let Some(search) = self.multi_search.as_mut() else {
      return false;
    };
    if search.generation() != generation {
      return false;
    }
    search.set_bandcamp_duration(page_url, duration_ms);
    self.display_revisions.bump(DisplayDomain::Search);
    true
  }

  /// The albums and playlists a source's box lists; empty while it loads or after it failed.
  pub(crate) fn multi_search_collections(&self, site: SearchSite) -> &[SearchCollection] {
    self
      .multi_search
      .as_ref()
      .map(|search| search.collections(site))
      .unwrap_or(&[])
  }

  /// How many rows a source's box has: its tracks, then its albums and playlists.
  pub(crate) fn multi_search_row_count(&self, site: SearchSite) -> usize {
    self.multi_search_items(site).len() + self.multi_search_collections(site).len()
  }

  /// The row at `index` of a source's box, in the box's order: tracks first, then albums
  /// and playlists.
  pub(crate) fn multi_search_row(&self, site: SearchSite, index: usize) -> Option<MultiSearchRow> {
    let tracks = self.multi_search_items(site);
    if let Some(track) = tracks.get(index) {
      return Some(MultiSearchRow::Track(track.clone()));
    }
    self
      .multi_search_collections(site)
      .get(index - tracks.len())
      .cloned()
      .map(MultiSearchRow::Collection)
  }

  /// Whether the row under the cursor of the focused box is an album or playlist.
  pub(crate) fn selected_multi_row_is_collection(&self) -> bool {
    let site = SearchSite::ALL[self.view.multi_search_focus.min(SearchSite::ALL.len() - 1)];
    self.view.multi_search_cursor[site.index()]
      .and_then(|index| self.multi_search_row(site, index))
      .is_some_and(|row| matches!(row, MultiSearchRow::Collection(_)))
  }

  /// Opens the Album/set detail for a collection: pushes its screen and starts listing its tracks.
  pub(crate) fn open_search_collection(&mut self, collection: SearchCollection) {
    self
      .collection_loads
      .retain(|load| load.purpose != CollectionPurpose::Show);
    self.start_collection_load(collection, CollectionPurpose::Show);
    self.view.collection_cursor = None;
    self.push_navigation_stack(RouteId::SearchCollection, ActiveBlock::SearchCollection);
    self.display_revisions.bump(DisplayDomain::Search);
  }

  /// `a` or `A` on a collection row: its tracks join the queue once they are listed.
  pub(crate) fn queue_search_collection(&mut self, collection: SearchCollection) {
    self.set_status_message(format!("Loading {}", collection.title), 3);
    self.start_collection_load(collection, CollectionPurpose::QueueAll);
  }

  fn start_collection_load(&mut self, collection: SearchCollection, purpose: CollectionPurpose) {
    self.collection_load_generation += 1;
    let generation = self.collection_load_generation;
    self.collection_loads.push(CollectionLoad {
      generation,
      collection: collection.clone(),
      purpose,
      tracks: CollectionTracks::Loading,
    });
    self.dispatch_without_spinner(IoEvent::GetCollectionTracks(collection, generation));
  }

  /// The generation of the newest collection track-list request, for tests that answer it.
  #[cfg(test)]
  pub(crate) fn latest_collection_request(&self) -> u64 {
    self.collection_load_generation
  }

  /// The collection the Album/set detail shows, when that screen is open.
  pub(crate) fn search_collection_load(&self) -> Option<&CollectionLoad> {
    self
      .collection_loads
      .iter()
      .find(|load| load.purpose == CollectionPurpose::Show)
  }

  /// The tracks the detail lists; empty while they load or after they failed.
  pub(crate) fn search_collection_tracks(&self) -> &[TrackInfo] {
    match self.search_collection_load().map(|load| &load.tracks) {
      Some(CollectionTracks::Ready(tracks)) => tracks,
      _ => &[],
    }
  }

  /// Esc on the detail: drops its track list and pops its screen.
  pub(crate) fn close_search_collection(&mut self) {
    self
      .collection_loads
      .retain(|load| load.purpose != CollectionPurpose::Show);
    self.pop_navigation_stack();
    self.display_revisions.bump(DisplayDomain::Search);
  }

  /// Stores a collection's listed tracks under its generation. A detail shows them; a queue
  /// request queues them all, or reports its failure. Returns whether a request matched.
  pub(crate) fn set_collection_tracks(
    &mut self,
    generation: u64,
    outcome: Result<Vec<TrackInfo>, String>,
  ) -> bool {
    let Some(position) = self
      .collection_loads
      .iter()
      .position(|load| load.generation == generation)
    else {
      return false;
    };
    match self.collection_loads[position].purpose {
      CollectionPurpose::Show => {
        let load = &mut self.collection_loads[position];
        load.tracks = match outcome {
          Ok(tracks) => CollectionTracks::Ready(tracks),
          Err(reason) => CollectionTracks::Failed(reason),
        };
        self.view.collection_cursor = (!self.search_collection_tracks().is_empty()).then_some(0);
      }
      CollectionPurpose::QueueAll => {
        let load = self.collection_loads.remove(position);
        match outcome {
          Ok(tracks) => self.queue_collection_tracks(&load.collection.title, &tracks),
          Err(reason) => {
            self.set_error_status_message(format!("{}: failed: {reason}", load.collection.title), 6)
          }
        }
      }
    }
    self.display_revisions.bump(DisplayDomain::Search);
    true
  }

  /// `A` on the detail: every listed track joins the queue.
  pub(crate) fn queue_open_collection_tracks(&mut self) {
    let tracks = self.search_collection_tracks().to_vec();
    let title = self
      .search_collection_load()
      .map(|load| load.collection.title.clone())
      .unwrap_or_default();
    self.queue_collection_tracks(&title, &tracks);
  }

  /// Appends the tracks that have a source URI to the user queue and says how many went in.
  fn queue_collection_tracks(&mut self, title: &str, tracks: &[TrackInfo]) {
    let mut queued = 0;
    for track in tracks {
      if let Some(item) = Self::queue_item_for_track(track) {
        self.play_queue.enqueue(item);
        queued += 1;
      }
    }
    if queued == tracks.len() {
      self.set_status_message(format!("Queued {queued} tracks from {title}"), 3);
    } else {
      self.set_status_message(
        format!("Queued {queued} of {} tracks from {title}", tracks.len()),
        4,
      );
    }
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
  pub(super) fn queue_item_for_track(track: &TrackInfo) -> Option<crate::core::engine::QueueItem> {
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
    self.remember_track_art(track);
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
    self.remember_track_art(track);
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
      Ok(message) => {
        self.set_status_message(message, 4);
        self.offline_entry_added(crate::core::cross_playlists::DEFAULT_PLAYLIST);
      }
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

  fn collection(title: &str, track_count: Option<usize>) -> SearchCollection {
    SearchCollection {
      site: SearchSite::Bandcamp,
      title: title.to_string(),
      artist: "Band".to_string(),
      track_count,
      url: format!("https://band.bandcamp.com/album/{title}"),
    }
  }

  #[test]
  fn a_box_lists_its_tracks_first_and_then_its_collections() {
    let mut app = App::default();
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_answer(
      1,
      SearchSite::Bandcamp,
      Ok((
        vec![track("t1"), track("t2")],
        vec![collection("album", Some(9))],
      )),
    );

    assert_eq!(app.multi_search_row_count(SearchSite::Bandcamp), 3);
    assert!(matches!(
      app.multi_search_row(SearchSite::Bandcamp, 1),
      Some(MultiSearchRow::Track(t)) if t.name == "t2"
    ));
    assert!(matches!(
      app.multi_search_row(SearchSite::Bandcamp, 2),
      Some(MultiSearchRow::Collection(c)) if c.title == "album"
    ));
    assert!(app.multi_search_row(SearchSite::Bandcamp, 3).is_none());
  }

  #[test]
  fn a_failed_source_keeps_no_collections() {
    let mut app = App::default();
    app.start_multi_source_search("kygo".to_string());
    app.set_multi_source_answer(1, SearchSite::Bandcamp, Err("down".to_string()));
    assert!(app
      .multi_search_collections(SearchSite::Bandcamp)
      .is_empty());
  }

  #[test]
  fn opening_a_collection_pushes_its_detail_and_closing_it_returns_to_the_results() {
    let mut app = App::default();
    app.switch_view(View::Search);
    app.start_multi_source_search("kygo".to_string());
    app.open_search_collection(collection("album", Some(2)));

    assert_eq!(app.get_current_route().id, RouteId::SearchCollection);
    let load = app.search_collection_load().expect("the detail is open");
    assert_eq!(load.tracks, CollectionTracks::Loading);

    app.close_search_collection();

    assert_eq!(app.get_current_route().id, RouteId::Search);
    assert!(app.search_collection_load().is_none());
  }

  #[test]
  fn a_listed_collection_shows_its_tracks_and_puts_the_cursor_on_the_first() {
    let mut app = App::default();
    app.open_search_collection(collection("album", None));
    let generation = app.collection_load_generation;

    assert!(app.set_collection_tracks(generation, Ok(vec![track("a"), track("b")])));

    assert_eq!(app.search_collection_tracks().len(), 2);
    assert_eq!(app.view.collection_cursor, Some(0));
  }

  #[test]
  fn a_failed_listing_is_the_detail_failure_text() {
    let mut app = App::default();
    app.open_search_collection(collection("album", None));
    let generation = app.collection_load_generation;

    app.set_collection_tracks(generation, Err("yt-dlp failed".to_string()));

    assert_eq!(
      app.search_collection_load().map(|load| load.tracks.clone()),
      Some(CollectionTracks::Failed("yt-dlp failed".to_string()))
    );
    assert!(app.search_collection_tracks().is_empty());
  }

  #[test]
  fn queueing_a_collection_queues_every_listed_track_without_opening_the_detail() {
    let mut app = App::default();
    app.switch_view(View::Search);
    app.start_multi_source_search("kygo".to_string());
    app.queue_search_collection(collection("album", None));
    let generation = app.collection_load_generation;

    app.set_collection_tracks(generation, Ok(vec![track("a"), track("b"), track("c")]));

    assert_eq!(app.play_queue().user_len(), 3);
    assert!(app.search_collection_load().is_none());
    assert_eq!(app.get_current_route().id, RouteId::Search);
  }

  #[test]
  fn a_queue_request_that_fails_queues_nothing() {
    let mut app = App::default();
    app.queue_search_collection(collection("album", None));
    let generation = app.collection_load_generation;

    app.set_collection_tracks(generation, Err("no network".to_string()));

    assert_eq!(app.play_queue().user_len(), 0);
  }

  #[test]
  fn a_listing_for_an_unknown_generation_is_dropped() {
    let mut app = App::default();
    app.open_search_collection(collection("album", None));
    assert!(!app.set_collection_tracks(999, Ok(vec![track("a")])));
    assert!(matches!(
      app.search_collection_load().map(|load| &load.tracks),
      Some(CollectionTracks::Loading)
    ));
  }

  fn bandcamp_track(slug: &str) -> TrackInfo {
    let page = format!("https://band.bandcamp.com/track/{slug}");
    TrackInfo {
      uri: Some(
        crate::infra::youtube::site::Site::Bandcamp
          .page_uri(&page)
          .unwrap(),
      ),
      duration_ms: 0,
      ..track(slug)
    }
  }

  fn bandcamp_page(slug: &str) -> String {
    format!("https://band.bandcamp.com/track/{slug}")
  }

  #[test]
  fn a_bandcamp_length_fills_only_its_own_row_and_clears_its_pending_mark() {
    let mut app = App::default();
    app.start_multi_source_search("band".to_string());
    app.set_multi_source_answer(
      1,
      SearchSite::Bandcamp,
      Ok((vec![bandcamp_track("one"), bandcamp_track("two")], vec![])),
    );
    app.request_bandcamp_durations();
    let (one, two) = (bandcamp_page("one"), bandcamp_page("two"));
    let pending = |app: &App, page: &str| {
      app.multi_search().unwrap().duration_pending(Some(
        &crate::infra::youtube::site::Site::Bandcamp
          .page_uri(page)
          .unwrap(),
      ))
    };
    assert!(pending(&app, &one) && pending(&app, &two));

    assert!(app.set_multi_source_duration(1, &one, Some(61_000)));
    let rows = app.multi_search_items(SearchSite::Bandcamp);
    assert_eq!((rows[0].duration_ms, rows[1].duration_ms), (61_000, 0));
    assert!(!pending(&app, &one) && pending(&app, &two));

    // A failed read leaves its row without a length and no longer pending.
    assert!(app.set_multi_source_duration(1, &two, None));
    let rows = app.multi_search_items(SearchSite::Bandcamp);
    assert_eq!(rows[1].duration_ms, 0);
    assert!(!pending(&app, &two));
  }

  #[test]
  fn a_bandcamp_length_for_an_older_search_is_dropped() {
    let mut app = App::default();
    app.start_multi_source_search("band".to_string());
    app.set_multi_source_answer(
      1,
      SearchSite::Bandcamp,
      Ok((vec![bandcamp_track("one")], vec![])),
    );
    app.request_bandcamp_durations();
    // A newer search replaces the first one on screen before its lengths arrive.
    app.start_multi_source_search("other".to_string());
    app.set_multi_source_answer(
      2,
      SearchSite::Bandcamp,
      Ok((vec![bandcamp_track("one")], vec![])),
    );

    assert!(!app.set_multi_source_duration(1, &bandcamp_page("one"), Some(61_000)));
    assert_eq!(
      app.multi_search_items(SearchSite::Bandcamp)[0].duration_ms,
      0
    );
    // The newer search accepts a write for its own generation.
    assert!(app.set_multi_source_duration(2, &bandcamp_page("one"), Some(61_000)));
    assert_eq!(
      app.multi_search_items(SearchSite::Bandcamp)[0].duration_ms,
      61_000
    );
  }

  #[test]
  fn a_bandcamp_row_with_a_known_length_keeps_it_on_the_queue_entry() {
    let mut track = bandcamp_track("one");
    track.duration_ms = 200_000;
    let item = App::queue_item_for_track(&track).unwrap();
    assert_eq!(item.duration_ms, Some(200_000));
    let unknown = App::queue_item_for_track(&bandcamp_track("two")).unwrap();
    assert_eq!(unknown.duration_ms, None);
  }

  #[test]
  fn box_indices_follow_the_draw_order() {
    for (position, site) in SearchSite::ALL.iter().enumerate() {
      assert_eq!(site.index(), position);
    }
  }
}
