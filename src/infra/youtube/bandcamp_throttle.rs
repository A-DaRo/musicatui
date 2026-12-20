//! One throttle for every request musicatui makes to Bandcamp.
//!
//! Bandcamp sits behind a bot check that answers a burst of requests from one address with a
//! "Client Challenge" page, and then lets the artist pages time out. Every Bandcamp request goes
//! through this throttle: requests leave one at a time, at least [`SPACING`] apart, with a browser
//! user agent; and a challenge page, an HTTP 429 or 503, or a timed-out request pauses all
//! Bandcamp calls for [`PAUSE`]. While paused, a call fails at once with [`Paused`], whose text
//! says why and until when, so the screens show one clear reason and the site is left alone
//! until the block can lift.
//!
//! Only requests to `bandcamp.com` and its subdomains are throttled: the tests' local servers and
//! every other site pass straight through.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::{DateTime, Local};

/// The user agent every Bandcamp request carries: a current desktop Firefox, the browser the
/// web app runs in.
pub(crate) const BROWSER_USER_AGENT: &str =
  "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

/// The shortest time between two Bandcamp requests.
const SPACING: Duration = Duration::from_secs(1);

/// How long every Bandcamp call waits after the site pushed back.
const PAUSE: Duration = Duration::from_secs(30 * 60);

/// A Bandcamp call refused because the site pushed back a moment ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Paused {
  /// The wall-clock time the pause ends, for the message.
  pub until: DateTime<Local>,
}

impl std::fmt::Display for Paused {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "Bandcamp is slowing this connection down: paused until {}",
      self.until.format("%H:%M")
    )
  }
}

impl std::error::Error for Paused {}

/// The throttle's state: when the next request may leave, and the pause, if one is running.
#[derive(Debug)]
struct Throttle {
  next_slot: Option<Instant>,
  paused_until: Option<(Instant, DateTime<Local>)>,
}

impl Throttle {
  const fn new() -> Self {
    Throttle {
      next_slot: None,
      paused_until: None,
    }
  }

  /// The moment a request asked for at `now` may leave, or the running pause. Each granted
  /// request takes its own slot, so requests asked for together leave [`SPACING`] apart.
  fn reserve(&mut self, now: Instant) -> std::result::Result<Instant, Paused> {
    if let Some((until, wall)) = self.paused_until {
      if now < until {
        return Err(Paused { until: wall });
      }
      self.paused_until = None;
    }
    let slot = self.next_slot.map_or(now, |next| next.max(now));
    self.next_slot = Some(slot + SPACING);
    Ok(slot)
  }

  /// Start the pause at `now`, with `wall_now` the same moment on the wall clock. A pause that
  /// is already running keeps its end, so a burst of failures does not stretch it.
  fn trip(&mut self, now: Instant, wall_now: DateTime<Local>) -> Paused {
    if let Some((until, wall)) = self.paused_until {
      if now < until {
        return Paused { until: wall };
      }
    }
    let wall = wall_now + chrono::Duration::from_std(PAUSE).unwrap_or_default();
    self.paused_until = Some((now + PAUSE, wall));
    Paused { until: wall }
  }
}

fn throttle() -> &'static Mutex<Throttle> {
  static THROTTLE: OnceLock<Mutex<Throttle>> = OnceLock::new();
  THROTTLE.get_or_init(|| Mutex::new(Throttle::new()))
}

/// Whether `url` is on Bandcamp's own domain, the only requests the throttle holds.
fn is_bandcamp(url: &reqwest::Url) -> bool {
  url
    .host_str()
    .is_some_and(|host| host == "bandcamp.com" || host.ends_with(".bandcamp.com"))
}

/// Whether `body` is the bot check's challenge page rather than the page asked for.
fn is_challenge(body: &str) -> bool {
  body.contains("<title>Client Challenge</title>") || body.contains("/_fs-ch-")
}

/// Wait for this request's turn, or fail at once with [`Paused`] while a pause runs.
async fn admit() -> Result<()> {
  let slot = throttle()
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .reserve(Instant::now())?;
  tokio::time::sleep_until(slot.into()).await;
  Ok(())
}

/// Start the pause and return its error, logging why once.
fn trip(reason: &str) -> anyhow::Error {
  let paused = throttle()
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .trip(Instant::now(), Local::now());
  log::warn!(
    "Bandcamp pushed back ({reason}); every Bandcamp call waits until {}",
    paused.until.format("%H:%M")
  );
  paused.into()
}

/// The pause a call into Bandcamp outside HTTP (the `yt-dlp` runs) must respect: waits for its
/// turn like a request does, or fails with [`Paused`].
pub(crate) async fn admit_site_call() -> Result<()> {
  admit().await
}

/// Send `request` through the throttle and read its answer: the status and the body text.
///
/// A Bandcamp request waits for its turn first. An HTTP 429 or 503, a timeout, or a challenge
/// page in place of the answer starts the pause and fails with [`Paused`]; any other status is
/// returned for the caller to judge. A request to any other host is sent as it is.
pub(crate) async fn send(
  request: reqwest::RequestBuilder,
) -> Result<(reqwest::StatusCode, String)> {
  let (client, request) = request.build_split();
  let request = request?;
  let throttled = is_bandcamp(request.url());
  if throttled {
    admit().await?;
  }
  let response = match client.execute(request).await {
    Ok(response) => response,
    Err(error) if throttled && error.is_timeout() => return Err(trip("a request timed out")),
    Err(error) => return Err(error.into()),
  };
  let status = response.status();
  if throttled
    && (status == reqwest::StatusCode::TOO_MANY_REQUESTS
      || status == reqwest::StatusCode::SERVICE_UNAVAILABLE)
  {
    return Err(trip(&format!("HTTP {}", status.as_u16())));
  }
  let body = match response.text().await {
    Ok(body) => body,
    Err(error) if throttled && error.is_timeout() => return Err(trip("a request timed out")),
    Err(error) => return Err(error.into()),
  };
  if throttled && is_challenge(&body) {
    return Err(trip("a challenge page"));
  }
  Ok((status, body))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn wall() -> DateTime<Local> {
    DateTime::parse_from_rfc3339("2026-12-18T12:35:00+01:00")
      .unwrap()
      .with_timezone(&Local)
  }

  #[test]
  fn requests_asked_for_together_leave_a_second_apart() {
    let mut throttle = Throttle::new();
    let now = Instant::now();
    let first = throttle.reserve(now).unwrap();
    let second = throttle.reserve(now).unwrap();
    let third = throttle.reserve(now).unwrap();
    assert_eq!(first, now);
    assert_eq!(second - first, SPACING);
    assert_eq!(third - second, SPACING);
    // A request after a quiet spell leaves at once.
    let later = now + Duration::from_secs(60);
    assert_eq!(throttle.reserve(later).unwrap(), later);
  }

  #[test]
  fn a_pause_refuses_every_call_until_it_ends_and_says_until_when() {
    let mut throttle = Throttle::new();
    let now = Instant::now();
    let paused = throttle.trip(now, wall());
    assert_eq!(paused.until, wall() + chrono::Duration::minutes(30));
    assert_eq!(
      throttle.reserve(now + Duration::from_secs(60)),
      Err(paused.clone())
    );
    assert!(paused
      .to_string()
      .starts_with("Bandcamp is slowing this connection down: paused until "));
    assert!(throttle.reserve(now + PAUSE).is_ok());
  }

  #[test]
  fn more_failures_during_a_pause_do_not_stretch_it() {
    let mut throttle = Throttle::new();
    let now = Instant::now();
    let first = throttle.trip(now, wall());
    let again = throttle.trip(
      now + Duration::from_secs(600),
      wall() + chrono::Duration::minutes(10),
    );
    assert_eq!(first, again);
  }

  #[test]
  fn only_bandcamp_hosts_are_throttled() {
    let url = |text: &str| reqwest::Url::parse(text).unwrap();
    assert!(is_bandcamp(&url("https://bandcamp.com/search?q=x")));
    assert!(is_bandcamp(&url("https://artist.bandcamp.com/track/song")));
    assert!(!is_bandcamp(&url("https://notbandcamp.com/")));
    assert!(!is_bandcamp(&url("http://127.0.0.1:4000/track/x")));
  }

  #[test]
  fn the_challenge_page_is_recognised_and_a_track_page_is_not() {
    assert!(is_challenge(
      "<html><head><title>Client Challenge</title></head></html>"
    ));
    assert!(is_challenge(
      r#"<link href="/_fs-ch-1T1wmsGaOgGaSxcX/assets/styles.css">"#
    ));
    assert!(!is_challenge(
      r#"<html><head><title>Song | Artist</title></head><body data-tralbum="{}"></body></html>"#
    ));
  }
}
