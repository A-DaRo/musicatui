//! Client-side ("Spotify-style") shuffle for native streaming playback.
//!
//! When shuffle is on and a Spotify context (playlist / album / Liked Songs)
//! starts on the native streaming device, the app fetches the context's track
//! list, shuffles it once (selected track first) and loads the flat URI list
//! into Spirc via `LoadRequest::from_tracks` — instead of delegating shuffle to
//! Spirc/Spotify, which regenerate the shuffle order on every context reload
//! (so a queue suspend/resume could repeat already-played tracks).
//!
//! The app-owned play order lives in
//! [`App::native_spotify_shuffle`](crate::core::app::App::native_spotify_shuffle).
//! Playback starts instantly from the tracks already on hand; a background
//! fetch completes the full context (capped) and swaps it in with a single
//! reload that preserves the playback position.
//!
//! The pure order/merge helpers at the top are unconditional so the slim
//! (non-`streaming`) CI build still compiles and runs their tests.

/// Full-context fetch cap. Beyond this the shuffle covers the first
/// `MAX_NATIVE_SHUFFLE_TRACKS` tracks of the context (with a status message)
/// rather than stalling playback behind an unbounded pagination walk.
#[allow(dead_code)]
pub(crate) const MAX_NATIVE_SHUFFLE_TRACKS: usize = 3000;

/// Fisher-Yates shuffle with the track at `first` moved to the front — the
/// same permutation shape as the decoded sources' `shuffle_in_place`, so the
/// selected/current track keeps playing and everything else follows once.
#[allow(dead_code)]
pub(crate) fn shuffled_order(mut uris: Vec<String>, first: usize) -> Vec<String> {
  use rand::seq::SliceRandom;
  if first < uris.len() {
    uris.swap(0, first);
  }
  if uris.len() > 1 {
    uris[1..].shuffle(&mut rand::rng());
  }
  uris
}

/// Merge a completed full-context fetch into a partially-loaded play order:
/// the already-played prefix (`order[..=index]`) is preserved verbatim, and
/// every fetched track not accounted for by that prefix follows in a fresh
/// shuffled order. Duplicate-safe: the prefix consumes fetched occurrences one
/// for one.
#[allow(dead_code)]
pub(crate) fn merge_full_fetch(order: &[String], index: usize, fetched: &[String]) -> Vec<String> {
  fold_full_context(order, index, fetched, true)
}

/// Shared body of [`merge_full_fetch`]: preserve the already-played prefix
/// (`order[..=index]`) verbatim and append every fetched track not accounted
/// for by that prefix. `shuffle_rest` randomizes the appended tail (shuffle on)
/// or keeps it in fetched (natural) order (shuffle off). Duplicate-safe: the
/// prefix consumes fetched occurrences one for one. Keeping the prefix intact
/// leaves the currently-playing track fixed at `index`, so callers can anchor
/// on that index instead of a duplicate-ambiguous URI lookup.
#[allow(dead_code)]
pub(crate) fn fold_full_context(
  order: &[String],
  index: usize,
  fetched: &[String],
  shuffle_rest: bool,
) -> Vec<String> {
  use rand::seq::SliceRandom;
  use std::collections::HashMap;

  let prefix_end = (index + 1).min(order.len());
  let prefix = &order[..prefix_end];
  let mut consumed: HashMap<&str, usize> = HashMap::new();
  for uri in prefix {
    *consumed.entry(uri.as_str()).or_default() += 1;
  }
  let mut rest: Vec<String> = Vec::with_capacity(fetched.len().saturating_sub(prefix.len()));
  for uri in fetched {
    if let Some(count) = consumed.get_mut(uri.as_str()) {
      if *count > 0 {
        *count -= 1;
        continue;
      }
    }
    rest.push(uri.clone());
  }
  if shuffle_rest {
    rest.shuffle(&mut rand::rng());
  }
  let mut merged = prefix.to_vec();
  merged.extend(rest);
  merged
}

/// Index of the `nth` (1-based) occurrence of `uri` in `list`, or the last
/// occurrence when there are fewer than `nth` (and `None` when absent). Used to
/// re-anchor a duplicated track onto the matching copy — by its rank among the
/// tracks played so far — instead of always the first occurrence.
#[allow(dead_code)]
pub(crate) fn nth_occurrence(list: &[String], uri: &str, nth: usize) -> Option<usize> {
  let mut seen = 0;
  let mut last = None;
  for (i, u) in list.iter().enumerate() {
    if u == uri {
      seen += 1;
      last = Some(i);
      if seen >= nth.max(1) {
        return Some(i);
      }
    }
  }
  last
}

/// Whether two URI lists hold the same tracks (order-insensitive,
/// duplicate-aware) — used to skip a pointless reload when the initially
/// loaded tracks already were the whole context.
#[allow(dead_code)]
pub(crate) fn same_track_multiset(a: &[String], b: &[String]) -> bool {
  if a.len() != b.len() {
    return false;
  }
  let mut a: Vec<&str> = a.iter().map(String::as_str).collect();
  let mut b: Vec<&str> = b.iter().map(String::as_str).collect();
  a.sort_unstable();
  b.sort_unstable();
  a == b
}

#[allow(dead_code)]
fn full_fetch_reload_seek_ms(observed_progress_ms: u128, pending_seek_ms: Option<u32>) -> u32 {
  pending_seek_ms.unwrap_or_else(|| u32::try_from(observed_progress_ms).unwrap_or(u32::MAX))
}

/// Whether the reload after the full fetch plays. For a start that librespot
/// did not confirm in time, `is_playing` is the state from before the start,
/// so `pending_start_plays` decides.
#[allow(dead_code)]
fn full_fetch_reload_plays(
  drive: bool,
  pending_start_plays: Option<bool>,
  is_playing: bool,
) -> bool {
  drive && pending_start_plays.unwrap_or(is_playing)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn uris(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| format!("spotify:track:{id}")).collect()
  }

  #[test]
  fn shuffled_order_moves_selected_to_front_and_keeps_every_track() {
    let original = uris(&["a", "b", "c", "d", "e"]);
    let shuffled = shuffled_order(original.clone(), 3);
    assert_eq!(shuffled[0], "spotify:track:d");
    let mut a = original.clone();
    let mut b = shuffled.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "shuffle must be a permutation");
  }

  #[test]
  fn shuffled_order_handles_out_of_range_and_tiny_lists() {
    assert!(shuffled_order(Vec::new(), 0).is_empty());
    assert_eq!(shuffled_order(uris(&["a"]), 5), uris(&["a"]));
  }

  #[test]
  fn merge_preserves_played_prefix_and_covers_the_rest_once() {
    // Initial lazy session: only the selected track was loaded and played.
    let order = uris(&["d"]);
    let fetched = uris(&["a", "b", "c", "d", "e"]);
    let merged = merge_full_fetch(&order, 0, &fetched);
    assert_eq!(merged[0], "spotify:track:d");
    assert_eq!(merged.len(), 5);
    let mut rest = merged[1..].to_vec();
    rest.sort();
    assert_eq!(rest, uris(&["a", "b", "c", "e"]));
  }

  #[test]
  fn nth_occurrence_resolves_by_duplicate_rank() {
    let list = uris(&["a", "b", "a", "c", "a"]);
    assert_eq!(nth_occurrence(&list, "spotify:track:a", 1), Some(0));
    assert_eq!(nth_occurrence(&list, "spotify:track:a", 2), Some(2));
    assert_eq!(nth_occurrence(&list, "spotify:track:a", 3), Some(4));
    // Fewer than `nth` copies falls back to the last occurrence.
    assert_eq!(nth_occurrence(&list, "spotify:track:a", 9), Some(4));
    assert_eq!(nth_occurrence(&list, "spotify:track:z", 1), None);
  }

  #[test]
  fn fold_with_natural_tail_keeps_context_order_for_shuffle_off() {
    // Shuffle toggled off mid-fetch: the played prefix stays put and the rest
    // follows in the fetched (natural) order, not a re-shuffle.
    let order = uris(&["c"]);
    let fetched = uris(&["a", "b", "c", "d", "e"]);
    let folded = fold_full_context(&order, 0, &fetched, false);
    assert_eq!(folded, uris(&["c", "a", "b", "d", "e"]));
  }

  #[test]
  fn merge_is_duplicate_safe() {
    // "d" appears twice in the playlist; the played copy consumes exactly one.
    let order = uris(&["d", "b"]);
    let fetched = uris(&["a", "b", "d", "d"]);
    let merged = merge_full_fetch(&order, 1, &fetched);
    assert_eq!(&merged[..2], &uris(&["d", "b"])[..]);
    assert_eq!(merged.len(), 4);
    let mut rest = merged[2..].to_vec();
    rest.sort();
    assert_eq!(rest, uris(&["a", "d"]));
  }

  #[test]
  fn merge_drops_played_tracks_no_longer_in_the_context() {
    // A played track was removed from the playlist between load and fetch:
    // the prefix keeps it (it already played), the rest covers the fetch.
    let order = uris(&["x", "b"]);
    let merged = merge_full_fetch(&order, 1, &uris(&["a", "b", "c"]));
    assert_eq!(&merged[..2], &uris(&["x", "b"])[..]);
    let mut rest = merged[2..].to_vec();
    rest.sort();
    assert_eq!(rest, uris(&["a", "c"]));
  }

  #[test]
  fn same_track_multiset_is_order_insensitive_but_count_sensitive() {
    assert!(same_track_multiset(
      &uris(&["a", "b", "b"]),
      &uris(&["b", "a", "b"])
    ));
    assert!(!same_track_multiset(&uris(&["a", "b"]), &uris(&["a", "a"])));
    assert!(!same_track_multiset(&uris(&["a"]), &uris(&["a", "a"])));
  }

  #[test]
  fn pending_new_track_reload_starts_at_zero_instead_of_stale_progress() {
    assert_eq!(full_fetch_reload_seek_ms(80_000, Some(0)), 0);
  }

  #[test]
  fn confirmed_track_reload_preserves_observed_progress() {
    assert_eq!(full_fetch_reload_seek_ms(2_500, None), 2_500);
  }

  #[test]
  fn pending_mid_track_reload_preserves_its_captured_position() {
    assert_eq!(full_fetch_reload_seek_ms(81_000, Some(80_000)), 80_000);
  }

  #[test]
  fn an_unconfirmed_start_reload_plays_against_a_stale_paused_state() {
    assert!(full_fetch_reload_plays(true, Some(true), false));
  }

  #[test]
  fn an_unconfirmed_start_reload_keeps_a_pause_from_after_the_start() {
    assert!(!full_fetch_reload_plays(true, Some(false), true));
  }

  #[test]
  fn a_confirmed_reload_keeps_the_play_state() {
    assert!(full_fetch_reload_plays(true, None, true));
    assert!(!full_fetch_reload_plays(true, None, false));
  }

  #[test]
  fn a_reload_behind_another_player_does_not_play() {
    assert!(!full_fetch_reload_plays(false, Some(true), true));
  }
}
