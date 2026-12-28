//! Cross-link matcher rules and offline calibration evaluator.
//!
//! A candidate copy, wherever it came from (a page link, MusicBrainz or a search), passes three
//! checks, cheapest first: [`names_compatible`], [`length_gate`], and a comparison of the audio
//! over Chromaprint `u32` fingerprints ([`compare_fingerprints`]). Nothing is linked without
//! the last one.

use serde::{Deserialize, Serialize};

use super::DURATION_TOLERANCE_MS;

/// Duration tolerance for a regular YouTube video that must pass fingerprint proof.
pub const VIDEO_DURATION_TOLERANCE_MS: u64 = 45_000;

/// Default maximum sliding bit error rate (Hamming distance / 32 bits per word).
pub const DEFAULT_MAX_BER: f64 = 0.22;

/// Minimum gap between the mean BER across all offsets and the best offset BER.
pub const DEFAULT_MIN_MARGIN: f64 = 0.12;

/// How a copy in `cross_playlists.yml` was proven to be the same recording.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchEvidence {
  User,
  Link,
  Isrc,
  MusicBrainz,
  Fingerprint,
  Metadata,
}

impl MatchEvidence {
  #[allow(dead_code)]
  pub fn label(self) -> &'static str {
    match self {
      MatchEvidence::User => "user",
      MatchEvidence::Link => "link",
      MatchEvidence::Isrc => "isrc",
      MatchEvidence::MusicBrainz => "musicbrainz",
      MatchEvidence::Fingerprint => "fingerprint",
      MatchEvidence::Metadata => "metadata",
    }
  }
}

/// Words and phrases that mark a different version of a song. Their presence must agree between
/// two copies. A remaster is not one of them: the audio comparison decides it.
const VERSION_TOKENS: &[&str] = &[
  "radio edit",
  "sped up",
  "re recorded",
  "rerecorded",
  "remix",
  "rework",
  "bootleg",
  "flip",
  "mashup",
  "dub",
  "mix",
  "version",
  "vip",
  "extended",
  "live",
  "acoustic",
  "cover",
  "karaoke",
  "tribute",
  "instrumental",
  "acapella",
  "slowed",
  "nightcore",
  "demo",
  "edit",
];

/// Phrases that name the ordinary recording although they hold a version word.
const PLAIN_VERSION_PHRASES: &[&str] = &["original mix", "original version", "album version"];

/// Words that say nothing about which song a title names.
const FILLER_WORDS: &[&str] = &[
  "the",
  "a",
  "an",
  "of",
  "and",
  "in",
  "on",
  "to",
  "for",
  "with",
  "by",
  "official",
  "audio",
  "video",
  "visualizer",
  "visualiser",
  "lyric",
  "lyrics",
  "hq",
  "hd",
  "4k",
  "feat",
  "ft",
  "featuring",
  "prod",
  "original",
  "remaster",
  "remastered",
];

/// Words of a channel or label name that do not identify a performer.
const ARTIST_FILLER_WORDS: &[&str] = &[
  "music",
  "records",
  "recordings",
  "topic",
  "channel",
  "dj",
  "tv",
  "vevo",
];

/// The lowercase words of `text`. An apostrophe joins its word ("don't" is "dont").
fn words(text: &str) -> Vec<String> {
  text
    .to_lowercase()
    .replace(['\'', '’'], "")
    .split(|c: char| !c.is_alphanumeric())
    .filter(|w| !w.is_empty())
    .map(str::to_string)
    .collect()
}

fn position_of(words: &[String], phrase: &str) -> Option<(usize, usize)> {
  let parts: Vec<&str> = phrase.split(' ').collect();
  words
    .windows(parts.len())
    .position(|w| w.iter().zip(&parts).all(|(a, b)| a == b))
    .map(|start| (start, parts.len()))
}

/// The words of a title without the phrases that name the ordinary recording.
fn title_words(title: &str) -> Vec<String> {
  let mut words = words(title);
  for phrase in PLAIN_VERSION_PHRASES {
    while let Some((start, len)) = position_of(&words, phrase) {
      words.drain(start..start + len);
    }
  }
  words
}

/// Extracts canonical version tokens present in `title` (case-insensitive word boundaries).
pub fn version_tokens(title: &str) -> Vec<&'static str> {
  let words = title_words(title);
  VERSION_TOKENS
    .iter()
    .copied()
    .filter(|token| position_of(&words, token).is_some())
    .collect()
}

/// Whether two titles share the exact same set of version tokens.
pub fn versions_compatible(a: &str, b: &str) -> bool {
  version_tokens(a) == version_tokens(b)
}

type WordSet = std::collections::BTreeSet<String>;

/// The words that identify a title or a part of one. A title made of filler words only ("On & On")
/// keeps them.
fn significant(words: Vec<String>) -> WordSet {
  let kept: WordSet = words
    .iter()
    .filter(|w| !FILLER_WORDS.contains(&w.as_str()))
    .cloned()
    .collect();
  if kept.is_empty() {
    words.into_iter().collect()
  } else {
    kept
  }
}

fn artist_words(artist: &str) -> WordSet {
  let all = significant(words(artist));
  let kept: WordSet = all
    .iter()
    .filter(|w| !ARTIST_FILLER_WORDS.contains(&w.as_str()))
    .cloned()
    .collect();
  if kept.is_empty() {
    all
  } else {
    kept
  }
}

/// The parts of a title written as "X - Y", each as its identifying words.
fn title_parts(title: &str) -> Vec<WordSet> {
  title
    .replace(['–', '—', '|'], "-")
    .split(" - ")
    .map(|part| significant(title_words(part)))
    .filter(|part| !part.is_empty())
    .collect()
}

/// Whether two word sets share at least one word and at least half of the smaller set.
fn share_key_words(a: &WordSet, b: &WordSet) -> bool {
  let shared = a.intersection(b).count();
  shared > 0 && shared * 2 >= a.len().min(b.len())
}

/// Whether the names of two copies can be the same recording: the version words agree, an artist
/// word of one side appears on the other, and the titles share key words. This is deliberately
/// lenient about wording, because the audio comparison has the last word.
pub fn names_compatible(
  ref_artist: &str,
  ref_title: &str,
  cand_artist: &str,
  cand_title: &str,
) -> bool {
  if !versions_compatible(ref_title, cand_title) {
    return false;
  }
  let (ref_by, cand_by) = (artist_words(ref_artist), artist_words(cand_artist));
  let ref_all = significant(title_words(ref_title));
  let cand_all = significant(title_words(cand_title));
  // An uploader's name is often not the artist, so the artist may stand in the title instead.
  let named = |by: &WordSet, other_by: &WordSet, other_title: &WordSet| {
    by.iter()
      .any(|w| other_by.contains(w) || other_title.contains(w))
  };
  if !ref_by.is_empty()
    && !cand_by.is_empty()
    && !named(&ref_by, &cand_by, &cand_all)
    && !named(&cand_by, &ref_by, &ref_all)
  {
    return false;
  }

  // "Song - Artist" against "Other song - Artist": a part both titles hold (the credit) says
  // nothing about the song, so the parts left over decide.
  let (mut ref_parts, mut cand_parts) = (title_parts(ref_title), title_parts(cand_title));
  if ref_parts.len() > 1 && cand_parts.len() > 1 {
    let mut paired = 0;
    ref_parts.retain(|part| {
      let same = cand_parts
        .iter()
        .position(|other| part.is_subset(other) || other.is_subset(part));
      if let Some(index) = same {
        cand_parts.remove(index);
        paired += 1;
      }
      same.is_none()
    });
    if paired > 0 {
      if ref_parts.is_empty() || cand_parts.is_empty() {
        return paired > 1;
      }
      let join = |parts: &[WordSet]| parts.iter().flatten().cloned().collect::<WordSet>();
      return share_key_words(&join(&ref_parts), &join(&cand_parts));
    }
  }

  let without_artists = |title: &WordSet| {
    let kept: WordSet = title
      .iter()
      .filter(|w| !ref_by.contains(*w) && !cand_by.contains(*w))
      .cloned()
      .collect();
    if kept.is_empty() {
      title.clone()
    } else {
      kept
    }
  };
  share_key_words(&without_artists(&ref_all), &without_artists(&cand_all))
}

/// How a candidate's length compares with the reference track's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthGate {
  /// Within 3 s, or within 45 s for a regular YouTube video.
  Within,
  Outside,
  /// One of the lengths is not known, which is never a pass.
  Unknown,
}

pub fn length_gate(
  ref_duration_ms: Option<u64>,
  cand_duration_ms: Option<u64>,
  is_regular_youtube_video: bool,
) -> LengthGate {
  let (Some(a), Some(b)) = (ref_duration_ms, cand_duration_ms) else {
    return LengthGate::Unknown;
  };
  let tolerance = if is_regular_youtube_video {
    VIDEO_DURATION_TOLERANCE_MS
  } else {
    DURATION_TOLERANCE_MS
  };
  if a.abs_diff(b) <= tolerance {
    LengthGate::Within
  } else {
    LengthGate::Outside
  }
}

/// Whether a YouTube description carries an Art Track marker.
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_youtube_art_track(description: &str) -> bool {
  let lower = description.to_ascii_lowercase();
  lower.contains("auto-generated by youtube") || lower.contains("provided to youtube by")
}

/// Extracts Bandcamp, SoundCloud, and YouTube track/watch links from arbitrary text.
#[cfg_attr(not(test), allow(dead_code))]
pub fn extract_music_links(text: &str) -> Vec<String> {
  let mut links = Vec::new();
  for raw in
    text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']'))
  {
    let trimmed = raw
      .trim_start_matches(['(', '['])
      .trim_end_matches([',', '.', ';', ':']);
    let Ok(url) = url::Url::parse(trimmed) else {
      continue;
    };
    if !matches!(url.scheme(), "https" | "http") {
      continue;
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let is_music = host == "youtu.be"
      || host == "youtube.com"
      || host.ends_with(".youtube.com")
      || host == "soundcloud.com"
      || host.ends_with(".soundcloud.com")
      || host.ends_with(".bandcamp.com");
    if is_music {
      let normalized = url.to_string();
      if !links.contains(&normalized) {
        links.push(normalized);
      }
    }
  }
  links
}

/// Extracts an ISRC (12 alphanumeric chars: CC-XXX-YY-NNNNN) from text or JSON.
#[cfg_attr(not(test), allow(dead_code))]
pub fn extract_isrc(text: &str) -> Option<String> {
  // Prefer explicit JSON field when present (e.g. Bandcamp `isrcCode` or JSON-LD `isrcCode`).
  if let Some(pos) = text.to_ascii_lowercase().find("isrccode") {
    let tail = &text[pos + "isrccode".len()..];
    for token in tail.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
      if let Some(code) = normalize_isrc(token) {
        return Some(code);
      }
    }
  }
  for token in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
    if let Some(code) = normalize_isrc(token) {
      return Some(code);
    }
  }
  None
}

#[cfg_attr(not(test), allow(dead_code))]
fn normalize_isrc(raw: &str) -> Option<String> {
  let clean: String = raw
    .chars()
    .filter(|c| *c != '-')
    .map(|c| c.to_ascii_uppercase())
    .collect();
  let bytes = clean.as_bytes();
  if bytes.len() != 12 {
    return None;
  }
  let valid = bytes[0..2].iter().all(u8::is_ascii_alphabetic)
    && bytes[2..5].iter().all(u8::is_ascii_alphanumeric)
    && bytes[5..12].iter().all(u8::is_ascii_digit);
  valid.then_some(clean)
}

/// Extracts external music URLs from a MusicBrainz `/ws/2/` JSON payload carrying `relations`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_musicbrainz_urls(json: &serde_json::Value) -> Vec<String> {
  let mut out = Vec::new();
  if let Some(relations) = json.get("relations").and_then(|v| v.as_array()) {
    for rel in relations {
      if let Some(resource) = rel
        .get("url")
        .and_then(|u| u.get("resource"))
        .and_then(|r| r.as_str())
      {
        for link in extract_music_links(resource) {
          if !out.contains(&link) {
            out.push(link);
          }
        }
      }
    }
  }
  out
}

/// Result of sliding bit-error-rate comparison between two Chromaprint `u32` arrays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerprintComparison {
  pub min_ber: f64,
  pub mean_ber: f64,
  pub best_offset: isize,
  pub accepted: bool,
}

/// Compares two Chromaprint `u32` slices over offsets `-max_offset..=max_offset`, dividing
/// Hamming distance by a fixed 32 bits per word.
pub fn compare_fingerprints(
  a: &[u32],
  b: &[u32],
  max_offset: usize,
  max_ber: f64,
  min_margin: f64,
) -> FingerprintComparison {
  let span = max_offset as isize;
  // A few words at the very end can agree by chance, so an offset needs a real overlap.
  let min_overlap = (a.len().min(b.len()) * 3 / 5).max(1);
  let mut min_ber = f64::INFINITY;
  let mut best_offset = 0isize;
  let mut sum_ber = 0.0f64;
  let mut count = 0usize;

  for offset in -span..=span {
    let mut bit_errors = 0u64;
    let mut compared = 0usize;
    for (i, &word_a) in a.iter().enumerate() {
      let j = i as isize + offset;
      if j < 0 || j as usize >= b.len() {
        continue;
      }
      bit_errors += u64::from((word_a ^ b[j as usize]).count_ones());
      compared += 1;
    }
    if compared < min_overlap {
      continue;
    }
    let ber = bit_errors as f64 / (compared as f64 * 32.0);
    sum_ber += ber;
    count += 1;
    if ber < min_ber {
      min_ber = ber;
      best_offset = offset;
    }
  }

  if count == 0 {
    return FingerprintComparison {
      min_ber: 1.0,
      mean_ber: 1.0,
      best_offset: 0,
      accepted: false,
    };
  }
  let mean_ber = sum_ber / count as f64;
  let accepted = min_ber <= max_ber && (mean_ber - min_ber) >= min_margin;
  FingerprintComparison {
    min_ber,
    mean_ber,
    best_offset,
    accepted,
  }
}

/// A labeled pair in the offline calibration fixture.
#[derive(Debug, Clone, Deserialize)]
pub struct EvalPair {
  #[allow(dead_code)]
  pub name: String,
  pub expected_match: bool,
  #[serde(default)]
  pub ref_artist: String,
  pub ref_title: String,
  #[serde(default)]
  pub cand_artist: String,
  pub cand_title: String,
  #[serde(default)]
  pub ref_duration_ms: Option<u64>,
  #[serde(default)]
  pub cand_duration_ms: Option<u64>,
  #[serde(default)]
  pub is_regular_youtube_video: bool,
  pub ref_fp: Vec<u32>,
  pub cand_fp: Vec<u32>,
}

/// The checked-in calibration dataset evaluated by `musicatui cross eval`.
#[derive(Debug, Clone, Deserialize)]
pub struct EvalDataset {
  pub pairs: Vec<EvalPair>,
}

/// Precision/recall summary over an [`EvalDataset`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvalReport {
  pub tp: usize,
  pub fp: usize,
  pub tn: usize,
  pub fn_: usize,
  pub precision: f64,
  pub recall: f64,
}

/// Loads the embedded offline calibration fixture.
pub fn builtin_eval_dataset() -> EvalDataset {
  serde_json::from_str(include_str!("cross_eval.json"))
    .expect("built-in cross_eval.json must be valid")
}

/// Evaluates all pairs in `dataset` using the name, length and audio checks.
pub fn evaluate_pairs(dataset: &EvalDataset, max_ber: f64, min_margin: f64) -> EvalReport {
  let mut tp = 0usize;
  let mut fp = 0usize;
  let mut tn = 0usize;
  let mut fn_ = 0usize;

  for pair in &dataset.pairs {
    let named = names_compatible(
      &pair.ref_artist,
      &pair.ref_title,
      &pair.cand_artist,
      &pair.cand_title,
    );
    let gate = length_gate(
      pair.ref_duration_ms,
      pair.cand_duration_ms,
      pair.is_regular_youtube_video,
    );
    let predicted = if !named || gate != LengthGate::Within {
      false
    } else {
      let max_offset = if pair.is_regular_youtube_video {
        45
      } else {
        15
      };
      compare_fingerprints(&pair.ref_fp, &pair.cand_fp, max_offset, max_ber, min_margin).accepted
    };
    match (predicted, pair.expected_match) {
      (true, true) => tp += 1,
      (true, false) => fp += 1,
      (false, false) => tn += 1,
      (false, true) => fn_ += 1,
    }
  }
  let precision = if tp + fp == 0 {
    1.0
  } else {
    tp as f64 / (tp + fp) as f64
  };
  let recall = if tp + fn_ == 0 {
    1.0
  } else {
    tp as f64 / (tp + fn_) as f64
  };
  EvalReport {
    tp,
    fp,
    tn,
    fn_,
    precision,
    recall,
  }
}

/// One track entry carried by a `music-queue://` link (from Music Picker or direct URL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenUrlItem {
  pub url: String,
  pub artist: Option<String>,
  pub title: Option<String>,
  pub duration_ms: Option<u64>,
}

/// Parses a `music-queue://` URL into a subcommand action (`add` or `match`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenUrlAction {
  Add {
    items: Vec<OpenUrlItem>,
    playlist: Option<String>,
    verified: bool,
  },
  Match {
    url: String,
    entry: Option<String>,
  },
}

/// Maximum number of items accepted from a single `music-queue://add?items=...` URL.
pub const MAX_OPEN_URL_ITEMS: usize = 100;

/// Checks that `raw` is an HTTPS track page on Bandcamp, YouTube, or SoundCloud (matching the
/// Music Picker URL contract; rejects queries on Bandcamp/SoundCloud, playlists, and non-HTTPS).
pub fn is_valid_track_page_url(raw: &str) -> bool {
  let Ok(url) = url::Url::parse(raw) else {
    return false;
  };
  if url.scheme() != "https"
    || !url.username().is_empty()
    || url.password().is_some()
    || url.port().is_some()
  {
    return false;
  }
  let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
    return false;
  };
  let path = url.path();
  if host.ends_with(".bandcamp.com") && url.query().is_none() && url.fragment().is_none() {
    let label = host.trim_end_matches(".bandcamp.com");
    let valid_label = !label.is_empty()
      && label
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !valid_label {
      return false;
    }
    if let Some(slug) = path.strip_prefix("/track/") {
      let slug = slug.trim_end_matches('/');
      return !slug.is_empty()
        && !slug.contains('/')
        && slug
          .bytes()
          .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'%' | b'-'));
    }
    return false;
  }
  if (host == "music.youtube.com" || host == "www.youtube.com")
    && path == "/watch"
    && url.fragment().is_none()
  {
    let pairs: Vec<_> = url.query_pairs().collect();
    if pairs.len() == 1 && pairs[0].0 == "v" {
      let id = pairs[0].1.as_ref();
      return id.len() == 11
        && id
          .bytes()
          .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    }
    return false;
  }
  if host == "soundcloud.com" && url.query().is_none() && url.fragment().is_none() {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    if parts.len() == 2 && parts[1] != "sets" {
      return parts.iter().all(|part| {
        !part.is_empty()
          && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
      });
    }
  }
  false
}

/// Decodes unpadded (or padded) RFC 4648 base64url bytes.
fn decode_base64url(input: &str) -> anyhow::Result<Vec<u8>> {
  let bytes: Vec<u8> = input
    .bytes()
    .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
    .collect();
  let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
  let val = |b: u8| -> anyhow::Result<u8> {
    match b {
      b'A'..=b'Z' => Ok(b - b'A'),
      b'a'..=b'z' => Ok(b - b'a' + 26),
      b'0'..=b'9' => Ok(b - b'0' + 52),
      b'-' => Ok(62),
      b'_' => Ok(63),
      _ => anyhow::bail!("invalid base64url character {:?}", b as char),
    }
  };
  let mut chunks = bytes.chunks_exact(4);
  for chunk in &mut chunks {
    let (a, b, c, d) = (
      val(chunk[0])?,
      val(chunk[1])?,
      val(chunk[2])?,
      val(chunk[3])?,
    );
    out.push((a << 2) | (b >> 4));
    out.push((b << 4) | (c >> 2));
    out.push((c << 6) | d);
  }
  let rem = chunks.remainder();
  match rem.len() {
    0 => {}
    2 => {
      let (a, b) = (val(rem[0])?, val(rem[1])?);
      out.push((a << 2) | (b >> 4));
    }
    3 => {
      let (a, b, c) = (val(rem[0])?, val(rem[1])?, val(rem[2])?);
      out.push((a << 2) | (b >> 4));
      out.push((b << 4) | (c >> 2));
    }
    _ => anyhow::bail!("invalid base64url length"),
  }
  Ok(out)
}

#[derive(Debug, Deserialize)]
struct PickerJsonItem {
  url: String,
  #[serde(default)]
  artist: Option<String>,
  #[serde(default)]
  title: Option<String>,
  #[serde(default)]
  duration: Option<f64>,
}

fn parse_picker_items(encoded: &str, max_items: usize) -> anyhow::Result<Vec<OpenUrlItem>> {
  let raw = decode_base64url(encoded)?;
  let parsed: Vec<PickerJsonItem> = serde_json::from_slice(&raw)
    .map_err(|err| anyhow::anyhow!("invalid Music Picker JSON payload: {err}"))?;
  if parsed.is_empty() || parsed.len() > max_items {
    anyhow::bail!("music-queue:// items must contain 1 to {max_items} tracks");
  }
  let mut out = Vec::with_capacity(parsed.len());
  for (idx, item) in parsed.into_iter().enumerate() {
    if !is_valid_track_page_url(&item.url) {
      anyhow::bail!(
        "track {} is not a valid Bandcamp, YouTube or SoundCloud track page: {}",
        idx + 1,
        item.url
      );
    }
    let duration_ms = item
      .duration
      .filter(|d| d.is_finite() && *d >= 0.0)
      .map(|d| (d * 1000.0).floor() as u64);
    out.push(OpenUrlItem {
      url: item.url,
      artist: item.artist.filter(|s| !s.is_empty()),
      title: item.title.filter(|s| !s.is_empty()),
      duration_ms,
    });
  }
  Ok(out)
}

/// Parses `music-queue://add?items=...&verified=1`, `music-queue://add?url=...`,
/// `music-queue://match?items=...`, and `music-queue://match?url=...`.
pub fn parse_music_queue_url(raw: &str) -> anyhow::Result<OpenUrlAction> {
  let parsed = url::Url::parse(raw)?;
  if parsed.scheme() != "music-queue" {
    anyhow::bail!(
      "unsupported URL scheme {:?}; expected music-queue://",
      parsed.scheme()
    );
  }
  let action = parsed.host_str().unwrap_or_default();
  let mut items_param = None;
  let mut target_url = None;
  let mut playlist = None;
  let mut entry = None;
  let mut verified = false;
  for (key, value) in parsed.query_pairs() {
    match key.as_ref() {
      "items" => items_param = Some(value.into_owned()),
      "url" => target_url = Some(value.into_owned()),
      "playlist" => playlist = Some(value.into_owned()),
      "entry" => entry = Some(value.into_owned()),
      "verified" => verified = value == "1" || value.eq_ignore_ascii_case("true"),
      _ => {}
    }
  }
  match action {
    "add" => {
      let items = if let Some(encoded) = items_param {
        parse_picker_items(&encoded, MAX_OPEN_URL_ITEMS)?
      } else if let Some(url) = target_url {
        if !is_valid_track_page_url(&url) {
          anyhow::bail!("not a valid Bandcamp, YouTube or SoundCloud track page: {url}");
        }
        vec![OpenUrlItem {
          url,
          artist: None,
          title: None,
          duration_ms: None,
        }]
      } else {
        anyhow::bail!("music-queue://add missing `items` or `url` query parameter");
      };
      Ok(OpenUrlAction::Add {
        items,
        playlist,
        verified,
      })
    }
    "match" => {
      let url = if let Some(encoded) = items_param {
        let mut items = parse_picker_items(&encoded, 1)?;
        items.remove(0).url
      } else if let Some(url) = target_url {
        if !is_valid_track_page_url(&url) {
          anyhow::bail!("not a valid Bandcamp, YouTube or SoundCloud track page: {url}");
        }
        url
      } else {
        anyhow::bail!("music-queue://match missing `items` or `url` query parameter");
      };
      Ok(OpenUrlAction::Match { url, entry })
    }
    other => anyhow::bail!("unknown music-queue:// action {other:?}"),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_version_word_must_be_on_both_titles_or_on_neither() {
    assert!(!versions_compatible("Midnight", "Midnight (Remix)"));
    assert!(!versions_compatible("Midnight", "Midnight (Instrumental)"));
    assert!(!versions_compatible(
      "Friends And Strangers",
      "Friends And Strangers (Re-recorded)"
    ));
    assert!(versions_compatible(
      "Midnight (Radio Edit)",
      "Midnight - Radio Edit"
    ));
    assert!(versions_compatible(
      "Midnight",
      "Midnight (Original Mix) [2010 Remaster]"
    ));
  }

  #[test]
  fn the_wrong_copies_once_linked_are_refused_by_name() {
    let heron = "Gil Scott-Heron";
    for (artist, title, cand_artist, cand_title) in [
      (heron, "Gun", "thecaptain", "Gil Scott-Heron - Angel Dust"),
      (heron, "Gun", heron, "Angel Dust"),
      (
        heron,
        "Gun",
        "A-Cee",
        "Gil Scott-Heron - Gun (1981 45 Bullet Version) A-Cee's Way",
      ),
      (
        "DeeLoveMusic",
        "Cane - Gil Scott-Heron & Brian Jackson",
        "Sydney Kessyson of Soul",
        "We Almost Lost Detroit - Gil Scott-Heron & Brian Jackson",
      ),
      (
        "DeeLoveMusic",
        "Cane - Gil Scott-Heron & Brian Jackson",
        heron,
        "Gil Scott-Heron - We Almost Lost Detroit",
      ),
      (
        "Ronnie Laws",
        "Friends And Strangers",
        "Ronnie Laws",
        "Friends And Strangers (Re-Recorded)",
      ),
      ("Lone", "Airglow", "Someone Else", "Airglow"),
    ] {
      assert!(
        !names_compatible(artist, title, cand_artist, cand_title),
        "{title} / {cand_title}"
      );
    }
  }

  #[test]
  fn names_may_differ_in_wording_when_they_share_key_words() {
    for (artist, title, cand_artist, cand_title) in [
      (
        "Lone",
        "Airglow",
        "Some Uploader",
        "Lone - Airglow (Official Audio)",
      ),
      (
        "DeeLoveMusic",
        "Cane - Gil Scott-Heron & Brian Jackson",
        "Gil Scott-Heron",
        "Cane",
      ),
      ("Björk", "Jóga", "björk", "Jóga (Remastered)"),
      ("Erykah Badu", "On & On", "Erykah Badu", "On and On"),
      ("Justice", "Justice", "Justice", "Justice"),
      ("A", "Don't Stop (X Remix)", "A", "Dont Stop - X Remix"),
    ] {
      assert!(
        names_compatible(artist, title, cand_artist, cand_title),
        "{title} / {cand_title}"
      );
    }
  }

  #[test]
  fn an_unknown_length_is_never_a_pass() {
    let song = Some(180_000);
    assert_eq!(length_gate(song, Some(182_000), false), LengthGate::Within);
    assert_eq!(length_gate(song, Some(200_000), false), LengthGate::Outside);
    assert_eq!(length_gate(song, Some(200_000), true), LengthGate::Within);
    assert_eq!(length_gate(song, None, true), LengthGate::Unknown);
    assert_eq!(length_gate(None, song, false), LengthGate::Unknown);
  }

  #[test]
  fn extracts_links_isrc_and_art_track_markers() {
    assert!(is_youtube_art_track("Provided to YouTube by Label"));
    assert!(!is_youtube_art_track("Official music video"));
    let links = extract_music_links(
      "Buy at https://artist.bandcamp.com/track/one and https://example.com/nope",
    );
    assert_eq!(links, vec!["https://artist.bandcamp.com/track/one"]);
    assert_eq!(
      extract_isrc(r#"{"isrcCode":"US-S1Z-99-00001"}"#).as_deref(),
      Some("USS1Z9900001")
    );
  }

  #[test]
  fn parses_musicbrainz_url_relations() {
    let payload: serde_json::Value = serde_json::json!({
      "relations": [
        { "url": { "resource": "https://soundcloud.com/a/b" } },
        { "url": { "resource": "https://musicbrainz.org/ignore" } }
      ]
    });
    assert_eq!(
      parse_musicbrainz_urls(&payload),
      vec!["https://soundcloud.com/a/b"]
    );
  }

  #[test]
  fn sliding_ber_accepts_shifted_match_and_rejects_unrelated_noise() {
    let base: Vec<u32> = (0u32..40).map(|i| i.wrapping_mul(0x9E37_79B9)).collect();
    let mut shifted = vec![0xDEAD_BEEFu32; 5];
    shifted.extend_from_slice(&base);
    let matched = compare_fingerprints(&base, &shifted, 10, DEFAULT_MAX_BER, DEFAULT_MIN_MARGIN);
    assert!(matched.accepted, "{matched:?}");
    assert_eq!(matched.best_offset, 5);

    let noise: Vec<u32> = (0u32..40).map(|i| (!i).wrapping_mul(0x85EB_CA6B)).collect();
    let rejected = compare_fingerprints(&base, &noise, 10, DEFAULT_MAX_BER, DEFAULT_MIN_MARGIN);
    assert!(!rejected.accepted, "{rejected:?}");
  }

  #[test]
  fn builtin_eval_dataset_achieves_perfect_precision_and_recall() {
    let report = evaluate_pairs(&builtin_eval_dataset(), DEFAULT_MAX_BER, DEFAULT_MIN_MARGIN);
    assert_eq!(report.fp, 0, "{report:?}");
    assert_eq!(report.fn_, 0, "{report:?}");
    assert!((report.precision - 1.0).abs() < f64::EPSILON);
    assert!((report.recall - 1.0).abs() < f64::EPSILON);
  }

  #[test]
  fn parses_music_queue_urls() {
    let add = parse_music_queue_url(
      "music-queue://add?url=https%3A%2F%2Fartist.bandcamp.com%2Ftrack%2Fone&playlist=Inbox",
    )
    .unwrap();
    assert_eq!(
      add,
      OpenUrlAction::Add {
        items: vec![OpenUrlItem {
          url: "https://artist.bandcamp.com/track/one".to_string(),
          artist: None,
          title: None,
          duration_ms: None,
        }],
        playlist: Some("Inbox".to_string()),
        verified: false,
      }
    );
    // Music Picker base64url JSON payload (unpadded):
    // [{"url":"https://soundcloud.com/some-artist/some-track","artist":"Some Artist","title":"Some Track","duration":225,"site":"soundcloud"}]
    let picker_add = parse_music_queue_url(
      "music-queue://add?items=W3sidXJsIjoiaHR0cHM6Ly9zb3VuZGNsb3VkLmNvbS9zb21lLWFydGlzdC9zb21lLXRyYWNrIiwiYXJ0aXN0IjoiU29tZSBBcnRpc3QiLCJ0aXRsZSI6IlNvbWUgVHJhY2siLCJkdXJhdGlvbiI6MjI1LCJzaXRlIjoic291bmRjbG91ZCJ9XQ&verified=1",
    )
    .unwrap();
    assert_eq!(
      picker_add,
      OpenUrlAction::Add {
        items: vec![OpenUrlItem {
          url: "https://soundcloud.com/some-artist/some-track".to_string(),
          artist: Some("Some Artist".to_string()),
          title: Some("Some Track".to_string()),
          duration_ms: Some(225_000),
        }],
        playlist: None,
        verified: true,
      }
    );
    let matched = parse_music_queue_url(
      "music-queue://match?url=https%3A%2F%2Fsoundcloud.com%2Fa%2Fb&entry=k1",
    )
    .unwrap();
    assert_eq!(
      matched,
      OpenUrlAction::Match {
        url: "https://soundcloud.com/a/b".to_string(),
        entry: Some("k1".to_string()),
      }
    );
    assert!(parse_music_queue_url("https://example.com").is_err());
    assert!(!is_valid_track_page_url("https://soundcloud.com/user/sets"));
    assert!(!is_valid_track_page_url(
      "http://artist.bandcamp.com/track/one"
    ));
    assert!(is_valid_track_page_url(
      "https://music.youtube.com/watch?v=dQw4w9WgXcQ"
    ));
  }
}
