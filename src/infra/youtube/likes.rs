//! Likes on the platform of the copy that plays: a YouTube Music like, a SoundCloud track like,
//! or a Bandcamp wishlist entry. Each call runs on its own task (see [`run_platform_like`]) with
//! the user's sign-in, and reports back to the Player view as a [`LikeReason`] or success.
//!
//! The request shapes are not verified against the live services; they follow the endpoints the
//! web apps use, as far as they are known. Tokens and cookies travel only in request headers,
//! and errors carry only statuses and endpoint names.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::crossfeed::SOUNDCLOUD_API_BASE;
use super::dispatch::build_source;
use super::is_valid_video_id;
use super::mix::{attr_after, innertube_post_to, INNERTUBE_BASE};
use super::platform_mix::{client_context, read_youtube_cookie};
use super::site::Site;
use super::site_search::{bandcamp_search_cookie, BANDCAMP_BASE_URL};
use crate::core::app::{App, LikeReason};
use crate::infra::credentials::{refused, Refused, Service};

const LIKE_TIMEOUT: Duration = Duration::from_secs(15);

/// The sign-in a like needs is absent: the service has no cookies file or token.
#[derive(Debug)]
struct NoSignIn;

impl std::fmt::Display for NoSignIn {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("no sign-in for this platform")
  }
}

impl std::error::Error for NoSignIn {}

/// The InnerTube request that likes a video (`like/like`), or unlikes it (`like/removelike`).
pub(crate) async fn set_youtube_like(
  base: &str,
  cookie: &str,
  video_id: &str,
  liked: bool,
) -> Result<()> {
  if !is_valid_video_id(video_id) {
    bail!("the YouTube video id is not valid");
  }
  let path = if liked {
    "/youtubei/v1/like/like?prettyPrint=false"
  } else {
    "/youtubei/v1/like/removelike?prettyPrint=false"
  };
  let body = json!({ "context": client_context(), "target": { "videoId": video_id } });
  innertube_post_to(base, path, &body, Some(cookie), LIKE_TIMEOUT).await?;
  Ok(())
}

/// Likes (`PUT`) or unlikes (`DELETE`) the SoundCloud track at `page_url`. The track's numeric id
/// comes from resolving the page address first.
pub(crate) async fn set_soundcloud_like(
  base: &str,
  token: &str,
  page_url: &str,
  liked: bool,
) -> Result<()> {
  let base = base.trim_end_matches('/');
  let mut resolve = reqwest::Url::parse(&format!("{base}/resolve"))?;
  resolve.query_pairs_mut().append_pair("url", page_url);
  let client = soundcloud_client()?;
  let answer = client
    .get(resolve)
    .header("Authorization", format!("OAuth {token}"))
    .send()
    .await
    .map_err(|_| anyhow!("SoundCloud resolve request failed"))?;
  let status = answer.status();
  if !status.is_success() {
    return Err(refused(
      status,
      format!("SoundCloud resolve answered HTTP {status}"),
    ));
  }
  let value: Value = answer.json().await?;
  let id = value
    .get("id")
    .and_then(Value::as_u64)
    .ok_or_else(|| anyhow!("SoundCloud did not resolve the track"))?;

  let method = if liked {
    reqwest::Method::PUT
  } else {
    reqwest::Method::DELETE
  };
  let answer = client
    .request(method, format!("{base}/me/track_likes/{id}"))
    .header("Authorization", format!("OAuth {token}"))
    .send()
    .await
    .map_err(|_| anyhow!("SoundCloud track likes request failed"))?;
  let status = answer.status();
  if !status.is_success() {
    return Err(refused(
      status,
      format!("SoundCloud track likes answered HTTP {status}"),
    ));
  }
  Ok(())
}

fn soundcloud_client() -> Result<reqwest::Client> {
  Ok(
    reqwest::Client::builder()
      .user_agent("spotatui")
      .timeout(LIKE_TIMEOUT)
      .build()?,
  )
}

/// Adds the Bandcamp track at `page_url` to the wishlist (`collect_item`), or removes it
/// (`uncollect_item`). The item and fan ids are read from the track page with the sign-in.
pub(crate) async fn set_bandcamp_wishlist(
  base: &str,
  cookie: &str,
  page_url: &str,
  liked: bool,
) -> Result<()> {
  let client = reqwest::Client::builder()
    .user_agent("spotatui")
    .timeout(LIKE_TIMEOUT)
    .build()?;
  let page = client
    .get(page_url)
    .header("Cookie", cookie)
    .send()
    .await
    .map_err(|_| anyhow!("Bandcamp track page request failed"))?;
  let status = page.status();
  if !status.is_success() {
    return Err(refused(
      status,
      format!("Bandcamp track page answered HTTP {status}"),
    ));
  }
  let (item_id, fan_id) = bandcamp_ids(&page.text().await?)?;

  let endpoint = if liked {
    "collect_item"
  } else {
    "uncollect_item"
  };
  let body = json!({
    "item_type": "track",
    "item_id": item_id,
    "fan_id": fan_id,
    "url": page_url,
  });
  let base = base.trim_end_matches('/');
  let answer = client
    .post(format!("{base}/api/tralbum/{endpoint}"))
    .header("Cookie", cookie)
    .json(&body)
    .send()
    .await
    .map_err(|_| anyhow!("Bandcamp wishlist request failed"))?;
  let status = answer.status();
  if !status.is_success() {
    return Err(refused(
      status,
      format!("Bandcamp {endpoint} answered HTTP {status}"),
    ));
  }
  Ok(())
}

/// The track id (from the page's `data-tralbum`) and the fan id (from its `data-blob`).
fn bandcamp_ids(page: &str) -> Result<(u64, u64)> {
  let tralbum: Value = attr_after(page, "data-tralbum")
    .and_then(|json| serde_json::from_str(&json).ok())
    .ok_or_else(|| anyhow!("the Bandcamp page has no track data"))?;
  let item_id = tralbum
    .pointer("/current/id")
    .or_else(|| tralbum.get("id"))
    .and_then(Value::as_u64)
    .ok_or_else(|| anyhow!("the Bandcamp page names no track id"))?;
  let blob: Value = attr_after(page, "data-blob")
    .and_then(|json| serde_json::from_str(&json).ok())
    .unwrap_or(Value::Null);
  let fan_id = blob
    .pointer("/fan_data/fan_id")
    .and_then(Value::as_u64)
    .ok_or_else(|| anyhow!("the Bandcamp page names no fan id"))?;
  Ok((item_id, fan_id))
}

/// Runs one platform like for the copy at `uri` and reports the result to the Player view. Runs
/// on its own task, so the pump never waits for the network.
pub(crate) async fn run_platform_like(app: Arc<Mutex<App>>, uri: String, liked: bool) {
  let outcome = like_on_platform(&app, &uri, liked).await.err();
  app.lock().await.finish_platform_like(&uri, outcome);
}

/// The platform call for `uri`. `Err` carries the reason the like stayed local only.
async fn like_on_platform(
  app: &Arc<Mutex<App>>,
  uri: &str,
  liked: bool,
) -> std::result::Result<(), LikeReason> {
  let (site, target) = Site::target_from_uri(uri).map_err(|_| LikeReason::NoPlatformCopy)?;
  let source = build_source(app).await;
  let result = match site {
    Site::YouTube => {
      source
        .with_sign_in(Service::YouTube, move |snapshot| {
          let target = target.clone();
          async move {
            let path = snapshot.youtube_cookies.ok_or_else(|| anyhow!(NoSignIn))?;
            let cookie = read_youtube_cookie(&path).await?;
            set_youtube_like(INNERTUBE_BASE, &cookie, &target, liked).await
          }
        })
        .await
    }
    Site::SoundCloud => {
      source
        .with_sign_in(Service::SoundCloud, move |snapshot| {
          let target = target.clone();
          async move {
            let token = snapshot.soundcloud_token.ok_or_else(|| anyhow!(NoSignIn))?;
            set_soundcloud_like(SOUNDCLOUD_API_BASE, token.expose(), &target, liked).await
          }
        })
        .await
    }
    Site::Bandcamp => {
      source
        .with_sign_in(Service::Bandcamp, move |snapshot| {
          let target = target.clone();
          async move {
            let path = snapshot.bandcamp_cookies.ok_or_else(|| anyhow!(NoSignIn))?;
            let cookie = bandcamp_search_cookie(path.to_str()).ok_or_else(|| anyhow!(NoSignIn))?;
            set_bandcamp_wishlist(BANDCAMP_BASE_URL, &cookie, &target, liked).await
          }
        })
        .await
    }
  };
  result.map_err(|error| {
    if error.downcast_ref::<NoSignIn>().is_some() {
      LikeReason::NotSignedIn
    } else if error.downcast_ref::<Refused>().is_some() {
      LikeReason::Refused
    } else {
      LikeReason::Failed
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
  use tokio::net::TcpListener;

  /// Serves one canned `(status line, body)` per connection on `127.0.0.1:0` and returns the base
  /// URL with a handle that yields each request head and body.
  async fn serve(
    replies: Vec<(&'static str, &'static str)>,
  ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
      let mut seen = Vec::new();
      for (status, body) in replies {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        let mut head = String::new();
        let mut length = 0usize;
        loop {
          let mut line = String::new();
          reader.read_line(&mut line).await.unwrap();
          if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
          }
          if line == "\r\n" || line.is_empty() {
            break;
          }
          head.push_str(&line);
        }
        let mut request_body = vec![0u8; length];
        reader.read_exact(&mut request_body).await.unwrap();
        seen.push(head + &String::from_utf8_lossy(&request_body));
        write_half
          .write_all(
            format!(
              "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
              body.len()
            )
            .as_bytes(),
          )
          .await
          .unwrap();
      }
      seen
    });
    (base, handle)
  }

  #[tokio::test]
  async fn a_youtube_like_posts_the_video_to_like_and_an_unlike_to_removelike() {
    let (base, seen) = serve(vec![("200 OK", "{}"), ("200 OK", "{}")]).await;
    set_youtube_like(&base, "SAPISID=abc", "abcdefghijk", true)
      .await
      .unwrap();
    set_youtube_like(&base, "SAPISID=abc", "abcdefghijk", false)
      .await
      .unwrap();
    let heads = seen.await.unwrap();
    assert!(
      heads[0].starts_with("POST /youtubei/v1/like/like?"),
      "{}",
      heads[0]
    );
    assert!(
      heads[0].contains("\"videoId\":\"abcdefghijk\""),
      "{}",
      heads[0]
    );
    assert!(
      heads[1].starts_with("POST /youtubei/v1/like/removelike?"),
      "{}",
      heads[1]
    );
  }

  #[tokio::test]
  async fn a_youtube_like_refuses_an_invalid_video_id_without_a_request() {
    assert!(
      set_youtube_like("http://127.0.0.1:1", "SAPISID=a", "bad id!", true)
        .await
        .is_err()
    );
  }

  #[tokio::test]
  async fn a_soundcloud_like_resolves_the_track_then_puts_it_in_my_likes() {
    let (base, seen) = serve(vec![("200 OK", "{\"id\":4242}"), ("200 OK", "{}")]).await;
    set_soundcloud_like(&base, "tok-secret", "https://soundcloud.com/a/b", true)
      .await
      .unwrap();
    let heads = seen.await.unwrap();
    assert!(
      heads[0].starts_with("GET /resolve?url=https%3A%2F%2Fsoundcloud.com%2Fa%2Fb"),
      "{}",
      heads[0]
    );
    assert!(
      heads[1].starts_with("PUT /me/track_likes/4242 "),
      "{}",
      heads[1]
    );
    assert!(heads[1]
      .to_lowercase()
      .contains("authorization: oauth tok-secret"));
  }

  #[tokio::test]
  async fn a_soundcloud_unlike_deletes_the_track_like() {
    let (base, seen) = serve(vec![("200 OK", "{\"id\":7}"), ("200 OK", "{}")]).await;
    set_soundcloud_like(&base, "tok", "https://soundcloud.com/a/b", false)
      .await
      .unwrap();
    let heads = seen.await.unwrap();
    assert!(
      heads[1].starts_with("DELETE /me/track_likes/7 "),
      "{}",
      heads[1]
    );
  }

  #[tokio::test]
  async fn a_failed_like_never_leaks_the_token_in_errors() {
    let (base, _seen) = serve(vec![("401 Unauthorized", "{}")]).await;
    let error = set_soundcloud_like(&base, "tok-secret", "https://soundcloud.com/a/b", true)
      .await
      .unwrap_err();
    assert!(!format!("{error:#}").contains("tok-secret"));
    assert!(error.downcast_ref::<Refused>().is_some());
  }

  #[tokio::test]
  async fn a_bandcamp_like_reads_the_ids_from_the_page_then_collects_the_track() {
    let page =
      "<html><script data-tralbum=\"{&quot;current&quot;:{&quot;id&quot;:555}}\"></script>\
      <div data-blob=\"{&quot;fan_data&quot;:{&quot;fan_id&quot;:99}}\"></div></html>";
    let (base, seen) = serve(vec![("200 OK", page), ("200 OK", "{}")]).await;
    set_bandcamp_wishlist(
      &base,
      "identity=cookie-secret",
      &format!("{base}/track/x"),
      true,
    )
    .await
    .unwrap();
    let heads = seen.await.unwrap();
    assert!(heads[0].starts_with("GET /track/x "), "{}", heads[0]);
    assert!(
      heads[1].starts_with("POST /api/tralbum/collect_item "),
      "{}",
      heads[1]
    );
    assert!(heads[1].contains("\"item_id\":555"), "{}", heads[1]);
    assert!(heads[1].contains("\"fan_id\":99"), "{}", heads[1]);
  }

  #[tokio::test]
  async fn a_bandcamp_unlike_uses_uncollect_and_a_refusal_hides_the_cookie() {
    let page = "<script data-tralbum=\"{&quot;id&quot;:1}\"></script><div data-blob=\"{&quot;fan_data&quot;:{&quot;fan_id&quot;:2}}\"></div>";
    let (base, seen) = serve(vec![("200 OK", page), ("403 Forbidden", "{}")]).await;
    let error = set_bandcamp_wishlist(
      &base,
      "identity=cookie-secret",
      &format!("{base}/track/x"),
      false,
    )
    .await
    .unwrap_err();
    let heads = seen.await.unwrap();
    assert!(
      heads[1].starts_with("POST /api/tralbum/uncollect_item "),
      "{}",
      heads[1]
    );
    assert!(!format!("{error:#}").contains("cookie-secret"));
    assert!(error.downcast_ref::<Refused>().is_some());
  }

  #[test]
  fn a_bandcamp_page_without_a_fan_id_is_an_error_naming_it() {
    let page = "<script data-tralbum=\"{&quot;id&quot;:1}\"></script>";
    let error = bandcamp_ids(page).unwrap_err();
    assert!(error.to_string().contains("fan id"));
  }
}
