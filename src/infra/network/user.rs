use super::requests::is_rate_limited_error;
use super::{ids, IoEvent, Network};
use crate::core::app::{ActiveBlock, BrowseCategory, BrowsePage, DiscoverShelf, RouteId, UserInfo};
use crate::core::plugin_api::TrackInfo;
use anyhow::anyhow;

use crate::infra::network::mapping::map_cursor_page;
use rspotify::model::{
  device::DevicePayload, page::CursorBasedPage, playing::PlayHistory, user::PrivateUser,
};
use rspotify::prelude::*;
use serde::Deserialize;

/// The profile as `App` keeps it.
fn user_info(user: PrivateUser) -> UserInfo {
  // `PrivateUser::country` is deprecated upstream but still the only
  // market signal available; mirror the existing read in `get_user_country`.
  #[allow(deprecated)]
  let country = user.country.map(|c| <&'static str>::from(c).to_string());
  UserInfo {
    id: user.id.id().to_string(),
    display_name: user.display_name,
    // Store the ISO 3166-1 alpha-2 code as a plain string so no rspotify
    // type leaks into App state; `App::get_user_country` re-derives it.
    country,
  }
}

impl Network {
  /// Loads the profile when `App` has none yet, and reports no failure.
  ///
  /// A frontend loads it at startup, the CLI never does. Without it a 403
  /// playlist cannot be classified as another user's, so the librespot
  /// fallback would never run. A failed load only leaves that classification
  /// `Unknown`, the same as before, so it must not fail the caller.
  ///
  /// The CLI's synchronous path, like `resolve_liked_state_now`: not an
  /// `IoEvent`, so it skips the pump's lanes and auth gate (the CLI requires a
  /// session before it gets here) and keeps only the shared funnel. A
  /// frontend loads the profile through `IoEvent::GetUser` instead.
  pub(super) async fn ensure_user_loaded(&self) {
    if self.app.lock().await.user().is_some() {
      return;
    }
    match self.spotify_get_typed::<PrivateUser>("me", &[]).await {
      Ok(user) => *self.app.lock().await.user_mut() = Some(user_info(user)),
      Err(error) => log::debug!("profile unavailable for playlist access checks: {error}"),
    }
  }
}

/// The router's `views/made-for-x` answer.
#[derive(Deserialize)]
struct MadeForYou {
  sections: Vec<DiscoverShelf>,
}

/// The router's `browse/categories` answer.
#[derive(Deserialize)]
struct BrowseCategories {
  categories: Vec<BrowseCategory>,
}

pub trait UserNetwork {
  async fn get_user(&mut self);
  /// `navigate: false` refreshes the device list without opening the device
  /// picker (used by plugin data reads).
  async fn get_devices(&mut self, navigate: bool);
  async fn get_made_for_you(&mut self);
  async fn get_browse_categories(&mut self);
  async fn get_browse_page(&mut self, uri: String, generation: u64);
  /// `navigate: false` refreshes the data without opening the screen (used by
  /// plugin data reads).
  #[allow(dead_code)]
  async fn get_recently_played(&mut self, navigate: bool);
}

impl UserNetwork for Network {
  async fn get_user(&mut self) {
    match self.spotify_get_typed::<PrivateUser>("me", &[]).await {
      Ok(user) => {
        *self.app.lock().await.user_mut() = Some(user_info(user));
      }
      Err(e) => {
        let err = anyhow!(e);
        if is_rate_limited_error(&err) {
          let mut app = self.app.lock().await;
          let strings = app.strings();
          app.set_status_message(strings.status.infra.spotify_profile_retry, 6);
          return;
        }
        self.handle_error(err).await;
      }
    }
  }

  async fn get_devices(&mut self, navigate: bool) {
    match self
      .spotify_get_typed::<DevicePayload>("me/player/devices", &[])
      .await
    {
      Ok(result) => {
        let mut app = self.app.lock().await;
        if navigate {
          app.push_navigation_stack(RouteId::SelectedDevice, ActiveBlock::SelectDevice);
        }

        app.view.selected_device_index = if result.devices.is_empty() {
          None
        } else {
          app
            .view
            .selected_device_index
            .filter(|index| *index < result.devices.len())
            .or(Some(0))
        };
        app.set_devices(result);
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::Devices);
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  async fn get_made_for_you(&mut self) {
    let result = self
      .spotify_get_typed::<MadeForYou>("views/made-for-x", &[])
      .await;
    self
      .finish_made_for_you(result.map(|page| page.sections))
      .await;
  }

  async fn get_browse_categories(&mut self) {
    let result = self
      .spotify_get_typed::<BrowseCategories>("browse/categories", &[])
      .await;
    let mut app = self.app.lock().await;
    match result {
      Ok(answer) => app.end_browse_categories_fetch(Some(answer.categories)),
      Err(error) => {
        app.end_browse_categories_fetch(None);
        self.handle_error_with_app(&mut app, error);
      }
    }
  }

  async fn get_browse_page(&mut self, uri: String, generation: u64) {
    let id = uri.strip_prefix("spotify:page:").unwrap_or(&uri);
    let result = self
      .spotify_get_typed::<BrowsePage>(&format!("browse/pages/{id}"), &[])
      .await;
    let mut app = self.app.lock().await;
    match result {
      Ok(page) => {
        app.end_browse_page_fetch(generation, Some(page));
      }
      Err(error) => {
        if app.end_browse_page_fetch(generation, None) {
          self.handle_error_with_app(&mut app, error);
        }
      }
    }
  }

  async fn get_recently_played(&mut self, navigate: bool) {
    let limit = self.large_search_limit;
    match self
      .spotify_get_typed::<CursorBasedPage<PlayHistory>>(
        "me/player/recently-played",
        &[("limit", limit.to_string())],
      )
      .await
    {
      Ok(recently_played) => {
        let domain_page = map_cursor_page(&recently_played, |ph| TrackInfo::from(&ph.track));
        let mut app = self.app.lock().await;
        // Check if these tracks are liked.
        let track_check =
          ids::track_check_ids(recently_played.items.iter().map(|ph| ph.track.id.as_ref()));
        if !track_check.is_empty() {
          app.dispatch(IoEvent::CurrentUserSavedTracksContains(track_check));
        }
        app.recently_played = Some(domain_page);
        app.sort_recently_played_items();
        app.bump_display(crate::core::app::DisplayDomain::RecentlyPlayed);
        app
          .plugin_data_generations
          .bump(crate::core::app::PluginDataKind::RecentlyPlayed);
        if navigate {
          app.push_navigation_stack(RouteId::RecentlyPlayed, ActiveBlock::RecentlyPlayed);
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }
}

impl Network {
  /// Complete the fetch through the same pump/CLI error policy as other requests.
  pub(super) async fn finish_made_for_you(&mut self, result: anyhow::Result<Vec<DiscoverShelf>>) {
    match result {
      Ok(shelves) => self.app.lock().await.end_discover_fetch(Some(shelves)),
      Err(error) => {
        self.app.lock().await.end_discover_fetch(None);
        self.handle_error(error).await;
      }
    }
  }
}
