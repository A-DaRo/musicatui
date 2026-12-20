//! Live four-stage cross-link matcher pipeline:
//! 1. Source links and ISRC from track page metadata.
//! 2. MusicBrainz `/ws/2/url` and `/ws/2/isrc` relations (strictly 1 req/s via `governor`).
//! 3. Site search with version-token and duration guardrails (Art Tracks prioritized).
//! 4. Audio fingerprinting via `ffmpeg` (25 s slice from 25% in, 11025 Hz mono s16le)
//!    and `rusty-chromaprint` (pure Rust), preserving mandatory `instrumental`/`acapella` parity.

use std::num::NonZeroU32;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use super::site::Site;
use super::site_client::{SiteCandidate, SiteClient};
use crate::core::cross_playlists::matcher::{
  check_guardrails, compare_fingerprints, extract_isrc, extract_music_links,
  mandatory_versions_compatible, parse_musicbrainz_urls, DurationGate, MatchEvidence,
  DEFAULT_MAX_BER, DEFAULT_MIN_MARGIN,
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
pub async fn fetch_source_proofs(page_url: &str, cancel: &CancellationToken) -> SourceProofs {
  let client = match reqwest::Client::builder()
    .user_agent(USER_AGENT)
    .timeout(Duration::from_secs(8))
    .build()
  {
    Ok(c) => c,
    Err(_) => return SourceProofs::default(),
  };
  let html = tokio::select! {
    _ = cancel.cancelled() => return SourceProofs::default(),
    res = client.get(page_url).send() => match res {
      Ok(resp) if resp.status().is_success() => resp.text().await.unwrap_or_default(),
      _ => return SourceProofs::default(),
    },
  };
  let external_links = extract_music_links(&html)
    .into_iter()
    .filter(|link| !same_site_page(link, page_url))
    .collect();
  SourceProofs {
    isrc: extract_isrc(&html),
    external_links,
  }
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

/// Evaluates Stage 3 search candidates using version-token and duration guardrails.
/// Returns `(candidate, needs_fingerprint)` with Art Tracks checked first.
pub fn select_guardrail_candidate<'a>(
  ref_title: &str,
  ref_duration_ms: Option<u64>,
  candidates: &'a [SiteCandidate],
) -> Option<(&'a SiteCandidate, bool)> {
  let mut ordered: Vec<&SiteCandidate> = candidates.iter().collect();
  ordered.sort_by_key(|c| !c.art_track);

  let mut fp_fallback: Option<&SiteCandidate> = None;
  for cand in ordered {
    let is_regular_video = cand.site == CandidateSite::YouTube && !cand.art_track;
    match check_guardrails(
      ref_title,
      ref_duration_ms,
      &cand.title,
      cand.duration_ms,
      is_regular_video,
    ) {
      DurationGate::Exact => return Some((cand, false)),
      DurationGate::NeedsFingerprint => {
        if fp_fallback.is_none() && mandatory_versions_compatible(ref_title, &cand.title) {
          fp_fallback = Some(cand);
        }
      }
      DurationGate::Reject => {}
    }
  }
  fp_fallback.map(|c| (c, true))
}

/// Decodes a 25 s slice (starting 25% into the track) via `ffmpeg` to 11025 Hz mono s16le PCM
/// and returns its Chromaprint `u32` fingerprint vector.
pub async fn fingerprint_stream_url(
  stream_url: &str,
  duration_ms: Option<u64>,
) -> Result<Vec<u32>> {
  let start_secs = duration_ms
    .map(|ms| ((ms as f64 / 1000.0) * 0.25).max(0.0))
    .unwrap_or(15.0);
  let start_arg = format!("{start_secs:.1}");

  let output = Command::new("ffmpeg")
    .args([
      "-nostdin",
      "-loglevel",
      "error",
      "-ss",
      &start_arg,
      "-t",
      "25",
      "-i",
      stream_url,
      "-f",
      "s16le",
      "-acodec",
      "pcm_s16le",
      "-ac",
      "1",
      "-ar",
      "11025",
      "-",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .output()
    .await
    .context("running ffmpeg for audio fingerprint")?;

  if !output.status.success() || output.stdout.len() < 4410 {
    bail!("ffmpeg produced insufficient audio for fingerprinting");
  }

  let samples: Vec<i16> = output
    .stdout
    .chunks_exact(2)
    .map(|b| i16::from_le_bytes([b[0], b[1]]))
    .collect();

  tokio::task::spawn_blocking(move || -> Result<Vec<u32>> {
    let config = rusty_chromaprint::Configuration::preset_test2();
    let mut fp = rusty_chromaprint::Fingerprinter::new(&config);
    fp.start(11025, 1)
      .map_err(|e| anyhow::anyhow!("chromaprint init failed: {e:?}"))?;
    fp.consume(&samples);
    fp.finish();
    Ok(fp.fingerprint().to_vec())
  })
  .await
  .context("chromaprint task failed")?
}

/// Compares a reference and candidate stream using Stage 4 fingerprint proof.
pub async fn confirm_by_fingerprint<R: SiteClient, C: SiteClient>(
  ref_client: &R,
  ref_target: &str,
  ref_duration_ms: Option<u64>,
  cand_client: &C,
  cand_target: &str,
  cand_duration_ms: Option<u64>,
  is_regular_youtube_video: bool,
) -> Option<MatchEvidence> {
  let (ref_url, cand_url) = tokio::join!(
    ref_client.stream_url(ref_target),
    cand_client.stream_url(cand_target),
  );
  let (Ok(ref_url), Ok(cand_url)) = (ref_url, cand_url) else {
    return None;
  };
  let (ref_fp, cand_fp) = tokio::join!(
    fingerprint_stream_url(&ref_url, ref_duration_ms),
    fingerprint_stream_url(&cand_url, cand_duration_ms),
  );
  let (Ok(ref_fp), Ok(cand_fp)) = (ref_fp, cand_fp) else {
    return None;
  };
  // ±15 s window normally (~120 items at 0.1238 s), ±45 s for regular YouTube videos.
  let max_offset = if is_regular_youtube_video { 360 } else { 120 };
  let cmp = compare_fingerprints(
    &ref_fp,
    &cand_fp,
    max_offset,
    DEFAULT_MAX_BER,
    DEFAULT_MIN_MARGIN,
  );
  cmp.accepted.then_some(MatchEvidence::Fingerprint)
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
