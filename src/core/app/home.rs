//! The startup screen's state: the Playlists pane, the Autoplay Mixes pane and the
//! playing line, and the actions its keys start.
//!
//! Playlists are read from the cross playlists file. Autoplay mixes come from the listen
//! history (the mix loader in `infra::youtube::mix` reports them through
//! [`App::set_home_mixes`]). Playing a playlist or a mix goes through the play queue state
//! and the native queue, the same path the other playback uses.

use super::*;
use crate::core::cross_playlists::{
  candidate_site_for_uri, delete_playlist, resolver, store, CandidateSite, CrossEntry, CrossFile,
  CrossPlaylist,
};
use crate::core::engine::{AlgoMode, Engine, Origin, QueueItem};

/// The theme names of the three Total Mix rows when the listen history names none.
pub const TOTAL_MIX_THEMES: [&str; 3] = ["Mix 1", "Mix 2", "Mix 3"];

/// How many platform mixes each platform lists, newest seed first.
pub const PLATFORM_MIXES_PER_SITE: usize = 3;

/// Which services have a sign-in. The Home header shows each one as signed in or out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignIns {
  pub youtube: bool,
  pub soundcloud: bool,
  pub bandcamp: bool,
}

/// The placeholder while the mix loader has not answered.
pub const LOADING_MIXES_TEXT: &str = "Loading autoplay mixes...";

/// The placeholder when the YouTube sign-in is missing.
pub const YOUTUBE_SIGN_IN_HINT: &str = "YouTube Music: sign in with webtoken login youtube";

/// One platform mix: a YouTube or SoundCloud mix named after the listen that seeds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformMix {
  pub site: CandidateSite,
  pub name: String,
  pub subtitle: String,
}

/// What the mix loader found. `loaded` stays false until the loader answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeMixes {
  pub loaded: bool,
  pub youtube_signed_in: bool,
  /// Theme names of the Total Mix rows, from the newest listens (empty: the defaults).
  pub themes: Vec<String>,
  pub platform: Vec<PlatformMix>,
}

/// One row of the Autoplay Mixes pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeMixRow {
  /// "Total Mix · <theme> (1:1 YT ↔ SC)": a cold start from both recommenders.
  Total { theme: String },
  /// A YouTube or SoundCloud mix, locked to its platform.
  Platform(PlatformMix),
  /// A line that says why the pane has no mix to play yet. Not playable.
  Placeholder(String),
}

impl HomeMixRow {
  /// Whether Enter on this row starts a mix.
  pub fn is_playable(&self) -> bool {
    !matches!(self, HomeMixRow::Placeholder(_))
  }
}

/// The rows of the Autoplay Mixes pane, in draw order: the three Total Mixes, then the
/// platform mixes, or a placeholder while loading or when YouTube is signed out.
pub fn home_mix_rows(mixes: &HomeMixes) -> Vec<HomeMixRow> {
  let mut rows: Vec<HomeMixRow> = TOTAL_MIX_THEMES
    .iter()
    .enumerate()
    .map(|(index, default)| HomeMixRow::Total {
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
  if mixes.loaded && !mixes.youtube_signed_in {
    rows.push(HomeMixRow::Placeholder(YOUTUBE_SIGN_IN_HINT.to_string()));
  }
  rows.extend(
    mixes
      .platform
      .iter()
      .filter(|mix| mix.site != CandidateSite::YouTube || mixes.youtube_signed_in)
      .cloned()
      .map(HomeMixRow::Platform),
  );
  rows
}

/// The queue items of a playlist: each entry's first playable copy, in the resolver's order.
/// Entries without any copy are left out.
pub fn playlist_queue_items(list: &CrossPlaylist) -> Vec<QueueItem> {
  list
    .entries
    .iter()
    .filter_map(|entry| {
      let planned = resolver::play_order(entry).into_iter().next()?;
      Some(QueueItem {
        site: planned.site,
        uri: planned.uri.to_string(),
        artist: entry.artist.clone(),
        title: entry.title.clone(),
        duration_ms: entry.duration_ms,
        origin: Origin::Playlist(list.name.clone()),
      })
    })
    .collect()
}

/// The track playing now, as the playing line shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeNowPlaying {
  /// The platform of the copy that plays; `None` for a copy from no known platform.
  pub site: Option<CandidateSite>,
  pub artist: String,
  pub title: String,
  pub progress_ms: u128,
  pub duration_ms: u64,
  pub mode: AlgoMode,
}

impl App {
  /// The mix loader's latest answer.
  pub(crate) fn home_mixes(&self) -> &HomeMixes {
    &self.home_mixes
  }

  /// Stores the mix loader's answer for the startup screen.
  pub(crate) fn set_home_mixes(&mut self, mixes: HomeMixes) {
    self.home_mixes = mixes;
  }

  /// At launch: the playlist names from the file, and the autoplay mixes from the loader.
  pub(crate) fn load_home_on_launch(&mut self) {
    self.refresh_home_playlists();
    self.dispatch(IoEvent::LoadHomeMixes);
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
        self.refresh_home_playlists();
        let last = self.cross_playlists().len().saturating_sub(1);
        self.view.home_cursor[0] = self.view.home_cursor[0].min(last);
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
    match super::playlist_pages::cross_playlists_file() {
      Ok(file) => self.set_cross_playlists(file.summaries()),
      Err(error) => self.set_status_message(format!("Cannot load playlists: {error:#}"), 4),
    }
  }

  /// The track playing now, when the native queue plays one.
  pub(crate) fn home_now_playing(&self) -> Option<HomeNowPlaying> {
    let track = self.queue_now_track()?;
    let uri = track.uri.as_deref()?;
    Some(HomeNowPlaying {
      site: candidate_site_for_uri(uri),
      artist: track.artists.join(", "),
      title: track.name.clone(),
      progress_ms: self.playback_position_ms().unwrap_or(0),
      duration_ms: track.duration_ms,
      mode: self.play_queue.mode(),
    })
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
    let file = match super::playlist_pages::cross_playlists_file() {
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
    let mut items = playlist_queue_items(list);
    if items.is_empty() {
      self.set_status_message(format!("\"{name}\" has no playable tracks yet"), 4);
      return;
    }
    // Each entry plays its first copy (Bandcamp, then SoundCloud, then YouTube). With `s` the
    // tracks are dealt in a random order before the queue starts.
    if shuffle {
      use rand::seq::SliceRandom;
      items.shuffle(&mut rand::rng());
    }
    self.play_queue.start_playlist(items);
    // The play queue starts the playlist: its first track plays from the native queue, and each
    // track end takes the next one from the queue.
    self.set_status_message(format!("Playing {name}"), 3);
    self.dispatch(IoEvent::StartHomeMix { shuffle: false });
  }

  /// Enter (or `s`, shuffled) on a mix row. A Total Mix keeps the engine; a platform mix
  /// locks it to its platform. The mix is then filled from the autoplay fetch.
  pub(crate) fn start_home_mix(&mut self, row: &HomeMixRow, shuffle: bool) {
    let name = match row {
      HomeMixRow::Total { theme } => {
        self.play_queue.start_mix(None);
        format!("Total Mix · {theme}")
      }
      HomeMixRow::Platform(mix) => {
        let engine = match mix.site {
          CandidateSite::YouTube => Engine::YouTubeOnly,
          CandidateSite::SoundCloud => Engine::SoundCloudOnly,
          CandidateSite::Bandcamp => return,
        };
        self.play_queue.start_mix(Some(engine));
        mix.name.clone()
      }
      HomeMixRow::Placeholder(_) => return,
    };
    self.set_status_message(format!("Playing {name}"), 3);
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
        self.refresh_home_playlists();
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
    let file = match super::playlist_pages::cross_playlists_file() {
      Ok(file) => file,
      Err(error) => {
        self.set_status_message(format!("Cannot load playlists: {error:#}"), 4);
        return false;
      }
    };
    let Some(list) = file.playlist(name) else {
      self.set_status_message(format!("No playlist named \"{name}\""), 4);
      return false;
    };
    self.playlist_detail = Some(PlaylistDetail {
      name: list.name.clone(),
      entries: list.entries.clone(),
    });
    self.view.detail_cursor = 0;
    true
  }

  /// `i` on the startup screen, or key 4: opens the Playlist Detail screen for the highlighted
  /// playlist. Returns whether the screen should open.
  pub(crate) fn open_home_playlist_detail(&mut self) -> bool {
    let Some(name) = self
      .cross_playlists()
      .get(self.view.home_cursor[0])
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
    };
    let items = playlist_queue_items(&rest);
    if items.is_empty() {
      self.set_status_message(format!("\"{name}\" has no playable tracks from here on"), 4);
      return;
    }
    self.play_queue.start_playlist(items);
    self.dispatch(IoEvent::PlayCrossPlaylist(name, start, shuffle));
  }

  /// `d` on the Playlist Detail screen: removes entry `index` from the file and reloads.
  pub(crate) fn remove_playlist_detail_entry(&mut self, index: usize) {
    let Some(name) = self.playlist_detail.as_ref().map(|d| d.name.clone()) else {
      return;
    };
    self.remove_cross_entry(&name, index);
    if self.load_playlist_detail(&name) {
      let last = self
        .playlist_detail
        .as_ref()
        .map_or(0, |d| d.entries.len().saturating_sub(1));
      self.view.detail_cursor = self.view.detail_cursor.min(last);
    }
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
        },
      );
    }
    CrossEntry {
      artist: artist.into(),
      title: title.into(),
      duration_ms: Some(200_000),
      added: "2026-12-14T10:00:00Z".into(),
      candidates,
    }
  }

  fn platform(site: CandidateSite) -> PlatformMix {
    PlatformMix {
      site,
      name: "Seed Mix".into(),
      subtitle: "Seed Artist".into(),
    }
  }

  #[test]
  fn the_mix_pane_lists_three_total_mixes_before_the_platform_mixes() {
    let mixes = HomeMixes {
      loaded: true,
      youtube_signed_in: true,
      themes: vec![],
      platform: vec![platform(CandidateSite::YouTube)],
    };
    let rows = home_mix_rows(&mixes);
    assert_eq!(rows.len(), 4);
    assert_eq!(
      rows[0],
      HomeMixRow::Total {
        theme: "Mix 1".into()
      }
    );
    assert!(matches!(rows[3], HomeMixRow::Platform(_)));
  }

  #[test]
  fn a_signed_out_youtube_shows_its_hint_and_no_youtube_mix() {
    let mixes = HomeMixes {
      loaded: true,
      youtube_signed_in: false,
      themes: vec![],
      platform: vec![
        platform(CandidateSite::YouTube),
        platform(CandidateSite::SoundCloud),
      ],
    };
    let rows = home_mix_rows(&mixes);
    assert!(rows.contains(&HomeMixRow::Placeholder(YOUTUBE_SIGN_IN_HINT.into())));
    assert!(!rows
      .iter()
      .any(|row| matches!(row, HomeMixRow::Platform(m) if m.site == CandidateSite::YouTube)));
    assert!(rows
      .iter()
      .any(|row| matches!(row, HomeMixRow::Platform(m) if m.site == CandidateSite::SoundCloud)));
  }

  #[test]
  fn a_mix_pane_that_is_still_loading_shows_a_placeholder() {
    let rows = home_mix_rows(&HomeMixes::default());
    assert_eq!(rows.len(), 4);
    assert!(!rows[3].is_playable());
  }

  #[test]
  fn a_playlist_resolves_to_the_first_copy_of_each_entry_and_skips_entries_without_one() {
    let list = CrossPlaylist {
      name: "Inbox".into(),
      entries: vec![
        entry("A", "one", true, true),
        entry("B", "two", false, false),
      ],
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
    });
    app.start_home_mix(&row, false);
    assert_eq!(app.status_message(), Some("Playing YouTube Mix 1"));
  }
}
