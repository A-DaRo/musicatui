//! LRCLIB synced lyrics parser, active-line lookup, and request URL builders.

use serde::Deserialize;

/// Default LRCLIB API base URL.
pub const DEFAULT_LRCLIB_BASE: &str = "https://lrclib.net";

/// One timestamped lyric line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LrcLine {
  pub time_ms: u64,
  pub text: String,
}

/// Decoded response from LRCLIB `/api/get` or `/api/search`.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LrcLibResponse {
  #[serde(rename = "syncedLyrics")]
  pub synced_lyrics: Option<String>,
  #[serde(rename = "plainLyrics")]
  pub plain_lyrics: Option<String>,
}

/// Builds the `/api/get` URL for an exact metadata lookup.
pub fn get_url(base: &str, artist: &str, title: &str, album: &str, duration_secs: u64) -> String {
  let base = base.trim_end_matches('/');
  let mut serializer = url::form_urlencoded::Serializer::new(String::new());
  serializer.append_pair("artist_name", artist);
  serializer.append_pair("track_name", title);
  if !album.is_empty() {
    serializer.append_pair("album_name", album);
  }
  if duration_secs > 0 {
    serializer.append_pair("duration", &duration_secs.to_string());
  }
  format!("{base}/api/get?{}", serializer.finish())
}

/// Builds the `/api/search` fallback URL.
pub fn search_url(base: &str, artist: &str, title: &str) -> String {
  let base = base.trim_end_matches('/');
  let mut serializer = url::form_urlencoded::Serializer::new(String::new());
  serializer.append_pair("artist_name", artist);
  serializer.append_pair("track_name", title);
  format!("{base}/api/search?{}", serializer.finish())
}

/// Parses LRC `[mm:ss.xx]` or `[mm:ss.xxx]` lines into sorted [`LrcLine`] entries.
pub fn parse_lrc(lrc: &str) -> Vec<LrcLine> {
  let mut out = Vec::new();
  for line in lrc.lines() {
    let mut rest = line.trim();
    let mut times = Vec::new();
    while rest.starts_with('[') {
      let Some(end) = rest.find(']') else {
        break;
      };
      let tag = &rest[1..end];
      let Some(ms) = parse_timestamp(tag) else {
        break;
      };
      times.push(ms);
      rest = &rest[end + 1..];
    }
    let text = rest.trim().to_string();
    for time_ms in times {
      out.push(LrcLine {
        time_ms,
        text: text.clone(),
      });
    }
  }
  out.sort_by_key(|line| line.time_ms);
  out
}

fn parse_timestamp(tag: &str) -> Option<u64> {
  let (mins_str, sec_str) = tag.split_once(':')?;
  let mins: u64 = mins_str.parse().ok()?;
  let (secs_str, frac_str) = match sec_str.split_once('.') {
    Some((s, f)) => (s, f),
    None => (sec_str, "0"),
  };
  let secs: u64 = secs_str.parse().ok()?;
  let frac_ms: u64 = match frac_str.len() {
    0 => 0,
    1 => frac_str.parse::<u64>().ok()? * 100,
    2 => frac_str.parse::<u64>().ok()? * 10,
    _ => frac_str[..3].parse::<u64>().ok()?,
  };
  Some(mins * 60_000 + secs * 1_000 + frac_ms)
}

/// Returns the index of the line active at `position_ms`, if playback has reached the first line.
pub fn active_line_index(lines: &[LrcLine], position_ms: u64) -> Option<usize> {
  if lines.is_empty() || position_ms < lines[0].time_ms {
    return None;
  }
  Some(
    lines
      .partition_point(|line| line.time_ms <= position_ms)
      .saturating_sub(1),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_lrc_timestamps_and_finds_active_line() {
    let lines = parse_lrc("[00:12.50]First line\n[01:02.125]Second\n[00:05.00]Intro");
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].text, "Intro");
    assert_eq!(lines[1].time_ms, 12_500);
    assert_eq!(lines[2].time_ms, 62_125);
    assert_eq!(active_line_index(&lines, 4_999), None);
    assert_eq!(active_line_index(&lines, 5_000), Some(0));
    assert_eq!(active_line_index(&lines, 20_000), Some(1));
    assert_eq!(active_line_index(&lines, 99_000), Some(2));
  }

  #[test]
  fn builds_lrclib_get_and_search_urls() {
    let get = get_url(
      DEFAULT_LRCLIB_BASE,
      "Nina Simone",
      "Sinnerman",
      "Pastel Blues",
      620,
    );
    assert!(get.starts_with("https://lrclib.net/api/get?"));
    assert!(get.contains("duration=620"));
    let search = search_url("http://127.0.0.1:8080/", "Nina Simone", "Sinnerman");
    assert!(search.starts_with("http://127.0.0.1:8080/api/search?"));
  }
}
