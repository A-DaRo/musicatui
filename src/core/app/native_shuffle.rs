use super::*;

/// The bare base62 id of a `spotify:<kind>:<id>` URI. librespot 0.8's
/// `SpotifyUri` Display prints the full URI while every app-side comparison
/// uses the bare id, so player-event handlers normalize through this once at
/// the event boundary. Anything else passes through unchanged: a bare id, and
/// notably `spotify:local:<artist>:<album>:<title>:<duration>` URIs, whose
/// only unique identity is the full string (the last segment is a duration
/// shared across unrelated local tracks).
#[allow(dead_code)]
pub(crate) fn base62_id_of(uri_or_id: &str) -> &str {
  let mut parts = uri_or_id.split(':');
  match (parts.next(), parts.next(), parts.next(), parts.next()) {
    (Some("spotify"), Some(kind), Some(id), None) if kind != "local" => id,
    _ => uri_or_id,
  }
}

/// Whether a `spotify:track:<id>` URI refers to the given bare base62 track id.
#[allow(dead_code)]
pub(crate) fn uri_matches_base62_id(uri: &str, base62_id: &str) -> bool {
  base62_id_of(uri) == base62_id
}

/// How playback moved to the track a `TrackChanged` reports, so the wrap-search
/// resolves a duplicate id to the right occurrence.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShuffleStep {
  /// Sequential forward move (auto-advance or a manual Next): the next
  /// occurrence at or after `prev + 1`.
  Forward,
  /// A manual Previous: the previous occurrence at or before `prev - 1`.
  Backward,
  /// A repeat-one auto replay: stay on the current occurrence (`prev` first).
  Stay,
}

/// Resolve which index of `order` a `TrackChanged` for `playing_base62_id`
/// refers to, given the previously-known index `prev` and how playback moved
/// ([`ShuffleStep`]).
///
/// `prev` is always searched last, so a duplicate track resolves to the
/// upcoming (`Forward`) or previous (`Backward`) copy, while a unique-track
/// re-fire still lands on `prev`. `Stay` checks `prev` first, so a repeat-one
/// replay keeps its index. Returns `None` when the id is not in `order`.
#[allow(dead_code)]
pub(crate) fn shuffle_advance_index(
  order: &[String],
  prev: usize,
  playing_base62_id: &str,
  step: ShuffleStep,
) -> Option<usize> {
  let len = order.len();
  if len == 0 {
    return None;
  }
  let prev = prev.min(len - 1);
  (0..len).find_map(|k| {
    let i = match step {
      ShuffleStep::Stay => (prev + k) % len,
      ShuffleStep::Forward => (prev + 1 + k) % len,
      ShuffleStep::Backward => (prev + len - 1 - k) % len,
    };
    uri_matches_base62_id(&order[i], playing_base62_id).then_some(i)
  })
}

impl App {}

#[cfg(test)]
mod tests {
  use super::*;

  fn track_uris(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| format!("spotify:track:{id}")).collect()
  }

  #[test]
  fn shuffle_advance_moves_onto_the_next_track_including_a_duplicate() {
    let order = track_uris(&["a", "b", "b", "c"]);
    // From "a" (0) the next "b" is the occurrence at index 1.
    assert_eq!(
      shuffle_advance_index(&order, 0, "b", ShuffleStep::Forward),
      Some(1)
    );
    // Playing the *next* "b" (a sequential advance from index 1) must resolve
    // to index 2, not stick on the current occurrence at index 1.
    assert_eq!(
      shuffle_advance_index(&order, 1, "b", ShuffleStep::Forward),
      Some(2)
    );
    assert_eq!(
      shuffle_advance_index(&order, 2, "c", ShuffleStep::Forward),
      Some(3)
    );
  }

  #[test]
  fn shuffle_advance_wraps_and_reports_missing_ids() {
    let order = track_uris(&["a", "b", "c"]);
    // Last -> first wrap (repeat-all lap).
    assert_eq!(
      shuffle_advance_index(&order, 2, "a", ShuffleStep::Forward),
      Some(0)
    );
    assert_eq!(
      shuffle_advance_index(&order, 1, "z", ShuffleStep::Forward),
      None
    );
    assert_eq!(
      shuffle_advance_index(&[], 0, "a", ShuffleStep::Forward),
      None
    );
  }

  #[test]
  fn shuffle_advance_stays_on_current_for_repeat_one() {
    let order = track_uris(&["a", "b", "a", "c"]);
    // Repeat-one replays index 0's "a" in place; it must not jump to the
    // duplicate "a" at index 2.
    assert_eq!(
      shuffle_advance_index(&order, 0, "a", ShuffleStep::Stay),
      Some(0)
    );
    // A unique track under repeat-one likewise keeps its index.
    assert_eq!(
      shuffle_advance_index(&order, 1, "b", ShuffleStep::Stay),
      Some(1)
    );
  }

  #[test]
  fn shuffle_advance_backward_resolves_the_previous_duplicate() {
    // Manual Previous through duplicates: from index 3 ("b"), Previous plays
    // "a" and must resolve to index 2 (the previous occurrence), not index 0.
    let order = track_uris(&["a", "b", "a", "b"]);
    assert_eq!(
      shuffle_advance_index(&order, 3, "a", ShuffleStep::Backward),
      Some(2)
    );
    // Forward from the same spot would instead find the earlier copy.
    assert_eq!(
      shuffle_advance_index(&order, 3, "a", ShuffleStep::Forward),
      Some(0)
    );
    // First -> last wrap going backward.
    assert_eq!(
      shuffle_advance_index(&track_uris(&["a", "b", "c"]), 0, "c", ShuffleStep::Backward),
      Some(2)
    );
  }

  #[test]
  fn base62_id_of_strips_the_uri_prefix() {
    assert_eq!(
      base62_id_of("spotify:track:6q02DsdnysAHuwmxFuI20c"),
      "6q02DsdnysAHuwmxFuI20c"
    );
    assert_eq!(base62_id_of("spotify:episode:abc"), "abc");
    // A bare id passes through unchanged.
    assert_eq!(
      base62_id_of("6q02DsdnysAHuwmxFuI20c"),
      "6q02DsdnysAHuwmxFuI20c"
    );
    // A Spotify local-track URI's only unique identity is the full string;
    // stripping to the last segment would collide tracks by duration.
    assert_eq!(
      base62_id_of("spotify:local:Artist:Album:Title:213"),
      "spotify:local:Artist:Album:Title:213"
    );
  }
}
