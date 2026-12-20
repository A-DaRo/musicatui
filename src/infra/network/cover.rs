//! Cover art fetch and decode for the IoEvent pump.

use super::Network;

impl Network {
  /// Fetch and decode the current track's cover art, then store it. Runs entirely
  /// off the `App` lock (the download/decode is the slow part and must never hold
  /// the render loop's mutex, #142); the guard is only re-acquired at the end to
  /// store the finished image and update the status. Cover art is non-essential,
  /// so a failure only logs and flips the status to `Failed` (never surfaces a
  /// blocking error).
  #[cfg(feature = "art-decode")]
  pub(super) async fn fetch_cover_art(&mut self, request: crate::core::art::CoverArtRequest) {
    use crate::core::art::{fetch_and_decode, CoverArtRequest, CoverArtStatus};

    let key = request.key().to_string();

    // Skip the download/decode when we already hold art for this exact key
    // (e.g. consecutive tracks that share an album cover): just mark it loaded.
    {
      let mut app = self.app.lock().await;
      if app.desired_cover_art_key.as_deref() != Some(key.as_str()) {
        return;
      }
      if app.cover_art.key() == Some(key.as_str()) {
        app.cover_art.status = CoverArtStatus::Loaded;
        return;
      }
    }

    let result = match request {
      CoverArtRequest::Url(url) => fetch_and_decode(&url).await,
    };

    // Dominant-color extraction for the adaptive theme: one pass over a 64x64
    // thumbnail, but still done here, off the App lock, like the decode above.
    let palette = result
      .as_ref()
      .ok()
      .and_then(crate::core::cover_theme::extract_palette);

    let mut app = self.app.lock().await;
    if app.desired_cover_art_key.as_deref() != Some(key.as_str()) {
      return;
    }
    match result {
      Ok(img) => {
        app.store_cover_art(key, img, palette);
        app.cover_art.status = CoverArtStatus::Loaded;
      }
      Err(err) => {
        log::warn!("cover art load failed: {err}");
        // Drop any stale art so the pane shows the "unavailable" placeholder
        // rather than the previous track's image.
        app.clear_cover_art();
        app.cover_art.status = CoverArtStatus::Failed;
      }
    }
  }
}
