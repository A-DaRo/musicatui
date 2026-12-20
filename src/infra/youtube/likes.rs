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
use super::site_search::bandcamp_search_cookie;
use crate::core::app::{App, LikeOutcome, LikeReason};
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
      .user_agent("musicatui")
      .timeout(LIKE_TIMEOUT)
      .build()?,
  )
}

/// Which item a Bandcamp wishlist call put in or took out of the wishlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WishlistItem {
  Track,
  Album,
}

/// What the signed-in track page says about the wishlist: the fan, the track, and the album that
/// sells it when there is one. `crumbs` maps each endpoint to its CSRF crumb, as the page does.
#[derive(Debug, Clone, PartialEq)]
struct BandcampTrackPage {
  fan_id: u64,
  band_id: u64,
  track_id: u64,
  album_id: Option<u64>,
  crumbs: Value,
}

/// Reads the wishlist ids the way the site does: the sign-in's collect info first, then the track
/// data and the blob for anything still missing.
fn bandcamp_track_page(page: &str) -> Result<BandcampTrackPage> {
  let json = |name: &str| -> Value {
    attr_after(page, name)
      .and_then(|json| serde_json::from_str(&json).ok())
      .unwrap_or(Value::Null)
  };
  let tralbum = json("data-tralbum");
  let current = tralbum.get("current").cloned().unwrap_or(Value::Null);
  let collect = json("data-tralbum-collect-info");
  let blob = json("data-blob");
  let crumbs = match json("data-crumbs") {
    Value::Object(map) => Value::Object(map),
    _ => Value::Object(Default::default()),
  };
  let id_of = |value: &Value, key: &str| value.get(key).and_then(Value::as_u64);

  let fan_id = id_of(&collect, "fan_id")
    .or_else(|| blob.pointer("/fan_data/fan_id").and_then(Value::as_u64))
    .ok_or_else(|| anyhow!("the Bandcamp page names no fan id: the sign-in did not reach it"))?;
  let track_id = id_of(&collect, "collect_item_id")
    .or_else(|| id_of(&current, "id"))
    .ok_or_else(|| anyhow!("the Bandcamp page names no track id"))?;
  let band_id = id_of(&collect, "collect_band_id")
    .or_else(|| id_of(&current, "band_id"))
    .ok_or_else(|| anyhow!("the Bandcamp page names no band id"))?;
  Ok(BandcampTrackPage {
    fan_id,
    band_id,
    track_id,
    album_id: id_of(&current, "album_id"),
    crumbs,
  })
}

/// The Bandcamp wishlist calls of one track page: the site's form posts, with its crumb handling.
struct BandcampWishlist {
  client: reqwest::Client,
  origin: String,
  page_url: String,
  cookie: String,
  crumbs: Value,
  fan_id: u64,
  band_id: u64,
}

impl BandcampWishlist {
  /// Posts one wishlist call the way the site's `Crumb.ajax` does: a form body with the crumb for
  /// the endpoint appended, and one retry with the fresh crumb when the answer is `invalid_crumb`.
  /// Errors carry the HTTP status and Bandcamp's own error text, never the cookie.
  async fn post(&mut self, endpoint: &str, item_type: &str, item_id: u64) -> Result<()> {
    let fields = [
      ("fan_id", self.fan_id.to_string()),
      ("item_id", item_id.to_string()),
      ("item_type", item_type.to_string()),
      ("band_id", self.band_id.to_string()),
    ];
    let mut retried = false;
    loop {
      let body = form_body(&fields, self.crumbs.get(endpoint).and_then(Value::as_str));
      let request = self
        .client
        .post(format!("{}/{endpoint}", self.origin))
        .header("Cookie", &self.cookie)
        .header(
          "Content-Type",
          "application/x-www-form-urlencoded; charset=UTF-8",
        )
        .header("Accept", "application/json")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Referer", &self.page_url)
        .body(body);
      let (status, text) = super::bandcamp_throttle::send(request)
        .await
        .map_err(|error| gate_or(error, &format!("Bandcamp {endpoint} request failed")))?;
      let reply: Value = serde_json::from_str(&text).unwrap_or(Value::Null);

      if !retried && reply.get("error").and_then(Value::as_str) == Some("invalid_crumb") {
        if let Some(fresh) = reply.get("crumb").and_then(Value::as_str) {
          if let Some(crumbs) = self.crumbs.as_object_mut() {
            crumbs.insert(endpoint.to_string(), Value::String(fresh.to_string()));
          }
          retried = true;
          continue;
        }
      }
      if status.is_success() && reply.get("ok") == Some(&Value::Bool(true)) {
        return Ok(());
      }
      let detail = bandcamp_error_text(&reply);
      return Err(refused(
        status,
        format!("Bandcamp {endpoint} answered HTTP {status}{detail}"),
      ));
    }
  }
}

/// The throttle's pause as it is, so its reason reaches the screen; any other failure of a request
/// as `message` alone, which never carries the cookie.
fn gate_or(error: anyhow::Error, message: &str) -> anyhow::Error {
  if error.is::<super::bandcamp_throttle::Paused>() {
    error
  } else {
    anyhow!("{message}")
  }
}

/// The form body the site posts: the fields in order, then the endpoint's crumb when the page has one.
fn form_body(fields: &[(&str, String)], crumb: Option<&str>) -> String {
  let mut form = url::form_urlencoded::Serializer::new(String::new());
  for (name, value) in fields {
    form.append_pair(name, value);
  }
  if let Some(crumb) = crumb {
    form.append_pair("crumb", crumb);
  }
  form.finish()
}

/// Bandcamp's own reason for a refused call, shortened, as `: text`; empty when it sent none.
fn bandcamp_error_text(reply: &Value) -> String {
  reply
    .get("error_message")
    .and_then(Value::as_str)
    .or_else(|| reply.get("error").and_then(Value::as_str))
    .map(str::trim)
    .filter(|text| !text.is_empty())
    .map(|text| format!(": {}", text.chars().take(160).collect::<String>()))
    .unwrap_or_default()
}

/// Adds the Bandcamp track at `page_url` to the wishlist, or removes it (`liked == false`). A track
/// that its page refuses on its own is wishlisted with its album instead, which is reported as
/// [`WishlistItem::Album`]. Removing a like whose album was the one wishlisted (`album_wishlisted`)
/// removes that album. The ids and crumb come from the signed-in track page.
pub(crate) async fn set_bandcamp_wishlist(
  page_url: &str,
  cookie: &str,
  liked: bool,
  album_wishlisted: bool,
) -> Result<WishlistItem> {
  let client = reqwest::Client::builder()
    .user_agent(super::bandcamp_throttle::BROWSER_USER_AGENT)
    .timeout(LIKE_TIMEOUT)
    .build()?;
  let (status, page) =
    super::bandcamp_throttle::send(client.get(page_url).header("Cookie", cookie))
      .await
      .map_err(|error| gate_or(error, "Bandcamp track page request failed"))?;
  if !status.is_success() {
    return Err(refused(
      status,
      format!("Bandcamp track page answered HTTP {status}"),
    ));
  }
  let track = bandcamp_track_page(&page)?;
  let origin = reqwest::Url::parse(page_url)?
    .origin()
    .ascii_serialization();
  let mut wishlist = BandcampWishlist {
    client,
    origin,
    page_url: page_url.to_string(),
    cookie: cookie.to_string(),
    crumbs: track.crumbs.clone(),
    fan_id: track.fan_id,
    band_id: track.band_id,
  };

  if !liked && album_wishlisted {
    let album_id = track
      .album_id
      .ok_or_else(|| anyhow!("the Bandcamp page names no album to remove"))?;
    wishlist.post("uncollect_item_cb", "a", album_id).await?;
    return Ok(WishlistItem::Album);
  }
  if !liked {
    wishlist
      .post("uncollect_item_cb", "t", track.track_id)
      .await?;
    return Ok(WishlistItem::Track);
  }
  match wishlist.post("collect_item_cb", "t", track.track_id).await {
    Ok(()) => Ok(WishlistItem::Track),
    Err(track_error) => {
      let Some(album_id) = track.album_id else {
        return Err(track_error);
      };
      match wishlist.post("collect_item_cb", "a", album_id).await {
        Ok(()) => Ok(WishlistItem::Album),
        Err(album_error) => Err(anyhow!(
          "the track: {track_error:#}; its album: {album_error:#}"
        )),
      }
    }
  }
}

/// Runs one platform like for the copy at `uri` and reports the result to the Player view. Runs
/// on its own task, so the pump never waits for the network. A Bandcamp album wishlisted for a
/// track is remembered on the Liked entry, so that removing the like removes the album.
pub(crate) async fn run_platform_like(
  app: Arc<Mutex<App>>,
  uri: String,
  liked: bool,
  album_wishlisted: bool,
) {
  let outcome = match like_on_platform(&app, &uri, liked, album_wishlisted).await {
    Ok(WishlistItem::Album) if liked => {
      if let Ok(path) = crate::core::cross_playlists::store::default_path() {
        if let Err(error) =
          crate::core::cross_playlists::set_liked_bandcamp_album_wishlisted(&path, &uri, true)
        {
          log::info!("Could not remember the Bandcamp album wishlist: {error:#}");
        }
      }
      LikeOutcome::SyncedAlbum
    }
    Ok(_) => LikeOutcome::Synced,
    Err(reason) => LikeOutcome::LocalOnly(reason),
  };
  app.lock().await.finish_platform_like(&uri, outcome);
}

/// The platform call for `uri`. `Err` carries the reason the like stayed local only.
async fn like_on_platform(
  app: &Arc<Mutex<App>>,
  uri: &str,
  liked: bool,
  album_wishlisted: bool,
) -> std::result::Result<WishlistItem, LikeReason> {
  let (site, target) = Site::target_from_uri(uri).map_err(|_| LikeReason::NoPlatformCopy)?;
  let source = build_source(app).await;
  let result: Result<WishlistItem> = match site {
    Site::YouTube => source
      .with_sign_in(Service::YouTube, move |snapshot| {
        let target = target.clone();
        async move {
          let path = snapshot.youtube_cookies.ok_or_else(|| anyhow!(NoSignIn))?;
          let cookie = read_youtube_cookie(&path).await?;
          set_youtube_like(INNERTUBE_BASE, &cookie, &target, liked).await
        }
      })
      .await
      .map(|()| WishlistItem::Track),
    Site::SoundCloud => source
      .with_sign_in(Service::SoundCloud, move |snapshot| {
        let target = target.clone();
        async move {
          let token = snapshot.soundcloud_token.ok_or_else(|| anyhow!(NoSignIn))?;
          set_soundcloud_like(SOUNDCLOUD_API_BASE, token.expose(), &target, liked).await
        }
      })
      .await
      .map(|()| WishlistItem::Track),
    Site::Bandcamp => {
      source
        .with_sign_in(Service::Bandcamp, move |snapshot| {
          let target = target.clone();
          async move {
            let path = snapshot.bandcamp_cookies.ok_or_else(|| anyhow!(NoSignIn))?;
            let cookie = bandcamp_search_cookie(path.to_str()).ok_or_else(|| anyhow!(NoSignIn))?;
            set_bandcamp_wishlist(&target, &cookie, liked, album_wishlisted).await
          }
        })
        .await
    }
  };
  result.map_err(|error| {
    let detail = format!("{error:#}");
    log::info!("Platform like for {site:?} failed: {detail}");
    if error.downcast_ref::<NoSignIn>().is_some() {
      LikeReason::NotSignedIn
    } else if error.downcast_ref::<Refused>().is_some() {
      LikeReason::Refused(detail)
    } else {
      LikeReason::Failed(detail)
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

  /// A signed-in track page with fake ids: the tralbum data (with its album when `with_album`),
  /// the sign-in's collect info, the blob and the crumbs for the wishlist endpoints.
  fn signed_in_page(with_album: bool, crumbs: &str) -> &'static str {
    let current = if with_album {
      "{&quot;current&quot;:{&quot;id&quot;:555,&quot;band_id&quot;:77,&quot;album_id&quot;:888},&quot;album_url&quot;:&quot;/album/x&quot;}"
    } else {
      "{&quot;current&quot;:{&quot;id&quot;:555,&quot;band_id&quot;:77}}"
    };
    Box::leak(
      format!(
        "<html><script data-tralbum=\"{current}\"></script>\
<div data-tralbum-collect-info=\"{{&quot;fan_id&quot;:99,&quot;collect_item_id&quot;:555,&quot;collect_item_type&quot;:&quot;t&quot;,&quot;collect_band_id&quot;:77}}\"></div>\
<div data-blob=\"{{&quot;fan_data&quot;:{{&quot;fan_id&quot;:99}}}}\"></div>\
<div id=\"js-crumbs-data\" data-crumbs=\"{crumbs}\"></div></html>"
      )
      .into_boxed_str(),
    )
  }

  const CRUMB_1: &str = "{&quot;collect_item_cb&quot;:&quot;crumb-1&quot;}";

  #[tokio::test]
  async fn a_bandcamp_like_posts_the_site_form_with_the_crumb_to_collect_item_cb() {
    let (base, seen) = serve(vec![
      ("200 OK", signed_in_page(true, CRUMB_1)),
      ("200 OK", "{\"ok\":true}"),
    ])
    .await;
    let done = set_bandcamp_wishlist(
      &format!("{base}/track/x"),
      "identity=cookie-secret",
      true,
      false,
    )
    .await
    .unwrap();
    assert_eq!(done, WishlistItem::Track);
    let heads = seen.await.unwrap();
    assert!(heads[0].starts_with("GET /track/x "), "{}", heads[0]);
    assert!(
      heads[1].starts_with("POST /collect_item_cb "),
      "{}",
      heads[1]
    );
    assert!(
      heads[1].contains("fan_id=99&item_id=555&item_type=t&band_id=77&crumb=crumb-1"),
      "{}",
      heads[1]
    );
    assert!(heads[1]
      .to_lowercase()
      .contains("content-type: application/x-www-form-urlencoded"));
  }

  #[tokio::test]
  async fn an_invalid_crumb_answer_is_retried_once_with_the_fresh_crumb() {
    let (base, seen) = serve(vec![
      ("200 OK", signed_in_page(true, CRUMB_1)),
      (
        "200 OK",
        "{\"error\":\"invalid_crumb\",\"crumb\":\"fresh-2\"}",
      ),
      ("200 OK", "{\"ok\":true}"),
    ])
    .await;
    set_bandcamp_wishlist(&format!("{base}/track/x"), "identity=c", true, false)
      .await
      .unwrap();
    let heads = seen.await.unwrap();
    assert!(heads[2].contains("crumb=fresh-2"), "{}", heads[2]);
    assert!(!heads[2].contains("crumb=crumb-1"), "{}", heads[2]);
  }

  #[tokio::test]
  async fn a_track_the_page_refuses_is_wishlisted_with_its_album() {
    let (base, seen) = serve(vec![
      ("200 OK", signed_in_page(true, CRUMB_1)),
      (
        "200 OK",
        "{\"error\":true,\"error_message\":\"Not sold on its own\"}",
      ),
      ("200 OK", "{\"ok\":true}"),
    ])
    .await;
    let done = set_bandcamp_wishlist(&format!("{base}/track/x"), "identity=c", true, false)
      .await
      .unwrap();
    assert_eq!(done, WishlistItem::Album);
    let heads = seen.await.unwrap();
    assert!(
      heads[2].contains("fan_id=99&item_id=888&item_type=a&band_id=77"),
      "{}",
      heads[2]
    );
  }

  #[tokio::test]
  async fn a_refusal_with_no_album_reports_bandcamp_text_and_status_without_the_cookie() {
    let (base, _seen) = serve(vec![
      ("200 OK", signed_in_page(false, CRUMB_1)),
      (
        "403 Forbidden",
        "{\"error\":true,\"error_message\":\"Sign in again\"}",
      ),
    ])
    .await;
    let error = set_bandcamp_wishlist(
      &format!("{base}/track/x"),
      "identity=cookie-secret",
      true,
      false,
    )
    .await
    .unwrap_err();
    let text = format!("{error:#}");
    assert!(text.contains("HTTP 403 Forbidden: Sign in again"), "{text}");
    assert!(!text.contains("cookie-secret"), "{text}");
    assert!(error.downcast_ref::<Refused>().is_some());
  }

  #[tokio::test]
  async fn removing_a_like_whose_album_was_wishlisted_uncollects_the_album() {
    let (base, seen) = serve(vec![
      ("200 OK", signed_in_page(true, CRUMB_1)),
      ("200 OK", "{\"ok\":true}"),
    ])
    .await;
    let done = set_bandcamp_wishlist(&format!("{base}/track/x"), "identity=c", false, true)
      .await
      .unwrap();
    assert_eq!(done, WishlistItem::Album);
    let heads = seen.await.unwrap();
    assert!(
      heads[1].starts_with("POST /uncollect_item_cb "),
      "{}",
      heads[1]
    );
    assert!(heads[1].contains("item_id=888&item_type=a"), "{}", heads[1]);
  }

  #[tokio::test]
  async fn removing_a_plain_track_like_uncollects_the_track() {
    let (base, seen) = serve(vec![
      ("200 OK", signed_in_page(true, CRUMB_1)),
      ("200 OK", "{\"ok\":true}"),
    ])
    .await;
    let done = set_bandcamp_wishlist(&format!("{base}/track/x"), "identity=c", false, false)
      .await
      .unwrap();
    assert_eq!(done, WishlistItem::Track);
    let heads = seen.await.unwrap();
    assert!(
      heads[1].starts_with("POST /uncollect_item_cb "),
      "{}",
      heads[1]
    );
    assert!(heads[1].contains("item_id=555&item_type=t"), "{}", heads[1]);
  }

  #[test]
  fn a_signed_out_page_without_a_fan_id_is_an_error_naming_the_sign_in() {
    let page = "<script data-tralbum=\"{&quot;current&quot;:{&quot;id&quot;:1,&quot;band_id&quot;:2}}\"></script>";
    let error = bandcamp_track_page(page).unwrap_err();
    assert!(error.to_string().contains("fan id"), "{error}");
  }
}
