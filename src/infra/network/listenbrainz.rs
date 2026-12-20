//! Service-lane handler for ListenBrainz token validation, stats, friends' listens,
//! offline queue flush, and loved-recordings sync.

use crate::core::app::{LbAuthState, ListenBrainzSnapshot};
use crate::infra::listenbrainz::{
  base_url_with, resolve_token_with, ListenBrainzClient, OfflineQueue, StatsRange,
  LISTENBRAINZ_BASE_URL_ENV, LISTENBRAINZ_TOKEN_ENV,
};
use crate::infra::network::Network;

const MAX_FRIENDS_FETCHED: usize = 10;

impl Network {
  pub(super) async fn load_listenbrainz(
    &mut self,
    range: StatsRange,
    generation: u64,
    force_auth: bool,
  ) {
    let (helper_command, cached_user) = {
      let app = self.app.lock().await;
      let user = match &app.listenbrainz.auth {
        LbAuthState::LoggedIn { user_name } if !force_auth => Some(user_name.clone()),
        _ => None,
      };
      (app.user_config.behavior.credential_command.clone(), user)
    };

    let token = tokio::task::spawn_blocking(move || {
      let env_val = std::env::var(LISTENBRAINZ_TOKEN_ENV).ok();
      resolve_token_with(env_val.as_deref(), &helper_command)
    })
    .await
    .ok()
    .flatten();

    let Some(token) = token else {
      let mut app = self.app.lock().await;
      app.apply_listenbrainz_logged_out(
        generation,
        "No ListenBrainz token found. Set MUSICATUI_LISTENBRAINZ_TOKEN or store it with your credential helper (`webtoken login listenbrainz`).".to_string(),
      );
      return;
    };

    let base_url = base_url_with(std::env::var(LISTENBRAINZ_BASE_URL_ENV).ok().as_deref());
    let client = ListenBrainzClient::new(base_url, token);

    let user_name = match cached_user {
      Some(user) => user,
      None => match client.validate_token().await {
        Ok(validated) => validated.user_name,
        Err(err) => {
          let mut app = self.app.lock().await;
          app.apply_listenbrainz_logged_out(generation, format!("Sign-in failed: {err:#}"));
          return;
        }
      },
    };

    // Best-effort offline queue flush while connected.
    let queue_path = crate::core::paths::app_state_dir().map(|d| d.join("listenbrainz_queue.json"));
    let mut offline_pending = 0usize;
    if let Some(path) = queue_path.as_deref() {
      let mut queue = OfflineQueue::load(path).unwrap_or_default();
      if !queue.is_empty() {
        let _ = client.flush_offline_queue(&mut queue, 25).await;
        offline_pending = queue.len();
        if queue.is_empty() {
          let _ = std::fs::remove_file(path);
        } else {
          let _ = queue.save(path);
        }
      }
    }

    let (artists_res, recs_res, activity_res, following_res, loved_res) = tokio::join!(
      client.fetch_artist_stats(&user_name, range, 20),
      client.fetch_recording_stats(&user_name, range, 20),
      client.fetch_listening_activity(&user_name, range),
      client.fetch_following(&user_name),
      client.fetch_loved(&user_name),
    );

    let mut errors = Vec::new();
    let top_artists = artists_res.unwrap_or_else(|e| {
      errors.push(format!("artists: {e:#}"));
      Vec::new()
    });
    let top_recordings = recs_res.unwrap_or_else(|e| {
      errors.push(format!("recordings: {e:#}"));
      Vec::new()
    });
    let activity = activity_res.unwrap_or_else(|e| {
      errors.push(format!("activity: {e:#}"));
      Vec::new()
    });
    let loved = loved_res.unwrap_or_else(|e| {
      errors.push(format!("loves: {e:#}"));
      Vec::new()
    });
    let following = following_res.unwrap_or_else(|e| {
      errors.push(format!("following: {e:#}"));
      Vec::new()
    });

    let mut friends = Vec::new();
    if !following.is_empty() {
      use futures::StreamExt;
      let per_user: Vec<_> = futures::stream::iter(following.into_iter().take(MAX_FRIENDS_FETCHED))
        .map(|friend_name| {
          let c = client.clone();
          async move {
            let (now_res, recent_res) = tokio::join!(
              c.fetch_playing_now(&friend_name),
              c.fetch_user_listens(&friend_name, 2),
            );
            let mut rows = Vec::new();
            if let Ok(Some(now)) = now_res {
              rows.push(now);
            }
            if let Ok(recent) = recent_res {
              rows.extend(recent);
            }
            rows
          }
        })
        .buffered(4)
        .collect()
        .await;
      for rows in per_user {
        friends.extend(rows);
      }
      // Show playing-now first, then most recent timestamp first.
      friends.sort_by(|a, b| {
        b.playing_now
          .cmp(&a.playing_now)
          .then_with(|| b.listened_at.unwrap_or(0).cmp(&a.listened_at.unwrap_or(0)))
      });
    }

    let snapshot = ListenBrainzSnapshot {
      user_name,
      range,
      top_artists,
      top_recordings,
      activity,
      friends,
      offline_pending,
      loved,
      error: (!errors.is_empty()).then(|| errors.join("; ")),
    };
    let mut app = self.app.lock().await;
    app.apply_listenbrainz_snapshot(generation, snapshot);
  }
}
