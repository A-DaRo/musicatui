//! Cover art for Bandcamp and SoundCloud tracks that carry none in the app.
//!
//! A track from a cross playlist, a mix or the restored queue has no image address, so its cover
//! is looked up once: a Bandcamp track page's `og:image` and a SoundCloud oEmbed `thumbnail_url`.
//! The Bandcamp page is read with the Bandcamp sign-in when the process has one; the SoundCloud
//! oEmbed is a public endpoint with no sign-in to send. The answer goes into the App's per-URI
//! record, where the cover lookup finds it.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::Value;
use tokio::sync::Mutex;

use super::site::Site;
use super::site_search::bandcamp_sign_in_cookie;
use crate::core::app::App;
use crate::core::cross_playlists::{candidate_site_for_uri, CandidateSite};
use crate::infra::credentials;

/// The `og:image` address in a Bandcamp track page, whichever attribute comes first.
pub(crate) fn parse_og_image(html: &str) -> Option<String> {
  html
    .split('<')
    .filter(|part| part.starts_with("meta"))
    .map(|part| part.split('>').next().unwrap_or_default())
    .filter(|tag| tag.contains("\"og:image\""))
    .find_map(|tag| attribute(tag, "content"))
    .map(|url| url.replace("&amp;", "&"))
    .filter(|url| !url.is_empty())
}

/// The value of attribute `name="…"` inside one tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
  let marker = format!("{name}=\"");
  let start = tag.find(&marker)? + marker.len();
  let rest = &tag[start..];
  Some(&rest[..rest.find('"')?])
}

/// The `thumbnail_url` of a SoundCloud oEmbed answer.
pub(crate) fn parse_oembed_thumbnail(json: &Value) -> Option<String> {
  json
    .get("thumbnail_url")
    .and_then(Value::as_str)
    .filter(|url| !url.is_empty())
    .map(str::to_string)
}

/// Looks up the cover address of one Bandcamp or SoundCloud track. Other URIs have no lookup.
pub(crate) async fn resolve_track_art(uri: &str) -> Result<Option<String>> {
  let Some(site) = candidate_site_for_uri(uri) else {
    return Ok(None);
  };
  let client = reqwest::Client::builder()
    .timeout(Duration::from_secs(15))
    .user_agent(super::bandcamp_throttle::BROWSER_USER_AGENT)
    .build()?;
  let (site_of_uri, target) = Site::target_from_uri(uri)?;
  let page = site_of_uri.watch_url(&target)?;
  match site {
    CandidateSite::Bandcamp => {
      let cookie = bandcamp_sign_in_cookie(&credentials::shared(), "Bandcamp cover art").await;
      let mut request = client.get(&page);
      if let Some(cookie) = cookie {
        request = request.header(reqwest::header::COOKIE, cookie);
      }
      let (status, html) = super::bandcamp_throttle::send(request).await?;
      if !status.is_success() {
        anyhow::bail!("Bandcamp cover page answered HTTP {status}");
      }
      Ok(parse_og_image(&html))
    }
    CandidateSite::SoundCloud => {
      let url = url::Url::parse_with_params(
        "https://soundcloud.com/oembed",
        &[("format", "json"), ("url", page.as_str())],
      )?;
      let json: Value = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
      Ok(parse_oembed_thumbnail(&json))
    }
    CandidateSite::YouTube => Err(anyhow!("YouTube covers come from the video thumbnail")),
  }
}

/// The IoEvent's task: looks the cover up off the pump and hands the answer to the App, which
/// keeps it only while `generation` is still the current lookup.
pub(crate) async fn run_resolve_track_art(app: Arc<Mutex<App>>, uri: String, generation: u64) {
  let art = match resolve_track_art(&uri).await {
    Ok(art) => art,
    Err(error) => {
      log::info!("track art for {uri}: {error:#}");
      None
    }
  };
  app.lock().await.finish_track_art(generation, &uri, art);
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn og_image_is_read_whichever_attribute_comes_first() {
    let property_first = r#"<head><meta property="og:image" content="https://f4.bcbits.com/img/a3628809165_5.jpg"><meta property="og:title" content="SISTERS"></head>"#;
    assert_eq!(
      parse_og_image(property_first).as_deref(),
      Some("https://f4.bcbits.com/img/a3628809165_5.jpg")
    );
    let content_first =
      r#"<meta content="https://f4.bcbits.com/img/a1_10.jpg" name="x" property="og:image">"#;
    assert_eq!(
      parse_og_image(content_first).as_deref(),
      Some("https://f4.bcbits.com/img/a1_10.jpg")
    );
  }

  #[test]
  fn a_page_without_an_og_image_has_no_cover() {
    assert_eq!(
      parse_og_image("<html><meta property=\"og:title\" content=\"x\"></html>"),
      None
    );
    assert_eq!(
      parse_og_image("<meta property=\"og:image\" content=\"\">"),
      None
    );
    // The width and height tags name other properties, not the image itself.
    assert_eq!(
      parse_og_image("<meta property=\"og:image:width\" content=\"1200\">"),
      None
    );
  }

  #[test]
  fn og_image_query_ampersands_are_unescaped() {
    let html = r#"<meta property="og:image" content="https://x.example/a.jpg?w=1&amp;h=2">"#;
    assert_eq!(
      parse_og_image(html).as_deref(),
      Some("https://x.example/a.jpg?w=1&h=2")
    );
  }

  #[test]
  fn the_oembed_thumbnail_is_read_from_its_answer() {
    let json: Value = serde_json::from_str(
      r#"{"version":1.0,"type":"rich","title":"Flickermood by Forss","thumbnail_url":"https://i1.sndcdn.com/artworks-x-t500x500.jpg"}"#,
    )
    .unwrap();
    assert_eq!(
      parse_oembed_thumbnail(&json).as_deref(),
      Some("https://i1.sndcdn.com/artworks-x-t500x500.jpg")
    );
    let none: Value = serde_json::from_str(r#"{"title":"x"}"#).unwrap();
    assert_eq!(parse_oembed_thumbnail(&none), None);
  }
}
