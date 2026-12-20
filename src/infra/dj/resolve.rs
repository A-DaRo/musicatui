//! Turning names into playable URIs.
//!
//! A model hands back `(title, artist)` pairs, some of which do not exist. This
//! module searches YouTube for each one and **drops anything it cannot
//! confidently match** - hallucinated tracks are the primary failure mode once
//! the model is the recommender, and queueing a fuzzy near-miss is worse than
//! queueing nothing. Search always returns *something*, so a title match is
//! required rather than trusting the top hit.

use super::brief::{dedupe_key, normalize};
use super::DjSuggestion;
use crate::core::plugin_api::TrackInfo;
use std::collections::HashSet;

/// What came back from a resolve pass.
///
/// Not `Eq`: `TrackInfo` is only `PartialEq` (its shape is pinned by the plugin
/// contract).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolveReport {
  /// Playable tracks, in the order the suggestions arrived.
  pub resolved: Vec<TrackInfo>,
  /// `"Title - Artist"` for suggestions with no confident match.
  /// Reported back to whichever model asked, so it can correct itself on its
  /// next step rather than naming the same nonexistent track again.
  pub unresolved: Vec<String>,
  /// Searches that failed before a match could be decided.
  pub lookup_errors: Vec<String>,
  /// Tracks the current native queue could not play in this build.
  pub unavailable: Vec<String>,
  /// Resolved tracks the queue did not accept.
  pub refused: Vec<String>,
  /// Suggestions dropped because they were already queued, playing, or recently
  /// played.
  pub duplicates: Vec<String>,
}

impl ResolveReport {
  /// One-line summary for a status message or an MCP tool result.
  pub fn summary_with(&self, strings: &crate::core::i18n::Strings, queued: usize) -> String {
    let strings = &strings.status.infra;
    let mut parts = vec![strings.dj_queued(queued)];
    if !self.unresolved.is_empty() {
      parts.push(strings.dj_not_found(self.unresolved.len()));
    }
    if !self.duplicates.is_empty() {
      parts.push(strings.dj_duplicate(self.duplicates.len()));
    }
    parts.join(", ")
  }
}

/// Resolve suggestions to tracks, skipping duplicates and stopping at `cap`.
///
/// `session` holds the [`dedupe_key`] of everything to reject unheard.
pub async fn resolve_suggestions(
  suggestions: &[DjSuggestion],
  session: &HashSet<String>,
  cap: usize,
  youtube: Option<&YouTubeResolver>,
) -> ResolveReport {
  let mut report = ResolveReport::default();
  // Guards against a model repeating itself inside one reply, which it does.
  let mut claimed: HashSet<String> = HashSet::new();

  for suggestion in suggestions {
    if report.resolved.len() >= cap {
      break;
    }
    let label = suggestion.label();
    let key = dedupe_key(&suggestion.title, &suggestion.artist);
    if session.contains(&key) || !claimed.insert(key) {
      report.duplicates.push(label);
      continue;
    }

    #[cfg(feature = "youtube")]
    if let Some(track) = match youtube {
      Some(resolver) => {
        resolver
          .resolve(&suggestion.title, &suggestion.artist)
          .await
      }
      None => None,
    } {
      report.resolved.push(track);
      continue;
    }
    let _ = youtube;
    // Deliberately debug-level and never a toast: a model that invents a
    // track is routine, and surfacing it would be constant noise.
    log::debug!("DJ: no match for {label}");
    report.unresolved.push(label);
  }

  report
}

/// The YouTube search behind the name lookups.
///
/// Holds a built source rather than building one per lookup, because the
/// config read behind `build_source` needs the `App` lock.
pub struct YouTubeResolver {
  #[cfg(feature = "youtube")]
  source: crate::infra::youtube::YouTubeSource,
}

impl YouTubeResolver {
  #[cfg(feature = "youtube")]
  pub async fn new(app: &std::sync::Arc<tokio::sync::Mutex<crate::core::app::App>>) -> Self {
    Self {
      source: crate::infra::youtube::dispatch::build_source(app).await,
    }
  }

  /// Search YouTube for `search_tracks`.
  #[cfg(feature = "youtube")]
  pub async fn search(&self, query: &str, limit: usize) -> anyhow::Result<Vec<TrackInfo>> {
    use crate::core::source::Searcher;
    let mut tracks = self.source.search(query).await?.tracks;
    tracks.truncate(limit);
    Ok(tracks)
  }

  #[cfg(feature = "youtube")]
  async fn resolve(&self, title: &str, artist: &str) -> Option<TrackInfo> {
    use crate::core::source::Searcher;
    let query = format!("{artist} {title}");
    let results = match self.source.search(&query).await {
      Ok(results) => results,
      Err(e) => {
        log::debug!("DJ: YouTube search failed for {query}: {e}");
        return None;
      }
    };
    // A row from the yt-dlp fallback has a free-text title ("Radiohead - Weird
    // Fishes [HQ]"), so a strict score would reject nearly
    // everything. Require the normalised title to appear somewhere in the row.
    let wanted = normalize(title);
    results.tracks.into_iter().find(|track| {
      let haystack = normalize(&format!("{} {}", track.name, track.artists.join(" ")));
      !wanted.is_empty() && haystack.contains(&wanted)
    })
  }
}
