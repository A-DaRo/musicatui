//! The Player view's copies row: choosing which platform's copy of the shown track plays or opens
//! in the browser, and unlinking a wrong copy after a confirmation.

use super::player_view::page_target;
use super::*;
use crate::core::cross_playlists::link::{self, CopyChange, ShownTrack};
use crate::core::cross_playlists::{candidate_site_for_uri, store, CandidateSite};
use crate::core::i18n::format_template;
use crate::core::pending_match::site_name;

/// How long a chosen copy may take to download before its position is given up.
const RESUME_WAIT: Duration = Duration::from_secs(5 * 60);

/// The order the copies row lists the platforms in.
pub const COPY_SITES: [CandidateSite; 3] = [
  CandidateSite::Bandcamp,
  CandidateSite::SoundCloud,
  CandidateSite::YouTube,
];

/// The position to continue from once another copy of the playing track has loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyResume {
  from: String,
  to: String,
  position_ms: u32,
  since: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResumeStep {
  Wait,
  Seek,
  Drop,
}

impl CopyResume {
  /// What to do while `loaded` is the copy the player has ready: wait for the new one, seek in
  /// it, or give up because another track plays or the download took too long.
  fn step(&self, loaded: Option<&str>, waited: Duration) -> ResumeStep {
    match loaded {
      Some(uri) if uri == self.to => ResumeStep::Seek,
      Some(uri) if uri != self.from => ResumeStep::Drop,
      _ if waited > RESUME_WAIT => ResumeStep::Drop,
      _ => ResumeStep::Wait,
    }
  }
}

/// The copy an unlink confirmation is open for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyUnlink {
  pub shown: ShownTrack,
  pub site: CandidateSite,
}

impl App {
  /// The track the Player view shows, with its length.
  fn player_shown_track(&self) -> Option<(ShownTrack, u64)> {
    if let Some(track) = self.player_preview() {
      let shown = ShownTrack {
        uri: track.uri.clone()?,
        artist: track.artists.join(", "),
        title: track.name.clone(),
      };
      return Some((shown, track.duration_ms));
    }
    let snapshot = crate::infra::media_metadata::current_playback_snapshot(self)?;
    let shown = ShownTrack {
      uri: snapshot.item_uri.clone()?,
      artist: snapshot.primary_artist(),
      title: snapshot.metadata.title.clone(),
    };
    Some((shown, u64::from(snapshot.metadata.duration_ms)))
  }

  /// The URI of the track the player is on.
  fn player_playing_uri(&self) -> Option<String> {
    crate::infra::media_metadata::current_playback_snapshot(self)
      .and_then(|snapshot| snapshot.item_uri)
  }

  /// The copies of the shown track, by platform. A track in no playlist has only its own.
  pub(crate) fn player_copies(&self) -> Vec<(CandidateSite, String)> {
    let Some((shown, _)) = self.player_shown_track() else {
      return Vec::new();
    };
    match link::shown_entry(self.cross_file(), &shown) {
      Some(entry) => COPY_SITES
        .into_iter()
        .filter_map(|site| entry.candidates.get(site).map(|c| (site, c.uri.clone())))
        .collect(),
      None => candidate_site_for_uri(&shown.uri)
        .map(|site| (site, shown.uri))
        .into_iter()
        .collect(),
    }
  }

  /// The copy under the copies row's cursor, while the row has the focus.
  pub(crate) fn player_copy_focus(&self) -> Option<(CandidateSite, String)> {
    let site = self.view.player_copy_cursor?;
    self
      .player_copies()
      .into_iter()
      .find(|(found, _)| *found == site)
  }

  /// Tab: gives the copies row the focus, on the copy that plays, or takes it away.
  pub(crate) fn toggle_player_copy_focus(&mut self) {
    if self.player_copy_focus().is_some() {
      self.view.player_copy_cursor = None;
      return;
    }
    let copies = self.player_copies();
    let shown = self.player_shown_track().map(|(shown, _)| shown.uri);
    let playing = self.player_playing_uri();
    let on = |uri: &Option<String>| {
      copies
        .iter()
        .find(|(_, copy)| uri.as_ref() == Some(copy))
        .map(|(site, _)| *site)
    };
    self.view.player_copy_cursor = on(&playing)
      .or_else(|| on(&shown))
      .or_else(|| copies.first().map(|(site, _)| *site));
    if self.view.player_copy_cursor.is_none() {
      self.set_status_message(self.strings().screens.player_no_copies, 3);
    }
  }

  /// The arrow keys on the copies row: moves to the next or previous copy, stopping at the ends.
  pub(crate) fn move_player_copy(&mut self, forward: bool) {
    let Some((site, _)) = self.player_copy_focus() else {
      return;
    };
    let copies = self.player_copies();
    let at = copies
      .iter()
      .position(|(found, _)| *found == site)
      .unwrap_or(0);
    let to = if forward {
      (at + 1).min(copies.len() - 1)
    } else {
      at.saturating_sub(1)
    };
    self.view.player_copy_cursor = Some(copies[to].0);
  }

  /// Enter on the copies row: plays the shown track from this platform, now and from now on. The
  /// playing track continues at its position; a preview starts from the beginning.
  pub(crate) fn play_player_copy(&mut self) {
    let (Some((site, uri)), Some((shown, duration_ms))) =
      (self.player_copy_focus(), self.player_shown_track())
    else {
      return;
    };
    let playing = self.player_playing_uri();
    let copies = self.player_copies();
    let mut kept = false;
    if link::shown_entry(self.cross_file(), &shown).is_some() {
      let dir = self.offline_dir();
      let change =
        store::default_path().and_then(|path| link::prefer_site(&path, &dir, &shown, site));
      match change {
        Ok(change) => self.after_copy_change(&change),
        Err(error) => {
          self.set_error_status_message(format!("{error:#}"), 6);
          return;
        }
      }
      kept = true;
      for (_, other) in copies.iter().filter(|(_, other)| *other != uri) {
        self.replace_queued_copy(&shown, other, &uri, site);
      }
    }
    if playing.as_deref() != Some(uri.as_str()) {
      // The shown track is the playing one when any of its copies plays.
      let from = playing.filter(|playing| copies.iter().any(|(_, copy)| copy == playing));
      let position_ms = self.song_progress_ms.min(u128::from(u32::MAX)) as u32;
      self.start_player_copy(&shown, duration_ms, &uri);
      self.copy_resume = from.map(|from| CopyResume {
        from,
        to: uri.clone(),
        position_ms,
        since: Instant::now(),
      });
    }
    self.show_in_preview(&uri);
    let strings = &self.strings().screens;
    let template = if kept {
      strings.player_copy_chosen
    } else {
      strings.player_copy_plays
    };
    self.set_status_message(format_template(template, &[("site", site_name(site))]), 4);
  }

  /// `o` on the copies row: opens this copy's web page. The choice of what plays stays.
  pub(crate) fn open_player_copy_page(&mut self) {
    let uri = self.player_copy_focus().map(|(_, uri)| uri);
    self.open_track_page(uri.as_deref());
  }

  /// `x` on the copies row: asks before unlinking this copy.
  pub(crate) fn begin_unlink_player_copy(&mut self) {
    let (Some((site, _)), Some((shown, _))) = (self.player_copy_focus(), self.player_shown_track())
    else {
      return;
    };
    if self.player_copies().len() < 2 {
      self.set_status_message(self.strings().screens.player_unlink_only_copy, 4);
      return;
    }
    self.copy_unlink = Some(CopyUnlink { shown, site });
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::UnlinkCopyConfirm),
    );
  }

  /// The copy the open unlink confirmation is about.
  pub(crate) fn copy_unlink(&self) -> Option<&CopyUnlink> {
    self.copy_unlink.as_ref()
  }

  /// The web page of the copy the confirmation is about, so the user sees which one goes.
  pub(crate) fn copy_unlink_page(&self) -> Option<String> {
    let unlink = self.copy_unlink.as_ref()?;
    let entry = link::shown_entry(self.cross_file(), &unlink.shown)?;
    page_target(&entry.candidates.get(unlink.site)?.uri).map(|(_, url)| url)
  }

  /// Takes the pending unlink, when its confirmation closes.
  pub(crate) fn take_copy_unlink(&mut self) -> Option<CopyUnlink> {
    self.copy_unlink.take()
  }

  /// Confirmed `y`: unlinks the copy in every playlist that holds the track. When it was playing,
  /// the track starts again from its next copy.
  pub(crate) fn unlink_player_copy(&mut self, unlink: CopyUnlink) {
    let CopyUnlink { shown, site } = unlink;
    let Some(wrong) = link::shown_entry(self.cross_file(), &shown)
      .and_then(|entry| entry.candidates.get(site))
      .map(|copy| copy.uri.clone())
    else {
      return;
    };
    let dir = self.offline_dir();
    let change =
      store::default_path().and_then(|path| link::unlink_copy(&path, &dir, &shown, site));
    let change = match change {
      Ok(change) => change,
      Err(error) => {
        let template = self.strings().screens.player_unlink_failed;
        let reason = format!("{error:#}");
        self.set_error_status_message(format_template(template, &[("reason", &reason)]), 6);
        return;
      }
    };
    let plays = self.player_playing_uri().as_deref() == Some(wrong.as_str());
    self.after_copy_change(&change);
    if let Some(next) = candidate_site_for_uri(&change.uri) {
      self.replace_queued_copy(&shown, &wrong, &change.uri, next);
      self.view.player_copy_cursor = Some(next);
    }
    if plays {
      self.start_player_copy(&shown, 0, &change.uri);
      self.copy_resume = None;
    }
    if shown.uri == wrong {
      self.show_in_preview(&change.uri);
    }
    let template = self.strings().screens.player_unlinked;
    let message = format_template(
      template,
      &[("title", &shown.title), ("site", site_name(site))],
    );
    self.set_status_message(message, 5);
  }

  /// Re-reads the playlists after a write, and downloads the files it dropped again.
  fn after_copy_change(&mut self, change: &CopyChange) {
    self.reload_home_playlists();
    self.refresh_cross_file_cache();
    for name in &change.download_again {
      self.offline_entry_added(name);
    }
  }

  /// Puts one copy of the shown track in place of another wherever a queue holds it.
  fn replace_queued_copy(&mut self, shown: &ShownTrack, old: &str, new: &str, site: CandidateSite) {
    let key = crate::core::mix::identity_key(&shown.artist, &shown.title);
    self.play_queue.replace_copy(&key, old, new, site);
    for track in &mut self.native_queue {
      let names = crate::core::mix::identity_key(&track.artists.join(", "), &track.name);
      if track.uri.as_deref() == Some(old) && names == key {
        track.uri = Some(new.to_string());
      }
    }
  }

  /// Starts `uri` as the copy of the shown track. When the play queue is on that track it stays
  /// there with everything after it; otherwise the copy plays next, as Enter on a result does.
  fn start_player_copy(&mut self, shown: &ShownTrack, duration_ms: u64, uri: &str) {
    if self
      .play_queue
      .now_playing()
      .is_some_and(|item| item.uri == uri)
    {
      self.apply(crate::core::action::Action::PlayUris {
        uris: vec![uri.to_string()],
        offset: None,
      });
      return;
    }
    let Some(site) = candidate_site_for_uri(uri) else {
      return;
    };
    let item = crate::core::engine::QueueItem {
      site,
      uri: uri.to_string(),
      artist: shown.artist.clone(),
      title: shown.title.clone(),
      duration_ms: (duration_ms > 0).then_some(duration_ms),
      origin: crate::core::engine::Origin::Pick,
    };
    self.play_multi_search_track(&track_for_queue_item(&item));
  }

  /// An open preview follows the copy that was chosen for it.
  fn show_in_preview(&mut self, uri: &str) {
    if let Some(track) = self.player_preview.as_mut() {
      track.uri = Some(uri.to_string());
    }
  }

  /// The URI of the copy the player has loaded. `None` while a download runs or nothing plays.
  fn loaded_copy_uri(&self) -> Option<String> {
    #[cfg(feature = "audio-decode-queue")]
    if let Some(crate::infra::queue::QueueNowPlaying::Decoded(decoded)) = self.queue_now.as_ref() {
      return (!decoded.advancing)
        .then(|| decoded.track.uri.clone())
        .flatten();
    }
    #[cfg(feature = "youtube")]
    if let Some(state) = self.youtube_playback.as_ref() {
      return (!state.advancing)
        .then(|| state.tracks.get(state.index)?.uri.clone())
        .flatten();
    }
    None
  }

  /// Continues a switched track at its old position once the new copy plays. The tick calls this.
  pub(crate) fn resume_switched_copy(&mut self) {
    let Some(resume) = self.copy_resume.as_ref() else {
      return;
    };
    match resume.step(self.loaded_copy_uri().as_deref(), resume.since.elapsed()) {
      ResumeStep::Wait => {}
      ResumeStep::Drop => self.copy_resume = None,
      ResumeStep::Seek => {
        // A stream can only seek once its audio runs.
        if self.active_source_position_ms().is_some_and(|ms| ms > 0) {
          let position_ms = resume.position_ms;
          self.copy_resume = None;
          self.seek_to(position_ms);
        }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_switched_copy_seeks_when_it_has_loaded_and_gives_up_on_another_track() {
    let resume = CopyResume {
      from: "youtube:a".into(),
      to: "soundcloud:a".into(),
      position_ms: 60_000,
      since: Instant::now(),
    };
    let soon = Duration::from_secs(3);
    assert_eq!(resume.step(Some("youtube:a"), soon), ResumeStep::Wait);
    assert_eq!(resume.step(None, soon), ResumeStep::Wait);
    assert_eq!(resume.step(Some("soundcloud:a"), soon), ResumeStep::Seek);
    assert_eq!(resume.step(Some("youtube:b"), soon), ResumeStep::Drop);
    let late = RESUME_WAIT + soon;
    assert_eq!(resume.step(None, late), ResumeStep::Drop);
  }
}
