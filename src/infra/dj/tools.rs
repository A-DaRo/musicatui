//! The DJ tool surface: one definition, two consumers.
//!
//! The MCP server (`mcp-server`) publishes these verbatim as MCP tools; the
//! in-TUI DJ (`ai-dj`) calls the same handlers directly. Keeping the list here
//! means an agent driving musicatui over MCP and the built-in DJ can never drift
//! apart in what they are able to do.
//!
//! Schemas are JSON Schema 2020-12, which is the MCP default dialect (a tool
//! taking no arguments uses `{"type":"object","additionalProperties":false}`, the
//! spec's recommended empty schema). The list order is fixed and deterministic:
//! MCP clients cache `tools/list`, and a stable order also improves prompt-cache
//! hit rates when the tools are rendered into model context.

//! Tool schemas and replies intentionally stay English: they are model-facing
//! protocol text, independent of the user's interface language.

use super::{brief, DjSuggestion, MAX_BATCH};
use crate::core::action::Action;
use crate::core::app::App;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Most results one `search_tracks` call returns.
pub(crate) const SEARCH_LIMIT: u32 = 10;

/// The longest a `tui_wait_for` call waits, whatever the caller asks.
pub(crate) const MAX_WAIT_MS: u64 = 30_000;
/// How long `tui_wait_for` waits when the caller names no time.
pub(crate) const DEFAULT_WAIT_MS: u64 = 5_000;

/// Static description of one tool.
pub struct ToolSpec {
  pub name: &'static str,
  /// MCP-only: the in-TUI DJ renders `name` and `description` alone.
  #[cfg_attr(not(feature = "mcp-server"), allow(dead_code))]
  pub title: &'static str,
  pub description: &'static str,
  /// Whether the tool only reads state. Surfaced to MCP clients so they can
  /// decide what to confirm with the user.
  pub read_only: bool,
  /// Whether a call of it runs on the pump (a search, a queue or a start)
  /// rather than answering from the `App` lock alone.
  pub needs_network: bool,
  /// Offered to the in-app DJ too. The playlist and status tools are MCP-only:
  /// an agent there acts for a user who asked it to.
  #[allow(dead_code)]
  pub dj: bool,
  /// Removes something the user keeps; MCP clients confirm it with the user.
  #[cfg_attr(not(feature = "mcp-server"), allow(dead_code))]
  pub destructive: bool,
  pub schema: fn() -> Value,
}

/// Every tool, in a fixed order.
pub const TOOLS: &[ToolSpec] = &[
  ToolSpec {
    name: "get_listening_history",
    title: "Listening history",
    description: "Summarise what the user has been listening to: top artists, top tracks, top albums, and recent plays. Call this first when choosing music for them. Returns aggregate names only — no identifiers or timestamps.",
    read_only: true,
    needs_network: false,
    dj: true,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {
          "period": {
            "type": "string",
            "enum": ["7d", "30d", "month", "year", "all"],
            "description": "Window to summarise. Defaults to 30d."
          }
        },
        "additionalProperties": false
      })
    },
  },
  ToolSpec {
    name: "get_now_playing",
    title: "Now playing",
    description: "The currently playing or paused track with its URI, whether playback is active, and how many tracks are waiting in the queue.",
    read_only: true,
    needs_network: false,
    dj: true,
    destructive: false,
    schema: || json!({"type": "object", "additionalProperties": false}),
  },
  ToolSpec {
    name: "get_queue",
    title: "Queue",
    description: "The tracks currently queued up, in play order.",
    read_only: true,
    needs_network: false,
    dj: true,
    destructive: false,
    schema: || json!({"type": "object", "additionalProperties": false}),
  },
  ToolSpec {
    name: "search_tracks",
    title: "Search tracks",
    description: "Search for tracks and return their playable URIs. Use this to check that something exists before queueing it by name. Results come from the active browse source.",
    read_only: true,
    needs_network: true,
    dj: true,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {
          "query": {"type": "string", "description": "Free-text search, e.g. 'radiohead weird fishes'."},
          "limit": {"type": "integer", "minimum": 1, "maximum": SEARCH_LIMIT, "description": format!("Maximum results. Defaults to {SEARCH_LIMIT}.")}
        },
        "required": ["query"],
        "additionalProperties": false
      })
    },
  },
  ToolSpec {
    name: "queue_tracks",
    title: "Queue tracks",
    description: "Add tracks to the play queue. Give either a `uri` from search_tracks, or a `title` plus `artist` to be looked up. Tracks that cannot be found are skipped and reported back, so check the result rather than assuming everything was queued.",
    read_only: false,
    needs_network: true,
    dj: true,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {
          "tracks": {
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_BATCH,
            "description": "Tracks to queue, in play order.",
            "items": {
              "type": "object",
              "properties": {
                "uri": {"type": "string", "description": "Exact URI from search_tracks. Preferred when known."},
                "title": {"type": "string"},
                "artist": {"type": "string"}
              },
              "additionalProperties": false
            }
          },
        },
        "required": ["tracks"],
        "additionalProperties": false
      })
    },
  },
  ToolSpec {
    name: "play_now",
    title: "Play now",
    description: "Ask the player to start a track immediately, interrupting whatever is playing. Use queue_tracks instead unless the user asked for something right now. The track has to exist: give a URI from search_tracks rather than one you assembled yourself. A problem known up front (a source that is missing or not set up, a malformed URI, no login) comes back as an error and nothing is sent. Otherwise the reply only means the request was sent; a download or device failure can still stop it, so call get_now_playing to confirm.",
    read_only: false,
    needs_network: true,
    dj: true,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {"uri": {"type": "string", "description": "A track URI from search_tracks."}},
        "required": ["uri"],
        "additionalProperties": false
      })
    },
  },
  ToolSpec {
    name: "play_cross_playlist",
    title: "Play cross playlist",
    description: "Start one of the user's cross-source playlists in the player, from its first entry, replacing what is queued. Each entry plays from its first copy that can be streamed, on Bandcamp, YouTube or SoundCloud. Use this when the user asks for a playlist they keep in musicatui; use queue_tracks to add a few tracks instead. An unknown name is an error that lists the playlists that exist. Otherwise the reply only means the start was requested, so call get_now_playing to confirm.",
    read_only: false,
    needs_network: false,
    dj: false,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {
          "name": {"type": "string", "description": "The playlist's name. Matched exactly first, then ignoring case."},
          "shuffle": {"type": "boolean", "description": "Play the entries in a random order. Defaults to false."}
        },
        "required": ["name"],
        "additionalProperties": false
      })
    },
  },
  ToolSpec {
    name: "get_playback_status",
    title: "Playback status",
    description: "The track the player is on, for the status bar: its source (YouTube, SoundCloud or Bandcamp), artist, title, position and duration, whether it is paused, the cross playlist it belongs to, and the play queue's mode and engine. Read-only. With nothing loaded it answers with loaded set to false rather than an error.",
    read_only: true,
    needs_network: false,
    dj: false,
    destructive: false,
    schema: || json!({"type": "object", "additionalProperties": false}),
  },
  ToolSpec {
    name: "skip_track",
    title: "Skip track",
    description: "Skip to the next track.",
    read_only: false,
    needs_network: false,
    dj: true,
    destructive: false,
    schema: || json!({"type": "object", "additionalProperties": false}),
  },
  ToolSpec {
    name: "set_dj_vibe",
    title: "Set DJ vibe",
    description: "Set the standing direction the built-in auto-queue DJ follows when it refills the queue on its own, e.g. 'mellow instrumental for focusing'. Pass null to clear it. This does not start playback or queue anything. The built-in DJ is optional and may be switched off or not built in at all, so read the result: it says whether anything will act on the vibe. Either way it is stored and returned by get_listening_history, so you can honour it yourself when you queue.",
    read_only: false,
    needs_network: false,
    dj: true,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {"vibe": {"type": ["string", "null"], "description": "The direction to follow, or null to clear."}},
        "additionalProperties": false
      })
    },
  },
  ToolSpec {
    name: "tui_screen",
    title: "Terminal screen",
    description: "The player's terminal screen as text, exactly as a person sees it. Use it to look at the real interface; the first call takes the screen from a terminal attached to the player.",
    read_only: true,
    needs_network: false,
    dj: false,
    destructive: false,
    schema: || json!({"type": "object", "additionalProperties": false}),
  },
  ToolSpec {
    name: "tui_press",
    title: "Press keys",
    description: "Press keys in the player's terminal interface and return the screen once it settles. Plain characters stand for themselves; named keys are <Enter> <Esc> <Tab> <Space> <BS> <Up> <Down> <Left> <Right> and <C-x> for control plus a letter; <lt> is a literal <. Example: \"/rock<Enter>\".",
    read_only: false,
    needs_network: false,
    dj: false,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {"keys": {"type": "string", "minLength": 1, "description": "The keys to press, in order."}},
        "required": ["keys"],
        "additionalProperties": false
      })
    },
  },
  ToolSpec {
    name: "tui_wait_for",
    title: "Wait for text on screen",
    description: "Wait until some text is on the player's terminal screen and return the screen. Fails with the screen as it was when the time ran out.",
    read_only: true,
    needs_network: false,
    dj: false,
    destructive: false,
    schema: || {
      json!({
        "type": "object",
        "properties": {
          "text": {"type": "string", "minLength": 1, "description": "Text to wait for."},
          "timeout_ms": {"type": "integer", "minimum": 1, "maximum": MAX_WAIT_MS, "description": format!("How long to wait. Defaults to {}.", DEFAULT_WAIT_MS)}
        },
        "required": ["text"],
        "additionalProperties": false
      })
    },
  },
];

/// [`parse_call`] for the in-app DJ: an MCP-only tool is unknown to it.
#[cfg(test)]
pub fn parse_dj_call(name: &str, args: &Value) -> Result<DjToolCall, ToolCallError> {
  if !spec(name).is_some_and(|tool| tool.dj) {
    return Err(ToolCallError::UnknownTool(name.to_string()));
  }
  parse_call(name, args)
}

pub fn spec(name: &str) -> Option<&'static ToolSpec> {
  TOOLS.iter().find(|tool| tool.name == name)
}

/// A validated tool invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DjToolCall {
  GetListeningHistory {
    period: crate::infra::history::RecapPeriod,
  },
  GetNowPlaying,
  PlaybackStatus,
  GetQueue,
  SearchTracks {
    query: String,
    limit: usize,
  },
  QueueTracks {
    items: Vec<QueueItem>,
    /// Extra [`super::dedupe_key`] values to reject, on top of what is queued and
    /// playing.
    ///
    /// Not an argument any caller can pass: [`parse_call`] always leaves it empty,
    /// so an MCP agent told to queue a specific track always gets that track. The
    /// in-TUI DJ fills it with its recently-played window, which is a taste rule
    /// belonging to that front door alone — put in `App::dj_skip_keys` it would
    /// silently drop tracks an agent explicitly asked for.
    extra_skip_keys: Vec<String>,
  },
  PlayNow {
    uri: String,
  },
  /// Start a cross-source playlist, by the name the file gives it.
  PlayCrossPlaylist {
    name: String,
    shuffle: bool,
  },
  SkipTrack,
  SetDjVibe {
    vibe: Option<String>,
  },
  /// Read the terminal screen as text.
  TuiScreen,
  /// Press keys in the terminal interface.
  TuiPress {
    keys: String,
  },
  /// Wait for text to appear on the terminal screen.
  TuiWaitFor {
    text: String,
    timeout_ms: u64,
  },
}

/// One entry of `queue_tracks`: either an exact URI or a name to resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueItem {
  Uri(String),
  Named(DjSuggestion),
}

/// Why a call could not be parsed.
///
/// Distinct from an execution failure: per MCP, a bad request shape is a
/// protocol error while a tool that ran and failed is a result with
/// `isError: true`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolCallError {
  UnknownTool(String),
  InvalidArguments(String),
}

impl std::fmt::Display for ToolCallError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::UnknownTool(name) => write!(f, "Unknown tool: {name}"),
      Self::InvalidArguments(detail) => write!(f, "Invalid arguments: {detail}"),
    }
  }
}

/// What a tool produced.
pub struct ToolOutcome {
  /// Human/model-readable text. Always populated.
  pub text: String,
  /// Localized presentation only, in every language: the visible line is picked
  /// when it is shown, so a language switch during a slow call still applies.
  /// MCP and model responses keep the English `text`.
  display: Option<crate::core::i18n::LocalizedMessage>,
  /// Machine-readable mirror, when the tool has one. MCP-only: the in-TUI DJ
  /// feeds `text` back to its model, which reads prose perfectly well.
  #[cfg_attr(not(feature = "mcp-server"), allow(dead_code))]
  pub structured: Option<Value>,
  /// True for an execution failure the model can act on and retry.
  pub is_error: bool,
}

impl ToolOutcome {
  pub fn ok(text: impl Into<String>) -> Self {
    Self {
      text: text.into(),
      display: None,
      structured: None,
      is_error: false,
    }
  }

  pub fn with_data(text: impl Into<String>, structured: Value) -> Self {
    Self {
      text: text.into(),
      display: None,
      structured: Some(structured),
      is_error: false,
    }
  }

  pub fn error(text: impl Into<String>) -> Self {
    Self {
      text: text.into(),
      display: None,
      structured: None,
      is_error: true,
    }
  }
  /// The model always receives EN; the visible result uses the same renderer.
  pub fn ok_localized<T: Into<String>>(render: impl Fn(&crate::core::i18n::Strings) -> T) -> Self {
    let mut result = Self::ok(render(&crate::core::i18n::EN));
    result.display = Some(crate::core::i18n::LocalizedMessage::new(|strings| {
      render(strings).into()
    }));
    result
  }

  pub fn error_localized<T: Into<String>>(
    render: impl Fn(&crate::core::i18n::Strings) -> T,
  ) -> Self {
    let mut result = Self::ok_localized(render);
    result.is_error = true;
    result
  }

  pub fn dropped() -> Self {
    Self::error_localized(|strings| strings.status.tools.dropped)
  }

  pub fn timed_out() -> Self {
    Self::error_localized(|strings| strings.status.tools.timed_out)
  }

  pub fn data_localized<T: Into<String>>(
    render: impl Fn(&crate::core::i18n::Strings) -> T,
    structured: Value,
  ) -> Self {
    let mut result = Self::ok_localized(render);
    result.structured = Some(structured);
    result
  }

  /// The visible line in `language`, chosen when it is shown.
  pub fn display_text(&self, language: crate::core::i18n::Language) -> &str {
    self
      .display
      .as_ref()
      .map_or(&self.text, |message| message.text(language))
  }
}

fn period_from_str(value: &str) -> Option<crate::infra::history::RecapPeriod> {
  use crate::infra::history::RecapPeriod;
  match value {
    "7d" => Some(RecapPeriod::SevenDays),
    "30d" => Some(RecapPeriod::ThirtyDays),
    "month" => Some(RecapPeriod::Month),
    "year" => Some(RecapPeriod::Year),
    "all" => Some(RecapPeriod::All),
    _ => None,
  }
}

/// Validate `(name, arguments)` into a [`DjToolCall`].
///
/// Every input is checked here rather than in the handlers, because MCP requires
/// servers to validate tool inputs and because both front doors funnel through
/// this one function.
pub fn parse_call(name: &str, args: &Value) -> Result<DjToolCall, ToolCallError> {
  use crate::infra::history::RecapPeriod;
  let invalid = |detail: &str| ToolCallError::InvalidArguments(detail.to_string());
  // An absent `arguments` is equivalent to `{}` for the no-argument tools.
  let obj = match args {
    Value::Null => &Value::Null,
    Value::Object(_) => args,
    _ => return Err(invalid("arguments must be an object")),
  };
  let schema = spec(name).map_or(Value::Null, |tool| (tool.schema)());
  reject_extra_properties(obj, &schema)?;
  let get = |key: &str| obj.get(key);

  match name {
    "get_listening_history" => {
      let period = match get("period") {
        None | Some(Value::Null) => RecapPeriod::ThirtyDays,
        Some(Value::String(value)) => period_from_str(value)
          .ok_or_else(|| invalid("period must be one of 7d, 30d, month, year, all"))?,
        Some(_) => return Err(invalid("period must be a string")),
      };
      Ok(DjToolCall::GetListeningHistory { period })
    }
    "get_now_playing" => Ok(DjToolCall::GetNowPlaying),
    "get_playback_status" => Ok(DjToolCall::PlaybackStatus),
    "get_queue" => Ok(DjToolCall::GetQueue),
    "search_tracks" => {
      let query = get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("query is required and must be a string"))?
        .trim()
        .to_string();
      if query.is_empty() {
        return Err(invalid("query must not be empty"));
      }
      let limit = match get("limit") {
        None | Some(Value::Null) => SEARCH_LIMIT as usize,
        Some(value) => value
          .as_u64()
          .filter(|n| (1..=u64::from(SEARCH_LIMIT)).contains(n))
          .ok_or_else(|| {
            invalid(&format!(
              "limit must be an integer between 1 and {SEARCH_LIMIT}"
            ))
          })? as usize,
      };
      Ok(DjToolCall::SearchTracks { query, limit })
    }
    "queue_tracks" => {
      let entries = get("tracks")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("tracks is required and must be an array"))?;
      if entries.is_empty() {
        return Err(invalid("tracks must not be empty"));
      }
      if entries.len() > MAX_BATCH {
        return Err(ToolCallError::InvalidArguments(format!(
          "tracks must contain at most {MAX_BATCH} entries"
        )));
      }
      let mut items = Vec::with_capacity(entries.len());
      for entry in entries {
        reject_extra_properties(entry, &schema["properties"]["tracks"]["items"])?;
        let uri = entry.get("uri").and_then(Value::as_str);
        let title = entry.get("title").and_then(Value::as_str);
        let artist = entry.get("artist").and_then(Value::as_str);
        match (uri, title, artist) {
          (Some(uri), _, _) if !uri.trim().is_empty() => {
            items.push(QueueItem::Uri(uri.trim().to_string()))
          }
          // Both halves have to be real: a blank artist resolves to nothing, so
          // accepting it would turn an argument error into a silent "not found".
          (_, Some(title), Some(artist))
            if !title.trim().is_empty() && !artist.trim().is_empty() =>
          {
            items.push(QueueItem::Named(DjSuggestion {
              title: title.trim().to_string(),
              artist: artist.trim().to_string(),
              why: None,
            }))
          }
          _ => {
            return Err(invalid(
              "each track needs either a uri, or both title and artist",
            ))
          }
        }
      }
      Ok(DjToolCall::QueueTracks {
        items,
        // Never from the wire: see the field's own note.
        extra_skip_keys: Vec::new(),
      })
    }
    "play_now" => {
      let uri = get("uri")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|uri| !uri.is_empty())
        .ok_or_else(|| invalid("uri is required and must be a non-empty string"))?
        .to_string();
      // Rejected at parse time, unlike `queue_tracks`: this tool takes exactly
      // one URI, so there is no partial success to report and an invalid
      // argument is the whole request.
      if !crate::core::queue::is_playable_track_uri(&uri) {
        return Err(invalid(
          "uri must name a single playable track (youtube:…, bandcamp:… or soundcloud:…); \
           album, playlist and https links are not playable here",
        ));
      }
      Ok(DjToolCall::PlayNow { uri })
    }
    "play_cross_playlist" => {
      let name = get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid("name is required and must be a non-empty string"))?
        .to_string();
      let shuffle = match get("shuffle") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(invalid("shuffle must be a boolean")),
      };
      Ok(DjToolCall::PlayCrossPlaylist { name, shuffle })
    }
    "skip_track" => Ok(DjToolCall::SkipTrack),
    "tui_screen" => Ok(DjToolCall::TuiScreen),
    "tui_press" => {
      let keys = get("keys")
        .and_then(Value::as_str)
        .filter(|keys| !keys.is_empty())
        .ok_or_else(|| invalid("keys is required and must be a non-empty string"))?;
      Ok(DjToolCall::TuiPress {
        keys: keys.to_string(),
      })
    }
    "tui_wait_for" => {
      let text = get("text")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| invalid("text is required and must be a non-empty string"))?;
      let timeout_ms = match get("timeout_ms") {
        None | Some(Value::Null) => DEFAULT_WAIT_MS,
        Some(value) => value
          .as_u64()
          .filter(|ms| (1..=MAX_WAIT_MS).contains(ms))
          .ok_or_else(|| invalid("timeout_ms must be an integer from 1 to 30000"))?,
      };
      Ok(DjToolCall::TuiWaitFor {
        text: text.to_string(),
        timeout_ms,
      })
    }
    "set_dj_vibe" => {
      let vibe = match get("vibe") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => {
          let trimmed = value.trim();
          if trimmed.is_empty() {
            None
          } else {
            Some(trimmed.to_string())
          }
        }
        Some(_) => return Err(invalid("vibe must be a string or null")),
      };
      Ok(DjToolCall::SetDjVibe { vibe })
    }
    other => Err(ToolCallError::UnknownTool(other.to_string())),
  }
}

fn reject_extra_properties(args: &Value, schema: &Value) -> Result<(), ToolCallError> {
  if schema["additionalProperties"] == false {
    if let Some(extra) = args.as_object().and_then(|object| {
      object
        .keys()
        .find(|key| schema["properties"].get(*key).is_none())
    }) {
      return Err(ToolCallError::InvalidArguments(format!(
        "unexpected argument '{extra}'"
      )));
    }
  }
  Ok(())
}

impl DjToolCall {
  /// Whether this call searches, queues or starts a track, which the pump runs
  /// rather than answering from the `App` lock alone.
  pub fn needs_network(&self) -> bool {
    matches!(
      self,
      Self::SearchTracks { .. } | Self::QueueTracks { .. } | Self::PlayNow { .. }
    )
  }

  pub fn tool_name(&self) -> &'static str {
    match self {
      Self::GetListeningHistory { .. } => "get_listening_history",
      Self::GetNowPlaying => "get_now_playing",
      Self::PlaybackStatus => "get_playback_status",
      Self::GetQueue => "get_queue",
      Self::SearchTracks { .. } => "search_tracks",
      Self::QueueTracks { .. } => "queue_tracks",
      Self::PlayNow { .. } => "play_now",
      Self::PlayCrossPlaylist { .. } => "play_cross_playlist",
      Self::SkipTrack => "skip_track",
      Self::SetDjVibe { .. } => "set_dj_vibe",
      Self::TuiScreen => "tui_screen",
      Self::TuiPress { .. } => "tui_press",
      Self::TuiWaitFor { .. } => "tui_wait_for",
    }
  }
}

/// Execute the calls that only need the `App` lock (plus, for history, a
/// blocking file read).
///
/// Returns `None` for calls that run the network handlers on the pump, see
/// `crate::infra::network::dj`.
pub async fn execute_app_only(
  app: &Arc<Mutex<App>>,
  call: &DjToolCall,
  turn: Option<super::DjTurn>,
) -> Option<ToolOutcome> {
  match call {
    DjToolCall::GetListeningHistory { period } => Some(history_outcome(app, *period).await),
    DjToolCall::GetNowPlaying => Some(now_playing_outcome(app).await),
    DjToolCall::PlaybackStatus => Some(playback_status_outcome(app).await),
    DjToolCall::GetQueue => Some(queue_outcome(app).await),
    DjToolCall::PlayCrossPlaylist { name, shuffle } => {
      Some(play_cross_playlist_outcome(app, name, *shuffle).await)
    }
    DjToolCall::SkipTrack => {
      let mut app = app.lock().await;
      if turn.is_some_and(|turn| !turn.is_current(&app)) {
        return Some(ToolOutcome::dropped());
      }
      // Through the shared vocabulary, so `App::next_track`'s ownership routing
      // (queue slot, decoded sources, suspend-to-queue, native shuffle
      // bookkeeping) applies; the old raw `IoEvent::NextTrack` dispatch missed
      // the App-side branches.
      app.apply(Action::NextTrack);
      Some(ToolOutcome::ok_localized(|strings| {
        strings.status.tools.skipped
      }))
    }
    DjToolCall::SetDjVibe { vibe } => {
      let mut app = app.lock().await;
      if turn.is_some_and(|turn| !turn.is_current(&app)) {
        return Some(ToolOutcome::dropped());
      }
      // The apply arm bumps the DJ generation exactly once (the adopt-one-bump
      // rule in the turn loop depends on that count).
      app.apply(Action::SetDjVibe(vibe.clone()));
      Some(ToolOutcome::ok_localized(|strings| match vibe.as_deref() {
        Some(vibe) => strings
          .status
          .tools
          .vibe_set(vibe, vibe_effect(&app, strings)),
        None => strings.status.tools.vibe_cleared.to_string(),
      }))
    }
    DjToolCall::TuiScreen | DjToolCall::TuiPress { .. } | DjToolCall::TuiWaitFor { .. } => {
      #[cfg(feature = "mcp-server")]
      {
        Some(super::screen::run(call.clone()).await)
      }
      #[cfg(not(feature = "mcp-server"))]
      {
        Some(ToolOutcome::error(
          "the screen tools need the MCP server build",
        ))
      }
    }
    // These run the network handlers on the pump.
    DjToolCall::SearchTracks { .. }
    | DjToolCall::QueueTracks { .. }
    | DjToolCall::PlayNow { .. } => None,
  }
}

/// Starts a cross playlist through the same action the TUI's Enter key applies.
async fn play_cross_playlist_outcome(
  app: &Arc<Mutex<App>>,
  name: &str,
  shuffle: bool,
) -> ToolOutcome {
  if !cfg!(feature = "youtube") {
    return ToolOutcome::error("cross playlists need a musicatui build with the YouTube source");
  }
  let loaded = tokio::task::spawn_blocking(|| {
    crate::core::cross_playlists::store::default_path()
      .and_then(|path| crate::core::cross_playlists::store::load(&path))
  })
  .await;
  let file = match loaded {
    Ok(Ok(file)) => file,
    Ok(Err(error)) => return ToolOutcome::error(format!("Cannot load cross playlists: {error:#}")),
    Err(error) => return ToolOutcome::error(format!("Cannot load cross playlists: {error}")),
  };
  let canonical = match resolve_cross_playlist(&file, name) {
    Ok(canonical) => canonical,
    Err(text) => return ToolOutcome::error(text),
  };
  app.lock().await.apply(Action::PlayCrossPlaylist {
    name: canonical.clone(),
    start: 0,
    shuffle,
  });
  let order = if shuffle { " in a random order" } else { "" };
  ToolOutcome::ok(format!(
    "Starting \"{canonical}\"{order}. Call get_now_playing to confirm it is playing."
  ))
}

/// The file's own spelling of the playlist a call names, or the error the agent
/// sees. The error lists the names that exist, so the model can retry in one step.
fn resolve_cross_playlist(
  file: &crate::core::cross_playlists::CrossFile,
  name: &str,
) -> Result<String, String> {
  if let Some(playlist) = file.playlist_matching(name) {
    return Ok(playlist.name.clone());
  }
  let names: Vec<&str> = file.playlists.iter().map(|p| p.name.as_str()).collect();
  Err(if names.is_empty() {
    format!("No cross playlist named \"{name}\". There are no cross playlists yet.")
  } else {
    format!(
      "No cross playlist named \"{name}\". Cross playlists: {}.",
      names.join(", ")
    )
  })
}

/// What, if anything, will actually act on a vibe that was just set.
///
/// Worth a sentence rather than a bare "vibe set". The vibe is a standing
/// direction for the *in-TUI* auto-queue DJ, and there are two ordinary
/// situations where nothing consumes it on its own: a build without `ai-dj`
/// (`--features mcp-server` alone is a complete build, and the commonest one),
/// and a build with it where the listener has not switched auto-queue on. An
/// agent told only "DJ vibe set to: mellow" reasonably concludes the music is
/// about to change, and would be wrong both times.
///
/// It is never *ignored*, which is why this points at the fallback: the vibe is
/// stored on `App` and comes back out through `get_listening_history`, so an
/// agent running its own top-up loop can read it and honour it itself.
fn vibe_effect(app: &App, strings: &crate::core::i18n::Strings) -> &'static str {
  {
    let _ = app;
    strings.status.tools.vibe_unavailable
  }
}

fn tool_period_label(
  period: crate::infra::history::RecapPeriod,
  strings: &crate::core::i18n::Strings,
) -> &'static str {
  use crate::infra::history::RecapPeriod;
  let s = &strings.status.tools;
  match period {
    RecapPeriod::SevenDays => s.period_week,
    RecapPeriod::ThirtyDays => s.period_month,
    RecapPeriod::Month => s.period_this_month,
    RecapPeriod::Year => s.period_year,
    RecapPeriod::All => s.period_all,
  }
}

async fn history_outcome(
  app: &Arc<Mutex<App>>,
  period: crate::infra::history::RecapPeriod,
) -> ToolOutcome {
  // `load_listens` is blocking and reads the whole file, which is unbounded
  // append-only — never call it directly on an async task.
  let loaded = tokio::task::spawn_blocking(crate::infra::history::load_listens).await;
  let listens = match loaded {
    Ok(Ok(listens)) => listens,
    Ok(Err(e)) => {
      return ToolOutcome::error_localized(|strings| {
        strings.status.tools.history_failed(&e.to_string())
      })
    }
    Err(e) => {
      return ToolOutcome::error_localized(|strings| {
        strings.status.tools.history_task_failed(&e.to_string())
      })
    }
  };

  let mut summary = brief::build_brief(&listens, period);
  {
    let app = app.lock().await;
    summary.now_playing = super::current_track_label(&app);
    summary.vibe = app.dj.vibe.clone();
  }

  history_result(&summary, period)
}

/// The listening-history reply, sparse or not.
///
/// A brief with fewer than five qualifying plays still leads with the
/// ask-the-user sentence, and still carries the current track, the stored vibe,
/// and the same structured keys as a full history. The vibe is the standing
/// steer `set_dj_vibe` writes, and a fresh profile is exactly when an agent
/// needs to read it back.
fn history_result(
  summary: &brief::TasteBrief,
  period: crate::infra::history::RecapPeriod,
) -> ToolOutcome {
  let structured = json!({
    "period": summary.period_label,
    "total_plays": summary.total_plays,
    "top_artists": summary.top_artists,
    "top_tracks": summary.top_tracks,
    "top_albums": summary.top_albums,
    "recent": summary.recent,
    "now_playing": summary.now_playing,
    "vibe": summary.vibe,
  });
  ToolOutcome::data_localized(
    |strings| {
      if summary.is_sparse() {
        let tools = &strings.status.tools;
        let mut text =
          tools.history_sparse(summary.total_plays, tool_period_label(period, strings));
        if let Some(now) = &summary.now_playing {
          text.push_str(&tools.brief_now(now));
        }
        if let Some(vibe) = &summary.vibe {
          text.push_str(&tools.brief_vibe(vibe));
        }
        text
      } else {
        summary.display_block(strings, tool_period_label(period, strings))
      }
    },
    structured,
  )
}

async fn now_playing_outcome(app: &Arc<Mutex<App>>) -> ToolOutcome {
  let app = app.lock().await;
  let queue_depth = app.native_queue.len();
  // One snapshot for both the label and the transport state: it is the
  // source-agnostic view (YouTube, SoundCloud, Bandcamp), so this
  // works whatever is actually producing sound.
  match crate::infra::media_metadata::tracking_playback_snapshot(&app) {
    Some(snapshot) => {
      let label = format!(
        "{} — {}",
        snapshot.metadata.title,
        snapshot.primary_artist()
      );
      ToolOutcome::data_localized(
        |strings| {
          strings.status.tools.now_playing(
            if snapshot.is_playing {
              strings.status.tools.playing
            } else {
              strings.status.tools.paused
            },
            &label,
            queue_depth,
          )
        },
        json!({
          "track": label,
          "uri": snapshot.item_uri,
          "is_playing": snapshot.is_playing,
          "is_live": snapshot.is_live,
          "queue_depth": queue_depth,
        }),
      )
    }
    // Same keys as the playing branch, `is_live` included: a payload whose shape
    // depends on playback state makes a client read a missing key as unknown
    // rather than as "no, this is not a live stream".
    None => ToolOutcome::data_localized(
      |strings| strings.status.tools.nothing_playing(queue_depth),
      json!({
        "track": Value::Null,
        "uri": Value::Null,
        "is_playing": false,
        "is_live": false,
        "queue_depth": queue_depth,
      }),
    ),
  }
}

/// The status bar's view of the player: one JSON object as the answer's text.
async fn playback_status_outcome(app: &Arc<Mutex<App>>) -> ToolOutcome {
  let status = {
    let app = app.lock().await;
    crate::core::now_status::current(&app)
  };
  match serde_json::to_string(&status) {
    Ok(text) => ToolOutcome::ok(text),
    Err(e) => ToolOutcome::error(format!("could not encode the playback status: {e}")),
  }
}

async fn queue_outcome(app: &Arc<Mutex<App>>) -> ToolOutcome {
  let app = app.lock().await;
  if app.native_queue.is_empty() {
    return ToolOutcome::data_localized(
      |strings| strings.status.tools.queue_empty,
      json!({"tracks": []}),
    );
  }
  let labels = app
    .native_queue
    .iter()
    .map(|track| format!("{} — {}", track.name, track.artists.join(", ")))
    .collect::<Vec<_>>();
  let text = labels
    .iter()
    .enumerate()
    .map(|(index, label)| format!("{}. {}", index + 1, label))
    .collect::<Vec<_>>()
    .join("\n");
  ToolOutcome::with_data(text, json!({"tracks": labels}))
}

#[cfg(test)]
mod tests {
  use super::*;

  use crate::infra::history::RecapPeriod;

  #[test]
  fn a_tool_outcome_shows_its_text_in_the_language_at_display_time() {
    use crate::core::i18n::{Language, ZH_HANS, ZH_HANT};
    // The Chinese tables still equal English here, so tell them apart by identity.
    let outcome = ToolOutcome::ok_localized(|strings| {
      if std::ptr::eq(strings, &ZH_HANS) {
        "hans"
      } else if std::ptr::eq(strings, &ZH_HANT) {
        "hant"
      } else {
        "en"
      }
    });

    assert_eq!(outcome.text, "en", "the model and MCP always get English");
    assert_eq!(outcome.display_text(Language::En), "en");
    assert_eq!(outcome.display_text(Language::ZhHans), "hans");
    assert_eq!(outcome.display_text(Language::ZhHant), "hant");
    assert_eq!(
      ToolOutcome::ok("plain").display_text(Language::ZhHans),
      "plain"
    );
  }

  #[test]
  fn every_tool_schema_is_a_valid_object_schema() {
    for tool in TOOLS {
      let schema = (tool.schema)();
      assert_eq!(
        schema.get("type").and_then(Value::as_str),
        Some("object"),
        "{} must have an object input schema",
        tool.name
      );
      // MCP requires a valid schema object, never null.
      assert!(schema.is_object(), "{} schema must be an object", tool.name);
    }
  }

  #[test]
  fn tool_names_satisfy_mcp_naming_rules() {
    for tool in TOOLS {
      assert!(
        (1..=128).contains(&tool.name.len()),
        "{} name length",
        tool.name
      );
      assert!(
        tool
          .name
          .chars()
          .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')),
        "{} has characters MCP disallows",
        tool.name
      );
    }
  }

  #[test]
  fn tool_names_are_unique_and_order_is_deterministic() {
    let names: Vec<_> = TOOLS.iter().map(|tool| tool.name).collect();
    let unique: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(names.len(), unique.len(), "duplicate tool name");
    // Order is part of the contract: MCP clients cache tools/list.
    assert_eq!(names[0], "get_listening_history");
    assert_eq!(names.last(), Some(&"tui_wait_for"));
  }

  #[test]
  fn the_screen_tools_parse_their_arguments_and_stay_out_of_the_in_app_dj() {
    assert_eq!(
      parse_call("tui_screen", &json!({})),
      Ok(DjToolCall::TuiScreen)
    );
    assert_eq!(
      parse_call("tui_press", &json!({"keys": "/rock<Enter>"})),
      Ok(DjToolCall::TuiPress {
        keys: "/rock<Enter>".to_string()
      })
    );
    assert!(parse_call("tui_press", &json!({"keys": ""})).is_err());
    assert!(parse_call("tui_press", &json!({})).is_err());
    assert_eq!(
      parse_call("tui_wait_for", &json!({"text": "Help"})),
      Ok(DjToolCall::TuiWaitFor {
        text: "Help".to_string(),
        timeout_ms: DEFAULT_WAIT_MS
      })
    );
    assert!(parse_call("tui_wait_for", &json!({"text": "x", "timeout_ms": 0})).is_err());
    assert!(parse_call(
      "tui_wait_for",
      &json!({"text": "x", "timeout_ms": MAX_WAIT_MS + 1})
    )
    .is_err());
    for name in ["tui_screen", "tui_press", "tui_wait_for"] {
      assert!(
        parse_dj_call(name, &json!({})).is_err(),
        "{name} is MCP-only"
      );
    }
  }

  #[test]
  fn no_argument_tools_use_the_recommended_empty_schema() {
    for name in ["get_now_playing", "get_queue", "skip_track"] {
      let schema = (spec(name).unwrap().schema)();
      assert_eq!(
        schema.get("additionalProperties"),
        Some(&Value::Bool(false)),
        "{name} should reject unexpected arguments"
      );
      assert!(schema.get("properties").is_none(), "{name} takes no args");
    }
  }

  #[test]
  fn history_period_defaults_and_parses() {
    let call = parse_call("get_listening_history", &json!({})).unwrap();
    assert_eq!(
      call,
      DjToolCall::GetListeningHistory {
        period: RecapPeriod::ThirtyDays
      }
    );
    let call = parse_call("get_listening_history", &json!({"period": "7d"})).unwrap();
    assert_eq!(
      call,
      DjToolCall::GetListeningHistory {
        period: RecapPeriod::SevenDays
      }
    );
    assert!(matches!(
      parse_call("get_listening_history", &json!({"period": "fortnight"})),
      Err(ToolCallError::InvalidArguments(_))
    ));
  }

  #[test]
  fn null_arguments_are_accepted_for_no_argument_tools() {
    assert_eq!(
      parse_call("get_now_playing", &Value::Null).unwrap(),
      DjToolCall::GetNowPlaying
    );
  }

  #[test]
  fn unknown_tool_is_distinct_from_bad_arguments() {
    // MCP treats these differently: unknown tool and malformed request are
    // protocol errors, a tool that ran and failed is isError.
    assert!(matches!(
      parse_call("make_coffee", &json!({})),
      Err(ToolCallError::UnknownTool(_))
    ));
    assert!(matches!(
      parse_call("search_tracks", &json!({})),
      Err(ToolCallError::InvalidArguments(_))
    ));
  }

  #[test]
  fn search_validates_query_and_limit() {
    assert!(parse_call("search_tracks", &json!({"query": "   "})).is_err());
    assert!(parse_call("search_tracks", &json!({"query": "a", "limit": 0})).is_err());
    assert!(parse_call(
      "search_tracks",
      &json!({"query": "a", "limit": SEARCH_LIMIT + 1})
    )
    .is_err());
    let call = parse_call("search_tracks", &json!({"query": " nude ", "limit": 3})).unwrap();
    assert_eq!(
      call,
      DjToolCall::SearchTracks {
        query: "nude".into(),
        limit: 3
      }
    );
  }

  #[test]
  fn play_now_rejects_anything_that_is_not_a_single_track() {
    // Rejected at parse time rather than reported as a failed execution: the
    // tool takes exactly one URI, so a bad one is the whole request. It used to
    // be dispatched blind, which stopped playback while reporting success.
    for uri in [
      "not-a-uri",
      "https://www.youtube.com/watch?v=abc",
      "file:///music/a.flac",
    ] {
      let error =
        parse_call("play_now", &json!({"uri": uri})).expect_err(&format!("{uri} must not parse"));
      let ToolCallError::InvalidArguments(detail) = error else {
        panic!("{uri} should be an argument error, not an unknown tool");
      };
      // Names the shape that does work, so the model can fix it in one step.
      assert!(detail.contains("youtube:"), "{uri}: {detail}");
    }

    for uri in ["youtube:abc", "youtube:abc", "bandcamp:track:1"] {
      assert!(
        parse_call("play_now", &json!({"uri": uri})).is_ok(),
        "{uri}"
      );
    }
  }

  #[test]
  fn queue_rejects_incomplete_entries_and_oversized_batches() {
    assert!(parse_call("queue_tracks", &json!({"tracks": [{"title": "Nude"}]})).is_err());
    assert!(parse_call("queue_tracks", &json!({"tracks": []})).is_err());
    // A blank half is as incomplete as a missing one. Accepted, it would build a
    // suggestion nothing can resolve and be reported as "not in the catalogue",
    // which tells the model the track does not exist instead of that it sent a
    // bad argument.
    for entry in [
      json!({"title": "Nude", "artist": "   "}),
      json!({"title": "  ", "artist": "Radiohead"}),
    ] {
      assert!(
        matches!(
          parse_call("queue_tracks", &json!({"tracks": [entry.clone()]})),
          Err(ToolCallError::InvalidArguments(_))
        ),
        "{entry} should be an argument error"
      );
    }
    let too_many: Vec<_> = (0..MAX_BATCH + 1)
      .map(|i| json!({"uri": format!("youtube:{i}")}))
      .collect();
    assert!(parse_call("queue_tracks", &json!({"tracks": too_many})).is_err());
  }

  #[test]
  fn extra_properties_are_rejected_in_empty_arguments_and_nested_tracks() {
    for (name, args) in [
      ("get_queue", json!({"typo": true})),
      (
        "queue_tracks",
        json!({"tracks": [{"uri": "youtube:abc", "typo": true}]}),
      ),
    ] {
      let error = parse_call(name, &args).unwrap_err();
      assert_eq!(
        error,
        ToolCallError::InvalidArguments("unexpected argument 'typo'".into())
      );
    }
  }

  #[tokio::test]
  async fn now_playing_keeps_one_payload_shape_whether_or_not_anything_plays() {
    // A default `App` has no playback context and no native track, so the
    // snapshot is `None` — the branch that used to drop `is_live`.
    let app = Arc::new(Mutex::new(App::default()));
    let outcome = execute_app_only(&app, &DjToolCall::GetNowPlaying, None)
      .await
      .expect("get_now_playing is answered without the network");
    let data = outcome
      .structured
      .expect("now_playing returns structured data");

    assert_eq!(data.get("track"), Some(&Value::Null));
    assert_eq!(data.get("uri"), Some(&Value::Null));
    assert_eq!(data.get("is_playing"), Some(&json!(false)));
    // The key the playing branch always sends. Absent, a client cannot tell "not
    // a live stream" from "this build never says".
    assert_eq!(data.get("is_live"), Some(&json!(false)));
    assert_eq!(data.get("queue_depth"), Some(&json!(0)));
  }

  #[tokio::test]
  async fn setting_a_vibe_says_whether_anything_will_act_on_it() {
    let app = Arc::new(Mutex::new(App::default()));
    let outcome = execute_app_only(
      &app,
      &DjToolCall::SetDjVibe {
        vibe: Some("mellow instrumental".into()),
      },
      None,
    )
    .await
    .expect("set_dj_vibe is answered without the network");

    assert!(!outcome.is_error);
    assert!(outcome.text.contains("mellow instrumental"));
    assert_eq!(
      app.lock().await.dj.vibe.as_deref(),
      Some("mellow instrumental")
    );

    // The whole point: a bare "vibe set" lets an agent conclude the music is
    // about to change. Nothing is refilling the queue in either build here, so
    // the result has to say so and point at the fallback.
    assert!(
      outcome.text.contains("get_listening_history"),
      "the agent needs to be told it can read the vibe back: {}",
      outcome.text
    );
    assert!(
      outcome.text.contains("no built-in auto-queue DJ"),
      "without ai-dj there is no DJ to switch on, and saying \"off\" would imply there is: {}",
      outcome.text
    );
  }

  #[tokio::test]
  async fn clearing_a_vibe_stays_terse() {
    // Nothing was set, so there is no expectation to correct.
    let app = Arc::new(Mutex::new(App::default()));
    let outcome = execute_app_only(&app, &DjToolCall::SetDjVibe { vibe: None }, None)
      .await
      .unwrap();
    assert_eq!(outcome.text, "DJ vibe cleared");
    assert!(app.lock().await.dj.vibe.is_none());
  }

  #[test]
  fn vibe_treats_blank_as_cleared() {
    assert_eq!(
      parse_call("set_dj_vibe", &json!({"vibe": "  "})).unwrap(),
      DjToolCall::SetDjVibe { vibe: None }
    );
    assert_eq!(
      parse_call("set_dj_vibe", &json!({"vibe": " mellow "})).unwrap(),
      DjToolCall::SetDjVibe {
        vibe: Some("mellow".into())
      }
    );
  }

  #[test]
  fn only_the_search_queue_and_start_tools_run_on_the_pump() {
    let search = parse_call("search_tracks", &json!({"query": "nude"})).unwrap();
    let queue = parse_call("queue_tracks", &json!({"tracks": [{"uri": "youtube:abc"}]})).unwrap();
    let play = parse_call("play_now", &json!({"uri": "bandcamp:track:1"})).unwrap();
    assert!(search.needs_network() && queue.needs_network() && play.needs_network());
    for call in [
      DjToolCall::GetNowPlaying,
      DjToolCall::GetQueue,
      DjToolCall::SkipTrack,
      DjToolCall::PlaybackStatus,
    ] {
      assert!(!call.needs_network(), "{}", call.tool_name());
    }
    for tool in TOOLS {
      let call = match tool.name {
        "search_tracks" => Some(&search),
        "queue_tracks" => Some(&queue),
        "play_now" => Some(&play),
        _ => None,
      };
      assert_eq!(tool.needs_network, call.is_some(), "{}", tool.name);
    }
  }

  #[test]
  fn play_cross_playlist_takes_a_name_and_an_optional_shuffle_flag() {
    assert_eq!(
      parse_call("play_cross_playlist", &json!({"name": "  Inbox  "})),
      Ok(DjToolCall::PlayCrossPlaylist {
        name: "Inbox".into(),
        shuffle: false,
      })
    );
    assert_eq!(
      parse_call(
        "play_cross_playlist",
        &json!({"name": "Inbox", "shuffle": true})
      ),
      Ok(DjToolCall::PlayCrossPlaylist {
        name: "Inbox".into(),
        shuffle: true,
      })
    );
  }

  #[test]
  fn play_cross_playlist_refuses_a_missing_name_a_bad_flag_or_extra_fields() {
    for args in [
      json!({}),
      json!({"name": ""}),
      json!({"name": "   "}),
      json!({"name": 3}),
      json!({"name": "Inbox", "shuffle": "yes"}),
      json!({"name": "Inbox", "start": 2}),
    ] {
      assert!(
        matches!(
          parse_call("play_cross_playlist", &args),
          Err(ToolCallError::InvalidArguments(_))
        ),
        "{args} must be an argument error"
      );
    }
  }

  #[test]
  fn play_cross_playlist_is_mcp_only_and_takes_no_network() {
    assert!(spec("play_cross_playlist").is_some_and(|tool| !tool.dj));
    assert_eq!(
      parse_dj_call("play_cross_playlist", &json!({"name": "Inbox"})),
      Err(ToolCallError::UnknownTool(
        "play_cross_playlist".to_string()
      ))
    );
    let call = parse_call("play_cross_playlist", &json!({"name": "Inbox"})).unwrap();
    assert!(!call.needs_network());
  }

  #[test]
  fn a_cross_playlist_name_matches_exactly_then_ignoring_case() {
    use crate::core::cross_playlists::CrossFile;
    let mut file = CrossFile::default();
    file.playlist_or_create("Night Drive");
    file.playlist_or_create("Inbox");
    assert_eq!(
      resolve_cross_playlist(&file, "Night Drive").unwrap(),
      "Night Drive"
    );
    assert_eq!(
      resolve_cross_playlist(&file, "NIGHT DRIVE").unwrap(),
      "Night Drive"
    );
  }

  #[test]
  fn an_unknown_cross_playlist_name_lists_the_ones_that_exist() {
    use crate::core::cross_playlists::CrossFile;
    let mut file = CrossFile::default();
    file.playlist_or_create("Night Drive");
    file.playlist_or_create("Inbox");
    let listed = resolve_cross_playlist(&file, "Morning").unwrap_err();
    assert!(listed.contains("Night Drive, Inbox"), "{listed}");

    let empty = resolve_cross_playlist(&CrossFile::default(), "Morning").unwrap_err();
    assert!(empty.contains("no cross playlists yet"), "{empty}");
  }

  #[test]
  fn sparse_history_still_returns_the_vibe() {
    use crate::core::i18n::Language;
    let summary = super::brief::TasteBrief {
      period_label: "the last 30 days",
      total_plays: 0,
      vibe: Some("mellow piano".into()),
      ..Default::default()
    };
    let outcome = super::history_result(&summary, RecapPeriod::ThirtyDays);

    assert!(outcome.text.contains("mellow piano"));
    assert!(outcome.text.contains("Ask the user"));
    assert!(outcome.text.contains("The listener asked for"));
    assert!(!outcome.is_error);
    assert_eq!(outcome.display_text(Language::En), outcome.text.as_str());
    assert_eq!(outcome.structured.unwrap()["vibe"], json!("mellow piano"));
  }

  #[test]
  fn sparse_history_still_returns_now_playing() {
    let summary = super::brief::TasteBrief {
      period_label: "the last 30 days",
      total_plays: 0,
      now_playing: Some("Song by Artist".into()),
      vibe: None,
      ..Default::default()
    };
    let outcome = super::history_result(&summary, RecapPeriod::ThirtyDays);

    assert!(outcome.text.contains("Currently playing:"));
    assert!(outcome.text.contains("Song by Artist"));
    assert!(!outcome.text.contains("The listener asked for"));
    let structured = outcome.structured.unwrap();
    assert_eq!(structured["now_playing"], json!("Song by Artist"));
    assert!(structured["vibe"].is_null());
  }

  #[test]
  fn sparse_history_payload_has_the_same_keys_as_full_history() {
    let sparse = super::brief::TasteBrief {
      period_label: "the last 30 days",
      total_plays: 0,
      top_artists: vec![],
      now_playing: None,
      vibe: None,
      ..Default::default()
    };
    let full = super::brief::TasteBrief {
      period_label: "the last 30 days",
      total_plays: 10,
      top_artists: vec!["Radiohead".into()],
      ..Default::default()
    };
    let sparse_outcome = super::history_result(&sparse, RecapPeriod::ThirtyDays);
    let full_outcome = super::history_result(&full, RecapPeriod::ThirtyDays);
    assert_eq!(
      sparse_outcome.text,
      crate::core::i18n::EN
        .status
        .tools
        .history_sparse(0, "the last 30 days")
    );
    let sparse_data = sparse_outcome.structured.unwrap();
    let full_data = full_outcome.structured.unwrap();
    let expected = [
      "period",
      "total_plays",
      "top_artists",
      "top_tracks",
      "top_albums",
      "recent",
      "now_playing",
      "vibe",
    ];

    assert_eq!(
      sparse_data
        .as_object()
        .unwrap()
        .keys()
        .collect::<std::collections::BTreeSet<_>>(),
      full_data
        .as_object()
        .unwrap()
        .keys()
        .collect::<std::collections::BTreeSet<_>>()
    );
    assert_eq!(sparse_data.as_object().unwrap().len(), expected.len());
    for key in expected {
      assert!(sparse_data.get(key).is_some(), "{key}");
    }
    assert!(sparse_data["vibe"].is_null());
    assert!(sparse_data["now_playing"].is_null());
    assert_eq!(sparse_data["top_artists"], json!([]));
    assert_eq!(sparse_data["total_plays"], json!(0));
    assert_eq!(sparse_data["period"], json!("the last 30 days"));
  }

  #[test]
  fn sparse_history_threshold_stays_at_five() {
    let below = super::brief::TasteBrief {
      period_label: "the last 30 days",
      total_plays: 4,
      ..Default::default()
    };
    assert!(super::history_result(&below, RecapPeriod::ThirtyDays)
      .text
      .contains("Ask the user"));

    let enough = super::brief::TasteBrief {
      period_label: "the last 30 days",
      total_plays: 5,
      ..Default::default()
    };
    let outcome = super::history_result(&enough, RecapPeriod::ThirtyDays);
    assert!(!outcome.text.contains("Ask the user"));
    assert_eq!(
      outcome.text,
      enough.display_block(&crate::core::i18n::EN, "the last 30 days")
    );
  }

  #[test]
  fn full_history_still_uses_the_prompt_block() {
    let summary = super::brief::TasteBrief {
      period_label: "the last 30 days",
      total_plays: 10,
      top_artists: vec!["Radiohead".into()],
      vibe: Some("mellow piano".into()),
      ..Default::default()
    };
    let outcome = super::history_result(&summary, RecapPeriod::ThirtyDays);

    assert_eq!(outcome.text, summary.to_prompt_block());
    assert_eq!(outcome.structured.unwrap()["vibe"], json!("mellow piano"));
  }

  #[test]
  fn queue_accepts_uris_and_named_pairs() {
    let call = parse_call(
      "queue_tracks",
      &json!({"tracks": [
        {"uri": "youtube:abc"},
        {"title": "Nude", "artist": "Radiohead"}
      ]}),
    )
    .unwrap();
    let DjToolCall::QueueTracks {
      items,
      extra_skip_keys,
    } = call
    else {
      panic!("expected QueueTracks");
    };
    assert_eq!(items[0], QueueItem::Uri("youtube:abc".into()));
    assert!(matches!(&items[1], QueueItem::Named(s) if s.title == "Nude"));
    assert!(
      extra_skip_keys.is_empty(),
      "the wire can never fill this: it is the in-TUI DJ's own taste policy"
    );
  }
}
