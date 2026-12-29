//! The play queue in two parts, and the rules that keep it filled.
//!
//! * The **user queue** holds what the user chose: a playlist's tracks or picks from search.
//! * The **algo buffer** below it is a short rolling lookahead (3 to 5 tracks) that the
//!   recommenders of YouTube Music and SoundCloud fill.
//!
//! Three modes decide when the recommenders are used:
//!
//! * [`AlgoMode::Zero`]: playlists and picks only; nothing is suggested.
//! * [`AlgoMode::Partial`]: the user queue and suggestions take turns. After each track of the
//!   user queue comes a suggestion based on that track; once the user queue is empty the
//!   suggestions continue from the last tracks played.
//! * [`AlgoMode::Total`]: a mix; the recommenders choose every track.
//!
//! What was started decides which modes are reachable ([`QueueContext`]): a playlist or picks
//! switch between Partial and Zero, a mix always runs in Total.
//!
//! The [`Engine`] picks which recommenders fill the buffer: both in turn (1:1), or one only.
//!
//! Everything here is pure: no network, no player. The app asks [`PlayQueue::refill_request`]
//! (the buffer a mix, or the end of a playlist, plays from) and [`PlayQueue::seed_requests`]
//! (the suggestion after each upcoming track of the user queue) what to fetch, fetches it, and
//! hands the results to [`PlayQueue::accept_refill`] and [`PlayQueue::accept_seed_suggestions`].
//! Each request carries a generation number; results for an older generation (the user
//! rerolled, switched engine or mode meanwhile) are dropped.

// The queue, startup and search screens adopt this module; until they do, nothing calls it.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::cross_playlists::CandidateSite;
use super::mix::{identity_key, MixCandidate};

/// How many of the most recent plays the buffer must not repeat.
pub const RECENT_WINDOW: usize = 30;
/// The buffer size when the configuration does not set one.
pub const DEFAULT_BUFFER_SIZE: usize = 4;
/// The smallest and largest buffer size the configuration may set.
pub const BUFFER_SIZE_RANGE: (usize, usize) = (3, 5);
/// In partial mode, the buffer is filled once the user queue is down to this many tracks.
pub const PARTIAL_REFILL_AT: usize = 1;
/// How many tracks from the end of the user's picks seed the recommenders.
pub const SEED_COUNT: usize = 2;
/// How many upcoming tracks of the user queue have their suggestion fetched ahead of time.
pub const SEED_WINDOW: usize = 20;
/// How many suggestions are kept for one track of the user queue.
pub const SEED_LIST_CAP: usize = 10;
/// How many unused suggestions of tracks already played are kept as fallbacks.
const SPARE_CAP: usize = 30;
/// Two copies whose durations differ by more than this are different recordings.
const SAME_RECORDING_TOLERANCE_MS: u64 = 5_000;

/// When the algo buffer is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlgoMode {
  /// Playlists and picks only.
  Zero,
  /// The user's picks first, then the recommenders continue from them.
  #[default]
  Partial,
  /// A cold start from a mix.
  Total,
}

/// What the queue was started from. It decides which modes are reachable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QueueContext {
  /// A playlist, or picks from search and lists: Partial or Zero.
  #[default]
  List,
  /// A mix: always Total.
  Mix,
}

impl QueueContext {
  /// The modes this context can run in, in the order the mode key steps through them.
  pub fn allowed_modes(self) -> &'static [AlgoMode] {
    match self {
      QueueContext::List => &[AlgoMode::Partial, AlgoMode::Zero],
      QueueContext::Mix => &[AlgoMode::Total],
    }
  }

  /// `mode` if this context allows it, else the context's first mode.
  pub fn clamp(self, mode: AlgoMode) -> AlgoMode {
    let allowed = self.allowed_modes();
    if allowed.contains(&mode) {
      mode
    } else {
      allowed[0]
    }
  }
}

impl AlgoMode {
  pub fn label(self) -> &'static str {
    match self {
      AlgoMode::Zero => "Zero",
      AlgoMode::Partial => "Partial",
      AlgoMode::Total => "Total",
    }
  }

  /// Parses the configuration value (`zero`, `partial`, `total`), case-insensitively.
  pub fn from_config_str(value: &str) -> Option<Self> {
    match value.trim().to_ascii_lowercase().as_str() {
      "zero" => Some(AlgoMode::Zero),
      "partial" => Some(AlgoMode::Partial),
      "total" => Some(AlgoMode::Total),
      _ => None,
    }
  }
}

/// How the play queue repeats. `List` replays a playlist's tracks once the user queue runs out
/// (dealt again in a random order when it was shuffled), outside a mix; `Track` replays the
/// track that is playing when it ends on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlayRepeat {
  #[default]
  Off,
  List,
  Track,
}

impl PlayRepeat {
  /// The next mode in the cycle Off, List, Track.
  pub fn next(self) -> Self {
    match self {
      PlayRepeat::Off => PlayRepeat::List,
      PlayRepeat::List => PlayRepeat::Track,
      PlayRepeat::Track => PlayRepeat::Off,
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      PlayRepeat::Off => "off",
      PlayRepeat::List => "list",
      PlayRepeat::Track => "track",
    }
  }
}

/// Which recommenders fill the algo buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Engine {
  /// YouTube Music and SoundCloud in turn, one track each.
  #[default]
  #[serde(rename = "alternate")]
  Alternate,
  #[serde(rename = "youtube")]
  YouTubeOnly,
  #[serde(rename = "soundcloud")]
  SoundCloudOnly,
}

impl Engine {
  /// The next engine in the cycle 1:1, YouTube Music only, SoundCloud only.
  pub fn next(self) -> Self {
    match self {
      Engine::Alternate => Engine::YouTubeOnly,
      Engine::YouTubeOnly => Engine::SoundCloudOnly,
      Engine::SoundCloudOnly => Engine::Alternate,
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      Engine::Alternate => "1:1 YT↔SC",
      Engine::YouTubeOnly => "YT only",
      Engine::SoundCloudOnly => "SC only",
    }
  }

  /// The recommenders this engine asks, in the order they take turns.
  pub fn sites(self) -> &'static [CandidateSite] {
    match self {
      Engine::Alternate => &[CandidateSite::YouTube, CandidateSite::SoundCloud],
      Engine::YouTubeOnly => &[CandidateSite::YouTube],
      Engine::SoundCloudOnly => &[CandidateSite::SoundCloud],
    }
  }

  /// Parses the configuration value (`alternate`, `youtube`, `soundcloud`), case-insensitively.
  pub fn from_config_str(value: &str) -> Option<Self> {
    match value.trim().to_ascii_lowercase().as_str() {
      "alternate" | "1:1" | "blend" => Some(Engine::Alternate),
      "youtube" | "ytm" => Some(Engine::YouTubeOnly),
      "soundcloud" | "sc" => Some(Engine::SoundCloudOnly),
      _ => None,
    }
  }
}

/// Where a queued track came from; the queue view shows it as a hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
  /// Picked by hand (search, a track of a list).
  Pick,
  /// One track of the named playlist.
  Playlist(String),
  /// Suggested by a recommender; `hint` says which list (for example "SC Related").
  Recommended { site: CandidateSite, hint: String },
}

/// One track in the queue. `site` is the copy that will play; playlist tracks are resolved to a
/// copy (Bandcamp first) before they are queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueItem {
  pub site: CandidateSite,
  pub uri: String,
  pub artist: String,
  pub title: String,
  pub duration_ms: Option<u64>,
  pub origin: Origin,
}

impl QueueItem {
  /// A recommender's suggestion as a queue item.
  pub fn recommended(site: CandidateSite, candidate: MixCandidate, hint: &str) -> Self {
    QueueItem {
      site,
      uri: candidate.uri,
      artist: candidate.artist,
      title: candidate.title,
      duration_ms: candidate.duration_ms,
      origin: Origin::Recommended {
        site,
        hint: hint.to_string(),
      },
    }
  }

  fn identity(&self) -> Identity {
    Identity::new(&self.artist, &self.title, self.duration_ms)
  }

  /// Bandcamp has no recommender: a Bandcamp seed has to be looked up on YouTube Music or
  /// SoundCloud by artist and title first (the lookup does not change what plays).
  pub fn needs_seed_bridge(&self) -> bool {
    self.site == CandidateSite::Bandcamp
  }
}

/// Normalised artist and title, plus the duration when known: two entries are the same recording
/// when the keys match and the durations (if both are known) are within a few seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
  key: String,
  duration_ms: Option<u64>,
}

impl Identity {
  fn new(artist: &str, title: &str, duration_ms: Option<u64>) -> Self {
    Identity {
      key: identity_key(artist, title),
      duration_ms,
    }
  }

  fn same_recording(&self, other: &Identity) -> bool {
    if self.key != other.key {
      return false;
    }
    match (self.duration_ms, other.duration_ms) {
      (Some(a), Some(b)) => a.abs_diff(b) <= SAME_RECORDING_TOLERANCE_MS,
      _ => true,
    }
  }
}

/// What the app should fetch to fill the buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefillRequest {
  /// Pass back to [`PlayQueue::accept_refill`] or [`PlayQueue::refill_failed`].
  pub generation: u64,
  /// The recommenders to ask, in the order they take turns.
  pub sites: Vec<CandidateSite>,
  /// The tracks to continue from, oldest first. Empty means a cold start: draw from the
  /// personalised mixes (YouTube Music Supermix, SoundCloud Mixed for You), or from history and
  /// playlist entries when signed out or offline.
  pub seeds: Vec<QueueItem>,
  /// How many tracks the buffer still needs.
  pub count: usize,
}

/// The queue: now playing, the user queue, the algo buffer, and the recent plays.
#[derive(Debug, Clone)]
pub struct PlayQueue {
  mode: AlgoMode,
  engine: Engine,
  buffer_size: usize,
  now: Option<QueueItem>,
  user: VecDeque<QueueItem>,
  algo: VecDeque<QueueItem>,
  recent: VecDeque<Identity>,
  generation: u64,
  pending: bool,
  /// Whose turn it is next in the 1:1 alternation (index into `engine.sites()`).
  turn: usize,
  repeat: PlayRepeat,
  /// The playlist the user queue was started from, replayed by [`PlayRepeat::List`].
  origin: Vec<QueueItem>,
  context: QueueContext,
  /// The playlist was dealt in a random order; a list repeat deals it again.
  shuffled: bool,
  /// Partial mode: the suggestions for each track of the user queue, by the track's URI.
  pool: HashMap<String, VecDeque<QueueItem>>,
  /// The URIs whose suggestions were requested and have not arrived yet.
  requested: HashSet<String>,
  /// Unused suggestions of tracks already played: the fallback when a track's own list is empty.
  spare: VecDeque<QueueItem>,
  /// The URI of the user-queue track playing now, whose suggestion plays next (Partial mode).
  pending_seed: Option<String>,
}

/// One track of the user queue whose suggestions should be fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedRequest {
  /// Pass back to [`PlayQueue::accept_seed_suggestions`] or [`PlayQueue::seed_failed`].
  pub generation: u64,
  /// The track the suggestions continue from.
  pub seed: QueueItem,
  /// The recommenders to ask, in the order they take turns.
  pub sites: Vec<CandidateSite>,
}

impl PlayQueue {
  pub fn new(mode: AlgoMode, engine: Engine, buffer_size: usize) -> Self {
    let (low, high) = BUFFER_SIZE_RANGE;
    PlayQueue {
      mode,
      engine,
      buffer_size: buffer_size.clamp(low, high),
      now: None,
      user: VecDeque::new(),
      algo: VecDeque::new(),
      recent: VecDeque::new(),
      generation: 0,
      pending: false,
      turn: 0,
      repeat: PlayRepeat::Off,
      origin: Vec::new(),
      context: QueueContext::List,
      shuffled: false,
      pool: HashMap::new(),
      requested: HashSet::new(),
      spare: VecDeque::new(),
      pending_seed: None,
    }
  }

  pub fn context(&self) -> QueueContext {
    self.context
  }

  pub fn mode(&self) -> AlgoMode {
    self.mode
  }

  pub fn repeat(&self) -> PlayRepeat {
    self.repeat
  }

  /// Cycles Off, List, Track; returns the new mode.
  pub fn cycle_repeat(&mut self) -> PlayRepeat {
    self.repeat = self.repeat.next();
    self.repeat
  }

  /// Whether the playlist list repeats: a playlist was started (not a mix) and repeat is on.
  pub fn list_repeats(&self) -> bool {
    self.context == QueueContext::List && self.repeat == PlayRepeat::List && !self.origin.is_empty()
  }

  /// Whether a track that ends on its own plays again.
  pub fn repeat_track_replays(&self) -> bool {
    self.repeat == PlayRepeat::Track && self.now.is_some()
  }

  pub fn engine(&self) -> Engine {
    self.engine
  }

  pub fn buffer_size(&self) -> usize {
    self.buffer_size
  }

  pub fn now_playing(&self) -> Option<&QueueItem> {
    self.now.as_ref()
  }

  pub fn user_queue(&self) -> impl Iterator<Item = &QueueItem> {
    self.user.iter()
  }

  pub fn algo_buffer(&self) -> impl Iterator<Item = &QueueItem> {
    self.algo.iter()
  }

  pub fn user_len(&self) -> usize {
    self.user.len()
  }

  pub fn algo_len(&self) -> usize {
    self.algo.len()
  }

  /// Whether a refill is out and not yet answered.
  pub fn refill_pending(&self) -> bool {
    self.pending
  }

  /// Throws the buffer away and makes any refill in flight stale.
  fn invalidate_buffer(&mut self) {
    self.algo.clear();
    self.generation += 1;
    self.pending = false;
    self.turn = 0;
    self.pool.clear();
    self.requested.clear();
    self.spare.clear();
  }

  /// A pick from search, queued at the end of the user queue. The mode stays: in a mix the
  /// pick plays after the earlier picks and the mix continues after it.
  pub fn enqueue(&mut self, item: QueueItem) {
    self.user.push_back(item);
  }

  /// A pick from search that plays next (Enter on a result), before any pending suggestion.
  pub fn play_next(&mut self, item: QueueItem) {
    self.pending_seed = None;
    self.user.push_front(item);
  }

  /// Starts a playlist in file order: its tracks become the user queue, in partial mode.
  pub fn start_playlist(&mut self, tracks: Vec<QueueItem>) {
    self.begin_list(tracks, false);
  }

  /// Starts a playlist dealt in a random order, in partial mode. A list repeat deals it again.
  pub fn start_shuffled_playlist(&mut self, mut tracks: Vec<QueueItem>) {
    use rand::seq::SliceRandom;
    let origin = tracks.clone();
    tracks.shuffle(&mut rand::rng());
    self.begin_list(tracks, true);
    self.origin = origin;
  }

  /// Shuffles the remaining user-queued playlist tracks in place, or restores the original
  /// unplayed order when already shuffled. Returns `Some(new_shuffled_state)` when the queue
  /// held a shuffleable list, or `None` when nothing could be shuffled.
  pub fn toggle_playlist_shuffle(&mut self) -> Option<bool> {
    use rand::seq::SliceRandom;
    if self.user.is_empty() {
      return None;
    }
    if self.shuffled && !self.origin.is_empty() {
      let mut remaining: Vec<QueueItem> = self.user.drain(..).collect();
      let rank = |item: &QueueItem| {
        self
          .origin
          .iter()
          .position(|o| o.uri == item.uri)
          .unwrap_or(usize::MAX)
      };
      remaining.sort_by_key(rank);
      self.user = remaining.into();
      self.shuffled = false;
    } else {
      let mut remaining: Vec<QueueItem> = self.user.drain(..).collect();
      if self.origin.is_empty() {
        self.origin = remaining.clone();
      }
      remaining.shuffle(&mut rand::rng());
      self.user = remaining.into();
      self.shuffled = true;
    }
    self.invalidate_buffer();
    Some(self.shuffled)
  }

  fn begin_list(&mut self, tracks: Vec<QueueItem>, shuffled: bool) {
    self.context = QueueContext::List;
    self.mode = AlgoMode::Partial;
    self.shuffled = shuffled;
    self.pending_seed = None;
    self.origin = tracks.clone();
    self.user = tracks.into();
    self.invalidate_buffer();
  }

  /// Starts a mix: the user queue is emptied and the mode becomes total. A platform's own mix
  /// locks the engine to that platform; the 1:1 mixes pass `None` and keep the engine.
  pub fn start_mix(&mut self, engine: Option<Engine>) {
    self.context = QueueContext::Mix;
    self.mode = AlgoMode::Total;
    self.shuffled = false;
    self.pending_seed = None;
    if let Some(engine) = engine {
      self.engine = engine;
    }
    self.user.clear();
    self.origin.clear();
    self.invalidate_buffer();
  }

  /// Puts a saved queue back: the modes, and `picks` as the user queue. Nothing is playing and
  /// the suggestions are empty until the next refill; the playlist a list repeat would replay is
  /// not kept, so a list repeat starts off after a restore.
  pub fn restore(
    &mut self,
    mode: AlgoMode,
    engine: Engine,
    repeat: PlayRepeat,
    picks: Vec<QueueItem>,
  ) {
    self.context = if mode == AlgoMode::Total {
      QueueContext::Mix
    } else {
      QueueContext::List
    };
    self.mode = mode;
    self.shuffled = false;
    self.pending_seed = None;
    self.engine = engine;
    self.repeat = repeat;
    self.now = None;
    self.origin.clear();
    self.user = picks.into();
    self.invalidate_buffer();
  }

  /// Empties the user queue (the playing track and the suggestions stay). A playlist's list
  /// repeat stops too, so the cleared tracks do not come back.
  pub fn clear_user(&mut self) {
    self.user.clear();
    self.origin.clear();
    self.pool.clear();
    self.requested.clear();
  }

  /// Moves suggestion `index` to the end of the user queue. Returns whether it existed.
  pub fn promote_algo(&mut self, index: usize) -> bool {
    match self.algo.remove(index) {
      Some(item) => {
        self.enqueue(item);
        true
      }
      None => false,
    }
  }

  /// Makes row `index` (user queue first, then suggestions) the next track: the rows before it
  /// in the user queue go, and for a suggestion the whole user queue and the suggestions before
  /// it go. Returns whether the row existed.
  pub fn skip_to(&mut self, index: usize) -> bool {
    self.pending_seed = None;
    let user_len = self.user.len();
    if index < user_len {
      self.user.drain(..index);
      true
    } else if index - user_len < self.algo.len() {
      self.user.clear();
      self.algo.drain(..index - user_len);
      true
    } else {
      false
    }
  }

  /// Puts the copy `new` on `site` in place of the copy `old` wherever the queue holds it: the
  /// track playing now, the waiting tracks, a repeated list, and the suggestions kept for it.
  /// `key` is the track's [`identity_key`]: a wrong link can put one copy on two tracks, and the
  /// other track keeps it.
  pub fn replace_copy(&mut self, key: &str, old: &str, new: &str, site: CandidateSite) {
    let items = self
      .now
      .iter_mut()
      .chain(self.user.iter_mut())
      .chain(self.algo.iter_mut())
      .chain(self.origin.iter_mut())
      .chain(self.spare.iter_mut())
      .chain(self.pool.values_mut().flatten());
    for item in
      items.filter(|item| item.uri == old && identity_key(&item.artist, &item.title) == key)
    {
      item.uri = new.to_string();
      item.site = site;
    }
    if self.pending_seed.as_deref() == Some(old) {
      self.pending_seed = Some(new.to_string());
    }
    if let Some(own) = self.pool.remove(old) {
      self.pool.insert(new.to_string(), own);
    }
  }

  /// Starts a platform's mix with its own tracks as the user queue: the mode becomes total, so
  /// the recommenders continue the mix after its last track.
  pub fn start_mix_tracks(&mut self, engine: Option<Engine>, tracks: Vec<QueueItem>) {
    self.start_mix(engine);
    self.user = tracks.into();
  }

  /// Moves to the next track and returns it. The track that was playing goes into the recent
  /// plays. Zero mode plays the user queue alone. Partial mode plays, after each user-queue
  /// track, a suggestion based on it (its own list, else a spare one, else none: the next
  /// user-queue track plays instead of waiting), and the buffer once the user queue is empty.
  /// Total mode plays the user queue (the mix's opening and picks), then the buffer.
  pub fn advance(&mut self) -> Option<&QueueItem> {
    if let Some(done) = self.now.take() {
      self.remember(&done);
    }
    if self.list_repeats() && self.user.is_empty() {
      self.deal_origin_again();
    }
    let seed = self.pending_seed.take();
    let next = match self.mode {
      AlgoMode::Zero => self.user.pop_front(),
      AlgoMode::Total => self.user.pop_front().or_else(|| self.algo.pop_front()),
      AlgoMode::Partial => {
        let suggestion = seed.and_then(|uri| self.take_suggestion(&uri));
        match suggestion {
          Some(item) => Some(item),
          None => match self.user.pop_front() {
            Some(item) => {
              self.pending_seed = Some(item.uri.clone());
              Some(item)
            }
            None => self.algo.pop_front(),
          },
        }
      }
    };
    self.now = next;
    self.now.as_ref()
  }

  /// Refills the user queue from the playlist for a list repeat, in a new random order when the
  /// playlist was shuffled.
  fn deal_origin_again(&mut self) {
    let mut tracks = self.origin.clone();
    if self.shuffled {
      use rand::seq::SliceRandom;
      tracks.shuffle(&mut rand::rng());
    }
    self.user = tracks.into();
  }

  /// The suggestion to play after the user-queue track `uri`: the first of its own list that is
  /// not already known, else the first such spare. The rest of its list becomes spares.
  fn take_suggestion(&mut self, uri: &str) -> Option<QueueItem> {
    let own = self.pool.remove(uri).unwrap_or_default();
    self.requested.remove(uri);
    let mut chosen = None;
    for item in own {
      if chosen.is_none() && !self.is_known(&item.identity()) {
        chosen = Some(item);
      } else if self.spare.len() < SPARE_CAP {
        self.spare.push_back(item);
      }
    }
    if chosen.is_some() {
      return chosen;
    }
    while let Some(item) = self.spare.pop_front() {
      if !self.is_known(&item.identity()) {
        return Some(item);
      }
    }
    None
  }

  /// The suggestion that would play after the user-queue track `uri`, for the queue view.
  pub fn suggestion_after(&self, uri: &str) -> Option<&QueueItem> {
    self
      .pool
      .get(uri)?
      .iter()
      .find(|item| !self.is_known(&item.identity()))
  }

  /// Partial mode: the user-queue tracks within [`SEED_WINDOW`] of the front (and the track
  /// playing now, while its suggestion is still due) that have no suggestions yet. Each is
  /// handed out once, until it arrives, fails or the queue changes.
  pub fn seed_requests(&mut self) -> Vec<SeedRequest> {
    if self.mode != AlgoMode::Partial {
      return Vec::new();
    }
    let playing = self
      .pending_seed
      .as_ref()
      .and_then(|uri| self.now.as_ref().filter(|now| &now.uri == uri));
    let wanted: Vec<QueueItem> = playing
      .into_iter()
      .chain(self.user.iter().take(SEED_WINDOW))
      .filter(|item| !self.pool.contains_key(&item.uri) && !self.requested.contains(&item.uri))
      .cloned()
      .collect();
    let sites = self.engine.sites().to_vec();
    wanted
      .into_iter()
      .map(|seed| {
        self.requested.insert(seed.uri.clone());
        SeedRequest {
          generation: self.generation,
          seed,
          sites: sites.clone(),
        }
      })
      .collect()
  }

  /// The recommenders' answer for one seed: each site's ranked list and its hint. The lists
  /// are merged in the engine's turns, without known tracks or repeats, up to
  /// [`SEED_LIST_CAP`]. Returns how many were kept; a stale generation keeps nothing.
  pub fn accept_seed_suggestions(
    &mut self,
    generation: u64,
    seed_uri: &str,
    lists: Vec<(CandidateSite, String, Vec<MixCandidate>)>,
  ) -> usize {
    if generation != self.generation {
      return 0;
    }
    self.requested.remove(seed_uri);
    let mut queues: Vec<(CandidateSite, String, VecDeque<MixCandidate>)> = self
      .engine
      .sites()
      .iter()
      .filter_map(|site| {
        lists
          .iter()
          .find(|(s, _, _)| s == site)
          .map(|(s, hint, list)| (*s, hint.clone(), list.iter().cloned().collect()))
      })
      .collect();
    let mut merged: VecDeque<QueueItem> = VecDeque::new();
    let mut seen: Vec<Identity> = Vec::new();
    let mut dry_turns = 0;
    let mut turn = 0;
    while merged.len() < SEED_LIST_CAP && !queues.is_empty() && dry_turns < queues.len() {
      let index = turn % queues.len();
      turn += 1;
      let (site, hint, list) = &mut queues[index];
      let mut taken = false;
      while let Some(candidate) = list.pop_front() {
        let identity = Identity::new(&candidate.artist, &candidate.title, candidate.duration_ms);
        if self.is_known(&identity) || seen.iter().any(|s| s.same_recording(&identity)) {
          continue;
        }
        seen.push(identity);
        merged.push_back(QueueItem::recommended(*site, candidate, hint));
        taken = true;
        break;
      }
      if taken {
        dry_turns = 0;
      } else {
        dry_turns += 1;
      }
    }
    let kept = merged.len();
    self.pool.insert(seed_uri.to_string(), merged);
    kept
  }

  /// The fetch for one seed failed; a later [`Self::seed_requests`] may ask again.
  pub fn seed_failed(&mut self, generation: u64, seed_uri: &str) {
    if generation == self.generation {
      self.requested.remove(seed_uri);
    }
  }

  /// The move at the end of a track that ended on its own: under [`PlayRepeat::Track`] the same
  /// track plays again. A manual skip always moves on ([`Self::advance`]).
  pub fn advance_after_end(&mut self) -> Option<&QueueItem> {
    if self.repeat_track_replays() {
      return self.now.as_ref();
    }
    self.advance()
  }

  fn remember(&mut self, item: &QueueItem) {
    self.recent.push_back(item.identity());
    while self.recent.len() > RECENT_WINDOW {
      self.recent.pop_front();
    }
  }

  /// Steps to the next mode the context allows (Partial and Zero for a playlist; a mix stays
  /// in Total). Returns the mode now in force.
  pub fn cycle_mode(&mut self) -> AlgoMode {
    let allowed = self.context.allowed_modes();
    let at = allowed.iter().position(|m| *m == self.mode).unwrap_or(0);
    self.set_mode(allowed[(at + 1) % allowed.len()]);
    self.mode
  }

  /// Whether the mode key can change anything: false in a mix.
  pub fn mode_can_change(&self) -> bool {
    self.context.allowed_modes().len() > 1
  }

  /// Sets `mode`, clamped to what the context allows.
  pub fn set_mode(&mut self, mode: AlgoMode) {
    let mode = self.context.clamp(mode);
    if mode != self.mode {
      self.mode = mode;
      self.invalidate_buffer();
    }
  }

  /// Cycles 1:1, YouTube Music only, SoundCloud only; the buffer is rebuilt for the new engine.
  pub fn cycle_engine(&mut self) -> Engine {
    self.set_engine(self.engine.next());
    self.engine
  }

  pub fn set_engine(&mut self, engine: Engine) {
    if engine != self.engine {
      self.engine = engine;
      self.invalidate_buffer();
    }
  }

  /// Throws the buffer away so the next refill builds a new one.
  pub fn reroll(&mut self) {
    self.invalidate_buffer();
  }

  /// Removes a track of the user queue. Returns it if the index was valid.
  pub fn remove_user(&mut self, index: usize) -> Option<QueueItem> {
    self.user.remove(index)
  }

  /// Removes a track of the buffer; the next refill tops it up again.
  pub fn remove_algo(&mut self, index: usize) -> Option<QueueItem> {
    self.algo.remove(index)
  }

  /// Moves a user-queue track one place up (`up`) or down. Returns its new index.
  pub fn move_user(&mut self, index: usize, up: bool) -> Option<usize> {
    let target = if up { index.checked_sub(1)? } else { index + 1 };
    if index >= self.user.len() || target >= self.user.len() {
      return None;
    }
    self.user.swap(index, target);
    Some(target)
  }

  /// What to fetch now, if anything. Marks the request as pending, so it is handed out once.
  pub fn refill_request(&mut self) -> Option<RefillRequest> {
    if self.pending || self.mode == AlgoMode::Zero {
      return None;
    }
    if self.mode == AlgoMode::Partial && self.user.len() > PARTIAL_REFILL_AT {
      return None;
    }
    if self.algo.len() >= self.buffer_size {
      return None;
    }
    let seeds = self.seeds();
    // Partial mode continues from the user's picks; with nothing picked there is nothing to
    // continue from yet.
    if self.mode == AlgoMode::Partial && seeds.is_empty() {
      return None;
    }
    self.pending = true;
    Some(RefillRequest {
      generation: self.generation,
      sites: self.engine.sites().to_vec(),
      seeds,
      count: self.buffer_size - self.algo.len(),
    })
  }

  /// The last tracks to continue from: the end of the user queue, then what is playing, then
  /// (in total mode, once it is under way) the end of the buffer.
  fn seeds(&self) -> Vec<QueueItem> {
    let mut chain: Vec<&QueueItem> = Vec::new();
    chain.extend(self.now.iter());
    chain.extend(self.user.iter());
    if self.mode == AlgoMode::Total {
      chain.extend(self.algo.iter());
    }
    let skip = chain.len().saturating_sub(SEED_COUNT);
    chain.into_iter().skip(skip).cloned().collect()
  }

  /// The recommenders' answer to a request. `lists` holds each site's ranked suggestions and the
  /// hint shown for them. Suggestions already queued, playing or among the recent plays are
  /// dropped; the rest are taken in turns per the engine until the buffer is full. Returns how
  /// many were added; a stale generation adds nothing.
  pub fn accept_refill(
    &mut self,
    generation: u64,
    lists: Vec<(CandidateSite, String, Vec<MixCandidate>)>,
  ) -> usize {
    if generation != self.generation {
      return 0;
    }
    self.pending = false;
    let sites = self.engine.sites();
    let mut queues: Vec<(CandidateSite, String, VecDeque<MixCandidate>)> = sites
      .iter()
      .map(|site| {
        lists
          .iter()
          .find(|(s, _, _)| s == site)
          .map(|(s, hint, list)| (*s, hint.clone(), list.iter().cloned().collect()))
          .unwrap_or((*site, String::new(), VecDeque::new()))
      })
      .collect();
    let mut added = 0;
    let mut dry_turns = 0;
    while self.algo.len() < self.buffer_size && dry_turns < queues.len() {
      let turn = self.turn % queues.len();
      self.turn = (self.turn + 1) % queues.len();
      let (site, hint, list) = &mut queues[turn];
      let mut taken = false;
      while let Some(candidate) = list.pop_front() {
        let identity = Identity::new(&candidate.artist, &candidate.title, candidate.duration_ms);
        if self.is_known(&identity) {
          continue;
        }
        self
          .algo
          .push_back(QueueItem::recommended(*site, candidate, hint));
        added += 1;
        taken = true;
        break;
      }
      if taken {
        dry_turns = 0;
      } else {
        dry_turns += 1;
      }
    }
    added
  }

  /// The fetch for a request failed; a later call to [`Self::refill_request`] may try again.
  pub fn refill_failed(&mut self, generation: u64) {
    if generation == self.generation {
      self.pending = false;
    }
  }

  fn is_known(&self, identity: &Identity) -> bool {
    self.recent.iter().any(|seen| seen.same_recording(identity))
      || self
        .now
        .iter()
        .chain(self.user.iter())
        .chain(self.algo.iter())
        .any(|item| item.identity().same_recording(identity))
  }
}

/// What a preview was opened on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewKind {
  /// A mix; `engine` is the locked engine of a platform's own mix, `None` for a 1:1 mix.
  Mix { engine: Option<Engine> },
  /// A playlist, played in zero mode on commit.
  Playlist { name: String },
}

/// The opening tracks of a mix or playlist, shown on the queue screen without touching what is
/// playing. Tracks can be dropped; committing replaces the live queue, discarding leaves it as
/// it was.
#[derive(Debug, Clone)]
pub struct Preview {
  pub title: String,
  /// Where the tracks come from, shown under the title.
  pub origin: String,
  pub kind: PreviewKind,
  items: Vec<QueueItem>,
}

/// How many opening tracks a preview shows.
pub const PREVIEW_RANGE: (usize, usize) = (5, 8);

impl Preview {
  pub fn new(title: String, origin: String, kind: PreviewKind, items: Vec<QueueItem>) -> Self {
    Preview {
      title,
      origin,
      kind,
      items,
    }
  }

  pub fn items(&self) -> &[QueueItem] {
    &self.items
  }

  pub fn drop_item(&mut self, index: usize) -> Option<QueueItem> {
    (index < self.items.len()).then(|| self.items.remove(index))
  }

  /// Replaces the preview's tracks (a reroll fetched a new opening).
  pub fn replace_items(&mut self, items: Vec<QueueItem>) {
    self.items = items;
  }

  /// Makes the preview the live queue. A playlist plays its tracks in zero mode; a mix starts in
  /// total mode with the previewed tracks first in the buffer's place (as the user queue, so the
  /// reviewed opening plays exactly as shown), and the recommenders continue after them.
  pub fn commit(self, queue: &mut PlayQueue) {
    match self.kind {
      PreviewKind::Playlist { .. } => queue.start_playlist(self.items),
      PreviewKind::Mix { engine } => {
        queue.start_mix(engine);
        queue.user = self.items.into();
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn item(site: CandidateSite, artist: &str, title: &str) -> QueueItem {
    QueueItem {
      site,
      uri: format!("{}{}-{}", site.scheme(), artist, title),
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      origin: Origin::Pick,
    }
  }

  fn cand(artist: &str, title: &str) -> MixCandidate {
    MixCandidate {
      uri: format!("x:{artist}-{title}"),
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
    }
  }

  fn lists(
    yt: &[(&str, &str)],
    sc: &[(&str, &str)],
  ) -> Vec<(CandidateSite, String, Vec<MixCandidate>)> {
    vec![
      (
        CandidateSite::YouTube,
        "YTM Up Next".into(),
        yt.iter().map(|(a, t)| cand(a, t)).collect(),
      ),
      (
        CandidateSite::SoundCloud,
        "SC Related".into(),
        sc.iter().map(|(a, t)| cand(a, t)).collect(),
      ),
    ]
  }

  #[test]
  fn replacing_a_copy_keeps_the_order_and_leaves_another_track_with_that_copy_alone() {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::Alternate, 5);
    let gun = item(CandidateSite::SoundCloud, "Gil", "Gun");
    let mut dust = item(CandidateSite::SoundCloud, "Gil", "Angel Dust");
    dust.uri = gun.uri.clone();
    let last = item(CandidateSite::YouTube, "Lone", "Airglow");
    q.start_playlist(vec![gun.clone(), dust, last.clone()]);
    q.advance();
    q.replace_copy(
      &identity_key("Gil", "Gun"),
      &gun.uri,
      "youtube:gun",
      CandidateSite::YouTube,
    );
    let now = q.now_playing().unwrap();
    assert_eq!(
      (now.uri.as_str(), now.site),
      ("youtube:gun", CandidateSite::YouTube)
    );
    let waiting: Vec<_> = q.user_queue().map(|i| i.uri.clone()).collect();
    assert_eq!(waiting, [gun.uri, last.uri]);
  }

  #[test]
  fn zero_mode_never_asks_for_recommendations() {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::Alternate, 4);
    q.start_playlist(vec![item(CandidateSite::Bandcamp, "a", "1")]);
    q.set_mode(AlgoMode::Zero);
    assert_eq!(q.advance().unwrap().title, "1");
    assert!(q.seed_requests().is_empty());
    assert!(q.refill_request().is_none());
    assert!(q.advance().is_none());
  }

  #[test]
  fn partial_mode_waits_until_one_pick_is_left() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    q.enqueue(item(CandidateSite::YouTube, "a", "1"));
    q.enqueue(item(CandidateSite::YouTube, "b", "2"));
    assert!(q.refill_request().is_none(), "two picks left");
    q.advance();
    let req = q.refill_request().expect("one pick left");
    assert_eq!(req.count, 4);
    assert_eq!(
      req.sites,
      vec![CandidateSite::YouTube, CandidateSite::SoundCloud]
    );
    let seeds: Vec<_> = req.seeds.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(seeds, vec!["1", "2"]);
    assert!(q.refill_request().is_none(), "handed out once");
  }

  #[test]
  fn alternation_takes_turns_and_skips_duplicates() {
    let mut q = PlayQueue::new(AlgoMode::Total, Engine::Alternate, 4);
    q.start_mix(None);
    let req = q.refill_request().unwrap();
    assert!(req.seeds.is_empty(), "cold start");
    let added = q.accept_refill(
      req.generation,
      lists(
        &[("y", "1"), ("y", "2"), ("y", "3")],
        &[("Y", "1"), ("s", "1"), ("s", "2")],
      ),
    );
    assert_eq!(added, 4);
    let got: Vec<_> = q
      .algo_buffer()
      .map(|i| (i.site, format!("{}{}", i.artist, i.title)))
      .collect();
    assert_eq!(
      got,
      vec![
        (CandidateSite::YouTube, "y1".to_string()),
        (CandidateSite::SoundCloud, "s1".to_string()),
        (CandidateSite::YouTube, "y2".to_string()),
        (CandidateSite::SoundCloud, "s2".to_string()),
      ]
    );
  }

  #[test]
  fn the_playing_track_is_not_repeated_but_other_recordings_are_allowed() {
    let mut q = PlayQueue::new(AlgoMode::Total, Engine::YouTubeOnly, 3);
    q.start_mix(None);
    q.play_next(item(CandidateSite::YouTube, "a", "1"));
    assert_eq!(q.mode(), AlgoMode::Total);
    q.advance();
    let req = q.refill_request().unwrap();
    let mut long_version = cand("a", "1");
    long_version.duration_ms = Some(600_000);
    let added = q.accept_refill(
      req.generation,
      vec![(
        CandidateSite::YouTube,
        "YTM Up Next".into(),
        vec![cand("A", "1"), long_version, cand("b", "2")],
      )],
    );
    assert_eq!(
      added, 2,
      "the same recording is skipped, the long version is not"
    );
  }

  #[test]
  fn a_pick_in_a_mix_stays_in_total_and_plays_before_the_suggestions() {
    let mut q = PlayQueue::new(AlgoMode::Total, Engine::Alternate, 4);
    q.start_mix(None);
    let req = q.refill_request().unwrap();
    q.accept_refill(req.generation, lists(&[("y", "1")], &[("s", "1")]));
    q.enqueue(item(CandidateSite::SoundCloud, "p", "1"));
    assert_eq!(q.mode(), AlgoMode::Total);
    assert_eq!(q.advance().unwrap().artist, "p");
    assert_eq!(q.advance().unwrap().artist, "y");
  }

  #[test]
  fn a_stale_refill_is_dropped_after_the_queue_changes() {
    let mut q = PlayQueue::new(AlgoMode::Total, Engine::Alternate, 4);
    q.start_mix(None);
    let stale = q.refill_request().unwrap();
    q.reroll();
    assert_eq!(
      q.accept_refill(stale.generation, lists(&[("y", "1")], &[])),
      0
    );
  }

  #[test]
  fn engine_cycle_and_platform_mix_lock() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    assert_eq!(q.cycle_engine(), Engine::YouTubeOnly);
    assert_eq!(q.cycle_engine(), Engine::SoundCloudOnly);
    assert_eq!(q.cycle_engine(), Engine::Alternate);
    q.start_mix(Some(Engine::SoundCloudOnly));
    assert_eq!(q.engine(), Engine::SoundCloudOnly);
    assert_eq!(
      q.refill_request().unwrap().sites,
      vec![CandidateSite::SoundCloud]
    );
  }

  #[test]
  fn mode_cycle_and_buffer_clamp() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 99);
    assert_eq!(q.buffer_size(), 5);
    assert_eq!(q.cycle_mode(), AlgoMode::Zero);
    assert_eq!(q.cycle_mode(), AlgoMode::Partial);
    assert_eq!(AlgoMode::from_config_str("Total"), Some(AlgoMode::Total));
    assert_eq!(
      Engine::from_config_str("alternate"),
      Some(Engine::Alternate)
    );
  }

  #[test]
  fn reorder_and_remove() {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::Alternate, 4);
    q.start_playlist(vec![
      item(CandidateSite::Bandcamp, "a", "1"),
      item(CandidateSite::Bandcamp, "a", "2"),
    ]);
    assert_eq!(q.move_user(1, true), Some(0));
    assert_eq!(q.user_queue().next().unwrap().title, "2");
    assert_eq!(q.move_user(0, true), None);
    assert_eq!(q.remove_user(0).unwrap().title, "2");
    assert_eq!(q.user_len(), 1);
  }

  #[test]
  fn preview_commit_replaces_the_queue_and_discard_keeps_it() {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::Alternate, 4);
    q.start_playlist(vec![item(CandidateSite::Bandcamp, "keep", "1")]);
    let mut preview = Preview::new(
      "Deep Focus".into(),
      "YTM Focus Mix + SC Ambient".into(),
      PreviewKind::Mix { engine: None },
      vec![
        item(CandidateSite::YouTube, "n", "1"),
        item(CandidateSite::SoundCloud, "t", "2"),
      ],
    );
    assert_eq!(preview.drop_item(0).unwrap().artist, "n");
    let discarded = preview.clone();
    drop(discarded);
    assert_eq!(q.user_queue().next().unwrap().artist, "keep");
    preview.commit(&mut q);
    assert_eq!(q.mode(), AlgoMode::Total);
    assert_eq!(q.user_queue().next().unwrap().artist, "t");
  }

  #[test]
  fn bandcamp_seeds_need_a_bridge() {
    assert!(item(CandidateSite::Bandcamp, "a", "1").needs_seed_bridge());
    assert!(!item(CandidateSite::YouTube, "a", "1").needs_seed_bridge());
  }

  #[test]
  fn recent_plays_are_not_repeated() {
    let mut q = PlayQueue::new(AlgoMode::Total, Engine::YouTubeOnly, 3);
    q.start_mix(None);
    let req = q.refill_request().unwrap();
    assert_eq!(
      q.accept_refill(
        req.generation,
        vec![(CandidateSite::YouTube, "mix".into(), vec![cand("x", "1")])]
      ),
      1
    );
    q.advance();
    q.advance();
    assert!(q.now_playing().is_none());
    let req = q.refill_request().unwrap();
    let added = q.accept_refill(
      req.generation,
      vec![(
        CandidateSite::YouTube,
        "mix".into(),
        vec![cand("X", "1"), cand("y", "2")],
      )],
    );
    assert_eq!(added, 1);
    assert_eq!(q.algo_buffer().next().unwrap().artist, "y");
  }

  fn zero_queue_of(titles: &[&str]) -> PlayQueue {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::Alternate, 4);
    q.start_playlist(
      titles
        .iter()
        .map(|t| item(CandidateSite::YouTube, "a", t))
        .collect(),
    );
    q
  }

  #[test]
  fn repeat_cycles_off_list_track_and_back() {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::Alternate, 4);
    assert_eq!(q.repeat(), PlayRepeat::Off);
    assert_eq!(q.cycle_repeat(), PlayRepeat::List);
    assert_eq!(q.cycle_repeat(), PlayRepeat::Track);
    assert_eq!(q.cycle_repeat(), PlayRepeat::Off);
  }

  #[test]
  fn list_repeat_replays_the_playlist_in_zero_mode_when_it_runs_out() {
    let mut q = zero_queue_of(&["1", "2"]);
    q.repeat = PlayRepeat::List;
    q.advance();
    q.advance();
    assert_eq!(q.advance().map(|i| i.title.clone()), Some("1".into()));
  }

  #[test]
  fn list_repeat_does_not_wrap_outside_zero_mode() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    q.enqueue(item(CandidateSite::YouTube, "a", "1"));
    q.repeat = PlayRepeat::List;
    q.advance();
    assert!(q.advance().is_none());
  }

  #[test]
  fn track_repeat_replays_the_ended_track_but_a_manual_skip_moves_on() {
    let mut q = zero_queue_of(&["1", "2"]);
    q.repeat = PlayRepeat::Track;
    q.advance();
    assert_eq!(
      q.advance_after_end().map(|i| i.title.clone()),
      Some("1".into())
    );
    assert_eq!(q.advance().map(|i| i.title.clone()), Some("2".into()));
  }

  #[test]
  fn clearing_the_picks_keeps_the_playing_track_and_stops_the_list_repeat() {
    let mut q = zero_queue_of(&["1", "2"]);
    q.repeat = PlayRepeat::List;
    q.advance();
    q.clear_user();
    assert_eq!(q.user_len(), 0);
    assert_eq!(q.now_playing().map(|i| i.title.clone()), Some("1".into()));
    assert!(q.advance().is_none());
  }

  #[test]
  fn promoting_a_suggestion_appends_it_to_the_user_queue() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    q.enqueue(item(CandidateSite::YouTube, "a", "1"));
    let req = q.refill_request().unwrap();
    q.accept_refill(req.generation, lists(&[("x", "2")], &[("y", "3")]));
    let titles_before = q.algo_len();
    assert!(q.promote_algo(0));
    assert_eq!(
      q.user_queue().last().map(|i| i.artist.clone()),
      Some("x".into())
    );
    assert_eq!(q.algo_len(), titles_before - 1);
    assert!(!q.promote_algo(99));
  }

  #[test]
  fn playing_a_user_row_drops_the_picks_before_it() {
    let mut q = zero_queue_of(&["1", "2", "3"]);
    assert!(q.skip_to(1));
    assert_eq!(
      q.user_queue().map(|i| i.title.clone()).collect::<Vec<_>>(),
      vec!["2", "3"]
    );
    assert!(!q.skip_to(5));
  }

  #[test]
  fn playing_a_suggestion_drops_the_user_queue_and_the_suggestions_before_it() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    q.enqueue(item(CandidateSite::YouTube, "a", "1"));
    let req = q.refill_request().unwrap();
    q.accept_refill(
      req.generation,
      lists(&[("x", "2"), ("z", "4")], &[("y", "3")]),
    );
    assert!(q.skip_to(q.user_len() + 1));
    assert_eq!(q.user_len(), 0);
    assert_eq!(q.algo_len(), q.algo_buffer().count());
    assert!(q.advance().is_some());
  }

  fn playlist(titles: &[&str]) -> Vec<QueueItem> {
    titles
      .iter()
      .map(|t| item(CandidateSite::Bandcamp, "p", t))
      .collect()
  }

  /// Answers every open seed request with one suggestion per seed, named after the seed.
  fn answer_seeds(q: &mut PlayQueue) {
    for req in q.seed_requests() {
      let title = format!("after {}", req.seed.title);
      q.accept_seed_suggestions(
        req.generation,
        &req.seed.uri,
        lists(&[("y", title.as_str())], &[]),
      );
    }
  }

  fn titles_played(q: &mut PlayQueue, n: usize) -> Vec<String> {
    (0..n)
      .filter_map(|_| q.advance().map(|item| item.title.clone()))
      .collect()
  }

  #[test]
  fn a_playlist_starts_in_partial_and_switches_only_to_zero() {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::Alternate, 4);
    q.start_playlist(playlist(&["1", "2"]));
    assert_eq!(q.mode(), AlgoMode::Partial);
    assert!(q.mode_can_change());
    assert_eq!(q.cycle_mode(), AlgoMode::Zero);
    assert_eq!(q.cycle_mode(), AlgoMode::Partial);
    q.set_mode(AlgoMode::Total);
    assert_eq!(
      q.mode(),
      AlgoMode::Partial,
      "Total is out of reach of a playlist"
    );
  }

  #[test]
  fn a_mix_is_locked_in_total() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    q.start_mix(None);
    assert!(!q.mode_can_change());
    assert_eq!(q.cycle_mode(), AlgoMode::Total);
    q.set_mode(AlgoMode::Zero);
    assert_eq!(q.mode(), AlgoMode::Total);
  }

  #[test]
  fn a_restored_queue_keeps_its_context_rules() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    q.restore(
      AlgoMode::Total,
      Engine::Alternate,
      PlayRepeat::Off,
      Vec::new(),
    );
    assert_eq!(q.context(), QueueContext::Mix);
    q.restore(
      AlgoMode::Zero,
      Engine::Alternate,
      PlayRepeat::Off,
      playlist(&["1"]),
    );
    assert_eq!(q.context(), QueueContext::List);
    q.set_mode(AlgoMode::Total);
    assert_eq!(q.mode(), AlgoMode::Partial);
  }

  #[test]
  fn partial_alternates_each_playlist_track_with_a_suggestion_based_on_it() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::YouTubeOnly, 4);
    q.start_playlist(playlist(&["1", "2", "3"]));
    answer_seeds(&mut q);
    assert_eq!(
      titles_played(&mut q, 6),
      vec!["1", "after 1", "2", "after 2", "3", "after 3"]
    );
  }

  #[test]
  fn zero_mode_plays_the_playlist_without_suggestions() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::YouTubeOnly, 4);
    q.start_playlist(playlist(&["1", "2"]));
    answer_seeds(&mut q);
    q.set_mode(AlgoMode::Zero);
    assert_eq!(titles_played(&mut q, 3), vec!["1", "2"]);
  }

  #[test]
  fn a_track_without_suggestions_takes_a_spare_or_moves_on_without_waiting() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::YouTubeOnly, 4);
    q.start_playlist(playlist(&["1", "2", "3"]));
    let reqs = q.seed_requests();
    // Track 1 gets two suggestions; tracks 2 and 3 get nothing yet.
    q.accept_seed_suggestions(
      reqs[0].generation,
      &reqs[0].seed.uri,
      lists(&[("y", "a"), ("y", "b")], &[]),
    );
    assert_eq!(
      titles_played(&mut q, 5),
      vec!["1", "a", "2", "b", "3"],
      "the unused suggestion of track 1 fills in after track 2; track 3 has none and no spare"
    );
  }

  #[test]
  fn suggestions_are_requested_for_at_most_twenty_tracks_ahead_and_once() {
    let names: Vec<String> = (0..30).map(|i| i.to_string()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::Alternate, 4);
    q.start_playlist(playlist(&refs));
    let first = q.seed_requests();
    assert_eq!(first.len(), SEED_WINDOW);
    assert_eq!(first[0].seed.title, "0");
    assert_eq!(
      first[0].sites,
      vec![CandidateSite::YouTube, CandidateSite::SoundCloud]
    );
    assert!(q.seed_requests().is_empty(), "handed out once");
    q.advance();
    let next = q.seed_requests();
    assert_eq!(next.len(), 1, "the window moved by one track");
    assert_eq!(next[0].seed.title, "20");
  }

  #[test]
  fn a_failed_seed_can_be_asked_again_and_a_stale_answer_is_dropped() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::YouTubeOnly, 4);
    q.start_playlist(playlist(&["1"]));
    let req = q.seed_requests().remove(0);
    q.seed_failed(req.generation, &req.seed.uri);
    let again = q.seed_requests().remove(0);
    q.reroll();
    assert_eq!(
      q.accept_seed_suggestions(again.generation, &again.seed.uri, lists(&[("y", "a")], &[])),
      0
    );
  }

  #[test]
  fn suggestions_continue_once_the_playlist_runs_out() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::YouTubeOnly, 3);
    q.start_playlist(playlist(&["1"]));
    answer_seeds(&mut q);
    assert_eq!(titles_played(&mut q, 2), vec!["1", "after 1"]);
    let req = q
      .refill_request()
      .expect("the buffer continues from the last tracks");
    assert!(!req.seeds.is_empty());
    q.accept_refill(req.generation, lists(&[("z", "next")], &[]));
    assert_eq!(q.advance().unwrap().title, "next");
  }

  #[test]
  fn a_list_repeat_replays_the_playlist_still_interleaved() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::YouTubeOnly, 4);
    q.start_playlist(playlist(&["1"]));
    q.cycle_repeat();
    assert!(q.list_repeats());
    answer_seeds(&mut q);
    assert_eq!(titles_played(&mut q, 2), vec!["1", "after 1"]);
    assert_eq!(q.advance().unwrap().title, "1", "the playlist starts again");
    for req in q.seed_requests() {
      q.accept_seed_suggestions(req.generation, &req.seed.uri, lists(&[("y", "again")], &[]));
    }
    let next = q.advance().unwrap();
    assert!(
      matches!(next.origin, Origin::Recommended { .. }),
      "a suggestion follows the replayed track"
    );
  }

  #[test]
  fn a_shuffled_playlist_keeps_every_track_and_interleaves() {
    let mut q = PlayQueue::new(AlgoMode::Zero, Engine::YouTubeOnly, 4);
    q.start_shuffled_playlist(playlist(&["1", "2", "3", "4"]));
    assert_eq!(q.mode(), AlgoMode::Partial);
    answer_seeds(&mut q);
    let played = titles_played(&mut q, 8);
    let mut own: Vec<&str> = played.iter().step_by(2).map(String::as_str).collect();
    own.sort_unstable();
    assert_eq!(own, vec!["1", "2", "3", "4"]);
    for pair in played.chunks(2) {
      assert_eq!(pair[1], format!("after {}", pair[0]));
    }
  }

  #[test]
  fn play_next_plays_the_pick_before_the_pending_suggestion() {
    let mut q = PlayQueue::new(AlgoMode::Partial, Engine::YouTubeOnly, 4);
    q.start_playlist(playlist(&["1", "2"]));
    answer_seeds(&mut q);
    q.advance();
    q.play_next(item(CandidateSite::YouTube, "pick", "x"));
    assert_eq!(q.advance().unwrap().title, "x");
  }
}
