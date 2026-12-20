//! `App::apply`: the single write path from an [`Action`] into `App`.
//!
//! Ported from the scripting engine's effect drain, which this replaces.
//! Every arm routes through the same `App` method as the equivalent
//! keybinding, so native-streaming fast paths and throttling/coalescing are
//! automatically honoured.

use crate::core::app::{ActiveBlock, App, RouteId};
use crate::core::plugin_api;
use crate::infra::network::IoEvent;

use super::{Action, ActionOutcome, NavTarget, RepeatSetting};

impl App {
  /// Apply one frontend-neutral action. See the module doc for the rules
  /// every arm follows.
  pub fn apply(&mut self, action: Action) -> ActionOutcome {
    let outcome = self.apply_action(action);
    self.note_display_changes();
    outcome
  }

  fn apply_action(&mut self, action: Action) -> ActionOutcome {
    match action {
      Action::Play | Action::Pause => {
        let playing = matches!(action, Action::Play);
        if effective_is_playing(self) != playing {
          self.toggle_playback();
        }
      }
      Action::TogglePlayback => self.toggle_playback(),
      Action::NextTrack => self.next_track(),
      Action::PreviousTrack => self.previous_track(),
      Action::ForcePreviousTrack => self.force_previous_track(),
      Action::SeekTo(ms) => self.seek_to(ms),
      Action::SeekForward => self.seek_forwards(),
      Action::SeekBackward => self.seek_backwards(),
      Action::SetVolume(v) => self.set_volume_percent(v),
      Action::VolumeUp => self.increase_volume(),
      Action::VolumeDown => self.decrease_volume(),
      Action::SetShuffle(desired) => {
        let current = plugin_api::playback_state(self)
          .map(|p| p.shuffle)
          .unwrap_or(false);
        if current != desired {
          self.shuffle();
        }
      }
      Action::ToggleShuffle => self.shuffle(),
      Action::CycleRepeat => self.repeat(),
      Action::SetRepeat(setting) => {
        use crate::infra::queue::RepeatMode;
        let mode = match setting {
          RepeatSetting::Off => RepeatMode::Off,
          RepeatSetting::Track => RepeatMode::Track,
          RepeatSetting::Context => RepeatMode::Context,
        };
        self.dispatch_transport(IoEvent::Repeat(mode));
      }
      Action::PlayUris { uris, offset } => self.start_playback_uris(uris, offset),
      Action::QueueTrack(track) => {
        self.add_track_to_native_queue(track);
      }
      Action::PlayQueueItem { uri, position } => self.play_queue_item(&uri, position),
      Action::PlayCrossPlaylist {
        name,
        start,
        shuffle,
      } => {
        self.dispatch(IoEvent::PlayCrossPlaylist(name, start, shuffle));
      }
      Action::RemoveFromQueue { uri, position } => {
        self.remove_queue_item(&uri, position);
      }
      Action::MoveQueueItem { uri, from, to } => {
        self.move_queue_item(&uri, from, to);
      }
      Action::ClearQueue => self.clear_native_queue(),
      Action::SearchActiveSource(query) => {
        self.clear_multi_source_search();
        let source_rev = self.source_revision();
        match self.active_source {
          crate::core::source::Source::Bandcamp | crate::core::source::Source::SoundCloud => {
            self.dispatch(IoEvent::GetSiteSearchResults(
              self.active_source,
              query,
              source_rev,
            ));
          }
          crate::core::source::Source::YouTube => {
            // The older search must not publish while this one waits for the pump.
            let generation = self.begin_youtube_search();
            self.dispatch(IoEvent::GetYouTubeSearchResults(
              query, source_rev, generation,
            ));
          }
        }
      }
      Action::AddTrackToPlaylist { playlist, track } => {
        self.add_track_to_playlist(playlist, track);
      }
      Action::RemoveTrackFromPlaylist {
        playlist,
        track,
        position,
      } => self.remove_track_from_playlist(playlist, track, position),
      Action::DeletePlaylist(uri) => self.dispatch(IoEvent::DeleteYouTubePlaylist(uri)),
      Action::AddFriendByCode(code) => self.dispatch(IoEvent::AddFriendByCode(code)),
      Action::AddFriendById(user_id) => self.dispatch(IoEvent::AddFriendById(user_id)),
      Action::UnfollowFriend(user_id) => self.dispatch(IoEvent::UnfollowFriend(user_id)),
      Action::SearchFriendUsers(query) => self.search_friend_users(query),
      Action::Notify(msg, ttl) => self.set_status_message(msg, ttl),
      Action::NotifyError(msg, ttl) => self.set_error_status_message(msg, ttl),
      Action::Navigate(target) => apply_navigate(self, target),
      Action::Back => {
        self.pop_navigation_stack();
      }
      Action::Open(target) => match target {
        super::OpenTarget::SourcePlaylist(uri) => self.open_source_playlist_tracks(uri),
      },
      Action::OpenLibrary(target) => self.open_library_section(target),
      Action::SelectSource(source) => {
        self.set_active_source(source);
        self.load_source_sidebar(source);
      }
      Action::OpenAddTrackDialog => self.begin_add_track_to_playlist_flow_from_selection(),
      Action::OpenAddTrackDialogFor {
        track_id,
        track_name,
      } => self.begin_add_track_to_playlist_flow(track_id, track_name),
      Action::OpenAddPlayingTrackDialog => self.begin_add_playing_track_to_playlist_flow(),
      Action::OpenRemoveTrackDialog => self.begin_remove_track_from_playlist_flow(),
      Action::CopyUrl(target) => match target {
        super::CopyTarget::CurrentSong => self.copy_song_url(),
      },
      Action::GenerateRecap => self.generate_recap(),
      Action::GenerateStatsRecap => self.generate_stats_recap(),
      Action::CycleStatsPeriod { forward } => self.cycle_stats_period(forward),
      Action::SetPlaybarSegment { plugin, text } => match text {
        Some(t) => {
          self.plugin_playbar_segments.insert(plugin, t);
        }
        None => {
          self.plugin_playbar_segments.remove(&plugin);
        }
      },
      Action::ShowPopup(popup) => self.show_plugin_popup(popup),
      Action::ClosePopup => self.close_plugin_popup(),
      Action::SetTheme(pairs) => self.set_theme_colors(pairs),
      Action::SetSetting { id, value } => {
        return ActionOutcome::SettingsSaved {
          saved: self.set_setting(&id, value),
        };
      }
      Action::SaveSettings => {
        return ActionOutcome::SettingsSaved {
          saved: self.save_settings_from_items(),
        };
      }
      Action::CycleVisualizerStyle => self.cycle_visualizer_style(),
      Action::OpenRecap => self.open_recap(),
      Action::DismissRecapPrompt => self.dismiss_recap_prompt(),
      Action::DisableRecapPrompt => self.disable_recap_prompt(),
      Action::DismissAnnouncement { id } => self.dismiss_announcement(&id),
      Action::OpenAnnouncementUrl { id } => self.open_announcement_url(&id),
      Action::OpenChangelogLink { url } => self.open_changelog_link(&url),
      Action::SetScreenContent { name, content } => {
        self.plugin_screens.insert(name, content);
      }
      Action::ShowScreen(name) => self.open_plugin_screen(name),
      Action::CloseScreen(name) => {
        if self.get_current_route().id == RouteId::PluginScreen(name) {
          self.pop_navigation_stack();
        }
      }
      Action::QueueTracks(tracks) => {
        #[cfg(feature = "dj-core")]
        {
          return ActionOutcome::Queued {
            accepted: self.extend_native_queue_from_dj(tracks),
          };
        }
        #[cfg(not(feature = "dj-core"))]
        {
          return ActionOutcome::Queued {
            accepted: vec![false; tracks.len()],
          };
        }
      }
      Action::SetDjVibe(vibe) => {
        #[cfg(feature = "dj-core")]
        {
          // A new direction invalidates refills for the old one. The in-TUI
          // agent advances its expected generation by one after this succeeds.
          self.dj.bump_generation();
          self.dj.vibe = vibe;
        }
        #[cfg(not(feature = "dj-core"))]
        {
          let _ = vibe;
        }
      }
      // Gated on `ai-dj`, not `dj-core`: the bodies need the in-app DJ's events.
      Action::AskDj(text) => {
        let _ = text;
      }
      Action::DjVibeShift => {}
      Action::ToggleDjAutoQueue => {}
      Action::ToggleDjFreshOnly => {}
      Action::OpenDjSetup => {}
      Action::DismissDjSetup => {}
      Action::CommitDjSetup => {}
    }
    ActionOutcome::Applied
  }
}

/// Returns `true` when the current playback state indicates active playback.
fn effective_is_playing(app: &App) -> bool {
  plugin_api::playback_state(app)
    .map(|p| p.is_playing)
    .unwrap_or(false)
}

/// Replicate the matching keybinding for each nav target.
fn apply_navigate(app: &mut App, target: NavTarget) {
  match target {
    NavTarget::Home => app.push_navigation_stack(RouteId::Home, ActiveBlock::Empty),
    NavTarget::Queue => {
      app.push_navigation_stack(RouteId::Queue, ActiveBlock::Queue);
    }
    NavTarget::Settings => app.open_settings_screen(),
    NavTarget::Devices => app.open_source_picker(),
    // The help KEY also clears the help filter first (`help_menu::open`); that
    // reset needs the TUI's filtered-docs count, so it cannot live here.
    NavTarget::Help => app.push_navigation_stack(RouteId::HelpMenu, ActiveBlock::HelpMenu),
    NavTarget::Lyrics => app.push_navigation_stack(RouteId::LyricsView, ActiveBlock::LyricsView),
    NavTarget::Analysis => app.get_audio_analysis(),
    NavTarget::MiniPlayer => {
      if app.get_current_route().id == RouteId::MiniPlayer {
        app.pop_navigation_stack();
      } else {
        app.push_navigation_stack(RouteId::MiniPlayer, ActiveBlock::MiniPlayer);
      }
    }
  }
}
