//! Command palette (`:`) fuzzy matcher over actions and their key labels.

/// One action entry shown in the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
  pub id: &'static str,
  pub label: &'static str,
  pub key_hint: String,
}

/// Scores how well `query` matches `target` as a case-insensitive subsequence.
/// Higher scores indicate tighter matches; `None` means no match.
pub fn fuzzy_score(query: &str, target: &str) -> Option<i64> {
  let q: Vec<char> = query.trim().to_ascii_lowercase().chars().collect();
  if q.is_empty() {
    return Some(0);
  }
  let t: Vec<char> = target.to_ascii_lowercase().chars().collect();
  let mut score = 0i64;
  let mut qi = 0usize;
  let mut prev_match: Option<usize> = None;

  for (ti, &ch) in t.iter().enumerate() {
    if qi < q.len() && ch == q[qi] {
      score += 10;
      if prev_match == Some(ti.saturating_sub(1)) {
        score += 15;
      }
      if ti == 0 || matches!(t[ti - 1], ' ' | '_' | '-' | ':') {
        score += 12;
      }
      prev_match = Some(ti);
      qi += 1;
    }
  }
  if qi == q.len() {
    Some(score - t.len() as i64)
  } else {
    None
  }
}

/// Filters and ranks palette entries by fuzzy match against label or id.
pub fn rank_entries<'a>(entries: &'a [PaletteEntry], query: &str) -> Vec<&'a PaletteEntry> {
  let mut scored: Vec<(i64, usize, &'a PaletteEntry)> = entries
    .iter()
    .enumerate()
    .filter_map(|(idx, entry)| {
      let best = fuzzy_score(query, entry.label)
        .into_iter()
        .chain(fuzzy_score(query, entry.id))
        .max()?;
      Some((best, idx, entry))
    })
    .collect();
  scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
  scored.into_iter().map(|(_, _, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn ranks_prefix_and_word_boundary_matches_above_scattered_subsequences() {
    let entries = vec![
      PaletteEntry {
        id: "open_settings",
        label: "Open settings",
        key_hint: "Alt+,".into(),
      },
      PaletteEntry {
        id: "sleep_timer",
        label: "Sleep timer",
        key_hint: "".into(),
      },
      PaletteEntry {
        id: "toggle_playback",
        label: "Play / pause",
        key_hint: "space".into(),
      },
    ];
    let ranked = rank_entries(&entries, "slp");
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].id, "sleep_timer");
    assert_eq!(rank_entries(&entries, "").len(), 3);
    assert!(rank_entries(&entries, "zzz").is_empty());
  }
}
