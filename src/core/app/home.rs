//! The startup screen's state: the Playlists pane, the Autoplay Mixes pane and the
//! playing line, and the actions its keys start.
//!
//! Playlists are read from the cross playlists file. Autoplay mixes come from the listen
//! history (the mix loader in `infra::youtube::mix` reports them through
//! [`App::set_home_mixes`]). Playing a playlist or a mix goes through the play queue state
//! and the native queue, the same path the other playback uses.

// Parts of this module serve the YouTube-family sources only; a build without them leaves them unused.
#![cfg_attr(not(feature = "youtube"), allow(dead_code))]

use super::*;
use crate::core::cross_playlists::{
  delete_playlist, resolver, store, CandidateSite, CrossEntry, CrossFile, CrossPlaylist,
};
use crate::core::engine::{Engine, Origin, QueueItem};
use crate::core::mix::{interleave, MixCandidate, MixSource, MixWeights};

/// The theme names of the three Total Mix rows when the listen history names none.
pub const TOTAL_MIX_THEMES: [&str; 3] = ["Mix 1", "Mix 2", "Mix 3"];

/// How many platform mixes each platform lists, in the order its home page gives them.
pub const PLATFORM_MIXES_PER_SITE: usize = 10;

/// How often the autoplay mixes are read again while the app runs.
pub const HOME_MIXES_REFRESH: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// Which services have a sign-in. The Home header shows each one as signed in or out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignIns {
  pub youtube: bool,
  pub soundcloud: bool,
  pub bandcamp: bool,
}

/// The placeholder while the mix loader has not answered.
pub const LOADING_MIXES_TEXT: &str = "Loading autoplay mixes...";

/// Where a platform mix's tracks stand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MixLoad {
  /// The tracks are being read.
  Loading,
  /// The tracks are in: the mix plays them.
  Ready,
  /// No sign-in for the platform; the text is the service name `webtoken login` takes.
  SignIn(&'static str),
  /// The read failed; the text is the short reason.
  Failed(String),
  /// A mix seeded from the listen history: it plays through the recommenders.
  Seeded,
}

impl MixLoad {
  /// The row's state text, when the row is not playable: why it cannot play.
  pub fn blocked_reason(&self) -> Option<String> {
    match self {
      MixLoad::Loading => Some("Loading…".to_string()),
      MixLoad::SignIn(service) => Some(format!("sign in: webtoken login {service}")),
      MixLoad::Failed(reason) => Some(format!("failed: {reason}")),
      MixLoad::Ready | MixLoad::Seeded => None,
    }
  }
}

/// One platform mix: a YouTube or SoundCloud mix of the user's home page, or a status row for a
/// platform that could not be listed, or a mix seeded from the listen history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformMix {
  pub site: CandidateSite,
  pub name: String,
  pub subtitle: String,
  pub load: MixLoad,
  /// The mix's tracks, once read (`MixLoad::Ready`).
  pub tracks: Vec<MixCandidate>,
}

/// What the mix loader found. `loaded` stays false until the loader answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeMixes {
  pub loaded: bool,
  /// Theme names of the Total Mix rows, from the newest listens (empty: the defaults).
  pub themes: Vec<String>,
  pub platform: Vec<PlatformMix>,
}

/// One row of the Autoplay Mixes pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeMixRow {
  /// "Total Mix · <theme> (1:1 YT ↔ SC)": the `index`-th blend of the platform mixes, or a cold
  /// start from both recommenders while none is loaded.
  Total { index: usize, theme: String },
  /// A YouTube or SoundCloud mix, locked to its platform.
  Platform(PlatformMix),
  /// A line that says why the pane has no mix to play yet. Not playable.
  Placeholder(String),
}

impl HomeMixRow {
  /// Why the row cannot play, for the status line. `None` for a playable row.
  pub fn blocked_reason(&self) -> Option<String> {
    match self {
      HomeMixRow::Platform(mix) => mix.load.blocked_reason(),
      HomeMixRow::Placeholder(text) => Some(text.clone()),
      HomeMixRow::Total { .. } => None,
    }
  }
}

/// The rows of the Autoplay Mixes pane, in draw order: the three Total Mixes, then the
/// platform mixes, or a placeholder while the loader has not answered.
pub fn home_mix_rows(mixes: &HomeMixes) -> Vec<HomeMixRow> {
  let mut rows: Vec<HomeMixRow> = TOTAL_MIX_THEMES
    .iter()
    .enumerate()
    .map(|(index, default)| HomeMixRow::Total {
      index,
      theme: mixes
        .themes
        .get(index)
        .cloned()
        .unwrap_or_else(|| default.to_string()),
    })
    .collect();
  if !mixes.loaded {
    rows.push(HomeMixRow::Placeholder(LOADING_MIXES_TEXT.to_string()));
  }
  rows.extend(mixes.platform.iter().cloned().map(HomeMixRow::Platform));
  rows
}

/// The platform mixes' tracks as queue items: each track plays on the mix's platform.
pub fn mix_queue_items(mix: &PlatformMix) -> Vec<QueueItem> {
  mix
    .tracks
    .iter()
    .map(|track| QueueItem::recommended(mix.site, track.clone(), &mix.name))
    .collect()
}

/// The 1:1 blend of the loaded platform mixes for Total Mix row `index`: the YouTube mix and the
/// SoundCloud mix at that position (wrapping), interleaved track by track. Empty when neither
/// platform has a loaded mix.
pub fn total_mix_items(mixes: &HomeMixes, index: usize) -> Vec<QueueItem> {
  let ready = |site: CandidateSite| -> Vec<&PlatformMix> {
    mixes
      .platform
      .iter()
      .filter(|mix| mix.site == site && mix.load == MixLoad::Ready)
      .collect()
  };
  let pick = |list: Vec<&PlatformMix>| -> Vec<MixCandidate> {
    if list.is_empty() {
      Vec::new()
    } else {
      list[index % list.len()].tracks.clone()
    }
  };
  let youtube = pick(ready(CandidateSite::YouTube));
  let soundcloud = pick(ready(CandidateSite::SoundCloud));
  let weights = MixWeights {
    youtube: 1,
    soundcloud: 1,
    bandcamp: 0,
  };
  let blended = interleave(
    vec![
      (MixSource::YouTube, youtube.clone()),
      (MixSource::SoundCloud, soundcloud.clone()),
    ],
    &weights,
    usize::MAX,
  );
  blended
    .into_iter()
    .map(|candidate| {
      let site = if candidate.uri.starts_with("soundcloud:") {
        CandidateSite::SoundCloud
      } else {
        CandidateSite::YouTube
      };
      QueueItem::recommended(site, candidate, "Total Mix")
    })
    .collect()
}

/// The queue items of a playlist: each entry's first playable copy, in the resolver's order.
/// Entries without any copy are left out.
pub fn playlist_queue_items(list: &CrossPlaylist) -> Vec<QueueItem> {
  list
    .entries
    .iter()
    .filter_map(|entry| entry_queue_item(&list.name, entry))
    .collect()
}

/// One entry as a queue item: its first playable copy. `None` when the entry has no copy.
pub fn entry_queue_item(list_name: &str, entry: &CrossEntry) -> Option<QueueItem> {
  let planned = resolver::play_order(entry).into_iter().next()?;
  Some(QueueItem {
    site: planned.site,
    uri: planned.uri.to_string(),
    artist: entry.artist.clone(),
    title: entry.title.clone(),
    duration_ms: entry.duration_ms,
    origin: Origin::Playlist(list_name.to_string()),
  })
}

/// The card index of the Top playlists card. Its cursor is the playlist's index in the file.
pub const TOP_PLAYLISTS_CARD: usize = 2;

/// How many listens the Recently played card lists.
pub const RECENT_LISTEN_ROWS: usize = 10;

/// Counts, per cross playlist of `file`, the listens that play one of its tracks: a listen
/// counts for a playlist that holds its copy URI or the same artist and title.
pub fn playlist_play_counts<'a>(
  file: &crate::core::cross_playlists::CrossFile,
  listens: impl IntoIterator<Item = &'a crate::infra::history::ListenRecord>,
) -> std::collections::BTreeMap<String, usize> {
  use crate::core::cross_playlists::{normalise, CandidateSite};
  use crate::core::mix::identity_key;
  fn push_unique(holders: &mut Vec<usize>, index: usize) {
    if holders.last() != Some(&index) {
      holders.push(index);
    }
  }
  let mut by_uri: std::collections::HashMap<&str, Vec<usize>> = Default::default();
  let mut by_identity: std::collections::HashMap<String, Vec<usize>> = Default::default();
  for (index, list) in file.playlists.iter().enumerate() {
    for entry in &list.entries {
      for site in [
        CandidateSite::Bandcamp,
        CandidateSite::YouTube,
        CandidateSite::SoundCloud,
      ] {
        if let Some(candidate) = entry.candidates.get(site) {
          push_unique(by_uri.entry(candidate.uri.as_str()).or_default(), index);
        }
      }
      if !normalise(&entry.title).is_empty() {
        let key = identity_key(&entry.artist, &entry.title);
        push_unique(by_identity.entry(key).or_default(), index);
      }
    }
  }
  let mut counts = std::collections::BTreeMap::new();
  for listen in listens {
    let mut holders: Vec<usize> = Vec::new();
    if let Some(found) = listen.item_uri.as_deref().and_then(|uri| by_uri.get(uri)) {
      holders.extend(found.iter().copied());
    }
    if !normalise(&listen.title).is_empty() {
      let key = identity_key(&listen.artists.join(", "), &listen.title);
      if let Some(found) = by_identity.get(&key) {
        holders.extend(found.iter().copied());
      }
    }
    holders.sort_unstable();
    holders.dedup();
    for index in holders {
      *counts
        .entry(file.playlists[index].name.clone())
        .or_insert(0usize) += 1;
    }
  }
  counts
}

/// A listen as the track the Player view, the save overlay and the play queue take.
pub fn track_for_listen(listen: &crate::infra::history::ListenRecord) -> TrackInfo {
  TrackInfo {
    uri: listen.item_uri.clone(),
    name: listen.title.clone(),
    artists: listen.artists.clone(),
    album: listen.album.clone(),
    duration_ms: u64::from(listen.duration_ms),
    generated_name: None,
    is_playable: listen.item_uri.is_some(),
    id: None,
    album_id: None,
    artist_refs: vec![],
    is_local: false,
    track_number: 0,
    explicit: false,
    image_url: listen.image_url.clone(),
    release_date: None,
  }
}

/// A listen of `title` by `artist` on the copy `uri`, for the tests of the Home cards.
#[cfg(test)]
pub(crate) fn listen_for_tests(
  title: &str,
  artist: &str,
  uri: Option<&str>,
) -> crate::infra::history::ListenRecord {
  use crate::infra::history::{HistoryItemKind, HistoryPlaybackSource, ListenRecord};
  let now = chrono::Utc::now();
  ListenRecord {
    started_at: now,
    ended_at: now,
    listened_ms: 200_000,
    duration_ms: 200_000,
    qualified: true,
    title: title.into(),
    artists: vec![artist.into()],
    album: String::new(),
    item_kind: HistoryItemKind::Track,
    item_id: None,
    item_uri: uri.map(String::from),
    context_uri: None,
    source: HistoryPlaybackSource::NativeContext,
    image_url: None,
  }
}

impl App {
  /// The listening history the Home cards read, oldest first. The history collector hands
  /// over the file's records once at startup.
  pub(crate) fn set_home_listens(&mut self, listens: Vec<crate::infra::history::ListenRecord>) {
    self.home_listens = listens;
    self.recount_home_plays();
  }

  /// A listen that just ended joins the history the Home cards read.
  pub(crate) fn record_home_listen(&mut self, listen: &crate::infra::history::ListenRecord) {
    self.home_listens.push(listen.clone());
    for (name, count) in playlist_play_counts(&self.cross_file, std::iter::once(listen)) {
      *self.home_playlist_plays.entry(name).or_insert(0) += count;
    }
  }

  /// Recounts the listens of every playlist. Called when the playlist file was read again.
  pub(crate) fn recount_home_plays(&mut self) {
    self.home_playlist_plays = playlist_play_counts(&self.cross_file, &self.home_listens);
  }

  /// How many listens play a track of playlist `name`.
  pub(crate) fn home_playlist_plays(&self, name: &str) -> usize {
    self.home_playlist_plays.get(name).copied().unwrap_or(0)
  }

  /// The indices into `cross_playlists()` in Top playlists order: most listens first, file
  /// order among equal counts.
  pub(crate) fn home_top_playlist_order(&self) -> Vec<usize> {
    let lists = self.cross_playlists();
    let mut order: Vec<usize> = (0..lists.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(self.home_playlist_plays(&lists[index].name)));
    order
  }

  /// The Recently played rows: the latest listens, newest first.
  pub(crate) fn home_recent_listens(&self) -> Vec<&crate::infra::history::ListenRecord> {
    self
      .home_listens
      .iter()
      .rev()
      .take(RECENT_LISTEN_ROWS)
      .collect()
  }

  /// The track of Recently played row `index`.
  pub(crate) fn home_recent_track(&self, index: usize) -> Option<TrackInfo> {
    let recent = self.home_recent_listens();
    recent.get(index).map(|listen| track_for_listen(listen))
  }

  /// Enter on a Recently played row: the track plays now.
  pub(crate) fn play_home_recent(&mut self, index: usize) {
    if let Some(track) = self.home_recent_track(index) {
      self.play_multi_search_track(&track);
    }
  }

  /// `i` on a Recently played row: the track opens in the Player view as a preview.
  pub(crate) fn preview_home_recent(&mut self, index: usize) {
    if let Some(track) = self.home_recent_track(index) {
      self.open_player_preview(track);
    }
  }

  /// `P` on a Recently played row: the Save overlay opens on the track.
  pub(crate) fn save_home_recent(&mut self, index: usize) {
    if let Some(track) = self.home_recent_track(index) {
      self.open_save_overlay_for_track(&track);
    }
  }

  /// `a` on a Recently played row: the track joins the end of the user queue.
  pub(crate) fn enqueue_home_recent(&mut self, index: usize) {
    let Some(track) = self.home_recent_track(index) else {
      return;
    };
    match Self::queue_item_for_track(&track) {
      Some(item) => {
        let title = item.title.clone();
        self.play_queue.enqueue(item);
        self.set_status_message(format!("Queued {title}"), 3);
      }
      None => {
        let message = self.strings().status.app.track_cannot_add.to_string();
        self.set_status_message(message, 4);
      }
    }
  }

  /// The mix loader's latest answer.
  pub(crate) fn home_mixes(&self) -> &HomeMixes {
    &self.home_mixes
  }

  /// Stores the mix loader's answer for the startup screen, when `generation` is still the
  /// current load. A superseded load stores nothing.
  pub(crate) fn publish_home_mixes(&mut self, generation: u64, mixes: HomeMixes) {
    if generation == self.home_mixes_generation {
      self.home_mixes = mixes;
    }
  }

  /// Starts a mix load: the newest load gets a new stamp, and any load still running is
  /// superseded. Returns the stamp the loader publishes with.
  pub(crate) fn begin_home_mixes_load(&mut self) -> u64 {
    self.home_mixes_generation += 1;
    self.home_mixes_generation
  }

  /// Reads the autoplay mixes again now, and schedules the next read for the refresh interval.
  pub(crate) fn refresh_home_mixes(&mut self) {
    let generation = self.begin_home_mixes_load();
    self.home_mixes_refresh_in = Some(HOME_MIXES_REFRESH);
    self.dispatch(IoEvent::LoadHomeMixes(generation));
  }

  /// Counts the refresh interval down by `elapsed`; the mixes are read again when it runs out.
  pub(crate) fn tick_home_mixes_refresh(&mut self, elapsed: std::time::Duration) {
    let Some(left) = self.home_mixes_refresh_in else {
      return;
    };
    let left = left.saturating_sub(elapsed);
    if left.is_zero() {
      self.refresh_home_mixes();
    } else {
      self.home_mixes_refresh_in = Some(left);
    }
  }

  /// At launch: the playlist names from the file, and the autoplay mixes from the loader.
  pub(crate) fn load_home_on_launch(&mut self) {
    self.refresh_home_playlists();
    self.refresh_home_mixes();
  }

  /// The blend of the loaded platform mixes for Total Mix row `index`.
  pub(crate) fn home_total_items(&self, index: usize) -> Vec<QueueItem> {
    total_mix_items(&self.home_mixes, index)
  }

  /// Re-reads the playlist names and entry counts from the cross playlists file.
  /// The track count of cross playlist `name`, from the detail screen or the Playlists pane.
  pub(crate) fn cross_playlist_track_count(&self, name: &str) -> Option<usize> {
    if let Some(detail) = self
      .playlist_detail
      .as_ref()
      .filter(|detail| detail.name == name)
    {
      return Some(detail.entries.len());
    }
    self
      .cross_playlists()
      .iter()
      .find(|list| list.name == name)
      .map(|list| list.entries)
  }

  /// Opens the confirmation for deleting cross playlist `name`. Only `y` deletes it.
  pub(crate) fn begin_delete_cross_playlist(&mut self, name: &str) {
    if name == crate::core::cross_playlists::LIKED_PLAYLIST {
      let message = self.strings().screens.liked_cannot_delete;
      self.set_status_message(message, 4);
      return;
    }
    if self.offline_job_running(name) {
      self.set_status_message(format!("\"{name}\" is still downloading"), 4);
      return;
    }
    self.view.dialog = Some(name.to_string());
    self.view.confirm = false;
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::DeleteCrossPlaylistConfirm),
    );
  }

  /// Deletes cross playlist `name` through the playlist file, then returns to the startup
  /// screen with the result on its status line. The confirmation is closed either way.
  pub(crate) fn delete_cross_playlist(&mut self, name: &str) {
    let result =
      super::playlist_pages::cross_playlists_path().and_then(|path| delete_playlist(&path, name));
    self.clear_dialog_state();
    match result {
      Ok(_) => {
        self.playlist_detail = None;
        self.reload_home_playlists();
        let last = self.cross_playlists().len().saturating_sub(1);
        self.view.home_cursor[TOP_PLAYLISTS_CARD] =
          self.view.home_cursor[TOP_PLAYLISTS_CARD].min(last);
        self.return_to_home();
        self.set_status_message(format!("Deleted {name}"), 4);
      }
      Err(error) => {
        self.return_to_home();
        self.set_error_status_message(format!("Cannot delete {name}: {error:#}"), 6);
      }
    }
  }

  /// Pops the navigation stack to the startup screen and focuses it.
  fn return_to_home(&mut self) {
    for _ in 0..16 {
      if self.get_current_route().id == RouteId::Home {
        break;
      }
      self.pop_navigation_stack();
    }
    self.set_current_route_state(Some(ActiveBlock::Home), Some(ActiveBlock::Home));
  }

  /// The sign-ins as the Home header shows them.
  pub(crate) fn sign_ins(&self) -> SignIns {
    self.sign_ins
  }

  /// Replaces the sign-ins the Home header shows. Only the tick and tests write them.
  #[cfg_attr(not(feature = "youtube"), allow(dead_code))]
  pub(crate) fn set_sign_ins(&mut self, sign_ins: SignIns) {
    self.sign_ins = sign_ins;
  }

  /// Reads the sign-ins from the credential source. Nothing is read from the keyring here:
  /// a service still loading reads as signed out until its read finishes.
  #[cfg(feature = "youtube")]
  pub(crate) fn sync_sign_ins(&mut self) {
    use crate::infra::credentials::{shared, Service};
    let source = shared();
    self.set_sign_ins(SignIns {
      youtube: source.signed_in(Service::YouTube),
      soundcloud: source.signed_in(Service::SoundCloud),
      bandcamp: source.signed_in(Service::Bandcamp),
    });
  }

  pub(crate) fn refresh_home_playlists(&mut self) {
    let stamp = match self.cached_cross_file() {
      Ok(_) => (self.cross_file_stamp, self.cross_file_loaded),
      Err(error) => {
        self.set_status_message(format!("Cannot load playlists: {error:#}"), 4);
        return;
      }
    };
    if self.home_playlists_stamp == Some(stamp) {
      return;
    }
    let dir = self.offline_dir();
    let summaries = {
      let file = &self.cross_file;
      let mut summaries = file.summaries();
      for summary in summaries.iter_mut() {
        if let Some(list) = file.playlist(&summary.name).filter(|list| list.offline) {
          summary.offline_bytes = crate::core::cross_playlists::offline::playlist_bytes(&dir, list);
        }
      }
      summaries
    };
    self.set_cross_playlists(summaries);
    self.home_playlists_stamp = Some(stamp);
  }

  /// Forces a reload of the cross-playlist cache and refreshes Home summaries after a local write.
  pub(crate) fn reload_home_playlists(&mut self) {
    self.invalidate_cross_file_cache();
    self.refresh_home_playlists();
  }

  /// Enter (or `s`, shuffled) on playlist `index`: its entries become the user queue in zero
  /// mode, and the cross playlist playback starts them.
  pub(crate) fn play_home_playlist(&mut self, index: usize, shuffle: bool) {
    let Some(name) = self
      .cross_playlists()
      .get(index)
      .map(|list| list.name.clone())
    else {
      return;
    };
    let file = match self.cached_cross_file() {
      Ok(file) => file,
      Err(error) => {
        self.set_status_message(format!("Cannot load playlists: {error:#}"), 4);
        return;
      }
    };
    let Some(list) = file.playlist(&name) else {
      self.set_status_message(format!("No playlist named \"{name}\""), 4);
      return;
    };
    let items = playlist_queue_items(list);
    if items.is_empty() {
      self.set_status_message(format!("\"{name}\" has no playable tracks yet"), 4);
      return;
    }
    // Each entry plays its first copy (Bandcamp, then SoundCloud, then YouTube). With `s` the
    // tracks are dealt in a random order before the queue starts.
    if shuffle {
      self.play_queue.start_shuffled_playlist(items);
    } else {
      self.play_queue.start_playlist(items);
    }
    // The play queue starts the playlist: its first track plays from the native queue, and each
    // track end takes the next one from the queue.
    if shuffle {
      self.set_status_message(format!("Shuffling {name}"), 3);
    } else {
      self.set_status_message(format!("Playing {name}"), 3);
    }
    self.dispatch(IoEvent::StartHomeMix { shuffle: false });
  }

  /// Enter (or `s`, shuffled) on a mix row. A Total Mix keeps the engine; a platform mix
  /// locks it to its platform. The mix is then filled from the autoplay fetch.
  pub(crate) fn start_home_mix(&mut self, row: &HomeMixRow, shuffle: bool) {
    let name = match row {
      HomeMixRow::Total { index, theme } => {
        let items = self.home_total_items(*index);
        if items.is_empty() {
          self.play_queue.start_mix(None);
        } else {
          self.play_queue.start_mix_tracks(None, items);
        }
        format!("Total Mix · {theme}")
      }
      HomeMixRow::Platform(mix) => {
        let engine = match mix.site {
          CandidateSite::YouTube => Engine::YouTubeOnly,
          CandidateSite::SoundCloud => Engine::SoundCloudOnly,
          CandidateSite::Bandcamp => return,
        };
        match mix.load {
          MixLoad::Ready => self
            .play_queue
            .start_mix_tracks(Some(engine), mix_queue_items(mix)),
          MixLoad::Seeded => self.play_queue.start_mix(Some(engine)),
          _ => {
            let reason = row.blocked_reason().unwrap_or_default();
            self.set_status_message(reason, 4);
            return;
          }
        }
        mix.name.clone()
      }
      HomeMixRow::Placeholder(_) => return,
    };
    if shuffle {
      self.set_status_message(format!("Shuffling {name}"), 3);
    } else {
      self.set_status_message(format!("Playing {name}"), 3);
    }
    self.dispatch(IoEvent::StartHomeMix { shuffle });
  }

  /// `e` on the startup screen: the next engine for the mixes. Returns it.
  pub(crate) fn cycle_home_engine(&mut self) -> Engine {
    let engine = self.play_queue.cycle_engine();
    self.set_status_message(format!("Mix engine: {}", engine.label()), 3);
    engine
  }

  /// Creates an empty playlist called `name` in the cross playlists file. Returns the new
  /// playlist's index in the Playlists pane, or `None` when nothing was created.
  pub(crate) fn create_home_playlist(&mut self, name: &str) -> Option<usize> {
    let name = name.trim().to_string();
    if name.is_empty() {
      self.set_status_message("Name the playlist first", 3);
      return None;
    }
    let path = match crate::core::cross_playlists::store::default_path() {
      Ok(path) => path,
      Err(error) => {
        self.set_error_status_message(format!("{error:#}"), 6);
        return None;
      }
    };
    let outcome = store::update(&path, |file: &mut CrossFile| {
      if file.playlist(&name).is_some() {
        anyhow::bail!("a playlist named \"{name}\" already exists");
      }
      file.playlist_or_create(&name);
      Ok(())
    });
    match outcome {
      Ok(()) => {
        self.reload_home_playlists();
        self.set_status_message(format!("Created playlist \"{name}\""), 3);
        self
          .cross_playlists()
          .iter()
          .position(|list| list.name == name)
      }
      Err(error) => {
        self.set_error_status_message(format!("{error:#}"), 6);
        None
      }
    }
  }
}

/// A Playlist open on the Playlist Detail screen: its entries as the file held them when it
/// was opened or last changed.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistDetail {
  pub name: String,
  pub entries: Vec<CrossEntry>,
}

impl App {
  /// The playlist on the Playlist Detail screen, when one is open.
  pub(crate) fn playlist_detail(&self) -> Option<&PlaylistDetail> {
    self.playlist_detail.as_ref()
  }

  /// Loads playlist `name` from the file for the Playlist Detail screen. Returns whether it
  /// was found and loaded.
  pub(crate) fn load_playlist_detail(&mut self, name: &str) -> bool {
    let detail = match self.cached_cross_file() {
      Ok(file) => match file.playlist(name) {
        Some(list) => PlaylistDetail {
          name: list.name.clone(),
          entries: list.entries.clone(),
        },
        None => {
          self.set_status_message(format!("No playlist named \"{name}\""), 4);
          return false;
        }
      },
      Err(error) => {
        self.set_status_message(format!("Cannot load playlists: {error:#}"), 4);
        return false;
      }
    };
    self.playlist_detail = Some(detail);
    self.view.detail_cursor = 0;
    true
  }

  /// `i` on the startup screen, or key 4: opens the Playlist Detail screen for the highlighted
  /// playlist. Returns whether the screen should open.
  pub(crate) fn open_home_playlist_detail(&mut self) -> bool {
    let Some(name) = self
      .cross_playlists()
      .get(self.view.home_cursor[TOP_PLAYLISTS_CARD])
      .map(|list| list.name.clone())
    else {
      self.set_status_message("No playlist to open yet", 3);
      return false;
    };
    self.load_playlist_detail(&name)
  }

  /// Enter (or `s`, shuffled) on the Playlist Detail screen: the entries from `start` on play
  /// in zero mode, in file order or dealt in a random order.
  pub(crate) fn play_playlist_detail(&mut self, start: usize, shuffle: bool) {
    let Some(detail) = self.playlist_detail.as_ref() else {
      return;
    };
    let name = detail.name.clone();
    let rest = CrossPlaylist {
      name: name.clone(),
      entries: detail.entries.get(start..).unwrap_or_default().to_vec(),
      offline: false,
    };
    let items = playlist_queue_items(&rest);
    if items.is_empty() {
      self.set_status_message(format!("\"{name}\" has no playable tracks from here on"), 4);
      return;
    }
    // The playback starts the play queue once the entries' copies are looked up.
    self.dispatch(IoEvent::PlayCrossPlaylist(name, start, shuffle));
  }

  /// Reloads the open Playlist Detail from the file and keeps its cursor where it was (clamped).
  pub(crate) fn reload_playlist_detail_keeping_cursor(&mut self, name: &str) {
    let cursor = self.view.detail_cursor;
    if self.load_playlist_detail(name) {
      let last = self
        .playlist_detail
        .as_ref()
        .map_or(0, |d| d.entries.len().saturating_sub(1));
      self.view.detail_cursor = cursor.min(last);
    }
  }

  /// Confirmed `y` on the Playlist Detail screen: removes entry `index` from the file and
  /// reloads, with the cursor kept on the rows that remain.
  pub(crate) fn remove_playlist_detail_entry(&mut self, index: usize) {
    let Some(name) = self.playlist_detail.as_ref().map(|d| d.name.clone()) else {
      return;
    };
    self.remove_cross_entry(&name, index);
    self.reload_playlist_detail_keeping_cursor(&name);
  }

  /// `d` on the Playlist Detail screen: asks before removing entry `index`.
  pub(crate) fn begin_remove_playlist_detail_entry(&mut self, index: usize) {
    let Some(title) = self
      .playlist_detail()
      .and_then(|detail| detail.entries.get(index))
      .map(|entry| entry.title.clone())
    else {
      return;
    };
    self.view.dialog = Some(title);
    self.view.confirm = false;
    self.view.playlist_entry_removal = Some(index);
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::RemoveCrossEntryConfirm),
    );
  }

  /// `J` or `K` on the Playlist Detail screen: moves the highlighted entry one place down or up
  /// in the file, and the cursor follows it.
  pub(crate) fn move_playlist_detail_entry(&mut self, down: bool) {
    let Some(detail) = self.playlist_detail.as_ref() else {
      return;
    };
    let name = detail.name.clone();
    let index = self.view.detail_cursor;
    if index >= detail.entries.len() {
      return;
    }
    let moved = super::playlist_pages::cross_playlists_path()
      .and_then(|path| crate::core::cross_playlists::move_entry(&path, &name, index, down));
    match moved {
      Ok(new_index) => {
        self.reload_playlist_detail_keeping_cursor(&name);
        self.view.detail_cursor = new_index;
      }
      Err(error) => self.set_error_status_message(format!("Cannot move the entry: {error:#}"), 6),
    }
  }

  /// `+` on the Playlist Detail screen: adds the track playing now to the open playlist, then
  /// looks up the copies it lacks.
  pub(crate) fn add_playing_track_to_playlist_detail(&mut self) {
    let Some(name) = self.playlist_detail().map(|detail| detail.name.clone()) else {
      return;
    };
    let Some(entry) = self.now_playing_copy_entry() else {
      self.set_status_message("Nothing to add: no track is playing", 3);
      return;
    };
    match self.save_entry_to_playlist(&name, &entry) {
      Ok(()) => {
        self.set_status_message(
          format!("Added {} - {} to \"{name}\"", entry.artist, entry.title),
          4,
        );
        self.reload_home_playlists();
        self.start_copy_lookups(&name, &entry);
        self.offline_entry_added(&name);
        self.reload_playlist_detail_keeping_cursor(&name);
      }
      Err(error) => self.set_error_status_message(format!("Cannot add: {error:#}"), 6),
    }
  }

  /// `a` on the Playlist Detail screen: the entry at `index` joins the end of the user queue.
  pub(crate) fn enqueue_playlist_detail_entry(&mut self, index: usize) {
    let Some(detail) = self.playlist_detail.as_ref() else {
      return;
    };
    let Some(entry) = detail.entries.get(index) else {
      return;
    };
    let Some(item) = entry_queue_item(&detail.name, entry) else {
      let title = entry.title.clone();
      self.set_status_message(format!("{title} has no copy to play yet"), 4);
      return;
    };
    let title = item.title.clone();
    self.play_queue.enqueue(item);
    self.set_status_message(format!("Queued {title}"), 3);
  }

  /// `x` on the Playlist Detail screen: looks up the copies the entry at `index` lacks.
  pub(crate) fn rescan_playlist_detail_entry(&mut self, index: usize) {
    let Some(detail) = self.playlist_detail.as_ref() else {
      return;
    };
    let Some(entry) = detail.entries.get(index).cloned() else {
      return;
    };
    let name = detail.name.clone();
    if !lacks_a_copy(&entry) {
      self.set_status_message(format!("{} already has all its copies", entry.title), 3);
      return;
    }
    self.start_copy_lookups(&name, &entry);
    self.set_status_message(format!("Re-scanning {}", entry.title), 3);
  }

  /// `r` on the Playlists view: opens the rename prompt with the playlist's name, for the
  /// playlist at `index`.
  pub(crate) fn begin_rename_home_playlist(&mut self, index: usize) -> bool {
    let Some(name) = self
      .cross_playlists()
      .get(index)
      .map(|list| list.name.clone())
    else {
      return false;
    };
    if name == crate::core::cross_playlists::LIKED_PLAYLIST {
      let message = self.strings().screens.liked_cannot_rename;
      self.set_status_message(message, 4);
      return false;
    }
    if self.offline_job_running(&name) {
      self.set_status_message(format!("\"{name}\" is still downloading"), 4);
      return false;
    }
    self.view.playlist_rename_target = Some(name);
    true
  }

  /// Renames playlist `old` to `new` in the file, keeping its entries; the open detail, the
  /// copy lookups and the highlight follow the new name. A refused name leaves the file alone.
  pub(crate) fn rename_home_playlist(&mut self, old: &str, new: &str) -> bool {
    let renamed = super::playlist_pages::cross_playlists_path()
      .and_then(|path| crate::core::cross_playlists::rename_playlist(&path, old, new));
    if let Err(error) = renamed {
      self.set_error_status_message(format!("Cannot rename: {error:#}"), 6);
      return false;
    }
    let new = new.trim().to_string();
    for lookup in self.copy_lookups.iter_mut() {
      if lookup.playlist == old {
        lookup.playlist = new.clone();
      }
    }
    if let Some(detail) = self.playlist_detail.as_mut() {
      if detail.name == old {
        detail.name = new.clone();
      }
    }
    self.reload_home_playlists();
    if let Some(index) = self
      .cross_playlists()
      .iter()
      .position(|list| list.name == new)
    {
      self.view.home_cursor[TOP_PLAYLISTS_CARD] = index;
    }
    self.set_status_message(format!("Renamed to \"{new}\""), 3);
    true
  }

  /// `x` on the Playlists view: looks up the copies every entry of playlist `index` lacks.
  pub(crate) fn rescan_home_playlist(&mut self, index: usize) {
    let Some(name) = self
      .cross_playlists()
      .get(index)
      .map(|list| list.name.clone())
    else {
      return;
    };
    // An offline playlist downloads what it still lacks, so `x` also retries failed copies.
    self.offline_entry_added(&name);
    let file = match self.cached_cross_file() {
      Ok(file) => file,
      Err(error) => {
        self.set_error_status_message(format!("Cannot load playlists: {error:#}"), 6);
        return;
      }
    };
    let Some(list) = file.playlist(&name) else {
      self.set_status_message(format!("No playlist named \"{name}\""), 4);
      return;
    };
    let missing: Vec<CrossEntry> = list
      .entries
      .iter()
      .filter(|entry| lacks_a_copy(entry))
      .cloned()
      .collect();
    if missing.is_empty() {
      self.set_status_message(format!("Every track in \"{name}\" has all its copies"), 4);
      return;
    }
    let count = missing.len();
    for entry in &missing {
      self.start_copy_lookups(&name, entry);
    }
    self.set_status_message(format!("Re-scanning {count} tracks in \"{name}\""), 4);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::core::cross_playlists::{Candidate, CrossEntry};

  fn entry(artist: &str, title: &str, youtube: bool, soundcloud: bool) -> CrossEntry {
    let mut candidates = crate::core::cross_playlists::Candidates::default();
    if youtube {
      candidates.set(
        CandidateSite::YouTube,
        Candidate {
          uri: format!("youtube:{title}"),
          verified: false,
          streamable: None,
          evidence: None,
        },
      );
    }
    if soundcloud {
      candidates.set(
        CandidateSite::SoundCloud,
        Candidate {
          uri: format!("soundcloud:{title}"),
          verified: false,
          streamable: None,
          evidence: None,
        },
      );
    }
    CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: "2026-12-14T10:00:00Z".into(),
      candidates,
      local_path: None,
    }
  }

  fn platform(site: CandidateSite) -> PlatformMix {
    PlatformMix {
      site,
      name: "Seed Mix".into(),
      subtitle: "Seed Artist".into(),
      load: MixLoad::Ready,
      tracks: vec![],
    }
  }

  #[test]
  fn the_mix_pane_lists_three_total_mixes_before_the_platform_mixes() {
    let mixes = HomeMixes {
      loaded: true,
      themes: vec![],
      platform: vec![platform(CandidateSite::YouTube)],
    };
    let rows = home_mix_rows(&mixes);
    assert_eq!(rows.len(), 4);
    assert_eq!(
      rows[0],
      HomeMixRow::Total {
        index: 0,
        theme: "Mix 1".into()
      }
    );
    assert!(matches!(rows[3], HomeMixRow::Platform(_)));
  }

  #[test]
  fn a_mix_row_says_why_it_cannot_play_and_a_ready_one_is_playable() {
    let mut sign_in = platform(CandidateSite::YouTube);
    sign_in.load = MixLoad::SignIn("youtube");
    let mut failed = platform(CandidateSite::SoundCloud);
    failed.load = MixLoad::Failed("HTTP 401".into());
    let mut loading = platform(CandidateSite::YouTube);
    loading.load = MixLoad::Loading;
    let mixes = HomeMixes {
      loaded: true,
      themes: vec![],
      platform: vec![
        sign_in,
        failed,
        loading,
        platform(CandidateSite::SoundCloud),
      ],
    };
    let rows = home_mix_rows(&mixes);
    let reasons: Vec<_> = rows[3..].iter().map(|row| row.blocked_reason()).collect();
    assert_eq!(
      reasons,
      [
        Some("sign in: webtoken login youtube".to_string()),
        Some("failed: HTTP 401".to_string()),
        Some("Loading…".to_string()),
        None,
      ]
    );
  }

  #[test]
  fn the_total_mix_blends_the_loaded_platform_mixes_one_to_one() {
    let track = |artist: &str, title: &str| MixCandidate {
      uri: format!("youtube:{artist}{title}"),
      artist: artist.into(),
      title: title.into(),
      duration_ms: None,
    };
    let mut yt = platform(CandidateSite::YouTube);
    yt.tracks = vec![track("y", "1"), track("y", "2")];
    let mut sc = platform(CandidateSite::SoundCloud);
    sc.tracks = vec![MixCandidate {
      uri: "soundcloud:https://soundcloud.com/a/b".into(),
      artist: "s".into(),
      title: "1".into(),
      duration_ms: None,
    }];
    let mixes = HomeMixes {
      loaded: true,
      themes: vec![],
      platform: vec![yt, sc],
    };
    let items = total_mix_items(&mixes, 0);
    let sites: Vec<_> = items.iter().map(|item| item.site).collect();
    assert_eq!(
      sites,
      [
        CandidateSite::YouTube,
        CandidateSite::SoundCloud,
        CandidateSite::YouTube
      ]
    );
    assert!(total_mix_items(&HomeMixes::default(), 0).is_empty());
  }

  #[test]
  fn a_mix_pane_that_is_still_loading_shows_a_placeholder() {
    let rows = home_mix_rows(&HomeMixes::default());
    assert_eq!(rows.len(), 4);
    assert!(rows[3].blocked_reason().is_some());
  }

  #[test]
  fn a_playlist_resolves_to_the_first_copy_of_each_entry_and_skips_entries_without_one() {
    let list = CrossPlaylist {
      name: "Inbox".into(),
      entries: vec![
        entry("A", "one", true, true),
        entry("B", "two", false, false),
      ],
      offline: false,
    };
    let items = playlist_queue_items(&list);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].site, CandidateSite::SoundCloud);
    assert_eq!(items[0].uri, "soundcloud:one");
    assert_eq!(items[0].origin, Origin::Playlist("Inbox".into()));
  }

  #[test]
  fn an_empty_name_creates_nothing() {
    let mut app = App::default();
    assert_eq!(app.create_home_playlist("   "), None);
  }

  #[test]
  fn enter_on_a_platform_mix_says_which_mix_is_playing() {
    let mut app = App::default();
    let row = HomeMixRow::Platform(PlatformMix {
      site: CandidateSite::YouTube,
      name: "YouTube Mix 1".into(),
      subtitle: String::new(),
      load: MixLoad::Seeded,
      tracks: vec![],
    });
    app.start_home_mix(&row, false);
    assert_eq!(app.status_message(), Some("Playing YouTube Mix 1"));
  }

  /// A playlist holding one entry per `uri`, named `name`, with the entries' titles `Track n`.
  fn playlist_holding(name: &str, uris: &[&str]) -> CrossPlaylist {
    CrossPlaylist {
      name: name.into(),
      offline: false,
      entries: uris
        .iter()
        .enumerate()
        .map(|(index, uri)| {
          let mut candidates = crate::core::cross_playlists::Candidates::default();
          candidates.set(
            CandidateSite::YouTube,
            Candidate {
              uri: (*uri).into(),
              verified: false,
              streamable: None,
              evidence: None,
            },
          );
          CrossEntry {
            artist: "Artist".into(),
            title: format!("Track {index} {name}"),
            duration_ms: Some(200_000),
            added: "2026-12-14T10:00:00Z".into(),
            candidates,
            local_path: None,
          }
        })
        .collect(),
    }
  }

  /// An App whose playlists are `lists`, in file order, with the listens set.
  fn app_with_playlists(
    lists: Vec<CrossPlaylist>,
    listens: Vec<crate::infra::history::ListenRecord>,
  ) -> App {
    let mut app = App::default();
    let mut file = CrossFile::default();
    for list in lists {
      file.playlists.push(list);
    }
    app.set_cross_playlists(
      file
        .playlists
        .iter()
        .map(|list| crate::core::cross_playlists::CrossPlaylistSummary {
          name: list.name.clone(),
          entries: list.entries.len(),
          copies: Default::default(),
          offline: false,
          offline_bytes: 0,
        })
        .collect(),
    );
    app.cross_file = file;
    app.set_home_listens(listens);
    app
  }

  #[test]
  fn the_most_listened_playlist_comes_first_in_top_playlists() {
    let app = app_with_playlists(
      vec![
        playlist_holding("Alpha", &["youtube:a"]),
        playlist_holding("Beta", &["youtube:b"]),
        playlist_holding("Gamma", &["youtube:c"]),
      ],
      vec![
        listen_for_tests("a", "Artist", Some("youtube:a")),
        listen_for_tests("b", "Artist", Some("youtube:b")),
        listen_for_tests("b", "Artist", Some("youtube:b")),
        listen_for_tests("b", "Artist", Some("youtube:b")),
        listen_for_tests("c", "Artist", Some("youtube:c")),
      ],
    );
    assert_eq!(app.home_top_playlist_order(), vec![1, 0, 2]);
    assert_eq!(app.home_playlist_plays("Beta"), 3);
  }

  #[test]
  fn playlists_with_equal_or_no_history_keep_their_file_order() {
    let app = app_with_playlists(
      vec![
        playlist_holding("Alpha", &["youtube:a"]),
        playlist_holding("Beta", &["youtube:b"]),
        playlist_holding("Gamma", &["youtube:c"]),
      ],
      vec![
        listen_for_tests("c", "Artist", Some("youtube:c")),
        listen_for_tests("a", "Artist", Some("youtube:a")),
      ],
    );
    assert_eq!(app.home_top_playlist_order(), vec![0, 2, 1]);
    let untouched = app_with_playlists(
      vec![
        playlist_holding("Alpha", &["youtube:a"]),
        playlist_holding("Beta", &["youtube:b"]),
      ],
      vec![],
    );
    assert_eq!(untouched.home_top_playlist_order(), vec![0, 1]);
  }

  #[test]
  fn a_listen_counts_for_a_playlist_holding_the_same_track_on_another_copy() {
    let mut list = playlist_holding("Late", &["soundcloud:airglow"]);
    list.entries[0].artist = "Lone".into();
    list.entries[0].title = "Airglow Fires".into();
    let app = app_with_playlists(
      vec![list],
      vec![listen_for_tests(
        "Airglow Fires",
        "Lone",
        Some("youtube:other-copy"),
      )],
    );
    assert_eq!(app.home_playlist_plays("Late"), 1);
  }

  #[test]
  fn a_new_listen_moves_its_playlist_up_at_once() {
    let mut app = app_with_playlists(
      vec![
        playlist_holding("Alpha", &["youtube:a"]),
        playlist_holding("Beta", &["youtube:b"]),
      ],
      vec![],
    );
    assert_eq!(app.home_top_playlist_order(), vec![0, 1]);
    app.record_home_listen(&listen_for_tests("b", "Artist", Some("youtube:b")));
    assert_eq!(app.home_top_playlist_order(), vec![1, 0]);
  }

  #[test]
  fn recently_played_lists_the_ten_latest_listens_newest_first() {
    let listens: Vec<_> = (0..12)
      .map(|n| listen_for_tests(&format!("t{n}"), "Artist", Some("youtube:x")))
      .collect();
    let app = app_with_playlists(vec![], listens);
    let titles: Vec<&str> = app
      .home_recent_listens()
      .iter()
      .map(|listen| listen.title.as_str())
      .collect();
    assert_eq!(
      titles,
      ["t11", "t10", "t9", "t8", "t7", "t6", "t5", "t4", "t3", "t2"]
    );
  }

  #[test]
  fn recently_played_is_empty_before_any_listen() {
    let app = app_with_playlists(vec![], vec![]);
    assert!(app.home_recent_listens().is_empty());
  }
}
