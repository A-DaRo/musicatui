//! Network-lane handlers for the MCP tool calls that search or play.
//!
//! Tool schemas and replies intentionally stay English: they are model-facing
//! protocol text, independent of the user's interface language.

use super::Network;
use crate::core::action::{Action, ActionOutcome};
use crate::core::plugin_api::TrackInfo;
use crate::infra::dj::resolve::{self, ResolveReport};
use crate::infra::dj::{
  exec::ToolRequest,
  tools::{DjToolCall, QueueItem, ToolOutcome},
};
use crate::infra::dj::{DjSuggestion, DjTurn, RefillProgress, TurnKind, MAX_BATCH};
use serde_json::json;
use std::collections::HashSet;

/// Reject known source failures before a start can interrupt current playback.
fn play_now_source_error(uri: &str) -> Option<ToolOutcome> {
  if let Some(feature) = crate::core::queue::missing_source_feature(uri) {
    return Some(ToolOutcome::error_localized(|strings| {
      strings.status.tools.missing_feature(feature, uri)
    }));
  }
  #[cfg(feature = "youtube")]
  if uri.starts_with("youtube:") && crate::infra::youtube::video_id_from_uri(uri).is_err() {
    return Some(ToolOutcome::error_localized(|strings| {
      strings.status.infra.youtube_uri_invalid
    }));
  }
  None
}

/// The `search_tracks` answer: the `youtube:` URIs say where results came from.
#[cfg(feature = "youtube")]
fn youtube_search_outcome(query: &str, tracks: &[TrackInfo]) -> ToolOutcome {
  if tracks.is_empty() {
    return ToolOutcome::ok_localized(|strings| strings.status.tools.no_tracks(query));
  }
  let structured = json!({
    "source": "youtube",
    "tracks": tracks.iter().map(|track| json!({
      "title": track.name,
      "artist": track.artists.join(", "),
      "uri": track.uri,
      "duration_ms": track.duration_ms,
    })).collect::<Vec<_>>()
  });
  let rendered = tracks
    .iter()
    .map(|track| {
      format!(
        "{} — {} [{}]",
        track.name,
        track.artists.join(", "),
        track.uri.as_deref().unwrap_or("no uri")
      )
    })
    .collect::<Vec<_>>()
    .join("\n");
  ToolOutcome::data_localized(move |_| rendered.clone(), structured)
}

/// The tool handlers behind `DjToolCall`.
impl Network {
  async fn queue_resolved_tracks(
    &self,
    report: &mut resolve::ResolveReport,
    turn: Option<DjTurn>,
  ) -> Option<Vec<String>> {
    let mut app = self.app.lock().await;
    if turn.is_some_and(|turn| !turn.is_current(&app)) {
      return None;
    }
    // Compare against the live queue under the commit lock. MCP callers can
    // intentionally request repeats, so only DJ turns build this set.
    let mut seen = turn.map(|_| {
      let mut uris: HashSet<_> = app
        .native_queue
        .iter()
        .filter_map(|t| t.uri.clone())
        .collect();
      uris.extend(
        crate::infra::media_metadata::tracking_playback_snapshot(&app).and_then(|now| now.item_uri),
      );
      uris
    });
    report.resolved.retain(|track| {
      let Some(uri) = &track.uri else {
        return false;
      };
      if seen.as_mut().is_some_and(|seen| !seen.insert(uri.clone())) {
        report.duplicates.push(track_label(track));
        return false;
      }
      true
    });
    if report.resolved.is_empty() {
      return Some(Vec::new());
    }
    let labels: Vec<_> = report.resolved.iter().map(track_label).collect();
    let queue_len = app.native_queue.len();
    let ActionOutcome::Queued { accepted } =
      app.apply(Action::QueueTracks(std::mem::take(&mut report.resolved)))
    else {
      return Some(Vec::new());
    };
    let mut queued_labels = Vec::new();
    for (label, accepted) in labels.into_iter().zip(accepted) {
      if accepted {
        queued_labels.push(label);
      } else {
        report.refused.push(label);
      }
    }
    if turn.is_some() && app.dj.turn_kind == TurnKind::Refill {
      if app.native_queue.len() > queue_len {
        app.dj.refill_progress = RefillProgress::Queued;
      }
    } else if !queued_labels.is_empty() {
      let summary = report.summary_with(app.strings(), queued_labels.len());
      let message = app.strings().status.infra.dj_status(&summary);
      app.set_status_message(message, 5);
    }
    Some(queued_labels)
  }

  /// Run a DJ tool call and answer the waiting caller.
  ///
  /// The responder is a `oneshot`, so every path that runs the call must send
  /// exactly once - dropping it silently would leave an MCP client waiting out
  /// its timeout with no idea why. A caller that already gave up runs nothing.
  pub(crate) async fn run_dj_tool_call(&mut self, request: ToolRequest) {
    let ToolRequest {
      call,
      mut responder,
      turn,
      deadline,
    } = request;
    // The caller timed out while the call waited: running it now would queue or
    // play behind its back, and a retry would do it twice.
    if responder.is_closed() {
      log::debug!("DJ: {} dropped, its caller gave up", call.tool_name());
      return;
    }
    let outcome = if !self.uses_youtube_tool_search(&call) {
      self.dj_tool_outcome(call, turn).await
    } else if tokio::time::Instant::now() >= deadline {
      ToolOutcome::timed_out()
    } else {
      // Include queue time in the subprocess budget. Dropping the search
      // future cancels its kill-on-drop yt-dlp child.
      tokio::select! {
        biased;
        _ = responder.closed() => return,
        _ = tokio::time::sleep_until(deadline) => ToolOutcome::timed_out(),
        outcome = self.dj_tool_outcome(call, turn) => outcome,
      }
    };
    // The receiver is gone if the MCP client hung up mid-call; that is normal,
    // not an error worth surfacing.
    let _ = responder.send(outcome);
  }

  /// A search shells out to yt-dlp, so it runs under the caller's deadline.
  pub(crate) fn uses_youtube_tool_search(&self, call: &DjToolCall) -> bool {
    cfg!(feature = "youtube") && matches!(call, DjToolCall::SearchTracks { .. })
  }

  async fn dj_tool_outcome(&mut self, call: DjToolCall, turn: Option<DjTurn>) -> ToolOutcome {
    match call {
      DjToolCall::SearchTracks { query, limit } => self.dj_search_youtube(&query, limit).await,
      DjToolCall::QueueTracks {
        items,
        extra_skip_keys,
      } => self.dj_queue(items, extra_skip_keys, turn).await,
      DjToolCall::PlayNow { uri } => self.dj_play_now(uri, turn).await,
      // Everything else is answered without the network, before the event is
      // ever dispatched (`tools::execute_app_only`).
      other => ToolOutcome::error(format!(
        "{} is answered without a search and should not have been routed here",
        other.tool_name()
      )),
    }
  }

  /// `search_tracks`, answered from YouTube.
  async fn dj_search_youtube(&self, query: &str, limit: usize) -> ToolOutcome {
    #[cfg(feature = "youtube")]
    if let Some(youtube) = self.dj_youtube_resolver().await {
      return match youtube.search(query, limit).await {
        Ok(tracks) => youtube_search_outcome(query, &tracks),
        Err(e) => {
          ToolOutcome::error_localized(|strings| strings.status.tools.search_failed(&e.to_string()))
        }
      };
    }
    let _ = (query, limit);
    ToolOutcome::error_localized(|strings| strings.status.tools.catalogue_unavailable)
  }

  async fn dj_queue(
    &mut self,
    items: Vec<QueueItem>,
    extra_skip_keys: Vec<String>,
    turn: Option<DjTurn>,
  ) -> ToolOutcome {
    // Split the two input shapes: exact URIs are taken as they are, names go
    // through the resolver that drops anything it cannot confidently match.
    let mut uris = Vec::new();
    let mut named: Vec<DjSuggestion> = Vec::new();
    for item in items {
      match item {
        QueueItem::Uri(uri) => uris.push(uri),
        QueueItem::Named(suggestion) => named.push(suggestion),
      }
    }

    let mut report = tracks_for_uris(&uris);

    if !named.is_empty() {
      let skip_keys = {
        let app = self.app.lock().await;
        let mut keys = app.dj_skip_keys();
        keys.extend(extra_skip_keys);
        keys
      };
      let youtube = self.dj_youtube_resolver().await;
      let named_report = resolve::resolve_suggestions(
        &named,
        &skip_keys,
        MAX_BATCH.saturating_sub(report.resolved.len()),
        youtube.as_ref(),
      )
      .await;
      report.resolved.extend(named_report.resolved);
      report.unresolved.extend(named_report.unresolved);
      report.duplicates.extend(named_report.duplicates);
      report.lookup_errors.extend(named_report.lookup_errors);
    }

    let Some(queued_labels) = self.queue_resolved_tracks(&mut report, turn).await else {
      return ToolOutcome::dropped();
    };
    let accepted = queued_labels.len();
    if accepted == 0 {
      return ToolOutcome::error_localized(|strings| {
        strings
          .status
          .tools
          .nothing_queued(&nothing_queued_detail(&report, strings))
      });
    }

    ToolOutcome::data_localized(
      |strings| {
        let s = &strings.status.tools;
        let mut text = format!("{}\n{}", s.queued(accepted), queued_labels.join("\n"));
        if !report.unresolved.is_empty() {
          text.push_str(&s.queue_not_found(&report.unresolved.join("; ")));
        }
        if !report.duplicates.is_empty() {
          text.push_str(&s.queue_duplicate(&report.duplicates.join("; ")));
        }
        for error in queue_errors(&report, strings) {
          text.push('\n');
          text.push_str(&error);
        }
        text
      },
      json!({
        "queued": queued_labels,
        "not_found": report.unresolved,
        "duplicates": report.duplicates,
        "lookup_errors": report.lookup_errors,
        "unavailable": report.unavailable,
        "refused": report.refused,
      }),
    )
  }

  /// Request playback of one track, after checking known failures.
  ///
  /// The sources mint their own URIs, so nothing here can look one up: the
  /// start is dispatched and the answer says so without overclaiming. Source
  /// downloads and decoding can still fail after we answer; waiting for those
  /// would need a per-start acknowledgement, and the shared playback state can
  /// still describe the previous track.
  async fn dj_play_now(&self, uri: String, turn: Option<DjTurn>) -> ToolOutcome {
    if let Some(error) = self.dj_start_playback(&uri, turn).await {
      return error;
    }
    ToolOutcome::ok_localized(|strings| strings.status.tools.sent(&uri))
  }

  async fn dj_start_playback(&self, uri: &str, turn: Option<DjTurn>) -> Option<ToolOutcome> {
    let mut app = self.app.lock().await;
    if turn.is_some_and(|turn| !turn.is_current(&app)) {
      return Some(ToolOutcome::dropped());
    }
    if let Some(error) = play_now_source_error(uri) {
      return Some(error);
    }
    app.apply(Action::PlayUris {
      uris: vec![uri.to_string()],
      offset: Some(0),
    });
    None
  }

  /// Build the YouTube resolver, when that source is compiled in.
  async fn dj_youtube_resolver(&self) -> Option<resolve::YouTubeResolver> {
    #[cfg(feature = "youtube")]
    {
      Some(resolve::YouTubeResolver::new(&self.app).await)
    }
    #[cfg(not(feature = "youtube"))]
    {
      None
    }
  }
}

fn track_label(track: &TrackInfo) -> String {
  if track.artists.is_empty() {
    track.name.clone()
  } else {
    format!("{} — {}", track.name, track.artists.join(", "))
  }
}

fn queue_errors(report: &ResolveReport, strings: &crate::core::i18n::Strings) -> Vec<String> {
  let mut reasons = Vec::new();
  let tools = &strings.status.tools;
  if !report.lookup_errors.is_empty() {
    reasons.push(tools.search_failed(&report.lookup_errors.join("; ")));
  }
  if !report.unavailable.is_empty() {
    reasons.push(tools.queue_streaming_unavailable(&report.unavailable.join("; ")));
  }
  if !report.refused.is_empty() {
    reasons.push(tools.queue_refused(&report.refused.join("; ")));
  }
  reasons
}

/// Why a `queue_tracks` call queued nothing at all.
///
/// Every bucket gets named, and each in its own words. Folding "already yours"
/// into "could not find" would teach the model that a real track does not exist,
/// and folding it into "already queued" describes something that never happened.
/// One reason per line, matching the success path's layout. Deliberately not
/// `"; "` between reasons: that is already the separator *within* a bucket, and a
/// track label is `"Title — Artist"`, so neither semicolons nor dashes can
/// separate the groups unambiguously.
fn nothing_queued_detail(report: &ResolveReport, strings: &crate::core::i18n::Strings) -> String {
  let s = &strings.status.tools;
  let mut reasons = Vec::new();
  if !report.unresolved.is_empty() {
    reasons.push(s.none_found(&report.unresolved.join("; ")));
  }
  if !report.duplicates.is_empty() {
    reasons.push(s.none_duplicate(&report.duplicates.join("; ")));
  }
  reasons.extend(queue_errors(report, strings));
  if reasons.is_empty() {
    return s.none_new.to_string();
  }
  reasons.join("\n")
}

/// Take exact URIs as they are: only a source's own URIs are playable, and only
/// that source can describe them, so each is queued by its URI.
fn tracks_for_uris(uris: &[String]) -> ResolveReport {
  let mut report = ResolveReport::default();
  for uri in uris {
    if uri.starts_with("radio:") {
      // A live stream is not a finite track; `add_track_to_native_queue`
      // rejects these, so report rather than silently dropping.
      report
        .unresolved
        .push(format!("{uri} (a radio stream, not a track)"));
      continue;
    }
    // Only the schemes we can actually play get through. Reported with the
    // reason attached rather than a bare "could not find": these are the wrong
    // *kind* of URI, so a retry with different spelling cannot help.
    if !crate::core::queue::is_playable_track_uri(uri) {
      report
        .unresolved
        .push(format!("{uri} (not a playable track URI)"));
      continue;
    }
    // The scheme is right, but this build has no router that would consume it,
    // so queueing it would report success for a row that can never play.
    if let Some(feature) = crate::core::queue::missing_source_feature(uri) {
      report.unresolved.push(format!(
        "{uri} (this build was made without the `{feature}` feature)"
      ));
      continue;
    }
    report.resolved.push(TrackInfo {
      generated_name: None,
      uri: Some(uri.clone()),
      name: uri.clone(),
      artists: Vec::new(),
      album: String::new(),
      duration_ms: 0,
      id: None,
      album_id: None,
      artist_refs: Vec::new(),
      is_playable: true,
      is_local: uri.starts_with("file:"),
      track_number: 0,
      explicit: false,
      image_url: None,
      release_date: None,
    });
  }
  report
}
