//! Sign-in credentials for the YouTube, SoundCloud and Bandcamp calls.
//!
//! Each service's credential comes from the environment first, which keeps a wrapper
//! such as `webtoken run` working, and otherwise from a credential helper the user names
//! in `behavior.credential_command`. The helper's words are split on whitespace, not run
//! through a shell: the first word is the program, the rest are leading arguments, and
//! the service name (`youtube`, `soundcloud`, `bandcamp`) is appended last. The default
//! is `webtoken get`, which reads the login keyring. An empty setting turns the helper
//! off, so only the environment is read. The helper's stdout is captured and its stderr
//! discarded, so a credential never reaches a log. A non-zero exit or empty output means
//! signed out for that service.
//!
//! A cookie file from the helper is written to `<runtime dir>/musicatui/<service>.cookies`:
//! the directory is 0700, the file 0600, and each write replaces the file in one rename.
//! The file is removed when the UI exits. A SoundCloud token stays in memory. A cookie
//! file named by the environment is the wrapper's own file, so it is never removed here.
//!
//! When neither the environment nor the helper supplies a credential, and
//! `behavior.cookies_from_browser` names a browser, the sign-in comes from that browser's
//! cookies. yt-dlp reads the browser once per load (a refresh reads it again) and writes its
//! cookie jar to a temporary file in the cookie directory. The YouTube and Bandcamp lines
//! become those services' cookie files, the SoundCloud `oauth_token` cookie becomes its token,
//! and the jar is removed as soon as it is read. An empty setting leaves the browser alone.
//! The order per service is the environment, then the helper, then the browser, then signed
//! out.
//!
//! When a request is refused with HTTP 401 or 403, or yt-dlp reports a sign-in failure,
//! [`CredentialSource::with_refresh`] reads the helper again and retries once. If the
//! retry is refused too, the service is marked signed out: its calls run in public mode
//! for the rest of the session, and the other services are not affected.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, Result};

use crate::infra::youtube::site::{
  SiteCredentials, BANDCAMP_COOKIES_ENV, REDACTED, SOUNDCLOUD_TOKEN_ENV, YOUTUBE_COOKIES_ENV,
};

/// The credential helper used when the user has not set `behavior.credential_command`.
pub const DEFAULT_CREDENTIAL_COMMAND: &str = "webtoken get";

/// The helper command the user configured, read by [`shared`] when it first runs. Set by
/// [`configure`] at boot; unset means the default.
static CONFIGURED_COMMAND: OnceLock<String> = OnceLock::new();

/// The browser and the yt-dlp program that [`shared`] reads sign-ins through. Set by
/// [`configure_browser`] at boot; unset means the browser source is off.
static CONFIGURED_BROWSER: OnceLock<(String, PathBuf)> = OnceLock::new();

/// The yt-dlp program used when `behavior.ytdlp_path` is not set.
pub const DEFAULT_YTDLP: &str = "yt-dlp";

/// A public video that yt-dlp is pointed at while it reads the browser's cookies. yt-dlp
/// loads the browser cookies only when it has a URL to work on, and it writes the cookie jar
/// when the run ends. Nothing is downloaded.
const BROWSER_EXPORT_URL: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";

/// The start of a Netscape cookie line for an HttpOnly cookie; the rest is the domain.
const HTTP_ONLY_PREFIX: &str = "#HttpOnly_";

/// Splits a helper command on whitespace into its program and leading arguments. Blank
/// text gives `None`, which turns the helper off.
pub fn parse_command(line: &str) -> Option<(PathBuf, Vec<String>)> {
  let mut words = line.split_whitespace().map(str::to_string);
  let program = words.next()?;
  Some((PathBuf::from(program), words.collect()))
}

/// Sets the helper command that [`shared`] will use. Call once at boot, after the user
/// config is loaded and before any credential is read. A call after [`shared`] has run
/// changes nothing until the next launch.
pub fn configure(command: &str) {
  let _ = CONFIGURED_COMMAND.set(command.to_string());
}

/// Sets the browser that [`shared`] reads sign-ins from, as yt-dlp's `--cookies-from-browser`
/// takes it, and the yt-dlp program to run. A blank browser leaves the source off. Call once at
/// boot, with [`configure`].
pub fn configure_browser(browser: &str, ytdlp: &str) {
  let _ = CONFIGURED_BROWSER.set((browser.trim().to_string(), PathBuf::from(ytdlp)));
}

/// Yt-dlp and HTTP messages that mean the request was refused for want of a valid sign-in.
const SIGN_IN_FAILURES: [&str; 4] = [
  "http error 401",
  "http error 403",
  "sign in to confirm",
  "login required",
];

/// One of the services that take a sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
  YouTube,
  SoundCloud,
  Bandcamp,
}

impl Service {
  /// Every service, in the order the header shows them.
  pub const ALL: [Service; 3] = [Service::YouTube, Service::SoundCloud, Service::Bandcamp];

  /// The name the credential helper knows the service by.
  pub fn name(self) -> &'static str {
    match self {
      Service::YouTube => "youtube",
      Service::SoundCloud => "soundcloud",
      Service::Bandcamp => "bandcamp",
    }
  }

  /// Whether the service's credential is an OAuth token rather than a cookie file.
  fn is_token(self) -> bool {
    self == Service::SoundCloud
  }

  fn env_var(self) -> &'static str {
    match self {
      Service::YouTube => YOUTUBE_COOKIES_ENV,
      Service::SoundCloud => SOUNDCLOUD_TOKEN_ENV,
      Service::Bandcamp => BANDCAMP_COOKIES_ENV,
    }
  }

  fn index(self) -> usize {
    match self {
      Service::YouTube => 0,
      Service::SoundCloud => 1,
      Service::Bandcamp => 2,
    }
  }
}

/// A credential value. Debug output shows `<redacted>`, so the value cannot reach a log
/// or a panic message through `{:?}`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
  pub fn new(value: impl Into<String>) -> Self {
    Secret(value.into())
  }

  /// The value itself, for building a request. Never log the result.
  pub fn expose(&self) -> &str {
    &self.0
  }
}

impl fmt::Debug for Secret {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(REDACTED)
  }
}

/// A credential as a call uses it: a cookie file's path, or a token value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Credential {
  CookieFile(PathBuf),
  Token(Secret),
}

/// Every credential a call may use, read at one moment. Debug output shows only what
/// each one is, never its value.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Snapshot {
  pub youtube_cookies: Option<PathBuf>,
  pub soundcloud_token: Option<Secret>,
  pub bandcamp_cookies: Option<PathBuf>,
}

impl Snapshot {
  /// The yt-dlp side of the snapshot. Bandcamp's cookies are not part of it: playback
  /// never sends them.
  pub fn site_credentials(&self) -> SiteCredentials {
    SiteCredentials::from_values(
      self
        .youtube_cookies
        .as_ref()
        .map(|path| path.to_string_lossy().into_owned()),
      self
        .soundcloud_token
        .as_ref()
        .map(|token| token.expose().to_string()),
    )
  }
}

/// The credentials the environment names. Empty values count as unset.
#[derive(Clone, Default, Debug)]
pub struct EnvCredentials([Option<Credential>; 3]);

impl EnvCredentials {
  /// Reads the three variables of the `webtoken run` wrapper.
  pub fn from_process_env() -> Self {
    let mut env = EnvCredentials::default();
    for service in Service::ALL {
      if let Ok(value) = std::env::var(service.env_var()) {
        env = env.with(service, &value);
      }
    }
    env
  }

  /// Sets `service` from a raw value, the way the environment would. Empty text is ignored.
  pub fn with(mut self, service: Service, value: &str) -> Self {
    let value = value.trim();
    if !value.is_empty() {
      self.0[service.index()] = Some(if service.is_token() {
        Credential::Token(Secret::new(value))
      } else {
        Credential::CookieFile(PathBuf::from(value))
      });
    }
    self
  }

  fn get(&self, service: Service) -> Option<Credential> {
    self.0[service.index()].clone()
  }
}

/// Where a credential came from and whether this process owns its file.
#[derive(Debug)]
struct Fetched {
  credential: Credential,
  /// The file this process wrote, which is removed on exit.
  owned: bool,
}

#[derive(Debug, Default)]
struct Slot {
  loaded: bool,
  credential: Option<Credential>,
  /// The cookie file this process wrote for the service.
  owned_file: Option<PathBuf>,
}

/// What one yt-dlp run found in the browser: the YouTube and Bandcamp cookie files' text and
/// the SoundCloud token. A site with no credential in the browser is `None`.
#[derive(Clone, Default)]
struct BrowserExport {
  youtube: Option<String>,
  bandcamp: Option<String>,
  soundcloud_token: Option<String>,
}

/// The sign-in state of the process: one credential per service, shared by every call.
pub struct CredentialSource {
  /// The helper's program and its leading arguments; `None` turns the helper off.
  command: Option<(PathBuf, Vec<String>)>,
  /// The browser yt-dlp reads, as `--cookies-from-browser` takes it; `None` turns the
  /// browser source off.
  browser: Option<String>,
  /// The yt-dlp program that reads the browser.
  ytdlp: PathBuf,
  cookie_dir: PathBuf,
  env: EnvCredentials,
  slots: Mutex<[Slot; 3]>,
  /// The browser export of this load, read on first need and kept for the other services.
  /// `None` until it is read; a refresh clears it.
  export: Mutex<Option<BrowserExport>>,
}

/// The process-wide source the YouTube, SoundCloud and Bandcamp calls share.
pub fn shared() -> Arc<CredentialSource> {
  static SHARED: OnceLock<Arc<CredentialSource>> = OnceLock::new();
  SHARED
    .get_or_init(|| {
      // A test never reads the login keyring: its `webtoken` does not exist, and the
      // environment is not read.
      if cfg!(test) {
        Arc::new(CredentialSource::new(
          Some((PathBuf::from("musicatui-test-no-webtoken"), Vec::new())),
          default_cookie_dir(),
          EnvCredentials::default(),
        ))
      } else {
        let line = CONFIGURED_COMMAND
          .get()
          .map_or(DEFAULT_CREDENTIAL_COMMAND, String::as_str);
        let source = CredentialSource::new(
          parse_command(line),
          default_cookie_dir(),
          EnvCredentials::from_process_env(),
        );
        Arc::new(match CONFIGURED_BROWSER.get() {
          Some((browser, ytdlp)) => source.with_browser(browser, ytdlp.clone()),
          None => source,
        })
      }
    })
    .clone()
}

/// Removes the cookie files this process wrote. Called once, as the UI exits.
pub fn remove_cookie_files() {
  shared().remove_owned_files();
}

/// `$XDG_RUNTIME_DIR/musicatui`, or the system temporary directory's `musicatui` where the
/// runtime directory is not set (macOS, Windows).
pub fn default_cookie_dir() -> PathBuf {
  let runtime = std::env::var_os("XDG_RUNTIME_DIR")
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
    .unwrap_or_else(std::env::temp_dir);
  runtime.join("musicatui")
}

impl CredentialSource {
  pub fn new(
    command: Option<(PathBuf, Vec<String>)>,
    cookie_dir: PathBuf,
    env: EnvCredentials,
  ) -> Self {
    CredentialSource {
      command,
      browser: None,
      ytdlp: PathBuf::from(DEFAULT_YTDLP),
      cookie_dir,
      env,
      slots: Mutex::new(Default::default()),
      export: Mutex::new(None),
    }
  }

  /// Sets the browser that the source reads sign-ins from, and the yt-dlp program that reads
  /// it. A blank browser leaves the source off.
  pub fn with_browser(mut self, browser: &str, ytdlp: PathBuf) -> Self {
    let browser = browser.trim();
    self.browser = (!browser.is_empty()).then(|| browser.to_string());
    self.ytdlp = ytdlp;
    self
  }

  /// A source whose credentials are already known and whose `webtoken` does not exist, so a
  /// refresh finds nothing. For tests that need a given snapshot.
  #[cfg(test)]
  pub fn fixed(snapshot: Snapshot) -> Self {
    let source = CredentialSource::new(
      Some((PathBuf::from("musicatui-test-no-webtoken"), Vec::new())),
      std::env::temp_dir().join("musicatui-test-unused"),
      EnvCredentials::default(),
    );
    {
      let mut slots = source.lock();
      let entries = [
        snapshot.youtube_cookies.map(Credential::CookieFile),
        snapshot.soundcloud_token.map(Credential::Token),
        snapshot.bandcamp_cookies.map(Credential::CookieFile),
      ];
      for (slot, credential) in slots.iter_mut().zip(entries) {
        slot.loaded = true;
        slot.credential = credential;
      }
    }
    source
  }

  /// Reads every service's credential now, so the header shows the sign-in state before the
  /// first request. Blocks while `webtoken` runs; call it off the UI thread.
  pub fn load_all(&self) {
    for service in Service::ALL {
      self.ensure_loaded(service);
    }
  }

  /// The credentials every call may use. A service not yet read is read first, from the
  /// environment or `webtoken`.
  pub fn snapshot(&self) -> Snapshot {
    for service in Service::ALL {
      self.ensure_loaded(service);
    }
    let slots = self.lock();
    let credential = |service: Service| slots[service.index()].credential.clone();
    Snapshot {
      youtube_cookies: cookie_path(credential(Service::YouTube)),
      soundcloud_token: match credential(Service::SoundCloud) {
        Some(Credential::Token(token)) => Some(token),
        _ => None,
      },
      bandcamp_cookies: cookie_path(credential(Service::Bandcamp)),
    }
  }

  /// Whether `service` has a credential, as far as this process knows. Never reads
  /// anything: a service not yet loaded reads as signed out.
  pub fn signed_in(&self, service: Service) -> bool {
    self.lock()[service.index()].credential.is_some()
  }

  /// Reads `service`'s credential again, from the helper or else from the browser, and
  /// replaces the old one: the cookie file is rewritten, the token value is swapped. Returns
  /// whether either gave a credential. The environment is not consulted here.
  pub fn refresh(&self, service: Service) -> bool {
    let fetched = self
      .read_helper(service)
      .or_else(|| self.reread_browser(service));
    let signed_in = fetched.is_some();
    self.store(service, fetched);
    signed_in
  }

  /// Runs `call` with the current snapshot. When the call fails for want of a valid sign-in,
  /// refreshes the credential once and calls again. A second failure of that kind marks the
  /// service signed out, and the error is returned. Other errors pass through unchanged.
  pub async fn with_refresh<T, F, Fut>(&self, service: Service, mut call: F) -> Result<T>
  where
    F: FnMut(Snapshot) -> Fut,
    Fut: Future<Output = Result<T>>,
  {
    let had_credential = self.signed_in(service);
    let first = call(self.snapshot()).await;
    let error = match first {
      Ok(value) => return Ok(value),
      Err(error) => error,
    };
    if !had_credential || !is_auth_failure(&error) {
      return Err(error);
    }
    log::info!(
      "{}: sign-in refused, reading the sign-in again",
      service.name()
    );
    if !self.refresh(service) {
      return Err(error);
    }
    match call(self.snapshot()).await {
      Ok(value) => Ok(value),
      Err(retry) => {
        if is_auth_failure(&retry) {
          log::info!("{}: signed out after a refused retry", service.name());
          self.store(service, None);
        }
        Err(retry)
      }
    }
  }

  /// Removes the cookie files this process wrote, and forgets them.
  pub fn remove_owned_files(&self) {
    let mut slots = self.lock();
    for slot in slots.iter_mut() {
      if let Some(path) = slot.owned_file.take() {
        let _ = fs::remove_file(path);
      }
    }
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, [Slot; 3]> {
    self.slots.lock().unwrap_or_else(|e| e.into_inner())
  }

  /// Reads `service` unless it was read already. The subprocess runs without the lock held.
  fn ensure_loaded(&self, service: Service) {
    if self.lock()[service.index()].loaded {
      return;
    }
    let fetched = self
      .env
      .get(service)
      .map(|credential| Fetched {
        credential,
        owned: false,
      })
      .or_else(|| self.read_helper(service))
      .or_else(|| self.read_browser(service));
    // Another thread may have loaded the service meanwhile; its answer stands.
    if !self.lock()[service.index()].loaded {
      self.store(service, fetched);
    }
  }

  /// Runs the credential helper for `service` and turns its output into a credential. The
  /// service name is the helper's last argument. A cookie file's contents are written to
  /// the cookie directory. No helper configured means no credential.
  fn read_helper(&self, service: Service) -> Option<Fetched> {
    let (program, leading) = self.command.as_ref()?;
    let output = run_retrying_busy(|| {
      Command::new(program)
        .args(leading)
        .arg(service.name())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    })
    .ok()?;
    if !output.status.success() {
      return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    if text.trim().is_empty() {
      return None;
    }
    if service.is_token() {
      return Some(Fetched {
        credential: Credential::Token(Secret::new(text.trim())),
        owned: false,
      });
    }
    match write_cookie_file(&self.cookie_dir, service, &text) {
      Ok(path) => Some(Fetched {
        credential: Credential::CookieFile(path),
        owned: true,
      }),
      Err(error) => {
        log::warn!(
          "{}: cannot write the cookie file: {error:#}",
          service.name()
        );
        None
      }
    }
  }

  /// Reads `service` from the browser's export. The export is read through yt-dlp the first
  /// time it is needed. YouTube and Bandcamp give a cookie file, SoundCloud the token. No
  /// browser configured, or no credential for the service, means no credential.
  fn read_browser(&self, service: Service) -> Option<Fetched> {
    self.browser.as_ref()?;
    let export = self.browser_export();
    let text = match service {
      Service::SoundCloud => {
        return export.soundcloud_token.map(|token| Fetched {
          credential: Credential::Token(Secret::new(token)),
          owned: false,
        });
      }
      Service::YouTube => export.youtube?,
      Service::Bandcamp => export.bandcamp?,
    };
    match write_cookie_file(&self.cookie_dir, service, &text) {
      Ok(path) => Some(Fetched {
        credential: Credential::CookieFile(path),
        owned: true,
      }),
      Err(error) => {
        log::warn!(
          "{}: cannot write the cookie file: {error:#}",
          service.name()
        );
        None
      }
    }
  }

  /// Reads the browser again, for a refresh: the export this load kept is dropped first.
  fn reread_browser(&self, service: Service) -> Option<Fetched> {
    *self.export.lock().unwrap_or_else(|e| e.into_inner()) = None;
    self.read_browser(service)
  }

  /// The browser export of this load. The lock is held across the yt-dlp run, so two
  /// services loading at once run it once.
  fn browser_export(&self) -> BrowserExport {
    let mut cached = self.export.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(export) = cached.as_ref() {
      return export.clone();
    }
    let export = self.run_browser_export();
    *cached = Some(export.clone());
    export
  }

  /// Runs yt-dlp once with the browser's cookies, which it writes to a temporary jar in the
  /// cookie directory, then splits the jar and removes it. The run's output is discarded. Only
  /// counts are logged, never a cookie or a token.
  ///
  /// The invocation is `yt-dlp --ignore-config --cookies-from-browser <browser> --cookies <jar>
  /// --skip-download --no-warnings --quiet <URL>`. Without a URL yt-dlp exits before it builds
  /// the cookie jar, so the browser's cookies are never loaded; with a public video it loads
  /// them, and the jar is written at exit, nothing is downloaded.
  fn run_browser_export(&self) -> BrowserExport {
    let Some(browser) = self.browser.as_deref() else {
      return BrowserExport::default();
    };
    if ensure_private_dir(&self.cookie_dir).is_err() {
      return BrowserExport::default();
    }
    let jar = self
      .cookie_dir
      .join(format!(".browser-export.{}.txt", std::process::id()));
    let _ = fs::remove_file(&jar);
    // A failed run may still have written a jar, so the jar is read whatever the status.
    let _ = run_retrying_busy(|| {
      Command::new(&self.ytdlp)
        .args([
          "--ignore-config",
          "--cookies-from-browser",
          browser,
          "--cookies",
        ])
        .arg(&jar)
        .args([
          "--skip-download",
          "--no-warnings",
          "--quiet",
          BROWSER_EXPORT_URL,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
    });
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      let _ = fs::set_permissions(&jar, fs::Permissions::from_mode(0o600));
    }
    let export = fs::read_to_string(&jar)
      .map(|text| split_browser_export(&text))
      .unwrap_or_default();
    let _ = fs::remove_file(&jar);
    log::info!(
      "browser sign-in read: {} YouTube cookies, {} Bandcamp cookies, SoundCloud token {}",
      cookie_lines(&export.youtube),
      cookie_lines(&export.bandcamp),
      if export.soundcloud_token.is_some() {
        "found"
      } else {
        "not found"
      }
    );
    export
  }

  /// Puts `fetched` in the slot for `service`, replacing the old credential. A cookie
  /// file this process wrote and no longer needs is removed. `None` marks the service
  /// signed out.
  fn store(&self, service: Service, fetched: Option<Fetched>) {
    let mut slots = self.lock();
    let slot = &mut slots[service.index()];
    slot.loaded = true;
    let new_owned = match &fetched {
      Some(Fetched {
        credential: Credential::CookieFile(path),
        owned: true,
      }) => Some(path.clone()),
      _ => None,
    };
    if let Some(old) = slot.owned_file.take() {
      if Some(&old) != new_owned.as_ref() {
        let _ = fs::remove_file(old);
      }
    }
    slot.owned_file = new_owned;
    slot.credential = fetched.map(|fetched| fetched.credential);
  }
}

/// Splits a browser export, a Netscape cookie jar as yt-dlp writes it, into the three
/// credentials. YouTube takes the lines of youtube.com and google.com, Bandcamp the lines of
/// bandcamp.com, and SoundCloud the value of its `oauth_token` cookie. Comment and blank lines
/// are skipped; an HttpOnly line keeps its prefix in the cookie file, which yt-dlp reads.
fn split_browser_export(text: &str) -> BrowserExport {
  let mut youtube = Vec::new();
  let mut bandcamp = Vec::new();
  let mut soundcloud_token = None;
  for line in text.lines() {
    let entry = line.strip_prefix(HTTP_ONLY_PREFIX).unwrap_or(line);
    if line.trim().is_empty() || (entry == line && line.starts_with('#')) {
      continue;
    }
    let fields: Vec<&str> = entry.split('\t').collect();
    if fields.len() < 7 {
      continue;
    }
    let domain = fields[0];
    if domain_is(domain, "youtube.com") || domain_is(domain, "google.com") {
      youtube.push(line);
    } else if domain_is(domain, "bandcamp.com") {
      bandcamp.push(line);
    } else if domain_is(domain, "soundcloud.com")
      && fields[5] == "oauth_token"
      && soundcloud_token.is_none()
      && !fields[6].trim().is_empty()
    {
      soundcloud_token = Some(fields[6].trim().to_string());
    }
  }
  BrowserExport {
    youtube: cookie_file_text(&youtube),
    bandcamp: cookie_file_text(&bandcamp),
    soundcloud_token,
  }
}

/// Whether a cookie's domain is `site` or a subdomain of it. The leading dot that Netscape
/// files put on domain cookies is ignored, and a look-alike such as `notyoutube.com` is not
/// a match.
fn domain_is(domain: &str, site: &str) -> bool {
  let domain = domain.trim_start_matches('.');
  domain == site
    || domain
      .strip_suffix(site)
      .is_some_and(|rest| rest.ends_with('.'))
}

/// A Netscape cookie file holding `lines`, with its header. `None` when there are no lines.
fn cookie_file_text(lines: &[&str]) -> Option<String> {
  if lines.is_empty() {
    return None;
  }
  Some(format!(
    "# Netscape HTTP Cookie File\n{}\n",
    lines.join("\n")
  ))
}

/// How many cookie lines a cookie file text holds, not counting its header.
fn cookie_lines(text: &Option<String>) -> usize {
  text.as_ref().map_or(0, |text| text.lines().count() - 1)
}

/// Runs `spawn`, trying again a few times when the program is "text file busy" (ETXTBSY): a
/// program written a moment ago can still be open for writing in a child another thread forked
/// before its exec, which is the case for the stand-in `webtoken` the tests write.
fn run_retrying_busy(
  mut spawn: impl FnMut() -> std::io::Result<std::process::Output>,
) -> std::io::Result<std::process::Output> {
  const ETXTBSY: i32 = 26;
  let mut tries = 0;
  loop {
    match spawn() {
      Err(error) if error.raw_os_error() == Some(ETXTBSY) && tries < 5 => {
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(20));
      }
      result => return result,
    }
  }
}

fn cookie_path(credential: Option<Credential>) -> Option<PathBuf> {
  match credential {
    Some(Credential::CookieFile(path)) => Some(path),
    _ => None,
  }
}

/// Logs at info, once per call, that `call` runs signed out because `service` has no sign-in.
/// Names the call and the service only, never a credential value.
pub fn log_signed_out_once(service: Service, call: &'static str) {
  static LOGGED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
  let mut logged = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
  if !logged.contains(&call) {
    logged.push(call);
    log::info!("{call} runs signed out: no {} sign-in", service.name());
  }
}

/// Whether a failed call was refused for want of a valid sign-in.
pub fn is_auth_failure(error: &anyhow::Error) -> bool {
  if let Some(refused) = error.downcast_ref::<Refused>() {
    return refused.status == 401 || refused.status == 403;
  }
  let text = format!("{error:#}").to_lowercase();
  SIGN_IN_FAILURES.iter().any(|marker| text.contains(marker))
}

/// An HTTP answer that was not a success, kept whole so the status can be checked.
#[derive(Debug)]
pub struct Refused {
  pub status: u16,
  message: String,
}

impl fmt::Display for Refused {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for Refused {}

/// The error for a failed HTTP answer: `message` says what was asked, the status is kept.
pub fn refused(status: reqwest::StatusCode, message: String) -> anyhow::Error {
  anyhow::Error::new(Refused {
    status: status.as_u16(),
    message,
  })
}

/// The cookie file name of `service` inside `dir`.
fn cookie_file_path(dir: &Path, service: Service) -> PathBuf {
  dir.join(format!("{}.cookies", service.name()))
}

/// Writes `text` as the cookie file of `service`: a private directory, a private file, and a
/// rename over the old file so a reader never sees half of it.
fn write_cookie_file(dir: &Path, service: Service, text: &str) -> Result<PathBuf> {
  ensure_private_dir(dir)?;
  let path = cookie_file_path(dir, service);
  let temp = dir.join(format!(
    ".{}.cookies.{}.tmp",
    service.name(),
    std::process::id()
  ));
  let _ = fs::remove_file(&temp);
  let written = (|| -> Result<()> {
    let mut file = private_file_options().open(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(())
  })();
  if let Err(error) = written {
    let _ = fs::remove_file(&temp);
    return Err(anyhow!("writing {}: {error}", temp.display()));
  }
  fs::rename(&temp, &path).map_err(|error| anyhow!("replacing {}: {error}", path.display()))?;
  Ok(path)
}

fn private_file_options() -> OpenOptions {
  let mut options = OpenOptions::new();
  options.write(true).create_new(true);
  #[cfg(unix)]
  {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
  }
  options
}

/// Creates `dir` with mode 0700, and tightens it when it already exists.
fn ensure_private_dir(dir: &Path) -> Result<()> {
  #[cfg(unix)]
  {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    fs::DirBuilder::new()
      .recursive(true)
      .mode(0o700)
      .create(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
  }
  #[cfg(not(unix))]
  {
    fs::create_dir_all(dir)?;
  }
  Ok(())
}

#[cfg(all(test, unix))]
mod tests {
  use super::*;
  use std::cell::RefCell;
  use std::os::unix::fs::PermissionsExt;

  /// Stand-in scripts are written and run one test at a time: a script written while
  /// another test forks can fail with "text file busy".
  static SERIAL: Mutex<()> = Mutex::new(());

  /// A `webtoken` stand-in. `get <service>` prints `tok-N` for SoundCloud and `cookie-N`
  /// for YouTube, where N counts that service's calls, so a refresh is visible in the value.
  /// Bandcamp has no credential here.
  fn stand_in(dir: &Path) -> PathBuf {
    let script = format!(
      "#!/bin/sh\n\
       c='{dir}/count-'\"$2\"\n\
       n=$(cat \"$c\" 2>/dev/null || echo 0)\n\
       n=$((n + 1))\n\
       echo $n > \"$c\"\n\
       case \"$2\" in\n\
         soundcloud) echo \"tok-$n\" ;;\n\
         youtube) printf 'cookie-%s\\n' \"$n\" ;;\n\
         *) exit 1 ;;\n\
       esac\n",
      dir = dir.display()
    );
    let path = dir.join("webtoken");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
  }

  fn source(dir: &Path, env: EnvCredentials) -> CredentialSource {
    CredentialSource::new(
      Some((stand_in(dir), vec!["get".to_string()])),
      dir.join("cookies"),
      env,
    )
  }

  /// Writes a `#!/bin/sh` helper with `body` to `dir`, executable.
  fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
  }

  #[test]
  fn splitting_the_default_command_gives_the_program_and_its_leading_word() {
    assert_eq!(
      parse_command(DEFAULT_CREDENTIAL_COMMAND),
      Some((PathBuf::from("webtoken"), vec!["get".to_string()]))
    );
  }

  #[test]
  fn splitting_on_whitespace_keeps_every_leading_word_in_order() {
    assert_eq!(
      parse_command("  pass   --store  keyring  "),
      Some((
        PathBuf::from("pass"),
        vec!["--store".to_string(), "keyring".to_string()]
      ))
    );
  }

  #[test]
  fn a_blank_command_turns_the_helper_off() {
    assert_eq!(parse_command(""), None);
    assert_eq!(parse_command("  "), None);
  }

  #[test]
  fn a_helper_script_is_called_with_its_leading_words_then_the_service() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let helper = script(
      dir.path(),
      "helper",
      r#"[ "$1" = "fetch" ] && [ "$2" = "soundcloud" ] && echo script-token"#,
    );
    let source = CredentialSource::new(
      Some((helper, vec!["fetch".to_string()])),
      dir.path().join("cookies"),
      EnvCredentials::default(),
    );
    let token = source.snapshot().soundcloud_token.unwrap();
    assert_eq!(token.expose(), "script-token");
  }

  #[test]
  fn a_helper_that_exits_non_zero_means_signed_out() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let helper = script(dir.path(), "failing", "echo leaked-token\nexit 3");
    let source = CredentialSource::new(
      Some((helper, Vec::new())),
      dir.path().join("cookies"),
      EnvCredentials::default(),
    );
    assert!(source.snapshot().soundcloud_token.is_none());
    assert!(!source.signed_in(Service::SoundCloud));
  }

  #[test]
  fn with_no_helper_only_the_environment_gives_a_credential() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = CredentialSource::new(
      None,
      dir.path().join("cookies"),
      EnvCredentials::default().with(Service::SoundCloud, "env-tok"),
    );
    let snapshot = source.snapshot();
    assert_eq!(snapshot.soundcloud_token.unwrap().expose(), "env-tok");
    assert!(snapshot.youtube_cookies.is_none());
  }

  #[test]
  fn the_keyring_gives_the_cookie_file_and_the_token() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), EnvCredentials::default());
    let snapshot = source.snapshot();
    assert_eq!(snapshot.soundcloud_token.unwrap().expose(), "tok-1");
    let cookies = snapshot.youtube_cookies.unwrap();
    assert_eq!(fs::read_to_string(&cookies).unwrap(), "cookie-1\n");
    assert_eq!(cookies, dir.path().join("cookies").join("youtube.cookies"));
    assert!(snapshot.bandcamp_cookies.is_none());
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir.path().join("cookies")), 0o700);
    assert_eq!(mode(&cookies), 0o600);
  }

  #[test]
  fn the_environment_wins_and_the_keyring_is_not_asked_for_that_service() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let env = EnvCredentials::default().with(Service::SoundCloud, " env-tok ");
    let snapshot = source(dir.path(), env).snapshot();
    assert_eq!(snapshot.soundcloud_token.unwrap().expose(), "env-tok");
    assert!(!dir.path().join("count-soundcloud").exists());
    assert!(dir.path().join("count-youtube").exists());
  }

  #[tokio::test]
  async fn a_refused_request_refreshes_the_token_and_retries_once() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), EnvCredentials::default());
    source.load_all();
    let seen = RefCell::new(Vec::new());
    let value = source
      .with_refresh(Service::SoundCloud, |snapshot| {
        let token = snapshot.soundcloud_token.map(|t| t.expose().to_string());
        seen.borrow_mut().push(token.clone());
        async move {
          match token.as_deref() {
            Some("tok-1") => Err(refused(reqwest::StatusCode::UNAUTHORIZED, "refused".into())),
            Some(token) => Ok(token.to_string()),
            None => Err(anyhow!("no sign-in")),
          }
        }
      })
      .await
      .unwrap();
    assert_eq!(value, "tok-2");
    assert_eq!(
      *seen.borrow(),
      vec![Some("tok-1".to_string()), Some("tok-2".to_string())]
    );
    assert!(source.signed_in(Service::SoundCloud));
  }

  #[tokio::test]
  async fn a_refused_cookie_request_rewrites_the_cookie_file() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), EnvCredentials::default());
    let first = source.snapshot().youtube_cookies.unwrap();
    assert_eq!(fs::read_to_string(&first).unwrap(), "cookie-1\n");
    let calls = RefCell::new(0);
    let read = source
      .with_refresh(Service::YouTube, |snapshot| {
        *calls.borrow_mut() += 1;
        let path = snapshot.youtube_cookies.clone();
        let attempt = *calls.borrow();
        async move {
          if attempt == 1 {
            return Err(refused(reqwest::StatusCode::FORBIDDEN, "refused".into()));
          }
          Ok(fs::read_to_string(path.unwrap()).unwrap())
        }
      })
      .await
      .unwrap();
    assert_eq!(read, "cookie-2\n");
    assert_eq!(fs::read_to_string(&first).unwrap(), "cookie-2\n");
  }

  #[tokio::test]
  async fn a_second_refusal_signs_the_service_out_and_later_calls_run_in_public_mode() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), EnvCredentials::default());
    source.load_all();
    let calls = RefCell::new(0);
    let error = source
      .with_refresh(Service::SoundCloud, |_| {
        *calls.borrow_mut() += 1;
        async { Err::<(), _>(refused(reqwest::StatusCode::UNAUTHORIZED, "refused".into())) }
      })
      .await
      .unwrap_err();
    assert!(is_auth_failure(&error));
    assert_eq!(*calls.borrow(), 2);
    assert!(!source.signed_in(Service::SoundCloud));
    assert!(source.snapshot().soundcloud_token.is_none());
    // Signed out, the next call runs once and without a retry.
    let public = RefCell::new(0);
    let _ = source
      .with_refresh(Service::SoundCloud, |snapshot| {
        *public.borrow_mut() += 1;
        assert!(snapshot.soundcloud_token.is_none());
        async { Err::<(), _>(refused(reqwest::StatusCode::UNAUTHORIZED, "refused".into())) }
      })
      .await;
    assert_eq!(*public.borrow(), 1);
  }

  #[tokio::test]
  async fn an_error_that_is_not_a_refusal_passes_through_without_a_refresh() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), EnvCredentials::default());
    source.load_all();
    let calls = RefCell::new(0);
    let _ = source
      .with_refresh(Service::SoundCloud, |_| {
        *calls.borrow_mut() += 1;
        async { Err::<(), _>(anyhow!("yt-dlp timed out after 45s")) }
      })
      .await;
    assert_eq!(*calls.borrow(), 1);
    assert!(source.signed_in(Service::SoundCloud));
  }

  #[test]
  fn credential_values_are_redacted_in_debug_output() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), EnvCredentials::default());
    let snapshot = source.snapshot();
    let debug = format!("{snapshot:?}");
    assert!(!debug.contains("tok-1"), "{debug}");
    assert!(debug.contains(REDACTED), "{debug}");
    assert_eq!(format!("{:?}", Secret::new("tok-x")), REDACTED);
    let env = EnvCredentials::default().with(Service::SoundCloud, "tok-env");
    assert!(!format!("{env:?}").contains("tok-env"));
  }

  #[test]
  fn removing_the_owned_files_deletes_the_cookie_file_the_process_wrote() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), EnvCredentials::default());
    let path = source.snapshot().youtube_cookies.unwrap();
    assert!(path.exists());
    source.remove_owned_files();
    assert!(!path.exists());
  }

  #[test]
  fn an_environment_cookie_file_is_never_removed() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let wrapper_file = dir.path().join("wrapper.txt");
    fs::write(&wrapper_file, "wrapper-cookies").unwrap();
    let env = EnvCredentials::default().with(Service::YouTube, wrapper_file.to_str().unwrap());
    let source = source(dir.path(), env);
    assert_eq!(
      source.snapshot().youtube_cookies,
      Some(wrapper_file.clone())
    );
    source.remove_owned_files();
    assert!(wrapper_file.exists());
  }

  /// A browser export as yt-dlp writes it, with made-up values: YouTube and Google lines, an
  /// HttpOnly Google line, a comment, a blank line, a Bandcamp line, a SoundCloud token and a
  /// line for a site that is not one of the three.
  const BROWSER_JAR: &str = "# Netscape HTTP Cookie File\n\
    .youtube.com\tTRUE\t/\tTRUE\t0\tSID\tfake-value\n\
    #HttpOnly_.google.com\tTRUE\t/\tTRUE\t0\tLOGIN\tfake-value\n\
    # a comment line\n\
    \n\
    .bandcamp.com\tTRUE\t/\tTRUE\t0\tsession\tfake-value\n\
    .soundcloud.com\tTRUE\t/\tTRUE\t0\toauth_token\tfake-browser-tok\n\
    .example.org\tTRUE\t/\tTRUE\t0\tother\tfake-value\n";

  /// The yt-dlp stand-in: it appends its arguments to `args.txt` in `dir`, one run per line,
  /// and copies `jar.txt` from `dir` to the path after `--cookies`.
  fn ytdlp_stand_in(dir: &Path) -> PathBuf {
    let body = format!(
      "echo \"$@\" >> '{d}/args.txt'\n\
       out=''\n\
       while [ $# -gt 0 ]; do\n\
       if [ \"$1\" = '--cookies' ]; then out=\"$2\"; fi\n\
       shift\n\
       done\n\
       cp '{d}/jar.txt' \"$out\"",
      d = dir.display()
    );
    script(dir, "yt-dlp", &body)
  }

  fn browser_source(
    dir: &Path,
    command: Option<(PathBuf, Vec<String>)>,
    env: EnvCredentials,
    browser: &str,
  ) -> CredentialSource {
    CredentialSource::new(command, dir.join("cookies"), env)
      .with_browser(browser, ytdlp_stand_in(dir))
  }

  /// How many times the yt-dlp stand-in ran in `dir`.
  fn ytdlp_runs(dir: &Path) -> usize {
    fs::read_to_string(dir.join("args.txt")).map_or(0, |text| text.lines().count())
  }

  #[test]
  fn the_export_keeps_the_youtube_and_google_lines_under_a_netscape_header() {
    let export = split_browser_export(BROWSER_JAR);
    assert_eq!(
      export.youtube.as_deref(),
      Some(
        "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tfake-value\n\
         #HttpOnly_.google.com\tTRUE\t/\tTRUE\t0\tLOGIN\tfake-value\n"
      )
    );
  }

  #[test]
  fn the_export_keeps_the_bandcamp_lines_for_bandcamp_only() {
    let export = split_browser_export(BROWSER_JAR);
    assert_eq!(
      export.bandcamp.as_deref(),
      Some("# Netscape HTTP Cookie File\n.bandcamp.com\tTRUE\t/\tTRUE\t0\tsession\tfake-value\n")
    );
  }

  #[test]
  fn the_soundcloud_oauth_token_cookie_is_the_soundcloud_token() {
    let export = split_browser_export(BROWSER_JAR);
    assert_eq!(export.soundcloud_token.as_deref(), Some("fake-browser-tok"));
  }

  #[test]
  fn a_site_with_no_cookie_in_the_export_gives_none() {
    let export = split_browser_export(
      "# Netscape HTTP Cookie File\n.example.org\tTRUE\t/\tTRUE\t0\tother\tfake-value\n",
    );
    assert!(export.youtube.is_none());
    assert!(export.bandcamp.is_none());
    assert!(export.soundcloud_token.is_none());
  }

  #[test]
  fn a_look_alike_domain_or_another_cookie_name_is_not_a_credential() {
    let export = split_browser_export(
      "notyoutube.com\tTRUE\t/\tTRUE\t0\tSID\tfake-value\n\
       fakebandcamp.com\tTRUE\t/\tTRUE\t0\tsession\tfake-value\n\
       .soundcloud.com\tTRUE\t/\tTRUE\t0\tsession_id\tfake-value\n\
       .soundcloud.com\tTRUE\t/\tTRUE\t0\toauth_token\t\n",
    );
    assert!(export.youtube.is_none());
    assert!(export.bandcamp.is_none());
    assert!(export.soundcloud_token.is_none());
  }

  #[test]
  fn comment_and_blank_lines_are_skipped_and_an_httponly_line_is_read() {
    let export = split_browser_export(
      "# a comment\n\n#HttpOnly_.bandcamp.com\tTRUE\t/\tTRUE\t0\tsession\tfake-value\n",
    );
    assert_eq!(
      export.bandcamp.as_deref(),
      Some("# Netscape HTTP Cookie File\n#HttpOnly_.bandcamp.com\tTRUE\t/\tTRUE\t0\tsession\tfake-value\n")
    );
    assert!(export.youtube.is_none());
  }

  #[test]
  fn the_environment_then_the_helper_then_the_browser_supplies_each_service() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("jar.txt"), BROWSER_JAR).unwrap();
    let helper = script(
      dir.path(),
      "helper",
      "case \"$1\" in\n  soundcloud) echo helper-tok ;;\n  *) exit 1 ;;\nesac",
    );
    let wrapper_file = dir.path().join("wrapper.txt");
    let env = EnvCredentials::default().with(Service::YouTube, wrapper_file.to_str().unwrap());
    let source = browser_source(dir.path(), Some((helper, Vec::new())), env, "firefox:work");
    let snapshot = source.snapshot();
    assert_eq!(snapshot.youtube_cookies, Some(wrapper_file));
    assert_eq!(snapshot.soundcloud_token.unwrap().expose(), "helper-tok");
    let bandcamp = snapshot.bandcamp_cookies.unwrap();
    assert_eq!(
      fs::read_to_string(&bandcamp).unwrap(),
      "# Netscape HTTP Cookie File\n.bandcamp.com\tTRUE\t/\tTRUE\t0\tsession\tfake-value\n"
    );
    // Only Bandcamp needed the browser, and the browser was asked once.
    assert_eq!(ytdlp_runs(dir.path()), 1);
    let args = fs::read_to_string(dir.path().join("args.txt")).unwrap();
    assert!(
      args.contains("--cookies-from-browser firefox:work"),
      "{args}"
    );
    assert!(args.contains("--skip-download"), "{args}");
    // The temporary jar is gone once it is read.
    let leftover = fs::read_dir(dir.path().join("cookies"))
      .unwrap()
      .filter_map(|entry| entry.ok())
      .any(|entry| {
        entry
          .file_name()
          .to_string_lossy()
          .starts_with(".browser-export")
      });
    assert!(!leftover);
  }

  #[test]
  fn the_browser_is_asked_once_for_all_three_services_and_again_on_refresh() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("jar.txt"), BROWSER_JAR).unwrap();
    let source = browser_source(dir.path(), None, EnvCredentials::default(), "chromium");
    let snapshot = source.snapshot();
    assert!(snapshot.youtube_cookies.is_some());
    assert!(snapshot.soundcloud_token.is_some());
    assert!(snapshot.bandcamp_cookies.is_some());
    assert_eq!(ytdlp_runs(dir.path()), 1);
    assert!(source.refresh(Service::Bandcamp));
    assert_eq!(ytdlp_runs(dir.path()), 2);
  }

  #[test]
  fn a_blank_browser_setting_never_runs_yt_dlp() {
    let _serial = SERIAL.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("jar.txt"), BROWSER_JAR).unwrap();
    let source = browser_source(dir.path(), None, EnvCredentials::default(), "  ");
    let snapshot = source.snapshot();
    assert!(snapshot.youtube_cookies.is_none());
    assert!(snapshot.soundcloud_token.is_none());
    assert!(snapshot.bandcamp_cookies.is_none());
    assert_eq!(ytdlp_runs(dir.path()), 0);
  }
}
