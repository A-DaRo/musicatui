//! What the cross-link lookup reads from outside: the links and ISRC on a track page, the
//! MusicBrainz relations (strictly 1 req/s through `governor`), and the audio of two passages,
//! decoded by `ffmpeg` and fingerprinted by `rusty-chromaprint`. The rules are in
//! `core::cross_playlists::matcher` and the order of the steps in `link_lookup`.

use std::num::NonZeroU32;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use super::site::Site;
use crate::core::cross_playlists::matcher::{
  compare_fingerprints, extract_isrc, extract_music_links, parse_musicbrainz_urls, DEFAULT_MAX_BER,
  DEFAULT_MIN_MARGIN,
};
use crate::core::cross_playlists::CandidateSite;

/// Default MusicBrainz Web Service root.
pub const DEFAULT_MUSICBRAINZ_BASE: &str = "https://musicbrainz.org";

/// Optional env override for loopback tests.
pub const MUSICBRAINZ_BASE_URL_ENV: &str = "MUSICATUI_MUSICBRAINZ_BASE_URL";

/// Descriptive User-Agent per MusicBrainz guidelines (no personal data).
const USER_AGENT: &str = concat!(
  "musicatui/",
  env!("CARGO_PKG_VERSION"),
  " (https://github.com/A-DaRo/musicatui)"
);

/// Resolves the MusicBrainz base URL from an optional env value.
pub fn musicbrainz_base_with(env_value: Option<&str>) -> String {
  env_value
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .unwrap_or(DEFAULT_MUSICBRAINZ_BASE)
    .trim_end_matches('/')
    .to_string()
}

/// Shared 1 req/s rate limiter for MusicBrainz calls across the whole process.
fn mb_limiter() -> &'static Arc<DefaultDirectRateLimiter> {
  static LIMITER: OnceLock<Arc<DefaultDirectRateLimiter>> = OnceLock::new();
  LIMITER.get_or_init(|| {
    let quota = Quota::per_second(NonZeroU32::new(1).expect("nonzero"));
    Arc::new(RateLimiter::direct(quota))
  })
}

/// Result of Stage 1 (reading an existing copy's public page metadata).
#[derive(Debug, Clone, Default)]
pub struct SourceProofs {
  pub isrc: Option<String>,
  pub external_links: Vec<String>,
}

/// Fetches a track page (bounded timeout, descriptive UA) and extracts music links & ISRC.
pub async fn fetch_source_proofs(page_url: &str) -> Result<SourceProofs> {
  let client = reqwest::Client::builder()
    .user_agent(USER_AGENT)
    .timeout(Duration::from_secs(8))
    .build()?;
  let response = client.get(page_url).send().await?.error_for_status()?;
  let html = response.text().await?;
  let external_links = extract_music_links(&html)
    .into_iter()
    .filter(|link| !same_site_page(link, page_url))
    .collect();
  Ok(SourceProofs {
    isrc: extract_isrc(&html),
    external_links,
  })
}

fn same_site_page(a: &str, b: &str) -> bool {
  let host = |s: &str| {
    url::Url::parse(s)
      .ok()
      .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
  };
  matches!((host(a), host(b)), (Some(ha), Some(hb)) if ha == hb)
}

/// Maps any HTTPS music page URL into `(CandidateSite, canonical_uri)`.
pub fn uri_for_external_link(link: &str) -> Option<(CandidateSite, String)> {
  let url = url::Url::parse(link).ok()?;
  let host = url.host_str()?.to_ascii_lowercase();
  if host == "youtu.be" {
    let id = url.path().trim_matches('/').split('/').next()?;
    if super::is_valid_video_id(id) {
      return Some((CandidateSite::YouTube, super::uri_for_video_id(id)));
    }
  } else if host == "youtube.com" || host.ends_with(".youtube.com") {
    let id = url
      .query_pairs()
      .find(|(k, _)| k == "v")
      .map(|(_, v)| v.to_string())?;
    if super::is_valid_video_id(&id) {
      return Some((CandidateSite::YouTube, super::uri_for_video_id(&id)));
    }
  } else if host == "soundcloud.com" || host.ends_with(".soundcloud.com") {
    let uri = Site::SoundCloud.page_uri(link).ok()?;
    return Some((CandidateSite::SoundCloud, uri));
  } else if host.ends_with(".bandcamp.com") && url.path().contains("/track/") {
    let uri = Site::Bandcamp.page_uri(link).ok()?;
    return Some((CandidateSite::Bandcamp, uri));
  }
  None
}

/// Outcome of Stage 2 MusicBrainz lookup.
#[derive(Debug, Clone, Default)]
pub struct MusicBrainzResult {
  pub recording_mbid: Option<String>,
  pub external_links: Vec<String>,
}

/// Queries MusicBrainz by URL and/or ISRC (respecting the shared 1 req/s rate limiter).
pub async fn lookup_musicbrainz(
  base_url: &str,
  resource_url: Option<&str>,
  isrc: Option<&str>,
  cancel: &CancellationToken,
) -> MusicBrainzResult {
  let client = match reqwest::Client::builder()
    .user_agent(USER_AGENT)
    .timeout(Duration::from_secs(10))
    .build()
  {
    Ok(c) => c,
    Err(_) => return MusicBrainzResult::default(),
  };
  let base = base_url.trim_end_matches('/');
  let mut out = MusicBrainzResult::default();

  if let Some(isrc) = isrc {
    let path = format!("{base}/ws/2/isrc/{isrc}?inc=url-rels&fmt=json");
    if let Some(json) = mb_get_json(&client, &path, cancel).await {
      if let Some(recs) = json.get("recordings").and_then(|v| v.as_array()) {
        if let Some(rec) = recs.first() {
          out.recording_mbid = rec
            .get("id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
          for link in parse_musicbrainz_urls(rec) {
            if !out.external_links.contains(&link) {
              out.external_links.push(link);
            }
          }
        }
      }
    }
  }

  if out.external_links.is_empty() {
    if let Some(resource) = resource_url {
      let url = {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        ser.append_pair("resource", resource);
        ser.append_pair("inc", "recording-rels+release-rels");
        ser.append_pair("fmt", "json");
        format!("{base}/ws/2/url?{}", ser.finish())
      };
      if let Some(json) = mb_get_json(&client, &url, cancel).await {
        // Follow first recording relation to fetch sibling URL relations.
        let rec_id = json
          .get("relations")
          .and_then(|v| v.as_array())
          .and_then(|rels| {
            rels.iter().find_map(|rel| {
              rel
                .get("recording")
                .and_then(|r| r.get("id"))
                .and_then(|id| id.as_str())
                .map(ToString::to_string)
            })
          });
        if let Some(id) = rec_id {
          out.recording_mbid.get_or_insert_with(|| id.clone());
          let rec_url = format!("{base}/ws/2/recording/{id}?inc=url-rels&fmt=json");
          if let Some(rec_json) = mb_get_json(&client, &rec_url, cancel).await {
            for link in parse_musicbrainz_urls(&rec_json) {
              if !out.external_links.contains(&link) {
                out.external_links.push(link);
              }
            }
          }
        }
      }
    }
  }

  out
}

async fn mb_get_json(
  client: &reqwest::Client,
  url: &str,
  cancel: &CancellationToken,
) -> Option<serde_json::Value> {
  tokio::select! {
    _ = cancel.cancelled() => return None,
    _ = mb_limiter().until_ready() => {}
  }
  tokio::select! {
    _ = cancel.cancelled() => None,
    res = client.get(url).send() => match res {
      Ok(resp) if resp.status().is_success() => resp.json().await.ok(),
      _ => None,
    },
  }
}

/// One fingerprinted passage of a copy.
#[derive(Debug, Clone)]
pub struct AudioSlice {
  pub items: Vec<u32>,
  /// Where the passage starts in the copy.
  pub start_secs: f64,
  /// The time one fingerprint item covers.
  pub item_secs: f64,
}

/// How two copies compare: each passage's best bit error rate, and how far apart their starts are.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioComparison {
  pub bit_error_rates: Vec<f64>,
  pub leads_secs: Vec<f64>,
  pub accepted: bool,
}

/// The passages compared, as fractions of the reference's length.
const SLICE_STARTS: [f64; 2] = [0.25, 0.6];

/// The length of a compared passage, for a track long enough to have it.
const SLICE_SECS: f64 = 25.0;

/// How far apart the time shifts of two passages may be in one recording.
const LEAD_TOLERANCE_SECS: f64 = 1.0;

/// Whether every passage of `reference` is found in `candidate`, at the same time shift. An edit
/// that shares one passage with the original fails on the other, or on the shift.
pub fn same_audio(
  reference: &[AudioSlice],
  candidate: &[AudioSlice],
  margin_secs: f64,
) -> AudioComparison {
  let mut out = AudioComparison {
    bit_error_rates: Vec::new(),
    leads_secs: Vec::new(),
    accepted: !reference.is_empty() && reference.len() == candidate.len(),
  };
  for (a, b) in reference.iter().zip(candidate) {
    let cmp = compare_fingerprints(
      &a.items,
      &b.items,
      a.items.len().max(b.items.len()),
      DEFAULT_MAX_BER,
      DEFAULT_MIN_MARGIN,
    );
    let lead = b.start_secs - a.start_secs + cmp.best_offset as f64 * a.item_secs;
    out.accepted &= cmp.accepted && lead.abs() <= margin_secs + LEAD_TOLERANCE_SECS;
    out.bit_error_rates.push(cmp.min_ber);
    out.leads_secs.push(lead);
  }
  if let [first, rest @ ..] = out.leads_secs.as_slice() {
    out.accepted &= rest
      .iter()
      .all(|lead| (lead - first).abs() <= LEAD_TOLERANCE_SECS);
  }
  out
}

/// Fingerprints the compared passages of a stream. They are placed by the reference's length, so
/// both copies are read at the same times, and widened by `margin_secs` on both sides.
pub async fn fingerprint_slices(
  stream_url: &str,
  ref_duration_ms: u64,
  margin_secs: f64,
) -> Result<Vec<AudioSlice>> {
  let length = ref_duration_ms as f64 / 1000.0;
  let passage = SLICE_SECS.min(length * 0.3);
  let mut slices = Vec::new();
  for fraction in SLICE_STARTS {
    let start_secs = (length * fraction - margin_secs).max(0.0);
    let end_secs = length * fraction + passage + margin_secs;
    let (items, item_secs) =
      fingerprint_passage(stream_url, start_secs, end_secs - start_secs).await?;
    slices.push(AudioSlice {
      items,
      start_secs,
      item_secs,
    });
  }
  Ok(slices)
}

/// Decodes one passage of a stream with `ffmpeg` to 11025 Hz mono PCM and fingerprints it.
/// Returns the Chromaprint items and the seconds each covers.
async fn fingerprint_passage(
  stream_url: &str,
  start_secs: f64,
  length_secs: f64,
) -> Result<(Vec<u32>, f64)> {
  let start = format!("{start_secs:.3}");
  let length = format!("{length_secs:.3}");
  let run = Command::new("ffmpeg")
    .args(["-nostdin", "-loglevel", "error", "-ss", &start])
    .args(["-t", &length, "-i", stream_url, "-vn", "-f", "s16le"])
    .args(["-acodec", "pcm_s16le", "-ac", "1", "-ar", "11025", "-"])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true)
    .output();
  let output = tokio::time::timeout(Duration::from_secs(90), run)
    .await
    .context("ffmpeg took too long to read the audio")?
    .context("running ffmpeg for audio fingerprint")?;

  // Less than five seconds of audio is not enough to compare.
  if !output.status.success() || output.stdout.len() < 11025 * 2 * 5 {
    bail!("ffmpeg produced insufficient audio for fingerprinting");
  }

  tokio::task::spawn_blocking(move || -> Result<(Vec<u32>, f64)> {
    let samples: Vec<i16> = output
      .stdout
      .chunks_exact(2)
      .map(|b| i16::from_le_bytes([b[0], b[1]]))
      .collect();
    let config = rusty_chromaprint::Configuration::preset_test2();
    let mut fp = rusty_chromaprint::Fingerprinter::new(&config);
    fp.start(11025, 1)
      .map_err(|e| anyhow::anyhow!("chromaprint init failed: {e:?}"))?;
    fp.consume(&samples);
    fp.finish();
    Ok((
      fp.fingerprint().to_vec(),
      f64::from(config.item_duration_in_seconds()),
    ))
  })
  .await
  .context("chromaprint task failed")?
}

#[cfg(test)]
mod tests {
  use super::*;
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::TcpListener;

  #[test]
  fn maps_external_music_links_to_canonical_uris() {
    assert_eq!(
      uri_for_external_link("https://youtu.be/abcdefghijk"),
      Some((CandidateSite::YouTube, "youtube:abcdefghijk".into()))
    );
    assert_eq!(
      uri_for_external_link("https://www.youtube.com/watch?v=abcdefghijk&t=10"),
      Some((CandidateSite::YouTube, "youtube:abcdefghijk".into()))
    );
    assert!(uri_for_external_link("https://artist.bandcamp.com/track/song").is_some());
    assert!(uri_for_external_link("https://soundcloud.com/artist/song").is_some());
    assert!(uri_for_external_link("https://example.com/nope").is_none());
  }

  #[tokio::test]
  async fn musicbrainz_lookup_follows_recording_url_relations() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
      for _ in 0..2 {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]);
        let first = req.lines().next().unwrap_or_default();
        let body = if first.starts_with("GET /ws/2/url?") {
          r#"{"relations":[{"recording":{"id":"rec-123"}}]}"#
        } else {
          r#"{"id":"rec-123","relations":[{"url":{"resource":"https://artist.bandcamp.com/track/demo"}}]}"#
        };
        let resp = format!(
          "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
          body.len()
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
      }
    });

    let cancel = CancellationToken::new();
    let res = lookup_musicbrainz(
      &format!("http://{addr}"),
      Some("https://www.youtube.com/watch?v=abcdefghijk"),
      None,
      &cancel,
    )
    .await;
    assert_eq!(res.recording_mbid.as_deref(), Some("rec-123"));
    assert_eq!(
      res.external_links,
      vec!["https://artist.bandcamp.com/track/demo"]
    );
    server.await.unwrap();
  }
}
